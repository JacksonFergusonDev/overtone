# Worktree build folders

Decided December 18, 2026, and extended December 21 with the seed, pruning, and the location check. This records why each Git worktree has its own Cargo `target/`, and how that stays fast and small. The shared implementation now lives in `ci-cd-release-infrastructure` (`scripts/worktree_target.py` and the `worktree-target` hook).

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
- **A new `target/`, in any checkout, starts with compiled third-party crates**, and a profile with less than half of them is replaced, copied as APFS clones from the most complete build folder in the clone. Clones share disk blocks until one side changes them. Third-party crates come from a registry or a Git commit, so their builds are the same for every worktree.
- **Overtone's own crates are never copied.** Cargo has nothing of another checkout's to reuse, whatever the file times are. Copying them and marking the sources as changed would also be correct, but they are 87% of the files, and they get recompiled anyway.
- **A seed keeps one build folder's third-party crates** in `.git/worktree-seed/`, replaced when the most complete folder has been built since and has at least half as many, and dropped when `rust-toolchain.toml` changes. Without it there was nothing to copy once `cargo clean` had emptied the main checkout and idle worktrees had lost their folders.\n- **Builds are never merged.** Two builds of a crate can have the same folder name and different contents, and mixing folders failed with `E0460` (found possibly newer version of crate). A new or mostly empty profile gets one folder's copy.\n- **Android builds are kept apart.** On a Mac, `scripts/android.sh` builds into `target/android/`, which has a seed of its own (`.git/worktree-seed-android/`) and is copied like `target/`. A `--target` build links against host crates such as proc macros, so its host and phone crates must come from one folder, and in a folder of their own they can be replaced without touching `just dev`'s. Linux, including CI, still builds into `target/`.
- **Old builds are pruned.** Cargo never deletes them. When Overtone's own builds and incremental data in a folder pass 15 GB (6 GB when less than 20 GB is free), the ones compiled longest ago are removed until two thirds of the limit is left, sparing the last hour's. Third-party crates stay. A pruned unit that was still current is compiled again.
- **Worktrees have fixed places:** `.claude/`, `.codex/` and `.antigravity/` in the main checkout, the Codex app's `~/.codex/worktrees/`, and Antigravity's `~/.gemini/antigravity/worktrees/`. Git can't forbid a location, so the `post-checkout` hook fails when a worktree is created elsewhere. The worktree still exists; the error tells the agent to move it.
- **Idle build folders are removed** after 12 hours without a build or Git activity, or 2 hours when less than 20 GB is free. Only worktrees' folders in those places are removed, never the main checkout's or one that Cargo has locked. The folder is renamed first, and deleted in the background.
- **Hooks run the script**: Claude Code's `SessionStart`, and Git's `post-checkout` (which `git worktree add` fires) and `pre-push`, and the `just` recipes that build, which covers a build right after `cargo clean`.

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
- `just dev` builds the app alone, which resolves different features than a workspace build, so it only reuses crates if the copied folder has run it.
- The seed only holds what existed at a run. A build followed by `cargo clean` with no run in between leaves nothing behind.
- Third-party crates of old dependency versions stay in a build folder until it is deleted.
- The location check doesn't see separate clones of the repository, or a new clone, which has no hooks. `AGENTS.md` tells agents not to make them.
- The copy only recognizes the `build/<package>/<hash>/` layout of the pinned Cargo. If a later version changes it, worktrees compile everything rather than reuse something wrong.
- Other `--target` builds aren't copied. Gradle's output in `app/src-tauri/gen/android/app/build` isn't either, and nothing removes it.
- Host crates that `just dev` and Android both need are compiled and stored once for each.
