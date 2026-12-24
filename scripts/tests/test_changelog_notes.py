"""Tests for changelog_notes.py on temporary folders and Git repositories."""

from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

import changelog_notes as cn

CHANGELOG = """# Changelog

What changed.

## Unreleased

- Old one.
- Old two.

## 0.1.0 (2026-01-01)

- First.
"""


@pytest.fixture(autouse=True)
def _own_git_settings(monkeypatch: pytest.MonkeyPatch) -> None:
    # Git sets GIT_DIR for hooks, which would point these tests at the real
    # repository. The user's settings (signing, hooks) stay out too.
    for name in [name for name in os.environ if name.startswith("GIT_")]:
        monkeypatch.delenv(name)
    monkeypatch.setenv("GIT_CONFIG_GLOBAL", os.devnull)
    monkeypatch.setenv("GIT_CONFIG_NOSYSTEM", "1")
    for role in ("AUTHOR", "COMMITTER"):
        monkeypatch.setenv(f"GIT_{role}_NAME", "t")
        monkeypatch.setenv(f"GIT_{role}_EMAIL", "t@example.com")


def make_root(root: Path, changelog: str = CHANGELOG) -> Path:
    (root / cn.FOLDER).mkdir(parents=True)
    (root / cn.FOLDER / cn.README).write_text("# Changelog notes\n")
    (root / cn.CHANGELOG).write_text(changelog)
    return root


def add_note(root: Path, name: str, text: str) -> Path:
    path = root / cn.FOLDER / name
    path.write_text(text)
    return path


def git(root: Path, *args: str, ok: bool = True) -> str:
    result = subprocess.run(["git", *args], cwd=root, capture_output=True, text=True)
    if ok:
        assert result.returncode == 0, result.stdout + result.stderr
    return (result.stdout + result.stderr).strip()


def commit_all(root: Path, message: str) -> None:
    git(root, "add", "--all")
    git(root, "commit", "-qm", message)


@pytest.fixture
def clone(tmp_path: Path) -> Path:
    """A checkout of main with two waiting notes, in step with a bare origin."""
    origin = tmp_path / "origin.git"
    git(tmp_path, "init", "-q", "--bare", "-b", "main", str(origin))
    root = make_root(tmp_path / "clone")
    git(root, "init", "-q", "-b", "main")
    add_note(root, "b-second.md", "- B.\n")
    add_note(root, "a-first.md", "- A.\n")
    commit_all(root, "start")
    git(root, "remote", "add", "origin", str(origin))
    git(root, "push", "-q", "-u", "origin", "main")
    return root


def test_gather_adds_notes_above_existing_bullets_in_name_order(tmp_path: Path) -> None:
    root = make_root(tmp_path)
    add_note(root, "b-second.md", "- B.\n")
    add_note(root, "a-first.md", "- A one.\n  - Detail.\n\n- A two.\n")

    assert cn.main(["--root", str(root), "gather"]) == 0

    assert (root / cn.CHANGELOG).read_text() == CHANGELOG.replace(
        "- Old one.", "- A one.\n  - Detail.\n- A two.\n- B.\n- Old one."
    )
    assert [path.name for path in (root / cn.FOLDER).iterdir()] == [cn.README]


@pytest.mark.parametrize("rest", ["", "\n## 0.1.0 (2026-01-01)\n\n- First.\n"])
def test_gather_fills_an_empty_unreleased_section(tmp_path: Path, rest: str) -> None:
    start = "# Changelog\n\n## Unreleased\n"
    root = make_root(tmp_path, start + rest)
    add_note(root, "a.md", "- A.")

    cn.gather(root)

    assert (root / cn.CHANGELOG).read_text() == f"{start}\n- A.\n{rest}"


def test_gather_without_notes_changes_nothing(tmp_path: Path) -> None:
    root = make_root(tmp_path)
    assert cn.gather(root) == []
    assert (root / cn.CHANGELOG).read_text() == CHANGELOG


def test_gather_needs_an_unreleased_section(tmp_path: Path) -> None:
    root = make_root(tmp_path, "# Changelog\n")
    note = add_note(root, "a.md", "- A.\n")
    with pytest.raises(cn.NotesError, match="no ## Unreleased"):
        cn.gather(root)
    assert note.exists()


def test_previews_leave_the_repository_alone(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    root = make_root(tmp_path / "repo")
    note = add_note(root, "a.md", "- A.\n")
    output = tmp_path / "preview.md"

    assert cn.main(["--root", str(root), "gather", "--dry-run"]) == 0
    assert capsys.readouterr().out == "- A.\n- Old one.\n- Old two.\n"
    assert cn.main(["--root", str(root), "gather", "--output", str(output)]) == 0

    assert "\n- A.\n- Old one.\n" in output.read_text()
    assert note.exists()
    assert (root / cn.CHANGELOG).read_text() == CHANGELOG


def test_links_still_work_after_gathering(tmp_path: Path) -> None:
    root = make_root(tmp_path)
    add_note(
        root,
        "a.md",
        "- See [export](../docs/export.md#usb) or [site](https://x.org).\n",
    )
    cn.gather(root)
    assert (
        "- See [export](docs/export.md#usb) or [site](https://x.org).\n"
        in (root / cn.CHANGELOG).read_text()
    )


@pytest.mark.parametrize(
    ("name", "text", "problem"),
    [
        ("a.md", "", "is empty"),
        ("a.md", " \n\n", "is empty"),
        ("a.md", "Not a bullet.\n", "line 1 isn't a bullet"),
        ("a.md", "- \n", "line 1 isn't a bullet"),
        ("a.md", "  - Nested first.\n", "line 1 isn't a bullet"),
        ("a.md", "- Wrapped\n  onto two lines.\n", "line 2 isn't a bullet"),
        ("a.md", "## Added\n\n- A.\n", "line 1 isn't a bullet"),
        ("a.md", "- [x](docs/export.md)\n", 'links to "docs/export.md"'),
        ("a.md", "- [x](../../elsewhere.md)\n", "line 1 links to"),
        ("Bad Name.md", "- A.\n", "isn't a note file"),
        ("a.txt", "- A.\n", "isn't a note file"),
    ],
)
def test_check_reports_bad_notes(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
    name: str,
    text: str,
    problem: str,
) -> None:
    root = make_root(tmp_path)
    note = add_note(root, name, text)

    assert cn.main(["--root", str(root), "check"]) == 1
    error = capsys.readouterr().err
    assert f"{cn.FOLDER}/{name}" in error
    assert problem in error
    assert cn.main(["--root", str(root), "gather"]) == 1
    assert note.exists()
    assert (root / cn.CHANGELOG).read_text() == CHANGELOG


def test_check_can_require_that_no_note_is_left(tmp_path: Path) -> None:
    root = make_root(tmp_path)
    check = ["--root", str(root), "check"]
    assert cn.main([*check, "--none-left"]) == 0
    add_note(root, "a.md", "- A.\n")
    assert cn.main(check) == 0
    assert cn.main([*check, "--none-left"]) == 1


def test_the_repositorys_own_notes_are_valid() -> None:
    cn.read_notes(Path(cn.__file__).resolve().parent.parent)


def test_branches_that_each_add_a_note_merge_without_conflicts(clone: Path) -> None:
    for name in ("one", "two"):
        git(clone, "switch", "-qc", name, "main")
        add_note(clone, f"{name}.md", f"- {name}.\n")
        commit_all(clone, name)
        # The old way, on its own branch: a bullet at the top of Unreleased.
        git(clone, "switch", "-qc", f"old-{name}", "main")
        changelog = clone / cn.CHANGELOG
        changelog.write_text(CHANGELOG.replace("- Old one.", f"- {name}.\n- Old one."))
        commit_all(clone, name)

    git(clone, "switch", "-q", "old-one")
    assert "CONFLICT" in git(clone, "merge", "--no-edit", "old-two", ok=False)
    git(clone, "merge", "--abort")

    git(clone, "switch", "-q", "main")
    git(clone, "merge", "-q", "--no-edit", "one")
    git(clone, "merge", "-q", "--no-edit", "two")
    cn.gather(clone)
    assert (
        "- A.\n- B.\n- one.\n- two.\n- Old one.\n" in (clone / cn.CHANGELOG).read_text()
    )


def test_land_pushes_one_commit_and_leaves_a_clean_checkout(clone: Path) -> None:
    start = git(clone, "rev-parse", "HEAD")
    assert cn.main(["--root", str(clone), "land"]) == 0

    assert git(clone, "status", "--porcelain") == ""
    assert git(clone, "rev-parse", "HEAD~1") == start
    git(clone, "fetch", "-q")
    assert git(clone, "rev-parse", "HEAD") == git(clone, "rev-parse", "origin/main")
    assert "- A.\n- B.\n- Old one.\n" in git(clone, "show", "origin/main:CHANGELOG.md")

    landed = git(clone, "rev-parse", "HEAD")
    assert cn.main(["--root", str(clone), "land"]) == 0
    assert git(clone, "rev-parse", "HEAD") == landed


def failing_push(clone: Path, commands: str) -> None:
    """Fails the push after `commands`, which stand in for another session."""
    hook = clone / ".git" / "hooks" / "pre-push"
    hook.parent.mkdir(exist_ok=True)
    hook.write_text(f"#!/bin/sh\nset -e\n{commands}\nexit 1\n")
    hook.chmod(0o755)


def test_land_undoes_the_commit_when_the_push_fails(clone: Path) -> None:
    start = git(clone, "rev-parse", "HEAD")
    failing_push(clone, "")

    assert cn.main(["--root", str(clone), "land"]) == 1

    assert git(clone, "rev-parse", "HEAD") == start
    assert git(clone, "status", "--porcelain") == ""
    assert (clone / cn.FOLDER / "a-first.md").exists()


def test_land_keeps_edits_made_while_the_push_was_failing(clone: Path) -> None:
    (clone / "code.txt").write_text("one\n")
    (clone / "staged.txt").write_text("one\n")
    commit_all(clone, "code")
    git(clone, "push", "-q")
    start = git(clone, "rev-parse", "HEAD")
    failing_push(
        clone,
        "echo two >> code.txt\necho two >> staged.txt\ngit add staged.txt\n"
        f"echo '- C.' > {cn.FOLDER}/c-third.md",
    )

    assert cn.main(["--root", str(clone), "land"]) == 1

    assert git(clone, "rev-parse", "HEAD") == start
    assert (clone / "code.txt").read_text() == "one\ntwo\n"
    assert (clone / "staged.txt").read_text() == "one\ntwo\n"
    assert (clone / cn.CHANGELOG).read_text() == CHANGELOG
    assert git(clone, "status", "--porcelain").splitlines() == [
        "M code.txt",
        "M  staged.txt",
        f"?? {cn.FOLDER}/c-third.md",
    ]


def test_land_keeps_commits_made_while_the_push_was_failing(
    clone: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    failing_push(clone, "echo x > new.txt\ngit add new.txt\ngit commit -qm other")

    assert cn.main(["--root", str(clone), "land"]) == 1

    log = git(clone, "log", "--format=%s", "main").splitlines()
    assert log == ["other", cn.COMMIT_MESSAGE, "start"]
    assert git(clone, "status", "--porcelain") == ""
    gathering = git(clone, "rev-parse", "HEAD~1")
    assert f"git revert {gathering}" in capsys.readouterr().err


def test_land_keeps_changelog_edits_made_while_the_push_was_failing(
    clone: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    start = git(clone, "rev-parse", "HEAD")
    failing_push(clone, f"echo '- By hand.' >> {cn.CHANGELOG}")

    assert cn.main(["--root", str(clone), "land"]) == 1

    assert git(clone, "rev-parse", "HEAD") == start
    assert "- By hand." in (clone / cn.CHANGELOG).read_text()
    assert (clone / cn.FOLDER / "a-first.md").exists()
    assert "CHANGELOG.md changed meanwhile" in capsys.readouterr().err


def test_land_refuses_a_branch_a_dirty_checkout_or_an_unpushed_main(
    clone: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    land = ["--root", str(clone), "land"]
    git(clone, "switch", "-qc", "feature")
    assert cn.main(land) == 1
    assert "not feature" in capsys.readouterr().err
    git(clone, "switch", "-q", "main")

    stray = clone / "stray.txt"
    stray.write_text("x")
    assert cn.main(land) == 1
    assert "stray.txt" in capsys.readouterr().err
    assert stray.exists()

    commit_all(clone, "not pushed")
    assert cn.main(land) == 1
    assert "doesn't match origin/main" in capsys.readouterr().err
