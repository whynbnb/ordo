<a id="english"></a>
**English** | [中文](#zh) · [Back to README](../README.md)

# Build & test

## Requirements

- Flutter (with the Android toolchain enabled)
- Rust and the Android targets:
  ```sh
  rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
  cargo install cargo-ndk
  ```
- Android NDK (bundled with Android Studio, or installed separately with `ANDROID_NDK_HOME` set)

## Build and run

Gradle automatically invokes `cargo-ndk` to build the Rust core before building the APK (see the `cargoNdkBuild` task in `android/app/build.gradle.kts`):

```sh
flutter run --release
# or
flutter build apk --release
```

Build arm64-v8a only (both Rust and Flutter are compiled for this ABI):

```sh
flutter build apk --release \
  --target-platform android-arm64 \
  -P ordo.rustAbis=arm64-v8a
```

Build the Rust core manually (output goes to `android/app/src/main/jniLibs`):

```sh
./scripts/build_rust_android.sh
```

On first launch the app asks for "All files access"; follow the prompt to grant it in system settings.

## Testing

```sh
# Rust unit tests
cargo test --manifest-path rust/Cargo.toml

# Dart unit tests (pure logic)
flutter test

# Full Dart <-> Rust integration tests on desktop using the dynamic library
cargo build --manifest-path rust/Cargo.toml
ORDO_CORE_LIB="$PWD/rust/target/debug/libordo_core.dylib" \
  flutter test test/ffi_integration_test.dart
```

The Rust test suite includes briefcase format / exclusion / three-way sync / conflict / write-safety tests, and the Dart integration test covers briefcase bind, scan, sync, conflict and unbind end to end.

---

<a id="zh"></a>
[English](#english) | **中文** · [返回 README](../README.zh-CN.md)

# 构建与测试

## 环境要求

- Flutter（已启用 Android 工具链）
- Rust 与 Android 目标：
  ```sh
  rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
  cargo install cargo-ndk
  ```
- Android NDK（Android Studio 自带，或单独安装并设置 `ANDROID_NDK_HOME`）

## 构建与运行

Gradle 会在构建 APK 前自动调用 `cargo-ndk` 编译 Rust（见
`android/app/build.gradle.kts` 中的 `cargoNdkBuild` 任务）：

```sh
flutter run --release
# 或
flutter build apk --release
```

只打包 arm64-v8a（Rust 与 Flutter 都只编译该架构）：

```sh
flutter build apk --release \
  --target-platform android-arm64 \
  -P ordo.rustAbis=arm64-v8a
```

手动编译 Rust 核心（产物放入 `android/app/src/main/jniLibs`）：

```sh
./scripts/build_rust_android.sh
```

首次启动时应用会请求「所有文件访问权限」，请按提示前往系统设置授权。

## 测试

```sh
# Rust 单元测试
cargo test --manifest-path rust/Cargo.toml

# Dart 单元测试（含纯逻辑）
flutter test

# 桌面端可用动态库跑完整的 Dart <-> Rust 集成测试
cargo build --manifest-path rust/Cargo.toml
ORDO_CORE_LIB="$PWD/rust/target/debug/libordo_core.dylib" \
  flutter test test/ffi_integration_test.dart
```

Rust 单元测试包含公文包格式 / 排除规则 / 三方同步 / 冲突 / 写入安全用例；Dart 集成测试端到端覆盖公文包绑定、扫描、同步、冲突与移除绑定。
