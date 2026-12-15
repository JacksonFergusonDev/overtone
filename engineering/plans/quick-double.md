# Quick Double plan

Quick Double lets a DJ audition two tracks together by syncing their drops, matching tempo, and blending them through automatic DJ-style EQ to answer one question fast: does it make sense to transition between these two tracks?

This document records the codebase research and the implementation plan before any code is written. Like the rest of Overtone, Quick Double automates technical preparation (drop alignment, tempo matching, loudness leveling, and clash detection) while leaving creative curation to the DJ.

## Design summary

Build a **windowed, drop-anchored audition engine** rather than a full two-deck streaming DJ player.

- Decode and time-stretch a bounded window around each track's chosen drop (16 bars of pre-roll plus 32 to 48 bars after the drop, roughly 60 to 120 seconds) into two stereo `f32` memory buffers (~35 MB total at 48 kHz).
- Mix both buffers live in `cpal` through a lock-free 3-band Linkwitz-Riley (LR4) isolator per deck, drop-level loudness trim, and a transparent soft-knee master limiter.
- Keeping both windows in memory makes bar nudges (±1 or ±4 bars), millisecond micro-nudges, bass-owner flips (A/B), solo toggles, EQ preset switches, and pre-roll jumps instant with zero seek or decode latency. Keeping Deck A cached lets a DJ rapid-fire audition candidate Track Bs in seconds.

## Codebase research

An inventory of existing modules, data, and constraints in Overtone shows most analysis pieces are already in place.

### Beat grids, drops, and cues

- **Hybrid beat fusion (`crates/core/src/beat_fusion.rs`).** `beat_fusion::combine` pairs Beat This! (tempo octave) with Apple Music Understanding's `MusicMap` (gapless 4/4 grid and mean beat interval) and calls `music_map::apply_structure` (`crates/core/src/music_map.rs`) to attach bar-aligned labeled sections. Disagreements keep Beat This!'s grid and set `GridReview` (`TempoDisagrees`, `OctaveDisagrees`, `BeatsDisagree`, `TempoVaries`).
- **Drop detection with and without `MusicMap`.** When a `MusicMap` exists, `crates/core/src/music_map.rs` labels `SectionKind::Drop` as full sections (drums >= 0.45, bass >= 0.35 or 60% of median) within `DROP_WITHIN_LU` (2.5 LU) of the loudest full section. When no `MusicMap` exists, `segment_structure` in `crates/audio/src/analysis/beats.rs` still classifies `SectionKind::Drop` from 4 Hz multiband energy and sub-bass novelty (`energy >= median * 1.08 && sub_bass >= 0.45`). Quick Double therefore works on every track with a Beat This! result, not only macOS 27.2 tracks with Music Understanding maps.
- **Caching gotcha.** `BeatStructure` is not stored in SQLite. `analyze_track_beats` (`app/src-tauri/src/commands/player.rs`) caches Beat This! output as JSON under `cache_root/beats/<audio_hash>.json`, loads `MusicMap` from SQLite `music_maps`, and recomputes `beat_fusion::combine` on demand. Quick Double should reuse this path.
- **Serato cues on demand.** `read_serato_tags` (`crates/sync-serato/src/tags/mod.rs`) already parses `Serato Markers2` hot cues (`Cue { index, position_ms, color, name }`), loops, and `Serato BeatGrid` from MP3, FLAC, WAV, AIFF, and MP4 files. They are not stored in SQLite, so Quick Double can read them on demand when loading a deck to offer existing hot cues alongside detected drops. Rekordbox and Traktor cue readers are not built yet.

### Library data already in memory

- **Candidate filtering needs zero disk I/O.** On startup, `useLibrary.tracks` holds `KeyBpm` (`bpm`, `key.camelot`, `bpm_review`) and `useLibrary.music` holds `MusicSummary` (`vocal_free_intro_bars`, `vocal_free_outro_bars`, `drumless_intro_bars`, `drumless_outro_bars`, `instrumental`, `variable_tempo`) for every track.
- **Harmonic check exists.** `MusicalKey::is_camelot_adjacent` (`crates/model/src/key.rs`) already checks same key, ±1 on the Camelot wheel in the same mode, and relative major/minor.
- **On-demand per-pair data.** Full `MusicMap` (10 Hz `vocal`, `drum`, `bass`, `other` curves and short-term loudness), `WaveformPeaks` (1,200 buckets), and `LoudnessReport` (`loudness_reports` table) are loaded on demand when a pair is selected.

### Playback engine, partial decoding, and ffmpeg constraints

- **Single `PlaybackEngine` in `AppState`.** `app/src-tauri/src/state.rs` owns one `Arc<PlaybackEngine>` (`crates/audio/src/playback.rs`) with one `cpal::Stream`, lock-free `rtrb` rings, cubic `perceptual_gain` smoothing, 45 s `IDLE_RELEASE`, device hot-swap handling, and `VisualizerTap`. Running Quick Double as a second source mode inside `PlaybackEngine` (swapping between single-track `DecodeSession` and a lock-free `DoubleDeckMixer`) avoids two CoreAudio streams competing for the output device and inherits device selection, hot-swap, idle release, and visualizer tapping automatically.
- **Bounded window decoding.** `Decoder::seek_to_frame` (`crates/audio/src/analysis/decode.rs`) performs sample-accurate Symphonia seeks with lossy preroll (`LOSSY_SEEK_PREROLL_FRAMES = 2_048`), and `crates/ffmpeg/src/decode.rs` supports `-ss` seeking over stdout PCM (adding `-t` or stopping after N frames is straightforward).
- **Resampling vs. time-stretching.** `rubato` 5.0.0 (`crates/audio/src/resample.rs`) is already in the workspace and handles high-quality varispeed resampling (tempo and pitch linked), but cannot preserve pitch.
- **FFmpeg sidecar policy (`engineering/decisions/ffmpeg.md`).** The planned release ffmpeg sidecar is static, audio-only, and LGPL (`--disable-everything`, no `--enable-gpl`). Its current filter list is `aformat,anull,aresample,astats,ebur128,silencedetect,volumedetect`. `atempo` is native LGPL FFmpeg and could be added to that list, whereas `librubberband` is GPL-2.0+ and does not fit the LGPL sidecar policy. Overtone itself is `GPL-3.0-only`, so linking a GPL-2.0+ or MIT time-stretcher crate directly in Rust is license-compatible, provided any `unsafe` FFI lives inside the external dependency because the workspace sets `unsafe_code = "forbid"`. Because ffmpeg is optional in dev/CI, varispeed via `rubato` must remain available as a zero-dependency fallback.

### Frontend and hotkey constraints

- **Keep-mounted views.** `App.tsx` tracks `visited: ReadonlySet<View>` and renders `<section className="view-slot" hidden={v !== view}>`. Quick Double must follow this pattern and reuse canvas waveform, `SECTION_COLORS_CSS`, and 4-lane instrument rendering patterns from `app/src/components/Waveform.tsx` and `app/src/components/ExpandedScrubber.tsx`.
- **Taken hotkeys.** `app/src/hooks/useAppHotkeys.ts` and `app/src/lib/shortcuts.ts` already bind `Space`, `J`, `K`, `←/→`, `Shift+←/→`, `⌥+←/→`, `⌥+Shift+←/→`, `1`–`9`, `T`, `⌘K`, `I`, `Shift+I`, `?`, and `⌘1`–`⌘4` globally. **`D`** (or `Shift+D`) and **`⌘5`** are unused globally. Inside a scoped Quick Double view, `A`/`B` (solo), `X` (swap bass owner), `E` (cycle EQ mode), `R` (jump to pre-roll), and `,`/`.` (nudge) are collision-free.

## Alignment, stretching, and DSP design

### 1. Drop selection, tempo folding, and micro-alignment

- **Tempo folding.** Use the fused BPM from `beat_fusion` (or `KeyBpm.bpm` if no fusion ran). Check `1.0x`, `2.0x`, and `0.5x` octave ratios to pick the smallest stretch from Track B to Track A. Warn in the compatibility strip when stretch exceeds 6 to 8%, when `GridReview` is set, or when `MusicSummary.variable_tempo` is true.
- **Drop anchor.** Default each deck to its first `SectionKind::Drop` snapped to the nearest downbeat (`bars`/`downbeats`), with a selector for other detected drops and any parsed Serato hot cues. Start playback 8 or 16 bars before the drop (pre-roll) so the buildup and phrasing are audible.
- **Transient micro-alignment (±35 ms).** Neural beat trackers can land 10 to 25 ms off a kick transient, causing audible kick flamming. After aligning drop downbeats, compute low-passed (< 150 Hz) onset envelopes for the first 4 to 8 bars of both drops and cross-correlate over ±35 ms to find the residual offset. Apply that offset as the initial micro-nudge value while letting the DJ override it manually.

### 2. Pitch-preserving time-stretching

Resampling alone shifts pitch (~0.5 semitone for a 3% tempo match), causing false negatives on in-key pairings. Default to pitch-preserving time-stretching (**Master Tempo** on) with an optional **Repitch** toggle (`rubato`).

Before locking in a stretching backend, benchmark candidates on Apple Silicon (`aarch64-apple-darwin`) and record results in `engineering/decisions/`:

| Candidate | License | Notes |
|---|---|---|
| Rubber Band (`librubberband` R3 finer, via Rust crate) | GPL-2.0+ | Best percussive transient preservation; GPL-3.0-only compatible when linked in Overtone (not in the LGPL ffmpeg sidecar) |
| Signalsmith Stretch | MIT | Modern phase-locking and transient handling, small footprint |
| `overtone-ffmpeg` `atempo` | LGPL | Zero new Rust crates, fits LGPL sidecar policy; WSOLA smears transients more beyond ~4% stretch |
| `rubato` varispeed | MIT | Already in workspace; always available for **Repitch** mode and fallback when pitch-lock is unavailable |

Keep a `TimeStretcher` trait in `overtone-audio` so backends can be swapped cleanly and unit tests run on all platforms.

### 3. Auto-EQ, loudness matching, and master limiter

- **3-band Linkwitz-Riley (LR4, 24 dB/oct) isolator.** Two cascaded 2nd-order Butterworth low-pass and high-pass filters per crossover (~220 Hz Low/Mid, ~2.8 kHz Mid/High) in pure safe Rust. Sums magnitude-flat when all bands are at 1.0 and gives clean full kills without comb filtering.
- **Loudness matching.** Measure each deck's drop level from `MusicMap.loudness` over the drop section (falling back to `LoudnessReport.integrated_lufs` or measured window RMS) and trim both decks to a common target (~-12 LUFS) before summing so a hotter master does not bury an older track.
- **Blend presets and 1-key bass swap:**
  - **Double Drop (Bass Swap):** Track A plays full during pre-roll; Track B enters with Low killed (0%) and Mids/Highs faded in over 8 bars. At the drop, one deck owns 100% Low while the other stays at 0% Low with a gentle -2.5 dB Mid dip. Pressing `X` flips bass ownership instantly.
  - **Vocal-Aware Auto-EQ (when `MusicMap` is present):** Drive smoothed (200 to 300 ms) Mid ducking (~-3.5 dB) on the non-vocal deck when only one track has vocal activity > 0.30. When both decks have active vocals simultaneously, flag a **Vocal clash** badge and shade those bars on the dual waveform.
  - **Drop Swap (Clean Transition):** Track A plays through the buildup and cuts/fades out on the drop downbeat as Track B enters full-range, testing sequential transitions instead of layered doubles.
- **Master soft-knee limiter.** Transparent limiting above -1 dBFS on the summed stereo bus prevents transient clipping without pumping.

## Crate boundaries

- **`crates/model`:** Pure IPC types (`DoublePlan`, `DoubleDeck`, `DoubleAnchor`, `DoubleCompatibility`, `DoubleEqPreset`, `DoubleState`) deriving `ts_rs::TS` + `#[ts(export)]`.
- **`crates/audio`:** Safe-Rust LR4 3-band EQ, soft-knee limiter, low-band transient micro-aligner, `TimeStretcher` trait and backends, bounded window decoder, and the lock-free `DoubleDeckMixer` mode inside `PlaybackEngine`. No dependency on `overtone-library` or `overtone-sync-*`.
- **`crates/core`:** Candidate compatibility scoring (octave-folded BPM, `MusicalKey::is_camelot_adjacent`, `MusicSummary` flags), drop and Serato cue anchor resolution, vocal-clash interval detection, and `MusicMap`-driven EQ automation envelopes.
- **`app/src-tauri`:** Thin `async` commands using `spawn_blocking` for decoding/stretching/micro-alignment, never holding the library mutex during audio work.
- **`app/src`:** Keep-mounted Quick Double view (or drawer) with a compatibility header, dual stacked drop-locked waveforms, anchor selectors, candidate picker for Deck B, and scoped keyboard shortcuts (`D`/`⌘5` to open, `Space`, `A`/`B`, `X`, `E`, `R`, `,`/`.`).

## Implementation phases

1. **Listening and stretcher spike (`crates/audio/examples/`).** Build a small example/CLI harness that loads two files from `local/music`, resolves drops via `beat_fusion` and `MusicMap`, runs ±35 ms transient micro-alignment, applies LR4 auto-EQ, loudness trim, and soft limiting, and plays via `cpal` (or writes a preview WAV). Benchmark time-stretcher candidates on Apple Silicon across ~10 real pairs (DnB, UKG, house, half-time, vocal clash) and record the choice in `engineering/decisions/`.
2. **Core planner and `PlaybackEngine` mixer mode.** Move pure alignment, compatibility, vocal-clash, and EQ-envelope logic into `overtone-core` (unit-tested with synthetic `MusicMap`s and `overtone-testkit` fixtures). Add the lock-free `DoubleDeckMixer` mode to `overtone-audio`'s `PlaybackEngine`.
3. **Desktop UI and Tauri commands.** Add `#[ts(export)]` model types, Tauri IPC commands, the keep-mounted Quick Double view with dual aligned waveforms and fast Deck B candidate cycling, and manual listening checks in [engineering/manual-verification.md](../manual-verification.md).

## Settled Phase 1 decisions

Recorded with Apple M3 measurements in [Quick Double: time-stretching, drop alignment, and isolator DSP](../decisions/quick-double.md):

- **Time-stretching backend:** `signalsmith-stretch` 0.1.3 (`preset_default` + `exact`, MIT) for **Master Tempo** (`617 ms` per 90 s stereo at 48 kHz, `66.3 dB` tonal SNR, `4.17 ms` kick timing error, exact frame count), with `rubato` 5.0.0 sinc for **Repitch** and identity pass-through within `0.01%` of `1.0x`.
- **Window length default:** 16 bars pre-roll + 32 bars post-drop by default, with a 48 bars post-drop option.
- **UI surface:** Keep-mounted top-level **Quick Double** view (`⌘5`, or `D` on one or two selected library tracks) with an integrated in-memory Deck B candidate table below the dual drop-locked waveforms.
