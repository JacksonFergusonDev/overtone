# ffmpeg as a child process

Decided November 27, 2026. Phase 6 step 3 ([plan](../plans/metadata-and-conversion.md#step-3-ffmpeg-foundation)). Implemented in `crates/ffmpeg` (`overtone-ffmpeg`).

## Decision

- Overtone uses ffmpeg only where Rust has no good answer: lossy encoding (Apple's AAC encoder through `aac_at`, MP3 through `libmp3lame`), decoding formats Symphonia can't (HE-AAC, Opus, WMA, damaged containers), integrity checks, and the encode side of format conversion.
- Symphonia stays the decoder for analysis and is the independent check on everything ffmpeg produces. A conversion or export is accepted only when Symphonia's decode of the result matches what Overtone expects.
- ffmpeg runs as a child process, never linked. `overtone-ffmpeg` locates it, checks its version, streams decoded PCM over a pipe, runs integrity checks, and runs encode jobs with progress and cancellation.
- The Mac and Linux apps bundle a static, audio-only, LGPL ffmpeg as a Tauri sidecar ([the bundled build](#the-bundled-build)), and its release builds never use another one (`overtone_ffmpeg::require_bundled`), so every user runs the version we tested. The CLI, the Linux server, and development builds use the same lookup order and fall back to a system ffmpeg.

## Why a child process, not bindings

| | Child process | `ffmpeg-next` 9.1 / `rsmpeg` 0.18 |
|---|---|---|
| Crash on a bad file | Kills one ffmpeg process; the scan or batch continues, like the per-track `catch_unwind` around Symphonia | Takes down the app or CLI |
| Build | No C toolchain, headers, or `pkg-config` | Links FFmpeg libraries; `rsmpeg` 0.18 targets FFmpeg 8.0, one major version behind the local 9.1 |
| Updates | Swap the binary | Rebuild against new headers; bindings lag FFmpeg releases |
| License boundary | Separate program, so the LGPL build terms stay simple | Linking LGPL static libraries adds relinking obligations |
| Cost | About 25 ms to start a process | None |
| Data path | PCM over a pipe | In-process buffers |

The 25 ms start cost is small next to decoding a track (tens to hundreds of milliseconds), and batch work runs one file per core either way, so the bindings' only advantage doesn't matter here.

## Measurements

MacBook Air M3, ffmpeg 9.1 (Homebrew), `cargo run --release -p overtone-audio --example decode_bench -- local/music 15`. Single-threaded full decodes of the first 15 files of each format on the `local/` testing ground (fewer for AIFF). Process start was measured as `ffmpeg -version` 20 times: 24.6 ms each.

| Format | Files | Audio (min) | Symphonia (s) | ffmpeg pipe (s) | ffmpeg / Symphonia | Length differs | Max sample difference |
|---|---|---|---|---|---|---|---|
| AIFF | 3 | 16.3 | 0.15 | 0.35 | 2.34x | 0 | 0 |
| FLAC | 15 | 59.1 | 2.51 | 1.42 | 0.57x | 0 | 0 |
| M4A | 15 | 62.9 | 2.61 | 2.88 | 1.10x | 15 | 0 |
| MP3 | 15 | 57.7 | 2.18 | 3.40 | 1.56x | 1 | 5.4e-6 |
| WAV | 15 | 53.3 | 0.53 | 0.94 | 1.79x | 0 | 0 |

- **Lossless decodes agree bit for bit.** Every FLAC, WAV, and AIFF sample from ffmpeg equals Symphonia's. That makes Symphonia a sound independent check on ffmpeg's output.
- **Lossy decodes differ in length, not content.** All 15 M4A files and one MP3 have different sample counts because the two decoders trim encoder delay and padding differently; where lengths match, samples agree within 5.4e-6. Checks on lossy output must allow for this.
- **Speed is close enough to not matter.** ffmpeg is faster on FLAC and slower on PCM and MP3, mostly from the pipe and process start. Analysis keeps Symphonia, so this only affects the fallback and conversion paths.

## Export copies (Phase 6 step 7)

`overtone_core::export` builds the ffmpeg arguments per format: `aac_at` (else ffmpeg's `aac`) at 256 kbps in an `ipod` (`.m4a`) container, `libmp3lame` at 320 kbps CBR with ID3v2.3 tags, FLAC at compression level 8, AIFF with ID3v2.3 tags, and WAV. Resampling uses soxr at 28-bit precision when the build has it (Homebrew's 9.1 doesn't) and otherwise swresample with a 64-tap filter; reducing bit depth adds `triangular_hp` dither. ffmpeg writes to a temporary file in the target folder, Symphonia decodes it to check format, sample rate, and length (within 50 ms for lossless, 500 ms for lossy, which pads or trims encoder delay), and `overtone_fs::create_new_via_temp` moves it into place only if the name is still free. Tags are the source's plus Overtone's current values, so the DJ's own values win.

## How `overtone-ffmpeg` finds ffmpeg

1. `OVERTONE_FFMPEG`, if set.
2. `overtone-ffmpeg` next to the running executable, where Tauri puts an `externalBin` sidecar. It has its own name because the `.deb` installs it in `/usr/bin`, beside any system ffmpeg.
3. `PATH`, then `/opt/homebrew/bin` and `/usr/local/bin`, because apps opened from Finder don't inherit the shell's `PATH`. Release builds of the app skip this step and report that their copy is missing.

Versions older than 9.0 are refused, so the CLI and server behave consistently with the bundled build and avoid integrity-check misses seen on ffmpeg 6.1. Each binary's version is read once per process and cached by path, size, and modification time, so finding ffmpeg again costs a few `stat` calls rather than a 24 ms `ffmpeg -version` spawn (`cargo run --release -p overtone-ffmpeg --example locate_bench`: 23.5 ms per call before, 0.01 ms after). Failures aren't cached, so installing ffmpeg works without restarting. Tests that need ffmpeg skip with a note when none is installed, so a machine without it still passes. CI builds the bundled ffmpeg on its Mac and Linux runners and runs them there, and the pre-push hooks run them on the development machine.

## The bundled build

`scripts/build-ffmpeg.sh` (`just ffmpeg`) builds it from pinned, checksummed sources: FFmpeg 9.1, LAME 3.100, and soxr 0.1.3. It is audio-only, static, and LGPL 2.1 or later (no `--enable-gpl`, `--enable-version3`, or `--enable-nonfree`, so no `fdk-aac`). The script's `components` list is the source of truth for what is in it. `just build` and the release workflow put it in `Overtone.app/Contents/MacOS`, with its licenses in `Contents/Resources/licenses`, and in a Linux package at `/usr/bin/overtone-ffmpeg`, with its licenses in `/usr/lib/Overtone/licenses`, and each release publishes its source as `overtone-ffmpeg-source-<version>.tar`. CI runs the Rust tests against it on Apple silicon and both Linux chips for every pull request, and also on Intel for pushes to `main`, releases, and manual runs.

Measured December 16, 2026 on a MacBook Air M2 (8 cores, Apple clang 21), building from already downloaded sources:

| | Size | Build time |
|---|---|---|
| arm64 | 4.7 MB | 47 s (first component list) |
| x86_64 | 5.3 MB | not timed alone |
| Both, one after the other | 10.0 MB | 104 s (before the MP2, ADPCM, and AC-3 decoders) |
| soxr's share (arm64) | 0.15 MB | 0.7 s |

Sizes are uncompressed. The build links only libraries macOS ships.

On Linux the same script builds natively, one chip per machine (it can't cross-compile there). Linux has no AudioToolbox, so AAC exports use ffmpeg's own `aac` encoder, which is weaker than Apple's at the same bitrate. The binary links only glibc, libm, and zlib, and needs the glibc it was built with or newer, so the release builds it on Ubuntu 24.04 (glibc 2.39). In an Ubuntu 24.04 arm64 container on the M2 (Docker, 8 cores) it took 48 s and came to 5.1 MB. It needs macOS 11, so `tauri.conf.json` sets that as the app's minimum.

### Why not a prebuilt or the user's ffmpeg

- **The user's own:** versions and encoders differ between systems. ffmpeg 6.1 misses damage that 9 reports ([known differences on Linux](../platform-boundary.md#known-differences-on-linux)), and macOS ships none.
- **Prebuilt:** the candidates with both Mac architectures were Martin Riedl's 9.1 (about 63 MB for the two zips, no soxr, and Intel release builds stop in January 2027) and Jellyfin's 8.1.3 (a patched fork with `fdk-aac`). Both carry video codecs Overtone never uses.
- **Downloading on first use:** it would pin the version too, but the first export would need a network connection, and this build is small enough to ship.

### What the component list has to cover

The first list came from reading the code and passed every Rust test, but failed on real files when compared with Homebrew's ffmpeg 9.1:

- **Cover art.** Export copies artwork with `-c:v copy`, and ffmpeg still decodes a picture to learn its size. Without image decoders, every export of an MP3 or M4A with a cover failed with "dimensions not set". `bmp`, `gif`, `mjpeg`, `png` (which needs zlib), `tiff`, and `webp` fix it, and `exports_keep_the_cover_of_a_tagged_mp3` in `crates/core/src/export.rs` guards it.
- **PCM.** WAV and AIFF files can hold 8-bit, 32-bit, 64-bit float, A-law, and mu-law samples in either byte order.
- **Formats under familiar extensions.** Overtone scans MP2 renamed to `.mp3`, ADPCM in WAV and AIFC, and AC-3 in `.m4a`, and Symphonia reads none of them. Without those decoders the files went unanalyzed and **Check files** called them damaged. A missing decoder is now its own error (`FfmpegError::NoDecoder`) and never saved as damage. `crates/ffmpeg/tests/decoders.rs` decodes a fixture of each.

With both fixed, decodes of FLAC, MP3, AAC-LC, HE-AAC, ALAC, WMA, Vorbis, and every PCM type above are identical to Homebrew's, Opus differs by at most 7.5e-9, and all 24 combinations of PNG or JPEG art, FLAC, MP3, or M4A source, and FLAC, M4A, MP3, or AIFF output keep the cover. When you change how Overtone calls ffmpeg, rebuild and run the tests with `OVERTONE_FFMPEG` set to the staged binary.

### Why LAME 3.100 and not 4.1

LAME 4.1 (December 9, 2026) builds and passes every test, but its MP3s measured no better, and worse at the 320 kbps that exports use. Its changelog says it disables noise-shaping amplification for constant bitrates because that degraded quality. Our measurements don't show the gain. Measured December 16, 2026 on an M2 with the same FFmpeg 9.1 build and ffmpeg's default LAME quality:

| | LAME 3.100 | LAME 4.1 |
|---|---|---|
| Error against the source at 320 kbps (40 tracks, 60 s each) | baseline | 0.4 to 3.3 dB higher by band (medians), higher on 31 to 39 of 40 tracks |
| Encode time for those tracks | 21.7 s | 23.7 s |
| Noise-to-mask ratio, 320 / 192 / 128 kbps (20 tracks, 30 s each) | 12.8 / 17.1 / 20.1 dB | 14.5 / 17.3 / 20.1 dB |
| Length errors, decode errors | 0 | 0 |

The slower quality settings (`-compression_level 2` and `0`) didn't close the gap. The noise-to-mask ratio came from a strict, uncalibrated model written for this comparison, so use it only to rank the two, not to say whether the difference is audible. It isn't PEAQ and nobody has listened. The security fixes in LAME's 3.101 to 4.1 changelog that we read are in its command-line tools, Windows modules, and decoder, which this build doesn't include, or need a caller that misuses the mono interleaved API.

Revisit this if a blind listening test or PEAQ favors 4.1, or if a fix lands in the encoder library itself.
