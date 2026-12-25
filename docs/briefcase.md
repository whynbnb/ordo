<a id="english"></a>
**English** | [中文](#zh) · [Back to README](../README.md)

# Briefcase — Implementation Status

Ordo Android implements the **Ordoa Briefcase Specification Version 1** used by Ordoa desktop, so the same briefcase folder can be moved between a USB drive, a NAS share (SMB / SFTP / WebDAV / FTP) or another disk and synchronized by either app. The portable format and sync rules are defined by the desktop project's `docs/en/briefcase-spec.md`; this document records the **Android implementation and its maintenance status** rather than duplicating the complete specification.

## Compatibility checklist (spec section 8)

| Item | Status | Notes |
| --- | --- | --- |
| `.ordoa-briefcase.json` read/write, validate `format` / `version` / `id`, preserve unknown fields and `exclude` | ✅ Implemented | UTF-8 without BOM on write, optional BOM accepted on read, 1 MiB limit, invalid / newer versions rejected, UUID normalized to lowercase hyphenated form. |
| Exclusion rules | ✅ Implemented | Case-insensitive Unicode matching, `*`, `?`, `**`, trailing `/` directory rule, leading `/` or slash anchoring, directory subtree exclusion, empty patterns ignored; negation / escaping / braces / character classes are not supported, matching desktop. |
| Reserved names | ✅ Implemented | Root `.ordoa-briefcase.json` and any `.ordoa-briefcase.tmp-*` segment are ignored by scan and never used as payload. |
| Regular files only | ✅ Implemented | Recursive regular files with implicit directories; empty directories, symlinks and special files (FIFO etc.) are skipped without following or opening. |
| Content identity and local state | ✅ Implemented | Lowercase SHA-256 of file bytes; stable UUID v4 device ID and per-binding baseline stored in app-private `briefcases.json`. |
| Three-way decision table | ✅ Implemented | Matches upload / download / delete propagation, modification-beats-deletion, and conflict policies `keepBoth` (default), `preferLocal`, `preferBriefcase`. |
| Conflict naming | ✅ Implemented | ` (ordoa-conflict-<shortId>-<yyyyMMdd-HHmmss>)` inserted before the last extension (appended for extensionless / dot-hidden names), with `-2`, `-3`, … uniqueness suffix. |
| Write safety | ✅ Implemented | Hash revalidation before every write / delete; sibling `.ordoa-briefcase.tmp-*` temporary file; copy-time SHA-256 verification; atomic / replace rename; best-effort temp and conflict-copy cleanup; per-item errors. |
| Partial failure and cancellation | ✅ Implemented | Successful actions are kept in the baseline immediately, failed actions keep their old baseline for retry, cancellation keeps already successful items and reports the current path as cancelled. |
| Concurrent sync prevention | ✅ Implemented | Native per-briefcase busy guard rejects concurrent plan / apply / exclusion changes; the UI also disables actions while scanning or syncing. |

## Android implementation notes

- **Core**: `rust/src/briefcase.rs` contains the format, exclusion matcher, scanner, planner, applier and local binding store. FFI exports are `ordo_briefcase_state`, `ordo_briefcase_bind`, `ordo_briefcase_remove`, `ordo_briefcase_set_policy`, `ordo_briefcase_set_exclusions`, `ordo_briefcase_plan`, `ordo_briefcase_apply` and `ordo_briefcase_progress`.
- **UI**: `lib/src/ui/briefcase_screen.dart` provides create / open-existing binding, binding selector, location and config display, exclusion editor with rescans, conflict policy selector, plan preview, rescan, sync with destructive confirmation when deletions / conflicts exist, cancellation and remove binding. Entry points are **Home → Tools → Briefcase** and the browser overflow menu **Briefcase…** (which uses the current folder as a quick-fill location). On tablets / wide windows the binding settings and sync plan are shown side by side, the create form uses two columns, and the binding picker opens as a centered dialog.
- **Endpoints**: local folders, high-privilege folders (routed through the existing `vfs` backend) and Ordoa remote connections (WebDAV / FTP / SFTP / SMB); remote endpoints are stored as `<scheme>://<connectionId>/path` URIs.
- **Copy path**: local-to-local and remote-to-local copies stream in 128 KiB chunks with the SHA-256 computed while copying. Local-to-remote, privileged and remote-to-remote copies currently use the existing Rust buffered remote I/O paths; they still write the reserved temporary file, verify the hash and replace atomically, but remote uploads are not yet streamed chunk-by-chunk.
- **Case sensitivity**: Android treats every endpoint conservatively as potentially case-insensitive, so paths that differ only by case are rejected instead of risking a silent overwrite on FAT / exFAT USB drives.
- **Local state format**: app-private `briefcases.json` stores `version`, `deviceId`, `deviceName` and bindings with camelCase endpoint objects (`kind`, `connectionId`, `path`), `lastSyncAt`, `conflictPolicy` and `files` baseline. This file is intentionally Android-specific and is not shared with desktop; only the briefcase folder itself is portable.
- **Not a backup**: only the current state is synchronized, there is no history, snapshot or trash, and deletions propagate to the other side. Version 1 has no cross-device lock — do not sync the same briefcase from two devices at the same time.

## Maintenance status

- **Current state**: Ordoa Briefcase v1 core + Android UI implemented; ready for USB / local folder and remote NAS interoperability with desktop Ordoa.
- **Last verified**: 2026-12-14 — Rust unit tests cover config round-trip / unknown fields / BOM / version rejection, exclusion examples, reserved names, layout validation, initial upload / download, bidirectional modification and deletion, conflict naming and all three policies, delete-vs-modify, exclusion updates, multiple devices, stale-source and delete safety, symlink / FIFO / empty-directory skipping, path collisions, cancellation baseline retention and local store persistence. Dart FFI integration test covers bind → plan → apply → conflict → exclusions / policy → unbind.
- **Updating this document**: when the desktop specification changes or a compatibility limitation is removed (for example streaming remote uploads), update the checklist row and implementation note here in the same change.

---

<a id="zh"></a>
[English](#english) | **中文** · [返回 README](../README.zh-CN.md)

# 公文包 —— 实现状态

安序 Android 版实现了 Ordoa 桌面版使用的 **Ordoa 公文包规范版本 1**，因此同一个公文包文件夹可以在 U 盘、NAS 共享（SMB / SFTP / WebDAV / FTP）或另一块磁盘之间移动，并由桌面版或 Android 版同步。可移植格式与同步规则以桌面版仓库的 `docs/zh-CN/briefcase-spec.md` 为准；本文维护的是 **Android 端实现情况与兼容状态**，不完整复制规范原文。

## 兼容检查清单（规范第 8 节）

| 项目 | 状态 | 说明 |
| --- | --- | --- |
| 读写 `.ordoa-briefcase.json`，校验 `format` / `version` / `id`，保留未知字段与 `exclude` | ✅ 已实现 | 写入 UTF-8 无 BOM，读取兼容可选 BOM；限制 1 MiB；拒绝无效或更高版本；UUID 规范为小写带连字符格式。 |
| 排除规则 | ✅ 已实现 | Unicode 大小写不敏感，支持 `*`、`?`、`**`、结尾 `/` 仅匹配目录、开头 `/` 或含 `/` 时根锚定、命中目录整棵子树排除、忽略空白规则；与桌面一样不支持否定、转义、花括号和字符类。 |
| 保留名称 | ✅ 已实现 | 根目录 `.ordoa-briefcase.json` 与任意层级的 `.ordoa-briefcase.tmp-*` 在扫描时忽略，不作为普通文件同步。 |
| 仅同步普通文件 | ✅ 已实现 | 递归同步普通文件，目录由路径隐式表示；跳过空目录、符号链接和 FIFO 等特殊文件，不跟随、不打开。 |
| 内容身份与本机状态 | ✅ 已实现 | 文件字节的小写 SHA-256；稳定 UUID v4 设备 ID 与每个绑定的基线保存在应用私有 `briefcases.json`。 |
| 三方决策表 | ✅ 已实现 | 上传 / 下载 / 删除传播一致，修改优先于删除；冲突策略支持 `keepBoth`（默认）、`preferLocal`、`preferBriefcase`。 |
| 冲突副本命名 | ✅ 已实现 | ` (ordoa-conflict-<shortId>-<yyyyMMdd-HHmmss>)` 插在最后一个扩展名之前（无扩展名或点开头隐藏文件追加到末尾），重复时追加 `-2`、`-3`……。 |
| 写入安全 | ✅ 已实现 | 每次写入 / 删除前复验哈希；先写同目录 `.ordoa-briefcase.tmp-*` 临时文件并在复制中校验 SHA-256，再原子替换；失败时尽力清理临时文件与已创建的冲突副本；逐项错误报告。 |
| 部分失败与取消 | ✅ 已实现 | 成功动作立即计入基线；失败动作保留旧基线供下次重试；取消时保留已完成动作并把当前项报告为已取消。 |
| 禁止应用内并发同步 | ✅ 已实现 | Rust 侧按公文包 ID 加忙锁，拒绝并发的扫描 / 同步 / 规则修改；界面在扫描或同步期间同时禁用相关操作。 |

## Android 实现说明

- **核心**：`rust/src/briefcase.rs` 包含配置格式、排除匹配、扫描、计划、执行与本机绑定存储。FFI 导出为 `ordo_briefcase_state`、`ordo_briefcase_bind`、`ordo_briefcase_remove`、`ordo_briefcase_set_policy`、`ordo_briefcase_set_exclusions`、`ordo_briefcase_plan`、`ordo_briefcase_apply` 与 `ordo_briefcase_progress`。
- **界面**：`lib/src/ui/briefcase_screen.dart` 提供新建 / 打开已有公文包绑定、绑定切换、位置与配置展示、排除规则编辑与重扫、冲突策略选择、计划预览、重新扫描、含删除 / 冲突时的二次确认同步、取消操作与移除绑定。入口为「首页 → 工具 → 公文包」以及浏览页菜单「公文包…」（会把当前目录作为快速填充位置）。在平板 / 宽屏下绑定设置与同步计划左右分栏显示，新建表单使用两列，绑定选择器改为居中的对话框。
- **端点**：支持本地文件夹、高权限目录（经现有 `vfs` 路由）以及 Ordoa 远程连接（WebDAV / FTP / SFTP / SMB）；远程端点以 `<scheme>://<连接ID>/路径` URI 形式保存。
- **复制路径**：本地到本地、远程到本地按 128 KiB 分块流式复制，并在复制过程中计算 SHA-256；本地到远程、高权限目录以及远程到远程目前复用现有 Rust 远程缓冲读写路径，仍会先写保留前缀的临时文件、校验哈希并替换，但远程上传尚未逐块流式化。
- **大小写处理**：Android 端保守地把所有端点视为可能大小写不敏感，遇到仅大小写不同的路径直接报错，避免在 FAT / exFAT U 盘上静默覆盖。
- **本机状态格式**：应用私有 `briefcases.json` 保存 `version`、`deviceId`、`deviceName` 与绑定列表，端点字段为 camelCase（`kind`、`connectionId`、`path`），绑定包含 `lastSyncAt`、`conflictPolicy` 与 `files` 基线。该文件是 Android 本机私有格式，不与桌面版共用；可移植的只有公文包文件夹本身。
- **不是备份**：只同步当前状态，没有历史版本、快照或回收站，删除会传播到另一侧。v1 没有跨设备锁，请勿在多台设备上同时同步同一个公文包。

## 维护状态

- **当前状态**：Ordoa 公文包 v1 核心与 Android 界面均已实现，可用于与桌面版 Ordoa 通过 U 盘 / 本地文件夹或远程 NAS 互通。
- **最近验证**：2026-12-14 —— Rust 单元测试覆盖配置往返 / 未知字段 / BOM / 版本拒绝、排除示例、保留名称、布局校验、首次上传 / 下载、双向修改与删除、冲突命名与三种策略、修改优先于删除、排除规则更新、多设备、源文件变化与删除安全、符号链接 / FIFO / 空目录跳过、路径冲突、取消时保留基线以及本机状态持久化；Dart FFI 集成测试覆盖绑定 → 扫描 → 同步 → 冲突 → 规则与策略修改 → 移除绑定。
- **文档维护方式**：桌面规范变更或某项兼容限制被移除（例如远程上传改为流式）时，在同一次改动中更新上表对应行与本实现说明。
