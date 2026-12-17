#!/usr/bin/env bash
# Make every worktree of this clone build into the main checkout's target/.
#
#   scripts/shared-cargo-target.sh          # set it up (silent, safe to repeat)
#   scripts/shared-cargo-target.sh --check  # exit 1 if it isn't set up
#
# Cargo reads .cargo/config.toml from the folder it runs in and every folder
# above it, and resolves a relative target-dir from the folder holding .cargo/.
# Worktrees made by Claude Code live in <main checkout>/.claude/worktrees/, so
# an untracked <main checkout>/.claude/.cargo/config.toml with
# target-dir = "../target" points them all at <main checkout>/target, the same
# folder the main checkout already uses. The file can't be committed: each
# worktree would get its own copy, and "../target" would resolve inside it.
# Cargo locks the folder during a build, so concurrent builds wait, never mix.
#
# The Claude Code SessionStart hook (.claude/settings.json), the post-checkout
# Git hook (.pre-commit-config.yaml), and scripts/setup-dev.sh run this.
# Worktrees outside the main checkout keep their own target/.

set -euo pipefail

common_dir=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || exit 0
# A bare repository or a submodule has no main checkout to share.
[ "$(basename "$common_dir")" = ".git" ] || exit 0
main_checkout=$(dirname "$common_dir")

config="$main_checkout/.claude/.cargo/config.toml"
exclude="$common_dir/info/exclude"
pattern="/.claude/.cargo/"

if [ "${1:-}" = "--check" ]; then
  [ -f "$config" ] && grep -qx "$pattern" "$exclude" 2>/dev/null
  exit
fi

if [ ! -f "$config" ]; then
  mkdir -p "$(dirname "$config")"
  cat >"$config" <<'EOF'
# Written by scripts/shared-cargo-target.sh. Not committed (see .git/info/exclude).
# Worktrees under .claude/worktrees/ build into the main checkout's target/.
[build]
target-dir = "../target"
EOF
fi

if ! grep -qx "$pattern" "$exclude" 2>/dev/null; then
  mkdir -p "$(dirname "$exclude")"
  printf '%s\n' "$pattern" >>"$exclude"
fi
