<a id="english"></a>
**English** | [中文](#zh) · [Back to README](../README.md)

# Architecture

This project does **not** use Flutter's built-in file I/O APIs and does **not** depend on any file-related third-party package. Dart only handles the UI and FFI calls; reading, writing, copying, moving, deleting, searching, archiving and analysis are all implemented in Rust.

## Project layout

```
lib/                      Flutter UI and FFI bindings
  src/ffi/native.dart     dart:ffi bindings + background isolate dispatch
  src/services/           filesystem facade / platform channels
  src/state/              browsing state, sorting prefs, clipboard, connections, drag & drop
  src/i18n/               lightweight zh / en localization
  src/ui/                 screens and widgets
  src/ui/responsive.dart  window-size breakpoints, adaptive sheets and readable-width helpers
  src/ui/browser_sidebar.dart  wide-screen locations sidebar (storage volumes and favorites)
rust/                     Rust core (cdylib)
  src/lib.rs              C ABI exports and panic guard
  src/api.rs              local filesystem implementation
  src/vfs.rs              unified facade: local paths and remote URIs share one interface
  src/storage.rs          storage volume discovery (internal / SD card / USB)
  src/importer.rs         drag & drop import (fd -> local / remote)
  src/favorites.rs        favorites persistence
  src/prefs.rs            UI preferences persistence (default open-with app, etc.)
  src/trash.rs            recycle bin (trash / restore / empty)
  src/jobs.rs             long-running job progress and cancellation
  src/archive.rs          archives: ZIP / TAR / TAR.GZ (with AES encryption)
  src/thumbnail.rs        image thumbnail decode and cache
  src/analyze.rs          storage analysis (categories / largest / duplicates)
  src/cleanup.rs          smart cleanup scan (empty files / folders, temp files)
  src/trend.rs            storage usage snapshots and history
  src/media.rs            EXIF / media info
  src/image_ops.rs        image rotation
  src/secure.rs           secure delete (overwrite then remove)
  src/vault.rs            private vault (move into app-private storage)
  src/briefcase.rs        Ordoa Briefcase v1 (config, exclusions, three-way sync, local bindings)
  src/qr.rs               QR code PNG generation
  src/crash.rs            crash / error log persistence
  src/privileged.rs       high-privilege backend client (Root / Shizuku / ADB)
  src/bin/ordo_privd.rs   privileged helper process (same core, shell/root uid)
  src/remote/             WebDAV / FTP / SFTP / SMB clients and connection sessions
  src/server/             HTTP/WebDAV and FTP servers
  src/model.rs            metadata models
android/                  Android project
  app/.../MainActivity.kt storage permissions, open / share, cross-app drop, USB events, app lock
  app/.../AudioPlayback.kt audio foreground service + media session
  app/.../TransferService.kt transfer progress foreground service
  app/.../PrivilegeManager.kt deploy & start the helper as root / via Shizuku / via ADB
  app/.../AdbManager.kt   direct ADB (wireless debugging) connection & pairing
  app/build.gradle.kts    runs cargo-ndk to build Rust into jniLibs (and the helper into assets)
scripts/                  manual build scripts
```

## Remote URIs and FFI

Remote locations are represented as URIs: `<scheme>://<connection-id>/path`, for example
`smb://ab12cd/Documents/report.pdf`. Dart only passes strings; protocol implementation and connection reuse live entirely in Rust.

Every native function returns either `{"ok":true,"data":...}` or
`{"ok":false,"error":"..."}`; strings are allocated by Rust and freed by Dart.

`rust/src/briefcase.rs` implements the portable Ordoa Briefcase v1 format and three-way sync (`ordo_briefcase_*` FFI exports), operating on local, remote and privileged paths through `vfs`; Dart's `BriefcaseScreen` only renders the plan and result. Its local bindings and baseline live in app-private `briefcases.json`, separate from the portable `.ordoa-briefcase.json` inside the briefcase folder. Compatibility details and maintenance status are tracked in [Briefcase implementation status](briefcase.md).

## Version

The app version is sourced from a single file, `VERSION` at the repository root, currently **1.0** (two-part `major.minor`). The Rust core reads it with `include_str!` and returns it via `ping`; Android's `versionName` is read from the same file by Gradle. `pubspec.yaml` keeps `1.0.0+build` because Dart requires three parts — it is only used by the Flutter toolchain.

---

<a id="zh"></a>
[English](#english) | **中文** · [返回 README](../README.zh-CN.md)

# 架构

本项目**不使用** Flutter 自带的文件读写 API，也**不引入任何文件相关的第三方包**。Dart 侧只负责界面与 FFI 调用，实际的读 / 写 / 复制 / 移动 / 删除 / 搜索 / 压缩 / 分析全部由 Rust 实现。

## 项目结构

```
lib/                      Flutter 界面与 FFI 绑定
  src/ffi/native.dart     dart:ffi 绑定 + 后台 isolate 调度
  src/services/           文件系统门面 / 平台通道
  src/state/              浏览状态、排序偏好、剪贴板、连接配置、拖放
  src/i18n/               轻量中英文本地化
  src/ui/                 各页面与组件
  src/ui/responsive.dart  窗口宽度断点、自适应面板与可读宽度辅助
  src/ui/browser_sidebar.dart  宽屏浏览页的「位置」侧栏（存储卷与收藏）
rust/                     Rust 核心（cdylib）
  src/lib.rs              C ABI 导出与 panic 防护
  src/api.rs              本地文件系统实现
  src/vfs.rs              统一门面：本地路径与远程 URI 走同一接口
  src/storage.rs          存储卷发现（内部 / 存储卡 / USB）
  src/importer.rs         跨应用拖放文件的导入（fd → 本地 / 远程）
  src/favorites.rs        收藏夹持久化
  src/prefs.rs            界面偏好持久化（默认打开方式等）
  src/trash.rs            回收站（移入 / 恢复 / 清空）
  src/jobs.rs             长任务进度与取消
  src/archive.rs          归档 ZIP / TAR / TAR.GZ（含 AES 加密）
  src/thumbnail.rs        图片缩略图解码与缓存
  src/analyze.rs          存储分析（分类 / 大文件 / 重复）
  src/cleanup.rs          智能清理扫描（空文件 / 空目录 / 临时文件）
  src/trend.rs            存储用量快照与历史
  src/media.rs            EXIF / 媒体信息
  src/image_ops.rs        图片旋转
  src/secure.rs           安全删除（覆盖写后删除）
  src/vault.rs            隐私空间（移入应用私有目录）
  src/briefcase.rs        公文包（Ordoa Briefcase v1 配置、排除规则、三方同步与本机绑定）
  src/qr.rs               二维码 PNG 生成
  src/crash.rs            崩溃 / 错误日志持久化
  src/privileged.rs       高权限后端客户端（Root / Shizuku / ADB）
  src/bin/ordo_privd.rs   高权限辅助进程（同一核心，以 shell / root 身份运行）
  src/remote/             WebDAV / FTP / SFTP / SMB 客户端与连接会话
  src/server/             HTTP/WebDAV 与 FTP 服务端
  src/model.rs            元数据模型
android/                  Android 工程
  app/.../MainActivity.kt 存储权限、文件打开 / 分享、跨应用拖放接收、USB 插拔、应用锁
  app/.../AudioPlayback.kt 音频前台服务 + 媒体会话
  app/.../TransferService.kt 传输进度前台服务
  app/.../PrivilegeManager.kt 以 root / Shizuku / ADB 部署并启动辅助进程
  app/.../AdbManager.kt   直接连接本机 ADB（无线调试）与配对
  app/build.gradle.kts    调用 cargo-ndk 编译 Rust 放入 jniLibs（辅助进程放入 assets）
scripts/                  手动构建脚本
```

## 远程 URI 与 FFI

远程位置以 URI 形式表示：`<scheme>://<连接ID>/路径`，例如
`smb://ab12cd/文档/report.pdf`。Dart 侧只传字符串，协议实现与连接复用都在 Rust 中完成。

所有原生函数的返回值都是 `{"ok":true,"data":...}` 或
`{"ok":false,"error":"..."}`，字符串内存由 Rust 分配、Dart 释放。

`rust/src/briefcase.rs` 实现可移植的 Ordoa 公文包 v1 格式与三方同步（`ordo_briefcase_*` FFI 导出），通过 `vfs` 操作本地、远程与高权限路径；Dart 侧 `BriefcaseScreen` 只负责展示计划与结果。本机绑定与基线保存在应用私有 `briefcases.json`，与公文包文件夹内可移植的 `.ordoa-briefcase.json` 分离。兼容性与维护状态见 [公文包实现状态](briefcase.md)。

## 版本号

应用版本号以仓库根目录的 `VERSION` 文件为唯一来源，当前为 **1.0**（两段式
`主版本.次版本`）。Rust 核心通过 `include_str!` 读取该文件并随 `ping` 返回，
Android 的 `versionName` 由 Gradle 读取同一文件；`pubspec.yaml` 因 Dart 要求
三段式而保留 `1.0.0+build`，仅用于 Flutter 工具链。
