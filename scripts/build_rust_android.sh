#!/usr/bin/env bash
# 交叉编译 Ordo 的 Rust 核心（含高权限辅助进程）到 Android 各 ABI。
#
# 依赖：
#   rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
#   cargo install cargo-ndk
#   Android NDK（通过 ANDROID_NDK_HOME，或 ANDROID_HOME/ndk/<version> 指定）
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ABIS=(arm64-v8a armeabi-v7a x86_64)
TRIPLES=(aarch64-linux-android armv7-linux-androideabi x86_64-linux-android)

ARGS=()
for abi in "${ABIS[@]}"; do
  ARGS+=(-t "$abi")
done

cd "$ROOT/rust"
cargo ndk "${ARGS[@]}" -o "$ROOT/android/app/src/main/jniLibs" build --release

ASSETS="$ROOT/android/app/src/main/assets/privd"
for i in "${!ABIS[@]}"; do
  abi="${ABIS[$i]}"
  triple="${TRIPLES[$i]}"
  binary="$ROOT/rust/target/$triple/release/ordo-privd"
  if [[ ! -f "$binary" ]]; then
    echo "缺少辅助进程产物：$binary" >&2
    exit 1
  fi
  mkdir -p "$ASSETS/$abi"
  cp "$binary" "$ASSETS/$abi/ordo-privd"
done

echo "Rust 核心已编译到 android/app/src/main/jniLibs"
echo "高权限辅助进程已复制到 android/app/src/main/assets/privd"
