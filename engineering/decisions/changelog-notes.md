# Changelog notes

Decided December 19, 2026. Each user-visible change adds a file to [`changelog.d/`](../../changelog.d/README.md), and [`scripts/changelog_notes.py`](../../scripts/changelog_notes.py) gathers the files into **Unreleased** in `CHANGELOG.md` at release.

## Why

138 of the first 287 commits on `main` edited `CHANGELOG.md`, and most added a bullet at the top of the same section. Git can't merge two insertions at the same place, so parallel and stacked pull requests conflicted there even when nothing else overlapped. Two new files with different names never conflict.

## Why a script of our own

The release script (`tauri_release.py`) needs the notes as bullets under one `## Unreleased` heading, and it dates that section itself. The existing tools write the version section themselves. towncrier and scriv were tried on December 19, 2026 on a changelog that already had bullets under that heading.

| Tool | License | What happened |
| --- | --- | --- |
| towncrier 26.9.0 | MIT | `build --version Unreleased` stops with "already produced newsfiles for this version". |
| scriv 1.8.2 | Apache-2.0 | `collect` writes a second `## Unreleased` section, above the title without an insert marker, and leaves the old bullets in the first one. |
| changie 1.27.0 | MIT | Not run. Its documentation describes a changelog merged from its own version files, and no way to add to a section kept by hand. |

All three are maintained. Using one would need a wrapper to move its output under the existing heading, plus the checks and the push to `main` below. The script does the whole job with Python's standard library.

## How a release uses it

`tauri_release.py` is pinned in the `justfile` and lives in another repository. Its preflight needs a clean checkout that matches `origin/main`, with bullets under Unreleased, so the notes have to be on `main` before it starts. `just release` therefore:

1. Writes the gathered changelog to a temporary file and runs the release script's preflight against it with `--changelog` and `--dry-run`. A used version, a dirty checkout, or a malformed note stops here, with nothing changed. `just release VERSION --dry-run` prints the notes and ends here.
2. Runs `changelog_notes.py land`, which gathers the notes, commits `docs(changelog): gather release notes`, and pushes it to `main` with the usual hooks. If the commit or push fails, it resets to the starting commit.
3. Runs the release script.

The cost is a second push, so the pre-push hooks and CI on `main` run once more per release. If the release fails after step 2, the notes stay in Unreleased and the next attempt continues from there.

In `release.yml`, the shared `verify-release.yml` workflow can only read `CHANGELOG.md` from its own checkout. The `notes` job replaces its notes in a dry run with ones that include the waiting files. For a tag, it fails if any file is still waiting, so a tag pushed by hand can't publish a release with notes missing.
