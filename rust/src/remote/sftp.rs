use super::{normalize_base, ProfileSpec, RemoteEntry, RemoteFs};
use crate::jobs::Job;
use async_trait::async_trait;
use russh::client::{self, Handler};
use russh_sftp::client::SftpSession;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("创建 tokio 运行时失败")
    })
}

struct SshHandler {
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
    mismatch: Arc<AtomicBool>,
}

#[async_trait]
impl Handler for SshHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::key::PublicKey,
    ) -> Result<bool, Self::Error> {
        let fingerprint = server_public_key.fingerprint();
        match &self.expected {
            Some(expected) if expected != &fingerprint => {
                self.mismatch.store(true, Ordering::Relaxed);
                Ok(false)
            }
            Some(_) => Ok(true),
            None => {
                // 首次连接采用 TOFU：记录指纹，后续连接必须一致。
                if let Ok(mut guard) = self.seen.lock() {
                    *guard = Some(fingerprint);
                }
                Ok(true)
            }
        }
    }
}

fn known_hosts_path() -> Option<std::path::PathBuf> {
    crate::remote::config_dir().map(|dir| dir.join("ordo_known_hosts.json"))
}

fn load_known_hosts() -> HashMap<String, String> {
    let Some(path) = known_hosts_path() else {
        return HashMap::new();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<HashMap<String, String>>(&text).ok())
        .unwrap_or_default()
}

fn save_known_host(key: &str, fingerprint: &str) -> Result<(), String> {
    let Some(path) = known_hosts_path() else {
        return Ok(());
    };
    let mut hosts = load_known_hosts();
    if hosts.get(key).map(|v| v.as_str()) == Some(fingerprint) {
        return Ok(());
    }
    hosts.insert(key.to_string(), fingerprint.to_string());
    let text = serde_json::to_string_pretty(&hosts)
        .map_err(|e| format!("序列化失败：{e}"))?;
    crate::atomic::write(&path, text.as_bytes())
        .map_err(|e| format!("保存失败：{e}"))
}

/// SFTP 连接（基于 russh + russh-sftp，纯 Rust）。
pub struct SftpRemote {
    handle: tokio::runtime::Handle,
    session: SftpSession,
    base: String,
}

impl SftpRemote {
    pub fn connect(profile: &ProfileSpec) -> Result<Self, String> {
        let port = if profile.port == 0 { 22 } else { profile.port };
        let address = format!("{}:{}", profile.host.trim(), port);
        let handle = runtime().handle().clone();
        let username = profile.username.clone();
        let password = profile.password.clone();
        let key_id = format!("{}:{}", profile.host.trim().to_lowercase(), port);
        let expected = load_known_hosts().get(&key_id).cloned();
        let seen = Arc::new(Mutex::new(None));
        let mismatch = Arc::new(AtomicBool::new(false));
        let known_first = expected.is_none();
        let seen_connect = seen.clone();
        let mismatch_connect = mismatch.clone();

        let session = handle.block_on(async move {
            let handler = SshHandler {
                expected,
                seen: seen_connect,
                mismatch: mismatch_connect.clone(),
            };
            let connect = async move {
                let config = Arc::new(client::Config::default());
                let mut ssh = match client::connect(config, address.as_str(), handler).await {
                    Ok(ssh) => ssh,
                    Err(error) => {
                        if mismatch_connect.load(Ordering::Relaxed) {
                            return Err("SFTP 主机密钥与之前记录不一致，已拒绝连接".to_string());
                        }
                        return Err(format!("SFTP 连接失败：{error}"));
                    }
                };
                let ok = ssh
                    .authenticate_password(username, password)
                    .await
                    .map_err(|e| format!("SFTP 认证失败：{e}"))?;
                if !ok {
                    return Err("SFTP 认证被拒绝".to_string());
                }
                let channel = ssh
                    .channel_open_session()
                    .await
                    .map_err(|e| format!("打开会话失败：{e}"))?;
                channel
                    .request_subsystem(true, "sftp")
                    .await
                    .map_err(|e| format!("请求 SFTP 子系统失败：{e}"))?;
                SftpSession::new(channel.into_stream())
                    .await
                    .map_err(|e| format!("初始化 SFTP 失败：{e}"))
            };
            match tokio::time::timeout(std::time::Duration::from_secs(20), connect).await {
                Ok(Ok(session)) => {
                    if known_first {
                        if let Ok(guard) = seen.lock() {
                            if let Some(fingerprint) = guard.as_deref() {
                                save_known_host(&key_id, fingerprint)?;
                            }
                        }
                    }
                    Ok(session)
                }
                Ok(Err(error)) => Err(error),
                Err(_) => Err("SFTP 连接超时".to_string()),
            }
        })?;

        Ok(SftpRemote {
            handle,
            session,
            base: normalize_base(&profile.base_path),
        })
    }

    fn full(&self, inner: &str) -> String {
        let base = self.base.trim_end_matches('/');
        if inner == "/" || inner.is_empty() {
            if base.is_empty() {
                "/".to_string()
            } else {
                base.to_string()
            }
        } else {
            format!("{}/{}", base, inner.trim_start_matches('/'))
        }
    }
}

fn to_modified(meta: &russh_sftp::client::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl RemoteFs for SftpRemote {
    fn test(&mut self) -> Result<(), String> {
        let path = self.full("/");
        self.handle
            .block_on(self.session.metadata(path))
            .map(|_| ())
            .map_err(|e| format!("SFTP 连接测试失败：{e}"))
    }

    fn list(&mut self, inner: &str) -> Result<Vec<RemoteEntry>, String> {
        let path = self.full(inner);
        let dir = self
            .handle
            .block_on(self.session.read_dir(path))
            .map_err(|e| format!("读取目录失败：{e}"))?;
        let mut out = Vec::new();
        for entry in dir {
            let meta = entry.metadata();
            let is_dir = meta.is_dir();
            out.push(RemoteEntry {
                name: entry.file_name(),
                is_dir,
                size: if is_dir { 0 } else { meta.len() },
                modified: to_modified(&meta),
            });
        }
        Ok(out)
    }

    fn stat(&mut self, inner: &str) -> Result<RemoteEntry, String> {
        let path = self.full(inner);
        let meta = self
            .handle
            .block_on(self.session.metadata(path))
            .map_err(|e| format!("获取信息失败：{e}"))?;
        let name = inner.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        let is_dir = meta.is_dir();
        Ok(RemoteEntry {
            name: if name.is_empty() {
                "/".into()
            } else {
                name.into()
            },
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            modified: to_modified(&meta),
        })
    }

    fn read(&mut self, inner: &str) -> Result<Vec<u8>, String> {
        let path = self.full(inner);
        self.handle
            .block_on(self.session.read(path))
            .map_err(|e| format!("下载失败：{e}"))
    }

    fn read_job(&mut self, inner: &str, job: Option<&Job>) -> Result<Vec<u8>, String> {
        let Some(job) = job else {
            return self.read(inner);
        };
        if job.is_cancelled() {
            return Err("已取消".into());
        }
        let path = self.full(inner);
        let size = self
            .handle
            .block_on(self.session.metadata(path.clone()))
            .map(|meta| meta.len())
            .unwrap_or(0);
        job.set_total_if_unknown(size);
        let mut file = self
            .handle
            .block_on(self.session.open(path))
            .map_err(|e| format!("下载失败：{e}"))?;
        let mut data = Vec::with_capacity(size as usize);
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = self
                .handle
                .block_on(file.read(&mut buffer))
                .map_err(|e| format!("读取失败：{e}"))?;
            if read == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..read]);
            job.add(read as u64);
            if job.is_cancelled() {
                return Err("已取消".into());
            }
        }
        Ok(data)
    }

    fn read_prefix(&mut self, inner: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
        if max_bytes == 0 {
            return self.read(inner);
        }
        let path = self.full(inner);
        let mut file = self
            .handle
            .block_on(self.session.open(path))
            .map_err(|e| format!("下载失败：{e}"))?;
        let mut data = Vec::with_capacity(max_bytes.min(1 << 20) as usize);
        let mut buffer = vec![0u8; 64 * 1024];
        while (data.len() as u64) < max_bytes {
            let want = (max_bytes - data.len() as u64).min(buffer.len() as u64) as usize;
            let read = self
                .handle
                .block_on(file.read(&mut buffer[..want]))
                .map_err(|e| format!("读取失败：{e}"))?;
            if read == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..read]);
        }
        Ok(data)
    }

    fn read_to_writer(
        &mut self,
        inner: &str,
        out: &mut dyn std::io::Write,
        job: Option<&Job>,
    ) -> Result<u64, String> {
        if job.map(|job| job.is_cancelled()).unwrap_or(false) {
            return Err("已取消".into());
        }
        let path = self.full(inner);
        let size = self
            .handle
            .block_on(self.session.metadata(path.clone()))
            .map(|meta| meta.len())
            .unwrap_or(0);
        if let Some(job) = job {
            job.set_total_if_unknown(size);
        }
        let mut file = self
            .handle
            .block_on(self.session.open(path))
            .map_err(|e| format!("下载失败：{e}"))?;
        let mut buffer = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            if let Some(job) = job {
                if job.is_cancelled() {
                    return Err("已取消".into());
                }
            }
            let read = self
                .handle
                .block_on(file.read(&mut buffer))
                .map_err(|e| format!("读取失败：{e}"))?;
            if read == 0 {
                break;
            }
            out.write_all(&buffer[..read])
                .map_err(|e| format!("写入缓存失败：{e}"))?;
            total += read as u64;
            if let Some(job) = job {
                job.add(read as u64);
            }
        }
        Ok(total)
    }

    fn write(&mut self, inner: &str, data: &[u8]) -> Result<(), String> {
        let path = self.full(inner);
        let session = &self.session;
        self.handle.block_on(async move {
            // `SftpSession::write` 只带 WRITE 标志，不会创建新文件或截断旧内容。
            let mut file = session
                .create(path)
                .await
                .map_err(|e| format!("上传失败：{e}"))?;
            file.write_all(data)
                .await
                .map_err(|e| format!("上传失败：{e}"))?;
            file.close()
                .await
                .map_err(|e| format!("上传失败：{e}"))
        })
    }

    fn mkdir(&mut self, inner: &str) -> Result<(), String> {
        let path = self.full(inner);
        self.handle
            .block_on(self.session.create_dir(path))
            .map_err(|e| format!("创建目录失败：{e}"))
    }

    fn remove(&mut self, inner: &str, is_dir: bool) -> Result<(), String> {
        let path = self.full(inner);
        let result = if is_dir {
            self.handle.block_on(self.session.remove_dir(path))
        } else {
            self.handle.block_on(self.session.remove_file(path))
        };
        result.map_err(|e| format!("删除失败：{e}"))
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        let from = self.full(from);
        let to = self.full(to);
        self.handle
            .block_on(self.session.rename(from, to))
            .map_err(|e| format!("重命名失败：{e}"))
    }
}
