set shell := ["bash", "-euc", "-o", "pipefail"]
set windows-shell := ["bash", "-euc", "-o", "pipefail"]
set quiet

# Homebrew installs rustup as keg-only. Use the system PATH elsewhere.
export PATH := if os() == "macos" { "/opt/homebrew/opt/rustup/bin:" + env_var("PATH") } else { env_var("PATH") }

# Heavy commands take turns with the ones in other worktrees.
infra := "https://raw.githubusercontent.com/JacksonFergusonDev/ci-cd-release-infrastructure/f343ede6fbd788dc56732d08c01428561d82d012"
in_turn := "uv run --no-project " + infra + "/scripts/one_at_a_time.py"
script_tools := "uv run --directory scripts --locked"
tauri_release := infra + "/scripts/tauri_release.py"

# --- ANSI Colors ---

blue := '\033[1;34m'
green := '\033[1;32m'
nc := '\033[0m'

# Show available commands
default:
    just --list

# Set up a fresh checkout on an Apple Silicon Mac: Homebrew tools, Rust, frontend deps, Git hooks, test music (--check, --android, --help)
setup *args:
    scripts/setup-dev.sh {{ args }}

# Set up a fresh checkout on Linux, such as an agent container: apt libraries, tools, ffmpeg 9, Git hooks (--check, --android, --music, --help)
setup-linux *args:
    scripts/setup-linux.sh {{ args }}

# Install locked frontend dependencies
sync:
    printf "\n{{ blue }}=== Installing Dependencies ==={{ nc }}\n"
    pnpm --dir app install --frozen-lockfile

# Format Rust and frontend code
format: sync
    printf "\n{{ blue }}=== Formatting Code ==={{ nc }}\n"
    cargo fmt --all
    pnpm --dir app format
    {{ script_tools }} ruff format .

# Check formatting without editing files
fmt-check: sync
    cargo fmt --all --check
    pnpm --dir app format:check
    {{ script_tools }} ruff format --check .

# Run Rust and frontend linters
lint: build-cache sync
    printf "\n{{ blue }}=== Running Linters ==={{ nc }}\n"
    {{ in_turn }} cargo clippy --locked --workspace --all-targets -- -D warnings
    pnpm --dir app lint
    {{ script_tools }} ruff check .
    uv run --project scripts --locked shellcheck $(git ls-files '*.sh')

# Check TypeScript and Python types
typecheck: sync
    printf "\n{{ blue }}=== Running Type Checks ==={{ nc }}\n"
    pnpm --dir app typecheck
    {{ script_tools }} --exact mypy

# Run Rust workspace and frontend tests
test: build-cache sync
    printf "\n{{ blue }}=== Running Tests ==={{ nc }}\n"
    {{ in_turn }} cargo nextest run --locked --workspace
    {{ in_turn }} cargo test --locked --workspace --doc
    {{ in_turn }} pnpm --dir app test
    {{ script_tools }} pytest -q

# Move the notes in changelog.d/ into CHANGELOG.md and push that to main (--dry-run prints all unreleased notes)
gather-notes *flags:
    {{ script_tools }} python changelog_notes.py {{ if flags == "--dry-run" { "gather --dry-run" } else { "land " + flags } }}

# Release VERSION (e.g. 0.1.0 or minor/patch): check main is clean and current, gather changelog notes, bump, commit, tag and push (--dry-run, --no-push)
release version *flags:
    #!/usr/bin/env bash
    set -euo pipefail
    dry_run=false no_push=false
    for flag in {{ flags }}; do
        case "$flag" in
            --dry-run) dry_run=true ;;
            --no-push) no_push=true ;;
            # The release script takes short forms, which this would miss.
            --d* | --no*) echo "error: spell out --dry-run or --no-push, not $flag" >&2; exit 2 ;;
        esac
    done
    # The release script needs the notes in CHANGELOG.md on main. Check that a
    # release can go ahead with them before pushing anything
    # (engineering/decisions/changelog-notes.md).
    preview="$(mktemp -d)"
    trap 'rm -rf "$preview"' EXIT
    {{ script_tools }} python changelog_notes.py gather --output "$preview/CHANGELOG.md"
    uv run {{ tauri_release }} --changelog "$preview/CHANGELOG.md" release --name Overtone {{ version }} {{ flags }} --dry-run
    if $dry_run; then
        printf '\nRelease notes:\n\n'
        uv run {{ tauri_release }} --changelog "$preview/CHANGELOG.md" notes Unreleased
        exit
    fi
    if $no_push; then {{ script_tools }} python changelog_notes.py check --none-left; fi
    {{ script_tools }} python changelog_notes.py land
    uv run {{ tauri_release }} release --name Overtone {{ version }} {{ flags }}

# Run the benchmarks on a quiet machine (-- --save-baseline NAME, then -- --baseline NAME to compare)
bench *args:
    cargo bench --locked -p overtone-audio --bench hot_paths {{ args }}

# Check dependency licenses, RustSec advisories, and sources (deny.toml); the advisory database needs the network
deny:
    printf "\n{{ blue }}=== Checking Dependencies ==={{ nc }}\n"
    uv run --directory scripts --locked python check_dependencies.py

# Run the local CI suite on demand
ci: fmt-check lint typecheck deny test
    printf "\n{{ green }}✔ Local CI pipeline completed successfully.{{ nc }}\n"

alias fmt := format
alias check := ci

# Run a heavy command after waiting for the ones in other worktrees, e.g. `just in-turn cargo nextest run --locked --workspace`
in-turn +command:
    {{ in_turn }} {{ command }}

# --all-files keeps prek from stashing unstaged edits while the hook runs.
# Copy compiled third-party crates into an empty target/ (after `cargo clean`), and prune old builds
[private]
build-cache:
    prek run --all-files --hook-stage pre-push worktree-target

# Build the Swift helper for Apple's on-device frameworks (macOS only)
apple-helper:
    scripts/build-apple-helper.sh

# What a packaged app carries: its own ffmpeg, licenses, and models.
bundle_config := if os() == "linux" { "src-tauri/tauri.linux-bundle.conf.json" } else { "src-tauri/tauri.sidecars.conf.json" }

# Build the audio-only ffmpeg the app bundles, from pinned sources (--force to rebuild; on a Mac, --arch x86_64 for Intel)
ffmpeg *args:
    scripts/build-ffmpeg.sh {{ args }}

# Test the Swift helper's packages
apple-helper-test:
    swift test --package-path native/apple-helper --scratch-path target/apple-helper

# Run the desktop app with hot reload (offers another port if a dev server is in the way)
dev: build-cache sync apple-helper
    port="$(scripts/clear_conflicts.py --port 1420 --vite app --binary target/debug/Overtone --offer-port)" && \
        OVERTONE_DEV_PORT="$port" pnpm --dir app tauri dev --config "{\"build\":{\"devUrl\":\"http://localhost:$port\"}}"

# Build and run the app as a release behaves, without hot reload
dev-optimized: build-cache sync apple-helper ffmpeg
    {{ if os() == "linux" { "scripts/fetch-beat-model.sh" } else { "true" } }}
    pnpm --dir app tauri build --no-bundle --config {{ bundle_config }}
    scripts/clear_conflicts.py --binary target/release/Overtone
    target/release/Overtone

# Build the app: a .app on macOS, a .deb and an AppImage on Linux (target/release/bundle/)
build: build-cache sync apple-helper ffmpeg
    {{ if os() == "linux" { "scripts/fetch-beat-model.sh" } else { "true" } }}
    pnpm --dir app tauri build --bundles {{ if os() == "linux" { "deb,appimage" } else { "app" } }} --config {{ bundle_config }}

# One-time setup: install Android SDK/NDK and create an arm64 Pixel emulator AVD (--build-only skips the emulator, for Linux containers)
android-setup *args:
    scripts/android.sh setup {{ args }}

# Preview the Android app in the local emulator with hot reload (offers to stop a dev server already in the way)
android-emu: build-cache sync
    scripts/clear_conflicts.py --port 1420 --port 1421
    scripts/android.sh emu

alias android-preview := android-emu

# Run the Android app on a connected phone with hot reload (offers to stop a dev server already in the way)
android-dev: build-cache sync
    scripts/clear_conflicts.py --port 1420 --port 1421
    scripts/android.sh dev

# Lint the Android Rust crates with clippy (-D warnings)
android-lint: build-cache
    scripts/android.sh lint

# Build a local aarch64 debug APK
android-build: build-cache sync
    scripts/android.sh build

# Copy a test music folder (default: local/music, or the free test music) into /sdcard/Music on the emulator or phone in use
android-push-music dir="":
    scripts/android.sh push-music "{{ dir }}"
