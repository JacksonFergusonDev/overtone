#!/usr/bin/env bash
# Set up a fresh checkout for development on Linux (Debian or Ubuntu, x86_64 or arm64).
#
#   just setup-linux                  # once `just` is installed
#   scripts/setup-linux.sh [options]  # works before `just` is installed
#
# This is the path for agents in Linux containers and for contributors on
# Linux. Apple Silicon Macs use scripts/setup-dev.sh (`just setup`) instead.
# What a Linux machine can and can't verify is in
# engineering/platform-boundary.md.
#
# It installs the system libraries the Rust workspace links against, the tools
# the hooks and recipes call (just, prek, a Go new enough to build gitleaks), a
# recent static ffmpeg, the pinned
# Rust toolchain's components, the locked frontend dependencies, and the Git
# hooks. Every step is safe to repeat: it only adds things and never replaces or
# deletes anything you already have. It uses sudo (or root) for apt only, and
# never touches ~/Music or any DJ software data.
#
# Options:
#   --check            Report what is missing and change nothing.
#   --android          Also install what building the Android APK needs: a JDK,
#                      the Rust target, platform tools, and the NDK (about 3 GB;
#                      needs dl.google.com). It installs no emulator, because a
#                      Linux container has no KVM to run one.
#   --music            Also download free test music into local/ (needs
#                      archive.org, which some sandboxes block).
#   -h, --help         Show this help.
#
# Tools installed with uv land in ~/.local/bin. Put it first in PATH, because
# the static ffmpeg there has to win over an older one from apt:
#   export PATH="$HOME/.local/bin:$PATH"

set -euo pipefail

REPO_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)

# System libraries: audio output, libclang for bindgen, Tauri's WebKitGTK shell,
# the tray icon, and a software Vulkan driver (lavapipe) so the wgpu visualizer
# tests run without a GPU. CMake, NASM, and zlib build the bundled ffmpeg
# (scripts/build-ffmpeg.sh), and xdg-utils and file package the AppImage. xvfb
# and dbus give headless windows and a session bus for GUI and media key checks.
APT_PACKAGES="build-essential pkg-config git curl unzip ca-certificates \
  libasound2-dev libclang-dev libwebkit2gtk-4.1-dev libxdo-dev \
  libayatana-appindicator3-dev librsvg2-dev \
  cmake nasm zlib1g-dev xdg-utils file \
  mesa-vulkan-drivers libvulkan1 xvfb dbus"
ANDROID_APT_PACKAGES="openjdk-21-jdk-headless"

# Overtone requires ffmpeg 9 or newer (older versions such as 6.1 miss FLAC
# damage in the integrity check; see engineering/platform-boundary.md#known-differences-on-linux).
MIN_FFMPEG_MAJOR=9
# A PyPI wheel that bundles a static ffmpeg binary. Ubuntu 24.04 ships 6.1.
FFMPEG_WHEEL="imageio-ffmpeg==0.8.2"
# Everything this script downloads itself goes here, with links in LOCAL_BIN.
SETUP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/overtone-setup"
FFMPEG_VENV="$SETUP_DIR/ffmpeg"
LOCAL_BIN="$HOME/.local/bin"

# prek builds the gitleaks and actionlint hooks from source, which needs the
# newest Go version in their go.mod files (1.27.5 for actionlint at the revs in
# .pre-commit-config.yaml). Without a new enough Go, prek downloads one from
# go.dev, which sandboxes often block. Raise GO_VERSION and both checksums when
# a hook's rev moves past it. The tarball comes from dl.google.com; the
# checksums are in https://dl.google.com/go/<file>.sha256.
GO_VERSION="1.27.5"
GO_SHA256_AMD64="174b28eaedab04ef98bf14ee72d24122d14f66fcde618c76028b61d9f88fff91"
GO_SHA256_ARM64="6646f0fca41f88090aef3ebbfc2b93a80b33c329f16f8a140302809eea0ebbdb"

CHECK_ONLY=0
WITH_ANDROID=0
WITH_MUSIC=0

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  BOLD=$'\033[1m' RED=$'\033[31m' GREEN=$'\033[32m' YELLOW=$'\033[33m' BLUE=$'\033[1;34m' RESET=$'\033[0m'
else
  BOLD="" RED="" GREEN="" YELLOW="" BLUE="" RESET=""
fi

WARN_LIST=""
FAIL_LIST=""
SUDO=""

say() { printf '%s\n' "$*"; }
heading() { printf '\n%s=== %s ===%s\n' "$BLUE" "$*" "$RESET"; }
ok() { printf '%s✓%s %s\n' "$GREEN" "$RESET" "$*"; }
warn() { printf '%s!%s %s\n' "$YELLOW" "$RESET" "$*"; WARN_LIST="${WARN_LIST}${*}"$'\n'; }
fail() { printf '%s✗%s %s\n' "$RED" "$RESET" "$*"; FAIL_LIST="${FAIL_LIST}${*}"$'\n'; }

die() {
  printf '\n%serror:%s %s\n' "$RED" "$RESET" "$1" >&2
  [ -n "${2:-}" ] && printf '%s\n' "$2" >&2
  exit 1
}

on_error() {
  printf '\n%sSetup stopped unexpectedly (line %s).%s Nothing was deleted or replaced. Fix the error above and rerun; finished steps are skipped.\n' "$RED" "$1" "$RESET" >&2
}
trap 'on_error $LINENO' ERR
trap 'printf "\nInterrupted. Rerun to continue; finished steps are skipped.\n" >&2; exit 130' INT

usage() { sed -n '2,/^$/p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

parse_args() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --check) CHECK_ONLY=1 ;;
      --android) WITH_ANDROID=1 ;;
      --music) WITH_MUSIC=1 ;;
      -h | --help)
        usage
        exit 0
        ;;
      *) die "unknown option: $1" "Run with --help for the options." ;;
    esac
    shift
  done
}

# --- Preflight ---

preflight() {
  heading "Checking this machine"
  [ "$(uname -s)" = "Linux" ] || die "This script is for Linux (found $(uname -s))." \
    "On an Apple Silicon Mac, run scripts/setup-dev.sh (just setup) instead."
  command -v apt-get >/dev/null 2>&1 || die "apt-get is not available." \
    "This script supports Debian and Ubuntu. On other distributions, install the packages listed in APT_PACKAGES at the top of this script with your package manager, then rerun."
  ok "Linux $(uname -m)"
  if [ "$(id -u)" -eq 0 ]; then
    SUDO=""
  elif command -v sudo >/dev/null 2>&1 && sudo -n true 2>/dev/null; then
    SUDO="sudo"
  elif [ "$CHECK_ONLY" -eq 0 ]; then
    die "Installing system libraries needs root, and passwordless sudo is not available." \
      "Run this script as root, or install the packages in APT_PACKAGES yourself and rerun."
  fi
  PATH="$LOCAL_BIN:$HOME/.cargo/bin:$PATH"
  export PATH
}

# --- apt packages ---

apt_missing() {
  local pkg
  for pkg in "$@"; do
    dpkg -s "$pkg" >/dev/null 2>&1 || printf '%s ' "$pkg"
  done
}

# Installs the packages when any is missing. $1 names them for messages.
install_apt() {
  local label=$1
  shift
  local missing
  # shellcheck disable=SC2046
  missing=$(apt_missing "$@")
  if [ -z "$missing" ]; then
    ok "$label"
    return 0
  fi
  if [ "$CHECK_ONLY" -eq 1 ]; then
    fail "$label: missing ${missing}"
    return 0
  fi
  say "Installing ${missing}..."
  # shellcheck disable=SC2086
  if $SUDO apt-get update -qq && $SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends $missing; then
    ok "$label installed"
  else
    fail "Could not install ${missing}. Try: apt-get update && apt-get install -y ${missing}"
  fi
}

install_system_packages() {
  heading "System packages"
  # shellcheck disable=SC2086
  install_apt "System libraries" $APT_PACKAGES
  if [ "$WITH_ANDROID" -eq 1 ]; then
    # Skip the JDK when a 17 or 21 JDK is already there (scripts/android.sh looks in /usr/lib/jvm).
    if ls /usr/lib/jvm/java-21-openjdk*/bin/javac /usr/lib/jvm/java-17-openjdk*/bin/javac >/dev/null 2>&1; then
      ok "JDK for the Android build"
    else
      # shellcheck disable=SC2086
      install_apt "JDK for the Android build" $ANDROID_APT_PACKAGES
    fi
  fi
}

# --- Tools: uv, just, prek ---

install_uv_tool() {
  local tool=$1 package=$2
  if command -v "$tool" >/dev/null 2>&1; then
    ok "$tool ($("$tool" --version 2>&1 | head -n1))"
    return 0
  fi
  if [ "$CHECK_ONLY" -eq 1 ]; then
    fail "$tool is not installed"
    return 0
  fi
  if uv tool install --quiet "$package" && command -v "$tool" >/dev/null 2>&1; then
    ok "$tool installed ($("$tool" --version 2>&1 | head -n1))"
  else
    fail "Could not install $tool. Try: uv tool install $package"
  fi
}

install_tools() {
  heading "Tools"
  if ! command -v uv >/dev/null 2>&1; then
    if [ "$CHECK_ONLY" -eq 1 ]; then
      fail "uv is not installed"
      return 0
    fi
    if command -v python3 >/dev/null 2>&1 && python3 -m pip install --user --quiet --break-system-packages uv 2>/dev/null &&
      command -v uv >/dev/null 2>&1; then
      ok "uv installed"
    else
      fail "uv is not installed and pip could not install it. Install it from https://docs.astral.sh/uv/ and rerun."
      return 0
    fi
  else
    ok "uv ($(uv --version))"
  fi
  install_uv_tool just rust-just
  install_uv_tool prek prek

  local tool
  for tool in node pnpm; do
    if command -v "$tool" >/dev/null 2>&1; then
      ok "$tool ($("$tool" --version | head -n1))"
    else
      fail "$tool is not installed. Install Node (and pnpm 10 or later) with your usual tool, such as corepack or nvm, and rerun."
    fi
  done
}

# --- Links in ~/.local/bin ---

# True when $LOCAL_BIN/$1 is free, or is a link this script made earlier. A
# program or link of your own there is never replaced.
may_link() {
  local link="$LOCAL_BIN/$1"
  if [ -L "$link" ]; then
    case "$(readlink "$link")" in "$SETUP_DIR"/*) return 0 ;; *) return 1 ;; esac
  fi
  [ ! -e "$link" ]
}

# --- Go (for the gitleaks and actionlint hooks) ---

# True when version $1 is at least version $2.
version_at_least() { [ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1)" = "$2" ]; }

install_go() {
  heading "Go (builds the gitleaks and actionlint hooks)"
  local have
  have=$(go version 2>/dev/null | sed -n 's/^go version go\([0-9.]*\).*/\1/p' || true)
  if [ -n "$have" ] && version_at_least "$have" "$GO_VERSION"; then
    ok "Go $have"
    return 0
  fi
  if [ "$CHECK_ONLY" -eq 1 ]; then
    fail "Go ${have:-missing}: need $GO_VERSION or newer; run scripts/setup-linux.sh"
    return 0
  fi
  local arch sha
  case "$(uname -m)" in
    x86_64) arch=amd64 sha=$GO_SHA256_AMD64 ;;
    aarch64 | arm64) arch=arm64 sha=$GO_SHA256_ARM64 ;;
    *)
      fail "No Go $GO_VERSION download for $(uname -m). Install Go $GO_VERSION or newer yourself."
      return 0
      ;;
  esac
  if ! may_link go; then
    fail "Go ${have:-missing from PATH}: need $GO_VERSION or newer. $LOCAL_BIN/go is your own, so it was left alone. Update it, put $LOCAL_BIN first in PATH if it is new enough, or move it away and rerun."
    return 0
  fi
  say "Installing Go $GO_VERSION (Go ${have:-none} is installed)..."
  local dest="$SETUP_DIR/go-$GO_VERSION" tmp
  tmp=$(mktemp -d)
  if curl -fsSL --retry 3 -o "$tmp/go.tgz" "https://dl.google.com/go/go${GO_VERSION}.linux-${arch}.tar.gz" &&
    [ "$(sha256sum "$tmp/go.tgz" | cut -d' ' -f1)" = "$sha" ]; then
    rm -rf "$dest"
    mkdir -p "$dest" "$LOCAL_BIN"
    tar -xzf "$tmp/go.tgz" -C "$dest" --strip-components=1
    ln -sf "$dest/bin/go" "$LOCAL_BIN/go"
    hash -r
    ok "Go $GO_VERSION linked at $LOCAL_BIN/go"
  else
    fail "Could not download Go $GO_VERSION from dl.google.com, or its checksum did not match. Install Go $GO_VERSION or newer yourself."
  fi
  rm -rf "$tmp"
}

# --- ffmpeg ---

ffmpeg_major() { ffmpeg -version 2>/dev/null | sed -n '1s/^ffmpeg version [nN]\{0,1\}\([0-9][0-9]*\).*/\1/p'; }

install_ffmpeg() {
  heading "ffmpeg"
  local major
  major=$(ffmpeg_major || true)
  if [ -n "$major" ] && [ "$major" -ge "$MIN_FFMPEG_MAJOR" ]; then
    ok "ffmpeg $major ($(command -v ffmpeg))"
    return 0
  fi
  if [ "$CHECK_ONLY" -eq 1 ]; then
    fail "ffmpeg ${major:-missing}: need $MIN_FFMPEG_MAJOR or newer; run scripts/setup-linux.sh"
    return 0
  fi
  command -v uv >/dev/null 2>&1 || {
    fail "uv is missing, so a recent ffmpeg was not installed"
    return 0
  }
  if ! may_link ffmpeg; then
    fail "ffmpeg ${major:-missing from PATH}: need $MIN_FFMPEG_MAJOR or newer. $LOCAL_BIN/ffmpeg is your own, so it was left alone. Update it, put $LOCAL_BIN first in PATH if it is new enough, or move it away and rerun."
    return 0
  fi
  say "Installing a static ffmpeg from the $FFMPEG_WHEEL wheel (ffmpeg ${major:-none} is installed; need $MIN_FFMPEG_MAJOR or newer)..."
  local bin
  if uv venv --quiet "$FFMPEG_VENV" &&
    uv pip install --quiet --python "$FFMPEG_VENV/bin/python" "$FFMPEG_WHEEL" &&
    bin=$("$FFMPEG_VENV/bin/python" -c 'import imageio_ffmpeg; print(imageio_ffmpeg.get_ffmpeg_exe())'); then
    mkdir -p "$LOCAL_BIN"
    ln -sf "$bin" "$LOCAL_BIN/ffmpeg"
    hash -r
    major=$(ffmpeg_major || true)
    if [ -n "$major" ] && [ "$major" -ge "$MIN_FFMPEG_MAJOR" ]; then
      ok "ffmpeg $major linked at $LOCAL_BIN/ffmpeg"
    else
      fail "ffmpeg is installed at $LOCAL_BIN/ffmpeg, but $(command -v ffmpeg || echo 'no ffmpeg') comes first in PATH. Run: export PATH=\"$LOCAL_BIN:\$PATH\""
    fi
  else
    fail "Could not install ffmpeg from $FFMPEG_WHEEL. Try: apt-get install ffmpeg (the integrity-check tests will fail on versions older than $MIN_FFMPEG_MAJOR)."
  fi
}

# --- Rust ---

install_rust() {
  heading "Rust toolchain"
  command -v rustup >/dev/null 2>&1 || {
    fail "rustup is not installed. Install it from https://rustup.rs and rerun."
    return 0
  }
  local pinned
  pinned=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' "$REPO_ROOT/rust-toolchain.toml" | head -n1)
  if grep -q "^$pinned" < <(cd "$REPO_ROOT" && rustup toolchain list 2>/dev/null); then
    ok "Rust $pinned"
    return 0
  fi
  if [ "$CHECK_ONLY" -eq 1 ]; then
    fail "Rust $pinned is not installed"
    return 0
  fi
  say "Installing Rust $pinned (from rust-toolchain.toml)..."
  if (cd "$REPO_ROOT" && rustup toolchain install); then
    ok "Rust $pinned installed"
  else
    fail "Could not install Rust $pinned. Try: cd $REPO_ROOT && rustup toolchain install"
  fi
}

# --- Cargo tools: nextest and deny ---

# cargo-nextest runs the Rust tests and cargo-deny checks dependency licenses.
# Neither has an apt package, so they build from source, which takes a few minutes.
install_cargo_tool() {
  local subcommand=$1 crate=$2
  if (cd "$REPO_ROOT" && cargo "$subcommand" --version >/dev/null 2>&1); then
    ok "$crate"
    return 0
  fi
  if [ "$CHECK_ONLY" -eq 1 ]; then
    fail "$crate is not installed"
    return 0
  fi
  say "Installing $crate (builds from source)..."
  if (cd "$REPO_ROOT" && cargo install --locked "$crate"); then
    ok "$crate installed"
  else
    fail "Could not install $crate. Try: cargo install --locked $crate"
  fi
}

install_cargo_tools() {
  heading "Cargo tools"
  command -v cargo >/dev/null 2>&1 || {
    fail "cargo is not available, so cargo-nextest and cargo-deny can't be installed"
    return 0
  }
  install_cargo_tool nextest cargo-nextest
  install_cargo_tool deny cargo-deny
}

# --- Frontend dependencies ---

install_frontend() {
  heading "Frontend dependencies"
  if [ "$CHECK_ONLY" -eq 1 ]; then
    if [ -d "$REPO_ROOT/app/node_modules" ]; then
      ok "app/node_modules exists"
    else
      fail "app/node_modules is missing; run: pnpm --dir app install --frozen-lockfile"
    fi
    return 0
  fi
  command -v pnpm >/dev/null 2>&1 || {
    fail "pnpm is missing, so frontend dependencies were not installed"
    return 0
  }
  if (cd "$REPO_ROOT" && pnpm --dir app install --frozen-lockfile); then
    ok "Frontend dependencies installed"
  else
    fail "pnpm install failed; the output above says why. Fix it and rerun."
  fi
}

# --- Git hooks ---

hook_registered() {
  local name=$1 hooks_dir
  if grep -qx "$name" < <(git -C "$REPO_ROOT" config --get-all prek.managedhook 2>/dev/null); then
    return 0
  fi
  hooks_dir=$(git -C "$REPO_ROOT" rev-parse --git-path hooks)
  case "$hooks_dir" in /*) ;; *) hooks_dir="$REPO_ROOT/$hooks_dir" ;; esac
  [ -f "$hooks_dir/$name" ] && grep -q prek "$hooks_dir/$name" 2>/dev/null
}

install_hooks() {
  heading "Git hooks"
  if hook_registered pre-commit && hook_registered commit-msg && hook_registered pre-push \
    && hook_registered post-checkout; then
    ok "pre-commit, commit-msg, pre-push, and post-checkout hooks installed"
    return 0
  fi
  if [ "$CHECK_ONLY" -eq 1 ]; then
    fail "Git hooks are not installed; run: prek install"
    return 0
  fi
  command -v prek >/dev/null 2>&1 || {
    fail "prek is missing, so Git hooks were not installed"
    return 0
  }
  if (cd "$REPO_ROOT" && prek install); then
    ok "Git hooks installed"
  else
    fail "prek install failed; run it yourself in $REPO_ROOT and read the error"
  fi
}

# --- Android build tooling (opt-in) ---

install_android() {
  [ "$WITH_ANDROID" -eq 1 ] || return 0
  heading "Android build tooling (no emulator)"
  local helper="$REPO_ROOT/scripts/android.sh" missing item
  if [ "$CHECK_ONLY" -eq 1 ]; then
    if missing=$("$helper" check --build-only); then
      ok "Android build tooling"
    elif [ -n "$missing" ]; then
      while IFS= read -r item; do
        fail "Missing: $item; run: scripts/setup-linux.sh --android"
      done <<<"$missing"
    else
      fail "Could not check the Android tooling. Try: scripts/android.sh check --build-only"
    fi
    return 0
  fi
  say "Installing the Android platform tools, NDK, and Rust target (about 3 GB)..."
  if (cd "$REPO_ROOT" && "$helper" setup --build-only); then
    ok "Android build tooling installed (just android-build builds the debug APK)"
  else
    fail "Android setup failed; the output above says why (dl.google.com must be reachable). Retry with: scripts/android.sh setup --build-only"
  fi
}

# --- Test music (opt-in) ---

install_music() {
  [ "$WITH_MUSIC" -eq 1 ] || return 0
  heading "Test music"
  if [ "$CHECK_ONLY" -eq 1 ]; then
    say "Skipped (--check)."
    return 0
  fi
  if (cd "$REPO_ROOT" && uv run --directory scripts --locked python fetch_free_music.py); then
    ok "Test music downloaded to local/free-music/"
  else
    warn "The music download failed (archive.org blocked?). Rust and frontend tests use synthetic fixtures and don't need it."
  fi
}

# --- Summary ---

summary() {
  heading "Summary"
  if [ -n "$WARN_LIST" ]; then
    printf '%sWarnings%s\n' "$BOLD" "$RESET"
    printf '%s' "$WARN_LIST" | sed 's/^/  - /'
  fi
  if [ -n "$FAIL_LIST" ]; then
    printf '%sNeeds attention%s\n' "$BOLD" "$RESET"
    printf '%s' "$FAIL_LIST" | sed 's/^/  - /'
    printf '\nFix the items above and rerun; steps that already succeeded are skipped.\n'
    return 1
  fi
  if [ "$CHECK_ONLY" -eq 1 ]; then
    printf '\n%sEverything checked is in place.%s\n' "$GREEN" "$RESET"
    return 0
  fi
  printf '\n%sYou are set up.%s\n' "$GREEN" "$RESET"
  say "  export PATH=\"$LOCAL_BIN:\$PATH\"   in each new shell, so just, prek and ffmpeg are found"
  say "  cargo test --locked --workspace        run the Rust tests"
  say "  pnpm --dir app dev                     run the UI in a browser against the mock backend"
  say "  just android-build                     build the debug APK (needs --android)"
  say "What a Linux machine can't check: engineering/platform-boundary.md"
  return 0
}

main() {
  parse_args "$@"
  say "Overtone Linux setup"
  [ "$CHECK_ONLY" -eq 0 ] || say "(--check: reporting only, nothing will be changed)"
  preflight
  install_system_packages
  install_tools
  install_go
  install_ffmpeg
  install_rust
  install_cargo_tools
  install_frontend
  install_hooks
  install_android
  install_music
  summary
}

main "$@"
