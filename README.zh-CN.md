<p align="center">
  <img src="docs/logo.png" width="112" alt="安序 logo">
</p>

<h1 align="center">安序 Ordo</h1>

<p align="center">
  <a href="README.md">English</a> | <b>中文</b>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Platform-Android%207.0%2B-3DDC84?logo=android&logoColor=white" alt="Android 7.0+">
  <img src="https://img.shields.io/badge/Flutter-UI-02569B?logo=flutter&logoColor=white" alt="Flutter">
  <img src="https://img.shields.io/badge/Rust-core-000000?logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/License-MIT-green" alt="License: MIT">
  <img src="https://img.shields.io/badge/version-1.0-blue" alt="Version 1.0">
</p>

<p>
  <img src="docs/zh-home.jpg" width="230" alt="首页">
  <img src="docs/zh-actions.jpg" width="230" alt="文件操作">
  <img src="docs/zh-viewer.jpg" width="230" alt="查看器菜单">
</p>

一个使用 **Flutter + Rust** 构建的安卓文件管理器：界面由 Flutter 绘制，所有文件操作都在 Rust 中完成。

- **界面（Flutter）**：Material 3，简洁实用。
- **核心（Rust）**：所有文件系统操作都在 Rust 中完成，通过一层极简的 C ABI 以 JSON 形式与 Flutter 通信。
- **面向非 root 设备**：使用「所有文件访问权限」（Android 11+）或旧版读写权限，并可选 Root / Shizuku / ADB 访问受限目录。

> 由 Vibe Coding 而成（DeepSeek V4.1 Flash / OpenCode）。

## 文档

- [功能特性](docs/features.zh-CN.md)（[English](docs/features.md)）——功能说明、注意事项与限制
- [架构](docs/architecture.zh-CN.md)（[English](docs/architecture.md)）——项目结构、远程 URI 与版本号
- [构建与测试](docs/build.zh-CN.md)（[English](docs/build.md)）——环境要求、构建命令与测试

## 许可证

安序以 [MIT 许可证](LICENSE) 开源。

- 仓库地址：<https://github.com/whynbnb/ordo>
