<a id="english"></a>
**English** | [中文](#zh) · [Back to README](../README.md)

# Features

**Local files**
- Browse internal storage, SD cards and USB drives with capacity usage; storage hot-plug is detected and refreshed automatically.
- Quick folders, tappable path breadcrumb, favorites, recent items, in-folder back / forward.
- New folder / file, rename, delete (to the recycle bin by default), create symlinks; multi-select copy / cut / paste with progress and a background transfer queue (cancel / retry).
- Sorting, show / hide hidden files, file color labels, image / video thumbnails.

**Tabs & session**
- Multi-tab browsing with a bottom bar (switch / new / close), plus a **Home** button that jumps straight back to the home page.
- Returning home records the session and shows a **Continue browsing** entry that restores every tab and its location; the in-memory session lives until the app is fully closed.
- Settings → General: **Remember last session** (off by default); **show / hide the tab bar** (hidden = single-tab browsing); and whether opening from Home **appends** to the current session or **resets** it (default reset).
- Back navigation is per screen: the system back walks the current tab's in-page history one step at a time before returning home.

**Viewing & tools**
- In-app preview for images / PDF / audio / text (text can be lightly edited); video and other types go to the system "Open with"; share files.
- EXIF / media info, rotate, save as, set as wallpaper; audio background playback from the notification / lock screen.
- File checksums (SHA-256 / MD5) and on-demand folder size.
- Search: recursive by name, filters (size / time / extensions / kind), full-text content search and saved searches.
- Appearance: theme (system / light / dark / pure black), custom accent color, home layout, list / grid with icon size.
- Default "open with" apps; UI language (system / 简体中文 / English, follows the system by default).

**Archives**
- Create / extract / browse ZIP, TAR and TAR.GZ; ZIP supports AES-256 encryption with an optional password.

**Storage analysis**
- Usage by category, largest files, duplicate detection, smart cleanup (empty files / folders, temp files) and storage trend.

**Briefcase** (compatible with Ordoa desktop Briefcase v1)
- Synchronize a workspace folder with an ordinary folder on a USB drive, NAS or another disk using three-way SHA-256 content comparison; deletions propagate and it is not a backup.
- Create or open an existing briefcase, bind local folders or the current remote folder, edit exclusions stored in the hidden `.ordoa-briefcase.json`, choose a conflict policy (keep both by default, prefer local, prefer briefcase), preview the plan, rescan, sync, cancel and remove a binding. See [Briefcase implementation status](briefcase.md).

**Remote locations** (WebDAV / FTP / SFTP / SMB — all implemented in Rust)
- Connection management (add / edit / delete, test) with import / export and QR sharing.
- Browse, create, rename and delete like local storage; copy / move between local and remote; remote recursive search by name.
- Remote files can be previewed in-app or downloaded to cache and opened with the system; files dragged in from other apps can be dropped into a remote folder.
- The browser keeps a fixed refresh button at the top right (with a progress spinner while loading). Returning from the system installer or another app automatically refreshes the current folder, and read / list / download operations reconnect and retry once if an idle remote session was closed while the app was in the background — so installing one downloaded APK does not block downloading the next file.

**On-device file server** (HTTP/WebDAV + FTP)
- Serve the phone to the LAN: browsers can browse / download, and upload files / create folders.
- Mount as a network drive over WebDAV (Windows / macOS / Linux); FTP supports passive and active modes.
- Multiple users (per-account sub-folder and / or read-only), plus an access log and current connections.

**Security & privacy**
- App lock: verifies the device lock-screen credential on launch and on return to the foreground.
- Private vault: moves files into the app's private directory so they are hidden from regular file managers.
- Secure delete: overwrites file contents before deleting (limited value on SSDs due to wear levelling).

**Privileged modes** (Root / Shizuku / ADB)
- On Android 11+, "All files access" still excludes `Android/data`, `Android/obb` and other apps' `/data/data`; Ordo can borrow a higher privilege to manage them.
- **Root** sees everything; **Shizuku** and **ADB** see `Android/data` and `Android/obb` (ADB needs no Shizuku app — pair once with the code in Developer options).
- All three share one Rust helper process (`ordo-privd`) that talks to the app over a token-protected loopback socket. Configure in Settings → Security & privacy → Privileged mode.

**Diagnostics & drag & drop**
- Uncaught Flutter / Dart errors and Rust panics are logged to a file you can view / export / clear from Settings.
- Drag files from other apps (e.g. the gallery) into an Ordo window and they are copied into the folder you are viewing.

**Tablet & wide screens**
- Responsive layout for tablets, foldables, split-screen and landscape windows: the home page becomes a two-column dashboard, file lists switch to two / three columns and grids scale their tile size, and Settings switches to two columns from 980dp.
- On screens at least 1000dp wide the browser adds a persistent left **Locations** sidebar with storage volumes and favorites for one-tap navigation inside the current tab; entering multi-select hides it so the file area uses the full width.
- Secondary pages (search results, briefcase, file server, analyzer, settings, pickers, etc.) keep readable centered content on wide screens instead of stretching edge to edge; the briefcase uses a left settings / right sync-plan two-pane layout, and the file server and storage analyzer also split into two columns on wide screens.
- File / directory pickers show folders and files in two columns on tablets (three columns on large screens); folder rows stay compact and grow with the system font scale.
- Action menus and bottom sheets turn into centered, width-limited dialogs on tablets; ordinary dialogs are capped at a readable width, and viewer text / audio content is centered with a comfortable line length.
- The browser selection bar, clipboard bar and tab bar center their controls on wide screens. Orientation changes and split-screen resizing are supported without locking orientation.

## Notes and limitations

- FTP is plaintext (no FTPS); WebDAV supports HTTPS with an option to trust self-signed certificates. The built-in FTP server is plaintext too — use it on a trusted LAN only.
- SMB share name may be left empty; the connection root then lists every share on the server.
- Connection passwords are stored in plaintext in the app's private directory (`ordo_connections.json`).
- No analytics or telemetry is collected; network traffic only comes from the remote connections you configure and the local file server you start.
- Privileged modes are opt-in; the selected mode is remembered and Ordo tries to restore it on the next launch (it may need to be re-enabled if Root / Shizuku / ADB is unavailable). Root sees everything; Shizuku and ADB cannot read other apps' `/data/data`. Deleting inside privileged folders skips the recycle bin, and archive operations are not supported inside privileged folders yet.
- On some devices that do not expose a USB volume's underlying path to apps, the volume is still listed and marked "access not granted" instead of being hidden (a system limitation).
- SFTP records the server host key on first connection and refuses to connect if it changes later.
- Briefcase v1 synchronizes regular files only and has no cross-device lock; do not sync the same briefcase on two devices at the same time. Local-to-local and remote-to-local copies stream; remote uploads still use the existing buffered remote I/O paths. See [Briefcase implementation status](briefcase.md).

---

<a id="zh"></a>
[English](#english) | **中文** · [返回 README](../README.zh-CN.md)

# 功能特性

**本地文件**
- 浏览内部存储、存储卡与 USB 存储（U 盘 / 移动硬盘），展示容量占用；插拔存储自动检测并刷新。
- 常用目录快捷入口、可点击的路径面包屑、收藏夹、最近访问、目录内前进 / 后退。
- 新建文件夹 / 文件、重命名、删除（默认移入回收站）、创建符号链接；多选复制 / 剪切 / 粘贴，带进度与后台传输队列（可取消 / 重试）。
- 排序、显示 / 隐藏隐藏文件、文件标签颜色标记、图片 / 视频缩略图。

**标签页与会话**
- 多标签浏览：底部标签栏可切换 / 新建 / 关闭，并带一个 **Home** 按钮可一键回到首页。
- 回到首页会记录会话，并出现「**继续浏览**」入口，可恢复全部标签及其所在目录；内存中的会话在应用完全关闭后才清除。
- 设置 → 常规：**记住上次会话**（默认关闭）；**显示 / 隐藏标签栏**（隐藏即单标签浏览）；以及从首页打开目录时是**附加**到当前会话还是**重置**（默认重置）。
- 返回按层级进行：系统返回先逐级回退当前标签页的页内历史，最后才回到首页。

**查看与工具**
- 应用内预览图片 / PDF / 音频 / 文本（文本可简单编辑）；视频等其余文件交给系统「打开方式」；分享文件。
- 查看 EXIF / 媒体信息，旋转、另存为、设为壁纸；音频后台播放（通知栏 / 锁屏可控）。
- 文件校验和（SHA-256 / MD5）、文件夹大小按需统计。
- 搜索：按名称递归搜索、过滤（大小 / 时间 / 扩展名 / 类型）、全文内容搜索、保存的搜索。
- 外观：主题（跟随系统 / 浅色 / 深色 / 纯黑）、自定义主色、首页布局、列表 / 网格与图标大小。
- 为「打开方式」指定默认应用；界面语言（跟随系统 / 简体中文 / English，默认跟随系统）。

**压缩 / 归档**
- 创建 / 解压 / 查看 ZIP、TAR、TAR.GZ；ZIP 支持 AES-256 加密（可选密码）。

**存储分析**
- 分类占用、最大文件、重复文件检测、智能清理（空文件 / 空目录 / 临时文件）、存储趋势。

**公文包**（与 Ordoa 桌面版公文包 v1 互通）
- 在本地工作文件夹与 U 盘、NAS 或其它磁盘上的普通文件夹之间做 SHA-256 三方同步；删除会传播到另一侧，它不是备份。
- 支持新建或打开已有公文包、绑定本地文件夹或当前位置的远程文件夹、编辑保存在隐藏文件 `.ordoa-briefcase.json` 中的排除规则、选择冲突策略（默认保留两者，也可本地优先或公文包优先）、预览计划、重新扫描、同步、取消与移除绑定。详见 [公文包实现状态](briefcase.md)。

**远程位置**（WebDAV / FTP / SFTP / SMB，全部由 Rust 实现）
- 连接管理（增删改、测试连接），支持导入 / 导出与二维码分享。
- 与本地一致的浏览、新建、重命名、删除；本地与远程之间复制 / 移动；远程按名称递归搜索。
- 远程文件可在应用内预览，或下载到缓存后交给系统打开；从其它应用拖入的文件可直接落到远程目录。
- 浏览页右上角固定显示刷新按钮（加载时显示进度圈）；从系统安装器或其它应用返回时自动刷新当前目录；远程列表 / 读取 / 下载遇到后台期间被回收的旧连接时会丢弃会话、重新连接并自动重试一次，避免安装完一个 APK 后无法继续下载下一个文件。

**本机文件服务器**（HTTP/WebDAV + FTP）
- 在手机上直接开启服务供局域网访问：浏览器可浏览 / 下载，并可上传文件、新建文件夹。
- 可通过 WebDAV 映射为网络驱动器（Windows / macOS / Linux）；FTP 支持被动与主动模式。
- 多用户（每个账号可限定子目录、可设为只读）、访问日志与当前连接。

**安全与隐私**
- 应用锁：启动或回到前台时验证设备锁屏凭证。
- 隐私空间：把文件移入应用私有目录，常规文件管理器中不可见。
- 安全删除：删除前先覆盖写入（SSD 因磨损均衡，意义有限）。

**高权限模式**（Root / Shizuku / ADB）
- Android 11+ 下「所有文件访问」仍不包含 `Android/data`、`Android/obb` 及其它应用的 `/data/data`；安序可借用更高权限来管理这些目录。
- **Root** 可见全部文件；**Shizuku** 与 **ADB** 可访问 `Android/data` 与 `Android/obb`（ADB 无需安装 Shizuku，用开发者选项中的配对码配对一次即可）。
- 三种模式共用同一个 Rust 辅助进程 `ordo-privd`，通过带令牌鉴权的本地回环套接字通信。在「设置 → 安全与隐私 → 权限模式」中配置。

**诊断与拖放**
- Flutter / Dart 未捕获异常与 Rust panic 会记录到日志文件，可在设置中查看 / 导出 / 清空。
- 在分屏 / 多窗口下，把相册等其它应用的文件直接拖入安序窗口，即可复制到当前浏览的目录。

**平板与宽屏**
- 面向平板、折叠屏、分屏与横屏窗口的响应式布局：首页在宽屏变为左右两栏面板，文件列表自动切换为两 / 三栏，网格按屏幕宽度调整格子大小，设置页在 980dp 起分两栏显示。
- 宽度不小于 1000dp 时，浏览页左侧固定显示「位置」侧栏（存储卷与收藏），不离开当前标签即可一键跳转；进入多选后自动隐藏侧栏，把宽度让给文件区域。
- 搜索、公文包、文件服务器、存储分析、设置、文件 / 目录选择器等页面在宽屏下保持居中且限制可读宽度，不再从一边拉到另一边；公文包在平板上采用左侧设置、右侧同步计划的两栏布局，文件服务器与存储分析在宽屏下也分为两栏。
- 文件 / 目录选择器在平板上以两栏（大屏三栏）显示文件夹与文件；行高保持紧凑并随系统字体缩放调整。
- 操作菜单与底部面板在平板上改为居中且限制宽高的对话框；普通对话框限制在可读宽度内，文本查看与音频播放内容居中并控制行宽。
- 浏览页多选操作栏、剪贴板栏与标签栏在宽屏下居中排列；支持旋转屏幕与分屏调整大小，不锁定方向。

## 说明与限制

- FTP 仅支持明文（未实现 FTPS）；WebDAV 支持 HTTPS 且可选择信任自签名证书。内置 FTP 服务同样为明文，请仅在可信局域网中使用。
- SMB 的共享名可以留空，此时连接根目录会列出服务器上的全部共享。
- 连接密码以明文保存在应用私有目录的 `ordo_connections.json`。
- 应用没有统计 / 上报，不会向开发者上传任何数据；只有你主动配置的远程连接与局域网文件服务器会产生网络流量。
- 高权限模式需手动开启；所选模式会被记住，下次启动时会自动尝试恢复（若 Root / Shizuku / ADB 不可用则需重新开启）。Root 可见全部文件；Shizuku 与 ADB **看不到**其它应用的 `/data/data`。在受保护目录中删除会跳过回收站，且受保护目录暂不支持压缩包操作。
- 部分设备若未向应用开放 USB 卷的底层路径，仍会列出该卷并标注「未开放访问」，而不是直接隐藏（受系统限制）。
- SFTP 首次连接会记录服务器主机密钥，之后密钥变化会拒绝连接。
- 公文包 v1 只同步普通文件，且没有跨设备锁，请勿在多台设备上同时同步同一个公文包；本地到本地、远程到本地为流式复制，远程上传目前仍复用现有的缓冲远程读写路径。详见 [公文包实现状态](briefcase.md)。
