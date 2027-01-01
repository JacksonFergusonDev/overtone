# Scripts

`scripts/` holds development and measurement tooling. Anything shipped to users lives in the Rust crates, not here.

## Python toolchain

`scripts/pyproject.toml` and `scripts/uv.lock` pin ruff, mypy, and pytest for the Python files, and ShellCheck (through `shellcheck-py`) for the shell scripts. Run them with [uv](https://docs.astral.sh/uv/), from the repository root:

```bash
uv run --directory scripts --locked ruff format --check .
uv run --directory scripts --locked ruff check .
uv run --directory scripts --locked --exact mypy
uv run --directory scripts --locked pytest -q
uv run --project scripts --locked shellcheck $(git ls-files '*.sh')
```

The last command uses `--project` so that the file names stay relative to the repository root.

Pre-commit runs `uv lock --check`, ruff format, ruff check, and ShellCheck on commit, and mypy and pytest on push. CI runs ShellCheck and the four Python commands in the repository checks job. `just fmt-check`, `just lint`, `just typecheck`, and `just test` include them.

## The Core ML converters

`convert-lossprint-coreml.py` and `convert-beat-this-coreml.py` each have an opt-in uv dependency group in `scripts/pyproject.toml`, `lossprint` and `beat-this`, locked in `scripts/uv.lock`. They carry the converters' exact pins (both use torch 2.15.0, but numpy 2.5.5 against 2.2.6; the Beat This! converter documents why it needs the older NumPy in its header), so the groups conflict and are declared as such under `[tool.uv] conflicts`. `default-groups = ["dev"]` keeps the ML stacks out of a plain `uv sync` and out of the hooks and CI, which only install ruff, mypy, pytest, and ShellCheck. The groups apply to Python 3.12 on Apple silicon macOS, which is where Core ML conversion runs.

```bash
uv run --directory scripts --locked --group lossprint python convert-lossprint-coreml.py [path/to/model.onnx]
uv run --directory scripts --locked --group beat-this python convert-beat-this-coreml.py
```

Both write to `crates/audio/models/` and `SHA256SUMS`. The first run downloads torch and the other packages; uv caches them. Lock-file transitive dependencies are pinned too, so a rerun uses the same versions the models were checked with.

Running a converter installs its group into `scripts/.venv`, so mypy runs with `--exact`, which removes the packages that are not in the default groups first, so it sees the `dev` environment, which has no coremltools, torch, onnx, or numpy, so those imports are untyped (`ignore_missing_imports` in `scripts/pyproject.toml`). The files keep their hyphenated names because they are run as commands and never imported.

The converters are not tested in CI: they need Xcode, a network download, and minutes of CPU, and their output is verified by the Rust tests and `crates/audio/models/SHA256SUMS`.

## The `umxhq` ONNX export

`export_umxhq_onnx.py` exports the four Open-Unmix `umxhq` stems to the fixed 20 s ONNX files that cross-platform Track maps download from the `models-umxhq-v1` release. Its opt-in `umxhq` group pins the same torch 2.15.0 stack as `lossprint`, plus torchaudio, `openunmix`, and `blake3`, and conflicts with `beat-this`.

```bash
uv run --directory scripts --locked --group umxhq python export_umxhq_onnx.py --check /tmp/umxhq
```

The export is deterministic, but the bytes depend on the torch version: every torch release tried from 2.7.0 to 2.16.0 writes different bytes from the same weights, and only 2.15.0 on Apple silicon macOS matches the BLAKE3 hashes pinned in `crates/audio/src/analysis/activity.rs`. `--check` exits non-zero unless all four match. The **Track map models** workflow runs it that way before publishing (see [releasing](releasing.md#track-map-models)). It has an underscore name because `tests/test_export_umxhq_onnx.py` imports it to check that it reads all four pins from `activity.rs`; torch and `openunmix` are imported only inside the export.

## Contributor setup

`setup-dev.sh` gets a fresh checkout ready for development: `just setup`, or `scripts/setup-dev.sh` before `just` is installed. It is bash because it runs before uv, Rust, or a current Python exist, and it sticks to what macOS's bash 3.2 supports. It assumes macOS with Homebrew and the Command Line Tools, checks for both first, and stops with the fix if either is missing (it never installs Homebrew, which needs your password, and never uses sudo).

`setup-dev.sh` and `setup-linux.sh` both source `setup-common.sh`, which holds their messages, the Rust toolchain and Git hook steps, and the summary, so neither script works when copied out of the checkout on its own.

In order, it installs any missing Homebrew packages (rustup, just, pnpm, uv, prek, ffmpeg, cargo-nextest and cargo-deny for the hooks, CMake, NASM, and pkgconf for `build-ffmpeg.sh`, Spek, and Node when nothing else provides it), installs the Rust toolchain pinned in `rust-toolchain.toml`, runs `just sync`, runs `prek install`, runs the `worktree-target` hook, and runs `fetch_free_music.py` if `local/` has no audio. Each step reports success, a warning, or a failure with the command to retry, and later steps still run after a failure that doesn't block them. It exits non-zero if anything needs attention and is safe to rerun.

- **Options.** `--check` reports what is missing and changes nothing. `--skip-music`, `--music-count N`, and `--skip-optional` trim it. `--android` also runs `scripts/android.sh setup` (several GB), and with `--check` it lists the Android pieces that are missing (`scripts/android.sh check`).
- **PATH.** It puts Homebrew's `bin` and keg-only rustup ahead of your PATH for its own run, and warns if your shell would pick a different pnpm (a Volta or npm copy that can't switch to the pinned version). It prints the line to add to `~/.zshrc` and never edits your shell configuration.
- **What a new dependency needs.** When you add a tool contributors must have, add it to `REQUIRED_FORMULAE` in the script, and mention it in the README's manual list.

## Changelog notes

`changelog_notes.py` checks the note files in `changelog.d/` and gathers them into `CHANGELOG.md`. `just release` and `just gather-notes` run it, and so do the commit hook and CI (`check`). It uses only Python's standard library. [Changelog notes](decisions/changelog-notes.md) has the reasons and how it fits into a release.

## Actions cache check

`check_actions_caches.py`, in [`ci-cd-release-infrastructure`](https://github.com/JacksonFergusonDev/ci-cd-release-infrastructure), fails when a Rust cache that should be on `main` is missing, or when the repository's caches pass 9.5 GB of GitHub's 10 GB. The **Cache health** workflow runs it through the shared `cache-health.yml` daily and on demand, and the failed run's notification is the alert. The workflow passes `--repair`, which starts CI or the Android build on `main` to save a missing cache again, without publishing an Android prerelease. It doesn't start a workflow that is already running or that it started in the last 3 days: a cache lost again that soon means the repository is too full to hold them all. A missing cache only fails when the job that saves it passed on `main` in the last 7 days, the time GitHub keeps an unused cache, and high usage only warns while CI or Android runs on `main` are unfinished. It checks once a day, so it misses a cache that was evicted and saved again in between. Add a target to `.github/workflows/cache-health.yml` when you add a cached build job. To run it on demand: `gh workflow run cache-health.yml`.

## Worktree build folders

`worktree_target.py`, in [`ci-cd-release-infrastructure`](https://github.com/JacksonFergusonDev/ci-cd-release-infrastructure), gives each Git worktree its own Cargo `target/`, starting with the third-party crates already compiled elsewhere in the clone, removes the build folders of idle worktrees, prunes old builds from large ones, and reports worktrees created outside the agent folders. The `worktree-target` hook runs it, so you rarely need to; `just build-cache` runs it by hand. `--status` lists the build folders with when they were last used and two sizes (what `du` would report, and the part no APFS clone shares, which is the least that deleting the folder frees), and `--all` fills every worktree that has none. `setup-dev.sh --check` prints that status. [Worktree build folders](decisions/worktree-build-folders.md) has the reasons and measurements.

## Taking turns with heavy checks

`one_at_a_time.py COMMAND`, in [`ci-cd-release-infrastructure`](https://github.com/JacksonFergusonDev/ci-cd-release-infrastructure), runs a command under `nice`, after waiting for any other command started the same way in this clone. The pre-push hooks that build or test, `just lint`, and `just test` use it, so pushes from several worktrees don't run the whole suite at once. Run your own command through it with `just in-turn COMMAND`. The recipes download the pinned script with uv, so they need a network connection. [Test runner and dependency checks](decisions/test-runner-and-dependency-checks.md#taking-turns) has the measurements.

## Linux setup

`setup-linux.sh` is the Linux counterpart of `setup-dev.sh`, for agents in Linux containers and contributors on Debian or Ubuntu: `just setup-linux`, or `scripts/setup-linux.sh` before `just` is installed. It uses root or passwordless sudo for apt only. What a Linux machine can and can't verify is in [platform boundary](platform-boundary.md).

- **What it installs.** The apt libraries in `APT_PACKAGES` (ALSA, libclang, WebKitGTK, a software Vulkan driver, xvfb), `just` and `prek` through `uv tool install`, cargo-nextest and cargo-deny, Go 1.27.5 from dl.google.com when the installed Go is older (prek builds the gitleaks and actionlint hooks from source, and otherwise downloads Go from go.dev, which sandboxes often block), a static ffmpeg from the `imageio-ffmpeg` wheel, the pinned Rust toolchain, the locked frontend dependencies, and the Git hooks. It checks for uv, node, pnpm, and rustup but doesn't install node, pnpm, or rustup.
- **ffmpeg.** Ubuntu 24.04 ships ffmpeg 6.1, which fails two integrity-check tests, so the script links a static ffmpeg 9 at `~/.local/bin/ffmpeg`. Put `~/.local/bin` first in PATH, or set `OVERTONE_FFMPEG`. If `~/.local/bin` already has an `ffmpeg` or `go` that the script did not put there, it leaves it alone and tells you to update or move it.
- **Options.** `--check` reports what is missing and changes nothing. `--android` also runs `scripts/android.sh setup --build-only`, which downloads Google's command-line tools (pinned by SHA-1), platform tools, and the NDK, adds the Rust target, and skips the emulator, system image, and AVD, because a container has no KVM. `--music` also downloads the free test music, which needs archive.org.
- **Go version.** `GO_VERSION` in the script is the newest `go` line in the `go.mod` files of the Go hooks (gitleaks and actionlint) at the revs in `.pre-commit-config.yaml`. When Renovate moves a rev past it, raise `GO_VERSION` and the two checksums (from `https://dl.google.com/go/<file>.sha256`).
- **Bundled ffmpeg and packages.** It installs CMake, NASM, and the zlib headers for `build-ffmpeg.sh`, and `xdg-utils` and `file` for the AppImage, so `just build` makes the `.deb` and AppImage. `check-linux-app.sh` installs a built `.deb` with apt and starts both packages under `xvfb`; run it only on a throwaway machine.
- **What a new dependency needs.** Add a system library the build needs to `APT_PACKAGES`, and to the Install Linux system libraries step in `.github/workflows/native.yml`.

## Free test music

`fetch_free_music.py` downloads a small set of openly licensed tracks from the Internet Archive, for contributors and machines that have no music collection of their own. Run it from the repository root:

```bash
uv run --directory scripts --locked python fetch_free_music.py --dry-run
uv run --directory scripts --locked python fetch_free_music.py --count 40
```

It writes to `local/free-music/internet-archive/`, which Git ignores, and uses only Python's standard library. The default is 40 FLAC tracks, about 1.3 GB, taken two at a time from different netlabel releases (techno, house, electro, breakbeat, drum and bass, dub, downtempo, ambient, IDM, and experimental). `--format flac mp3`, `--subject`, `--collection`, `--max-total-mb`, and `--per-item` change the mix. Each track is checked against the MD5 the Archive publishes.

- **It only adds files.** A file already at a destination path is skipped and left untouched. Downloads go to a temporary file and are hard-linked into place, which fails if the name is taken, so nothing can be replaced. A track downloaded earlier is recognized from `manifest.json`, so a rerun fetches only what is missing, and raising `--count` adds tracks without touching the others. A `manifest.json` the script cannot read is never overwritten.
- **It refuses protected folders.** A destination inside `~/Music`, `~/Library/Application Support/Serato`, `~/Library/Pioneer`, or `~/Documents/Native Instruments` stops the run.
- **Licences.** By default it takes only Creative Commons licences that allow adaptations (BY, BY-SA, BY-NC, BY-NC-SA, CC0, public domain) and skips NoDerivatives, because Overtone's tag writing, convert, and repair commands modify files. The licence, artist, and source URL of every track are in `manifest.json`. Don't commit these files or share them outside those licences.
- **Politeness.** It uses the Archive's search and metadata APIs and plain file downloads, sends a descriptive User-Agent, waits a second between requests, and backs off on 429 and 5xx responses.

The default set works as a test corpus. Scanned and audited on December 15, 2026 (40 FLAC tracks from 21 releases, 1.0 GB), it gives 35 pass, 3 warning, and 2 suspect, with no decode errors and no duplicates, so it exercises the quality audit's different verdicts: two real MP3-sourced fake FLACs, steep low-pass masters, a very quiet ambient track, and a clipped one. Two things it does not cover: none of the tracks carries BPM tags, so BPM and the beat grid need Music Understanding (`overtone-cli apple map`, macOS 27 with Xcode 27) or a DJ app, and every track is FLAC, so MP3 and AIFF import problems need `--format flac mp3` or your own files.

`tests/test_fetch_free_music.py` runs offline against a fake Archive, including the cases where a user already has files in the destination.

## What is Python and what is not

[AGENTS.md](../AGENTS.md#scripting-languages) has the rule for new scripts.

- `export_umxhq_onnx.py` is Python because torch exports the ONNX models.
- `compute_unit_power.py` is Python because it parses `powermetrics` output and averages samples, which the old awk one-liner made hard to test. `tests/` runs it against a captured sample. The `sudo powermetrics` run itself is manual (see [manual verification](manual-verification.md)).
- `build-apple-helper.sh`, `build-ffmpeg.sh`, and `build-readme-logos.sh` stay bash: they are short sequences of `swift`, `xcrun`, `configure`, `cmake`, `make`, `lipo`, and `inkscape` commands with almost no logic of their own.
- `clear_conflicts.py` is Python because it reads Vite's lock files and decides which processes to stop and which cache folders to delete, which needs tests. `just dev` and the other recipes that start servers run it with the system `python3`.
- `setup-dev.sh`, `setup-linux.sh`, and `android.sh` are bash because they install or launch other tools, and `setup-dev.sh` runs before uv exists. See [contributor setup](#contributor-setup) and the [Android emulator preview](plans/android-port.md#local-emulator-preview-on-apple-silicon).
- `ci_changes.py` is Python because it decides from a pull request's changed files whether CI's macOS, Linux, and home server jobs can be skipped, and it has tests.
- `fetch-beat-model.sh` is bash because it only downloads the Beat This! network for the Intel Mac and Linux apps and checks its hash.
- `ane-watch.c` stays C: it polls IOKit registry properties every 20 ms.

## Collection snapshot

Use the snapshot exporter to capture folder depth, repeated labels, and direct audio file counts for [collection import evaluation](plans/collection-import-evaluation.md). Pass the folder itself as the source. Choose a new output file outside that folder. Run this from the repository root.

```bash
mkdir -p local
uv run --project scripts --locked python scripts/collection_snapshot.py "$HOME/Music/High Quality" --keep-folder-names --output local/collection-snapshot-real-labels.json
```

The exporter lists directories and counts files by extension using Overtone's scanner list. It skips hidden items, system folders, and symlinks inside the source. It never opens the audio or reads the DJ application's database. An unreadable directory stops the export. The output contains a schema version, an unnamed root, and nested folders with a label and the number of audio candidates directly in that folder.

Use `--keep-folder-names` for private evaluation of real spellings, abbreviations, and aliases. The output still contains only folder labels, hierarchy, and counts. Store it in ignored `local/` because a folder label can itself contain an artist or release name. The default uses a fresh set of sequential labels for each snapshot. Every occurrence of the same exact folder name gets the same label within that snapshot. Pass `--keep-label 'My Favourite'` once for each exact label you approve retaining. The manifest contains neither a lookup table nor file-level information. Directory shape and counts can still identify a collection, so keep real snapshots in ignored `local/` unless the owner approves sharing them. The [synthetic fixtures](../scripts/tests/fixtures/collection-import/) include expected decisions for repeated selection tiers, flat downloads, genre aliases, and era and event branches.
