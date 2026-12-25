//! 远程协议（WebDAV / FTP / SMB）支持。
//!
//! 所有网络协议都用纯 Rust 实现，并集中在一个独立的工作线程上执行：该线程持有
//! 全部连接会话。调用方通过命令通道下发操作并等待结果，因此上层（FFI / vfs）
//! 不需要关心各客户端的线程安全与异步运行时。

pub mod ftp;
pub mod sftp;
pub mod smb;
pub mod webdav;

use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};

use crate::jobs::Job;

/// 一条连接配置。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ProfileSpec {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// `webdav` | `ftp` | `smb`
    pub kind: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    /// 连接后的初始目录（相对服务器根 / 共享根）。
    #[serde(default)]
    pub base_path: String,
    /// SMB 共享名。
    #[serde(default)]
    pub share: String,
    /// SMB 域。
    #[serde(default)]
    pub domain: String,
    /// WebDAV 用 HTTPS / FTP 用 FTPS。
    #[serde(default)]
    pub secure: bool,
    /// 允许无效的 TLS 证书（自签名）。
    #[serde(default)]
    pub insecure_tls: bool,
}

/// 协议无关的目录项。
#[derive(Debug, Clone)]
pub struct RemoteEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: i64,
}

/// 各协议的统一接口。实现只需在工作线程中使用，因此不要求 `Send`。
pub trait RemoteFs {
    fn test(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn list(&mut self, inner: &str) -> Result<Vec<RemoteEntry>, String>;
    fn stat(&mut self, inner: &str) -> Result<RemoteEntry, String>;
    fn read(&mut self, inner: &str) -> Result<Vec<u8>, String>;

    /// 读取整个文件，并向 [Job] 报告进度（若任务支持）。
    ///
    /// 默认实现一次性读完、结束后再累加进度；支持分块读取的协议应覆盖此方法，
    /// 以便传输界面实时显示百分比并响应取消。
    fn read_job(&mut self, inner: &str, job: Option<&Job>) -> Result<Vec<u8>, String> {
        if job.map(|job| job.is_cancelled()).unwrap_or(false) {
            return Err("已取消".into());
        }
        let data = self.read(inner)?;
        if let Some(job) = job {
            job.add(data.len() as u64);
        }
        Ok(data)
    }

    /// 读取远程文件并直接写入本地 writer，避免整文件读入内存。
    fn read_to_writer(
        &mut self,
        inner: &str,
        out: &mut dyn Write,
        job: Option<&Job>,
    ) -> Result<u64, String> {
        let data = self.read_job(inner, job)?;
        out.write_all(&data)
            .map_err(|e| format!("写入失败：{e}"))?;
        Ok(data.len() as u64)
    }

    /// 只读取远程文件前 `max_bytes` 字节（0 表示完整读取）。
    fn read_prefix(&mut self, inner: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
        let data = self.read(inner)?;
        if max_bytes == 0 || data.len() as u64 <= max_bytes {
            Ok(data)
        } else {
            Ok(data[..max_bytes as usize].to_vec())
        }
    }

    fn write(&mut self, inner: &str, data: &[u8]) -> Result<(), String>;
    fn mkdir(&mut self, inner: &str) -> Result<(), String>;
    fn remove(&mut self, inner: &str, is_dir: bool) -> Result<(), String>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String>;
}

// ---------------------------------------------------------------------------
// 工作线程命令
// ---------------------------------------------------------------------------

enum Op {
    List {
        id: String,
        inner: String,
        reply: Sender<Result<Vec<RemoteEntry>, String>>,
    },
    Stat {
        id: String,
        inner: String,
        reply: Sender<Result<RemoteEntry, String>>,
    },
    Read {
        id: String,
        inner: String,
        job_id: u64,
        reply: Sender<Result<Vec<u8>, String>>,
    },
    DownloadToFile {
        id: String,
        inner: String,
        dest: String,
        job_id: u64,
        reply: Sender<Result<u64, String>>,
    },
    ReadPrefix {
        id: String,
        inner: String,
        max: u64,
        reply: Sender<Result<Vec<u8>, String>>,
    },
    Hash {
        id: String,
        inner: String,
        algorithm: String,
        reply: Sender<Result<(String, u64), String>>,
    },
    Write {
        id: String,
        inner: String,
        data: Vec<u8>,
        reply: Sender<Result<(), String>>,
    },
    Mkdir {
        id: String,
        inner: String,
        reply: Sender<Result<(), String>>,
    },
    Remove {
        id: String,
        inner: String,
        is_dir: bool,
        reply: Sender<Result<(), String>>,
    },
    Rename {
        id: String,
        from: String,
        to: String,
        reply: Sender<Result<(), String>>,
    },
}

enum Cmd {
    SetProfiles(Vec<ProfileSpec>),
    Disconnect {
        id: String,
        reply: Sender<Result<(), String>>,
    },
    Test {
        profile: ProfileSpec,
        reply: Sender<Result<(), String>>,
    },
    Run(Op),
}

// ---------------------------------------------------------------------------
// 全局状态
// ---------------------------------------------------------------------------

static WORKER: OnceLock<Mutex<Sender<Cmd>>> = OnceLock::new();

/// 配置目录 / 缓存目录（由 Android 侧提供）。
#[derive(Default)]
struct Paths {
    config: Option<PathBuf>,
    cache: Option<PathBuf>,
}

static PATHS: OnceLock<Mutex<Paths>> = OnceLock::new();

fn paths() -> &'static Mutex<Paths> {
    PATHS.get_or_init(|| Mutex::new(Paths::default()))
}

pub fn cache_dir() -> Option<PathBuf> {
    match paths().lock() {
        Ok(guard) => guard.cache.clone(),
        Err(_) => None,
    }
}

/// 应用私有配置目录（由 [`init`] 设置）。
pub fn config_dir() -> Option<PathBuf> {
    match paths().lock() {
        Ok(guard) => guard.config.clone(),
        Err(_) => None,
    }
}

fn config_file() -> Option<PathBuf> {
    let guard = paths().lock().ok()?;
    let dir = guard.config.clone()?;
    Some(dir.join("ordo_connections.json"))
}

pub fn init(config_dir: &str, cache_dir: &str) {
    {
        let mut guard = paths().lock().unwrap();
        guard.config = Some(PathBuf::from(config_dir));
        guard.cache = Some(PathBuf::from(cache_dir));
    }
    let _ = load_profiles();
    let _ = ensure_worker();
    push_profiles();
}

fn load_profiles() -> Vec<ProfileSpec> {
    let Some(file) = config_file() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(&file) else {
        return Vec::new();
    };
    #[derive(Deserialize)]
    struct ConfigFile {
        #[serde(default)]
        profiles: Vec<ProfileSpec>,
    }
    serde_json::from_str::<ConfigFile>(&text)
        .map(|c| c.profiles)
        .unwrap_or_default()
}

fn store_profiles(profiles: &[ProfileSpec]) -> Result<(), String> {
    let Some(file) = config_file() else {
        return Err("配置目录不可用".into());
    };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    #[derive(Serialize)]
    struct ConfigFile<'a> {
        profiles: &'a [ProfileSpec],
    }
    let text = serde_json::to_string_pretty(&ConfigFile { profiles })
        .map_err(|e| format!("序列化失败：{e}"))?;
    std::fs::write(&file, text).map_err(|e| format!("保存失败：{e}"))
}

fn ensure_worker() -> &'static Mutex<Sender<Cmd>> {
    WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Cmd>();
        std::thread::Builder::new()
            .name("ordo-net".into())
            .spawn(move || worker_loop(rx))
            .expect("启动网络工作线程失败");
        Mutex::new(tx)
    })
}

fn send_cmd(cmd: Cmd) {
    if let Ok(guard) = ensure_worker().lock() {
        let _ = guard.send(cmd);
    }
}

/// 让工作线程刷新它缓存的连接配置。
fn push_profiles() {
    send_cmd(Cmd::SetProfiles(load_profiles()));
}

// ---------------------------------------------------------------------------
// 配置管理（供 FFI 调用）
// ---------------------------------------------------------------------------

pub fn list_profiles() -> Vec<ProfileSpec> {
    load_profiles()
}

pub fn save_profile(mut profile: ProfileSpec) -> Result<ProfileSpec, String> {
    if profile.kind.is_empty() {
        return Err("缺少协议类型".into());
    }
    if profile.host.trim().is_empty() {
        return Err("服务器地址不能为空".into());
    }
    if profile.name.trim().is_empty() {
        profile.name = profile.host.clone();
    }
    if profile.id.is_empty() {
        profile.id = new_id();
    }
    let mut profiles = load_profiles();
    match profiles.iter_mut().find(|p| p.id == profile.id) {
        Some(existing) => *existing = profile.clone(),
        None => profiles.push(profile.clone()),
    }
    store_profiles(&profiles)?;
    push_profiles();
    Ok(profile)
}

pub fn remove_profile(id: &str) -> Result<(), String> {
    let mut profiles = load_profiles();
    profiles.retain(|p| p.id != id);
    store_profiles(&profiles)?;
    let _ = disconnect(id);
    push_profiles();
    Ok(())
}

pub fn test_profile(profile: &ProfileSpec) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Test {
        profile: profile.clone(),
        reply: tx,
    });
    recv(rx)
}

pub fn disconnect(id: &str) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Disconnect {
        id: id.to_string(),
        reply: tx,
    });
    recv(rx)
}

// ---------------------------------------------------------------------------
// 操作（供 vfs 调用）
// ---------------------------------------------------------------------------

pub fn list(id: &str, inner: &str) -> Result<Vec<RemoteEntry>, String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Run(Op::List {
        id: id.into(),
        inner: inner.into(),
        reply: tx,
    }));
    recv(rx)
}

pub fn stat(id: &str, inner: &str) -> Result<RemoteEntry, String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Run(Op::Stat {
        id: id.into(),
        inner: inner.into(),
        reply: tx,
    }));
    recv(rx)
}

pub fn read(id: &str, inner: &str) -> Result<Vec<u8>, String> {
    read_impl(id, inner, 0)
}

/// 读取远程文件，并把进度写入 `job_id` 对应的任务（0 表示不跟踪）。
pub fn read_job(id: &str, inner: &str, job_id: u64) -> Result<Vec<u8>, String> {
    read_impl(id, inner, job_id)
}

fn read_impl(id: &str, inner: &str, job_id: u64) -> Result<Vec<u8>, String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Run(Op::Read {
        id: id.into(),
        inner: inner.into(),
        job_id,
        reply: tx,
    }));
    recv(rx)
}

pub fn read_prefix(id: &str, inner: &str, max: u64) -> Result<Vec<u8>, String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Run(Op::ReadPrefix {
        id: id.into(),
        inner: inner.into(),
        max,
        reply: tx,
    }));
    recv(rx)
}

/// 流式计算远程文件哈希（sha256 / md5），返回 (hex, 字节数)。
pub fn hash_file(id: &str, inner: &str, algorithm: &str) -> Result<(String, u64), String> {
    let algorithm = match algorithm.to_ascii_lowercase().as_str() {
        "" | "sha256" | "sha-256" | "sha2" => "sha256".to_string(),
        "md5" => "md5".to_string(),
        other => return Err(format!("不支持的算法：{other}")),
    };
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Run(Op::Hash {
        id: id.into(),
        inner: inner.into(),
        algorithm,
        reply: tx,
    }));
    recv(rx)
}

struct HashingWriter {
    md5: Option<md5::Context>,
    sha: Option<sha2::Sha256>,
    size: u64,
}

impl HashingWriter {
    fn new(algorithm: &str) -> Self {
        Self {
            md5: (algorithm == "md5").then(md5::Context::new),
            sha: (algorithm != "md5").then(sha2::Sha256::new),
            size: 0,
        }
    }

    fn finish(self) -> (String, u64) {
        if let Some(context) = self.md5 {
            (format!("{:x}", context.compute()), self.size)
        } else {
            use sha2::Digest;
            let hasher = self.sha.expect("hasher");
            let hex = hasher
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            (hex, self.size)
        }
    }
}

impl Write for HashingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(context) = &mut self.md5 {
            context.consume(buf);
        }
        if let Some(hasher) = &mut self.sha {
            use sha2::Digest;
            hasher.update(buf);
        }
        self.size += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 把远程文件流式下载到本地路径（由调用方保证路径为临时路径或允许覆盖）。
pub fn download_to_file(
    id: &str,
    inner: &str,
    dest: &str,
    job_id: u64,
) -> Result<u64, String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Run(Op::DownloadToFile {
        id: id.into(),
        inner: inner.into(),
        dest: dest.into(),
        job_id,
        reply: tx,
    }));
    recv(rx)
}

pub fn write(id: &str, inner: &str, data: &[u8]) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Run(Op::Write {
        id: id.into(),
        inner: inner.into(),
        data: data.to_vec(),
        reply: tx,
    }));
    recv(rx)
}

pub fn mkdir(id: &str, inner: &str) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Run(Op::Mkdir {
        id: id.into(),
        inner: inner.into(),
        reply: tx,
    }));
    recv(rx)
}

pub fn remove(id: &str, inner: &str, is_dir: bool) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Run(Op::Remove {
        id: id.into(),
        inner: inner.into(),
        is_dir,
        reply: tx,
    }));
    recv(rx)
}

pub fn rename(id: &str, from: &str, to: &str) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    send_cmd(Cmd::Run(Op::Rename {
        id: id.into(),
        from: from.into(),
        to: to.into(),
        reply: tx,
    }));
    recv(rx)
}

fn recv<T>(rx: Receiver<Result<T, String>>) -> Result<T, String> {
    rx.recv()
        .unwrap_or_else(|_| Err("网络工作线程已退出".into()))
}

fn is_connection_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "连接失败",
        "连接已关闭",
        "连接被重置",
        "已断开",
        "超时",
        "connection",
        "connection reset",
        "reset by peer",
        "broken pipe",
        "timed out",
        "timeout",
        "not connected",
        "disconnected",
        "closed",
        "eof",
        "no route to host",
        "host is unreachable",
        "network is unreachable",
        "网络不可达",
        // smb2 客户端在锁屏 / 网络切换后可能返回这些连接层错误；
        // 必须丢弃旧会话并在下次操作时新建连接，否则 auto_reconnect
        // 进入失败冷却后刷新与重新进入都会持续失败。
        "could not reconnect",
        "could not connect to",
        "session expired",
        "reauthentication failed",
        "server stopped answering",
        "status_user_session_deleted",
        "status_network_name_deleted",
        "status_network_session_expired",
        // SFTP：连接 / 通道已关闭时 russh-sftp 的若干错误文本。
        "sender dropped",
        "channel not open",
        "channel send error",
        // FTP：数据连接读取失败时 suppaftp 以 BadResponse 表示。
        "invalid syntax",
        // WebDAV / HTTP：reqwest 的传输层错误文本。
        "error sending request",
        "request or response body error",
        "error decoding response body",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn new_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}{:x}", std::process::id())
}

// ---------------------------------------------------------------------------
// 工作线程
// ---------------------------------------------------------------------------

struct WorkerState {
    profiles: HashMap<String, ProfileSpec>,
    sessions: HashMap<String, Box<dyn RemoteFs>>,
}

fn worker_loop(rx: Receiver<Cmd>) {
    let mut state = WorkerState {
        profiles: HashMap::new(),
        sessions: HashMap::new(),
    };
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::SetProfiles(profiles) => {
                let next: HashMap<String, ProfileSpec> = profiles
                    .into_iter()
                    .map(|p| (p.id.clone(), p))
                    .collect();
                // 删除或修改过的连接必须丢弃旧会话，否则修改地址 / 账号 /
                // 密码后仍会复用旧连接，直到重启进程才生效。
                let keep: std::collections::HashSet<String> = next
                    .iter()
                    .filter(|(id, profile)| state.profiles.get(*id) == Some(*profile))
                    .map(|(id, _)| id.clone())
                    .collect();
                state.sessions.retain(|id, _| keep.contains(id));
                state.profiles = next;
            }
            Cmd::Disconnect { id, reply } => {
                state.sessions.remove(&id);
                let _ = reply.send(Ok(()));
            }
            Cmd::Test { profile, reply } => {
                let result = connect(&profile).and_then(|mut client| client.test());
                let _ = reply.send(result);
            }
            Cmd::Run(op) => state.run(op),
        }
    }
}

impl WorkerState {
    fn run(&mut self, op: Op) {
        match op {
            Op::List { id, inner, reply } => {
                let r = self.with_session(&id, true, None, |c| c.list(&inner));
                let _ = reply.send(r);
            }
            Op::Stat { id, inner, reply } => {
                let r = self.with_session(&id, true, None, |c| c.stat(&inner));
                let _ = reply.send(r);
            }
            Op::Read {
                id,
                inner,
                job_id,
                reply,
            } => {
                let job = crate::jobs::get(job_id);
                let progress = job.as_ref().map(|j| (j.as_ref(), j.progress()));
                let r = self.with_session(&id, true, progress, |c| {
                    c.read_job(&inner, job.as_deref())
                });
                let _ = reply.send(r);
            }
            Op::DownloadToFile {
                id,
                inner,
                dest,
                job_id,
                reply,
            } => {
                let job = crate::jobs::get(job_id);
                let progress = job.as_ref().map(|j| (j.as_ref(), j.progress()));
                let r = self.with_session(&id, true, progress, |c| {
                    let mut file = std::fs::File::create(&dest)
                        .map_err(|e| format!("写入缓存失败：{e}"))?;
                    let written = c.read_to_writer(&inner, &mut file, job.as_deref())?;
                    let _ = file.flush();
                    let _ = file.sync_all();
                    Ok(written)
                });
                let _ = reply.send(r);
            }
            Op::ReadPrefix {
                id,
                inner,
                max,
                reply,
            } => {
                let r = self.with_session(&id, true, None, |c| c.read_prefix(&inner, max));
                let _ = reply.send(r);
            }
            Op::Hash {
                id,
                inner,
                algorithm,
                reply,
            } => {
                let r = self.with_session(&id, true, None, |c| {
                    let mut writer = HashingWriter::new(&algorithm);
                    c.read_to_writer(&inner, &mut writer, None)?;
                    Ok(writer.finish())
                });
                let _ = reply.send(r);
            }
            Op::Write {
                id,
                inner,
                data,
                reply,
            } => {
                let r = self.with_session(&id, false, None, |c| c.write(&inner, &data));
                let _ = reply.send(r);
            }
            Op::Mkdir { id, inner, reply } => {
                let r = self.with_session(&id, false, None, |c| c.mkdir(&inner));
                let _ = reply.send(r);
            }
            Op::Remove {
                id,
                inner,
                is_dir,
                reply,
            } => {
                let r = self.with_session(&id, false, None, |c| c.remove(&inner, is_dir));
                let _ = reply.send(r);
            }
            Op::Rename {
                id,
                from,
                to,
                reply,
            } => {
                let r = self.with_session(&id, false, None, |c| c.rename(&from, &to));
                let _ = reply.send(r);
            }
        }
    }

    fn ensure_session(&mut self, id: &str) -> Result<(), String> {
        if self.sessions.contains_key(id) {
            return Ok(());
        }
        let profile = self
            .profiles
            .get(id)
            .cloned()
            .ok_or_else(|| "连接不存在或已被删除".to_string())?;
        let client = connect(&profile)?;
        self.sessions.insert(id.to_string(), client);
        Ok(())
    }

    /// 执行远程操作。只读操作在连接层错误时会丢弃旧会话、重连并自动重试一次。
    ///
    /// 应用切到后台（例如调起系统安装器安装 APK）期间，FTP / WebDAV / SFTP 的
    /// 长连接可能已被服务器或系统回收；重新回到应用后第一次下载 / 刷新如果直接
    /// 复用旧连接会失败。自动重连可避免用户手动重试。
    fn with_session<R>(
        &mut self,
        id: &str,
        retry_on_disconnect: bool,
        retry_progress: Option<(&Job, u64)>,
        mut f: impl FnMut(&mut Box<dyn RemoteFs>) -> Result<R, String>,
    ) -> Result<R, String> {
        self.ensure_session(id)?;
        let first = {
            let session = self.sessions.get_mut(id).expect("session just inserted");
            f(session)
        };
        match first {
            Ok(value) => Ok(value),
            Err(error) if retry_on_disconnect && is_connection_error(&error) => {
                self.sessions.remove(id);
                self.ensure_session(id)?;
                // 重试会从文件开头重新读取，进度回退到本次尝试前的值，
                // 避免失败尝试已累加的字节数造成进度重复计算。
                if let Some((job, before)) = retry_progress {
                    job.set_progress(before);
                }
                let session = self.sessions.get_mut(id).expect("session just inserted");
                let retried = f(session);
                if let Err(error) = &retried {
                    if is_connection_error(error) {
                        self.sessions.remove(id);
                    }
                }
                retried
            }
            Err(error) => {
                // 只有连接层错误才丢弃会话；普通「未找到」/权限错误保留连接。
                if is_connection_error(&error) {
                    self.sessions.remove(id);
                }
                Err(error)
            }
        }
    }
}

fn connect(profile: &ProfileSpec) -> Result<Box<dyn RemoteFs>, String> {
    match profile.kind.as_str() {
        "ftp" => Ok(Box::new(ftp::FtpRemote::connect(profile)?)),
        "sftp" => Ok(Box::new(sftp::SftpRemote::connect(profile)?)),
        "webdav" => Ok(Box::new(webdav::WebdavRemote::connect(profile)?)),
        "smb" => Ok(Box::new(smb::SmbRemote::connect(profile)?)),
        other => Err(format!("不支持的协议：{other}")),
    }
}

// ---------------------------------------------------------------------------
// 路径 / 工具
// ---------------------------------------------------------------------------

/// 远程 URI：`<scheme>://<id><inner>`，其中 `inner` 以 `/` 开头。
pub fn is_remote(uri: &str) -> bool {
    parse(uri).is_some()
}

pub fn parse(uri: &str) -> Option<(String, String, String)> {
    for scheme in ["webdav", "ftp", "sftp", "smb"] {
        let prefix = format!("{scheme}://");
        if let Some(rest) = uri.strip_prefix(&prefix) {
            let (id, inner) = match rest.find('/') {
                Some(index) => (&rest[..index], &rest[index..]),
                None => (rest, "/"),
            };
            return Some((scheme.to_string(), id.to_string(), inner.to_string()));
        }
    }
    None
}

pub fn make_path(scheme: &str, id: &str, inner: &str) -> String {
    let inner = if inner.starts_with('/') {
        inner.to_string()
    } else {
        format!("/{inner}")
    };
    format!("{scheme}://{id}{inner}")
}

/// 拼接 inner 路径。
pub fn join_inner(base: &str, name: &str) -> String {
    if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

/// inner 的父路径。
pub fn parent_inner(inner: &str) -> String {
    let trimmed = inner.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(index) => trimmed[..index].to_string(),
    }
}

/// 把用户输入的 base_path 规范成以 `/` 开头（若为空则空串）。
pub fn normalize_base(path: &str) -> String {
    let p = path.trim();
    if p.is_empty() || p == "/" {
        return String::new();
    }
    let mut s = String::new();
    if !p.starts_with('/') {
        s.push('/');
    }
    s.push_str(p.trim_end_matches('/'));
    s
}

/// 把 time 转成 unix 秒。
pub fn system_time_to_secs(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn extension_of(name: &str) -> String {
    match name.rfind('.') {
        Some(index) if index > 0 => name[index + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::is_connection_error;

    #[test]
    fn detects_stale_connection_errors() {
        assert!(is_connection_error(
            "下载失败：connection closed before message completed"
        ));
        assert!(is_connection_error("下载失败：broken pipe"));
        assert!(is_connection_error("SFTP 连接失败：Connection reset by peer"));
        assert!(is_connection_error("channel closed"));
        assert!(is_connection_error("FTP 读取目录失败：timed out"));
        assert!(is_connection_error(
            "读取目录失败：Disconnected from server"
        ));
        assert!(is_connection_error(
            "读取目录失败：could not reconnect after 3 attempt(s) over 2s: timeout"
        ));
        assert!(is_connection_error(
            "读取目录失败：Session expired and reauthentication failed"
        ));
        assert!(is_connection_error(
            "读取目录失败：server stopped answering: nothing on the wire for 30s"
        ));
        assert!(is_connection_error(
            "读取目录失败：Protocol error: STATUS_USER_SESSION_DELETED during Create"
        ));
        assert!(is_connection_error(
            "读取目录失败：Protocol error: STATUS_NETWORK_SESSION_EXPIRED during QueryDirectory"
        ));
        assert!(is_connection_error(
            "读取目录失败：Client error. (UnexpectedBehavior(\"session closed\"))"
        ));
        assert!(is_connection_error(
            "读取目录失败：Unexpected behavior: sender dropped"
        ));
        assert!(is_connection_error(
            "读取目录失败：client error (SendRequest): connection closed before message completed"
        ));
        assert!(is_connection_error(
            "下载失败：request or response body error for url (http://nas/a)"
        ));
        assert!(is_connection_error(
            "读取目录失败：Response contains an invalid syntax"
        ));
        assert!(is_connection_error("读取目录失败：Channel not open"));
        assert!(!is_connection_error("下载失败：404 Not Found"));
        assert!(!is_connection_error("找不到：foo"));
        assert!(!is_connection_error("权限不足"));
    }
}
