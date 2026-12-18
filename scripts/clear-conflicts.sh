#!/usr/bin/env bash
# Finds processes that would stop a `just` recipe from starting, shows each
# one, and asks what to do about it before going on.
#
# usage: scripts/clear-conflicts.sh [--port N]... [--vite DIR]... [--binary PATH]... [--offer-port]
#
# --port N       a TCP port the recipe listens on, such as Vite's 1420
# --vite DIR     a Vite project the recipe serves, such as app; Vite allows one
#                dev server per project folder, even on another port
# --binary PATH  an executable the recipe runs, such as target/debug/Overtone;
#                a copy of it that is already running would share the library
# --offer-port   for a dev server in the way, offer to run on the next free
#                port in a fixed sequence (the first --port + 2, + 4, + 6, + 8)
#                instead of stopping it, and print the port to use on stdout.
#                With --vite, each port has its own cache folder, so it also
#                deletes the folders of ports outside the sequence.
#
# Nothing is stopped without a yes. Without a terminal to ask in (CI, an
# agent), a recipe that can move takes the free port, and anything else in the
# way is listed and the script exits 1, so the recipe stops with a clear
# message instead of a confusing error further on. A process you agree to stop
# gets SIGTERM, then SIGKILL if it is still running 5 seconds later.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

ports=()
vite_dirs=()
binaries=()
offer_port=false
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
        --offer-port)
            offer_port=true
            shift
            ;;
        *)
            echo "usage: $0 [--port N]... [--vite DIR]... [--binary PATH]... [--offer-port]" >&2
            exit 2
            ;;
    esac
done

if $offer_port && ((${#ports[@]} == 0)); then
    echo "$0: --offer-port needs a --port to move" >&2
    exit 2
fi

listening() {
    lsof -nP -iTCP:"$1" -sTCP:LISTEN -t 2>/dev/null | sort -u
}

# One line per conflict: "<pid> <why>". A dev server in the way can be avoided
# by moving to another port; a running copy of the app can't, because it would
# still share the library.
movable=()
fixed=()

if ((${#ports[@]})); then
    if command -v lsof >/dev/null; then
        for port in "${ports[@]}"; do
            while read -r pid; do
                [[ -n "$pid" ]] && movable+=("$pid is listening on port $port")
            done < <(listening "$port")
        done
    else
        echo "note: lsof isn't installed, so ports ${ports[*]} weren't checked." >&2
    fi
fi

# Vite records each running dev server in a lock file under its cache folder.
# A lock can outlive its server, and the PID may then belong to something
# else, so check the command.
for dir in ${vite_dirs[@]+"${vite_dirs[@]}"}; do
    for lock in "$dir"/node_modules/.vite/lock/*.json; do
        [[ -f "$lock" ]] && grep -q '"command": "dev"' "$lock" || continue
        pid="$(sed -n 's/^ *"pid": \([0-9][0-9]*\).*/\1/p' "$lock")"
        [[ -n "$pid" ]] || continue
        [[ "$(ps -o command= -p "$pid" 2>/dev/null)" == *vite* ]] &&
            movable+=("$pid is another Vite dev server for $dir/")
    done
done

for binary in ${binaries[@]+"${binaries[@]}"}; do
    while read -r pid command; do
        # The executable itself, not a shell or editor that mentions its path.
        [[ "$command" == "$binary" || "$command" == "$binary "* ]] &&
            fixed+=("$pid is ${binary#"$(pwd)/"}, already running")
    done < <(ps -axo pid=,command= 2>/dev/null)
done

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
    echo "  $pid didn't stop within 5 seconds; forcing it." >&2
    kill -KILL "$pid" 2>/dev/null || true
}

# Shows each live conflict once and leaves its PID in `shown`.
seen=" "
show() {
    local conflict pid
    shown=()
    for conflict in "$@"; do
        pid="${conflict%% *}"
        [[ "$seen" == *" $pid "* ]] && continue
        seen+="$pid "
        # It may have exited since it was found.
        kill -0 "$pid" 2>/dev/null || continue
        echo "Process ${conflict} (PID, running time, command):" >&2
        describe "$pid" >&2
        shown+=("$pid")
    done
}

ask() {
    local answer
    read -r -p "$1" answer
    printf '%s' "$answer"
}

# The ports to try instead, in order. A short fixed list means the same
# situation always picks the same port, and at most this many extra caches.
fallback_ports() {
    echo $(($1 + 2)) $(($1 + 4)) $(($1 + 6)) $(($1 + 8))
}

# The first fallback port that is free with the one after it, which Vite uses
# for hot reload when serving a phone.
free_port() {
    local port
    for port in $(fallback_ports "$1"); do
        [[ -z "$(listening "$port")" && -z "$(listening $((port + 1)))" ]] && {
            echo "$port"
            return 0
        }
    done
    return 1
}

# app/vite.config.ts gives a server on a fallback port its own cache folder,
# node_modules/.vite-port-<port>. Delete any for a port outside the sequence,
# such as one set by hand, unless a server is still using it.
prune_caches() {
    local dir="$1" cache port lock pid in_use
    for cache in "$dir"/node_modules/.vite-port-*; do
        [[ -d "$cache" ]] || continue
        port="${cache##*-}"
        [[ " $(fallback_ports "${ports[0]}") " == *" $port "* ]] && continue
        in_use=false
        for lock in "$cache"/lock/*.json; do
            [[ -f "$lock" ]] || continue
            pid="$(sed -n 's/^ *"pid": \([0-9][0-9]*\).*/\1/p' "$lock")"
            [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null && in_use=true
        done
        $in_use || rm -rf "$cache"
    done
}

# A running copy of the app: stop it or stop here.
if ((${#fixed[@]})); then
    show "${fixed[@]}"
    for pid in ${shown[@]+"${shown[@]}"}; do
        if [[ ! -t 0 ]]; then
            echo "Stop it, then run the command again." >&2
            exit 1
        fi
        case "$(ask "Stop $pid and continue? [y/N] ")" in
            [yY] | [yY][eE][sS])
                stop "$pid"
                echo "Stopped $pid." >&2
                ;;
            *)
                echo "Left it running. Stop it yourself, then run the command again." >&2
                exit 1
                ;;
        esac
    done
fi

port="${ports[0]:-}"
if $offer_port; then
    for dir in ${vite_dirs[@]+"${vite_dirs[@]}"}; do prune_caches "$dir"; done
fi
((${#movable[@]})) && show "${movable[@]}"
if ((${#movable[@]} == 0)) || ((${#shown[@]} == 0)); then
    $offer_port && echo "$port"
    exit 0
fi

if $offer_port; then
    if ! free="$(free_port "$port")"; then
        echo "Ports $(fallback_ports "$port") are taken too, so it can't move instead." >&2
        offer_port=false
    elif [[ ! -t 0 ]]; then
        echo "Leaving it running and using port $free instead." >&2
        echo "$free"
        exit 0
    fi
fi

if [[ ! -t 0 ]]; then
    echo "Stop it, then run the command again." >&2
    exit 1
fi

if $offer_port; then
    case "$(ask "Use port $free instead [U], stop it [s], or quit [q]? ")" in
        "" | [uU]*)
            echo "Using port $free." >&2
            echo "$free"
            exit 0
            ;;
        [sS]*) ;;
        *)
            echo "Left it running." >&2
            exit 1
            ;;
    esac
else
    case "$(ask "Stop it and continue? [y/N] ")" in
        [yY] | [yY][eE][sS]) ;;
        *)
            echo "Left it running. Stop it yourself, then run the command again." >&2
            exit 1
            ;;
    esac
fi

for pid in "${shown[@]}"; do
    stop "$pid"
    echo "Stopped $pid." >&2
done
$offer_port && echo "$port"
exit 0
