# Test runner and dependency checks

Decided December 18, 2026. The Rust tests run under cargo-nextest, and CI and the pre-push hook run cargo-deny on the dependency tree.

## cargo-nextest

`just test`, the pre-push hook, and the native CI job run `cargo nextest run --locked --workspace`. nextest skips doctests, so each of them follows with `cargo test --locked --workspace --doc`.

- **Why.** Every test runs in its own process, so global state such as the bundled SQLCipher and Core ML model handles can't leak between tests. A test that hangs is stopped instead of stalling the run (`slow-timeout` in `.config/nextest.toml`), and the `ci` profile retries a failure twice and reports a test that passed on retry as flaky, so slow shared runners stop failing a build on timing alone without hiding the flake.
- **Speed.** Three alternating runs on an otherwise idle M3, December 19, 2026, with everything already built: `cargo test --locked --workspace` took 68.7 to 78.5 seconds, and nextest plus the doctest step took 29.3 to 31.6 seconds. Both passed 1,392 tests and skipped 10. The workspace has no doctests today, so that step is only a guard for the first one. Under heavy load from other builds, nextest once took 186 seconds.
- **CI.** A manual run of every job on this branch passed with nextest on macOS arm64 and x64 and Linux arm64 and x64, with no test reported flaky. The TypeScript bindings came out unchanged.
- **Run one test crate.** `cargo nextest run --locked -p overtone-sync-serato`. Add `--profile ci` to see the retry behavior.

## Taking turns

Decided December 21, 2026. Agents push from several worktrees, and each push ran the whole suite at the same time as the others. On a 16 GB M3 that froze apps. Measured per check, with third-party crates built:

| Check | Peak memory |
| --- | --- |
| Compile the tests | 3.7 to 4.3 GB |
| Run the tests | 2.7 to 3.4 GB |
| `cargo clippy` | 1.3 GB |
| `vitest` | 1.9 GB |

Each of them also uses all eight cores, so two pushes at once finish no sooner than one after the other, and three or four don't fit in memory.

- **One heavy check at a time.** The hooks and `just` recipes that build or test run through [`scripts/one_at_a_time.py`](../../scripts/one_at_a_time.py), which holds a lock in the shared `.git/` folder and runs the command under `nice`. The turn is per check, not per push, so pushes interleave. The system drops the lock when the process ends, so it can't go stale.
- **Not `taskpolicy -c utility`.** On an idle machine it made the tests about 10% slower and `nice` cost nothing. While other builds were running, one run took 172 seconds. A starved check keeps everyone else waiting.
- **Only what a push can affect.** Clippy and the Rust tests are skipped when every pushed file is one no Rust build or test reads (frontend sources, documentation, Python scripts, workflows). The list names what to skip, so a new folder runs everything. `vitest` runs when `app/` changes. The frontend build always runs, because the desktop crate embeds `app/dist`. CI still runs every check on `main`. A push that only deletes files may skip a local check, because the hook runner doesn't pass on deleted files.
- **Limits.** Commands that agents run directly, such as `cargo nextest run -p`, don't take a turn unless they use the script. A clone elsewhere has its own lock.

## Slow tests

`nextest.toml` starts the longest tests first. `a_scan_asked_for_during_an_audit_does_not_wait_for_it` took 65 to 101 seconds in CI where there is no Core ML, about 65 of them after every other Linux test had finished. It now audits 4 tracks there instead of 12, which still takes many seconds longer than the scan it has to outlast.

## CI on main

Pushes to `main` queue instead of each getting a run: the one in progress finishes, and only the newest waiting one starts. On December 21, 2026, nine pushes within 47 minutes held the macOS runners until jobs waited up to 62 minutes. The cost is that a commit in the middle of a burst has no run of its own. To check one, push it to a branch and run `gh workflow run ci.yml --ref BRANCH`. Releases still run every check on the tagged commit.

The native jobs cache the ffmpeg they test with, keyed by a hash of `build-ffmpeg.sh`. Building it took 1 to 5 minutes of every job. Releases build their own.

Every native job caches only its dependencies, about 1 GB each, and saves them only when the toolchain or `Cargo.lock` changes ([PR 189](https://github.com/JacksonFergusonDev/overtone/pull/189)). macOS arm64 used to cache its whole `target/`, 3.5 to 4.9 GB, on every push to `main`. The new copy was saved before the old one was pruned, which passed GitHub's 10 GB limit, so GitHub evicted other caches, usually Linux x64's, and that job then took 20 to 23 minutes instead of 7. The cost is that macOS arm64 compiles Overtone's own crates on each run, about 4 minutes more.

## cargo-deny

`deny.toml` enforces three things:

- **Licenses.** Every dependency must carry a license compatible with GPL-3.0-only. The allowlist holds the permissive licenses the tree uses today, plus MPL-2.0 (symphonia). A new license fails the check until someone reads it and adds it.
- **Advisories.** A RustSec advisory against a locked crate fails the check. Yanked crates only warn.
- **Sources.** Crates come from crates.io only; a git or alternate-registry dependency fails.

The check runs against the six targets the app ships for, so a platform-specific dependency can't slip past a check on one machine. The pre-push hook runs the offline part (`licenses bans sources`) when `Cargo.toml`, `Cargo.lock` or `deny.toml` changes. CI and `just deny` also check advisories, which need the network to fetch the advisory database.

The headless-crate ALSA check in `ci.yml` stays a `cargo tree` grep. cargo-deny can ban a crate, but not for one feature combination of one package.
