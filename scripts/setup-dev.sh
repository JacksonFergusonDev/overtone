#!/usr/bin/env bash
# Set up a fresh checkout for development on macOS with Homebrew.
# On Linux, such as an agent container, use scripts/setup-linux.sh instead.
#
#   just setup                     # the usual way
#   scripts/setup-dev.sh [options] # works before `just` is installed
#
# It installs what is missing through Homebrew, installs the pinned Rust
# toolchain and the locked frontend dependencies, enables the Git hooks, and
# downloads a small set of free test music into local/ when local/ has none.
# Every step is safe to repeat: it only adds things and never replaces or
# deletes anything you already have. It never uses sudo, never edits your shell
# configuration, and never touches ~/Music or any DJ software data.
#
# Options:
#   --check            Report what is missing and change nothing.
#   --skip-music       Don't download test music.
#   --music-count N    Tracks to download when local/ has no music (default 40).
#   --skip-optional    Don't install optional tools (Spek).
#   --android          Also install the Android SDK, NDK, and emulator through
#                      scripts/android.sh (several GB, so it is opt-in).
#   -h, --help         Show this help.
#
# Written for the bash 3.2 that ships with macOS: no associative arrays, no
# ${var,,}, and no empty-array expansion under `set -u`.

set -euo pipefail

REPO_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)

# Formulas the build, the hooks, and the tests need. cmake and nasm build the
# ffmpeg the app bundles (scripts/build-ffmpeg.sh); the ffmpeg formula is what
# the CLI and the tests use until then. cargo-nextest runs the Rust tests and
# cargo-deny checks dependency licenses and advisories.
REQUIRED_FORMULAE="rustup just pnpm uv prek ffmpeg cmake nasm pkgconf cargo-nextest cargo-deny"
# Spek is for comparing spectrograms by eye (engineering/manual-verification.md).
OPTIONAL_PACKAGES="spek"

CHECK_ONLY=0
SKIP_MUSIC=0
SKIP_OPTIONAL=0
WITH_ANDROID=0
MUSIC_COUNT=40

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  BOLD=$'\033[1m' RED=$'\033[31m' GREEN=$'\033[32m' YELLOW=$'\033[33m' BLUE=$'\033[1;34m' RESET=$'\033[0m'
else
  BOLD="" RED="" GREEN="" YELLOW="" BLUE="" RESET=""
fi

# Newline-separated summaries, shown at the end.
OK_LIST=""
WARN_LIST=""
FAIL_LIST=""
ORIGINAL_PATH_HAS_CARGO=1

say() { printf '%s\n' "$*"; }
heading() { printf '\n%s=== %s ===%s\n' "$BLUE" "$*" "$RESET"; }
ok() { printf '%s✓%s %s\n' "$GREEN" "$RESET" "$*"; OK_LIST="${OK_LIST}${*}"$'\n'; }
warn() { printf '%s!%s %s\n' "$YELLOW" "$RESET" "$*"; WARN_LIST="${WARN_LIST}${*}"$'\n'; }
fail() { printf '%s✗%s %s\n' "$RED" "$RESET" "$*"; FAIL_LIST="${FAIL_LIST}${*}"$'\n'; }

# Stop right away: nothing after this can work.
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
      --skip-music) SKIP_MUSIC=1 ;;
      --skip-optional) SKIP_OPTIONAL=1 ;;
      --android) WITH_ANDROID=1 ;;
      --music-count)
        [ $# -ge 2 ] || die "--music-count needs a number"
        MUSIC_COUNT=$2
        shift
        ;;
      -h | --help)
        usage
        exit 0
        ;;
      *) die "unknown option: $1" "Run with --help for the options." ;;
    esac
    shift
  done
  case "$MUSIC_COUNT" in
    '' | *[!0-9]*) die "--music-count must be a whole number, got '$MUSIC_COUNT'" ;;
  esac
}

# --- Preflight: stop early when something this script won't install is missing ---

preflight() {
  heading "Checking your Mac"
  [ "$(uname -s)" = "Darwin" ] || die "This script supports macOS only (found $(uname -s))." \
    "On Linux, run scripts/setup-linux.sh (just setup-linux) instead; see engineering/platform-boundary.md."
  if [ "$(uname -m)" != "arm64" ]; then
    warn "This is an Intel Mac. Overtone targets Apple Silicon, so builds and performance may differ."
  fi
  ok "macOS $(sw_vers -productVersion)"

  if ! command -v brew >/dev/null 2>&1; then
    local candidate
    for candidate in /opt/homebrew/bin/brew /usr/local/bin/brew; do
      if [ -x "$candidate" ]; then
        eval "$("$candidate" shellenv)"
        break
      fi
    done
  fi
  command -v brew >/dev/null 2>&1 || die "Homebrew is not installed." \
    "Install it from https://brew.sh (it asks for your password, so this script doesn't do it), then rerun."
  ok "Homebrew $(brew --version | head -n1 | sed 's/Homebrew //')"

  xcode-select -p >/dev/null 2>&1 || die "The Xcode Command Line Tools are not installed." \
    "Run: xcode-select --install   Then rerun this script when it finishes."
  command -v git >/dev/null 2>&1 || die "git is not available." "Run: xcode-select --install"
  ok "Xcode Command Line Tools"

  if [ -d /Applications/Xcode.app ]; then
    ok "Xcode (needed for the Swift helper that reads Apple's Music Understanding)"
  else
    warn "Full Xcode is not installed. The app still builds, but without Music Understanding; install Xcode 27 or later to get it."
  fi
}

# --- Homebrew packages ---

installed() { brew list "$1" >/dev/null 2>&1; }

install_packages() {
  heading "Homebrew packages"
  local wanted="$REQUIRED_FORMULAE" optional="" pkg missing=""
  # Node comes from Homebrew only when nothing else (nvm, Volta, fnm) provides it.
  if ! command -v node >/dev/null 2>&1; then
    wanted="$wanted node"
  fi
  [ "$SKIP_OPTIONAL" -eq 1 ] || optional="$OPTIONAL_PACKAGES"

  for pkg in $wanted $optional; do
    if installed "$pkg"; then
      ok "$pkg"
    else
      missing="$missing $pkg"
    fi
  done
  [ -n "$missing" ] || return 0

  if [ "$CHECK_ONLY" -eq 1 ]; then
    for pkg in $missing; do
      case " $optional " in
        *" $pkg "*) warn "$pkg is not installed (optional)" ;;
        *) fail "$pkg is not installed" ;;
      esac
    done
    return 0
  fi

  for pkg in $missing; do
    say "Installing $pkg..."
    if brew install "$pkg"; then
      ok "$pkg installed"
    else
      case " $optional " in
        *" $pkg "*) warn "Could not install optional $pkg. Try: brew install $pkg" ;;
        *) fail "Could not install $pkg. Try: brew install $pkg (then rerun)" ;;
      esac
    fi
  done
}

# Make this script use Homebrew's tools first, as the justfile already does for
# rustup, without touching the user's shell configuration.
setup_path() {
  command -v cargo >/dev/null 2>&1 || ORIGINAL_PATH_HAS_CARGO=0
  local prefix shadow
  prefix=$(brew --prefix)
  if command -v pnpm >/dev/null 2>&1; then
    shadow=$(command -v pnpm)
    case "$shadow" in
      "$prefix"/*) ;;
      *)
        warn "Your shell runs pnpm from $shadow, not Homebrew's. This repo pins a pnpm version that older copies can't switch to. Put Homebrew first in ~/.zshrc: export PATH=\"$prefix/bin:\$PATH\""
        ;;
    esac
  fi
  PATH="$prefix/bin:$prefix/opt/rustup/bin:$PATH"
  export PATH
}

# --- Rust ---

pinned_rust() { sed -n 's/^channel *= *"\(.*\)"/\1/p' "$REPO_ROOT/rust-toolchain.toml" | head -n1; }

install_rust() {
  heading "Rust toolchain"
  command -v rustup >/dev/null 2>&1 || {
    fail "rustup is not available, so the Rust toolchain can't be installed"
    return 0
  }
  local pinned
  pinned=$(pinned_rust)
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

# --- Frontend dependencies ---

install_frontend() {
  heading "Frontend dependencies"
  if [ "$CHECK_ONLY" -eq 1 ]; then
    if [ -d "$REPO_ROOT/app/node_modules" ]; then
      ok "app/node_modules exists"
    else
      fail "app/node_modules is missing; run: just sync"
    fi
    return 0
  fi
  if ! command -v just >/dev/null 2>&1 || ! command -v pnpm >/dev/null 2>&1; then
    fail "just or pnpm is missing, so frontend dependencies were not installed"
    return 0
  fi
  local log rc=0
  log=$(mktemp -t overtone-setup)
  (cd "$REPO_ROOT" && just sync 2>&1 | tee "$log") || rc=$?
  if [ "$rc" -eq 0 ]; then
    ok "Frontend dependencies installed (pnpm $(pnpm --dir "$REPO_ROOT/app" --version 2>/dev/null || echo '?'))"
    if grep -q "Unsupported engine" "$log"; then
      warn "Your Node $(node --version) is older than some frontend packages want (see the warnings above). Tests may misbehave; update Node, for example with: volta install node@24, or brew upgrade node"
    fi
  else
    if grep -q "Failed to switch pnpm" "$log"; then
      fail "pnpm could not switch to the version this repo pins. Remove the broken copy (rm -rf ~/Library/pnpm/.tools/pnpm) and make sure Homebrew's pnpm comes first in PATH, then rerun."
    else
      fail "just sync failed; the output above says why. Fix it and rerun."
    fi
  fi
  rm -f "$log"
}

# --- Git hooks ---

# prek registers hooks in Git's own config (newer versions) or writes files into
# the hooks folder (older ones); accept either.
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
  # prek install leaves an existing hook of another tool in place as <name>.legacy.
  if (cd "$REPO_ROOT" && prek install); then
    ok "Git hooks installed"
  else
    fail "prek install failed; run it yourself in $REPO_ROOT and read the error"
  fi
}

# --- Worktree build folders ---

worktree_targets() {
  heading "Worktree build folders"
  local wt_url="https://raw.githubusercontent.com/JacksonFergusonDev/ci-cd-release-infrastructure/f343ede6fbd788dc56732d08c01428561d82d012/scripts/worktree_target.py"
  if [ "$CHECK_ONLY" -eq 1 ]; then
    say "Build folders in .claude/worktrees/:"
    (cd "$REPO_ROOT" && uv run --no-project "$wt_url" --status --extra-target target/android:debug,aarch64-linux-android/debug) || warn "worktree_target.py --status failed"
  elif (cd "$REPO_ROOT" && prek run --all-files --hook-stage pre-push worktree-target); then
    ok "Each worktree has its own target/, filled from compiled crates in this clone"
  else
    warn "worktree-target hook failed; worktrees will compile every crate themselves"
  fi
}

# --- Test music ---

local_has_music() {
  [ -d "$REPO_ROOT/local" ] || return 1
  [ -n "$(find "$REPO_ROOT/local" -type f \( -iname '*.flac' -o -iname '*.mp3' -o -iname '*.wav' \
    -o -iname '*.aif' -o -iname '*.aiff' -o -iname '*.m4a' \) -print -quit 2>/dev/null)" ]
}

install_music() {
  heading "Test music"
  if [ "$SKIP_MUSIC" -eq 1 ]; then
    say "Skipped (--skip-music)."
    return 0
  fi
  if local_has_music; then
    ok "local/ already has music; nothing to download"
    return 0
  fi
  if [ "$CHECK_ONLY" -eq 1 ]; then
    warn "local/ has no music; setup would download $MUSIC_COUNT free tracks"
    return 0
  fi
  command -v uv >/dev/null 2>&1 || {
    warn "uv is missing, so test music was not downloaded"
    return 0
  }
  say "local/ has no music. Downloading $MUSIC_COUNT free, openly licensed tracks from the Internet Archive..."
  if (cd "$REPO_ROOT" && uv run --directory scripts --locked python fetch_free_music.py --count "$MUSIC_COUNT"); then
    ok "Test music downloaded to local/free-music/"
  else
    warn "The music download failed (network?). Setup is otherwise done; retry with: uv run --directory scripts --locked python fetch_free_music.py"
  fi
}

# --- Android (opt-in) ---

install_android() {
  [ "$WITH_ANDROID" -eq 1 ] || return 0
  heading "Android tooling"
  local helper="$REPO_ROOT/scripts/android.sh"
  if [ "$CHECK_ONLY" -eq 1 ]; then
    local missing item
    if missing=$("$helper" check); then
      ok "Android tooling"
    elif [ -n "$missing" ]; then
      while IFS= read -r item; do
        fail "Missing: $item; run: just setup --android"
      done <<<"$missing"
    else
      fail "Could not check the Android tooling. Try: scripts/android.sh check"
    fi
    return 0
  fi
  say "Installing the Android SDK, NDK, emulator image, and Rust target (several GB; this takes a while)..."
  if (cd "$REPO_ROOT" && "$helper" setup); then
    ok "Android tooling installed (just android-preview runs the app in the emulator)"
  else
    fail "Android setup failed; the output above says why. Retry with: just android-setup"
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
  say "  just dev      run the desktop app with hot reload"
  say "  just          list every recipe"
  if [ "$WITH_ANDROID" -eq 1 ]; then
    say "  just android-preview   run the app in the Android emulator"
  else
    say "  Android: rerun with --android (just setup --android) to add the Android tooling"
  fi
  if [ "$ORIGINAL_PATH_HAS_CARGO" -eq 0 ]; then
    printf '\nTo run cargo directly in your shell, add Homebrew'"'"'s keg-only rustup to PATH in ~/.zshrc:\n'
    say "  export PATH=\"$(brew --prefix rustup)/bin:\$PATH\""
    say "(just recipes already do this for themselves.)"
  fi
  return 0
}

main() {
  parse_args "$@"
  say "Overtone contributor setup"
  [ "$CHECK_ONLY" -eq 0 ] || say "(--check: reporting only, nothing will be changed)"
  preflight
  install_packages
  setup_path
  install_rust
  install_frontend
  install_hooks
  worktree_targets
  install_music
  install_android
  summary
}

main "$@"
