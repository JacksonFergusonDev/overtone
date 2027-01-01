#!/usr/bin/env bash
# Sets up and launches an Android emulator or builds the Android APK locally.
#
# usage: scripts/android.sh <setup|check|emu|dev|lint|build|push-music [dir]>
#        scripts/android.sh <setup|check> --build-only
#
# --build-only installs and checks only what building the APK needs (JDK, Rust
# target, platform tools, NDK) and skips the emulator, system image, and AVD.
# It is the setup for Linux machines without KVM, such as agent containers,
# which can build the APK but can't run it. On Linux, `setup` also downloads
# Google's command-line tools itself, because no package manager has them.
#
# On Apple Silicon Macs, this uses native arm64-v8a emulator images via
# Hypervisor.framework so the emulator runs the same aarch64 ABI as modern
# Android phones. Android Studio is not required: `setup` installs OpenJDK 21
# and Android command-line tools via Homebrew when missing, then downloads the
# SDK, NDK, emulator, and a Pixel 7 AVD ("overtone-phone").
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

AVD_NAME="${OVERTONE_ANDROID_AVD:-overtone-phone}"
# The emulator's Android version. Gradle downloads the platform and build tools
# that compileSdk in app/src-tauri/gen/android/app/build.gradle.kts names.
API_LEVEL="35"
# Fixes the serial of the emulator this script starts. Away from the default
# 5554, which another emulator may use.
EMU_PORT="5584"
# .github/workflows/android.yml reads this line, so CI builds with the same NDK.
NDK_VERSION="27.2.12479018"
# Google's command-line tools for Linux, from dl.google.com. Pinned with the
# SHA-1 that Google's repository2-3.xml lists for this file.
CMDLINE_TOOLS_ZIP="commandlinetools-linux-17093898_latest.zip"
CMDLINE_TOOLS_SHA1="004febf4fc1c08a429c3a8bb9811ce5b48c69652"
BUILD_ONLY=0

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
        /usr/lib/jvm/java-21-openjdk*
        /usr/lib/jvm/java-17-openjdk*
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
        if [[ "$(uname -s)" == "Darwin" ]]; then
            echo "error: JDK 17 or 21 not found. Run 'just android-setup' first." >&2
        else
            echo "error: JDK 17 or 21 not found. Install one, or set JAVA_HOME to it." >&2
        fi
        exit 1
    fi
    export JAVA_HOME="$java_home"
    ANDROID_HOME="$(resolve_android_home)"
    export ANDROID_HOME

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

    # On a Mac, Android gets a build folder of its own, which
    # the worktree-target hook copies whole into worktrees. Elsewhere, such as
    # in CI, it stays in target/.
    if [[ "$(uname -s)" == "Darwin" ]]; then
        export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target/android}"
    fi

    export PATH="$JAVA_HOME/bin:$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$ANDROID_HOME/cmdline-tools/latest/bin:$PATH"
}

# Linux only: downloads Google's command-line tools into
# $ANDROID_HOME/cmdline-tools/latest when sdkmanager isn't there yet.
install_cmdline_tools_linux() {
    local dest="$ANDROID_HOME/cmdline-tools/latest"
    [[ -x "$dest/bin/sdkmanager" ]] && return 0
    local tool
    for tool in curl unzip sha1sum; do
        command -v "$tool" >/dev/null 2>&1 || {
            echo "error: '${tool}' is required to download the Android command-line tools." >&2
            exit 1
        }
    done
    local tmp
    tmp="$(mktemp -d)"
    echo "Downloading the Android command-line tools (${CMDLINE_TOOLS_ZIP})..."
    curl -fsSL --retry 3 -o "$tmp/tools.zip" "https://dl.google.com/android/repository/${CMDLINE_TOOLS_ZIP}"
    if [[ "$(sha1sum "$tmp/tools.zip" | cut -d' ' -f1)" != "$CMDLINE_TOOLS_SHA1" ]]; then
        echo "error: ${CMDLINE_TOOLS_ZIP} does not match its pinned SHA-1; not installing it." >&2
        rm -rf "$tmp"
        exit 1
    fi
    unzip -q "$tmp/tools.zip" -d "$tmp/unpacked"
    mkdir -p "$ANDROID_HOME/cmdline-tools"
    rm -rf "$dest"
    mv "$tmp/unpacked/cmdline-tools" "$dest"
    rm -rf "$tmp"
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
        ANDROID_HOME="$(resolve_android_home)"
        export ANDROID_HOME
        if ! find_cmdline_tool sdkmanager >/dev/null 2>&1; then
            echo "Installing Android command-line tools via Homebrew..."
            brew install --cask android-commandlinetools
        fi
    fi

    export_env
    mkdir -p "$ANDROID_HOME"
    if [[ "$(uname -s)" == "Linux" ]]; then
        install_cmdline_tools_linux
    fi

    local sdkmanager
    sdkmanager="$(find_cmdline_tool sdkmanager)" || {
        echo "error: sdkmanager not found. Install Android command-line tools and retry." >&2
        exit 1
    }

    echo "Adding Rust target aarch64-linux-android..."
    rustup target add aarch64-linux-android

    echo "Accepting Android SDK licenses..."
    yes | "$sdkmanager" --sdk_root="$ANDROID_HOME" --licenses >/dev/null || true

    local packages=("cmdline-tools;latest" "platform-tools" "ndk;${NDK_VERSION}")
    if [[ "$BUILD_ONLY" -eq 1 ]]; then
        echo "Installing Android platform tools and NDK ${NDK_VERSION} (--build-only: no emulator)..."
    else
        echo "Installing Android NDK ${NDK_VERSION}, emulator, and ${EMU_ABI} system image..."
        packages+=("emulator" "$SYSTEM_IMAGE")
    fi
    "$sdkmanager" --sdk_root="$ANDROID_HOME" "${packages[@]}"

    if [[ "$BUILD_ONLY" -eq 1 ]]; then
        echo "Android build tooling installed. Run 'just android-build' to build the debug APK."
        return 0
    fi

    # avdmanager looks for system images in the SDK it was installed in, so
    # name this one, in case it is Homebrew's copy.
    local avdmanager
    avdmanager="$(find_cmdline_tool avdmanager)"
    local avd_opts="-Dcom.android.sdkmanager.toolsdir=${ANDROID_HOME}/cmdline-tools/latest"

    if grep -qx "$AVD_NAME" < <(AVDMANAGER_OPTS="${avd_opts} ${AVDMANAGER_OPTS:-}" "$avdmanager" list avd -c); then
        echo "AVD '${AVD_NAME}' already exists."
    else
        echo "Creating AVD '${AVD_NAME}' (${EMU_ABI}, Pixel 7)..."
        echo "no" | AVDMANAGER_OPTS="${avd_opts} ${AVDMANAGER_OPTS:-}" "$avdmanager" create avd \
            --name "$AVD_NAME" \
            --package "$SYSTEM_IMAGE" \
            --device "pixel_7" \
            --force
    fi

    echo "Android emulator setup complete. Run 'just android-emu' to preview Overtone."
}

# Lists what `setup` still has to install, one per line, and changes nothing.
# Fails if anything is missing.
cmd_check() {
    local missing=""
    ANDROID_HOME="$(resolve_android_home)"
    export ANDROID_HOME

    [[ -n "$(resolve_java_home)" ]] || missing+="JDK 17 or 21"$'\n'
    # Without RUSTUP_AUTO_INSTALL=0, rustup may download a missing toolchain.
    RUSTUP_AUTO_INSTALL=0 rustup target list --installed 2>/dev/null | grep -x aarch64-linux-android >/dev/null ||
        missing+="Rust target aarch64-linux-android"$'\n'
    [[ -x "$ANDROID_HOME/platform-tools/adb" ]] || missing+="Android platform tools (adb)"$'\n'

    # An interrupted download can leave the folder without this file.
    local ndk_dir="${NDK_HOME:-${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/$NDK_VERSION}}"
    [[ -f "$ndk_dir/source.properties" ]] || missing+="Android NDK ${NDK_VERSION}"$'\n'

    if [[ "$BUILD_ONLY" -eq 0 ]]; then
        [[ -d "$ANDROID_HOME/${SYSTEM_IMAGE//;//}" ]] || missing+="Android ${API_LEVEL} ${EMU_ABI} system image"$'\n'
        local emulator="$ANDROID_HOME/emulator/emulator"
        if [[ ! -x "$emulator" ]]; then
            missing+="Android emulator"$'\n'
        elif ! "$emulator" -list-avds 2>/dev/null | grep -x "$AVD_NAME" >/dev/null; then
            missing+="Android virtual device '${AVD_NAME}'"$'\n'
        fi
    fi

    [[ -n "$missing" ]] || return 0
    printf '%s' "$missing"
    return 1
}

# Serials of the devices in one of adb's states, such as "device".
devices_in_state() {
    adb devices | awk -v state="$1" 'NR>1 && $2==state { print $1 }'
}

# Waits until a device has booted. With the emulator's process id, also stops
# when that process ends.
wait_for_boot() {
    local serial="$1" pid="${2:-}" log="${3:-}"
    local tries=0
    while [[ "$(adb -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" != "1" ]]; do
        if [[ -n "$pid" ]] && ! kill -0 "$pid" 2>/dev/null; then
            echo "error: the emulator stopped before it finished booting:" >&2
            tail -n 5 "$log" >&2
            exit 1
        fi
        tries=$((tries + 1))
        if (( tries > 120 )); then
            echo "error: timed out waiting for ${serial} to boot${log:+ (see ${log})}." >&2
            exit 1
        fi
        sleep 2
    done
}

boot_emulator() {
    if ! grep -qx "$AVD_NAME" < <(emulator -list-avds); then
        echo "error: AVD '${AVD_NAME}' not found. Run 'just android-setup' first." >&2
        exit 1
    fi

    export ANDROID_SERIAL="emulator-${EMU_PORT}"
    local log="${TMPDIR:-/tmp}/overtone-android-emulator.log"
    echo "Starting Android emulator '${AVD_NAME}' (log: ${log})..."
    nohup emulator -avd "$AVD_NAME" -port "$EMU_PORT" -no-snapshot-save >"$log" 2>&1 </dev/null &

    echo "Waiting for Android to finish booting..."
    wait_for_boot "$ANDROID_SERIAL" "$!" "$log"
    echo "Android emulator '${AVD_NAME}' is ready."
}

# Picks a connected physical Android phone and exports it as ANDROID_SERIAL.
# Never boots the emulator.
select_phone() {
    export_env
    if ! command -v adb >/dev/null 2>&1; then
        echo "error: Android SDK tools (adb) not found. Run 'just android-setup' first." >&2
        exit 1
    fi

    if [[ -z "${ANDROID_SERIAL:-}" ]]; then
        local ready
        ready="$(devices_in_state device | grep -v '^emulator-' || true)"
        if [[ "$ready" == *$'\n'* ]]; then
            echo "error: several Android phones are connected. Choose one with ANDROID_SERIAL:" >&2
            echo "$ready" >&2
            exit 1
        fi
        ANDROID_SERIAL="$ready"
    fi

    if [[ -z "$ANDROID_SERIAL" ]]; then
        echo "error: no ready Android phone found via adb." >&2
        local pending
        pending="$(adb devices | awk 'NR>1 && $1 !~ /^emulator-/ && ($2=="unauthorized" || $2=="offline") { print $0 }')"
        if [[ -n "$pending" ]]; then
            echo "Detected phone(s) not ready yet:" >&2
            echo "$pending" >&2
            echo "Unlock the phone and accept the debugging prompt, or reconnect it." >&2
        else
            echo "Connect a phone with USB debugging or Wireless debugging enabled." >&2
        fi
        echo "To run in the emulator instead, use 'just android-emu'." >&2
        exit 1
    fi

    export ANDROID_SERIAL
    echo "Using the Android phone ${ANDROID_SERIAL}."
    wait_for_boot "$ANDROID_SERIAL"
}

# Picks a running Android emulator or boots the local AVD, and exports it as
# ANDROID_SERIAL. Ignores physical phones.
select_emulator() {
    export_env
    if ! command -v adb >/dev/null 2>&1 || ! command -v emulator >/dev/null 2>&1; then
        echo "error: Android SDK tools not found. Run 'just android-setup' first." >&2
        exit 1
    fi

    if [[ -z "${ANDROID_SERIAL:-}" ]]; then
        local ready
        ready="$(devices_in_state device | grep '^emulator-' || true)"
        if [[ "$ready" == *$'\n'* ]]; then
            echo "error: several Android emulators are running. Choose one with ANDROID_SERIAL:" >&2
            echo "$ready" >&2
            exit 1
        fi
        # An emulator that is still starting shows as offline.
        ANDROID_SERIAL="${ready:-$(devices_in_state offline | grep '^emulator-' | head -n 1 || true)}"
    fi

    if [[ -n "$ANDROID_SERIAL" ]]; then
        export ANDROID_SERIAL
        echo "Using the Android emulator ${ANDROID_SERIAL}."
        wait_for_boot "$ANDROID_SERIAL"
        return 0
    fi

    boot_emulator
}

# Picks the one device to use (phone or emulator) and exports it as
# ANDROID_SERIAL, booting the emulator when none is connected.
select_any_device() {
    export_env
    if ! command -v adb >/dev/null 2>&1 || ! command -v emulator >/dev/null 2>&1; then
        echo "error: Android SDK tools not found. Run 'just android-setup' first." >&2
        exit 1
    fi

    if [[ -z "${ANDROID_SERIAL:-}" ]]; then
        local ready
        ready="$(devices_in_state device)"
        if [[ "$ready" == *$'\n'* ]]; then
            echo "error: several Android devices are connected. Choose one with ANDROID_SERIAL:" >&2
            echo "$ready" >&2
            exit 1
        fi
        # An emulator that is still starting shows as offline.
        ANDROID_SERIAL="${ready:-$(devices_in_state offline | grep '^emulator-' | head -n 1 || true)}"
    fi

    if [[ -n "$ANDROID_SERIAL" ]]; then
        export ANDROID_SERIAL
        echo "Using the Android device ${ANDROID_SERIAL}."
        wait_for_boot "$ANDROID_SERIAL"
        return 0
    fi

    boot_emulator
}

# Linux only: Maven Central answers shared and sandbox IPs with HTTP 429, so
# resolve it through Google's mirror, as the Android workflow does.
use_gradle_mirror() {
    [[ "$(uname -s)" == "Linux" ]] || return 0
    local dir="${GRADLE_USER_HOME:-$HOME/.gradle}/init.d"
    mkdir -p "$dir"
    cp scripts/gradle/maven-mirror.init.gradle "$dir/overtone-maven-mirror.gradle"
}

clear_tauri_dev_suffix() {
    local gradle="app/src-tauri/gen/android/app/build.gradle.kts"
    local suffix_line='            applicationIdSuffix = ".dev"'
    # Tauri writes this line into the Gradle file while running. Remove only
    # that generated line so an interrupted session leaves no unrelated edits.
    if grep -Fxq "$suffix_line" "$gradle"; then
        sed -i.overtone-dev-backup '/^            applicationIdSuffix = "\.dev"$/d' "$gradle"
        rm -f "${gradle}.overtone-dev-backup"
    fi
}

run_tauri_dev() (
    if [[ -z "${NDK_HOME:-}" ]]; then
        echo "error: Android NDK not found. Run 'just android-setup' first." >&2
        exit 1
    fi
    use_gradle_mirror
    trap clear_tauri_dev_suffix EXIT
    pnpm --dir app tauri android dev --config '{"bundle":{"android":{"debugApplicationIdSuffix":".dev"}}}'
)

cmd_emu() {
    select_emulator
    run_tauri_dev
}

cmd_dev() {
    select_phone
    run_tauri_dev
}

cmd_lint() {
    export_env
    if [[ -z "${NDK_HOME:-}" ]]; then
        echo "error: Android NDK not found. Run 'just android-setup' first." >&2
        exit 1
    fi
    local llvm_bin
    llvm_bin="$(find "$NDK_HOME/toolchains/llvm/prebuilt" -mindepth 2 -maxdepth 2 -type d -name bin | head -n 1)"
    if [[ -z "$llvm_bin" || ! -x "$llvm_bin/aarch64-linux-android26-clang" ]]; then
        echo "error: Android NDK LLVM toolchain not found under ${NDK_HOME}." >&2
        exit 1
    fi
    CC_aarch64_linux_android="$llvm_bin/aarch64-linux-android26-clang" \
        CXX_aarch64_linux_android="$llvm_bin/aarch64-linux-android26-clang++" \
        AR_aarch64_linux_android="$llvm_bin/llvm-ar" \
        RANLIB_aarch64_linux_android="$llvm_bin/llvm-ranlib" \
        CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$llvm_bin/aarch64-linux-android26-clang" \
        cargo clippy --locked --target aarch64-linux-android \
            -p overtone-app \
            -p overtone-underlay \
            -p overtone-audio \
            -p overtone-fs \
            --lib -- -D warnings
}

cmd_build() {
    export_env
    if [[ -z "${NDK_HOME:-}" ]]; then
        echo "error: Android NDK not found. Run 'just android-setup' first." >&2
        exit 1
    fi
    use_gradle_mirror
    pnpm --dir app tauri android build --apk --debug --target aarch64
    echo "Built debug APK(s):"
    find app/src-tauri/gen/android/app/build/outputs/apk -name "*.apk" -print
}

cmd_push_music() {
    local src="${1:-}"
    if [[ -z "$src" ]]; then
        src="local/music"
        # `just setup` downloads free tracks here when there is no other music.
        if [[ ! -d "$src" && -d local/free-music/internet-archive ]]; then
            src="local/free-music/internet-archive"
        fi
    fi
    if [[ ! -d "$src" ]]; then
        echo "error: music directory '${src}' not found." >&2
        echo "usage: just android-push-music <path-to-test-music-folder>" >&2
        exit 1
    fi
    select_any_device
    local dest="/sdcard/Music/overtone-test"
    echo "Pushing '${src}' to '${dest}' on ${ANDROID_SERIAL}..."
    adb shell mkdir -p "$dest"
    adb push "${src}/." "$dest/"
    echo "Done. In Overtone Settings > Library folders, add /storage/emulated/0/Music and scan."
}

if [[ "${2:-}" == "--build-only" ]]; then
    case "${1:-}" in
        setup | check) BUILD_ONLY=1 ;;
        *) echo "error: --build-only only applies to setup and check." >&2; exit 2 ;;
    esac
fi

case "${1:-}" in
    setup) cmd_setup ;;
    check) cmd_check ;;
    emu) cmd_emu ;;
    dev) cmd_dev ;;
    lint) cmd_lint ;;
    build) cmd_build ;;
    push-music) cmd_push_music "${2:-}" ;;
    *)
        echo "usage: scripts/android.sh <setup|check [--build-only]|emu|dev|lint|build|push-music [dir]>" >&2
        exit 2
        ;;
esac
