<p align="center">
  <img src="docs/logo.png" width="112" alt="Ordo logo">
</p>

<h1 align="center">Ordo 安序</h1>

<p align="center">
  <b>English</b> | <a href="README.zh-CN.md">中文</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Platform-Android%207.0%2B-3DDC84?logo=android&logoColor=white" alt="Android 7.0+">
  <img src="https://img.shields.io/badge/Flutter-UI-02569B?logo=flutter&logoColor=white" alt="Flutter">
  <img src="https://img.shields.io/badge/Rust-core-000000?logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/License-MIT-green" alt="License: MIT">
  <img src="https://img.shields.io/badge/version-1.0-blue" alt="Version 1.0">
</p>

<p>
  <img src="docs/en-home.jpg" width="230" alt="Home">
  <img src="docs/en-actions.jpg" width="230" alt="File actions">
  <img src="docs/en-media-info.jpg" width="230" alt="Media info">
</p>

An Android file manager built with **Flutter + Rust**: the UI is drawn by Flutter, and every file operation is performed by Rust.

- **UI (Flutter)**: Material 3, clean and practical.
- **Core (Rust)**: all filesystem work happens in Rust and is exposed to Flutter over a minimal C ABI with JSON payloads.
- **Non-root friendly**: uses "All files access" (Android 11+) or the legacy read/write permissions, with optional Root / Shizuku / ADB access for restricted folders.

> Built with vibe coding (DeepSeek V4.1 Flash / OpenCode).

## Documentation

- [Features](docs/features.md) ([中文](docs/features.zh-CN.md)) — features, notes and limitations
- [Architecture](docs/architecture.md) ([中文](docs/architecture.zh-CN.md)) — project layout, remote URIs and versioning
- [Build & test](docs/build.md) ([中文](docs/build.zh-CN.md)) — requirements, build commands and tests

## License

Ordo is released under the [MIT License](LICENSE).

- Repository: <https://github.com/whynbnb/ordo>
