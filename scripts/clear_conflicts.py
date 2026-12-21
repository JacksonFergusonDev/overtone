#!/usr/bin/env python3
"""Find processes that would stop a `just` recipe from starting, and clear them.

usage: scripts/clear_conflicts.py [--port N]... [--vite DIR]... [--binary PATH]... [--offer-port]

--port N       a TCP port the recipe listens on, such as Vite's 1420
--vite DIR     a Vite project the recipe serves, such as app; Vite allows one
               dev server per project folder, even on another port
--binary PATH  an executable the recipe runs, such as target/debug/Overtone;
               a copy of it that is already running would share the library
--offer-port   for a dev server in the way, offer to run on the next free
               port in a fixed sequence (the first --port + 2, + 4, + 6, + 8)
               instead of stopping it, and print the port to use on stdout.
               With --vite, each port has its own cache folder, so it also
               deletes the folders of ports outside the sequence.

Each process found is shown, and nothing is stopped without a yes. Without a
terminal to ask in (CI, an agent), a recipe that can move takes the free port,
and anything else in the way is listed and the script exits 1, so the recipe
stops with a clear message instead of a confusing error further on. A process
you agree to stop gets SIGTERM, then SIGKILL if it is still running 5 seconds
later.

It runs with the system python3, so it sticks to what Python 3.9 supports.
"""

from __future__ import annotations

import argparse
import contextlib
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from collections.abc import Sequence
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
STOP_GRACE_SECONDS = 5.0

# A process in the way: its PID and why it is in the way.
Conflict = tuple[int, str]


def say(message: str) -> None:
    """Everything but the chosen port goes to stderr."""
    print(message, file=sys.stderr, flush=True)


def output(*command: str) -> str:
    """The command's stdout, or nothing if it isn't installed."""
    try:
        return subprocess.run(
            command, capture_output=True, text=True, errors="replace", check=False
        ).stdout
    except FileNotFoundError:
        return ""


def listening(port: int) -> list[int]:
    found = output("lsof", "-nP", f"-iTCP:{port}", "-sTCP:LISTEN", "-t")
    return sorted({int(pid) for pid in found.split()})


def alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except (ProcessLookupError, PermissionError):
        return False
    return True


def read_lock(lock: Path) -> tuple[str, int] | None:
    """The command and PID of a Vite lock file, or None if it can't be read."""
    try:
        data = json.loads(lock.read_text(encoding="utf-8"))
        return str(data.get("command", "")), int(data["pid"])
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return None


def vite_servers(directory: str) -> list[Conflict]:
    """Vite records each running dev server in a lock file under its cache folder.

    A lock can outlive its server, and the PID may then belong to something
    else, so check the command.
    """
    found = []
    for lock in sorted(Path(directory, "node_modules/.vite/lock").glob("*.json")):
        entry = read_lock(lock)
        if entry is None or entry[0] != "dev":
            continue
        pid = entry[1]
        if "vite" in output("ps", "-o", "command=", "-p", str(pid)):
            found.append((pid, f"is another Vite dev server for {directory}/"))
    return found


def running_binaries(binaries: Sequence[str]) -> list[Conflict]:
    processes = output("ps", "-axo", "pid=,command=").splitlines()
    found = []
    for binary in binaries:
        path = os.path.join(os.getcwd(), binary)
        name = (
            path[len(os.getcwd()) + 1 :]
            if path.startswith(os.getcwd() + os.sep)
            else path
        )
        for line in processes:
            pid, _, command = line.strip().partition(" ")
            command = command.lstrip()
            # The executable itself, not a shell or editor that mentions its path.
            if command == path or command.startswith(path + " "):
                found.append((int(pid), f"is {name}, already running"))
    return found


def describe(pid: int) -> None:
    for line in output("ps", "-o", "pid=,etime=,command=", "-p", str(pid)).splitlines():
        say(("    " + line.lstrip())[:160])
    for line in output("lsof", "-a", "-p", str(pid), "-d", "cwd", "-Fn").splitlines():
        if line.startswith("n"):
            say(f"    started in {line[1:]}")


def show(conflicts: Sequence[Conflict], seen: set[int]) -> list[int]:
    """Show each live conflict once, and return the PIDs shown."""
    shown = []
    for pid, why in conflicts:
        if pid in seen:
            continue
        seen.add(pid)
        # It may have exited since it was found.
        if not alive(pid):
            continue
        say(f"Process {pid} {why} (PID, running time, command):")
        describe(pid)
        shown.append(pid)
    return shown


def stop(pid: int, grace: float = STOP_GRACE_SECONDS) -> None:
    try:
        os.kill(pid, signal.SIGTERM)
    except ProcessLookupError:
        return
    deadline = time.monotonic() + grace
    while time.monotonic() < deadline:
        if not alive(pid):
            return
        time.sleep(0.1)
    say(f"  {pid} didn't stop within {grace:g} seconds; forcing it.")
    with contextlib.suppress(ProcessLookupError):
        os.kill(pid, signal.SIGKILL)


def interactive() -> bool:
    return sys.stdin.isatty()


def ask(question: str) -> str:
    # The prompt goes to stderr, because stdout may be captured for the port.
    print(question, end="", file=sys.stderr, flush=True)
    return sys.stdin.readline().strip().lower()


def fallback_ports(port: int) -> list[int]:
    """The ports to try instead, in order.

    A short fixed list means the same situation always picks the same port,
    and at most this many extra caches.
    """
    return [port + step for step in (2, 4, 6, 8)]


def free_port(port: int) -> int | None:
    """The first fallback port that is free with the one after it, which Vite
    uses for hot reload when serving a phone."""
    for candidate in fallback_ports(port):
        if not listening(candidate) and not listening(candidate + 1):
            return candidate
    return None


def prune_caches(directory: str, port: int) -> None:
    """Delete Vite cache folders for ports outside the sequence.

    app/vite.config.ts gives a server on a fallback port its own cache folder,
    node_modules/.vite-port-<port>. One for another port, such as a port set by
    hand, goes unless a server is still using it.
    """
    kept = {str(candidate) for candidate in fallback_ports(port)}
    for cache in Path(directory, "node_modules").glob(".vite-port-*"):
        if not cache.is_dir() or cache.name.rsplit("-", 1)[-1] in kept:
            continue
        locks = [read_lock(lock) for lock in cache.glob("lock/*.json")]
        if any(entry is not None and alive(entry[1]) for entry in locks):
            continue
        if cache.is_symlink():
            cache.unlink()
        else:
            shutil.rmtree(cache)


def parse(argv: Sequence[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter,
        allow_abbrev=False,
    )
    parser.add_argument("--port", type=int, action="append", default=[], metavar="N")
    parser.add_argument("--vite", action="append", default=[], metavar="DIR")
    parser.add_argument("--binary", action="append", default=[], metavar="PATH")
    parser.add_argument("--offer-port", action="store_true")
    args = parser.parse_args(argv)
    if args.offer_port and not args.port:
        parser.error("--offer-port needs a --port to move")
    return args


def run(args: argparse.Namespace) -> int:
    # A dev server in the way can be avoided by moving to another port; a
    # running copy of the app can't, because it would still share the library.
    movable: list[Conflict] = []
    if args.port:
        if shutil.which("lsof"):
            movable += [
                (pid, f"is listening on port {port}")
                for port in args.port
                for pid in listening(port)
            ]
        else:
            ports = " ".join(map(str, args.port))
            say(f"note: lsof isn't installed, so ports {ports} weren't checked.")
    for directory in args.vite:
        movable += vite_servers(directory)
    fixed = running_binaries(args.binary)

    # A running copy of the app: stop it or stop here.
    seen: set[int] = set()
    for pid in show(fixed, seen):
        if not interactive():
            say("Stop it, then run the command again.")
            return 1
        if ask(f"Stop {pid} and continue? [y/N] ") not in ("y", "yes"):
            say("Left it running. Stop it yourself, then run the command again.")
            return 1
        stop(pid)
        say(f"Stopped {pid}.")

    if args.offer_port:
        for directory in args.vite:
            prune_caches(directory, args.port[0])
    shown = show(movable, seen)
    if not shown:
        if args.offer_port:
            print(args.port[0])
        return 0

    free = None
    if args.offer_port:
        free = free_port(args.port[0])
        if free is None:
            taken = " ".join(map(str, fallback_ports(args.port[0])))
            say(f"Ports {taken} are taken too, so it can't move instead.")
        elif not interactive():
            say(f"Leaving it running and using port {free} instead.")
            print(free)
            return 0

    if not interactive():
        say("Stop it, then run the command again.")
        return 1

    if free is not None:
        answer = ask(f"Use port {free} instead [U], stop it [s], or quit [q]? ")
        if answer == "" or answer.startswith("u"):
            say(f"Using port {free}.")
            print(free)
            return 0
        if not answer.startswith("s"):
            say("Left it running.")
            return 1
    elif ask("Stop it and continue? [y/N] ") not in ("y", "yes"):
        say("Left it running. Stop it yourself, then run the command again.")
        return 1

    for pid in shown:
        stop(pid)
        say(f"Stopped {pid}.")
    if args.offer_port:
        print(args.port[0])
    return 0


def main(argv: Sequence[str] | None = None) -> int:
    args = parse(argv)
    # Recipes name files relative to the repository.
    os.chdir(REPO)
    try:
        return run(args)
    except KeyboardInterrupt:
        say("")
        return 130


if __name__ == "__main__":
    sys.exit(main())
