# Architecture, data model, and UI stack

Decided November 26, 2026. This records why Overtone is built as a Tauri desktop app backed by a modular Rust workspace, why musical curation stays manual, and how files, tags, and DJ crates relate.

## Core principles

1. **Human curation stays human.** Sorting a track into the right vibe by listening to it is the core of DJing. Overtone never automates mood, vibe, or crate assignment. It automates the surrounding mechanical work: spectral quality forensics, metadata hygiene, non-duplicating multi-grouping, and multi-platform DJ crate export.
2. **One immutable file per track on disk.** Tracks live in a permanent library layout (for example, flat or date-bucketed folders after triage from an inbox) and are never copied into multiple folders or moved once accepted. Moving or duplicating files bloats storage, splits cue points and play history, and breaks paths inside Serato, Rekordbox, and Traktor.
3. **Symlinks are avoided.** Symbolic links let one file appear in multiple folders, but they break easily across external drives, FAT32/exFAT CDJ USBs, cloud backups, and DJ software path tables.
4. **Portable single source of truth.** Overtone stores track records, quality verdicts, and overlapping vibe groupings in its own local SQLite database (`overtone-library`) and optionally mirrors vibe tags into standard embedded audio tags (`Comments` or `Grouping`, for example `#dub #warmup #hypnotic`) via `lofty`. That makes organization portable even without Overtone, and enables Smart Crates (Serato) and Intelligent Playlists (Rekordbox) as an additional fallback.

## Library model

Decided November 26, 2026.

- **Index in place.** Overtone indexes the folders you point it at and never reorganizes them. An optional inbox step can move a new file into a library folder once, at ingest. After that its path is immutable, as principle 2 requires.
- **One database shared by the app and CLI.** The library lives at `library.sqlite` in the app data directory for bundle identifier `com.jacksonferguson.overtone` (`~/Library/Application Support/com.jacksonferguson.overtone/` on macOS, matching Tauri's `app_data_dir()`). The CLI opens the same file and accepts `--library <path>` to use another one.
- **Missing files.** Rescans mark tracks whose files disappeared as missing instead of deleting their records, so vibes and quality reports survive until you relink or remove them.
- **Audio-only content hashes.** Duplicate detection hashes audio content, not whole files, so tag edits do not make a track look new. See [Vibe tags](vibe-tags.md).
- **File values and overrides are stored apart** (November 27, 2026). `tracks` holds each field exactly as last scanned from the file; `track_field_overrides` holds values the DJ set or accepted from a lookup, and wins when present; `metadata_suggestions` holds lookup results until the DJ decides. A rescan updates only `tracks`, so the DJ's values are never lost. See the [Phase 6 plan, step 2](../plans/metadata-and-conversion.md#step-2-per-field-metadata-provenance).

## Playback and 3D visualizer

Updated November 28, 2026. Playback now runs on a native Rust audio thread (`cpal` + lock-free `rtrb` ring buffers) decoded through Overtone's existing `symphonia` and `overtone-ffmpeg` pipeline (`crates/audio/src/playback.rs`). This replaces the initial HTML `<audio>` webview player so the audio callback can tap sample-accurate stereo `f32` PCM without `WKWebView` CORS tainting or codec gaps.

The engine never holds a whole track decoded, following mpv (the engine under IINA), which streams through a bounded demuxer cache. A decode thread keeps at most about 5.5 s (2 MiB) of output-rate stereo ahead of playback in an `rtrb` ring. A seek replaces that decode session: Symphonia seeks the container to the packet at or before the target, then decodes and drops frames up to the exact sample, with 2,048 frames of preroll for MP3 and AAC so the MDCT overlap is warm (ffmpeg-decoded files restart with `-ss`). Tests check that seeks in WAV, FLAC, MP3, and AAC match a full decode from the start. On 20-minute files in a release build, audio after a seek is ready within 15 ms. The old design kept the whole track in memory (about 460 MB for 20 minutes at 48 kHz) and could not play past the decoded point until decoding got there. Output uses cpal's default-device stream, which follows the system default output like mpv's `audio-device=auto`. If the device disappears with no default to fall back to, the engine pauses and reopens output on the next play.

Real-time visualization DSP (`crates/audio/src/visualizer.rs`) runs 2048-point windowed real FFTs via `realfft` / `rustfft` (AArch64 NEON SIMD on Apple Silicon, ~2 us per frame) and streams compact 1,104-byte binary frames over pull-on-`rAF` `tauri::ipc::Response` (`ArrayBuffer`, zero JSON) into a Three.js WebGL2 renderer (`app/src/lib/visualizer/engine.ts`), which WebKit backs with Metal via ANGLE. Beat and downbeat tracking uses `Beat This!` (`beat-this`; the mel front end on pure-Rust `rten`, and the beat network on Core ML and the Neural Engine on Apple silicon or `rten` with MIT-licensed small weights cached on demand elsewhere, see [Apple on-device AI](apple-on-device-ai.md#beat-this-on-the-neural-engine)), paired with a bar-synchronous Foote novelty and multiband energy segmenter (`crates/audio/src/analysis/beats.rs`) for long-form structural transitions.

Scene modules read normalized signals from `ctx.levels` (for example, `ctx.levels.bass`, `ctx.levels.mids`, or `ctx.levels.hiHat`). Shaders using `sceneLighting` can read `uBassLevel`, `uMids`, `uKick`, and `uHiHat` directly. Use bass for sustained motion and kick for a brief impact. Kick and hi-hat estimate new energy at 35–160 Hz and 6–16 kHz in the stereo mix. Other sounds in those ranges can trigger them. Rust analyzes overlapping windows on the audio clock and sends the strongest attack in each range since the last poll. The beat grid remains available for effects synchronized to musical time.

Scene and look changes follow the track's structure (`BarCadence` in `app/src/lib/visualizer/sceneMotion.ts`). A change fires when playback enters a new section from the segmenter, and every 8 or 16 bars counted from that section's first bar, so phrase changes stay aligned after an off-phrase drop. A phrase change within 4 bars of the next section is skipped so the scene doesn't change twice around a drop. Sections are at least 8 bars long and start on downbeats, so the two rules never fire closer than 4 bars apart. Seeks and missed bars never fire a change.

Each scene renders at its own resolution step (`ResolutionGovernor` in `app/src/lib/visualizer/resolution.ts`): 100%, 85%, 70%, or 50% of the display's pixel ratio, capped at 2. The governor averages frame intervals over one-second windows, steps down when they average slower than about 46 fps, and after 10 seconds above about 55 fps tries one step sharper. If that step fails, it goes back and doubles the wait, up to 160 seconds, so a scene that can't hold full resolution doesn't flicker between steps. Gaps over 250 ms count as stalls (a hidden window or a shader build), not load. The target is 60 fps rather than the display's refresh rate, so a steady 60 fps on a 120 Hz display keeps full resolution. Fullscreen uses the Tauri window's macOS fullscreen (`core:window:allow-set-fullscreen`) and hides the sidebar, player bar, and status bar with CSS, keeping every view mounted.

Pulsar and Black Hole share one HDR pipeline (`HdrStage` in `app/src/lib/visualizer/hdrStage.ts`): half-float targets, a six-level bloom, a tiling noise volume, additive particle layers placed by vertex shaders from one buffer of random seeds, and a film curve with grain. `MusicEvents` and `HitHistory` turn the audio into separate kicks, claps, hats, downbeats, builds, and drops, and each scene has its own motion class that tests can run without WebGL.

Black Hole doesn't march rays in the shader. Light paths around a black hole that doesn't spin depend only on how far off center they pass, so `lightPaths.ts` solves them once at startup (10 to 14 ms in Node on Apple Silicon) into two lookup tables: one tells each pixel where its ray crosses the disk, and the other tells each particle where its direct and secondary images appear. The gas is the costliest part, so it renders at no more than 1,080 pixels on its short side, while the ring and particles stay at full resolution. That took a frame at 2560×1720 in WKWebView from 9.5 ms to 5.9 ms, level with Pulsar. The previous Black Hole took 3.1 to 3.4 ms.

Ink draws into two offscreen WebGL targets and swaps them each frame while active, so it can smear its previous picture along a procedural flow driven by the existing frequency bands. Its shader was written independently. The references were [Fluid Music Visualizer](https://github.com/oliver-kopcik/fluid-music-visualizer) ([license](https://github.com/oliver-kopcik/fluid-music-visualizer/blob/main/LICENSE), [vendored code and assets](https://github.com/oliver-kopcik/fluid-music-visualizer/blob/main/NOTICE.md)) and [Far Out Visualizer](https://github.com/afgonczol/far-out-visualizer) ([license](https://github.com/afgonczol/far-out-visualizer/blob/main/LICENSE)). Overtone includes no code, presets, or assets from those projects.

## Logging

The desktop app logs through [`tauri-plugin-log`](https://crates.io/crates/tauri-plugin-log) 2 (MIT or Apache-2.0, maintained by the Tauri team) and the `log` facade, so crates under `crates/` log with `log::warn!` and friends without depending on Tauri. A bundled `.app` has no terminal, so before this `eprintln!` output from the audio engine was lost. The file is `~/Library/Logs/com.jacksonferguson.overtone/Overtone.log`, at `Info` and above, kept to the current file plus four older ones of up to 2 MB each. The first line of every launch gives the app version, macOS version, architecture, CPU, and memory, as IINA's `AppDelegate` logs at startup, and a panic hook writes panics to the file too. Nothing that identifies the user goes in that line (no host name or paths), so the file can be attached to a bug report.

`tracing` with `tracing-appender` was the alternative: structured spans would help later for long jobs, but it needs its own rotation and retention code, and the plugin already handles the app's log directory. Switching later only changes the app crate, since the crates log through `log`.

Spectrogram, beat, and artwork caches are not capped. On the maintainer's Mac they total about 15 MB (plus 10 MB of Beat This! models), spectrograms are already pruned per track when a file changes, and macOS may purge `~/Library/Caches` on its own.

## TypeScript bindings

Decided November 26, 2026. Rust types that cross the IPC boundary derive `ts_rs::TS` with `#[ts(export)]`, and `cargo test` writes them to `app/src/bindings/` (configured in `.cargo/config.toml`). `TS_RS_LARGE_INT = "number"` maps `i64` and `u64` to `number`, which is exact for SQLite row ids, byte sizes, and millisecond timestamps below 2^53. Commands get thin hand-written wrappers in `app/src/api.ts`. A pre-push hook and CI fail when committed bindings differ from what `cargo test` generates.

`tauri-specta` was spiked and rejected for now: its newest release is `2.0.0-rc.29`, the TypeScript exporter refuses `i64`/`u64` unless every field is annotated or a still-changing runtime BigInt layer is enabled, and full command discovery needs an unreleased Tauri version. Revisit when it ships a stable 2.0.

## Protected paths

Debug builds refuse to write under protected roots, so a development bug cannot touch a real DJ library: `~/Music`, `~/Library/Application Support/Serato`, `~/Library/Pioneer`, and `~/Documents/Native Instruments`. `OVERTONE_PROTECTED_ROOTS` (colon-separated) adds more roots. Every file write in the workspace goes through this check.

## Workspace layout

Shared domain logic lives in Rust library crates under `crates/`, kept independent of both the desktop shell and the CLI:

- `crates/audio` (`overtone-audio`): audio decoding (`symphonia`), windowed FFT spectral quality checks (`rustfft`), waveform peak generation, spectrogram rendering, and embedded metadata read/write (`lofty`). Compiled at `opt-level = 3` even in dev builds so decoding and FFT stay fast during development.
- `crates/library` (`overtone-library`): SQLite database (`rusqlite`), schema migrations, tracks, vibes/crates, quality audit records, and library snapshots.
- `crates/sync-serato` (`overtone-sync-serato`): custom zero-dependency binary TLV reader/writer for Serato `.crate` and subcrate files.
- `crates/sync-rekordbox` (`overtone-sync-rekordbox`): Rekordbox exporter starting with `rekordbox.xml` and extending to guarded `master.db` writes via `rbox`.
- `crates/sync-traktor` (`overtone-sync-traktor`): lossless `quick-xml` streaming patcher for Traktor Pro 3 and 4 `collection.nml`.
- `crates/core` (`overtone-core`): high-level workflows combining ingest, scanning, quality auditing, tag writing, backup creation, and DJ sync.
- `crates/cli` (`overtone-cli`): scriptable CLI companion (`clap`, `comfy-table`, `console`, `indicatif`, `--json` mode) sharing `overtone-core`.
- `app/` (`overtone-app`): Tauri v2 desktop app with React 19 + TypeScript + Vite frontend and thin command wrappers over `overtone-core`.

## Why Tauri + Rust backend

Three UI approaches were evaluated against the core DJ workflow (auditioning tracks, scrubbing waveforms quickly, inspecting spectrograms on flagged files, and assigning overlapping vibe tags at keyboard speed):

- **Terminal app (CLI + `ratatui` TUI):** fastest to build and great for batch automation (`scan`, `check`, `sync`), but poor for clickable waveform scrubbing, crisp spectrogram inspection of flagged tracks, and drag-and-drop. We keep the CLI (`overtone-cli`) for scripting and batch tasks rather than forcing visual audio workflows into a terminal.
- **Pure Rust desktop (`egui` or `iced`):** single-language stack with direct access to audio buffers for canvas rendering, but multi-select tag pills, searchable filterable tables, keyboard focus polish, and macOS native ergonomics require significantly more UI boilerplate than web tech.
- **Tauri v2 + Rust backend (chosen):** best UX-to-effort ratio for a daily-driver music app. HTML/CSS/TypeScript makes dense tables, keyboard-first multi-tag pickers, clickable canvas waveforms, and zoomable spectrogram panels fast to build, while using macOS's system `WKWebView` keeps the bundle small (~10 to 15 MB). Rust handles all decoding, FFT analysis, audio playback, SQLite queries, tagging, and DJ file sync; IPC only passes compact track JSON, playback commands, downsampled waveform peak arrays, and pre-rendered spectrogram images.

## Licensing

The workspace uses `GPL-3.0-only`, matching Parallax and remaining directly compatible with `rbox` (`GPL-3.0-only`), which provides Rekordbox database and XML support.

## Frontend stack

Decided November 27, 2026, after a survey of current packages (versions as of that date):

- **Track table:** `@tanstack/react-virtual` (3.14) for row virtualization, with hand-written sort and selection. The columns are fixed, so `@tanstack/react-table` would add a model layer without benefit. Tests pass `initialRect` and stub `ResizeObserver`, because jsdom has no layout and a virtualizer would otherwise render no rows.
- **Waveform:** a canvas component drawing the 1,200 stored min/max peaks. `wavesurfer.js` wants to own decoding and rendering, which Overtone already does in Rust.
- **Keyboard:** `react-hotkeys-hook` (5.4), which ignores keys typed into form fields by default and has scopes. The command palette and quick-tag picker are hand-written comboboxes; `cmdk` hasn't had a release since August 2025 and the tag picker needs its own ranking and create-new behavior.
- **State:** `zustand` (5.1) stores loaded once at startup and updated by commands and progress channels. Library data is local, so a remote-cache layer such as `@tanstack/react-query` would only add loading states that AGENTS.md rules out.
- **IPC:** long-running commands are `async` and run their blocking work through `tauri::async_runtime::spawn_blocking`, streaming progress over `tauri::ipc::Channel`. Every command that touches the library is `async` too, so none runs on the main thread, where waiting would freeze the window. Short commands share one connection behind a mutex; jobs that read or write files (scan, audit, tag mirroring, DJ software sync, exports) open their own connection, so they never hold that mutex while working. Spectrogram PNGs are written to the app cache and served over the asset protocol, so images stay out of the IPC path. Tauri's asset protocol answers `Range` requests, so seeking in large files works; FLAC and AIFF playback in WKWebView is on the [manual verification checklist](../manual-verification.md).

The IPC contract and package split are in the [desktop UI plan](../plans/desktop-ui.md).

## Themes

Overtone has two themes, chosen in **Settings > Appearance** and saved per device in `localStorage`. `app/src/store/theme.ts` sets `data-theme` on the root element before the first render.

- **Overtone**, the default, is `app/src/styles.css` with nothing on top.
- **Instrument** is `app/src/themes/instrument.css`, loaded after it. Apart from its font faces, every rule in it is scoped to `:root[data-theme="instrument"]`, so it can't change the default. The scope sits in `:where()`, which adds no specificity, so the focus, pressed, drop, and phone rules in `styles.css` still win over a plain restyle. Its tokens, typefaces, and labels follow [house-style](https://github.com/JacksonFergusonDev/house-style), the design system Star Ground uses. House-style gives each project its own accent, so Instrument keeps Overtone's pink, which also keeps the accent distinct from the green **Pass** verdict.

When you change the interface:

- Take colors from the variables in `styles.css`, and use `rgba(var(--bg-rgb), 0.8)` and its siblings for translucent fills.
- Keep colors that carry meaning (verdicts, decks, sections, stems) the same in both themes.
- Canvases don't follow CSS. Read colors with `cssVar`, and list the theme from `useTheme` in the dependencies of whatever draws.
- Don't set labels that can hold units or bar counts in capitals: `8b` is eight bars, and `8B` is a key.
- Check new views in both themes.
