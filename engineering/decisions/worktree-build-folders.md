# Worktree build folders

Decided December 18, 2026. This records why each Git worktree has its own Cargo `target/`, and how that stays fast and small. The code is [`scripts/worktree_target.py`](../../scripts/worktree_target.py).

## The problem

Agents work in parallel in `.claude/worktrees/`. With a plain `target/` each, every new worktree compiled the whole app, and old folders piled up to about 80 GB in a day. So for a few days an untracked `.claude/.cargo/config.toml` pointed every worktree at the main checkout's `target/`.

That gave checkouts each other's code. Cargo names a workspace crate's build by its path inside the workspace, which is the same in every worktree, and then only checks that no source file is newer than the build. If another worktree built after your last edit, Cargo reuses its build as yours. It compares no content, size, or absolute path.

Checked with the pinned Cargo 1.100.1:

- With `overtone-apple-helper`, worktree A had a failing test and worktree B didn't. After B built, `cargo test` in A compiled nothing and reported 14 passed. After `touch` on A's files, the same command failed.
- In a small test workspace, the same happened to libraries, binaries, proc macros, build scripts with `rerun-if-changed`, `include_str!` files, and `cargo clippy -- -D warnings`. A pre-push check could therefore pass on another worktree's code.
- `just dev` in the main checkout ran an `overtone-core` compiled in a worktree, with that worktree's path in `env!("CARGO_MANIFEST_DIR")`. It didn't find the Apple helper, so Music Understanding was off.

CI was never affected: each job builds in its own checkout.

## Decision

- **Each worktree builds into its own `target/`**, so Cargo only compares a worktree's files with its own builds, and worktrees can build at the same time.
- **A new `target/` starts with compiled third-party crates**, copied as APFS clones from the most complete build folder in the clone. Clones share disk blocks until one side changes them. Third-party crates come from a registry or a Git commit, so their builds are the same for every worktree.
- **Overtone's own crates are never copied.** Cargo has nothing of another checkout's to reuse, whatever the file times are. Copying them and marking the sources as changed would also be correct, but they are 87% of the files, and they get recompiled anyway.
- **Idle build folders are removed** after 12 hours without a build or Git activity, or 2 hours when less than 20 GB is free. Only folders in `.claude/worktrees/` are removed, never the main checkout's or one that Cargo has locked. The folder is renamed first, and deleted in the background.
- **Hooks run the script**: Claude Code's `SessionStart`, and Git's `post-checkout` (which `git worktree add` fires) and `pre-push`.

## Measurements

On an M3 with macOS 27.2.1, while other agents were building (load average 30 to 200, so compile times are rough):

| Step | Time |
| --- | --- |
| Copy the whole `debug/` folder, file by file (`cp -cR`, 162,000 files) | 26 s |
| Copy the whole `debug/` folder with one `clonefile` call (216,000 files) | 11 s |
| Copy only third-party crates (15,000 files) | about 1 s |
| Remove an idle folder, as the hook sees it | under 0.1 s |
| `cargo clippy --workspace --all-targets` from an empty `target/` | 32 min |
| The same in a filled worktree | 28 to 54 s |
| `cargo test --workspace --no-run` in a filled worktree | 145 s |

- The filled worktree compiled no third-party crates, also with the folder it was copied from moved away, so a clone doesn't depend on its source.
- A filled `target/` takes under 100 MB at first. Running both pre-push checks adds 6.3 GB: about 2.3 GB of incremental data, and the rest Overtone's own crates, tests, and examples. That is the disk cost per active worktree, and why idle ones are removed.
- The copy doesn't wait for a build that is using the source folder. Cargo empties a unit's fingerprint when it starts compiling and writes it at the end (observed on 1.100.1), so the script drops units whose fingerprint changed during the copy, and Cargo recompiles any that were incomplete.

## Alternatives

- **Keep sharing, and compare content** (`-Z checksum-freshness`): correct in the test workspace, but unstable, and worktrees would keep replacing each other's builds.
- **`build.build-dir` with `{workspace-path-hash}`**: stable, but each worktree compiles every dependency.
- **A different `codegen-units` per worktree in one shared folder**: separates workspace crates and shares the rest, but every Cargo call needs the right environment variable, and final binaries still overwrite each other.
- **sccache**: not tested. It saves compile time, but not the disk that each `target/` uses.

## Limits

- Only macOS clones. On Linux, or when the worktree is on another volume, a new `target/` starts empty.
- If every build folder is gone, for example after `cargo clean` with no other worktree, the next build compiles everything once.
- The copy only recognizes the `build/<package>/<hash>/` layout of the pinned Cargo. If a later version changes it, worktrees compile everything rather than reuse something wrong.
- Android and other `--target` builds aren't copied.
