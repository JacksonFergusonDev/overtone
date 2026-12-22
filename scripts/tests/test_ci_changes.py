"""Tests for ci_changes.py, against pull request merges in temporary repositories."""

from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

import ci_changes

GRADLE = "app/src-tauri/gen/android/app/build.gradle.kts"


def git(*args: str) -> None:
    subprocess.run(["git", *args], check=True, capture_output=True)


def write(path: str, text: str) -> None:
    file = Path(path)
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(text, encoding="utf-8")


def commit() -> None:
    git("add", "-A")
    git("commit", "--allow-empty", "-m", "change")


@pytest.fixture(autouse=True)
def repo(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    # A push hook exports GIT_DIR, which would point these commands at the
    # real repository.
    for name in [name for name in os.environ if name.startswith("GIT_")]:
        monkeypatch.delenv(name)
    monkeypatch.setenv("GIT_CONFIG_GLOBAL", os.devnull)
    monkeypatch.setenv("GIT_CONFIG_NOSYSTEM", "1")
    for role in ("AUTHOR", "COMMITTER"):
        monkeypatch.setenv(f"GIT_{role}_NAME", "Test")
        monkeypatch.setenv(f"GIT_{role}_EMAIL", "test@example.com")
    monkeypatch.chdir(tmp_path)
    git("init", "-b", "main")
    write("crates/core/src/lib.rs", "// a library\n")
    write(GRADLE, "// gradle\n")
    commit()


def merge_pull_request(changes: dict[str, str]) -> None:
    """Leave HEAD at the merge commit GitHub checks out for a pull request."""
    git("switch", "-c", "pr")
    for path, text in changes.items():
        write(path, text)
    commit()
    git("switch", "main")
    # The base moving on must not count as part of the pull request.
    write("Cargo.lock", "moved on\n")
    commit()
    git("merge", "--no-ff", "pr", "-m", "merge")


def output_of(monkeypatch: pytest.MonkeyPatch, tmp_path: Path, event: str) -> str:
    output = tmp_path / "output"
    monkeypatch.setenv("GITHUB_EVENT_NAME", event)
    monkeypatch.setenv("GITHUB_OUTPUT", str(output))
    ci_changes.main()
    return output.read_text(encoding="utf-8")


@pytest.mark.parametrize(
    "path",
    [
        GRADLE,
        "scripts/gradle/maven-mirror.init.gradle",
        ".github/workflows/android.yml",
        "docs/guide.md",
        "engineering/decisions/ffmpeg.md",
        "changelog.d/note.md",
        "README.md",
    ],
)
def test_android_or_documentation_pull_request_skips(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, path: str
) -> None:
    merge_pull_request({path: "changed\n"})
    assert output_of(monkeypatch, tmp_path, "pull_request") == "native=false\n"


@pytest.mark.parametrize(
    "path",
    [
        "Cargo.toml",
        "app/package.json",
        "app/src-tauri/tauri.conf.json",
        "scripts/android.sh",
        "crates/audio/README.md",
        ".github/workflows/ci.yml",
        ".github/workflows/android.yml.bak",
    ],
)
def test_any_other_file_runs_every_job(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, path: str
) -> None:
    merge_pull_request({GRADLE: "changed\n", path: "changed\n"})
    assert output_of(monkeypatch, tmp_path, "pull_request") == "native=true\n"


def test_moving_a_file_into_the_android_folder_runs_every_job(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    git("switch", "-c", "pr")
    git("mv", "crates/core/src/lib.rs", "app/src-tauri/gen/android/lib.rs")
    commit()
    git("switch", "main")
    git("merge", "--no-ff", "pr", "-m", "merge")
    assert output_of(monkeypatch, tmp_path, "pull_request") == "native=true\n"


def test_an_empty_pull_request_runs_every_job(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    merge_pull_request({})
    assert output_of(monkeypatch, tmp_path, "pull_request") == "native=true\n"


@pytest.mark.parametrize("event", ["push", "workflow_dispatch"])
def test_other_events_run_every_job(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, event: str
) -> None:
    merge_pull_request({GRADLE: "changed\n"})
    assert output_of(monkeypatch, tmp_path, event) == "native=true\n"
