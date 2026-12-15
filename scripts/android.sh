#!/usr/bin/env bash
# Sets up and launches an Android emulator or builds the Android APK locally.
#
# usage: scripts/android.sh <setup|emu|dev|build|push-music [dir]>
#
# On Apple Silicon Macs, this uses native arm64-v8a emulator images via
# Hypervisor.framework so the emulator runs the same aarch64 ABI as modern
# Android phones. Android Studio is not required: `setup` installs OpenJDK 21
# and Android command-line tools via Homebrew when missing, then downloads the
# SDK, NDK, emulator, and a Pixel 7 AVD ("overtone-phone").
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

AVD_NAME="${OVERTONE_ANDROID_AVD:-overtone-phone}"
API_LEVEL="35"
BUILD_TOOLS="35.0.0"
NDK_VERSION="27.2.12479018"

if [[ "$(uname -m)" == "arm64" || "$(uname -m)" == "aarch64" ]]; then
    EMU_ABI="arm64-v8a"
else
    EMU_ABI="x86_64"
fi
SYSTEM_IMAGE="system-images;android-${API_LEVEL};google_apis;${EMU_ABI}"

resolve_java_home() {
    if [[ -n "${JAVA_HOME:-}" && -x "${JAVA_HOME}/bin/java" ]]; then
        echo "$JAVA_HOME"
        return 0
    fi
    local candidates=(
        "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"
        "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"
        "/usr/local/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"
        "/Applications/Android Studio.app/Contents/jbr/Contents/Home"
        "/usr/lib/jvm/java-21-openjdk-amd64"
        "/usr/lib/jvm/java-17-openjdk-amd64"
    )
    local dir
    for dir in "${candidates[@]}"; do
        if [[ -x "$dir/bin/java" ]]; then
            echo "$dir"
            return 0
        fi
    done
    if [[ "$(uname -s)" == "Darwin" ]] && command -v /usr/libexec/java_home >/dev/null 2>&1; then
        /usr/libexec/java_home -v 21 2>/dev/null || /usr/libexec/java_home -v 17 2>/dev/null || true
    fi
}

resolve_android_home() {
    if [[ -n "${ANDROID_HOME:-}" ]]; then
        echo "$ANDROID_HOME"
        return 0
    fi
    if [[ "$(uname -s)" == "Darwin" ]]; then
        echo "$HOME/Library/Android/sdk"
    else
        echo "$HOME/Android/Sdk"
    fi
}

find_cmdline_tool() {
    local tool="$1"
    local candidates=(
        "${ANDROID_HOME}/cmdline-tools/latest/bin/${tool}"
        "/opt/homebrew/share/android-commandlinetools/cmdline-tools/latest/bin/${tool}"
        "/usr/local/share/android-commandlinetools/cmdline-tools/latest/bin/${tool}"
    )
    local path
    for path in "${candidates[@]}"; do
        if [[ -x "$path" ]]; then
            echo "$path"
            return 0
        fi
    done
    if command -v "$tool" >/dev/null 2>&1; then
        command -v "$tool"
        return 0
    fi
    return 1
}

export_env() {
    local java_home
    java_home="$(resolve_java_home)"
    if [[ -z "$java_home" ]]; then
        echo "error: JDK 17 or 21 not found. Run 'just android-setup' first." >&2
        exit 1
    fi
    export JAVA_HOME="$java_home"
    export ANDROID_HOME="$(resolve_android_home)"

    local ndk_dir="${NDK_HOME:-${ANDROID_NDK_HOME:-}}"
    if [[ -z "$ndk_dir" && -d "$ANDROID_HOME/ndk/$NDK_VERSION" ]]; then
        ndk_dir="$ANDROID_HOME/ndk/$NDK_VERSION"
    elif [[ -z "$ndk_dir" && -d "$ANDROID_HOME/ndk" ]]; then
        ndk_dir="$(find "$ANDROID_HOME/ndk" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)"
    fi
    if [[ -n "$ndk_dir" ]]; then
        export NDK_HOME="$ndk_dir"
        export ANDROID_NDK_HOME="$ndk_dir"
    fi

    export PATH="$JAVA_HOME/bin:$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$ANDROID_HOME/cmdline-tools/latest/bin:$PATH"
}

cmd_setup() {
    if [[ "$(uname -s)" == "Darwin" ]]; then
        if ! command -v brew >/dev/null 2>&1; then
            echo "error: Homebrew is required on macOS for automatic Android setup." >&2
            exit 1
        fi
        if [[ -z "$(resolve_java_home)" ]]; then
            echo "Installing OpenJDK 21 via Homebrew..."
            brew install openjdk@21
        fi
        export ANDROID_HOME="$(resolve_android_home)"
        if ! find_cmdline_tool sdkmanager >/dev/null 2>&1; then
            echo "Installing Android command-line tools via Homebrew..."
            brew install --cask android-commandlinetools
        fi
    fi

    export_env
    mkdir -p "$ANDROID_HOME"

    local sdkmanager avdmanager
    sdkmanager="$(find_cmdline_tool sdkmanager)" || {
        echo "error: sdkmanager not found. Install Android command-line tools and retry." >&2
        exit 1
    }
    avdmanager="$(find_cmdline_tool avdmanager)" || {
        echo "error: avdmanager not found. Install Android command-line tools and retry." >&2
        exit 1
    }

    echo "Adding Rust target aarch64-linux-android..."
    rustup target add aarch64-linux-android

    echo "Accepting Android SDK licenses..."
    yes | "$sdkmanager" --sdk_root="$ANDROID_HOME" --licenses >/dev/null || true

    echo "Installing Android SDK platform, NDK ${NDK_VERSION}, emulator, and ${EMU_ABI} system image..."
    "$sdkmanager" --sdk_root="$ANDROID_HOME" \
        "cmdline-tools;latest" \
        "platform-tools" \
        "emulator" \
        "platforms;android-${API_LEVEL}" \
        "build-tools;${BUILD_TOOLS}" \
        "ndk;${NDK_VERSION}" \
        "$SYSTEM_IMAGE"

    avdmanager="$(find_cmdline_tool avdmanager)"
    local avd_opts="-Dcom.android.sdkmanager.toolsdir=${ANDROID_HOME}/cmdline-tools/latest"

    if AVDMANAGER_OPTS="${avd_opts} ${AVDMANAGER_OPTS:-}" "$avdmanager" list avd -c | grep -qx "$AVD_NAME"; then
        echo "AVD '${AVD_NAME}' already exists."
    else
        echo "Creating AVD '${AVD_NAME}' (${EMU_ABI}, Pixel 7)..."
        echo "no" | AVDMANAGER_OPTS="${avd_opts} ${AVDMANAGER_OPTS:-}" "$avdmanager" create avd \
            --name "$AVD_NAME" \
            --package "$SYSTEM_IMAGE" \
            --device "pixel_7" \
            --force
    fi

    echo "Android emulator setup complete. Run 'just android-dev' to preview Overtone."
}

has_online_device() {
    adb devices | awk 'NR>1 && $2=="device" { found=1 } END { exit !found }'
}

cmd_emu() {
    export_env
    if ! command -v adb >/dev/null 2>&1 || ! command -v emulator >/dev/null 2>&1; then
        echo "error: Android SDK tools not found. Run 'just android-setup' first." >&2
        exit 1
    fi

    if has_online_device; then
        echo "Using already-running Android device/emulator:"
        adb devices
        return 0
    fi

    if ! emulator -list-avds | grep -qx "$AVD_NAME"; then
        echo "error: AVD '${AVD_NAME}' not found. Run 'just android-setup' first." >&2
        exit 1
    fi

    local log="/tmp/overtone-android-emulator.log"
    echo "Starting Android emulator '${AVD_NAME}' (log: ${log})..."
    nohup emulator -avd "$AVD_NAME" -no-snapshot-save >"$log" 2>&1 </dev/null &

    echo "Waiting for Android to finish booting..."
    adb wait-for-device
    local tries=0
    while [[ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" != "1" ]]; do
        tries=$((tries + 1))
        if (( tries > 120 )); then
            echo "error: timed out waiting for emulator to boot (see ${log})." >&2
            exit 1
        fi
        sleep 2
    done
    echo "Android emulator '${AVD_NAME}' is ready."
}

cmd_dev() {
    cmd_emu
    if [[ -z "${NDK_HOME:-}" ]]; then
        echo "error: Android NDK not found. Run 'just android-setup' first." >&2
        exit 1
    fi
    pnpm --dir app tauri android dev
}

cmd_build() {
    export_env
    if [[ -z "${NDK_HOME:-}" ]]; then
        echo "error: Android NDK not found. Run 'just android-setup' first." >&2
        exit 1
    fi
    pnpm --dir app tauri android build --apk --debug --target aarch64
    echo "Built debug APK(s):"
    find app/src-tauri/gen/android/app/build/outputs/apk -name "*.apk" -print
}

cmd_push_music() {
    local src="${1:-local/music}"
    if [[ ! -d "$src" ]]; then
        echo "error: music directory '${src}' not found." >&2
        echo "usage: just android-push-music <path-to-test-music-folder>" >&2
        exit 1
    fi
    cmd_emu
    local dest="/sdcard/Music/overtone-test"
    echo "Pushing '${src}' to emulator '${dest}'..."
    adb shell mkdir -p "$dest"
    adb push "${src}/." "$dest/"
    echo "Done. In Overtone Settings > Library folders, add /storage/emulated/0/Music and scan."
}

case "${1:-}" in
    setup) cmd_setup ;;
    emu) cmd_emu ;;
    dev) cmd_dev ;;
    build) cmd_build ;;
    push-music) cmd_push_music "${2:-local/music}" ;;
    *)
        echo "usage: scripts/android.sh <setup|emu|dev|build|push-music [dir]>" >&2
        exit 2
        ;;
esac
