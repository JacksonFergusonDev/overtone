<!-- rumdl-disable MD033 MD041 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/readme-light.svg">
  <img alt="Overtone" src="assets/readme-light.svg" width="360">
</picture>

**A desktop DJ library manager for checking audio quality, organizing tracks into overlapping vibes without duplicating files, and syncing crates to Serato, Rekordbox, and Traktor.**

![macOS and Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-f472b6?style=flat-square&labelColor=0f172a) [![CI](https://img.shields.io/github/actions/workflow/status/JacksonFergusonDev/overtone/ci.yml?branch=main&style=flat-square&color=f472b6&labelColor=0f172a&label=CI)](https://github.com/JacksonFergusonDev/overtone/actions/workflows/ci.yml) [![Rust](https://img.shields.io/badge/built_with-Rust-f472b6?style=flat-square&labelColor=0f172a&logo=rust&logoColor=white)](https://www.rust-lang.org/) [![Tauri](https://img.shields.io/badge/desktop-Tauri-f472b6?style=flat-square&labelColor=0f172a&logo=tauri&logoColor=white)](https://tauri.app/) [![GPLv3](https://img.shields.io/badge/license-GPLv3-f472b6?style=flat-square&labelColor=0f172a)](LICENSE)

</div>
<!-- rumdl-enable MD033 MD041 -->

## Overview

Overtone is a local-first library hub built with Rust and Tauri. It automates the tedious, fragile parts of managing a DJ library while keeping musical curation in your hands:

- **Spectral quality forensics:** decodes lossless and lossy audio files (`FLAC`, `WAV`, `AIFF`, `ALAC`, `MP3`, `M4A`, `Opus`, `Ogg Vorbis`) and runs windowed FFT analysis to flag suspected fake lossless transcodes, upscaled lossy files, and fake hi-res containers for review by ear and spectrogram.
- **Multi-vibe organization without duplicate files:** keeps one immutable copy of each audio file on disk, stores your vibe groupings in a local SQLite library and embedded audio tags, and lets one track belong to as many crates as it fits.
- **Cross-platform DJ sync:** exports your groupings to Serato `.crate` subcrates, Rekordbox (`rekordbox.xml` and guarded `master.db`), and Traktor Pro 3/4 (`collection.nml`) with automatic backups before every write.
- **Listening and triage workflow:** audition tracks in a keyboard-fast desktop app with clickable waveforms, an inspectable spectrogram view for flagged tracks, and one-keystroke vibe tagging.

Overtone runs on macOS 11 or later and on 64-bit Linux (x86_64 or arm64) with glibc 2.39 or newer, such as Ubuntu 24.04 or Debian 13. Each [release](https://github.com/JacksonFergusonDev/overtone/releases) has a separate download for each chip: a `.dmg` for Mac, and a `.deb` or an AppImage for Linux. Windows is not supported. An Android app, published as a prerelease, plays your library on your phone ([Overtone on Android](docs/android.md)).

To learn the app, see [Using the desktop app](docs/desktop-app.md). [Plan with blocks](docs/blocks.md) shows how to chain tracks that mix well, [DJ software support](docs/dj-software-support.md) lists what syncs to each DJ app today, [Your metadata and where it came from](docs/metadata.md) explains how Overtone keeps your own values apart from fetched ones, [Export copies](docs/export.md) covers CDJ-safe and phone copies, [Convert to FLAC](docs/convert.md) explains lossless conversion, [Find files DJ apps may refuse](docs/import-check.md) covers the import check and repairs, [Key and BPM](docs/key-bpm.md) explains where the library's key and BPM come from, [Play history](docs/play-history.md) shows what you've played in Serato, [Library backups](docs/library-backups.md) covers snapshots, selective recovery, and moving your library, [Overtone on Android](docs/android.md) covers installing the phone app and pairing it with your computer, and [Run Overtone on a home server](docs/home-server.md) covers a Raspberry Pi or mini PC that keeps your library for your phone and your Mac.

Licensed under [GPL-3.0-only](LICENSE).

## Development

On a Mac with [Homebrew](https://brew.sh) and the Xcode Command Line Tools, one command sets up a fresh checkout:

```bash
scripts/setup-dev.sh
```

It installs what is missing through Homebrew (rustup, pnpm, just, uv, prek, ffmpeg, CMake, NASM, pkgconf, cargo-nextest, cargo-deny, and Spek), installs the pinned Rust toolchain and the locked frontend dependencies, enables the Git hooks, and downloads about 40 free tracks into `local/` if it has no music. It never uses sudo and only adds things, so it is safe to rerun. Once `just` is installed, `just setup` does the same. `--check` reports what is missing without changing anything, and `--android` adds the Android tooling. See [scripts](engineering/scripts.md#contributor-setup).

On Linux (Debian or Ubuntu, including agent containers), run `scripts/setup-linux.sh` instead, or `just setup-linux` once `just` is installed. It installs the apt libraries the workspace links against, `just`, `prek`, a current static ffmpeg, the pinned Rust toolchain, the frontend dependencies, and the Git hooks. `--android` adds what building the Android APK needs, without an emulator. A Linux machine can build, test, and package the Linux app, but it can't check Apple's frameworks, Metal, WKWebView, or the DJ apps. [Platform boundary](engineering/platform-boundary.md) lists what each kind of machine can verify.

To set up by hand instead, you need Rust (stable, pinned via `rust-toolchain.toml`), Node and pnpm, [uv](https://docs.astral.sh/uv/) for the Python scripts, [just](https://github.com/casey/just), [prek](https://github.com/j178/prek), and [cargo-nextest](https://nexte.st) and [cargo-deny](https://github.com/EmbarkStudios/cargo-deny), which the pre-push hook runs. Tests that need ffmpeg use the one you have installed (version 9 or newer), and building the ffmpeg that the app bundles (`just ffmpeg`) needs [CMake](https://cmake.org), [NASM](https://www.nasm.us), and [pkgconf](https://github.com/pkgconf/pkgconf). Run `just sync` to install locked frontend dependencies and `prek install` to enable the Git hooks. Commits run formatting and quick checks on changed files. Pushes run the slower builds, linters, type checks, and tests.

```bash
just          # list available recipes
just sync     # install locked frontend dependencies
just dev      # run the desktop app with hot reload
just ci       # run formatting, lint, type checks, and tests
just build    # build the macOS .app bundle
```

On macOS, `just dev` and `just build` also build `overtone-apple`, a small Swift helper for Apple's on-device frameworks (`native/apple-helper`), which needs Xcode. Xcode 27 or later includes Music Understanding; with an older Xcode the helper builds without it and the app hides that feature.

`overtone-cli` is a command-line companion that shares the desktop app's library, audio analysis, and sync crates:

```bash
cargo run -p overtone-cli -- --help
```

Every command accepts `--json`, which prints one JSON document on stdout. A command that works through several tracks or files (`check`, `convert`, `export`, `repair`, `tag mirror`, `tag restore`, `meta apply`, `meta restore`, `meta lookup`, and `apple map`) exits with an error only when it tried some and none succeeded. Previews, items skipped because they're already done, and partial successes exit with 0, and the report lists every failure.

See the [engineering index](engineering/README.md) for architecture decisions, crate evaluations, and the implementation roadmap. The [maintainer handoff](PROGRESS.md) tracks current status and next steps.

### Python scripts

`scripts/` holds a locked Python toolchain (`scripts/uv.lock`): ruff, mypy, and pytest run through `uv run --directory scripts --locked <tool>`, and `just fmt-check`, `just lint`, `just typecheck`, and `just test` include them. The two Core ML converters have opt-in dependency groups (`lossprint` and `beat-this`) that a plain `uv sync` does not install; run them with `uv run --directory scripts --locked --group <group> python <script>`. See [scripts](engineering/scripts.md).

### README branding

Install Inkscape and the Space Grotesk font (including Bold), then run `scripts/build-readme-logos.sh` after editing the SVGs in `branding/`. Commit the regenerated `assets/readme-light.svg` and `assets/readme-dark.svg` with the sources. Inkscape converts the wordmark to paths so GitHub can display it without the font.
