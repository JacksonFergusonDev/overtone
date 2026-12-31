# shellcheck shell=bash
# What setup-dev.sh and setup-linux.sh share: messages, the pinned Rust
# toolchain, the Git hooks, and the summary. Source it, don't run it. Set
# REPO_ROOT before sourcing it and CHECK_ONLY before calling the functions.
#
# Written for the bash 3.2 that ships with macOS (see setup-dev.sh).

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  BOLD=$'\033[1m' RED=$'\033[31m' GREEN=$'\033[32m' YELLOW=$'\033[33m' BLUE=$'\033[1;34m' RESET=$'\033[0m'
else
  BOLD="" RED="" GREEN="" YELLOW="" BLUE="" RESET=""
fi

# Newline-separated summaries, shown at the end.
WARN_LIST=""
FAIL_LIST=""

say() { printf '%s\n' "$*"; }
heading() { printf '\n%s=== %s ===%s\n' "$BLUE" "$*" "$RESET"; }
ok() { printf '%s✓%s %s\n' "$GREEN" "$RESET" "$*"; }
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

# Print the comment at the top of the script that was run.
usage() { sed -n '2,/^$/p' "$0" | sed 's/^# \{0,1\}//'; }

# --- Rust ---

pinned_rust() { sed -n 's/^channel *= *"\(.*\)"/\1/p' "$REPO_ROOT/rust-toolchain.toml" | head -n1; }

# $1 says what to do when rustup is missing.
install_rust() {
  heading "Rust toolchain"
  command -v rustup >/dev/null 2>&1 || {
    fail "$1"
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

# --- Summary ---

# Fails when something needs attention.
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
}
