#!/usr/bin/env bash
# Finds processes that would stop a `just` recipe from starting, shows each
# one, and asks whether to stop it before going on.
#
# usage: scripts/clear-conflicts.sh [--port N]... [--vite DIR]... [--binary PATH]...
#
# --port N       a TCP port the recipe listens on, such as Vite's 1420
# --vite DIR     a Vite project the recipe serves, such as app; Vite allows one
#                dev server per project, even on another port
# --binary PATH  an executable the recipe runs, such as target/debug/Overtone;
#                a copy of it that is already running would share the library
#
# Nothing is stopped without a yes. Without a terminal to ask in (CI, an
# agent), it lists what is in the way and exits 1, so the recipe stops with a
# clear message instead of a confusing error further on. A process you agree
# to stop gets SIGTERM, then SIGKILL if it is still running 5 seconds later.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

ports=()
vite_dirs=()
binaries=()
while (($#)); do
    case "$1" in
        --port)
            ports+=("$2")
            shift 2
            ;;
        --vite)
            vite_dirs+=("$2")
            shift 2
            ;;
        --binary)
            if [[ "$2" == /* ]]; then binaries+=("$2"); else binaries+=("$(pwd)/$2"); fi
            shift 2
            ;;
        *)
            echo "usage: $0 [--port N]... [--vite DIR]... [--binary PATH]..." >&2
            exit 2
            ;;
    esac
done

# One line per conflict: "<pid> <why>".
conflicts=()

if ((${#ports[@]})); then
    if command -v lsof >/dev/null; then
        for port in "${ports[@]}"; do
            while read -r pid; do
                [[ -n "$pid" ]] && conflicts+=("$pid is listening on port $port")
            done < <(lsof -nP -iTCP:"$port" -sTCP:LISTEN -t 2>/dev/null | sort -u)
        done
    else
        echo "note: lsof isn't installed, so ports ${ports[*]} weren't checked." >&2
    fi
fi

# Vite records each running dev server in a lock file. A lock can outlive its
# server, and the PID may then belong to something else, so check the command.
for dir in ${vite_dirs[@]+"${vite_dirs[@]}"}; do
    for lock in "$dir"/node_modules/.vite/lock/*.json; do
        [[ -f "$lock" ]] && grep -q '"command": "dev"' "$lock" || continue
        pid="$(sed -n 's/^ *"pid": \([0-9][0-9]*\).*/\1/p' "$lock")"
        [[ -n "$pid" ]] || continue
        [[ "$(ps -o command= -p "$pid" 2>/dev/null)" == *vite* ]] &&
            conflicts+=("$pid is another Vite dev server for $dir/")
    done
done

for binary in ${binaries[@]+"${binaries[@]}"}; do
    while read -r pid command; do
        # The executable itself, not a shell or editor that mentions its path.
        [[ "$command" == "$binary" || "$command" == "$binary "* ]] &&
            conflicts+=("$pid is ${binary#"$(pwd)/"}, already running")
    done < <(ps -axo pid=,command= 2>/dev/null)
done

((${#conflicts[@]})) || exit 0

describe() {
    local pid="$1" cwd
    ps -o pid=,etime=,command= -p "$pid" 2>/dev/null | sed 's/^ */    /' | cut -c1-160
    cwd="$(lsof -a -p "$pid" -d cwd -Fn 2>/dev/null | sed -n 's/^n//p')"
    [[ -n "$cwd" ]] && echo "    started in $cwd"
}

stop() {
    local pid="$1"
    kill -TERM "$pid" 2>/dev/null || return 0
    for _ in {1..50}; do
        kill -0 "$pid" 2>/dev/null || return 0
        sleep 0.1
    done
    echo "  $pid didn't stop within 5 seconds; forcing it."
    kill -KILL "$pid" 2>/dev/null || true
}

seen=" "
for conflict in "${conflicts[@]}"; do
    pid="${conflict%% *}"
    [[ "$seen" == *" $pid "* ]] && continue
    seen+="$pid "
    # It may have exited since it was found.
    kill -0 "$pid" 2>/dev/null || continue

    echo "Process ${conflict} (PID, running time, command):" >&2
    describe "$pid" >&2
    if [[ ! -t 0 ]]; then
        echo "Stop it, then run the command again." >&2
        exit 1
    fi
    read -r -p "Stop it and continue? [y/N] " answer
    case "$answer" in
        [yY] | [yY][eE][sS])
            stop "$pid"
            echo "Stopped $pid."
            ;;
        *)
            echo "Left it running. Stop it yourself, then run the command again." >&2
            exit 1
            ;;
    esac
done
