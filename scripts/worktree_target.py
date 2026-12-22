#!/usr/bin/env python3
"""Give each Git worktree its own Cargo build folder, quickly and for little disk.

    scripts/worktree_target.py            # fill this checkout's target/, free disk space
    scripts/worktree_target.py --all      # the same, filling every worktree's target/
    scripts/worktree_target.py --status   # list the build folders' sizes and last use

A checkout with no target/, or one with few crates in it, gets the compiled third-party crates of the most
complete build folder in this clone, as APFS clones: they share disk blocks
with the original until one side changes, and take about a second. Overtone's
own crates are never copied, so Cargo always compiles them from the worktree's
own files.

The crates of one build folder are also cloned into a seed in .git/worktree-seed/, so
there is still something to copy after `cargo clean` or once idle folders are
gone.

Worktrees must not share one target/. Cargo gives a workspace crate the same
name in every worktree and only compares file times, so it can run, test, and
lint code that another worktree compiled. See
engineering/decisions/worktree-build-folders.md.

A build folder in .claude/worktrees/ that has been idle for IDLE_HOURS is
removed, or for LOW_DISK_IDLE_HOURS when the disk is nearly full. The next
session there fills it again. The main checkout's target/ is never removed.

Cargo never deletes old builds, so when Overtone's own builds and incremental
data in any build folder pass BUILD_LIMIT_BYTES, the ones built longest ago
are removed. Third-party crates are kept.

Worktrees belong in .claude/, .codex/ or .antigravity/, where they are cleaned
up. Creating one anywhere else makes `git worktree add` report an error; set
OVERTONE_ANY_WORKTREE=1 to create it anyway.

The Claude Code SessionStart hook (.claude/settings.json), the post-checkout
and pre-push Git hooks (.pre-commit-config.yaml), and the `just` recipes that
build run this. It sticks to what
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
# How much a build folder may hold of what can be pruned, and on a nearly full
# disk. Pruning goes down to two thirds of it, and spares recent builds.
BUILD_LIMIT_BYTES = 15 * 1024**3
LOW_DISK_BUILD_LIMIT_BYTES = 6 * 1024**3
PRUNE_MIN_AGE_HOURS = 1.0
SEED_FOLDER = "worktree-seed"
# Where agents put worktrees, inside the main checkout.
AGENT_FOLDERS = (".claude", ".codex", ".antigravity")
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
        # The second pattern is for --target builds, such as Android's.
        locks = [*target.glob("*/.cargo*lock"), *target.glob("*/*/.cargo*lock")]
        for path in sorted(locks):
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


def units_of(target: Path, allowed: set[str]) -> list[Path]:
    """The allowed packages' units in `target`, relative to it."""
    return [
        package / name
        for package, _ in packages(target, allowed)
        for name in os.listdir(target / package)
    ]


def clone_units(source: Path, units: list[Path], partial: Path) -> None:
    """Clones `units` from `source` into `partial`, keeping only finished ones.

    Units must come from a single build folder. Two builds of a crate can have
    the same name and different contents, and Cargo can't link a mix of them.
    """
    started = time.time()

    def copy(unit: Path) -> None:
        # A unit can vanish while we look, to a `cargo clean` for example.
        with contextlib.suppress(FileNotFoundError):
            clone(source / unit, partial / unit)

    for parent in {unit.parent for unit in units}:
        (partial / parent).mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor(4) as pool:
        list(pool.map(copy, units))
    drop_unfinished(partial, started)


def fill(worktree: Path, sources: list[Path], work: Path) -> Path | None:
    """Gives `worktree`'s target/ the most complete of `sources`' crates.

    A profile that already has at least half as many is left alone. One with
    fewer is replaced, not added to, unless Cargo is building there. Returns the
    folder it copied from, or None if nothing was copied. It doesn't wait for
    builds that are using that folder.
    """
    destination = worktree / "target"
    cargo_lock = worktree / "Cargo.lock"
    if sys.platform != "darwin" or destination.is_symlink():
        return None
    if not cargo_lock.is_file():
        return None
    allowed = third_party(cargo_lock.read_text())
    most, source = 0, None
    for candidate in sources:
        if candidate != destination and not candidate.is_symlink():
            units = sum(count for _, count in packages(candidate, allowed))
            if units > most:
                most, source = units, candidate
    if source is None:
        return None

    theirs = units_of(source, allowed)
    mine = units_of(destination, allowed)
    cold = [
        profile
        for profile in PROFILES
        if sum(u.parts[0] == profile for u in mine) * 2
        < sum(u.parts[0] == profile for u in theirs)
    ]
    wanted = [unit for unit in theirs if unit.parts[0] in cold]
    if not wanted:
        return None

    work.mkdir(parents=True, exist_ok=True)
    partial = work / f"{worktree.name}-{os.getpid()}.partial"
    try:
        clone_units(source, wanted, partial)
        (partial / "CACHEDIR.TAG").write_text(CACHEDIR_TAG)
        if not os.path.lexists(destination):
            # Cargo may create target/ meanwhile; then this fails and that
            # one stays.
            partial.rename(destination)
            return source
        with unused(destination) as free:
            if not free:
                return None
            for profile in cold:
                if (destination / profile).exists():
                    name = f"{profile}-{time.time_ns()}.removed"
                    (destination / profile).rename(work / name)
                (partial / profile).rename(destination / profile)
    except OSError as error:
        print(f"Couldn't copy {source}: {error}", file=sys.stderr)
        return None
    finally:
        shutil.rmtree(partial, ignore_errors=True)
    return source


def files_in(folder: Path, seen: set[int]) -> Iterator[tuple[str, os.stat_result]]:
    """Each of `folder`'s files that isn't in `seen`, and adds it.

    Cargo hard-links object files between incremental/ and build/, so `seen`
    carries the files already counted from one folder to the next.
    """
    pending = [os.fspath(folder)]
    while pending:
        with contextlib.suppress(OSError), os.scandir(pending.pop()) as entries:
            for entry in entries:
                if entry.is_dir(follow_symlinks=False):
                    pending.append(entry.path)
                    continue
                info = entry.stat(follow_symlinks=False)
                if info.st_ino not in seen:
                    seen.add(info.st_ino)
                    yield entry.path, info


def disk_bytes(folder: Path, seen: set[int]) -> int:
    """The disk space of `folder`'s files, counting each file once."""
    return sum(info.st_blocks * 512 for _, info in files_in(folder, seen))


class AttributeList(ctypes.Structure):
    """getattrlist(2)'s `struct attrlist`."""

    _fields_ = [
        ("bitmapcount", ctypes.c_ushort),
        ("reserved", ctypes.c_ushort),
        ("commonattr", ctypes.c_uint32),
        ("volattr", ctypes.c_uint32),
        ("dirattr", ctypes.c_uint32),
        ("fileattr", ctypes.c_uint32),
        ("forkattr", ctypes.c_uint32),
    ]


def unshared_bytes(folder: Path) -> int | None:
    """The disk space of `folder`'s files that no clone shares, from APFS.

    None where that can't be asked. Deleting the folder frees at least this.
    """
    if sys.platform != "darwin":
        return None
    libc = ctypes.CDLL(None, use_errno=True)
    # Five attribute groups, of which only ATTR_CMNEXT_PRIVATESIZE.
    wanted = AttributeList(5, 0, 0, 0, 0, 0, 0x8)
    reply = ctypes.create_string_buffer(12)  # a u32 length, then an i64
    total = 0
    for path, _ in files_in(folder, set()):
        # FSOPT_NOFOLLOW and FSOPT_ATTR_CMN_EXTENDED.
        failed = libc.getattrlist(
            os.fsencode(path), ctypes.byref(wanted), reply, len(reply), 0x21
        )
        if not failed:
            total += int.from_bytes(reply.raw[4:12], sys.byteorder)
    return total


def describe_size(folder: Path) -> str:
    size = f"{disk_bytes(folder, set()) / 1024**3:.1f} GB"
    unshared = unshared_bytes(folder)
    if unshared is None:
        return size
    return f"{size}, {unshared / 1024**3:.1f} GB not shared"


def print_status(main: Path, seed: Path, now: float) -> None:
    for target in [main / "target", *worktree_targets(main)]:
        if target.is_dir():
            name = "main checkout" if target.parent == main else target.parent.name
            idle = (now - last_used(target)) / 3600
            print(f"{name}: {describe_size(target)}, last used {idle:.1f} h ago")
    if seed.is_dir():
        print(f"seed: {describe_size(seed)}")


def built_at(folder: Path) -> float:
    """When a unit or an incremental folder was last compiled.

    A unit's fingerprint files keep their times when cloned; folders don't.
    """
    for places in (folder.glob("fingerprint/*"), [folder]):
        times = []
        for place in places:
            with contextlib.suppress(OSError):
                times.append(place.stat().st_mtime)
        if times:
            return max(times)
    return 0.0


def prunable(target: Path, third: set[str]) -> list[Path]:
    """Builds of anything that isn't a third-party crate, and incremental data."""
    found: list[Path] = []
    # A --target build has one more folder level than a native one.
    for depth in ("*", "*/*"):
        found += target.glob(f"{depth}/incremental/*")
        found += [
            unit
            for unit in target.glob(f"{depth}/build/*/*")
            if unit.parent.name not in third
        ]
    return found


def prune(target: Path, limit: int, now: float, work: Path) -> int:
    """Moves a build folder's oldest builds into `work` once they pass `limit`.

    Returns the bytes moved. Does nothing while Cargo is building there.
    """
    cargo_lock = target.parent / "Cargo.lock"
    if target.is_symlink() or not target.is_dir() or not cargo_lock.is_file():
        return 0
    with unused(target) as free:
        if not free:
            return 0
        seen: set[int] = set()
        newest_first = sorted(
            (
                (built_at(path), path)
                for path in prunable(target, third_party(cargo_lock.read_text()))
            ),
            reverse=True,
        )
        sized = [(when, path, disk_bytes(path, seen)) for when, path in newest_first]
        if sum(size for _, _, size in sized) <= limit:
            return 0
        kept = moved = 0
        for when, path, size in sized:
            recent = now - when < PRUNE_MIN_AGE_HOURS * 3600
            if recent or kept + size <= limit * 2 // 3:
                kept += size
                continue
            work.mkdir(parents=True, exist_ok=True)
            with contextlib.suppress(OSError):
                path.rename(work / f"{path.name}-{time.time_ns()}.removed")
                moved += size
    return moved


def update_seed(seed: Path, sources: list[Path], toolchain: str, work: Path) -> None:
    """Keeps `seed` a copy of one build folder's third-party crates.

    It is replaced by the most complete folder when that one was built more
    recently and has at least half as many crates.
    """
    if sys.platform != "darwin":
        return
    best: Path | None = None
    units: list[Path] = []
    for source in sources:
        cargo_lock = source.parent / "Cargo.lock"
        if source.is_symlink() or not cargo_lock.is_file():
            continue
        found = units_of(source, third_party(cargo_lock.read_text()))
        if len(found) > len(units):
            best, units = source, found

    # A new compiler can't use any of it.
    stamp = seed / "toolchain"
    if stamp.is_file() and stamp.read_text() != toolchain:
        work.mkdir(parents=True, exist_ok=True)
        seed.rename(work / f"seed-{time.time_ns()}.removed")
    if best is None:
        return
    kept = [unit for unit in seed.glob("*/build/*/*") if unit.is_dir()]
    if kept and (
        len(units) * 2 < len(kept)
        or max(built_at(best / u) for u in units) <= max(map(built_at, kept))
    ):
        return

    work.mkdir(parents=True, exist_ok=True)
    partial = work / f"seed-{os.getpid()}.partial"
    try:
        clone_units(best, units, partial)
        (partial / "toolchain").write_text(toolchain)
        if seed.exists():
            seed.rename(work / f"seed-{time.time_ns()}.removed")
        partial.rename(seed)
    except OSError as error:
        print(f"Couldn't update {seed}: {error}", file=sys.stderr)
    finally:
        shutil.rmtree(partial, ignore_errors=True)


def codex_home() -> Path:
    """Where the Codex app keeps its worktrees, outside the repository."""
    return Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex") / "worktrees"


def expected_location(worktree: Path, main: Path) -> bool:
    folders = [main / name for name in AGENT_FOLDERS] + [codex_home()]
    return any(worktree.resolve().is_relative_to(f.resolve()) for f in folders)


def registered_worktrees(main: Path) -> list[Path]:
    try:
        listing = git("-C", str(main), "worktree", "list", "--porcelain")
    except (OSError, subprocess.CalledProcessError):
        return []
    return [
        Path(line[len("worktree ") :])
        for line in listing.splitlines()
        if line.startswith("worktree ")
    ]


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
    """The build folders of agents' worktrees, Cargo's and not links."""
    found = {
        target
        for name in AGENT_FOLDERS
        for target in (main / name / "worktrees").glob("*/target")
    }
    codex = codex_home()
    found |= {
        worktree / "target"
        for worktree in registered_worktrees(main)
        if worktree.is_relative_to(codex)
    }
    return [
        target
        for target in sorted(found)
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
    env = dict(os.environ)
    # Hooks set GIT_DIR, which would override -C.
    if args[0] == "-C":
        env.pop("GIT_DIR", None)
        env.pop("GIT_WORK_TREE", None)
    return subprocess.run(
        ["git", *args], check=True, capture_output=True, text=True, env=env
    ).stdout.strip()


def main() -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    parser.add_argument(
        "--all", action="store_true", help="fill every worktree's target/"
    )
    parser.add_argument(
        "--status",
        action="store_true",
        help="list the build folders, their sizes and use, and change nothing",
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
    # prek sets this to all zeros for the checkout that creates a worktree.
    previous = os.environ.get("PRE_COMMIT_FROM_REF", "")
    if (
        here != root
        and previous
        and not previous.strip("0")
        and not options.status
        and not os.environ.get("OVERTONE_ANY_WORKTREE")
        and not expected_location(here, root)
    ):
        print(
            f"Don't create worktrees here: {here}\n"
            "Put them in .claude/worktrees/, .codex/worktrees/ or "
            ".antigravity/worktrees/, where their build folders are cleaned up.\n"
            f"Remove this one with `git worktree remove {here}` and create it "
            "again there. To keep it, ignore this message.",
            file=sys.stderr,
        )
        return 1
    work = root / "target" / WORK_FOLDER
    now = time.time()

    if options.status:
        print_status(root, common / SEED_FOLDER, now)
        return 0

    # Before anything is removed, so the seed keeps what it can.
    seed = common / SEED_FOLDER
    toolchain_file = root / "rust-toolchain.toml"
    toolchain = toolchain_file.read_text() if toolchain_file.is_file() else ""
    update_seed(seed, [root / "target", *worktree_targets(root)], toolchain, work)

    # Before filling, so a nearly full disk has room for what comes next.
    free = shutil.disk_usage(root).free
    for target in remove_idle(root, here, free, now, work):
        print(f"Removed the idle build folder {target}")
    limit = LOW_DISK_BUILD_LIMIT_BYTES if free < LOW_DISK_BYTES else BUILD_LIMIT_BYTES
    for target in [root / "target", *worktree_targets(root)]:
        moved = prune(target, limit, now, work)
        if moved:
            print(f"Removed {moved / 1024**3:.1f} GB of old builds from {target}")
    empty_trash(work)

    retired = root / ".claude" / ".cargo" / "config.toml"
    sharing = retired.is_file() and "target-dir" in retired.read_text()

    worktrees = [here]
    # Worktrees that were sharing have no target/ yet; fill them all before
    # they stop, so none has to compile everything.
    if options.all or sharing:
        worktrees = registered_worktrees(root)
    for worktree in worktrees:
        sources = [seed, root / "target", *worktree_targets(root)]
        source = fill(worktree, sources, work)
        if source:
            print(f"Filled {worktree / 'target'} from {source}")

    if sharing:
        retired.write_text(RETIRED_CONFIG)
    return 0


if __name__ == "__main__":
    sys.exit(main())
