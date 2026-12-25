use super::{normalize_base, ProfileSpec, RemoteEntry, RemoteFs};
use crate::jobs::Job;
use std::io::{Cursor, Read, Write};
use suppaftp::types::FileType;
use suppaftp::{FtpStream, Mode};

pub struct FtpRemote {
    stream: FtpStream,
    base: String,
}

impl FtpRemote {
    pub fn connect(profile: &ProfileSpec) -> Result<Self, String> {
        use std::net::ToSocketAddrs;
        use std::time::Duration;
        let port = if profile.port == 0 { 21 } else { profile.port };
        let address = format!("{}:{}", profile.host, port);
        let addr = address
            .to_socket_addrs()
            .map_err(|e| format!("FTP 连接失败：{e}"))?
            .next()
            .ok_or_else(|| "FTP 连接失败：无法解析地址".to_string())?;
        let mut stream = FtpStream::connect_timeout(addr, Duration::from_secs(15))
            .map_err(|e| format!("FTP 连接失败：{e}"))?;
        let _ = stream
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(60)));
        let _ = stream
            .get_ref()
            .set_write_timeout(Some(Duration::from_secs(60)));
        // 数据连接默认的 TcpStream 没有超时；锁屏 / 断网后可能永久阻塞在
        // 网络工作线程上，导致所有远程操作（包括刷新）都卡死。
        let connect_timeout = Duration::from_secs(15);
        let io_timeout = Duration::from_secs(60);
        stream = stream.passive_stream_builder(move |addr| {
            let data = std::net::TcpStream::connect_timeout(&addr, connect_timeout)
                .map_err(suppaftp::FtpError::ConnectionError)?;
            let _ = data.set_read_timeout(Some(io_timeout));
            let _ = data.set_write_timeout(Some(io_timeout));
            Ok(data)
        });
        let user = if profile.username.is_empty() {
            "anonymous"
        } else {
            profile.username.as_str()
        };
        let password = if profile.username.is_empty() {
            "anonymous"
        } else {
            profile.password.as_str()
        };
        stream
            .login(user, password)
            .map_err(|e| format!("FTP 登录失败：{e}"))?;
        stream.set_mode(Mode::Passive);
        stream
            .transfer_type(FileType::Binary)
            .map_err(|e| format!("FTP 设置传输模式失败：{e}"))?;
        Ok(FtpRemote {
            stream,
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
            format!("{base}/{}", inner.trim_start_matches('/'))
        }
    }

    fn entries(&mut self, inner: &str) -> Result<Vec<RemoteEntry>, String> {
        let path = self.full(inner);
        let target = if path.is_empty() {
            None
        } else {
            Some(path.as_str())
        };

        match self.stream.mlsd(target) {
            Ok(lines) => {
                let mut out = Vec::new();
                for line in lines {
                    if let Some(entry) = parse_mlsd(&line) {
                        out.push(entry);
                    }
                }
                Ok(out)
            }
            Err(_) => {
                // 服务器不支持 MLSD 时退回普通 LIST。
                let lines = self
                    .stream
                    .list(target)
                    .map_err(|e| format!("读取目录失败：{e}"))?;
                Ok(lines.iter().filter_map(|l| parse_list(l)).collect())
            }
        }
    }
}

impl RemoteFs for FtpRemote {
    fn test(&mut self) -> Result<(), String> {
        self.stream
            .noop()
            .map_err(|e| format!("FTP 连接测试失败：{e}"))
    }

    fn list(&mut self, inner: &str) -> Result<Vec<RemoteEntry>, String> {
        self.entries(inner)
    }

    fn stat(&mut self, inner: &str) -> Result<RemoteEntry, String> {
        if inner == "/" || inner.is_empty() {
            return Ok(RemoteEntry {
                name: "/".into(),
                is_dir: true,
                size: 0,
                modified: 0,
            });
        }
        let parent = super::parent_inner(inner);
        let name = inner.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        let entries = self.entries(&parent)?;
        entries
            .into_iter()
            .find(|e| e.name == name)
            .ok_or_else(|| format!("找不到：{name}"))
    }

    fn read(&mut self, inner: &str) -> Result<Vec<u8>, String> {
        let path = self.full(inner);
        let cursor = self
            .stream
            .retr_as_buffer(&path)
            .map_err(|e| format!("下载失败：{e}"))?;
        Ok(cursor.into_inner())
    }

    fn read_job(&mut self, inner: &str, job: Option<&Job>) -> Result<Vec<u8>, String> {
        let Some(job) = job else {
            return self.read(inner);
        };
        if job.is_cancelled() {
            return Err("已取消".into());
        }
        let path = self.full(inner);
        if let Ok(size) = self.stream.size(&path) {
            job.set_total_if_unknown(size as u64);
        }
        let mut transfer = self
            .stream
            .retr_as_stream(&path)
            .map_err(|e| format!("下载失败：{e}"))?;
        let mut data = Vec::new();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = transfer
                .read(&mut buffer)
                .map_err(|e| format!("读取失败：{e}"))?;
            if read == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..read]);
            job.add(read as u64);
            if job.is_cancelled() {
                let _ = transfer.finish();
                return Err("已取消".into());
            }
        }
        transfer
            .finish()
            .map_err(|e| format!("下载失败：{e}"))?;
        Ok(data)
    }

    fn read_prefix(&mut self, inner: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
        if max_bytes == 0 {
            return self.read(inner);
        }
        let path = self.full(inner);
        let mut transfer = self
            .stream
            .retr_as_stream(&path)
            .map_err(|e| format!("下载失败：{e}"))?;
        let mut data = Vec::with_capacity(max_bytes.min(1 << 20) as usize);
        let mut buffer = [0u8; 64 * 1024];
        while (data.len() as u64) < max_bytes {
            let want = (max_bytes - data.len() as u64).min(buffer.len() as u64) as usize;
            let read = transfer
                .read(&mut buffer[..want])
                .map_err(|e| format!("读取失败：{e}"))?;
            if read == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..read]);
        }
        let _ = transfer.finish();
        Ok(data)
    }

    fn read_to_writer(
        &mut self,
        inner: &str,
        out: &mut dyn Write,
        job: Option<&Job>,
    ) -> Result<u64, String> {
        if job.map(|job| job.is_cancelled()).unwrap_or(false) {
            return Err("已取消".into());
        }
        let path = self.full(inner);
        if let Some(job) = job {
            if let Ok(size) = self.stream.size(&path) {
                job.set_total_if_unknown(size as u64);
            }
        }
        let mut transfer = self
            .stream
            .retr_as_stream(&path)
            .map_err(|e| format!("下载失败：{e}"))?;
        let mut buffer = [0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            if let Some(job) = job {
                if job.is_cancelled() {
                    let _ = transfer.finish();
                    return Err("已取消".into());
                }
            }
            let read = transfer
                .read(&mut buffer)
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
        transfer
            .finish()
            .map_err(|e| format!("下载失败：{e}"))?;
        Ok(total)
    }

    fn write(&mut self, inner: &str, data: &[u8]) -> Result<(), String> {
        let path = self.full(inner);
        let mut reader = Cursor::new(data);
        self.stream
            .put_file(&path, &mut reader)
            .map_err(|e| format!("上传失败：{e}"))?;
        Ok(())
    }

    fn mkdir(&mut self, inner: &str) -> Result<(), String> {
        let path = self.full(inner);
        self.stream
            .mkdir(&path)
            .map_err(|e| format!("创建目录失败：{e}"))
    }

    fn remove(&mut self, inner: &str, is_dir: bool) -> Result<(), String> {
        let path = self.full(inner);
        if is_dir {
            self.stream
                .rmdir(&path)
                .map_err(|e| format!("删除目录失败：{e}"))
        } else {
            self.stream.rm(&path).map_err(|e| format!("删除失败：{e}"))
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        let from = self.full(from);
        let to = self.full(to);
        self.stream
            .rename(&from, &to)
            .map_err(|e| format!("重命名失败：{e}"))
    }
}

fn parse_mlsd(line: &str) -> Option<RemoteEntry> {
    let space = line.find(' ')?;
    let facts = &line[..space];
    let name = line[space + 1..].trim_end();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    let mut is_dir = false;
    let mut size = 0u64;
    let mut modified = 0i64;
    for fact in facts.split(';') {
        let Some((key, value)) = fact.split_once('=') else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "type" => match value.trim().to_ascii_lowercase().as_str() {
                "dir" => is_dir = true,
                "cdir" | "pdir" => return None,
                _ => {}
            },
            "size" => size = value.trim().parse().unwrap_or(0),
            "modify" => modified = parse_ftp_time(value.trim()),
            _ => {}
        }
    }
    Some(RemoteEntry {
        name: name.to_string(),
        is_dir,
        size: if is_dir { 0 } else { size },
        modified,
    })
}

fn parse_list(line: &str) -> Option<RemoteEntry> {
    let first = line.as_bytes().first().copied()?;
    if first != b'd' && first != b'-' && first != b'l' {
        return None;
    }
    let is_dir = first == b'd';

    // 跳过前 8 个字段（权限/链接/属主/属组/大小/月/日/时间），剩下的是文件名。
    let mut rest = line;
    for _ in 0..8 {
        rest = rest.trim_start();
        let end = rest.find(char::is_whitespace)?;
        rest = &rest[end..];
    }
    let name = rest.trim();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }

    let tokens: Vec<&str> = line.split_whitespace().collect();
    let size = tokens
        .get(4)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    Some(RemoteEntry {
        name: name.to_string(),
        is_dir,
        size: if is_dir { 0 } else { size },
        modified: 0,
    })
}

/// 解析 `YYYYMMDDHHMMSS[.sss]`。
fn parse_ftp_time(value: &str) -> i64 {
    if value.len() < 14 {
        return 0;
    }
    let num = |a: usize, b: usize| value.get(a..b).and_then(|s| s.parse::<i64>().ok());
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        num(0, 4),
        num(4, 6),
        num(6, 8),
        num(8, 10),
        num(10, 12),
        num(12, 14),
    ) else {
        return 0;
    };
    days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let adjusted_month = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * adjusted_month + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
