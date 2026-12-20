"""Tests for worktree_target.py on small stand-in build folders."""

from __future__ import annotations

import fcntl
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

import pytest

import worktree_target as wt

LOCK = """version = 4

[[package]]
name = "overtone-core"
version = "0.1.0"
dependencies = [
 "serde",
]

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00"

[[package]]
name = "forked"
version = "1.0.0"
source = "git+https://example.com/forked#00"
"""
HOUR = 3600.0


@pytest.fixture(autouse=True)
def copy_where_cloning_is_unsupported(monkeypatch: pytest.MonkeyPatch) -> None:
    if sys.platform != "darwin":
        monkeypatch.setattr(wt, "clone", shutil.copytree)
        monkeypatch.setattr(sys, "platform", "darwin")


def build(target: Path, *units: str) -> Path:
    """A build folder with `<package>/<hash>` units that finished a minute ago."""
    (target / "debug").mkdir(parents=True, exist_ok=True)
    (target / "debug" / ".cargo-lock").touch()
    (target / "CACHEDIR.TAG").touch()
    for unit in units:
        folder = target / "debug" / "build" / unit
        folder.mkdir(parents=True)
        (folder / "out.rlib").write_text(f"{target} {unit}")
        (folder / "fingerprint").mkdir()
        (folder / "fingerprint" / "lib").write_text("00")
        then = time.time() - 60
        os.utime(folder / "fingerprint" / "lib", (then, then))
    return target


def checkout(root: Path, name: str) -> Path:
    worktree = root / ".claude" / "worktrees" / name
    worktree.mkdir(parents=True)
    (worktree / "Cargo.lock").write_text(LOCK)
    return worktree


def age(folder: Path, hours: float) -> None:
    then = time.time() - hours * HOUR
    for path in [folder, *folder.rglob("*")]:
        os.utime(path, (then, then))


def built(target: Path) -> set[str]:
    return {
        f"{unit.parent.name}/{unit.name}" for unit in target.glob("debug/build/*/*")
    }


def test_third_party_leaves_out_this_repositorys_packages() -> None:
    assert wt.third_party(LOCK) == {"serde", "forked"}
    # A local package with a registry package's name is ambiguous.
    clash = LOCK + '\n[[package]]\nname = "serde"\nversion = "9.0.0"\n'
    assert wt.third_party(clash) == {"forked"}


def test_fill_copies_only_third_party_crates_and_keeps_their_times(
    tmp_path: Path,
) -> None:
    main = build(
        tmp_path / "target", "serde/aa", "forked/bb", "overtone-core/cc", "gone/dd"
    )
    age(main, 5)
    worktree = checkout(tmp_path, "one")
    assert wt.fill(worktree, [main], main / wt.WORK_FOLDER) == main
    assert built(worktree / "target") == {"serde/aa", "forked/bb"}
    original = main / "debug/build/serde/aa/out.rlib"
    copy = worktree / "target/debug/build/serde/aa/out.rlib"
    assert copy.read_text() == original.read_text()
    assert copy.stat().st_mtime == pytest.approx(original.stat().st_mtime, abs=1)
    assert not list((main / wt.WORK_FOLDER).iterdir())


def test_fill_uses_the_most_complete_folder(tmp_path: Path) -> None:
    main = build(tmp_path / "target", "serde/aa", "overtone-core/cc")
    other = build(checkout(tmp_path, "other") / "target", "serde/aa", "serde/ab")
    worktree = checkout(tmp_path, "one")
    assert wt.fill(worktree, [main, other], main / wt.WORK_FOLDER) == other


def test_fill_leaves_an_existing_folder_alone(tmp_path: Path) -> None:
    main = build(tmp_path / "target", "serde/aa")
    worktree = checkout(tmp_path, "one")
    build(worktree / "target", "serde/zz")
    assert wt.fill(worktree, [main], main / wt.WORK_FOLDER) is None
    assert built(worktree / "target") == {"serde/zz"}


def test_fill_drops_units_a_build_is_still_writing(tmp_path: Path) -> None:
    main = build(tmp_path / "target", "serde/aa", "serde/new", "forked/half")
    now = time.time()
    os.utime(main / "debug/build/serde/new/fingerprint/lib", (now, now))
    shutil.rmtree(main / "debug/build/forked/half/fingerprint")
    worktree = checkout(tmp_path, "one")
    with (main / "debug" / ".cargo-lock").open() as building:
        fcntl.flock(building, fcntl.LOCK_EX)
        assert wt.fill(worktree, [main], main / wt.WORK_FOLDER) == main
    assert built(worktree / "target") == {"serde/aa"}


def test_remove_idle_spares_recent_busy_kept_and_main_folders(tmp_path: Path) -> None:
    main = build(tmp_path / "target", "serde/aa")
    targets = {
        name: build(checkout(tmp_path, name) / "target", "serde/aa")
        for name in ("idle", "busy", "kept", "recent")
    }
    for target in (main, targets["idle"], targets["busy"], targets["kept"]):
        age(target, 100)
    work = main / wt.WORK_FOLDER
    with (targets["busy"] / "debug" / ".cargo-lock").open() as building:
        fcntl.flock(building, fcntl.LOCK_EX)
        removed = wt.remove_idle(
            tmp_path, targets["kept"].parent, 1 << 50, time.time(), work
        )
    assert removed == [targets["idle"]]
    assert not targets["idle"].exists()
    assert targets["idle"].parent.exists()
    assert len(list(work.glob("*.removed"))) == 1
    for target in (main, targets["busy"], targets["kept"], targets["recent"]):
        assert target.exists()


def test_a_nearly_full_disk_shortens_the_wait(tmp_path: Path) -> None:
    target = build(checkout(tmp_path, "one") / "target", "serde/aa")
    age(target, (wt.LOW_DISK_IDLE_HOURS + wt.IDLE_HOURS) / 2)
    work = tmp_path / "target" / wt.WORK_FOLDER
    now = time.time()
    assert wt.remove_idle(tmp_path, tmp_path, 1 << 50, now, work) == []
    assert wt.remove_idle(tmp_path, tmp_path, 0, now, work) == [target]


def test_using_the_worktree_counts_as_using_its_build_folder(tmp_path: Path) -> None:
    worktree = checkout(tmp_path, "one")
    target = build(worktree / "target", "serde/aa")
    age(target, 100)
    git_dir = tmp_path / ".git" / "worktrees" / "one"
    git_dir.mkdir(parents=True)
    (git_dir / "index").touch()
    (worktree / ".git").write_text(f"gitdir: {git_dir}\n")
    assert time.time() - wt.last_used(target) < HOUR


def test_worktrees_that_shared_a_folder_are_filled_before_they_stop(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    root = tmp_path / "repo"
    root.mkdir()
    # Git sets these for hooks; they would point these commands elsewhere.
    for name in [name for name in os.environ if name.startswith("GIT_")]:
        monkeypatch.delenv(name)

    def git(*args: str) -> None:
        identity = ["-c", "user.name=t", "-c", "user.email=t@example.com"]
        subprocess.run(
            ["git", "-c", "core.hooksPath=/dev/null", *identity, *args],
            cwd=root,
            check=True,
            capture_output=True,
        )

    git("init", "-q")
    (root / "Cargo.lock").write_text(LOCK)
    git("add", "Cargo.lock")
    git("commit", "-qm", "test")
    for name in ("one", "two"):
        git("worktree", "add", "-q", "--detach", f".claude/worktrees/{name}")
    build(root / "target", "serde/aa", "overtone-core/cc")
    config = root / ".claude" / ".cargo" / "config.toml"
    config.parent.mkdir()
    config.write_text('[build]\ntarget-dir = "../target"\n')

    monkeypatch.chdir(root)
    monkeypatch.setattr(sys, "argv", ["worktree_target.py"])
    assert wt.main() == 0
    for name in ("one", "two"):
        target = root / ".claude" / "worktrees" / name / "target"
        assert built(target) == {"serde/aa"}
    assert config.read_text() == wt.RETIRED_CONFIG
