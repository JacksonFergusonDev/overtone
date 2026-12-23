## Git workflow

- Commit and push directly to `origin/main` by default for a single, self-contained change, such as a small bug fix or an edit to `AGENTS.md`. Check the pull request criteria below before choosing this path.
- Commit completed, coherent changes autonomously using conventional commit messages.
- Push the working branch autonomously after each coherent milestone and before ending each development session. The pre-push hook runs during `git push`.
- Do not ask for approval before routine commits, pushes, refactoring, dependency changes, or other development activities.
- Never force-push, rewrite published Git history, delete remote branches, or perform destructive repository operations.
- Never bypass Git hooks, disable CI, remove failing tests, or weaken verification to make changes pass.
- When a commit changes something users can see or do in the app or CLI, add a new note file for it in [changelog.d/](changelog.d/README.md) in the same commit. Don't edit [CHANGELOG.md](CHANGELOG.md), which causes merge conflicts: `just release` gathers the notes into it. Write it for users, following the writing conventions below. Leave out internal changes such as CI, tooling, refactors, tests and contributor docs.
- Record every check that needs a human (behavior inside Serato, Rekordbox, or Traktor, listening by ear, judgment calls) in [engineering/manual-verification.md](engineering/manual-verification.md) in the same commit as the feature, so the maintainer can verify everything in one pass.
- [PROGRESS.md](PROGRESS.md) is the maintainer handoff, not a log. Update it only when current work, unresolved issues or next steps change, or at a release or milestone. Don't record routine fixes there: Git history and the changelog notes cover them. Keep longer plans in `engineering/` and link to them. Use the [engineering index](engineering/README.md) to find maintained references and design decisions.

### When to use a pull request

- Open pull requests ready for review by default. Use a draft when the work is incomplete, verification is blocked, or the maintainer requests one.
- Merge a PR only when the maintainer explicitly authorizes the merge for that PR. This also applies to enabling auto-merge or adding it to a merge queue.
- Use a PR when the change needs verification on a GitHub Actions runner beyond what the local hooks cover. Run the relevant workflows against the PR branch, trigger any manual workflows it needs, and confirm the checks passed for the latest revision before any authorized merge.
- Prefer a PR when you expect several rounds of iteration, such as debugging a tricky issue or refining a UI. Keep the intermediate commits on the branch. When authorized to merge, squash-merge the finished work into `main` as one conventional commit.
- Use a PR when the change needs a lasting explanation beyond a commit message. Record the problem, why you chose the approach, and how you verified it. Document any architectural boundaries or invariants the change affects.
- Use a PR when the diff is large or the work is complex, even if it has a single goal.

## Setup

- In a new checkout, or when a tool is missing, run `just setup` (or `scripts/setup-dev.sh` before `just` is installed). It installs the Homebrew tools, the pinned Rust toolchain, the frontend dependencies, and the Git hooks, and it is safe to rerun. `just setup --check` reports what is missing without changing anything. Do not install these by hand first.
- If `local/` has no audio files, run `just setup` (or only the download: `uv run --directory scripts --locked python fetch_free_music.py`) to fetch free, openly licensed test tracks into `local/free-music/`. The download only adds files and skips anything that already exists, so it is safe when `local/` holds a user's own clones. Use `local/music/` clones of the real library instead when they exist, and never commit downloaded audio.
- Create worktrees only in `.claude/worktrees/`, `.codex/worktrees/` or `.antigravity/worktrees/` (or the Codex app’s worktree folder or `~/.gemini/antigravity/worktrees/`), and don't clone this repository to work on it. Build folders anywhere else are never cleaned up.
- Each Git worktree has its own `target/`, filled by a hook with the third-party crates already compiled in this clone. If a worktree has none, run `scripts/worktree_target.py` before building. Never point two checkouts at one `target/`: Cargo then runs and tests the wrong checkout's code (see [worktree build folders](engineering/decisions/worktree-build-folders.md)).

### Which setup to run

- On an Apple Silicon Mac, run `just setup` (see above).
- In a Linux container, or on any Linux x86_64 or arm64 machine, run `scripts/setup-linux.sh` (`just setup-linux` once `just` is installed), then `export PATH="$HOME/.local/bin:$PATH"` so `just`, `prek`, and the newer ffmpeg are found. Add `--android` to build the Android APK, which needs `dl.google.com`. Read [platform boundary](engineering/platform-boundary.md) before claiming something is verified: Linux can't run Apple's frameworks, Metal, WKWebView, the DJ apps, or an Android emulator, so say what you could not check and add it to [engineering/manual-verification.md](engineering/manual-verification.md).

## Verification

- Run `prek install` in a new checkout or when hooks are missing. See [development setup](README.md#development) for dependencies. Run `just sync` after dependency changes so the pnpm lockfile hook can check them offline.
- Let normal `git commit` and `git push` run the checks selected by `.pre-commit-config.yaml`. Pre-commit runs formatters and quick checks, commit-msg validates the message, and pre-push runs builds, linters, type checks, and tests.
- Do not run `just ci`, its alias `just check`, or the hook checks manually as a routine step before committing or pushing. Use `just ci` for diagnosing CI discrepancies or when explicitly requested.
- Heavy checks take turns across worktrees, so a `git push` can wait several minutes for another agent's checks (it prints `Waiting for`). Run `git push` in the background or with a long timeout, and don't kill or bypass a push that is waiting. Run a whole-workspace build, lint or test outside the hooks through the same queue: `scripts/one_at_a_time.py cargo nextest run --locked --workspace`.
- If a hook fails, fix the cause and retry the Git command. If a hook edits files, review and stage the intended edits before retrying the commit. If a push failure requires a code change, commit the fix and retry the push.
- Run focused checks during development or debugging. For example, use `cargo nextest run --locked -p overtone-sync-serato` for Serato changes, `pnpm --dir app test src/App.test.tsx` for frontend changes, or `uv run --directory scripts --locked pytest -q` for the Python scripts. `uv` is a development dependency; run `uv lock --project scripts` after changing `scripts/pyproject.toml` and commit `scripts/uv.lock`.

## Autonomous execution

- Continue working through the approved [implementation roadmap](engineering/plans/implementation-roadmap.md) without requesting permission at each milestone.
- Make routine implementation and architectural decisions independently, following the decisions recorded in `engineering/decisions/`.
- Prefer completed, tested features over partially implemented features.
- Use existing libraries and established solutions where appropriate rather than unnecessarily reimplementing functionality, following the crate evaluations in [DJ software sync](engineering/decisions/dj-software-sync.md).
- Escalate only genuinely blocking ambiguities or operations that risk irreversible damage to real user audio files or live DJ software databases.

## Choosing dependencies

- Before implementing a feature that could use an external crate or package, survey the candidates: maintenance, adoption, license (must be compatible with GPL-3.0-only), MSRV, open bugs, and the alternative of writing it yourself.
- When more than one candidate is viable, compare them with spikes and benchmarks on the target machine (Apple Silicon, `aarch64-apple-darwin`) before choosing. Record the choice and the measurements in `engineering/decisions/`.
- Prefer stability and quality over development speed. App bundle size matters less than quality and capability.
- Prefer implementations that use SIMD, NEON, or other hardware acceleration when they measurably improve speed on Apple Silicon. Use `rayon` for parallel work when the batch is large enough to benefit.

## Shared code and tests

- Keep library, audio analysis, tagging, and DJ sync behavior shared by the desktop app and CLI in the Rust crates under `crates/`. Keep Tauri commands and CLI presentation in their respective entry points. When changing a CLI command that supports `--json`, keep stdout limited to the JSON payload and suppress progress output in JSON mode.
- Use fixtures and temporary directories for automated tests that write files, including `tempfile::TempDir` in Rust. Isolate test libraries, audio fixtures, and DJ databases from real user data. Never touch `~/Music`, `_Serato_`, Rekordbox `master.db`, or Traktor `collection.nml` during automated tests.
- Keep automated tests deterministic on slow, contended CI runners (especially macOS x64): pass explicit timestamps or use wide gaps (tens of seconds) instead of tight wall-clock margins against `SystemTime::now()`, synchronize threads and subprocesses with channels, barriers, or bounded polling with generous deadlines instead of fixed `sleep` calls, bind ephemeral `127.0.0.1:0` ports instead of probing a free port ahead of time, avoid sub-second wall-clock latency assertions in debug tests, use `vi.useFakeTimers()` for timer-driven frontend tests and clear store timers in teardown, and include `stdout` and `stderr` in assertion messages when subprocess checks fail.

## Scripting languages

- Put behavior that the app or CLI ships in the Rust crates, not in a script.
- Use bash for a script that mainly runs other commands in order, or that must run before the toolchain is installed. Start it with `set -euo pipefail`, keep it compatible with bash 3.2 if it runs on macOS, and keep it clean under ShellCheck.
- Use Python when a script parses structured data such as JSON or TOML, does more than simple arithmetic or list handling, decides what to delete or kill, or needs tests. Put it in `scripts/` with tests in `scripts/tests/`. A script that hooks or `just` recipes run with the system `python3` must work on Python 3.9.
- Test a bash script from pytest in `scripts/tests/`; don't add a separate shell test framework.
- Apply the same rules to inline `run:` steps in GitHub Actions workflows.
- Don't rewrite a working script only to change its language. Port it when you're already changing its logic in a way these rules cover.

## Writing conventions

- Follow the Writing section of house-style's guidelines: concrete over abstract, lead with the answer, say "you" in user docs, use bold only for labels, controls, or defined terms, and use no em dashes.
- Write the README for first-time readers, `docs/` for users completing tasks, and `engineering/` for contributors. Link compatibility and performance claims to the relevant test results or measurements.
- Never hard-wrap Markdown. Write each paragraph and list item as a single line and let the editor soft-wrap. rumdl enforces this (`.rumdl.toml`) and its pre-commit hook joins wrapped lines automatically.

## Audio files and DJ database safety

- Never modify the real music library or real DJ software data during development: `~/Music`, `~/Library/Application Support/Serato`, `~/Library/Pioneer`, and `~/Documents/Native Instruments`. Debug builds enforce this through the protected-root check (see [protected paths](engineering/decisions/architecture-and-ui.md#protected-paths)).
- For manual testing against real-world data, use the Git-ignored `local/` testing ground: `local/music/` holds APFS clones (`cp -c`) of a subset of the real library, `local/serato/` holds copies of `_Serato_` and Serato's `Library` folder, and `local/rekordbox/` holds a read-only copy of `~/Library/Pioneer/rekordbox` (including `master.db`). Open Rekordbox databases only from a further `cp -c` copy in a scratch folder, never in place. Copied `.crate` files still reference the original track paths, so only read them; write new crates under `local/`. Recreate clones with `cp -c` rather than plain copies, because the disk has little free space.
- Never auto-delete or silently overwrite user audio files based on automated quality verdicts. Spectral analysis flags suspicious tracks for human review by ear and spectrogram.
- Treat accepted library file paths as immutable after ingest. Moving files breaks cue points, loops, and beatgrids in external DJ software unless those databases are rewritten in lockstep.
- Before writing to any external DJ database or collection file (Serato `.crate`, Rekordbox `master.db`, Traktor `collection.nml`), check that the target DJ application is not running (for live databases such as `master.db` and `collection.nml`), save a timestamped backup first, and write via a temporary file plus atomic rename.
- Never use `serde` full struct roundtripping when editing Traktor `collection.nml`; use a streaming `quick-xml` passthrough patcher so unmodeled Traktor Pro 3 and 4 attributes survive unchanged.
- Do not automate musical vibe or crate assignment. Overtone automates technical checks (spectral quality, metadata hygiene, and multi-software crate sync) while leaving creative curation to the DJ.

## UI design

- Keep the desktop interface dark-first, legible, and keyboard-fast for listening and tagging workflows.
- Verify presentation at default and minimum window sizes; adapt layout instead of shrinking text.
- Keep views mounted once shown and draw cached data on first render: hide inactive tabs and sub-views instead of unmounting them, and avoid flashing loading states for local library data already in memory.
- Read the [visualizer guidelines](engineering/visualizers.md) before adding or changing a visualizer.
