#!/usr/bin/env python3
"""Say whether a CI run needs the macOS, Linux and home server jobs.

A pull request that changes only Android packaging or documentation can't affect
them: android.yml checks the first, and the repository checks job the second.
Every other event runs every job.

Run it in a pull request's merge commit, checked out with its first parent
(`fetch-depth: 2`). It writes `native=true` or `native=false` to the file
named by GITHUB_OUTPUT.
"""

from __future__ import annotations

import os
import subprocess
from pathlib import Path

# Paths that no macOS, Linux or server job reads. A name ending in "/" is a folder.
# Anything not listed here runs every job, so add a path only when no macOS,
# Linux or server build or test can read it.
NOT_NATIVE = (
    # Android packaging
    "app/src-tauri/gen/android/",
    "scripts/gradle/",
    ".github/workflows/android.yml",
    # Documentation
    "docs/",
    "engineering/",
    "changelog.d/",
    "AGENTS.md",
    "CLAUDE.md",
    "PROGRESS.md",
    "README.md",
)


def is_not_native(path: str) -> bool:
    return any(
        path.startswith(entry) if entry.endswith("/") else path == entry
        for entry in NOT_NATIVE
    )


def changed_paths() -> list[str]:
    """List what the pull request changes against its base branch."""
    # --no-renames lists both ends of a move, so moving a file into an Android
    # folder still counts as removing it from where it was.
    out = subprocess.run(
        ["git", "diff", "--name-only", "--no-renames", "-z", "HEAD^1", "HEAD"],
        check=True,
        stdout=subprocess.PIPE,
    ).stdout
    return [os.fsdecode(path) for path in out.split(b"\0") if path]


def needs_native(event: str) -> bool:
    if event != "pull_request":
        return True
    paths = changed_paths()
    for path in paths:
        if not is_not_native(path):
            print(f"Running every job: the pull request changes {path}")
            return True
    # An empty diff says nothing about what changed, so it skips nothing.
    if not paths:
        return True
    print(
        "Skipping the macOS, Linux and server jobs: "
        "only Android packaging or documentation changed."
    )
    return False


def main() -> None:
    native = needs_native(os.environ["GITHUB_EVENT_NAME"])
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
        output.write(f"native={str(native).lower()}\n")


if __name__ == "__main__":
    main()
