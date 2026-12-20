#!/usr/bin/env python3
"""Give each Git worktree its own Cargo build folder, quickly and for little disk.

    scripts/worktree_target.py            # fill this worktree's target/, remove idle ones
    scripts/worktree_target.py --all      # the same, filling every worktree's target/
    scripts/worktree_target.py --status   # list the build folders and when they were used

A worktree without a target/ gets the compiled third-party crates of the most
complete build folder in this clone, as APFS clones: they share disk blocks
with the original until one side changes, and take about a second. Overtone's
own crates are never copied, so Cargo always compiles them from the worktree's
own files.

Worktrees must not share one target/. Cargo gives a workspace crate the same
name in every worktree and only compares file times, so it can run, test, and
lint code that another worktree compiled. See
engineering/decisions/worktree-build-folders.md.

A build folder in .claude/worktrees/ that has been idle for IDLE_HOURS is
removed, or for LOW_DISK_IDLE_HOURS when the disk is nearly full. The next
session there fills it again. The main checkout's target/ is never removed.

The Claude Code SessionStart hook (.claude/settings.json) and the post-checkout
and pre-push Git hooks (.pre-commit-config.yaml) run this. It sticks to what
the Command Line Tools' Python 3.9 supports. Where files can't be cloned
(Linux, or another volume), a worktree starts with an empty target/.
"""

from __future__ import annotations

import argparse
import contextlib
import ctypes
import fcntl
import os
import re
import shutil
import subprocess
import sys
import time
from collections.abc import Iterator
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

IDLE_HOURS = 12.0
LOW_DISK_IDLE_HOURS = 2.0
LOW_DISK_BYTES = 20 * 1024**3
PROFILES = ("debug", "release")
# Inside the main checkout's target/, so it is on the same volume, ignored by
# Git, and removed by `cargo clean`.
WORK_FOLDER = "worktree-targets"

CACHEDIR_TAG = """Signature: 8a477f597d28d172789f06886806bc55
# This file is a cache directory tag created by scripts/worktree_target.py.
# For information about cache directory tags see https://bford.info/cachedir/
"""

# scripts/shared-cargo-target.sh used to point every worktree at one target/
# from this file. Branches from before that script was removed still run it, and
# it only writes the file when there is none, so it stays, without the setting.
RETIRED_CONFIG = """# Not used any more: each worktree has its own target/.
# See scripts/worktree_target.py.
"""


def third_party(cargo_lock: str) -> set[str]:
    """The packages in a Cargo.lock that come from a registry or Git.

    A package from this repository has no `source`.
    """
    remote: set[str] = set()
    local: set[str] = set()
    for block in cargo_lock.split("[[package]]")[1:]:
        name = re.search(r'^name = "([^"]+)"', block, re.MULTILINE)
        if name:
            has_source = re.search(r'^source = "', block, re.MULTILINE)
            (remote if has_source else local).add(name.group(1))
    return remote - local


def packages(target: Path, allowed: set[str]) -> list[tuple[Path, int]]:
    """Each allowed package's folder, relative to `target`, and its unit count.

    Cargo keeps a package's compiled units in <profile>/build/<package>/<hash>/.
    Anything laid out another way isn't recognized, and so isn't copied.
    """
    found = []
    for profile in PROFILES:
        with contextlib.suppress(OSError):
            for entry in os.scandir(target / profile / "build"):
                if entry.name in allowed and entry.is_dir(follow_symlinks=False):
                    units = len(os.listdir(entry.path))
                    found.append((Path(profile, "build", entry.name), units))
    return found


@contextlib.contextmanager
def unused(target: Path) -> Iterator[bool]:
    """Holds Cargo's own locks on `target`, or yields False if it's building."""
    files = []
    try:
        for path in sorted(target.glob("*/.cargo*lock")):
            try:
                file = path.open()
                files.append(file)
                fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                yield False
                return
        yield True
    finally:
        for file in files:
            file.close()


def clone(source: Path, destination: Path) -> None:
    """Clones a folder with one APFS call, keeping its file times."""
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.clonefile(os.fsencode(source), os.fsencode(destination), 0) != 0:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code), str(source))


def drop_unfinished(copy: Path, started: float) -> None:
    """Removes units that a build was writing while they were copied.

    Cargo empties a unit's fingerprint when it starts compiling it and writes
    it again at the end, so a unit whose fingerprint is older than the copy was
    complete, or Cargo will see that it wasn't and compile it.
    """
    for unit in copy.glob("*/build/*/*"):
        try:
            times = [f.stat().st_mtime for f in (unit / "fingerprint").iterdir()]
        except OSError:
            times = []
        # A second covers file systems and clocks that round.
        if not times or max(times) >= started - 1:
            shutil.rmtree(unit)


def fill(worktree: Path, sources: list[Path], work: Path) -> Path | None:
    """Creates `worktree`'s target/ from the most complete of `sources`.

    Returns the folder it copied, or None if there was nothing to copy. It
    doesn't wait for builds that are using that folder.
    """
    destination = worktree / "target"
    cargo_lock = worktree / "Cargo.lock"
    if sys.platform != "darwin" or os.path.lexists(destination):
        return None
    if not cargo_lock.is_file():
        return None
    allowed = third_party(cargo_lock.read_text())
    most, source, jobs = 0, None, []
    for candidate in sources:
        if candidate != destination and not candidate.is_symlink():
            found = packages(candidate, allowed)
            units = sum(count for _, count in found)
            if units > most:
                most, source, jobs = units, candidate, [path for path, _ in found]
    if source is None:
        return None

    work.mkdir(parents=True, exist_ok=True)
    partial = work / f"{worktree.name}-{os.getpid()}.partial"
    started = time.time()
    try:
        for parent in {path.parent for path in jobs}:
            (partial / parent).mkdir(parents=True)
        with ThreadPoolExecutor(4) as pool:
            list(pool.map(lambda path: clone(source / path, partial / path), jobs))
        drop_unfinished(partial, started)
        (partial / "CACHEDIR.TAG").write_text(CACHEDIR_TAG)
        # Cargo may have created target/ meanwhile; then this fails and that
        # one stays.
        partial.rename(destination)
    except OSError as error:
        shutil.rmtree(partial, ignore_errors=True)
        print(f"Couldn't copy {source}: {error}", file=sys.stderr)
        return None
    return source


def last_used(target: Path) -> float:
    """When something last built in `target` or used its worktree."""
    places = [target, *target.glob("*"), *target.glob("*/*")]
    places += target.glob("*/incremental/*")
    worktree = target.parent
    with contextlib.suppress(OSError):
        pointer = (worktree / ".git").read_text().strip()
        git_dir = worktree / pointer[len("gitdir: ") :]
        places += [git_dir / "index", git_dir / "HEAD", git_dir / "logs" / "HEAD"]
    times = [0.0]
    for place in places:
        with contextlib.suppress(OSError):
            times.append(place.stat().st_mtime)
    return max(times)


def worktree_targets(main: Path) -> list[Path]:
    """The build folders in .claude/worktrees/, Cargo's and not links."""
    return [
        target
        for target in sorted((main / ".claude" / "worktrees").glob("*/target"))
        if not target.is_symlink() and (target / "CACHEDIR.TAG").is_file()
    ]


def remove_idle(
    main: Path, keep: Path, free_bytes: int, now: float, work: Path
) -> list[Path]:
    """Moves idle worktrees' build folders into `work`. Never `keep`'s."""
    hours = LOW_DISK_IDLE_HOURS if free_bytes < LOW_DISK_BYTES else IDLE_HOURS
    removed = []
    for target in worktree_targets(main):
        if target.parent == keep or now - last_used(target) < hours * 3600:
            continue
        with unused(target) as free:
            if not free:
                continue
            work.mkdir(parents=True, exist_ok=True)
            name = f"{target.parent.name}-{time.time_ns()}.removed"
            with contextlib.suppress(OSError):
                target.rename(work / name)
                removed.append(target)
    return removed


def empty_trash(work: Path) -> None:
    """Deletes removed folders in the background: that takes seconds each."""
    trash = [str(path) for path in work.glob("*.removed")]
    # A copy that was interrupted leaves a .partial behind.
    for path in work.glob("*.partial"):
        with contextlib.suppress(OSError):
            if time.time() - path.stat().st_mtime > 3600:
                trash.append(str(path))
    if trash:
        subprocess.Popen(
            ["nice", "rm", "-rf", *trash],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )


def git(*args: str) -> str:
    return subprocess.run(
        ["git", *args], check=True, capture_output=True, text=True
    ).stdout.strip()


def main() -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    parser.add_argument(
        "--all", action="store_true", help="fill every worktree's target/"
    )
    parser.add_argument(
        "--status",
        action="store_true",
        help="list the build folders and change nothing",
    )
    options = parser.parse_args()
    try:
        common = Path(git("rev-parse", "--path-format=absolute", "--git-common-dir"))
        here = Path(git("rev-parse", "--path-format=absolute", "--show-toplevel"))
    except (OSError, subprocess.CalledProcessError):
        return 0
    # A bare repository or a submodule has no main checkout.
    if common.name != ".git":
        return 0
    root = common.parent
    work = root / "target" / WORK_FOLDER
    now = time.time()

    if options.status:
        for target in worktree_targets(root):
            idle = (now - last_used(target)) / 3600
            print(f"{target.parent.name}: last used {idle:.1f} h ago")
        return 0

    # First, so a nearly full disk has room for what comes next.
    free = shutil.disk_usage(root).free
    for target in remove_idle(root, here, free, now, work):
        print(f"Removed the idle build folder {target}")
    empty_trash(work)

    retired = root / ".claude" / ".cargo" / "config.toml"
    sharing = retired.is_file() and "target-dir" in retired.read_text()

    worktrees = [here]
    # Worktrees that were sharing have no target/ yet; fill them all before
    # they stop, so none has to compile everything.
    if options.all or sharing:
        worktrees = [
            Path(line[len("worktree ") :])
            for line in git("worktree", "list", "--porcelain").splitlines()
            if line.startswith("worktree ")
        ]
    for worktree in worktrees:
        if worktree != root:
            sources = [root / "target", *worktree_targets(root)]
            source = fill(worktree, sources, work)
            if source:
                print(f"Filled {worktree / 'target'} from {source}")

    if sharing:
        retired.write_text(RETIRED_CONFIG)
    return 0


if __name__ == "__main__":
    sys.exit(main())
