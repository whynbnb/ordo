<p align="center">
  <img src="docs/logo.png" width="112" alt="Ordo logo">
</p>

<h1 align="center">Ordo 安序</h1>

> Vibe coded (DeepSeek V4.1 Flash 1017 / OpenCode / HITL).

<p align="center">
  <b>English</b> | <a href="README.zh-CN.md">中文</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Platform-Android%207.0%2B-3DDC84?logo=android&logoColor=white" alt="Android 7.0+">
  <img src="https://img.shields.io/badge/Flutter-UI-02569B?logo=flutter&logoColor=white" alt="Flutter">
  <img src="https://img.shields.io/badge/Rust-core-000000?logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/License-MIT-green" alt="License: MIT">
</p>

<p>
  <img src="docs/en-home.jpg" width="230" alt="Home">
  <img src="docs/en-actions.jpg" width="230" alt="File actions">
  <img src="docs/en-media-info.jpg" width="230" alt="Media info">
</p>

> Desktop version (Linux / macOS / Windows): <https://github.com/whynbnb/Ordoa>

An Android file manager built with **Flutter + Rust**: the UI is drawn by Flutter, and every file operation is performed by Rust.

- **UI (Flutter)**: Material 3, clean and practical.
- **Core (Rust)**: all filesystem work happens in Rust and is exposed to Flutter over a minimal C ABI with JSON payloads.
- **Non-root friendly**: uses "All files access" (Android 11+) or the legacy read/write permissions, with optional Root / Shizuku / ADB access for restricted folders.

## Documentation

- [Features](docs/features.md) — features, notes and limitations (English / 中文)
- [Architecture](docs/architecture.md) — project layout, remote URIs and versioning (English / 中文)
- [Briefcase](docs/briefcase.md) — Ordoa Briefcase v1 compatibility and implementation status (English / 中文)
- [Build & test](docs/build.md) — requirements, build commands and tests (English / 中文)

## License

Ordo is released under the [MIT License](LICENSE).

- Repository: <https://github.com/whynbnb/ordo>
