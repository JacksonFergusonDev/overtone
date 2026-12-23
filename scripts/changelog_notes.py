#!/usr/bin/env python3
"""Keep unreleased changelog notes in one file per change, and gather them.

    scripts/changelog_notes.py check               # report malformed note files
    scripts/changelog_notes.py check --none-left   # also fail if any note is waiting
    scripts/changelog_notes.py gather              # move the notes into CHANGELOG.md
    scripts/changelog_notes.py gather --dry-run    # print Unreleased as it would be
    scripts/changelog_notes.py gather --output F   # write that CHANGELOG.md to F instead
    scripts/changelog_notes.py land                # gather, commit, and push main

A note file in changelog.d/ holds Markdown bullets. Gathering puts them above
the bullets already under Unreleased, in file name order, and deletes the files.
changelog.d/README.md has the format, and
engineering/decisions/changelog-notes.md the reasons.

`just release` previews with `gather --output`, then runs `land`. The commit
hook and CI run `check`.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

FOLDER = "changelog.d"
CHANGELOG = "CHANGELOG.md"
README = "README.md"
COMMIT_MESSAGE = "docs(changelog): gather release notes"

NAME = re.compile(r"[a-z0-9]+(?:-[a-z0-9]+)*\.md")
BULLET = re.compile(r"(?: {2})*- \S")
LINK = re.compile(r"\]\(\s*<?([^)\s>]*)")
WEB_LINK = re.compile(r"(?:https?://|mailto:)")
UNRELEASED = re.compile(r"^## Unreleased\n", re.MULTILINE)
NEXT_SECTION = re.compile(r"^## ", re.MULTILINE)


class NotesError(ValueError):
    """The notes can't be gathered, with an explanation for the person running it."""


def problems_in(text: str) -> list[str]:
    """Say what is wrong with a note file's text."""
    if not text.strip():
        return ["is empty. Write at least one bullet, or delete the file"]
    found = []
    first = True
    for number, line in enumerate(text.splitlines(), start=1):
        if not line.strip():
            continue
        if not BULLET.match(line) or (first and line.startswith(" ")):
            found.append(
                f'line {number} isn\'t a bullet. Start it with "- " and keep each bullet on one line'
            )
        first = False
        for target in LINK.findall(line):
            inside_repo = target.startswith("../") and not target.startswith("../../")
            if not inside_repo and not WEB_LINK.match(target):
                found.append(
                    f'line {number} links to "{target}". Link to a file in the repository as ../docs/export.md, or use a full URL'
                )
    return found


def read_notes(root: Path) -> dict[Path, str]:
    """Return each note file's text in the order the notes are gathered."""
    folder = root / FOLDER
    notes: dict[Path, str] = {}
    wrong = []
    entries = sorted(folder.iterdir(), key=lambda path: path.name)
    for path in entries:
        if path.name in {README, ".DS_Store"}:
            continue
        where = f"{FOLDER}/{path.name}"
        if not path.is_file() or not NAME.fullmatch(path.name):
            wrong.append(
                f"{where} isn't a note file. Name notes like quick-double-waveform.md"
            )
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            wrong.append(f"{where} isn't UTF-8 text")
            continue
        wrong += [f"{where} {problem}" for problem in problems_in(text)]
        notes[path] = text
    if wrong:
        raise NotesError("\n".join(wrong))
    return notes


def bullets(text: str) -> list[str]:
    """Return a note's bullets as they read from CHANGELOG.md, one folder up."""
    lines = [line.rstrip() for line in text.splitlines() if line.strip()]
    return [re.sub(r"(\]\(\s*<?)\.\./", r"\1", line) for line in lines]


def gathered(changelog: str, notes: dict[Path, str]) -> tuple[str, str]:
    """Return the changelog with the notes added, and its Unreleased section's body."""
    heading = UNRELEASED.search(changelog)
    if heading is None:
        raise NotesError(f"{CHANGELOG} has no ## Unreleased section")
    following = NEXT_SECTION.search(changelog, heading.end())
    end = following.start() if following else len(changelog)
    existing = changelog[heading.end() : end].strip()
    new = "\n".join(line for text in notes.values() for line in bullets(text))
    body = "\n".join(part for part in (new, existing) if part)
    if not new:
        return changelog, body
    rest = changelog[end:]
    section = f"\n{body}\n" + ("\n" if rest else "")
    return changelog[: heading.end()] + section + rest, body


def read_changelog(root: Path) -> str:
    return (root / CHANGELOG).read_text(encoding="utf-8")


def gather(root: Path) -> list[Path]:
    """Move every note into CHANGELOG.md and return the files that were deleted."""
    notes = read_notes(root)
    if not notes:
        return []
    updated, _ = gathered(read_changelog(root), notes)
    (root / CHANGELOG).write_text(updated, encoding="utf-8")
    for path in notes:
        path.unlink()
    return list(notes)


def git(root: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", *args], cwd=root, capture_output=True, text=True, check=False
    )
    if result.returncode:
        detail = (result.stderr or result.stdout).strip()
        raise NotesError(f"git {' '.join(args)} failed: {detail}")
    return result.stdout.strip()


def undo_gathering(
    root: Path, start: str, commit: str | None, notes: list[Path], changelog: str
) -> None:
    """Take back what `land` did, keeping what anyone else did meanwhile.

    `commit` is the gathering commit if it was made, and `changelog` the text
    that was written to CHANGELOG.md.
    """
    head = git(root, "rev-parse", "HEAD")
    branch = git(root, "rev-parse", "--abbrev-ref", "HEAD")
    if branch != "main" or head != (commit or start):
        how = (
            f"git revert {commit}"
            if commit
            else f"git restore --source {start} --staged --worktree -- {CHANGELOG} {FOLDER}"
        )
        print(
            f"The checkout moved on meanwhile, so nothing was undone. To undo the gathering on main: {how}",
            file=sys.stderr,
        )
        return
    if commit:
        # Moves main only if it is still at the commit. The files stay.
        git(root, "update-ref", "refs/heads/main", start, commit)
    path = root / CHANGELOG
    edited = path.is_file() and path.read_text(encoding="utf-8") != changelog
    names = [str(note.relative_to(root)) for note in notes]
    git(root, "restore", "--source", start, "--staged", "--", CHANGELOG, *names)
    # A note file that is there again was written by someone else.
    files = [name for name in names if not (root / name).exists()]
    if not edited:
        files.append(CHANGELOG)
    if files:
        git(root, "restore", "--worktree", "--", *files)
    print(f"Nothing gathered: main is back at {start[:8]}", file=sys.stderr)
    if edited:
        print(
            f"{CHANGELOG} changed meanwhile, so it was left alone. Take the gathered notes out of it before you gather again",
            file=sys.stderr,
        )


def land(root: Path) -> None:
    """Gather the notes in one commit on main and push it, or leave main as it was."""
    if not read_notes(root):
        print("No notes to gather.")
        return
    branch = git(root, "rev-parse", "--abbrev-ref", "HEAD")
    if branch != "main":
        raise NotesError(f"Gather the notes from main, not {branch}")
    if dirty := git(root, "status", "--porcelain"):
        raise NotesError(f"Commit these changes first:\n{dirty}")
    git(root, "fetch", "--quiet", "origin", "main")
    start = git(root, "rev-parse", "HEAD")
    if start != git(root, "rev-parse", "origin/main"):
        raise NotesError("main doesn't match origin/main. Pull or push first")
    notes = read_notes(root)
    updated, _ = gathered(read_changelog(root), notes)
    commit = None
    try:
        gather(root)
        git(root, "add", "--all", "--", CHANGELOG, *(str(note) for note in notes))
        # Both run the Git hooks, so show their output.
        subprocess.run(
            ["git", "commit", "--quiet", "-m", COMMIT_MESSAGE], cwd=root, check=True
        )
        commit = git(root, "rev-parse", "HEAD")
        subprocess.run(
            ["git", "push", "origin", "HEAD:refs/heads/main"], cwd=root, check=True
        )
    except BaseException:
        # The hooks can take minutes, and others may work here meanwhile.
        undo_gathering(root, start, commit, list(notes), updated)
        raise
    print(f"Gathered and pushed {len(notes)} note file(s).")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Check and gather the changelog notes in changelog.d/."
    )
    parser.add_argument(
        "--root", type=Path, default=Path(__file__).resolve().parent.parent
    )
    commands = parser.add_subparsers(dest="command", required=True)
    check = commands.add_parser("check", help="report malformed note files")
    check.add_argument(
        "--none-left", action="store_true", help="also fail if any note is waiting"
    )
    gather_command = commands.add_parser("gather", help="move notes into CHANGELOG.md")
    where = gather_command.add_mutually_exclusive_group()
    where.add_argument(
        "--dry-run",
        action="store_true",
        help="print the Unreleased notes and change nothing",
    )
    where.add_argument(
        "--output",
        type=Path,
        help="write the new changelog here and leave the repository alone",
    )
    commands.add_parser("land", help="gather, commit, and push main")
    args = parser.parse_args(argv)
    root: Path = args.root

    try:
        if args.command == "land":
            land(root)
        elif args.command == "check":
            notes = read_notes(root)
            if args.none_left and notes:
                names = "\n".join(f"{FOLDER}/{path.name}" for path in notes)
                raise NotesError(
                    f"These notes aren't in {CHANGELOG} yet. Run `just gather-notes` first:\n{names}"
                )
        elif args.dry_run or args.output:
            updated, body = gathered(read_changelog(root), read_notes(root))
            if args.output:
                args.output.write_text(updated, encoding="utf-8")
            else:
                print(body)
        else:
            files = gather(root)
            print(f"Gathered {len(files)} note file(s) into {CHANGELOG}.")
    except (OSError, NotesError, subprocess.CalledProcessError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
