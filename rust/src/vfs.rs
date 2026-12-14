//! 统一文件系统门面：本地路径与远程 URI（`ftp://` / `webdav://` / `smb://`）
//! 走同一套接口，远程部分全部由 Rust 实现。

use crate::api;
use crate::jobs::Job;
use crate::model::FileEntry;
use crate::privileged;
use crate::remote::{self, RemoteEntry};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;

fn is_remote(path: &str) -> bool {
    remote::is_remote(path)
}

fn join_uri(base: &str, name: &str) -> String {
    if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

fn remote_file_entry(scheme: &str, id: &str, inner: &str, entry: RemoteEntry) -> FileEntry {
    let child_inner = remote::join_inner(inner, &entry.name);
    FileEntry {
        name: entry.name.clone(),
        path: remote::make_path(scheme, id, &child_inner),
        is_dir: entry.is_dir,
        is_symlink: false,
        hidden: entry.name.starts_with('.'),
        size: entry.size,
        modified: entry.modified,
        created: 0,
        extension: if entry.is_dir {
            String::new()
        } else {
            remote::extension_of(&entry.name)
        },
        readable: true,
        writable: true,
    }
}

pub fn list(path: &str) -> Result<Vec<FileEntry>, String> {
    match remote::parse(path) {
        Some((scheme, id, inner)) => {
            let entries = remote::list(&id, &inner)?;
            Ok(entries
                .into_iter()
                .map(|e| remote_file_entry(&scheme, &id, &inner, e))
                .collect())
        }
        None => {
            if privileged::should_route(path) {
                privileged::list(path)
            } else {
                api::list_dir(path)
            }
        }
    }
}

pub fn stat(path: &str) -> Result<FileEntry, String> {
    match remote::parse(path) {
        Some((scheme, id, inner)) => {
            let entry = remote::stat(&id, &inner)?;
            let mut result = remote_file_entry(&scheme, &id, &inner, entry);
            result.path = remote::make_path(&scheme, &id, &inner);
            Ok(result)
        }
        None => {
            if privileged::should_route(path) {
                privileged::stat(path)
            } else {
                api::stat(path)
            }
        }
    }
}

pub fn exists(path: &str) -> bool {
    stat(path).is_ok()
}

pub fn read(path: &str) -> Result<Vec<u8>, String> {
    match remote::parse(path) {
        Some((_, id, inner)) => remote::read(&id, &inner),
        None => {
            if privileged::should_route(path) {
                privileged::read(path)
            } else {
                api::read_bytes(path)
            }
        }
    }
}

pub(crate) fn read_prefix(path: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    match remote::parse(path) {
        Some((_, id, inner)) => remote::read_prefix(&id, &inner, max_bytes),
        None => {
            if privileged::should_route(path) {
                privileged::read_prefix(path, max_bytes)
            } else {
                api::read_bytes_prefix(path, max_bytes)
            }
        }
    }
}

/// 读取文件，并把进度写入 `job_id` 对应的任务（0 表示不跟踪）。
pub fn read_job(path: &str, job_id: u64) -> Result<Vec<u8>, String> {
    match remote::parse(path) {
        Some((_, id, inner)) => remote::read_job(&id, &inner, job_id),
        None => {
            let data = read(path)?;
            if let Some(job) = crate::jobs::get(job_id) {
                job.add(data.len() as u64);
            }
            Ok(data)
        }
    }
}

pub fn write(path: &str, data: &[u8]) -> Result<FileEntry, String> {
    match remote::parse(path) {
        Some((_, id, inner)) => {
            remote::write(&id, &inner, data)?;
            stat(path)
        }
        None => {
            if privileged::should_route(path) {
                privileged::write(path, data)
            } else {
                api::write_bytes(path, data)
            }
        }
    }
}

pub fn create_dir(path: &str) -> Result<FileEntry, String> {
    match remote::parse(path) {
        Some((_, id, inner)) => {
            remote::mkdir(&id, &inner)?;
            stat(path)
        }
        None => {
            if privileged::should_route(path) {
                privileged::create_dir(path)
            } else {
                api::create_dir(path)
            }
        }
    }
}

pub fn create_file(path: &str) -> Result<FileEntry, String> {
    match remote::parse(path) {
        Some((_, id, inner)) => {
            if remote::stat(&id, &inner).is_ok() {
                return Err("路径已存在".into());
            }
            remote::write(&id, &inner, &[])?;
            stat(path)
        }
        None => {
            if privileged::should_route(path) {
                privileged::create_file(path)
            } else {
                api::create_file(path)
            }
        }
    }
}

pub fn read_text(path: &str, max_bytes: u64) -> Result<Value, String> {
    if let Some((_, id, inner)) = remote::parse(path) {
        let data = remote::read_prefix(&id, &inner, max_bytes)?;
        let size = if max_bytes == 0 || (data.len() as u64) < max_bytes {
            data.len() as u64
        } else {
            crate::vfs::stat(path).map(|entry| entry.size).unwrap_or(data.len() as u64)
        };
        let limit = if max_bytes == 0 {
            data.len()
        } else {
            (max_bytes as usize).min(data.len())
        };
        let boundary = floor_char_boundary(&data, limit);
        let content = std::str::from_utf8(&data[..boundary])
            .map_err(|_| "不是文本文件（无法按 UTF-8 解码）".to_string())?;
        return Ok(json!({
            "content": content,
            "truncated": size > boundary as u64,
            "size": size,
        }));
    }
    if privileged::should_route(path) {
        let data = privileged::read_prefix(path, max_bytes)?;
        let size = if max_bytes == 0 || (data.len() as u64) < max_bytes {
            data.len() as u64
        } else {
            privileged::stat(path).map(|entry| entry.size).unwrap_or(data.len() as u64)
        };
        let limit = if max_bytes == 0 {
            data.len()
        } else {
            (max_bytes as usize).min(data.len())
        };
        let boundary = floor_char_boundary(&data, limit);
        let content = std::str::from_utf8(&data[..boundary])
            .map_err(|_| "不是文本文件（无法按 UTF-8 解码）".to_string())?;
        return Ok(json!({
            "content": content,
            "truncated": size > boundary as u64,
            "size": size,
        }));
    }
    api::read_text(path, max_bytes)
}

pub fn write_text(path: &str, content: &str) -> Result<FileEntry, String> {
    write(path, content.as_bytes())
}

fn remove_remote_recursive(id: &str, inner: &str, is_dir: bool) -> Result<(), String> {
    if is_dir {
        for entry in remote::list(id, inner)? {
            let child = if inner == "/" || inner.is_empty() {
                format!("/{}", entry.name)
            } else {
                format!("{}/{}", inner.trim_end_matches('/'), entry.name)
            };
            remove_remote_recursive(id, &child, entry.is_dir)?;
        }
    }
    remote::remove(id, inner, is_dir)
}

pub fn remove_one(path: &str) -> Result<(), String> {
    match remote::parse(path) {
        Some((_, id, inner)) => {
            let entry = remote::stat(&id, &inner)?;
            remove_remote_recursive(&id, &inner, entry.is_dir)
        }
        None => {
            if privileged::should_route(path) {
                privileged::delete_one(path)
            } else {
                let result = api::delete(&[path.to_string()]);
                if result["errors"]
                    .as_array()
                    .map(|a| a.is_empty())
                    .unwrap_or(true)
                {
                    Ok(())
                } else {
                    Err(result["errors"][0]
                        .as_str()
                        .unwrap_or("删除失败")
                        .to_string())
                }
            }
        }
    }
}

pub fn rename(path: &str, new_name: &str) -> Result<FileEntry, String> {
    if new_name.is_empty()
        || new_name.contains('/')
        || new_name.contains('\0')
        || new_name == "."
        || new_name == ".."
    {
        return Err("名称无效".into());
    }

    let src_remote = remote::parse(path);
    let dest = match &src_remote {
        Some((scheme, id, inner)) => {
            let parent = remote::parent_inner(inner);
            let child = remote::join_inner(&parent, new_name);
            remote::make_path(scheme, id, &child)
        }
        None => {
            let parent = Path::new(path).parent().unwrap_or_else(|| Path::new("/"));
            parent.join(new_name).to_string_lossy().into_owned()
        }
    };

    let dest_remote = remote::parse(&dest);
    match (&src_remote, &dest_remote) {
        (Some((s1, id1, inner1)), Some((s2, id2, inner2))) if s1 == s2 && id1 == id2 => {
            remote::rename(id1, inner1, inner2)?;
        }
        (None, None) => {
            if privileged::should_route(path) {
                return privileged::rename(path, new_name);
            }
            return api::rename(path, new_name);
        }
        _ => {
            copy_entry(path, &dest, None)?;
            remove_one(path)?;
        }
    }
    stat(&dest)
}

fn copy_entry(source: &str, dest: &str, job: Option<&Job>) -> Result<(), String> {
    if let Some(job) = job {
        if job.is_cancelled() {
            return Err("已取消".into());
        }
    }
    let meta = stat(source)?;
    if meta.is_symlink {
        // 不跟随符号链接，避免循环递归或把源目录之外的内容复制到远程。
        return Err("网络位置不支持复制符号链接".into());
    }
    if meta.is_dir {
        ensure_dir(dest)?;
        for child in list(source)? {
            let target = join_uri(dest, &child.name);
            copy_entry(&child.path, &target, job)?;
        }
    } else {
        if !is_remote(source) && !is_remote(dest) && (privileged::should_route(source) || privileged::should_route(dest))
        {
            let size = stat(source).map(|entry| entry.size).unwrap_or(0);
            privileged::copy_file(source, dest)?;
            if let Some(job) = job {
                job.add(size);
            }
        } else {
            let data = match job {
                Some(job) => read_job(source, job.id())?,
                None => read(source)?,
            };
            write(dest, &data)?;
        }
    }
    Ok(())
}

fn ensure_dir(path: &str) -> Result<(), String> {
    match create_dir(path) {
        Ok(_) => Ok(()),
        Err(e) => {
            if exists(path) {
                Ok(())
            } else {
                Err(e)
            }
        }
    }
}

fn unique_target(dir: &str, name: &str, is_dir: bool) -> String {
    let candidate = join_uri(dir, name);
    if !exists(&candidate) {
        return candidate;
    }
    let (stem, ext) = split_name(name, is_dir);
    let mut index = 1u32;
    loop {
        let new_name = if ext.is_empty() {
            format!("{stem} ({index})")
        } else {
            format!("{stem} ({index}).{ext}")
        };
        let candidate = join_uri(dir, &new_name);
        if !exists(&candidate) {
            return candidate;
        }
        index += 1;
    }
}

fn split_name(name: &str, is_dir: bool) -> (String, String) {
    if is_dir {
        return (name.to_string(), String::new());
    }
    match name.rfind('.') {
        Some(index) if index > 0 => (name[..index].to_string(), name[index + 1..].to_string()),
        _ => (name.to_string(), String::new()),
    }
}

fn source_size(source: &str) -> u64 {
    if let Some((_, id, inner)) = remote::parse(source) {
        remote::stat(&id, &inner)
            .map(|entry| if entry.is_dir { 0 } else { entry.size })
            .unwrap_or(0)
    } else if privileged::should_route(source) {
        privileged::path_size(source)
    } else {
        api::path_size(source)
    }
}

fn measure(sources: &[String]) -> u64 {
    sources.iter().map(|source| source_size(source)).sum()
}

fn transfer(sources: &[String], dest: &str, is_move: bool, job: Option<&Job>) -> Value {
    if stat(dest).map(|e| !e.is_dir).unwrap_or(true) {
        return json!({ "done": 0, "errors": ["目标不是文件夹"] });
    }
    if let Some(job) = job {
        job.set_total(measure(sources));
    }

    let mut done = 0u64;
    let mut errors: Vec<String> = Vec::new();

    for source in sources {
        if let Some(job) = job {
            if job.is_cancelled() {
                errors.push("已取消".into());
                break;
            }
        }
        if !exists(source) {
            errors.push(format!("{source}：源不存在"));
            continue;
        }
        let name = match source.trim_end_matches('/').rsplit('/').next() {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => {
                errors.push(format!("{source}：无法获取名称"));
                continue;
            }
        };
        let is_dir = stat(source).map(|e| e.is_dir).unwrap_or(false);

        let source_remote = remote::parse(source);
        let dest_remote = remote::parse(dest);
        let same_location = match (&source_remote, &dest_remote) {
            (Some((s1, id1, _)), Some((s2, id2, _))) => s1 == s2 && id1 == id2,
            (None, None) => true,
            _ => false,
        };

        // 受保护目录无法用本地快速复制，退化到基于 read/write 的逐项复制。
        let privileged = privileged::should_route(source) || privileged::should_route(dest);

        if !same_location || privileged {
            // 跨存储：先复制再按需删除。
            let target = unique_target(dest, &name, is_dir);
            let result = copy_entry(source, &target, job).and_then(|_| {
                if is_move {
                    remove_one(source)
                } else {
                    Ok(())
                }
            });
            match result {
                Ok(_) => done += 1,
                Err(e) => errors.push(format!("{source}：{e}")),
            }
            continue;
        }

        // 同一存储：交给本地/远程各自的实现，保留“自动改名”语义。
        if let Some((_, id, from_inner)) = source_remote {
            let target = unique_target(dest, &name, is_dir);
            let result = if is_move {
                let (_, _, to_inner) = remote::parse(&target).expect("target is remote");
                remote::rename(&id, &from_inner, &to_inner)
            } else {
                copy_entry(source, &target, job)
            };
            match result {
                Ok(_) => done += 1,
                Err(e) => errors.push(format!("{source}：{e}")),
            }
        } else {
            let result = if is_move {
                api::move_entries(std::slice::from_ref(source), dest, job)
            } else {
                api::copy(std::slice::from_ref(source), dest, job)
            };
            let count = result["done"].as_u64().unwrap_or(0);
            if count > 0 {
                done += count;
            }
            if let Some(list) = result["errors"].as_array() {
                for item in list {
                    errors.push(item.as_str().unwrap_or_default().to_string());
                }
            }
        }
    }

    json!({ "done": done, "errors": errors })
}

pub fn copy(sources: &[String], dest: &str, job: Option<&Job>) -> Value {
    transfer(sources, dest, false, job)
}

pub fn move_entries(sources: &[String], dest: &str, job: Option<&Job>) -> Value {
    transfer(sources, dest, true, job)
}

pub fn search(root: &str, query: &str, limit: usize) -> Result<Value, String> {
    if is_remote(root) || privileged::should_route(root) {
        return search_remote(root, query, limit);
    }
    api::search(root, query, limit)
}

pub fn search_filtered(
    root: &str,
    query: &str,
    filter: &api::SearchFilter,
) -> Result<Value, String> {
    if is_remote(root) || privileged::should_route(root) {
        return search_remote_filtered(root, query, filter);
    }
    api::search_filtered(root, query, filter)
}

fn search_remote_filtered(
    root: &str,
    query: &str,
    filter: &api::SearchFilter,
) -> Result<Value, String> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() && filter.is_default() {
        return Ok(json!({ "entries": [], "truncated": false, "scanned": 0, "content": false }));
    }
    let limit = filter.limit();
    let content_max = filter.content_max();
    let mut results: Vec<FileEntry> = Vec::new();
    let mut scanned = 0u64;
    let mut truncated = false;
    let mut content_hit = false;
    let mut stack = vec![root.to_string()];

    while let Some(dir) = stack.pop() {
        if results.len() >= limit || scanned >= 20_000 {
            truncated = true;
            break;
        }
        let Ok(entries) = list(&dir) else {
            continue;
        };
        for entry in entries {
            scanned += 1;
            let mut hit = needle.is_empty() || entry.name.to_lowercase().contains(&needle);
            if !hit
                && filter.content
                && !entry.is_dir
                && entry.size <= content_max
                && api::is_text_name(&entry.name)
            {
                if let Ok(bytes) = read_prefix(&entry.path, content_max) {
                    if String::from_utf8_lossy(&bytes)
                        .to_lowercase()
                        .contains(&needle)
                    {
                        hit = true;
                        content_hit = true;
                    }
                }
            }
            if hit && filter.passes(&entry) {
                results.push(entry.clone());
                if results.len() >= limit {
                    truncated = true;
                    break;
                }
            }
            if entry.is_dir
                && !(filter.skip_hidden && entry.name.starts_with('.'))
            {
                stack.push(entry.path.clone());
            }
        }
    }

    results.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(json!({ "entries": results, "truncated": truncated, "scanned": scanned, "content": content_hit }))
}

fn search_remote(root: &str, query: &str, limit: usize) -> Result<Value, String> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(json!({ "entries": [], "truncated": false, "scanned": 0 }));
    }
    let mut results: Vec<FileEntry> = Vec::new();
    let mut scanned = 0u64;
    let mut truncated = false;
    let mut stack = vec![root.to_string()];

    while let Some(dir) = stack.pop() {
        if results.len() >= limit || scanned >= 20_000 {
            truncated = true;
            break;
        }
        let Ok(entries) = list(&dir) else {
            continue;
        };
        for entry in entries {
            scanned += 1;
            if entry.name.to_lowercase().contains(&needle) {
                results.push(entry.clone());
                if results.len() >= limit {
                    truncated = true;
                    break;
                }
            }
            if entry.is_dir {
                stack.push(entry.path);
            }
        }
    }

    results.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(json!({ "entries": results, "truncated": truncated, "scanned": scanned }))
}

// ---------------------------------------------------------------------------
// 文件校验和
// ---------------------------------------------------------------------------

const HASH_BUFFER: usize = 64 * 1024;

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn normalize_algorithm(algorithm: &str) -> Result<&'static str, String> {
    match algorithm.to_ascii_lowercase().as_str() {
        "" | "sha256" | "sha-256" | "sha2" => Ok("sha256"),
        "md5" => Ok("md5"),
        other => Err(format!("不支持的算法：{other}")),
    }
}

fn digest_local(path: &Path, algorithm: &str) -> Result<(String, u64), String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("打开失败：{e}"))?;
    let mut buffer = vec![0u8; HASH_BUFFER];
    let mut size = 0u64;
    match algorithm {
        "md5" => {
            let mut context = md5::Context::new();
            loop {
                let read = file
                    .read(&mut buffer)
                    .map_err(|e| format!("读取失败：{e}"))?;
                if read == 0 {
                    break;
                }
                context.consume(&buffer[..read]);
                size += read as u64;
            }
            Ok((format!("{:x}", context.compute()), size))
        }
        _ => {
            let mut hasher = Sha256::new();
            loop {
                let read = file
                    .read(&mut buffer)
                    .map_err(|e| format!("读取失败：{e}"))?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
                size += read as u64;
            }
            Ok((to_hex(&hasher.finalize()), size))
        }
    }
}

fn digest_bytes(data: &[u8], algorithm: &str) -> String {
    match algorithm {
        "md5" => format!("{:x}", md5::compute(data)),
        _ => {
            let mut hasher = Sha256::new();
            hasher.update(data);
            to_hex(&hasher.finalize())
        }
    }
}

/// 计算文件校验和，返回 `{algorithm, hash, size}`。
pub fn hash(path: &str, algorithm: &str) -> Result<Value, String> {
    let algorithm = normalize_algorithm(algorithm)?;
    let (hex, size) = if let Some((_, id, inner)) = remote::parse(path) {
        remote::hash_file(&id, &inner, algorithm)?
    } else if privileged::should_route(path) {
        let meta = privileged::stat(path)?;
        if meta.is_dir {
            return Err("这是一个文件夹".into());
        }
        let data = privileged::read(path)?;
        let size = data.len() as u64;
        (digest_bytes(&data, algorithm), size)
    } else {
        let meta = std::fs::metadata(path).map_err(|e| format!("无法读取：{e}"))?;
        if meta.is_dir() {
            return Err("这是一个文件夹".into());
        }
        digest_local(Path::new(path), algorithm)?
    };
    Ok(json!({ "algorithm": algorithm, "hash": hex, "size": size }))
}

/// 按需统计路径大小（仅本地；网络位置在服务器端枚举代价过高）。
pub fn dir_size(path: &str) -> Result<Value, String> {
    if is_remote(path) {
        return Err("网络位置暂不支持统计大小".into());
    }
    if privileged::should_route(path) {
        return privileged::dir_size(path);
    }
    api::dir_size(path)
}

/// 创建符号链接（仅本地）。
pub fn symlink(target: &str, link: &str) -> Result<FileEntry, String> {
    if is_remote(link) {
        return Err("网络位置不支持创建符号链接".into());
    }
    if privileged::should_route(link) {
        return privileged::symlink(target, link);
    }
    api::create_symlink(target, link)
}

/// 复制单个文件到指定路径（本地流式，跨远程走读写）。
///
/// `job_id` 非 0 时，远程下载会实时汇报进度。
/// 把远程 URI 流式下载到指定本地路径（先写临时文件再原子重命名）。
pub(crate) fn download_to_path(uri: &str, dest: &str, job_id: u64) -> Result<u64, String> {
    let Some((_, id, inner)) = remote::parse(uri) else {
        return Err("不支持的协议".into());
    };
    let job = crate::jobs::get(job_id);
    if let Some(job) = &job {
        if job.is_cancelled() {
            return Err("已取消".into());
        }
    }
    let dest_path = Path::new(dest);
    let parent = dest_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    std::fs::create_dir_all(&parent).map_err(|e| format!("创建目录失败：{e}"))?;
    let temp = crate::atomic::temp_sibling(&parent);
    let temp_str = temp.to_string_lossy().into_owned();
    match remote::download_to_file(&id, &inner, &temp_str, job_id) {
        Ok(written) => {
            if let Some(job) = &job {
                if job.is_cancelled() {
                    let _ = std::fs::remove_file(&temp);
                    return Err("已取消".into());
                }
            }
            if let Err(error) = std::fs::rename(&temp, dest_path) {
                let _ = std::fs::remove_file(&temp);
                return Err(format!("保存失败：{error}"));
            }
            Ok(written)
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    }
}

pub fn copy_file(source: &str, dest: &str, job_id: u64) -> Result<FileEntry, String> {
    if is_remote(source) && !is_remote(dest) && !privileged::should_route(dest) {
        download_to_path(source, dest, job_id)?;
        return api::stat(dest);
    }
    if is_remote(source) || is_remote(dest) {
        let data = read_job(source, job_id)?;
        return write(dest, &data);
    }
    if privileged::should_route(source) || privileged::should_route(dest) {
        return privileged::copy_file(source, dest);
    }
    let job = crate::jobs::get(job_id);
    if let Some(job) = &job {
        if job.is_cancelled() {
            return Err("已取消".into());
        }
    }
    let src_meta = std::fs::metadata(source).map_err(|e| format!("复制失败：{e}"))?;
    if src_meta.is_dir() {
        return Err("这是一个文件夹".into());
    }
    let dest_path = Path::new(dest);
    let parent = dest_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    std::fs::create_dir_all(&parent).map_err(|e| format!("复制失败：{e}"))?;
    let temp = crate::atomic::temp_sibling(&parent);
    let result = (|| -> Result<(), String> {
        let mut input = std::fs::File::open(source).map_err(|e| format!("复制失败：{e}"))?;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| format!("复制失败：{e}"))?;
        if let Some(job) = &job {
            job.set_total_if_unknown(src_meta.len());
        }
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            if let Some(job) = &job {
                if job.is_cancelled() {
                    return Err("已取消".into());
                }
            }
            let read = input
                .read(&mut buffer)
                .map_err(|e| format!("复制失败：{e}"))?;
            if read == 0 {
                break;
            }
            output
                .write_all(&buffer[..read])
                .map_err(|e| format!("复制失败：{e}"))?;
            if let Some(job) = &job {
                job.add(read as u64);
            }
        }
        output
            .sync_all()
            .map_err(|e| format!("复制失败：{e}"))?;
        drop(output);
        std::fs::rename(&temp, dest_path).map_err(|e| format!("复制失败：{e}"))
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    api::stat(dest)
}

fn floor_char_boundary(data: &[u8], mut index: usize) -> usize {
    if index >= data.len() {
        return data.len();
    }
    while index > 0 && (data[index] & 0xC0) == 0x80 {
        index -= 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests_known_vectors() {
        assert_eq!(
            digest_bytes(b"abc", "sha256"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            digest_bytes(b"abc", "md5"),
            "900150983cd24fb0d6963f7d28e17f72"
        );
    }

    #[test]
    fn hash_file_matches_digest() {
        let dir = std::env::temp_dir().join(format!("ordo_hash_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, b"abc").unwrap();

        let value = hash(&file.to_string_lossy(), "sha256").unwrap();
        assert_eq!(value["hash"], digest_bytes(b"abc", "sha256"));
        assert_eq!(value["size"], 3);

        let value = hash(&file.to_string_lossy(), "MD5").unwrap();
        assert_eq!(value["algorithm"], "md5");
        assert_eq!(value["hash"], digest_bytes(b"abc", "md5"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
