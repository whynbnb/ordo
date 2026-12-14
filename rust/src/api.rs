use crate::jobs::Job;
use crate::model::{build_entry, FileEntry};
use serde::Deserialize;
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// 排序
// ---------------------------------------------------------------------------

/// 自然排序：`file2` 排在 `file10` 前面。
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ca), Some(cb)) => {
                if ca.is_ascii_digit() && cb.is_ascii_digit() {
                    let mut na = String::new();
                    while let Some(c) = ai.peek().copied() {
                        if c.is_ascii_digit() {
                            na.push(c);
                            ai.next();
                        } else {
                            break;
                        }
                    }
                    let mut nb = String::new();
                    while let Some(c) = bi.peek().copied() {
                        if c.is_ascii_digit() {
                            nb.push(c);
                            bi.next();
                        } else {
                            break;
                        }
                    }
                    let va: u128 = na.parse().unwrap_or(0);
                    let vb: u128 = nb.parse().unwrap_or(0);
                    match va.cmp(&vb) {
                        Ordering::Equal => match na.len().cmp(&nb.len()) {
                            Ordering::Equal => {}
                            other => return other,
                        },
                        other => return other,
                    }
                } else {
                    match ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase()) {
                        Ordering::Equal => {
                            ai.next();
                            bi.next();
                        }
                        other => return other,
                    }
                }
            }
        }
    }
}

fn sort_entries(entries: &mut [FileEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
}

// ---------------------------------------------------------------------------
// 基础操作
// ---------------------------------------------------------------------------

pub fn list_dir(path: &str) -> Result<Vec<FileEntry>, String> {
    let p = Path::new(path);
    if !p.exists() {
        return Err(format!("路径不存在：{path}"));
    }
    if !p.is_dir() {
        return Err(format!("不是文件夹：{path}"));
    }
    let rd = std::fs::read_dir(p).map_err(|e| format!("无法读取目录：{e}"))?;
    let mut out = Vec::new();
    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if let Ok(entry) = build_entry(&item.path(), name) {
            out.push(entry);
        }
    }
    sort_entries(&mut out);
    Ok(out)
}

pub fn stat(path: &str) -> Result<FileEntry, String> {
    let p = Path::new(path);
    if !p.exists() && std::fs::symlink_metadata(p).is_err() {
        return Err(format!("路径不存在：{path}"));
    }
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    build_entry(p, name).map_err(|e| e.to_string())
}

pub fn read_text(path: &str, max_bytes: u64) -> Result<Value, String> {
    let p = Path::new(path);
    let meta = std::fs::metadata(p).map_err(|e| format!("无法读取：{e}"))?;
    if meta.is_dir() {
        return Err("这是一个文件夹".into());
    }
    let size = meta.len();
    let limit = if max_bytes == 0 {
        size
    } else {
        max_bytes.min(size)
    };
    let mut f = std::fs::File::open(p).map_err(|e| format!("打开失败：{e}"))?;
    let mut buf = Vec::with_capacity(limit.min(1 << 20) as usize);
    Read::by_ref(&mut f)
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取失败：{e}"))?;
    let content = match std::str::from_utf8(&buf) {
        Ok(text) => text.to_string(),
        Err(error) if size > limit && error.error_len().is_none() => {
            // 截断点落在多字节字符中间时，退回到最后一个完整字符。
            std::str::from_utf8(&buf[..error.valid_up_to()])
                .map_err(|_| "不是文本文件（无法按 UTF-8 解码）".to_string())?
                .to_string()
        }
        Err(_) => return Err("不是文本文件（无法按 UTF-8 解码）".into()),
    };
    Ok(json!({
        "content": content,
        "truncated": size > limit,
        "size": size,
    }))
}

pub fn create_dir(path: &str) -> Result<FileEntry, String> {
    if Path::new(path).exists() {
        return Err("路径已存在".into());
    }
    std::fs::create_dir_all(path).map_err(|e| format!("创建失败：{e}"))?;
    stat(path)
}

pub fn create_file(path: &str) -> Result<FileEntry, String> {
    if Path::new(path).exists() {
        return Err("路径已存在".into());
    }
    if let Some(parent) = Path::new(path).parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建失败：{e}"))?;
    }
    std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("创建失败：{e}"))?;
    stat(path)
}

/// 创建符号链接（`link` 指向 `target`，target 可为相对或绝对路径）。
pub fn create_symlink(target: &str, link: &str) -> Result<FileEntry, String> {
    if target.is_empty() {
        return Err("链接目标为空".into());
    }
    if std::fs::symlink_metadata(link).is_ok() || Path::new(link).exists() {
        return Err("同名路径已存在".into());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).map_err(|e| format!("创建符号链接失败：{e}"))?;
    #[cfg(not(unix))]
    return Err("当前平台不支持符号链接".into());
    stat(link)
}

pub fn delete(paths: &[String]) -> Value {
    let mut deleted = 0u64;
    let mut errors: Vec<String> = Vec::new();
    for p in paths {
        let path = Path::new(p);
        let is_link = std::fs::symlink_metadata(path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let result = if path.is_dir() && !is_link {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        match result {
            Ok(_) => deleted += 1,
            Err(e) => errors.push(format!("{p}：{e}")),
        }
    }
    json!({ "deleted": deleted, "errors": errors })
}

pub fn rename(path: &str, new_name: &str) -> Result<FileEntry, String> {
    let src = Path::new(path);
    if new_name.is_empty()
        || new_name.contains('/')
        || new_name.contains('\0')
        || new_name == "."
        || new_name == ".."
    {
        return Err("名称无效".into());
    }
    let parent = src.parent().ok_or_else(|| "无法获取父目录".to_string())?;
    let dest = parent.join(new_name);
    if dest == src {
        return stat(path);
    }
    if path_exists(&dest) {
        return Err("同名文件已存在".into());
    }
    std::fs::rename(src, &dest).map_err(|e| format!("重命名失败：{e}"))?;
    build_entry(&dest, new_name.to_string()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// 复制 / 移动
// ---------------------------------------------------------------------------

fn cancelled_err() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "已取消")
}

/// 按原样复制一个符号链接（包括悬空链接），而不是跟随它。
fn copy_symlink(src: &Path, dest: &Path) -> std::io::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let target = std::fs::read_link(src)?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, dest)
    }
    #[cfg(not(unix))]
    {
        let _ = (target, dest);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "当前平台不支持符号链接",
        ))
    }
}

fn copy_file_chunked(src: &Path, dest: &Path, job: Option<&Job>) -> std::io::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut input = std::fs::File::open(src)?;
    let mut output = std::fs::File::create(dest)?;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        if let Some(job) = job {
            if job.is_cancelled() {
                return Err(cancelled_err());
            }
        }
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        output.write_all(&buffer[..read])?;
        if let Some(job) = job {
            job.add(read as u64);
        }
    }
    output.sync_all()?;
    Ok(())
}

fn copy_recursive(src: &Path, dest: &Path, job: Option<&Job>) -> std::io::Result<()> {
    if let Some(job) = job {
        if job.is_cancelled() {
            return Err(cancelled_err());
        }
    }
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        return copy_symlink(src, dest);
    }
    if meta.is_dir() {
        std::fs::create_dir_all(dest)?;
        for item in std::fs::read_dir(src)? {
            let item = item?;
            copy_recursive(&item.path(), &dest.join(item.file_name()), job)?;
        }
        Ok(())
    } else {
        copy_file_chunked(src, dest, job)
    }
}

/// 递归统计本地路径的字节数（用于进度总量）。
pub fn path_size(path: &str) -> u64 {
    let p = Path::new(path);
    let Ok(meta) = std::fs::symlink_metadata(p) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if !meta.is_dir() {
        return meta.len();
    }
    let mut total = 0u64;
    let mut stack = vec![p.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(reader) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in reader.flatten() {
            if let Ok(file_type) = item.file_type() {
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    stack.push(item.path());
                } else if let Ok(meta) = item.metadata() {
                    total += meta.len();
                }
            }
        }
    }
    total
}

/// 按需统计路径大小与文件 / 文件夹数量（用于「计算大小」）。
pub fn dir_size(path: &str) -> Result<Value, String> {
    let p = Path::new(path);
    let meta = std::fs::symlink_metadata(p).map_err(|e| format!("无法读取：{e}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Ok(json!({ "size": meta.len(), "files": 1, "dirs": 0 }));
    }
    let mut size = 0u64;
    let mut files = 0u64;
    let mut dirs = 0u64;
    let mut stack = vec![p.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(reader) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in reader.flatten() {
            let Ok(file_type) = item.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                dirs += 1;
                stack.push(item.path());
            } else if let Ok(meta) = item.metadata() {
                files += 1;
                size += meta.len();
            }
        }
    }
    Ok(json!({ "size": size, "files": files, "dirs": dirs }))
}

fn split_name(name: &str, is_dir: bool) -> (String, String) {
    if is_dir {
        return (name.to_string(), String::new());
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (name[..i].to_string(), name[i + 1..].to_string()),
        _ => (name.to_string(), String::new()),
    }
}

fn path_exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn unique_dest(dest_dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let candidate = dest_dir.join(name);
    if !path_exists(&candidate) {
        return candidate;
    }
    let (stem, ext) = split_name(name, is_dir);
    let mut i = 1u32;
    loop {
        let new_name = if ext.is_empty() {
            format!("{stem} ({i})")
        } else {
            format!("{stem} ({i}).{ext}")
        };
        let candidate = dest_dir.join(new_name);
        if !path_exists(&candidate) {
            return candidate;
        }
        i += 1;
    }
}

fn is_cross_device(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::CrossesDevices || error.raw_os_error() == Some(18)
}

/// 目标目录是否等于源目录或位于源目录内部（规范化后比较）。
fn dest_inside_source(src: &Path, dest_dir: &Path) -> bool {
    let Ok(src) = std::fs::canonicalize(src) else {
        return false;
    };
    let Ok(dest) = std::fs::canonicalize(dest_dir) else {
        return false;
    };
    dest == src || dest.starts_with(&src)
}

fn remove_path(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

fn transfer(sources: &[String], dest: &str, is_move: bool, job: Option<&Job>) -> Value {
    let dest_dir = Path::new(dest);
    if !dest_dir.is_dir() {
        return json!({ "done": 0, "errors": ["目标不是文件夹"], "completed": [] });
    }

    let mut done = 0u64;
    let mut errors: Vec<String> = Vec::new();
    let mut completed: Vec<String> = Vec::new();

    for src_str in sources {
        if let Some(job) = job {
            if job.is_cancelled() {
                errors.push("已取消".into());
                break;
            }
        }
        let src = Path::new(src_str);
        if !src.exists() && std::fs::symlink_metadata(src).is_err() {
            errors.push(format!("{src_str}：源不存在"));
            continue;
        }
        if let Some(parent) = src.parent() {
            if is_move && parent == dest_dir {
                errors.push(format!("{src_str}：源与目标在同一目录"));
                continue;
            }
        }
        let meta = match std::fs::symlink_metadata(src) {
            Ok(meta) => meta,
            Err(e) => {
                errors.push(format!("{src_str}：{e}"));
                continue;
            }
        };
        let src_is_dir = meta.is_dir();
        if src_is_dir && dest_inside_source(src, dest_dir) {
            errors.push(format!("{src_str}：目标不能位于源目录内部"));
            continue;
        }
        let base_name = match src.file_name() {
            Some(n) => n.to_string_lossy().into_owned(),
            None => {
                errors.push(format!("{src_str}：无法获取名称"));
                continue;
            }
        };
        let src_size = path_size(src_str);
        let target = unique_dest(dest_dir, &base_name, src_is_dir);

        let staged_copy = || -> std::io::Result<()> {
            let stage = crate::atomic::temp_sibling(dest_dir);
            match copy_recursive(src, &stage, job) {
                Ok(()) => {
                    if let Some(job) = job {
                        if job.is_cancelled() {
                            let _ = remove_path(&stage);
                            return Err(cancelled_err());
                        }
                    }
                    if let Err(error) = std::fs::rename(&stage, &target) {
                        let _ = remove_path(&stage);
                        return Err(error);
                    }
                    Ok(())
                }
                Err(error) => {
                    let _ = remove_path(&stage);
                    Err(error)
                }
            }
        };
        let result = if is_move {
            match std::fs::rename(src, &target) {
                Ok(_) => {
                    if let Some(job) = job {
                        job.add(src_size);
                    }
                    Ok(())
                }
                // 仅跨文件系统时退化为复制 + 删除；复制先落到临时路径，失败/取消不留半成品。
                Err(e) if is_cross_device(&e) => staged_copy().and_then(|_| {
                    remove_path(src).map_err(|remove_error| {
                        let _ = remove_path(&target);
                        remove_error
                    })
                }),
                Err(e) => Err(e),
            }
        } else {
            staged_copy()
        };

        match result {
            Ok(_) => {
                done += 1;
                completed.push(src_str.clone());
            }
            Err(e) => errors.push(format!("{src_str}：{e}")),
        }
    }

    json!({ "done": done, "errors": errors, "completed": completed })
}

pub fn copy(sources: &[String], dest: &str, job: Option<&Job>) -> Value {
    transfer(sources, dest, false, job)
}

pub fn move_entries(sources: &[String], dest: &str, job: Option<&Job>) -> Value {
    transfer(sources, dest, true, job)
}

// ---------------------------------------------------------------------------
// 搜索
// ---------------------------------------------------------------------------

pub fn search(root: &str, query: &str, limit: usize) -> Result<Value, String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Ok(json!({ "entries": [], "truncated": false, "scanned": 0 }));
    }
    let start = Path::new(root);
    if !start.is_dir() {
        return Err("搜索起点不是文件夹".into());
    }

    let mut results: Vec<FileEntry> = Vec::new();
    let mut stack: Vec<PathBuf> = vec![start.to_path_buf()];
    let mut scanned: u64 = 0;
    let mut truncated = false;

    while let Some(dir) = stack.pop() {
        if results.len() >= limit {
            truncated = true;
            break;
        }
        let rd = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for item in rd.flatten() {
            scanned += 1;
            let name = item.file_name().to_string_lossy().into_owned();
            let path = item.path();
            let is_dir = item.file_type().map(|t| t.is_dir()).unwrap_or(false);

            if name.to_lowercase().contains(&q) {
                if let Ok(entry) = build_entry(&path, name) {
                    results.push(entry);
                }
                if results.len() >= limit {
                    truncated = true;
                    break;
                }
            }
            if is_dir {
                stack.push(path);
            }
        }
    }

    sort_entries(&mut results);
    Ok(json!({ "entries": results, "truncated": truncated, "scanned": scanned }))
}

// ---------------------------------------------------------------------------
// 带过滤 / 内容匹配的搜索
// ---------------------------------------------------------------------------

/// 搜索过滤条件（由界面传入 JSON）。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SearchFilter {
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub min_size: u64,
    #[serde(default)]
    pub max_size: u64,
    /// 修改时间下限 / 上限（Unix 秒，0 表示不限）。
    #[serde(default)]
    pub after: i64,
    #[serde(default)]
    pub before: i64,
    /// 扩展名白名单（不含点，大小写不敏感）。
    #[serde(default)]
    pub extensions: Vec<String>,
    /// `any` / `file` / `dir`。
    #[serde(default)]
    pub kind: String,
    /// 是否搜索文件内容。
    #[serde(default)]
    pub content: bool,
    /// 内容搜索的单文件大小上限（0 使用默认 2MB）。
    #[serde(default)]
    pub content_max: u64,
    #[serde(default)]
    pub skip_hidden: bool,
}

impl SearchFilter {
    pub fn limit(&self) -> usize {
        if self.limit == 0 {
            500
        } else {
            self.limit
        }
    }

    pub fn content_max(&self) -> u64 {
        if self.content_max == 0 {
            2 * 1024 * 1024
        } else {
            self.content_max
        }
    }

    /// 是否没有任何过滤条件。
    pub fn is_default(&self) -> bool {
        self.min_size == 0
            && self.max_size == 0
            && self.after == 0
            && self.before == 0
            && self.extensions.is_empty()
            && (self.kind.is_empty() || self.kind == "any")
            && !self.content
            && !self.skip_hidden
    }

    pub fn passes(&self, entry: &FileEntry) -> bool {
        if self.kind == "file" && entry.is_dir {
            return false;
        }
        if self.kind == "dir" && !entry.is_dir {
            return false;
        }
        if self.skip_hidden && entry.hidden {
            return false;
        }
        if entry.is_dir {
            if self.min_size > 0 || self.max_size > 0 {
                return false;
            }
        } else {
            if self.min_size > 0 && entry.size < self.min_size {
                return false;
            }
            if self.max_size > 0 && entry.size > self.max_size {
                return false;
            }
        }
        if self.after > 0 && entry.modified < self.after {
            return false;
        }
        if self.before > 0 && entry.modified > self.before {
            return false;
        }
        if !self.extensions.is_empty() {
            if entry.is_dir {
                return false;
            }
            let ext = entry.extension.to_ascii_lowercase();
            if !self
                .extensions
                .iter()
                .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(&ext))
            {
                return false;
            }
        }
        true
    }
}

pub(crate) fn is_text_name(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "log"
            | "json"
            | "xml"
            | "csv"
            | "yaml"
            | "yml"
            | "ini"
            | "conf"
            | "toml"
            | "properties"
            | "html"
            | "htm"
            | "css"
            | "js"
            | "ts"
            | "jsx"
            | "tsx"
            | "rs"
            | "kt"
            | "java"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "py"
            | "sh"
            | "bat"
            | "gradle"
            | "srt"
            | "vtt"
    )
}

fn content_contains(path: &Path, needle: &str, max: u64) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    if bytes.len() as u64 > max {
        return false;
    }
    String::from_utf8_lossy(&bytes)
        .to_lowercase()
        .contains(needle)
}

pub fn search_filtered(root: &str, query: &str, filter: &SearchFilter) -> Result<Value, String> {
    let q = query.trim().to_lowercase();
    let limit = filter.limit();
    if q.is_empty() && filter.is_default() {
        return Ok(json!({ "entries": [], "truncated": false, "scanned": 0, "content": false }));
    }
    let start = Path::new(root);
    if !start.is_dir() {
        return Err("搜索起点不是文件夹".into());
    }

    let content_max = filter.content_max();
    let mut results: Vec<FileEntry> = Vec::new();
    let mut stack: Vec<PathBuf> = vec![start.to_path_buf()];
    let mut scanned: u64 = 0;
    let mut truncated = false;
    let mut content_hit = false;

    while let Some(dir) = stack.pop() {
        if results.len() >= limit || scanned >= 200_000 {
            truncated = true;
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in rd.flatten() {
            scanned += 1;
            let name = item.file_name().to_string_lossy().into_owned();
            let path = item.path();
            let is_dir = item.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let Ok(entry) = build_entry(&path, name.clone()) else {
                continue;
            };

            let mut hit = q.is_empty() || name.to_lowercase().contains(&q);
            if !hit
                && filter.content
                && !is_dir
                && entry.size <= content_max
                && is_text_name(&entry.name)
                && content_contains(&path, &q, content_max)
            {
                hit = true;
                content_hit = true;
            }
            if hit && filter.passes(&entry) {
                results.push(entry);
                if results.len() >= limit {
                    truncated = true;
                    break;
                }
            }
            if is_dir && !(filter.skip_hidden && name.starts_with('.')) {
                stack.push(path);
            }
        }
    }

    sort_entries(&mut results);
    Ok(json!({
        "entries": results,
        "truncated": truncated,
        "scanned": scanned,
        "content": content_hit,
    }))
}

// ---------------------------------------------------------------------------
// 文件读写（二进制）
// ---------------------------------------------------------------------------

pub fn read_bytes(path: &str) -> Result<Vec<u8>, String> {
    let p = Path::new(path);
    let meta = std::fs::metadata(p).map_err(|e| format!("无法读取：{e}"))?;
    if meta.is_dir() {
        return Err("这是一个文件夹".into());
    }
    std::fs::read(p).map_err(|e| format!("读取失败：{e}"))
}

/// 读取文件前 `max_bytes` 字节（0 表示完整读取）。
pub fn read_bytes_prefix(path: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    if max_bytes == 0 {
        return read_bytes(path);
    }
    let p = Path::new(path);
    let meta = std::fs::metadata(p).map_err(|e| format!("无法读取：{e}"))?;
    if meta.is_dir() {
        return Err("这是一个文件夹".into());
    }
    let file = std::fs::File::open(p).map_err(|e| format!("打开失败：{e}"))?;
    let mut data = Vec::with_capacity(max_bytes.min(1 << 20) as usize);
    Read::take(file, max_bytes)
        .read_to_end(&mut data)
        .map_err(|e| format!("读取失败：{e}"))?;
    Ok(data)
}

pub fn write_bytes(path: &str, bytes: &[u8]) -> Result<FileEntry, String> {
    let p = Path::new(path);
    if p.is_dir() {
        return Err("目标是文件夹".into());
    }
    crate::atomic::write(p, bytes).map_err(|e| format!("写入失败：{e}"))?;
    stat(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_text_truncates_on_utf8_boundary() {
        let dir = std::env::temp_dir().join(format!("ordo_utf8_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cn.txt");
        // 每个字 3 字节，截断到 5 字节会落在第二个字中间。
        std::fs::write(&file, "中文测试").unwrap();
        let value = read_text(&file.to_string_lossy(), 5).unwrap();
        assert_eq!(value["content"], "中");
        assert_eq!(value["truncated"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dir_size_counts_files_and_dirs() {
        let dir = std::env::temp_dir().join(format!("ordo_dsize_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.bin"), vec![1u8; 100]).unwrap();
        std::fs::write(dir.join("sub/b.bin"), vec![2u8; 50]).unwrap();

        let value = dir_size(&dir.to_string_lossy()).unwrap();
        assert_eq!(value["size"], 150);
        assert_eq!(value["files"], 2);
        assert_eq!(value["dirs"], 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_into_same_dir_and_reject_descendant() {
        let dir = std::env::temp_dir().join(format!("ordo_copy_same_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        std::fs::write(dir.join("folder/a.txt"), b"a").unwrap();

        // 同目录复制自动改名，而不是报错。
        let copied = copy(
            &[dir.join("folder/a.txt").to_string_lossy().into_owned()],
            dir.join("folder").to_string_lossy().as_ref(),
            None,
        );
        assert_eq!(copied["done"], 1);
        assert!(dir.join("folder/a (1).txt").exists());

        // 复制目录到自身子目录必须被拒绝，不能无限递归。
        let nested = dir.join("folder/inner");
        std::fs::create_dir_all(&nested).unwrap();
        let bad = copy(
            &[dir.join("folder").to_string_lossy().into_owned()],
            nested.to_string_lossy().as_ref(),
            None,
        );
        assert_eq!(bad["done"], 0);
        assert!(!bad["errors"].as_array().unwrap().is_empty());
        assert!(!nested.join("folder").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn copy_preserves_symlinks() {
        let dir = std::env::temp_dir().join(format!("ordo_copy_link_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("dst")).unwrap();
        std::fs::write(dir.join("src/a.txt"), b"a").unwrap();
        std::os::unix::fs::symlink("a.txt", dir.join("src/link.txt")).unwrap();

        let copied = copy(
            &[dir.join("src").to_string_lossy().into_owned()],
            dir.join("dst").to_string_lossy().as_ref(),
            None,
        );
        assert_eq!(copied["done"], 1);
        let link = dir.join("dst/src/link.txt");
        assert!(std::fs::symlink_metadata(&link).is_ok());
        assert_eq!(std::fs::read_link(&link).unwrap().to_string_lossy(), "a.txt");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn creates_symlink() {
        let dir = std::env::temp_dir().join(format!("ordo_symlink_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("target.txt");
        std::fs::write(&target, b"hi").unwrap();
        let link = dir.join("link.txt");

        let entry = create_symlink(&target.to_string_lossy(), &link.to_string_lossy()).unwrap();
        assert!(entry.is_symlink);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
