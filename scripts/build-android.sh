#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
NATIVE_ONLY=0
if [ "${1:-}" = "--native-only" ]; then
    NATIVE_ONLY=1
    shift
fi

TARGETS=("$@")
if [ "${#TARGETS[@]}" -eq 0 ]; then
    TARGETS=(aarch64-linux-android x86_64-linux-android)
fi

SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [ -z "$NDK" ] && [ -d "$SDK/ndk" ]; then
    NDK="$(find "$SDK/ndk" -mindepth 1 -maxdepth 1 -type d | awk -F/ '{ version=$NF; print version "\t" $0 }' | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1 | cut -f2-)"
fi
if [ -z "$NDK" ] || [ ! -d "$NDK" ]; then
    echo "Android NDK not found. Set ANDROID_NDK_HOME or install an NDK under $SDK/ndk." >&2
    exit 1
fi

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) HOST_TAG=linux-x86_64 ;;
    Darwin-x86_64) HOST_TAG=darwin-x86_64 ;;
    Darwin-arm64) HOST_TAG=darwin-arm64 ;;
    *)
        echo "Unsupported Android NDK host: $(uname -s)-$(uname -m)" >&2
        exit 1
        ;;
esac

TOOLCHAIN="$NDK/toolchains/llvm/prebuilt/$HOST_TAG"
if [ ! -d "$TOOLCHAIN" ]; then
    echo "Android NDK toolchain not found at $TOOLCHAIN" >&2
    exit 1
fi

API=24
for target in "${TARGETS[@]}"; do
    case "$target" in
        aarch64-linux-android) ABI=arm64-v8a; CLANG_PREFIX=aarch64-linux-android ;;
        armv7-linux-androideabi) ABI=armeabi-v7a; CLANG_PREFIX=armv7a-linux-androideabi ;;
        x86_64-linux-android) ABI=x86_64; CLANG_PREFIX=x86_64-linux-android ;;
        i686-linux-android) ABI=x86; CLANG_PREFIX=i686-linux-android ;;
        *)
            echo "Unsupported Android target: $target" >&2
            exit 1
            ;;
    esac

    linker="$TOOLCHAIN/bin/${CLANG_PREFIX}${API}-clang"
    if [ ! -x "$linker" ]; then
        echo "Android linker not found: $linker" >&2
        exit 1
    fi

    if ! rustup target list --installed | grep -Fx "$target" >/dev/null; then
        rustup target add "$target"
    fi

    upper="$(echo "$target" | tr '[:lower:]-' '[:upper:]_')"
    env_name="$(echo "$target" | tr '-' '_')"
    echo "Building VaultLite for $target ($ABI)…"
    env \
        "CARGO_TARGET_${upper}_LINKER=$linker" \
        "CC_${env_name}=$linker" \
        "AR_${env_name}=$TOOLCHAIN/bin/llvm-ar" \
        cargo build --release --locked --target "$target"

    output_dir="$ROOT/android/app/src/main/jniLibs/$ABI"
    mkdir -p "$output_dir"
    cp "$ROOT/target/$target/release/vaultlite" "$output_dir/libvaultlite.so"
done

if [ "$NATIVE_ONLY" -eq 1 ]; then
    exit 0
fi

if command -v gradle >/dev/null 2>&1; then
    gradle --no-daemon -p "$ROOT/android" assembleDebug
else
    echo "Native libraries built. Install Gradle and run: gradle -p android assembleDebug" >&2
    exit 1
fi
