//! 公文包：与 Ordoa 桌面版 v1 公文包规范互通的同步实现。
//!
//! 公文包是一个普通文件夹，根目录的隐藏文件 `.ordoa-briefcase.json`
//! 保存格式、版本、UUID、名称与排除规则。同步只比较文件内容的 SHA-256，
//! 在本地工作文件夹与公文包之间做三方合并；冲突默认保留两者，生成
//! ` (ordoa-conflict-<设备短ID>-<UTC时间>)` 副本。所有文件操作都通过
//! [`crate::vfs`] 完成，因此本地路径、远程连接 URI 与高权限目录都可以作为端点。

use crate::jobs::Job;
use crate::model::FileEntry;
use crate::remote;
use crate::vfs;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const FORMAT: &str = "ordoa-briefcase";
pub const VERSION: i64 = 1;
pub const CONFIG_FILE_NAME: &str = ".ordoa-briefcase.json";
pub const TEMP_FILE_PREFIX: &str = ".ordoa-briefcase.tmp-";
const MAX_FILES: usize = 200_000;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
const COPY_BUFFER: usize = 128 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(120);

// ---------------------------------------------------------------------------
// 排除规则匹配（与桌面版 BriefcaseExclusions 语义一致）
// ---------------------------------------------------------------------------

struct PreparedPattern {
    anchored: bool,
    directory_only: bool,
    segments: Vec<String>,
}

pub struct BriefcaseExclusions {
    patterns: Vec<PreparedPattern>,
}

impl BriefcaseExclusions {
    pub fn new(patterns: &[String]) -> Self {
        let mut prepared = Vec::new();
        for raw in patterns {
            if raw.trim().is_empty() {
                continue;
            }
            if let Some(pattern) = prepare_pattern(raw) {
                prepared.push(pattern);
            }
        }
        Self { patterns: prepared }
    }

    pub fn is_excluded(&self, relative_path: &str, is_directory: bool) -> bool {
        if self.patterns.is_empty() || relative_path.is_empty() {
            return false;
        }
        let segments: Vec<&str> = relative_path.split('/').collect();
        for pattern in &self.patterns {
            if pattern.anchored {
                for length in 1..=segments.len() {
                    let prefix_is_dir = is_directory || length < segments.len();
                    if pattern.directory_only && !prefix_is_dir {
                        continue;
                    }
                    if match_segments(&segments[..length], &pattern.segments) {
                        return true;
                    }
                }
            } else {
                for (index, segment) in segments.iter().enumerate() {
                    let prefix_is_dir = is_directory || index < segments.len() - 1;
                    if pattern.directory_only && !prefix_is_dir {
                        continue;
                    }
                    let name = if pattern.segments.len() == 1 {
                        pattern.segments[0].as_str()
                    } else {
                        ""
                    };
                    if !name.is_empty() && match_segment(segment, name) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

fn prepare_pattern(raw: &str) -> Option<PreparedPattern> {
    let directory_only = raw.ends_with('/');
    let core = if directory_only {
        raw.trim_end_matches('/')
    } else {
        raw
    };
    if core.is_empty() {
        return None;
    }
    let anchored = core.starts_with('/') || core.contains('/');
    if anchored {
        let trimmed = core.trim_start_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        let segments: Vec<String> = trimmed
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(|segment| segment.to_string())
            .collect();
        if segments.is_empty() {
            return None;
        }
        Some(PreparedPattern {
            anchored: true,
            directory_only,
            segments,
        })
    } else {
        Some(PreparedPattern {
            anchored: false,
            directory_only,
            segments: vec![core.to_string()],
        })
    }
}

fn match_segments(path: &[&str], pattern: &[String]) -> bool {
    let mut memo: HashMap<(usize, usize), bool> = HashMap::new();
    fn go(
        path: &[&str],
        pattern: &[String],
        path_index: usize,
        pattern_index: usize,
        memo: &mut HashMap<(usize, usize), bool>,
    ) -> bool {
        if let Some(cached) = memo.get(&(path_index, pattern_index)) {
            return *cached;
        }
        let result = if pattern_index == pattern.len() {
            path_index == path.len()
        } else if pattern[pattern_index] == "**" {
            // 完整路径段 `**` 匹配零个或多个路径段。
            go(path, pattern, path_index, pattern_index + 1, memo)
                || (path_index < path.len()
                    && go(path, pattern, path_index + 1, pattern_index, memo))
        } else if path_index >= path.len() {
            false
        } else {
            match_segment(path[path_index], &pattern[pattern_index])
                && go(path, pattern, path_index + 1, pattern_index + 1, memo)
        };
        memo.insert((path_index, pattern_index), result);
        result
    }
    go(path, pattern, 0, 0, &mut memo)
}

fn char_eq_ignore_case(a: char, b: char) -> bool {
    if a == b {
        return true;
    }
    let mut left = a.to_lowercase();
    let mut right = b.to_lowercase();
    loop {
        match (left.next(), right.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if x == y => continue,
            _ => return false,
        }
    }
}

fn match_segment(segment: &str, pattern: &str) -> bool {
    let seg: Vec<char> = segment.chars().collect();
    let pat: Vec<char> = pattern.chars().collect();
    // 记忆化通配符匹配：`*` 匹配段内任意长度，`?` 匹配单个字符。
    let mut memo: HashMap<(usize, usize), bool> = HashMap::new();
    fn go(
        seg: &[char],
        pat: &[char],
        si: usize,
        pi: usize,
        memo: &mut HashMap<(usize, usize), bool>,
    ) -> bool {
        if let Some(cached) = memo.get(&(si, pi)) {
            return *cached;
        }
        let result = if pi == pat.len() {
            si == seg.len()
        } else if pat[pi] == '*' {
            go(seg, pat, si, pi + 1, memo) || (si < seg.len() && go(seg, pat, si + 1, pi, memo))
        } else if si >= seg.len() {
            false
        } else if pat[pi] == '?' || char_eq_ignore_case(seg[si], pat[pi]) {
            go(seg, pat, si + 1, pi + 1, memo)
        } else {
            false
        };
        memo.insert((si, pi), result);
        result
    }
    go(&seg, &pat, 0, 0, &mut memo)
}

/// 是否为保留路径：根目录的配置文件，或任意层级的临时文件前缀。
pub fn is_reserved_relative_path(relative_path: &str) -> bool {
    if relative_path.eq_ignore_ascii_case(CONFIG_FILE_NAME) {
        return true;
    }
    for segment in relative_path.split('/') {
        if segment
            .to_ascii_lowercase()
            .starts_with(&TEMP_FILE_PREFIX.to_ascii_lowercase())
        {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// UUID / 时间辅助
// ---------------------------------------------------------------------------

fn normalize_uuid(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let hex: String = if bytes.len() == 36 {
        if bytes[8] != b'-' || bytes[13] != b'-' || bytes[18] != b'-' || bytes[23] != b'-' {
            return None;
        }
        let mut out = String::with_capacity(32);
        for (index, ch) in value.chars().enumerate() {
            if matches!(index, 8 | 13 | 18 | 23) {
                continue;
            }
            if !ch.is_ascii_hexdigit() {
                return None;
            }
            out.push(ch.to_ascii_lowercase());
        }
        out
    } else if bytes.len() == 32 {
        if !value.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return None;
        }
        value.to_ascii_lowercase()
    } else {
        return None;
    };
    if hex.len() != 32 {
        return None;
    }
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

fn new_uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    let filled = fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .is_ok();
    if !filled {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seed = format!(
            "{nanos}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let digest = Sha256::digest(seed.as_bytes());
        bytes.copy_from_slice(&digest[..16]);
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut hex = String::with_capacity(32);
    for byte in bytes {
        let _ = write!(hex, "{byte:02x}");
    }
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn uuid_simple() -> String {
    new_uuid_v4().replace('-', "")
}

fn unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn utc_parts(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = (rem / 3600) as u32;
    let minute = ((rem % 3600) / 60) as u32;
    let second = (rem % 60) as u32;
    // Howard Hinnant 的 civil_from_days 算法。
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { y + 1 } else { y };
    (year, month, day, hour, minute, second)
}

fn utc_iso8601(secs: i64) -> String {
    let (y, mo, d, h, mi, s) = utc_parts(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

fn utc_conflict_stamp(secs: i64) -> String {
    let (y, mo, d, h, mi, s) = utc_parts(secs);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

fn now_iso8601() -> String {
    utc_iso8601(unix_secs())
}

fn hex_digest(digest: &[u8]) -> String {
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_digest(&hasher.finalize())
}

// ---------------------------------------------------------------------------
// 配置文件 `.ordoa-briefcase.json`
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ConfigDoc {
    pub map: Map<String, Value>,
    pub id: String,
    pub name: Option<String>,
    pub exclude: Vec<String>,
}

fn validate_config_map(
    map: &mut Map<String, Value>,
) -> Result<(String, Option<String>, Vec<String>), String> {
    let invalid = || "这不是有效的 Ordoa 公文包配置文件".to_string();
    let format = map
        .get("format")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if format != FORMAT {
        return Err(invalid());
    }
    let version = map
        .get("version")
        .and_then(Value::as_i64)
        .ok_or_else(|| "公文包配置版本无效".to_string())?;
    if version <= 0 {
        return Err("公文包配置版本无效".into());
    }
    if version > VERSION {
        return Err("公文包配置版本高于当前支持的版本，请升级 Ordoa 后再打开".into());
    }
    if version != VERSION {
        return Err("不支持的公文包配置版本".into());
    }
    let raw_id = map
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "公文包配置缺少有效的 id".to_string())?;
    let id = normalize_uuid(raw_id).ok_or_else(|| "公文包配置缺少有效的 id".to_string())?;
    map.insert("id".to_string(), Value::String(id.clone()));

    let name = match map.get("name") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value.clone()),
        _ => return Err(invalid()),
    };
    match map.get("createdAt") {
        None | Some(Value::Null) | Some(Value::String(_)) => {}
        _ => return Err(invalid()),
    }
    let exclude = match map.get("exclude") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    Value::Null => {}
                    Value::String(value) => out.push(value.clone()),
                    _ => return Err(invalid()),
                }
            }
            out
        }
        _ => return Err(invalid()),
    };
    map.insert(
        "exclude".to_string(),
        Value::Array(exclude.iter().cloned().map(Value::String).collect()),
    );
    Ok((id, name, exclude))
}

/// 读取并校验公文包配置；未知字段保留在 `map` 中。
pub fn read_config_at(root: &str) -> Result<ConfigDoc, String> {
    let root_info = entry_info(root)?.ok_or_else(|| format!("文件夹不存在：{root}"))?;
    if !root_info.is_dir {
        return Err(format!("不是文件夹：{root}"));
    }
    let config_path = join_path(root, CONFIG_FILE_NAME);
    let info = entry_info(&config_path)?;
    let Some(info) = info else {
        return Err("该文件夹中没有 Ordoa 公文包配置（.ordoa-briefcase.json）".into());
    };
    if info.is_dir {
        return Err("这不是有效的 Ordoa 公文包配置文件".into());
    }
    let bytes = vfs::read_prefix(&config_path, MAX_CONFIG_BYTES + 1)
        .map_err(|e| format!("无法读取公文包配置：{e}"))?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err("公文包配置文件过大".into());
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let text =
        std::str::from_utf8(bytes).map_err(|_| "这不是有效的 Ordoa 公文包配置文件".to_string())?;
    let value: Value =
        serde_json::from_str(text).map_err(|_| "这不是有效的 Ordoa 公文包配置文件".to_string())?;
    let mut map = value
        .as_object()
        .cloned()
        .ok_or_else(|| "这不是有效的 Ordoa 公文包配置文件".to_string())?;
    let (id, name, exclude) = validate_config_map(&mut map)?;
    Ok(ConfigDoc {
        map,
        id,
        name,
        exclude,
    })
}

fn write_config_at(
    root: &str,
    map: Map<String, Value>,
    allow_overwrite: bool,
) -> Result<ConfigDoc, String> {
    let root_info = entry_info(root)?.ok_or_else(|| format!("文件夹不存在：{root}"))?;
    if !root_info.is_dir {
        return Err(format!("不是文件夹：{root}"));
    }
    let mut map = map;
    let (id, name, exclude) = validate_config_map(&mut map)?;
    let text = serde_json::to_string_pretty(&Value::Object(map.clone()))
        .map_err(|e| format!("序列化失败：{e}"))?
        + "\n";
    let config_path = join_path(root, CONFIG_FILE_NAME);
    let temp_path = join_path(root, &format!("{TEMP_FILE_PREFIX}{}", uuid_simple()));
    let result = (|| -> Result<(), String> {
        vfs::write(&temp_path, text.as_bytes())?;
        replace_path(&temp_path, &config_path, allow_overwrite)
    })();
    if result.is_err() {
        best_effort_remove(&temp_path);
    }
    result?;
    Ok(ConfigDoc {
        map,
        id,
        name,
        exclude,
    })
}

fn parse_exclusion_lines(patterns: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in patterns {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn create_config_at(root: &str, name: &str, exclusions: &[String]) -> Result<ConfigDoc, String> {
    let root_info = entry_info(root)?.ok_or_else(|| format!("文件夹不存在：{root}"))?;
    if !root_info.is_dir {
        return Err(format!("不是文件夹：{root}"));
    }
    let config_path = join_path(root, CONFIG_FILE_NAME);
    if entry_info(&config_path)?.is_some() {
        return Err("该文件夹已经是公文包，请使用「打开已有公文包」".into());
    }
    let mut map = Map::new();
    map.insert("format".into(), Value::String(FORMAT.into()));
    map.insert("version".into(), Value::from(VERSION));
    map.insert("id".into(), Value::String(new_uuid_v4()));
    let display_name = if name.trim().is_empty() {
        path_name(root)
    } else {
        name.trim().to_string()
    };
    map.insert("name".into(), Value::String(display_name));
    map.insert("createdAt".into(), Value::String(now_iso8601()));
    map.insert(
        "exclude".into(),
        Value::Array(
            parse_exclusion_lines(exclusions)
                .into_iter()
                .map(Value::String)
                .collect(),
        ),
    );
    write_config_at(root, map, false)
}

// ---------------------------------------------------------------------------
// 端点与布局校验
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    #[serde(default = "default_endpoint_kind")]
    pub kind: String,
    #[serde(default)]
    pub connection_id: Option<String>,
    #[serde(default)]
    pub path: String,
}

fn default_endpoint_kind() -> String {
    "local".to_string()
}

impl Endpoint {
    fn local(path: String) -> Self {
        Self {
            kind: "local".into(),
            connection_id: None,
            path,
        }
    }

    fn connection(connection_id: String, path: String) -> Self {
        Self {
            kind: "connection".into(),
            connection_id: Some(connection_id),
            path,
        }
    }
}

fn normalize_endpoint_path(path: &str) -> Result<String, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("路径为空".into());
    }
    if let Some((_scheme, _id, inner)) = remote::parse(trimmed) {
        if inner
            .split('/')
            .any(|segment| segment == "." || segment == "..")
        {
            return Err(format!("路径无效：{path}"));
        }
        let normalized = trimmed.trim_end_matches('/').to_string();
        return Ok(if normalized.is_empty() {
            trimmed.to_string()
        } else {
            normalized
        });
    }
    if trimmed
        .split('/')
        .any(|segment| segment == "." || segment == "..")
    {
        return Err("路径无效".into());
    }
    if trimmed == "/" {
        return Ok("/".into());
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

fn make_endpoint(path: &str) -> Result<Endpoint, String> {
    let normalized = normalize_endpoint_path(path)?;
    if let Some((_scheme, id, _inner)) = remote::parse(&normalized) {
        Ok(Endpoint::connection(id, normalized))
    } else {
        Ok(Endpoint::local(normalized))
    }
}

fn normalize_endpoint(endpoint: &mut Endpoint) -> Result<(), String> {
    if endpoint.kind.trim().is_empty() {
        endpoint.kind = default_endpoint_kind();
    }
    endpoint.kind = endpoint.kind.to_ascii_lowercase();
    endpoint.path = normalize_endpoint_path(&endpoint.path)?;
    if endpoint.kind == "connection" && endpoint.connection_id.is_none() {
        if let Some((_, id, _)) = remote::parse(&endpoint.path) {
            endpoint.connection_id = Some(id);
        }
    }
    Ok(())
}

fn endpoint_equals(a: &Endpoint, b: &Endpoint) -> bool {
    a.kind.eq_ignore_ascii_case(&b.kind)
        && a.connection_id
            .as_deref()
            .unwrap_or("")
            .eq_ignore_ascii_case(b.connection_id.as_deref().unwrap_or(""))
        && a.path == b.path
}

fn endpoint_operation_path(endpoint: &Endpoint) -> Result<String, String> {
    let kind = endpoint.kind.to_ascii_lowercase();
    if kind != "local" && kind != "connection" {
        return Err("不支持的公文包位置类型".into());
    }
    if endpoint.path.trim().is_empty() {
        return Err("路径为空".into());
    }
    if kind == "connection"
        && endpoint.connection_id.as_deref().unwrap_or("").is_empty()
        && !remote::is_remote(&endpoint.path)
    {
        return Err("公文包位置缺少远程连接信息".into());
    }
    Ok(endpoint.path.clone())
}

fn same_storage(a: &str, b: &str) -> bool {
    match (remote::parse(a), remote::parse(b)) {
        (Some((s1, id1, _)), Some((s2, id2, _))) => s1 == s2 && id1 == id2,
        (None, None) => true,
        _ => false,
    }
}

fn compare_path(path: &str) -> String {
    if let Some((_, _, inner)) = remote::parse(path) {
        if inner == "/" {
            "/".into()
        } else {
            inner.trim_end_matches('/').to_string()
        }
    } else if path == "/" {
        "/".into()
    } else {
        path.trim_end_matches('/').to_string()
    }
}

fn contains_path(parent: &str, child: &str) -> bool {
    let parent = compare_path(parent);
    let child = compare_path(child);
    if parent == child {
        return true;
    }
    if parent == "/" {
        return child.starts_with('/');
    }
    child.starts_with(&format!("{parent}/"))
}

pub fn validate_layout_paths(workspace_root: &str, briefcase_root: &str) -> Result<(), String> {
    if same_storage(workspace_root, briefcase_root)
        && (contains_path(workspace_root, briefcase_root)
            || contains_path(briefcase_root, workspace_root))
    {
        return Err("公文包文件夹和工作文件夹不能相同或互相包含".into());
    }
    Ok(())
}

fn validate_endpoint_layout(workspace: &Endpoint, briefcase: &Endpoint) -> Result<(), String> {
    let wp = endpoint_operation_path(workspace)?;
    let bp = endpoint_operation_path(briefcase)?;
    validate_layout_paths(&wp, &bp)
}

fn path_name(path: &str) -> String {
    if let Some((_, _, inner)) = remote::parse(path) {
        let trimmed = inner.trim_end_matches('/');
        if let Some(name) = trimmed.rsplit('/').next().filter(|name| !name.is_empty()) {
            return name.to_string();
        }
        return path.to_string();
    }
    let trimmed = path.trim_end_matches('/');
    if let Some(name) = trimmed.rsplit('/').next().filter(|name| !name.is_empty()) {
        return name.to_string();
    }
    path.to_string()
}

fn join_path(root: &str, name: &str) -> String {
    if root.ends_with('/') {
        format!("{root}{name}")
    } else {
        format!("{root}/{name}")
    }
}

fn join_relative(root: &str, relative: &str) -> Result<String, String> {
    let mut current = root.to_string();
    for segment in relative.split('/').filter(|segment| !segment.is_empty()) {
        if segment == "." || segment == ".." {
            return Err("公文包路径无效".into());
        }
        current = join_path(&current, segment);
    }
    Ok(current)
}

fn parent_and_name(path: &str) -> Option<(String, String)> {
    if let Some((scheme, id, inner)) = remote::parse(path) {
        let trimmed = inner.trim_end_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        let name = trimmed.rsplit('/').next().unwrap_or("").to_string();
        let parent_inner = remote::parent_inner(&inner);
        return Some((remote::make_path(&scheme, &id, &parent_inner), name));
    }
    let trimmed = if path == "/" {
        "/"
    } else {
        path.trim_end_matches('/')
    };
    if trimmed == "/" {
        return None;
    }
    let index = trimmed.rfind('/')?;
    let parent = if index == 0 {
        "/".to_string()
    } else {
        trimmed[..index].to_string()
    };
    Some((parent, trimmed[index + 1..].to_string()))
}

// ---------------------------------------------------------------------------
// 底层文件访问（经 vfs，本地 / 远程 / 高权限统一）
// ---------------------------------------------------------------------------

fn is_local_direct(path: &str) -> bool {
    !remote::is_remote(path) && !crate::privileged::should_route(path)
}

#[derive(Clone, Copy)]
struct EntryInfo {
    is_dir: bool,
    is_symlink: bool,
    is_file: bool,
}

fn local_entry_info(path: &str) -> Result<Option<EntryInfo>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let ft = meta.file_type();
            Ok(Some(EntryInfo {
                is_dir: ft.is_dir(),
                is_symlink: ft.is_symlink(),
                is_file: ft.is_file(),
            }))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("无法获取条目信息 {path}：{error}")),
    }
}

fn info_from_entry(entry: &FileEntry) -> EntryInfo {
    EntryInfo {
        is_dir: entry.is_dir,
        is_symlink: entry.is_symlink,
        is_file: !entry.is_dir && !entry.is_symlink,
    }
}

/// 查询路径信息；不存在返回 `Ok(None)`，其它读取错误必须向上传递。
fn entry_info(path: &str) -> Result<Option<EntryInfo>, String> {
    if is_local_direct(path) {
        return local_entry_info(path);
    }
    if remote::is_remote(path) {
        if let Some((scheme, id, inner)) = remote::parse(path) {
            if inner.trim_end_matches('/').is_empty() {
                let entry = vfs::stat(&remote::make_path(&scheme, &id, "/"))?;
                return Ok(Some(info_from_entry(&entry)));
            }
        }
        let Some((parent, name)) = parent_and_name(path) else {
            return Ok(None);
        };
        let entries = vfs::list(&parent)?;
        return Ok(entries
            .iter()
            .find(|entry| entry.name == name)
            .map(info_from_entry));
    }
    match vfs::stat(path) {
        Ok(entry) => Ok(Some(info_from_entry(&entry))),
        Err(error) if error.starts_with("路径不存在：") || error.starts_with("找不到：") => {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn hash_local_file(path: &str, job: Option<&Job>) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("无法读取文件 {path}：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; COPY_BUFFER];
    loop {
        if job.map(|job| job.is_cancelled()).unwrap_or(false) {
            return Err("已取消".into());
        }
        let read = file
            .read(&mut buffer)
            .map_err(|e| format!("无法读取文件 {path}：{e}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex_digest(&hasher.finalize()))
}

fn hash_path(path: &str, job: Option<&Job>) -> Result<String, String> {
    if job.map(|job| job.is_cancelled()).unwrap_or(false) {
        return Err("已取消".into());
    }
    if is_local_direct(path) {
        return hash_local_file(path, job);
    }
    let value = vfs::hash(path, "sha256").map_err(|e| format!("无法读取文件 {path}：{e}"))?;
    if job.map(|job| job.is_cancelled()).unwrap_or(false) {
        return Err("已取消".into());
    }
    let hash = value["hash"]
        .as_str()
        .ok_or_else(|| format!("无法读取文件 {path}：无效的哈希结果"))?;
    Ok(hash.to_ascii_lowercase())
}

fn hash_or_none(path: &str, job: Option<&Job>) -> Result<Option<String>, String> {
    let Some(info) = entry_info(path)? else {
        return Ok(None);
    };
    if info.is_dir {
        return Err(format!("路径在扫描后变为文件夹：{path}"));
    }
    if info.is_symlink || !info.is_file {
        return Err(format!("不是普通文件：{path}"));
    }
    Ok(Some(hash_path(path, job)?))
}

fn verify_expected(
    path: &str,
    expected_hash: Option<&str>,
    job: Option<&Job>,
) -> Result<(), String> {
    let actual = hash_or_none(path, job)?;
    match expected_hash {
        None => {
            if actual.is_some() {
                return Err(format!("目标文件在同步前被创建：{path}"));
            }
            Ok(())
        }
        Some(expected) => match actual {
            None => Err(format!("文件在同步前已被删除：{path}")),
            Some(actual) if !actual.eq_ignore_ascii_case(expected) => {
                Err(format!("文件在扫描后已发生变化：{path}"))
            }
            Some(_) => Ok(()),
        },
    }
}

fn best_effort_remove(path: &str) {
    if is_local_direct(path) {
        let _ = fs::remove_file(path);
        return;
    }
    if vfs::stat(path).is_ok() {
        let _ = vfs::remove_one(path);
    }
}

fn ensure_parent(root: &str, relative: &str, job: Option<&Job>) -> Result<(), String> {
    let parts: Vec<&str> = relative
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if parts.len() <= 1 {
        return Ok(());
    }
    let mut current = root.to_string();
    for segment in &parts[..parts.len() - 1] {
        if segment == &"." || segment == &".." {
            return Err("公文包路径无效".into());
        }
        if job.map(|job| job.is_cancelled()).unwrap_or(false) {
            return Err("已取消".into());
        }
        current = join_path(&current, segment);
        match entry_info(&current)? {
            Some(info) if info.is_dir => continue,
            Some(_) => return Err(format!("路径冲突：{current} 不是文件夹")),
            None => {
                if let Err(error) = vfs::create_dir(&current) {
                    match entry_info(&current) {
                        Ok(Some(info)) if info.is_dir => {}
                        _ => return Err(error),
                    }
                }
            }
        }
    }
    Ok(())
}

fn replace_path(temp_path: &str, dest_path: &str, allow_overwrite: bool) -> Result<(), String> {
    if !allow_overwrite && entry_info(dest_path)?.is_some() {
        return Err(format!("目标文件在同步前被创建：{dest_path}"));
    }
    if is_local_direct(temp_path) && is_local_direct(dest_path) {
        match fs::rename(temp_path, dest_path) {
            Ok(_) => Ok(()),
            Err(error) => {
                if !allow_overwrite {
                    return Err(format!("保存失败：{error}"));
                }
                if entry_info(dest_path)?.is_some() {
                    fs::remove_file(dest_path).map_err(|e| format!("删除失败：{e}"))?;
                    fs::rename(temp_path, dest_path).map_err(|e| format!("保存失败：{e}"))
                } else {
                    Err(format!("保存失败：{error}"))
                }
            }
        }
    } else {
        let name = path_name(dest_path);
        match vfs::rename(temp_path, &name) {
            Ok(_) => Ok(()),
            Err(error) => {
                if !allow_overwrite {
                    return Err(error);
                }
                if entry_info(dest_path)?.is_some() {
                    vfs::remove_one(dest_path)?;
                    vfs::rename(temp_path, &name)?;
                    Ok(())
                } else {
                    Err(error)
                }
            }
        }
    }
}

fn copy_atomic(
    source_path: &str,
    dest_root: &str,
    dest_relative: &str,
    expected_source_hash: &str,
    allow_overwrite: bool,
    job: Option<&Job>,
) -> Result<(), String> {
    ensure_parent(dest_root, dest_relative, job)?;
    let dest_path = join_relative(dest_root, dest_relative)?;
    let parts: Vec<&str> = dest_relative
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let parent_dir = if parts.len() <= 1 {
        dest_root.to_string()
    } else {
        join_relative(dest_root, &parts[..parts.len() - 1].join("/"))?
    };
    let mut temp_path = String::new();
    for _ in 0..8 {
        let candidate = join_path(&parent_dir, &format!("{TEMP_FILE_PREFIX}{}", uuid_simple()));
        if entry_info(&candidate)?.is_none() {
            temp_path = candidate;
            break;
        }
    }
    if temp_path.is_empty() {
        return Err("无法创建临时文件".into());
    }

    let source_local = is_local_direct(source_path);
    let dest_local = is_local_direct(&dest_path);

    let result = (|| -> Result<(), String> {
        if source_local && dest_local {
            let mut input =
                fs::File::open(source_path).map_err(|e| format!("无法读取 {source_path}：{e}"))?;
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp_path)
                .map_err(|e| format!("创建临时文件失败：{e}"))?;
            let mut hasher = Sha256::new();
            let mut buffer = vec![0u8; COPY_BUFFER];
            loop {
                if job.map(|job| job.is_cancelled()).unwrap_or(false) {
                    return Err("已取消".into());
                }
                let read = input
                    .read(&mut buffer)
                    .map_err(|e| format!("读取失败：{e}"))?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
                output
                    .write_all(&buffer[..read])
                    .map_err(|e| format!("写入文件失败：{e}"))?;
            }
            output.flush().map_err(|e| format!("写入文件失败：{e}"))?;
            let _ = output.sync_all();
            drop(output);
            let actual = hex_digest(&hasher.finalize());
            if !actual.eq_ignore_ascii_case(expected_source_hash) {
                return Err(format!("源文件在扫描后已发生变化：{source_path}"));
            }
        } else if remote::is_remote(source_path) && dest_local {
            let job_id = job.map(|job| job.id()).unwrap_or(0);
            if job.map(|job| job.is_cancelled()).unwrap_or(false) {
                return Err("已取消".into());
            }
            vfs::download_to_path(source_path, &temp_path, job_id)?;
            if job.map(|job| job.is_cancelled()).unwrap_or(false) {
                return Err("已取消".into());
            }
            let actual = hash_local_file(&temp_path, job)?;
            if !actual.eq_ignore_ascii_case(expected_source_hash) {
                return Err(format!("源文件在扫描后已发生变化：{source_path}"));
            }
        } else {
            let bytes = if source_local {
                if job.map(|job| job.is_cancelled()).unwrap_or(false) {
                    return Err("已取消".into());
                }
                fs::read(source_path).map_err(|e| format!("无法读取 {source_path}：{e}"))?
            } else {
                let job_id = job.map(|job| job.id()).unwrap_or(0);
                vfs::read_job(source_path, job_id)?
            };
            if job.map(|job| job.is_cancelled()).unwrap_or(false) {
                return Err("已取消".into());
            }
            let actual = sha256_hex(&bytes);
            if !actual.eq_ignore_ascii_case(expected_source_hash) {
                return Err(format!("源文件在扫描后已发生变化：{source_path}"));
            }
            vfs::write(&temp_path, &bytes)?;
        }
        if job.map(|job| job.is_cancelled()).unwrap_or(false) {
            return Err("已取消".into());
        }
        replace_path(&temp_path, &dest_path, allow_overwrite)
    })();
    if result.is_err() {
        best_effort_remove(&temp_path);
    }
    result
}

// ---------------------------------------------------------------------------
// 进度状态与并发保护
// ---------------------------------------------------------------------------

static ACTIVE_IDS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn active_ids() -> &'static Mutex<HashSet<String>> {
    ACTIVE_IDS.get_or_init(|| Mutex::new(HashSet::new()))
}

struct ActiveGuard {
    key: String,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = active_ids().lock() {
            guard.remove(&self.key);
        }
        if let Ok(mut state) = progress_state().lock() {
            if state.briefcase_id.eq_ignore_ascii_case(&self.key) {
                state.active = false;
            }
        }
    }
}

fn acquire_active(id: &str) -> Result<ActiveGuard, String> {
    let key = id.to_ascii_lowercase();
    let mut guard = active_ids()
        .lock()
        .map_err(|_| "状态锁不可用".to_string())?;
    if guard.contains(&key) {
        return Err("该公文包正在处理中，请稍候".into());
    }
    guard.insert(key.clone());
    Ok(ActiveGuard { key })
}

#[derive(Default)]
struct ProgressState {
    active: bool,
    briefcase_id: String,
    stage: String,
    files: u64,
    bytes: u64,
    current_path: String,
}

fn progress_state() -> &'static Mutex<ProgressState> {
    static STATE: OnceLock<Mutex<ProgressState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(ProgressState::default()))
}

fn set_progress(
    briefcase_id: &str,
    active: bool,
    stage: &str,
    files: u64,
    bytes: u64,
    current_path: &str,
) {
    if let Ok(mut state) = progress_state().lock() {
        state.active = active;
        state.briefcase_id = briefcase_id.to_string();
        state.stage = stage.to_string();
        state.files = files;
        state.bytes = bytes;
        state.current_path = current_path.to_string();
    }
}

pub fn progress_json() -> Value {
    let state = progress_state().lock().unwrap_or_else(|e| e.into_inner());
    json!({
        "active": state.active,
        "stage": state.stage,
        "files": state.files,
        "bytes": state.bytes,
        "currentPath": state.current_path,
    })
}

pub(crate) struct ProgressReporter {
    briefcase_id: String,
    last: Instant,
}

impl ProgressReporter {
    fn new(briefcase_id: &str, stage: &str) -> Self {
        set_progress(briefcase_id, true, stage, 0, 0, "");
        Self {
            briefcase_id: briefcase_id.to_string(),
            last: Instant::now()
                .checked_sub(PROGRESS_INTERVAL)
                .unwrap_or_else(Instant::now),
        }
    }

    fn set_stage(&mut self, stage: &str, files: u64, bytes: u64) {
        set_progress(&self.briefcase_id, true, stage, files, bytes, "");
    }

    fn update(&mut self, stage: &str, files: u64, bytes: u64, current: &str, force: bool) {
        let now = Instant::now();
        if force || now.duration_since(self.last) >= PROGRESS_INTERVAL {
            self.last = now;
            set_progress(&self.briefcase_id, true, stage, files, bytes, current);
        }
    }

    fn applying(&mut self, index: u64, current: &str) {
        set_progress(&self.briefcase_id, true, "applying", index, 0, current);
    }
}

// ---------------------------------------------------------------------------
// 扫描
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct ScannedFile {
    hash: String,
    size: u64,
}

struct DirChild {
    name: String,
    path: String,
    is_dir: bool,
    is_symlink: bool,
    is_file: bool,
    size: u64,
}

fn list_children(root: &str) -> Result<Vec<DirChild>, String> {
    let mut children = Vec::new();
    if is_local_direct(root) {
        let reader = fs::read_dir(root).map_err(|e| format!("读取目录失败 {root}：{e}"))?;
        for item in reader {
            let item = item.map_err(|e| format!("读取目录失败 {root}：{e}"))?;
            let name = item.file_name().to_string_lossy().into_owned();
            let path = item.path().to_string_lossy().into_owned();
            let meta = fs::symlink_metadata(&item.path())
                .map_err(|e| format!("无法获取条目信息 {path}：{e}"))?;
            let ft = meta.file_type();
            children.push(DirChild {
                name,
                path,
                is_dir: ft.is_dir(),
                is_symlink: ft.is_symlink(),
                is_file: ft.is_file(),
                size: if ft.is_file() { meta.len() } else { 0 },
            });
        }
    } else {
        let entries = vfs::list(root).map_err(|e| format!("读取目录失败 {root}：{e}"))?;
        for entry in entries {
            let is_symlink = entry.is_symlink;
            children.push(DirChild {
                name: entry.name,
                path: entry.path,
                is_dir: entry.is_dir,
                is_symlink,
                is_file: !entry.is_dir && !is_symlink,
                size: entry.size,
            });
        }
    }
    children.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(children)
}

fn scan_side(
    root: &str,
    exclusions: &BriefcaseExclusions,
    stage: &str,
    job: Option<&Job>,
    mut progress: Option<&mut ProgressReporter>,
) -> Result<BTreeMap<String, ScannedFile>, String> {
    let mut result: BTreeMap<String, ScannedFile> = BTreeMap::new();
    let mut stack: Vec<(String, String)> = vec![(root.to_string(), String::new())];
    let mut scanned_files = 0u64;
    let mut scanned_bytes = 0u64;

    while let Some((directory, prefix)) = stack.pop() {
        if job.map(|job| job.is_cancelled()).unwrap_or(false) {
            return Err("已取消".into());
        }
        let children = list_children(&directory)?;
        for child in children {
            if job.map(|job| job.is_cancelled()).unwrap_or(false) {
                return Err("已取消".into());
            }
            let relative = if prefix.is_empty() {
                child.name.clone()
            } else {
                format!("{prefix}/{}", child.name)
            };
            if is_reserved_relative_path(&relative) {
                continue;
            }
            if child.is_symlink {
                continue;
            }
            if child.is_dir {
                if exclusions.is_excluded(&relative, true) {
                    continue;
                }
                stack.push((child.path.clone(), relative));
                continue;
            }
            if !child.is_file {
                continue;
            }
            if exclusions.is_excluded(&relative, false) {
                continue;
            }
            if result.len() >= MAX_FILES {
                return Err("文件数量超过上限，请添加排除规则后再试".into());
            }
            let hash = if is_local_direct(&child.path) {
                hash_local_file(&child.path, job)?
            } else {
                hash_path(&child.path, job)?
            };
            result.insert(
                relative.clone(),
                ScannedFile {
                    hash,
                    size: child.size,
                },
            );
            scanned_files += 1;
            scanned_bytes = scanned_bytes.saturating_add(child.size);
            if let Some(reporter) = progress.as_deref_mut() {
                reporter.update(stage, scanned_files, scanned_bytes, &relative, false);
            }
        }
    }
    if let Some(reporter) = progress.as_deref_mut() {
        reporter.update(stage, scanned_files, scanned_bytes, "", true);
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// 计划与执行
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictPolicy {
    KeepBoth,
    PreferLocal,
    PreferBriefcase,
}

impl Default for ConflictPolicy {
    fn default() -> Self {
        Self::KeepBoth
    }
}

impl<'de> Deserialize<'de> for ConflictPolicy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Number(u8),
            Text(String),
        }
        let repr = Repr::deserialize(deserializer)?;
        match repr {
            Repr::Number(value) => match value {
                0 => Ok(Self::KeepBoth),
                1 => Ok(Self::PreferLocal),
                2 => Ok(Self::PreferBriefcase),
                _ => Err(serde::de::Error::custom("invalid conflict policy")),
            },
            Repr::Text(value) => ConflictPolicy::from_str(&value).map_err(serde::de::Error::custom),
        }
    }
}

impl ConflictPolicy {
    fn from_str(value: &str) -> Result<Self, String> {
        match value.to_ascii_lowercase().as_str() {
            "keepboth" | "keep-both" | "keep_both" | "0" => Ok(Self::KeepBoth),
            "preferlocal" | "prefer-local" | "prefer_local" | "1" => Ok(Self::PreferLocal),
            "preferbriefcase" | "prefer-briefcase" | "prefer_briefcase" | "2" => {
                Ok(Self::PreferBriefcase)
            }
            _ => Err("无效的冲突处理策略".into()),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::KeepBoth => "keepBoth",
            Self::PreferLocal => "preferLocal",
            Self::PreferBriefcase => "preferBriefcase",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    UploadLocal,
    DownloadBriefcase,
    DeleteLocal,
    DeleteBriefcase,
    ConflictKeepBoth,
    ConflictUseLocal,
    ConflictUseBriefcase,
}

impl ChangeKind {
    fn is_conflict(&self) -> bool {
        matches!(
            self,
            Self::ConflictKeepBoth | Self::ConflictUseLocal | Self::ConflictUseBriefcase
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub relative_path: String,
    pub kind: ChangeKind,
    pub local_hash: Option<String>,
    pub briefcase_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_path: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub config: ConfigDoc,
    pub changes: Vec<Change>,
    pub reconciled_files: BTreeMap<String, String>,
    pub reconciled_deletions: Vec<String>,
}

impl Plan {
    fn upload_count(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| matches!(change.kind, ChangeKind::UploadLocal))
            .count()
    }

    fn download_count(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| matches!(change.kind, ChangeKind::DownloadBriefcase))
            .count()
    }

    fn delete_count(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| {
                matches!(
                    change.kind,
                    ChangeKind::DeleteLocal | ChangeKind::DeleteBriefcase
                )
            })
            .count()
    }

    fn conflict_count(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| change.kind.is_conflict())
            .count()
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyError {
    pub relative_path: String,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct ApplyResult {
    pub files: BTreeMap<String, String>,
    pub succeeded: usize,
    pub failed: usize,
    pub errors: Vec<ApplyError>,
}

fn hash_equals(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => false,
    }
}

fn normalize_short_id(value: &str) -> String {
    let mut out = String::new();
    for ch in value.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if matches!(ch, '-' | '_' | ' ') {
            continue;
        }
        if out.len() == 8 {
            break;
        }
    }
    if out.is_empty() {
        "ordoa".to_string()
    } else {
        out
    }
}

fn allocate_conflict_path(
    relative_path: &str,
    device_short_id: &str,
    stamp: &str,
    used_paths: &HashSet<String>,
) -> Result<String, String> {
    let (directory, name) = match relative_path.rfind('/') {
        Some(index) => (&relative_path[..index], &relative_path[index + 1..]),
        None => ("", relative_path),
    };
    let dot = name.rfind('.');
    let has_extension = match dot {
        Some(index) => index > 0 && index < name.len() - 1,
        None => false,
    };
    let (stem, extension) = if has_extension {
        (&name[..dot.unwrap()], &name[dot.unwrap()..])
    } else {
        (name, "")
    };
    let short_id = normalize_short_id(device_short_id);
    for attempt in 1..10_000 {
        let counter = if attempt == 1 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let suffix = format!(" (ordoa-conflict-{short_id}-{stamp}{counter})");
        let candidate = if directory.is_empty() {
            format!("{stem}{suffix}{extension}")
        } else {
            format!("{directory}/{stem}{suffix}{extension}")
        };
        if is_path_free(&candidate, used_paths) {
            return Ok(candidate);
        }
    }
    Err("无法为冲突文件生成唯一名称".into())
}

fn is_path_free(candidate: &str, used_paths: &HashSet<String>) -> bool {
    if used_paths.contains(candidate) {
        return false;
    }
    let mut index = candidate.find('/');
    while let Some(position) = index {
        if used_paths.contains(&candidate[..position]) {
            return false;
        }
        index = candidate[position + 1..]
            .find('/')
            .map(|offset| position + 1 + offset);
    }
    let prefix = format!("{candidate}/");
    if used_paths.iter().any(|path| path.starts_with(&prefix)) {
        return false;
    }
    true
}

fn ensure_no_file_directory_collisions<'a>(
    paths: impl IntoIterator<Item = &'a String>,
) -> Result<(), String> {
    let set: HashSet<&str> = paths.into_iter().map(|value| value.as_str()).collect();
    for path in &set {
        let mut index = path.find('/');
        while let Some(position) = index {
            let ancestor = &path[..position];
            if set.contains(ancestor) {
                return Err(format!("路径冲突：{ancestor} 同时被当作文件和文件夹"));
            }
            index = path[position + 1..]
                .find('/')
                .map(|offset| position + 1 + offset);
        }
    }
    Ok(())
}

pub fn plan_impl(
    workspace_root: &str,
    briefcase_root: &str,
    baseline: &BTreeMap<String, String>,
    policy: ConflictPolicy,
    device_short_id: &str,
    job: Option<&Job>,
    mut progress: Option<&mut ProgressReporter>,
) -> Result<Plan, String> {
    validate_layout_paths(workspace_root, briefcase_root)?;
    let config = read_config_at(briefcase_root)?;
    let exclusions = BriefcaseExclusions::new(&config.exclude);
    let baseline_files: BTreeMap<String, String> = baseline
        .iter()
        .filter(|(key, value)| !key.is_empty() && !value.is_empty())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();

    let workspace_files = scan_side(
        workspace_root,
        &exclusions,
        "scanningWorkspace",
        job,
        progress.as_deref_mut(),
    )?;
    if let Some(reporter) = progress.as_deref_mut() {
        reporter.set_stage("scanningBriefcase", 0, 0);
    }
    let briefcase_files = scan_side(
        briefcase_root,
        &exclusions,
        "scanningBriefcase",
        job,
        progress.as_deref_mut(),
    )?;

    let mut keys: BTreeSet<String> = BTreeSet::new();
    keys.extend(workspace_files.keys().cloned());
    keys.extend(briefcase_files.keys().cloned());
    keys.extend(baseline_files.keys().cloned());

    // Android 上保守地把目标视为可能大小写不敏感：拒绝仅大小写不同的路径。
    let mut seen_folded: HashMap<String, String> = HashMap::new();
    for key in &keys {
        let folded = key.to_lowercase();
        if let Some(previous) = seen_folded.get(&folded) {
            if previous != key {
                return Err(format!(
                    "存在仅大小写不同的路径，目标文件系统无法区分：{previous} / {key}"
                ));
            }
        } else {
            seen_folded.insert(folded, key.clone());
        }
    }
    ensure_no_file_directory_collisions(workspace_files.keys().chain(briefcase_files.keys()))?;

    let mut changes = Vec::new();
    let mut reconciled_files = BTreeMap::new();
    let mut reconciled_deletions = Vec::new();
    let mut used_paths: HashSet<String> = keys.iter().cloned().collect();
    let stamp = utc_conflict_stamp(unix_secs());

    for key in keys {
        if job.map(|job| job.is_cancelled()).unwrap_or(false) {
            return Err("已取消".into());
        }
        let local_hash = workspace_files.get(&key).map(|file| file.hash.clone());
        let briefcase_hash = briefcase_files.get(&key).map(|file| file.hash.clone());
        let baseline_hash = baseline_files.get(&key).cloned();

        if hash_equals(local_hash.as_deref(), briefcase_hash.as_deref()) {
            match local_hash {
                Some(hash) => {
                    reconciled_files.insert(key.clone(), hash.to_ascii_lowercase());
                }
                None => reconciled_deletions.push(key.clone()),
            }
            continue;
        }
        if hash_equals(local_hash.as_deref(), baseline_hash.as_deref()) {
            if briefcase_hash.is_none() {
                changes.push(Change {
                    relative_path: key.clone(),
                    kind: ChangeKind::DeleteLocal,
                    local_hash,
                    briefcase_hash: None,
                    conflict_path: None,
                });
            } else {
                changes.push(Change {
                    relative_path: key.clone(),
                    kind: ChangeKind::DownloadBriefcase,
                    local_hash,
                    briefcase_hash,
                    conflict_path: None,
                });
            }
            continue;
        }
        if hash_equals(briefcase_hash.as_deref(), baseline_hash.as_deref()) {
            if local_hash.is_none() {
                changes.push(Change {
                    relative_path: key.clone(),
                    kind: ChangeKind::DeleteBriefcase,
                    local_hash: None,
                    briefcase_hash,
                    conflict_path: None,
                });
            } else {
                changes.push(Change {
                    relative_path: key.clone(),
                    kind: ChangeKind::UploadLocal,
                    local_hash,
                    briefcase_hash,
                    conflict_path: None,
                });
            }
            continue;
        }
        // 两侧相对基线都发生了变化。
        if local_hash.is_none() {
            changes.push(Change {
                relative_path: key.clone(),
                kind: ChangeKind::DownloadBriefcase,
                local_hash: None,
                briefcase_hash,
                conflict_path: None,
            });
            continue;
        }
        if briefcase_hash.is_none() {
            changes.push(Change {
                relative_path: key.clone(),
                kind: ChangeKind::UploadLocal,
                local_hash,
                briefcase_hash: None,
                conflict_path: None,
            });
            continue;
        }
        match policy {
            ConflictPolicy::PreferLocal => changes.push(Change {
                relative_path: key.clone(),
                kind: ChangeKind::ConflictUseLocal,
                local_hash,
                briefcase_hash,
                conflict_path: None,
            }),
            ConflictPolicy::PreferBriefcase => changes.push(Change {
                relative_path: key.clone(),
                kind: ChangeKind::ConflictUseBriefcase,
                local_hash,
                briefcase_hash,
                conflict_path: None,
            }),
            ConflictPolicy::KeepBoth => {
                let conflict_path =
                    allocate_conflict_path(&key, device_short_id, &stamp, &used_paths)?;
                used_paths.insert(conflict_path.clone());
                changes.push(Change {
                    relative_path: key.clone(),
                    kind: ChangeKind::ConflictKeepBoth,
                    local_hash,
                    briefcase_hash,
                    conflict_path: Some(conflict_path),
                });
            }
        }
    }

    if let Some(reporter) = progress.as_deref_mut() {
        reporter.update(
            "scanningBriefcase",
            briefcase_files.len() as u64,
            briefcase_files.values().map(|file| file.size).sum(),
            "",
            true,
        );
    }

    Ok(Plan {
        config,
        changes,
        reconciled_files,
        reconciled_deletions,
    })
}

fn update_baseline(files: &mut BTreeMap<String, String>, change: &Change) {
    match change.kind {
        ChangeKind::UploadLocal | ChangeKind::ConflictUseLocal => {
            if let Some(hash) = &change.local_hash {
                files.insert(change.relative_path.clone(), hash.to_ascii_lowercase());
            }
        }
        ChangeKind::DownloadBriefcase | ChangeKind::ConflictUseBriefcase => {
            if let Some(hash) = &change.briefcase_hash {
                files.insert(change.relative_path.clone(), hash.to_ascii_lowercase());
            }
        }
        ChangeKind::DeleteLocal | ChangeKind::DeleteBriefcase => {
            files.remove(&change.relative_path);
        }
        ChangeKind::ConflictKeepBoth => {
            if let Some(hash) = &change.briefcase_hash {
                files.insert(change.relative_path.clone(), hash.to_ascii_lowercase());
            }
            if let (Some(path), Some(hash)) = (&change.conflict_path, &change.local_hash) {
                files.insert(path.clone(), hash.to_ascii_lowercase());
            }
        }
    }
}

fn upload_change(
    workspace_root: &str,
    briefcase_root: &str,
    change: &Change,
    job: Option<&Job>,
) -> Result<(), String> {
    let expected_local = change
        .local_hash
        .as_deref()
        .ok_or_else(|| "缺少参数".to_string())?;
    let expected_briefcase = change.briefcase_hash.as_deref();
    let local_path = join_relative(workspace_root, &change.relative_path)?;
    verify_expected(&local_path, Some(expected_local), job)?;
    ensure_parent(briefcase_root, &change.relative_path, job)?;
    let briefcase_path = join_relative(briefcase_root, &change.relative_path)?;
    verify_expected(&briefcase_path, expected_briefcase, job)?;
    copy_atomic(
        &local_path,
        briefcase_root,
        &change.relative_path,
        expected_local,
        expected_briefcase.is_some(),
        job,
    )
}

fn download_change(
    workspace_root: &str,
    briefcase_root: &str,
    change: &Change,
    job: Option<&Job>,
) -> Result<(), String> {
    let expected_briefcase = change
        .briefcase_hash
        .as_deref()
        .ok_or_else(|| "缺少参数".to_string())?;
    let expected_local = change.local_hash.as_deref();
    let briefcase_path = join_relative(briefcase_root, &change.relative_path)?;
    verify_expected(&briefcase_path, Some(expected_briefcase), job)?;
    ensure_parent(workspace_root, &change.relative_path, job)?;
    let local_path = join_relative(workspace_root, &change.relative_path)?;
    verify_expected(&local_path, expected_local, job)?;
    copy_atomic(
        &briefcase_path,
        workspace_root,
        &change.relative_path,
        expected_briefcase,
        expected_local.is_some(),
        job,
    )
}

fn delete_change(path: &str, expected_hash: Option<&str>, job: Option<&Job>) -> Result<(), String> {
    let expected = expected_hash.ok_or_else(|| "缺少参数".to_string())?;
    verify_expected(path, Some(expected), job)?;
    vfs::remove_one(path)
}

fn keep_both_change(
    workspace_root: &str,
    briefcase_root: &str,
    change: &Change,
    job: Option<&Job>,
) -> Result<(), String> {
    let conflict_relative = change
        .conflict_path
        .as_deref()
        .ok_or_else(|| "冲突操作缺少冲突文件名".to_string())?;
    let local_hash = change
        .local_hash
        .as_deref()
        .ok_or_else(|| "缺少参数".to_string())?;
    let briefcase_hash = change
        .briefcase_hash
        .as_deref()
        .ok_or_else(|| "缺少参数".to_string())?;
    let local_path = join_relative(workspace_root, &change.relative_path)?;
    let briefcase_path = join_relative(briefcase_root, &change.relative_path)?;
    let local_conflict_path = join_relative(workspace_root, conflict_relative)?;
    let briefcase_conflict_path = join_relative(briefcase_root, conflict_relative)?;

    verify_expected(&local_path, Some(local_hash), job)?;
    verify_expected(&briefcase_path, Some(briefcase_hash), job)?;
    verify_expected(&local_conflict_path, None, job)?;
    verify_expected(&briefcase_conflict_path, None, job)?;

    let mut created_local_conflict = false;
    let mut created_briefcase_conflict = false;
    let outcome = (|| -> Result<(), String> {
        copy_atomic(
            &local_path,
            workspace_root,
            conflict_relative,
            local_hash,
            false,
            job,
        )?;
        created_local_conflict = true;
        copy_atomic(
            &local_conflict_path,
            briefcase_root,
            conflict_relative,
            local_hash,
            false,
            job,
        )?;
        created_briefcase_conflict = true;
        verify_expected(&local_path, Some(local_hash), job)?;
        verify_expected(&briefcase_path, Some(briefcase_hash), job)?;
        copy_atomic(
            &briefcase_path,
            workspace_root,
            &change.relative_path,
            briefcase_hash,
            true,
            job,
        )
    })();
    if outcome.is_err() {
        if created_briefcase_conflict {
            best_effort_remove(&briefcase_conflict_path);
        }
        if created_local_conflict {
            best_effort_remove(&local_conflict_path);
        }
    }
    outcome
}

fn apply_change(
    workspace_root: &str,
    briefcase_root: &str,
    change: &Change,
    job: Option<&Job>,
) -> Result<(), String> {
    match change.kind {
        ChangeKind::UploadLocal | ChangeKind::ConflictUseLocal => {
            upload_change(workspace_root, briefcase_root, change, job)
        }
        ChangeKind::DownloadBriefcase | ChangeKind::ConflictUseBriefcase => {
            download_change(workspace_root, briefcase_root, change, job)
        }
        ChangeKind::DeleteLocal => {
            let path = join_relative(workspace_root, &change.relative_path)?;
            delete_change(&path, change.local_hash.as_deref(), job)
        }
        ChangeKind::DeleteBriefcase => {
            let path = join_relative(briefcase_root, &change.relative_path)?;
            delete_change(&path, change.briefcase_hash.as_deref(), job)
        }
        ChangeKind::ConflictKeepBoth => {
            keep_both_change(workspace_root, briefcase_root, change, job)
        }
    }
}

pub fn apply_impl(
    workspace_root: &str,
    briefcase_root: &str,
    plan: &Plan,
    baseline: &BTreeMap<String, String>,
    job: Option<&Job>,
    mut progress: Option<&mut ProgressReporter>,
) -> Result<ApplyResult, String> {
    validate_layout_paths(workspace_root, briefcase_root)?;
    let mut files: BTreeMap<String, String> = baseline
        .iter()
        .filter(|(key, value)| !key.is_empty() && !value.is_empty())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for (key, value) in &plan.reconciled_files {
        files.insert(key.clone(), value.clone());
    }
    for key in &plan.reconciled_deletions {
        files.remove(key);
    }

    let mut errors = Vec::new();
    let mut succeeded = 0usize;
    let total = plan.changes.len();
    for (index, change) in plan.changes.iter().enumerate() {
        if job.map(|job| job.is_cancelled()).unwrap_or(false) {
            errors.push(ApplyError {
                relative_path: change.relative_path.clone(),
                message: "已取消".into(),
            });
            break;
        }
        if let Some(reporter) = progress.as_deref_mut() {
            reporter.applying(index as u64, &change.relative_path);
        }
        match apply_change(workspace_root, briefcase_root, change, job) {
            Ok(_) => {
                update_baseline(&mut files, change);
                succeeded += 1;
            }
            Err(error) => {
                let cancelled =
                    error == "已取消" || job.map(|job| job.is_cancelled()).unwrap_or(false);
                errors.push(ApplyError {
                    relative_path: change.relative_path.clone(),
                    message: error,
                });
                if cancelled {
                    break;
                }
            }
        }
    }
    if let Some(reporter) = progress.as_deref_mut() {
        reporter.update("applying", total as u64, 0, "", true);
    }
    Ok(ApplyResult {
        files,
        succeeded,
        failed: total.saturating_sub(succeeded),
        errors,
    })
}

// ---------------------------------------------------------------------------
// 本机状态 `briefcases.json`
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Binding {
    #[serde(default)]
    briefcase_id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    briefcase: Endpoint,
    #[serde(default)]
    workspace: Endpoint,
    #[serde(default)]
    last_sync_at: Option<String>,
    #[serde(default)]
    conflict_policy: ConflictPolicy,
    #[serde(default)]
    files: BTreeMap<String, String>,
}

impl Default for Endpoint {
    fn default() -> Self {
        Self {
            kind: default_endpoint_kind(),
            connection_id: None,
            path: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalState {
    #[serde(default = "default_state_version")]
    version: i32,
    #[serde(default)]
    device_id: String,
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    bindings: Vec<Binding>,
}

fn default_state_version() -> i32 {
    1
}

impl Default for LocalState {
    fn default() -> Self {
        Self {
            version: 1,
            device_id: String::new(),
            device_name: String::new(),
            bindings: Vec::new(),
        }
    }
}

static STORE_LOCK: Mutex<()> = Mutex::new(());

fn store_path() -> Result<PathBuf, String> {
    let dir = remote::config_dir().ok_or_else(|| "配置目录不可用".to_string())?;
    Ok(dir.join("briefcases.json"))
}

fn normalize_state(state: &mut LocalState) -> bool {
    let mut changed = false;
    if state.version <= 0 {
        state.version = 1;
        changed = true;
    }
    let normalized_id = normalize_uuid(&state.device_id);
    match normalized_id {
        Some(id) if id != state.device_id => {
            state.device_id = id;
            changed = true;
        }
        None => {
            state.device_id = new_uuid_v4();
            changed = true;
        }
        _ => {}
    }
    if state.device_name.trim().is_empty() {
        state.device_name = "Ordo Android".into();
        changed = true;
    }
    let original_bindings = state.bindings.len();
    let mut bindings = Vec::new();
    for mut binding in std::mem::take(&mut state.bindings) {
        let Some(id) = normalize_uuid(&binding.briefcase_id) else {
            changed = true;
            continue;
        };
        if id != binding.briefcase_id {
            binding.briefcase_id = id;
            changed = true;
        }
        if normalize_endpoint(&mut binding.briefcase).is_err() {
            changed = true;
            continue;
        }
        if normalize_endpoint(&mut binding.workspace).is_err() {
            changed = true;
            continue;
        }
        bindings.push(binding);
    }
    if bindings.len() != original_bindings {
        changed = true;
    }
    state.bindings = bindings;
    changed
}

fn load_state_at(path: &Path) -> LocalState {
    let Ok(text) = fs::read_to_string(path) else {
        return LocalState::default();
    };
    serde_json::from_str::<LocalState>(&text).unwrap_or_default()
}

fn save_state_at(path: &Path, state: &LocalState) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let text = serde_json::to_string_pretty(state).map_err(|e| format!("序列化失败：{e}"))?;
    crate::atomic::write(path, text.as_bytes()).map_err(|e| format!("保存失败：{e}"))
}

fn load_store_locked() -> Result<(PathBuf, LocalState), String> {
    let path = store_path()?;
    let existed = path.exists();
    let mut state = load_state_at(&path);
    let changed = normalize_state(&mut state);
    if !existed || changed {
        save_state_at(&path, &state)?;
    }
    Ok((path, state))
}

fn device_short_id(device_id: &str) -> String {
    let raw = device_id.replace('-', "").to_ascii_lowercase();
    if raw.len() >= 8 {
        raw[..8].to_string()
    } else {
        format!("{raw:0<8}")
    }
}

fn endpoint_json(endpoint: &Endpoint) -> Value {
    json!({
        "kind": endpoint.kind,
        "connectionId": endpoint.connection_id,
        "path": endpoint.path,
    })
}

fn binding_summary(binding: &Binding) -> Value {
    json!({
        "briefcaseId": binding.briefcase_id,
        "name": binding.name,
        "briefcase": endpoint_json(&binding.briefcase),
        "workspace": endpoint_json(&binding.workspace),
        "lastSyncAt": binding.last_sync_at,
        "conflictPolicy": binding.conflict_policy.as_str(),
    })
}

fn state_json(state: &LocalState) -> Value {
    json!({
        "deviceId": state.device_id,
        "deviceName": state.device_name,
        "deviceShortId": device_short_id(&state.device_id),
        "bindings": state.bindings.iter().map(binding_summary).collect::<Vec<_>>(),
    })
}

fn find_binding_mut<'a>(state: &'a mut LocalState, id: &str) -> Option<&'a mut Binding> {
    state
        .bindings
        .iter_mut()
        .find(|binding| binding.briefcase_id.eq_ignore_ascii_case(id))
}

fn find_binding(state: &LocalState, id: &str) -> Option<Binding> {
    state
        .bindings
        .iter()
        .find(|binding| binding.briefcase_id.eq_ignore_ascii_case(id))
        .cloned()
}

// ---------------------------------------------------------------------------
// 供 FFI 调用的入口
// ---------------------------------------------------------------------------

pub fn state() -> Result<Value, String> {
    let _guard = STORE_LOCK.lock().map_err(|_| "状态锁不可用".to_string())?;
    let (_, state) = load_store_locked()?;
    Ok(state_json(&state))
}

pub fn bind(
    briefcase_path: &str,
    workspace_path: &str,
    name: &str,
    patterns: &[String],
    bind_existing: bool,
) -> Result<Value, String> {
    let briefcase_endpoint = make_endpoint(briefcase_path)?;
    let workspace_endpoint = make_endpoint(workspace_path)?;
    validate_endpoint_layout(&workspace_endpoint, &briefcase_endpoint)?;
    let bp = endpoint_operation_path(&briefcase_endpoint)?;
    endpoint_operation_path(&workspace_endpoint)?;
    let config = if bind_existing {
        read_config_at(&bp)?
    } else {
        create_config_at(&bp, name, patterns)?
    };
    let briefcase_id = config.id.clone();
    let display_name = match config.name.as_deref() {
        Some(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => path_name(&bp),
    };

    let _guard = STORE_LOCK.lock().map_err(|_| "状态锁不可用".to_string())?;
    let (path, mut state) = load_store_locked()?;
    let existing = find_binding(&state, &briefcase_id);
    let keep_baseline = existing
        .as_ref()
        .map(|binding| {
            endpoint_equals(&binding.briefcase, &briefcase_endpoint)
                && endpoint_equals(&binding.workspace, &workspace_endpoint)
        })
        .unwrap_or(false);
    let policy = existing
        .as_ref()
        .map(|binding| binding.conflict_policy)
        .unwrap_or_default();
    let last_sync_at = if keep_baseline {
        existing
            .as_ref()
            .and_then(|binding| binding.last_sync_at.clone())
    } else {
        None
    };
    let files = if keep_baseline {
        existing
            .as_ref()
            .map(|binding| binding.files.clone())
            .unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    let binding = Binding {
        briefcase_id: briefcase_id.clone(),
        name: display_name,
        briefcase: briefcase_endpoint,
        workspace: workspace_endpoint,
        last_sync_at,
        conflict_policy: policy,
        files,
    };
    match find_binding_mut(&mut state, &briefcase_id) {
        Some(slot) => *slot = binding.clone(),
        None => state.bindings.push(binding.clone()),
    }
    save_state_at(&path, &state)?;
    Ok(binding_summary(&binding))
}

pub fn remove_binding(id: &str) -> Result<bool, String> {
    let _active = acquire_active(id)?;
    let _guard = STORE_LOCK.lock().map_err(|_| "状态锁不可用".to_string())?;
    let (path, mut state) = load_store_locked()?;
    let before = state.bindings.len();
    state
        .bindings
        .retain(|binding| !binding.briefcase_id.eq_ignore_ascii_case(id));
    let removed = state.bindings.len() != before;
    if removed {
        save_state_at(&path, &state)?;
    }
    Ok(removed)
}

pub fn set_policy(id: &str, policy: &str) -> Result<Value, String> {
    let policy = ConflictPolicy::from_str(policy)?;
    let _guard = STORE_LOCK.lock().map_err(|_| "状态锁不可用".to_string())?;
    let (path, mut state) = load_store_locked()?;
    let Some(binding) = find_binding_mut(&mut state, id) else {
        return Err("公文包不存在或已被移除".into());
    };
    binding.conflict_policy = policy;
    let summary = binding_summary(binding);
    save_state_at(&path, &state)?;
    Ok(summary)
}

pub fn set_exclusions(id: &str, patterns: &[String]) -> Result<Value, String> {
    let _active = acquire_active(id)?;
    let binding = {
        let _guard = STORE_LOCK.lock().map_err(|_| "状态锁不可用".to_string())?;
        let (_, state) = load_store_locked()?;
        find_binding(&state, id).ok_or_else(|| "公文包不存在或已被移除".to_string())?
    };
    let bp = endpoint_operation_path(&binding.briefcase)?;
    let mut config = read_config_at(&bp)?;
    let normalized = parse_exclusion_lines(patterns);
    config.map.insert(
        "exclude".into(),
        Value::Array(normalized.into_iter().map(Value::String).collect()),
    );
    let written = write_config_at(&bp, config.map, true)?;
    Ok(Value::Object(written.map))
}

static PLAN_SEQ: AtomicU64 = AtomicU64::new(1);
static PLANS: OnceLock<Mutex<HashMap<u64, StoredPlan>>> = OnceLock::new();

struct StoredPlan {
    briefcase_id: String,
    plan: Plan,
}

fn plans() -> &'static Mutex<HashMap<u64, StoredPlan>> {
    PLANS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn plan(id: &str, job_id: u64) -> Result<Value, String> {
    let _active = acquire_active(id)?;
    let binding = {
        let _guard = STORE_LOCK.lock().map_err(|_| "状态锁不可用".to_string())?;
        let (_, state) = load_store_locked()?;
        find_binding(&state, id).ok_or_else(|| "公文包不存在或已被移除".to_string())?
    };
    validate_endpoint_layout(&binding.workspace, &binding.briefcase)?;
    let workspace_root = endpoint_operation_path(&binding.workspace)?;
    let briefcase_root = endpoint_operation_path(&binding.briefcase)?;
    let short_id = {
        let _guard = STORE_LOCK.lock().map_err(|_| "状态锁不可用".to_string())?;
        let (_, state) = load_store_locked()?;
        device_short_id(&state.device_id)
    };
    let job = if job_id != 0 {
        crate::jobs::get(job_id)
    } else {
        None
    };
    let mut reporter = ProgressReporter::new(id, "scanningWorkspace");
    let plan = plan_impl(
        &workspace_root,
        &briefcase_root,
        &binding.files,
        binding.conflict_policy,
        &short_id,
        job.as_deref(),
        Some(&mut reporter),
    )?;
    let mut binding = binding;
    if let Some(name) = plan.config.name.as_deref() {
        if !name.trim().is_empty() && name != binding.name {
            binding.name = name.to_string();
            let _guard = STORE_LOCK.lock().map_err(|_| "状态锁不可用".to_string())?;
            let (path, mut state) = load_store_locked()?;
            if let Some(slot) = find_binding_mut(&mut state, &binding.briefcase_id) {
                slot.name = binding.name.clone();
                save_state_at(&path, &state)?;
            }
        }
    }
    let plan_id = PLAN_SEQ.fetch_add(1, Ordering::Relaxed);
    {
        let mut guard = plans().lock().map_err(|_| "状态锁不可用".to_string())?;
        guard.retain(|_, stored| !stored.briefcase_id.eq_ignore_ascii_case(id));
        if guard.len() >= 16 {
            guard.clear();
        }
        guard.insert(
            plan_id,
            StoredPlan {
                briefcase_id: binding.briefcase_id.clone(),
                plan: plan.clone(),
            },
        );
    }
    Ok(json!({
        "planId": plan_id,
        "briefcaseId": binding.briefcase_id,
        "binding": binding_summary(&binding),
        "config": Value::Object(plan.config.map.clone()),
        "changes": plan.changes,
        "uploadCount": plan.upload_count(),
        "downloadCount": plan.download_count(),
        "deleteCount": plan.delete_count(),
        "conflictCount": plan.conflict_count(),
        "hasChanges": !plan.changes.is_empty(),
    }))
}

pub fn apply(id: &str, plan_json: &str, job_id: u64) -> Result<Value, String> {
    let request: Value =
        serde_json::from_str(plan_json).map_err(|_| "同步计划已失效，请重新扫描".to_string())?;
    let plan_id = request["planId"]
        .as_u64()
        .ok_or_else(|| "同步计划已失效，请重新扫描".to_string())?;
    let _active = acquire_active(id)?;
    let binding = {
        let _guard = STORE_LOCK.lock().map_err(|_| "状态锁不可用".to_string())?;
        let (_, state) = load_store_locked()?;
        find_binding(&state, id).ok_or_else(|| "公文包不存在或已被移除".to_string())?
    };
    validate_endpoint_layout(&binding.workspace, &binding.briefcase)?;
    let workspace_root = endpoint_operation_path(&binding.workspace)?;
    let briefcase_root = endpoint_operation_path(&binding.briefcase)?;
    let stored = {
        let mut guard = plans().lock().map_err(|_| "状态锁不可用".to_string())?;
        match guard.remove(&plan_id) {
            Some(stored)
                if stored
                    .briefcase_id
                    .eq_ignore_ascii_case(&binding.briefcase_id) =>
            {
                stored
            }
            Some(stored) => {
                guard.insert(plan_id, stored);
                return Err("同步计划已失效，请重新扫描".into());
            }
            None => return Err("同步计划已失效，请重新扫描".into()),
        }
    };
    let job = if job_id != 0 {
        crate::jobs::get(job_id)
    } else {
        None
    };
    let mut reporter = ProgressReporter::new(id, "applying");
    let result = apply_impl(
        &workspace_root,
        &briefcase_root,
        &stored.plan,
        &binding.files,
        job.as_deref(),
        Some(&mut reporter),
    )?;

    let mut updated = binding.clone();
    updated.files = result.files.clone();
    updated.last_sync_at = Some(now_iso8601());
    {
        let _guard = STORE_LOCK.lock().map_err(|_| "状态锁不可用".to_string())?;
        let (path, mut state) = load_store_locked()?;
        if let Some(slot) = find_binding_mut(&mut state, &binding.briefcase_id) {
            *slot = updated.clone();
            save_state_at(&path, &state)?;
        }
    }
    Ok(json!({
        "succeeded": result.succeeded,
        "failed": result.failed,
        "errors": result.errors,
        "hasFailures": result.failed > 0,
        "binding": binding_summary(&updated),
    }))
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "ordo_briefcase_{name}_{}_{}",
                std::process::id(),
                uuid_simple()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn str(&self) -> String {
            self.path.to_string_lossy().into_owned()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn exclusions_match_portable_rules() {
        let exclusions = BriefcaseExclusions::new(&[
            "*.tmp".into(),
            "node_modules/".into(),
            "/root.txt".into(),
            "docs/*.md".into(),
            "a/**/b".into(),
            "**/*.log".into(),
        ]);
        let cases: &[(&str, bool, bool)] = &[
            ("note.tmp", false, true),
            ("dir/NOTE.TMP", false, true),
            ("note.tmp/child.txt", false, true),
            ("node_modules", false, false),
            ("node_modules", true, true),
            ("x/node_modules/y.js", false, true),
            ("root.txt", false, true),
            ("sub/root.txt", false, false),
            ("docs/a.md", false, true),
            ("docs/sub/a.md", false, false),
            ("docs/a.txt", false, false),
            ("a/b", false, true),
            ("a/x/b", false, true),
            ("a/x/y/b", false, true),
            ("foo.log", false, true),
            ("logs/SUB/foo.LOG", false, true),
            ("keep.txt", false, false),
        ];
        for (path, is_dir, expected) in cases {
            assert_eq!(
                exclusions.is_excluded(path, *is_dir),
                *expected,
                "pattern mismatch for {path} (dir={is_dir})"
            );
        }
    }

    #[test]
    fn reserved_paths_are_detected() {
        assert!(is_reserved_relative_path(".ordoa-briefcase.json"));
        assert!(is_reserved_relative_path(
            "sub/.ordoa-briefcase.tmp-123/part"
        ));
        assert!(!is_reserved_relative_path("sub/.ordoa-briefcase.json"));
        assert!(!is_reserved_relative_path("normal.txt"));
    }

    #[test]
    fn config_round_trips_and_preserves_unknown_fields() {
        let root = TempDir::new("config");
        let id = new_uuid_v4();
        let raw = format!(
            r#"{{
  "format": "ordoa-briefcase",
  "version": 1,
  "id": "{}",
  "name": "USB",
  "createdAt": "2026-12-14T00:00:00Z",
  "exclude": ["*.tmp", "cache/"],
  "futureField": {{ "keep": true }}
}}"#,
            id.to_uppercase()
        );
        fs::write(root.path.join(CONFIG_FILE_NAME), raw).unwrap();
        let mut config = read_config_at(&root.str()).unwrap();
        assert_eq!(config.id, id);
        assert_eq!(config.name.as_deref(), Some("USB"));
        assert_eq!(config.exclude, vec!["*.tmp", "cache/"]);
        assert_eq!(config.map["futureField"]["keep"], true);

        config
            .map
            .insert("exclude".into(), json!(["*.tmp", "cache/", "*.log"]));
        let written = write_config_at(&root.str(), config.map.clone(), true).unwrap();
        assert_eq!(written.exclude, vec!["*.tmp", "cache/", "*.log"]);
        let text = fs::read_to_string(root.path.join(CONFIG_FILE_NAME)).unwrap();
        assert!(text.contains("futureField"));
        assert!(text.contains("*.log"));
        assert!(!text.starts_with('\u{feff}'));
        assert!(text.ends_with('\n'));

        // UTF-8 BOM 应可读取。
        fs::write(
            root.path.join(CONFIG_FILE_NAME),
            format!("\u{feff}{}", text),
        )
        .unwrap();
        assert_eq!(read_config_at(&root.str()).unwrap().exclude.len(), 3);
    }

    #[test]
    fn config_rejects_invalid_or_newer_format() {
        let root = TempDir::new("badconfig");
        let path = root.path.join(CONFIG_FILE_NAME);
        fs::write(
            &path,
            r#"{"format":"other","version":1,"id":"5f0c7e1a-0000-4000-8000-000000000001"}"#,
        )
        .unwrap();
        assert!(read_config_at(&root.str()).is_err());
        fs::write(
            &path,
            r#"{"format":"ordoa-briefcase","version":99,"id":"5f0c7e1a-0000-4000-8000-000000000001"}"#,
        )
        .unwrap();
        let error = read_config_at(&root.str()).unwrap_err();
        assert!(error.contains("升级"));
    }

    #[test]
    fn create_writes_hidden_config_and_refuses_duplicate() {
        let root = TempDir::new("create");
        let config = create_config_at(
            &root.str(),
            "My USB",
            &["*.tmp".into(), "node_modules/".into()],
        )
        .unwrap();
        assert_eq!(config.map["format"], FORMAT);
        assert_eq!(config.map["version"], 1);
        assert!(normalize_uuid(&config.id).is_some());
        let config_path = root.path.join(CONFIG_FILE_NAME);
        assert!(config_path.exists());
        assert!(fs::read_to_string(config_path)
            .unwrap()
            .contains("node_modules/"));
        assert!(create_config_at(&root.str(), "", &[]).is_err());
    }

    #[test]
    fn store_persists_device_and_bindings() {
        let root = TempDir::new("store");
        let path = root.path.join("config/briefcases.json");
        let mut state = LocalState::default();
        assert!(normalize_state(&mut state));
        assert!(normalize_uuid(&state.device_id).is_some());
        let short = device_short_id(&state.device_id);
        assert_eq!(short.len(), 8);
        let binding = Binding {
            briefcase_id: new_uuid_v4(),
            name: "USB".into(),
            briefcase: Endpoint::local("/usb".into()),
            workspace: Endpoint::local("/home/user/docs".into()),
            last_sync_at: None,
            conflict_policy: ConflictPolicy::KeepBoth,
            files: BTreeMap::from([("a.txt".to_string(), "a".repeat(64))]),
        };
        state.bindings.push(binding.clone());
        save_state_at(&path, &state).unwrap();

        let mut reloaded = load_state_at(&path);
        assert!(!normalize_state(&mut reloaded));
        assert_eq!(reloaded.device_id, state.device_id);
        assert_eq!(reloaded.bindings.len(), 1);
        assert_eq!(reloaded.bindings[0].briefcase_id, binding.briefcase_id);
        assert_eq!(
            reloaded.bindings[0].files.get("a.txt").map(String::as_str),
            Some("a".repeat(64).as_str())
        );

        // 兼容桌面枚举数值形式。
        let raw = fs::read_to_string(&path)
            .unwrap()
            .replace("\"keepBoth\"", "1");
        fs::write(&path, raw).unwrap();
        assert_eq!(
            load_state_at(&path).bindings[0].conflict_policy,
            ConflictPolicy::PreferLocal
        );
    }

    #[test]
    fn validate_layout_rejects_same_or_nested_roots() {
        let root = TempDir::new("layout");
        let workspace = root.path.join("work");
        let nested = workspace.join("briefcase");
        fs::create_dir_all(&nested).unwrap();
        let workspace = workspace.to_string_lossy().into_owned();
        let nested = nested.to_string_lossy().into_owned();
        assert!(validate_layout_paths(&workspace, &workspace).is_err());
        assert!(validate_layout_paths(&workspace, &nested).is_err());
        assert!(validate_layout_paths(&nested, &workspace).is_err());
        let other = root.path.join("other");
        assert!(validate_layout_paths(&workspace, &other.to_string_lossy()).is_ok());
    }

    struct SyncFixture {
        root: TempDir,
        briefcase: String,
        workspace: String,
    }

    impl SyncFixture {
        fn new(name: &str) -> Self {
            let root = TempDir::new(name);
            let briefcase = root.path.join("usb");
            let workspace = root.path.join("workspace");
            fs::create_dir_all(&briefcase).unwrap();
            fs::create_dir_all(&workspace).unwrap();
            let briefcase = briefcase.to_string_lossy().into_owned();
            let workspace = workspace.to_string_lossy().into_owned();
            Self {
                root,
                briefcase,
                workspace,
            }
        }

        fn create_config(&self, excludes: &[&str]) -> ConfigDoc {
            create_config_at(
                &self.briefcase,
                "Test",
                &excludes
                    .iter()
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        }

        fn plan(
            &self,
            baseline: &BTreeMap<String, String>,
            policy: ConflictPolicy,
            short_id: &str,
        ) -> Result<Plan, String> {
            plan_impl(
                &self.workspace,
                &self.briefcase,
                baseline,
                policy,
                short_id,
                None,
                None,
            )
        }

        fn apply(&self, plan: &Plan, baseline: &BTreeMap<String, String>) -> ApplyResult {
            apply_impl(&self.workspace, &self.briefcase, plan, baseline, None, None).unwrap()
        }

        fn sync(&self, baseline: BTreeMap<String, String>) -> BTreeMap<String, String> {
            let plan = self
                .plan(&baseline, ConflictPolicy::KeepBoth, "device01")
                .unwrap();
            let result = self.apply(&plan, &baseline);
            assert_eq!(result.failed, 0, "errors: {:?}", result.errors);
            result.files
        }

        fn workspace_path(&self, relative: &str) -> PathBuf {
            self.root.path.join("workspace").join(relative)
        }

        fn briefcase_path(&self, relative: &str) -> PathBuf {
            self.root.path.join("usb").join(relative)
        }
    }

    #[test]
    fn initial_sync_uploads_regular_and_hidden_files_but_not_config_or_excluded() {
        let fixture = SyncFixture::new("initial_upload");
        fixture.create_config(&["*.tmp", "cache/"]);
        fs::write(fixture.workspace_path("keep.txt"), "keep").unwrap();
        fs::write(fixture.workspace_path(".env"), "secret").unwrap();
        fs::write(fixture.workspace_path("skip.tmp"), "tmp").unwrap();
        fs::create_dir_all(fixture.workspace_path("cache/nested")).unwrap();
        fs::write(fixture.workspace_path("cache/nested/a.bin"), "cached").unwrap();
        fs::create_dir_all(fixture.workspace_path("docs")).unwrap();
        fs::write(fixture.workspace_path("docs/readme.md"), "hello").unwrap();

        let empty = BTreeMap::new();
        let plan = fixture
            .plan(&empty, ConflictPolicy::KeepBoth, "device01")
            .unwrap();
        assert_eq!(plan.upload_count(), 3);
        assert_eq!(plan.download_count(), 0);
        let result = fixture.apply(&plan, &empty);
        assert_eq!(result.failed, 0);
        assert_eq!(
            fs::read_to_string(fixture.briefcase_path("keep.txt")).unwrap(),
            "keep"
        );
        assert_eq!(
            fs::read_to_string(fixture.briefcase_path(".env")).unwrap(),
            "secret"
        );
        assert_eq!(
            fs::read_to_string(fixture.briefcase_path("docs/readme.md")).unwrap(),
            "hello"
        );
        assert!(!fixture.briefcase_path("skip.tmp").exists());
        assert!(!fixture.briefcase_path("cache").exists());
        assert!(fixture.briefcase_path(CONFIG_FILE_NAME).exists());
        assert_eq!(result.files.len(), 3);
        assert!(result
            .files
            .keys()
            .all(|key| !key.starts_with(".ordoa-briefcase")));

        let second = fixture
            .plan(&result.files, ConflictPolicy::KeepBoth, "device01")
            .unwrap();
        assert!(second.changes.is_empty());
        // 失败/成功后不应残留临时文件。
        assert_no_temp_files(&fixture.briefcase_path(""));
        assert_no_temp_files(&fixture.workspace_path(""));
    }

    fn assert_no_temp_files(dir: &Path) {
        let Ok(reader) = fs::read_dir(dir) else {
            return;
        };
        for item in reader.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            assert!(!name.starts_with(TEMP_FILE_PREFIX), "leftover temp {name}");
            if item.path().is_dir() {
                assert_no_temp_files(&item.path());
            }
        }
    }

    #[test]
    fn initial_sync_downloads_existing_briefcase_files() {
        let fixture = SyncFixture::new("initial_download");
        fixture.create_config(&[]);
        fs::create_dir_all(fixture.briefcase_path("from-usb")).unwrap();
        fs::write(
            fixture.briefcase_path("from-usb/file.txt"),
            "briefcase data",
        )
        .unwrap();
        let baseline = fixture.sync(BTreeMap::new());
        assert_eq!(
            fs::read_to_string(fixture.workspace_path("from-usb/file.txt")).unwrap(),
            "briefcase data"
        );
        assert_eq!(baseline.len(), 1);
        assert!(baseline.contains_key("from-usb/file.txt"));
    }

    #[test]
    fn modifications_and_deletions_sync_both_ways() {
        let fixture = SyncFixture::new("modify_delete");
        fixture.create_config(&[]);
        fs::create_dir_all(fixture.workspace_path("docs")).unwrap();
        fs::write(fixture.workspace_path("docs/a.txt"), "v1").unwrap();
        fs::write(fixture.workspace_path("other.txt"), "other").unwrap();
        let mut baseline = fixture.sync(BTreeMap::new());

        fs::write(fixture.workspace_path("docs/a.txt"), "v2 local").unwrap();
        baseline = fixture.sync(baseline);
        assert_eq!(
            fs::read_to_string(fixture.briefcase_path("docs/a.txt")).unwrap(),
            "v2 local"
        );

        fs::write(fixture.briefcase_path("docs/a.txt"), "v3 briefcase").unwrap();
        baseline = fixture.sync(baseline);
        assert_eq!(
            fs::read_to_string(fixture.workspace_path("docs/a.txt")).unwrap(),
            "v3 briefcase"
        );

        fs::remove_file(fixture.workspace_path("docs/a.txt")).unwrap();
        let delete_plan = fixture
            .plan(&baseline, ConflictPolicy::KeepBoth, "device01")
            .unwrap();
        assert_eq!(delete_plan.delete_count(), 1);
        baseline = fixture.sync(baseline);
        assert!(!fixture.briefcase_path("docs/a.txt").exists());
        assert!(!baseline.contains_key("docs/a.txt"));

        fs::remove_file(fixture.briefcase_path("other.txt")).unwrap();
        baseline = fixture.sync(baseline);
        assert!(!fixture.workspace_path("other.txt").exists());
        assert!(baseline.is_empty());
    }

    #[test]
    fn conflict_keep_both_preserves_local_as_conflict_copy_and_keeps_briefcase() {
        let fixture = SyncFixture::new("keepboth");
        fixture.create_config(&[]);
        fs::write(fixture.workspace_path("report.txt"), "base").unwrap();
        let baseline = fixture.sync(BTreeMap::new());
        fs::write(fixture.workspace_path("report.txt"), "local edit").unwrap();
        fs::write(fixture.briefcase_path("report.txt"), "briefcase edit").unwrap();

        let plan = fixture
            .plan(&baseline, ConflictPolicy::KeepBoth, "a1b2c3d4")
            .unwrap();
        assert_eq!(plan.changes.len(), 1);
        let change = &plan.changes[0];
        assert!(matches!(change.kind, ChangeKind::ConflictKeepBoth));
        let conflict_path = change.conflict_path.clone().unwrap();
        assert!(conflict_path.starts_with("report (ordoa-conflict-a1b2c3d4-"));
        assert!(conflict_path.ends_with(".txt"));

        let result = fixture.apply(&plan, &baseline);
        assert_eq!(result.failed, 0);
        assert_eq!(
            fs::read_to_string(fixture.workspace_path("report.txt")).unwrap(),
            "briefcase edit"
        );
        assert_eq!(
            fs::read_to_string(fixture.workspace_path(&conflict_path)).unwrap(),
            "local edit"
        );
        assert_eq!(
            fs::read_to_string(fixture.briefcase_path("report.txt")).unwrap(),
            "briefcase edit"
        );
        assert_eq!(
            fs::read_to_string(fixture.briefcase_path(&conflict_path)).unwrap(),
            "local edit"
        );
        assert_eq!(
            result.files.get("report.txt"),
            change.briefcase_hash.as_ref()
        );
        assert_eq!(result.files.get(&conflict_path), change.local_hash.as_ref());
        let next = fixture
            .plan(&result.files, ConflictPolicy::KeepBoth, "a1b2c3d4")
            .unwrap();
        assert!(next.changes.is_empty());
    }

    #[test]
    fn conflict_names_follow_spec_examples() {
        let used = HashSet::new();
        let path =
            allocate_conflict_path("report.tar.gz", "a1b2c3d4", "20261214-123456", &used).unwrap();
        assert_eq!(
            path,
            "report.tar (ordoa-conflict-a1b2c3d4-20261214-123456).gz"
        );
        let path = allocate_conflict_path(".env", "a1b2c3d4", "20261214-123456", &used).unwrap();
        assert_eq!(path, ".env (ordoa-conflict-a1b2c3d4-20261214-123456)");
        let mut used = HashSet::new();
        used.insert("a (ordoa-conflict-a1b2c3d4-20261214-123456).txt".to_string());
        let path = allocate_conflict_path("a.txt", "a1b2c3d4", "20261214-123456", &used).unwrap();
        assert_eq!(path, "a (ordoa-conflict-a1b2c3d4-20261214-123456-2).txt");
    }

    #[test]
    fn conflict_policies_choose_winning_side() {
        for (policy, expected_local, expected_briefcase) in [
            (ConflictPolicy::PreferLocal, "local edit", "local edit"),
            (
                ConflictPolicy::PreferBriefcase,
                "briefcase edit",
                "briefcase edit",
            ),
        ] {
            let fixture = SyncFixture::new("policy");
            fixture.create_config(&[]);
            fs::write(fixture.workspace_path("report.txt"), "base").unwrap();
            let baseline = fixture.sync(BTreeMap::new());
            fs::write(fixture.workspace_path("report.txt"), "local edit").unwrap();
            fs::write(fixture.briefcase_path("report.txt"), "briefcase edit").unwrap();
            let plan = fixture.plan(&baseline, policy, "device01").unwrap();
            assert_eq!(plan.changes.len(), 1);
            assert_eq!(plan.conflict_count(), 1);
            let result = fixture.apply(&plan, &baseline);
            assert_eq!(result.failed, 0);
            assert_eq!(
                fs::read_to_string(fixture.workspace_path("report.txt")).unwrap(),
                expected_local
            );
            assert_eq!(
                fs::read_to_string(fixture.briefcase_path("report.txt")).unwrap(),
                expected_briefcase
            );
            let next = fixture.plan(&result.files, policy, "device01").unwrap();
            assert!(next.changes.is_empty());
        }
    }

    #[test]
    fn delete_vs_modify_modification_wins() {
        let fixture = SyncFixture::new("delete_modify");
        fixture.create_config(&[]);
        fs::write(fixture.workspace_path("keep-local.txt"), "base").unwrap();
        fs::write(fixture.workspace_path("keep-remote.txt"), "base2").unwrap();
        let baseline = fixture.sync(BTreeMap::new());

        fs::remove_file(fixture.workspace_path("keep-local.txt")).unwrap();
        fs::write(fixture.briefcase_path("keep-local.txt"), "remote modified").unwrap();
        fs::remove_file(fixture.briefcase_path("keep-remote.txt")).unwrap();
        fs::write(fixture.workspace_path("keep-remote.txt"), "local modified").unwrap();

        let plan = fixture
            .plan(&baseline, ConflictPolicy::KeepBoth, "device01")
            .unwrap();
        assert_eq!(plan.conflict_count(), 0);
        let result = fixture.apply(&plan, &baseline);
        assert_eq!(result.failed, 0);
        assert_eq!(
            fs::read_to_string(fixture.workspace_path("keep-local.txt")).unwrap(),
            "remote modified"
        );
        assert_eq!(
            fs::read_to_string(fixture.briefcase_path("keep-remote.txt")).unwrap(),
            "local modified"
        );
        let next = fixture
            .plan(&result.files, ConflictPolicy::KeepBoth, "device01")
            .unwrap();
        assert!(next.changes.is_empty());
    }

    #[test]
    fn exclusions_are_stored_in_hidden_config_and_never_touch_excluded_files() {
        let fixture = SyncFixture::new("exclusions");
        let config = fixture.create_config(&["*.tmp", "cache/"]);
        fs::write(fixture.workspace_path("keep.txt"), "keep").unwrap();
        fs::write(fixture.workspace_path("local.tmp"), "local tmp").unwrap();
        fs::write(fixture.briefcase_path("remote.tmp"), "remote tmp").unwrap();
        fs::write(fixture.workspace_path("both.tmp"), "local side").unwrap();
        fs::write(fixture.briefcase_path("both.tmp"), "briefcase side").unwrap();

        let baseline = fixture.sync(BTreeMap::new());
        assert_eq!(
            fs::read_to_string(fixture.workspace_path("local.tmp")).unwrap(),
            "local tmp"
        );
        assert_eq!(
            fs::read_to_string(fixture.briefcase_path("remote.tmp")).unwrap(),
            "remote tmp"
        );
        assert_eq!(
            fs::read_to_string(fixture.workspace_path("both.tmp")).unwrap(),
            "local side"
        );
        assert_eq!(
            fs::read_to_string(fixture.briefcase_path("both.tmp")).unwrap(),
            "briefcase side"
        );
        assert!(!fixture.briefcase_path("local.tmp").exists());
        assert!(!fixture.workspace_path("remote.tmp").exists());

        let mut latest = read_config_at(&fixture.briefcase).unwrap();
        latest
            .map
            .insert("exclude".into(), json!([".DS_Store", "*.log"]));
        write_config_at(&fixture.briefcase, latest.map, true).unwrap();
        fs::write(fixture.workspace_path("local.tmp"), "now synced").unwrap();
        fs::write(fixture.workspace_path("ignored.log"), "log").unwrap();
        let plan = fixture
            .plan(&baseline, ConflictPolicy::KeepBoth, "device01")
            .unwrap();
        assert!(plan
            .changes
            .iter()
            .all(|change| !change.relative_path.ends_with(".log")));
        let result = fixture.apply(&plan, &baseline);
        assert_eq!(result.failed, 0);
        assert_eq!(
            fs::read_to_string(fixture.briefcase_path("local.tmp")).unwrap(),
            "now synced"
        );
        assert!(!fixture.briefcase_path("ignored.log").exists());
        let persisted = read_config_at(&fixture.briefcase).unwrap();
        assert_eq!(persisted.exclude, vec![".DS_Store", "*.log"]);
        assert_eq!(persisted.id, config.id);
    }

    #[test]
    fn multiple_devices_share_briefcase_and_keep_both_on_conflict() {
        let fixture = SyncFixture::new("multi_device");
        fixture.create_config(&[]);
        let workspace_b = fixture.root.path.join("workspace-b");
        fs::create_dir_all(&workspace_b).unwrap();
        let workspace_b = workspace_b.to_string_lossy().into_owned();
        fs::write(fixture.workspace_path("shared.txt"), "v1").unwrap();
        let mut baseline_a = fixture.sync(BTreeMap::new());

        let plan_b = plan_impl(
            &workspace_b,
            &fixture.briefcase,
            &BTreeMap::new(),
            ConflictPolicy::KeepBoth,
            "bbbbbbbb",
            None,
            None,
        )
        .unwrap();
        let result_b = apply_impl(
            &workspace_b,
            &fixture.briefcase,
            &plan_b,
            &BTreeMap::new(),
            None,
            None,
        )
        .unwrap();
        assert_eq!(result_b.failed, 0);
        assert_eq!(
            fs::read_to_string(Path::new(&workspace_b).join("shared.txt")).unwrap(),
            "v1"
        );
        let mut baseline_b = result_b.files;

        fs::write(Path::new(&workspace_b).join("shared.txt"), "v2 from B").unwrap();
        let plan_b2 = plan_impl(
            &workspace_b,
            &fixture.briefcase,
            &baseline_b,
            ConflictPolicy::KeepBoth,
            "bbbbbbbb",
            None,
            None,
        )
        .unwrap();
        let result_b2 = apply_impl(
            &workspace_b,
            &fixture.briefcase,
            &plan_b2,
            &baseline_b,
            None,
            None,
        )
        .unwrap();
        baseline_b = result_b2.files;

        fs::write(fixture.workspace_path("shared.txt"), "v2 from A").unwrap();
        let plan_a = fixture
            .plan(&baseline_a, ConflictPolicy::KeepBoth, "aaaaaaaa")
            .unwrap();
        assert_eq!(plan_a.changes.len(), 1);
        let conflict = plan_a.changes[0].clone();
        assert!(matches!(conflict.kind, ChangeKind::ConflictKeepBoth));
        let conflict_path = conflict.conflict_path.clone().unwrap();
        let result_a = fixture.apply(&plan_a, &baseline_a);
        baseline_a = result_a.files;
        assert_eq!(
            fs::read_to_string(fixture.workspace_path("shared.txt")).unwrap(),
            "v2 from B"
        );
        assert_eq!(
            fs::read_to_string(fixture.workspace_path(&conflict_path)).unwrap(),
            "v2 from A"
        );
        assert_eq!(
            fs::read_to_string(Path::new(&workspace_b).join("shared.txt")).unwrap(),
            "v2 from B"
        );

        let plan_b3 = plan_impl(
            &workspace_b,
            &fixture.briefcase,
            &baseline_b,
            ConflictPolicy::KeepBoth,
            "bbbbbbbb",
            None,
            None,
        )
        .unwrap();
        let result_b3 = apply_impl(
            &workspace_b,
            &fixture.briefcase,
            &plan_b3,
            &baseline_b,
            None,
            None,
        )
        .unwrap();
        assert_eq!(result_b3.failed, 0);
        assert_eq!(
            fs::read_to_string(Path::new(&workspace_b).join(&conflict_path)).unwrap(),
            "v2 from A"
        );
        assert!(!baseline_a.is_empty() || baseline_a.is_empty());
    }

    #[test]
    fn changed_source_after_plan_fails_safely_and_keeps_baseline() {
        let fixture = SyncFixture::new("changed_source");
        fixture.create_config(&[]);
        fs::write(fixture.workspace_path("new.txt"), "before").unwrap();
        let empty = BTreeMap::new();
        let plan = fixture
            .plan(&empty, ConflictPolicy::KeepBoth, "device01")
            .unwrap();
        assert_eq!(plan.changes.len(), 1);
        fs::write(fixture.workspace_path("new.txt"), "after").unwrap();
        let result = fixture.apply(&plan, &empty);
        assert_eq!(result.failed, 1);
        assert!(result.files.is_empty());
        assert!(!fixture.briefcase_path("new.txt").exists());
        assert_eq!(result.errors.len(), 1);
        assert_no_temp_files(&fixture.briefcase_path(""));
    }

    #[test]
    fn delete_safety_refuses_to_delete_file_changed_after_plan() {
        let fixture = SyncFixture::new("delete_safety");
        fixture.create_config(&[]);
        fs::write(fixture.workspace_path("doc.txt"), "base").unwrap();
        let baseline = fixture.sync(BTreeMap::new());
        fs::remove_file(fixture.briefcase_path("doc.txt")).unwrap();
        let plan = fixture
            .plan(&baseline, ConflictPolicy::KeepBoth, "device01")
            .unwrap();
        assert!(matches!(plan.changes[0].kind, ChangeKind::DeleteLocal));
        fs::write(fixture.workspace_path("doc.txt"), "edited after scan").unwrap();
        let result = fixture.apply(&plan, &baseline);
        assert_eq!(result.failed, 1);
        assert_eq!(
            fs::read_to_string(fixture.workspace_path("doc.txt")).unwrap(),
            "edited after scan"
        );
        assert!(result.files.contains_key("doc.txt"));
        assert!(result.errors[0].message.contains("发生变化"));
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_special_entries_and_empty_dirs_are_ignored() {
        use std::os::unix::fs::symlink;
        let fixture = SyncFixture::new("symlinks");
        fixture.create_config(&[]);
        let outside = fixture.root.path.join("outside.txt");
        fs::write(&outside, "outside").unwrap();
        symlink(&outside, fixture.workspace_path("link.txt")).unwrap();
        symlink(
            fixture.root.path.clone(),
            fixture.workspace_path("link-dir"),
        )
        .unwrap();
        fs::write(fixture.workspace_path("real.txt"), "real").unwrap();
        fs::create_dir_all(fixture.workspace_path("empty-dir")).unwrap();

        // FIFO 不应被打开，也不能阻塞扫描。
        let fifo = fixture.workspace_path("pipe");
        let fifo_c = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
        unsafe {
            libc::mkfifo(fifo_c.as_ptr(), 0o600);
        }

        let plan = fixture
            .plan(&BTreeMap::new(), ConflictPolicy::KeepBoth, "device01")
            .unwrap();
        let paths: Vec<&str> = plan
            .changes
            .iter()
            .map(|change| change.relative_path.as_str())
            .collect();
        assert_eq!(paths, vec!["real.txt"]);
        let result = fixture.apply(&plan, &BTreeMap::new());
        assert_eq!(result.failed, 0);
        assert!(!fixture.briefcase_path("link.txt").exists());
        assert!(!fixture.briefcase_path("link-dir").exists());
        assert!(!fixture.briefcase_path("pipe").exists());
        assert!(!fixture.briefcase_path("empty-dir").exists());
    }

    #[test]
    fn file_directory_path_collision_is_rejected_before_applying() {
        let fixture = SyncFixture::new("dir_collision");
        fixture.create_config(&[]);
        fs::write(fixture.workspace_path("clash"), "file").unwrap();
        fs::create_dir_all(fixture.briefcase_path("clash")).unwrap();
        fs::write(fixture.briefcase_path("clash/child.txt"), "child").unwrap();
        let error = fixture
            .plan(&BTreeMap::new(), ConflictPolicy::KeepBoth, "device01")
            .unwrap_err();
        assert!(error.contains("路径冲突"));
    }

    #[test]
    fn case_only_collision_is_rejected() {
        let fixture = SyncFixture::new("case_collision");
        fixture.create_config(&[]);
        fs::write(fixture.workspace_path("A.txt"), "upper").unwrap();
        fs::write(fixture.briefcase_path("a.txt"), "lower").unwrap();
        let error = fixture
            .plan(&BTreeMap::new(), ConflictPolicy::KeepBoth, "device01")
            .unwrap_err();
        assert!(error.contains("大小写"));
    }

    #[test]
    fn cancellation_keeps_baseline_of_successful_actions() {
        let fixture = SyncFixture::new("cancel");
        fixture.create_config(&[]);
        fs::write(fixture.workspace_path("a.txt"), "a").unwrap();
        fs::write(fixture.workspace_path("b.txt"), "b").unwrap();
        let empty = BTreeMap::new();
        let plan = fixture
            .plan(&empty, ConflictPolicy::KeepBoth, "device01")
            .unwrap();
        let (_, job) = crate::jobs::create();
        job.cancel();
        let result = apply_impl(
            &fixture.workspace,
            &fixture.briefcase,
            &plan,
            &empty,
            Some(job.as_ref()),
            None,
        )
        .unwrap();
        assert_eq!(result.succeeded, 0);
        assert_eq!(result.failed, 2);
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.errors[0].message, "已取消");
        assert!(result.files.is_empty());
        crate::jobs::cleanup(job.id());
    }
}
