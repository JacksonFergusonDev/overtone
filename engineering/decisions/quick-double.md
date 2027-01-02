# Quick Double: time-stretching, drop alignment, and isolator DSP

Decided December 13, 2026. Implemented in `crates/audio/src/double/`, `crates/core/src/quick_double.rs`, `app/src-tauri/src/commands/double.rs`, and `app/src/components/QuickDoubleView.tsx` ([plan](../plans/quick-double.md)).

## Decision

- Pitch-preserving time-stretching (**Master Tempo**, on by default) uses [`signalsmith-stretch`](https://crates.io/crates/signalsmith-stretch) 0.1.3 (`Stretch::preset_default` with `Stretch::exact`), MIT-licensed, behind a `TimeStretcher` trait in `overtone-audio`.
- Linked pitch-and-tempo stretching (**Repitch**) uses `rubato` 5.0.0 (`Async::new_sinc`), already in the workspace. When the tempo ratio is within `0.01%` of `1.0`, stretching is bypassed so matched-tempo pairs pass through bit-identically.
- The default audition window is **16 bars of pre-roll plus 32 bars after the drop** (48 bars total, about 66 s at 174 BPM or 90 s at 128 BPM, ~33 MB total for two stereo `f32` buffers at 48 kHz), with a **48 bars** post-drop option in the transport bar for longer blends.
- After snapping both decks' drop anchors to their nearest downbeat, a low-band (< 150 Hz) onset cross-correlation pass over `±35 ms` aligns Deck B's kick transients to Deck A's and seeds the manual millisecond micro-nudge.
- Each deck runs through a safe-Rust 3-band 4th-order Linkwitz-Riley (LR4, 24 dB/octave) isolator at 220 Hz and 2,800 Hz with phase-compensated unity summing, drop-level loudness trim to `-12.0 LUFS`, and a soft-knee master limiter above `-1.0 dBFS`.
- Quick Double lives as a keep-mounted top-level view (**Quick Double**, `⌘5`, or `D` on one or two selected tracks in the library table) with an integrated in-memory Deck B candidate table below the dual drop-locked waveforms, so browsing candidates stays one keystroke away without cramping the 840x560 minimum window layout.

## EQ knob law

`eq_gain_from_angle` and `eq_angle_from_gain` in `crates/model/src/double.rs` (with a TypeScript twin in `app/src/lib/quickDouble.ts`) turn an EQ knob's angle into a band gain and back. A knob travels 150 degrees each side of noon. Fully left is silence, noon is unity, and left of noon the linear gain is `(1 + angle / 150)^2`, so 30 degrees left is `0.64`, about -3.9 dB. Right of noon also gives unity, because the engine never boosts.

DJ mixers use different EQ tapers, so no one curve matches them all. This one is simple, has an exact inverse, and reaches true silence at the end of the knob's travel, which lets a drawing of the mixer place each knob from the gain the engine is playing.

The **EQ Blend** preset moves its knobs at a steady rate in angle, not in gain. A slow swap therefore thins the bass: halfway through, both Low knobs are at 75 degrees left, a gain of 0.25 each, so the summed bass is about 6 dB down if the two kicks add in phase and about 9 dB down if they do not. We keep the law and check by ear whether the dip is acceptable ([manual verification](../manual-verification.md)). Its three moves (Deck B's fader up, the EQ swap, Deck A's fader down) are placed so the swap starts on the drop with the default anchor. **Straddle** centers the swap on the drop and **Post-drop** starts Deck B's fader there. Settings that would not fit the 16 bars before the drop and the 32 after it move the swap toward the drop instead of cutting a move short, and the fader length is capped at 16 bars.

## Platter, loop and effect transitions

**Backspin**, **Brake** and **Loop Roll** make Deck A read somewhere other than the timeline. `DeckAutomation::source` (`crates/audio/src/double/platter.rs`) says where: an offset in bars, the platter speed (negative in reverse, `0` stopped) and, for a loop, its length. It is a pure function of the bar position, with the offset integrated from the speed analytically, so seeking, pausing and drawing a deck agree with playback. A loop roll is a jump, so its speed stays `1`. The offset returns to `0` 150 ms after the cut, once the smoothed fader is fully shut.

The move shapes are fixed. A backspin spends the first 15% of its window throwing the platter to 4x in reverse, then constant friction stops it at the drop. Its default window is 2 beats: 1 beat (under half a second at 128 BPM) is too short to hear the spin slow, and a bar is long enough to drain the energy before the drop. A brake decelerates at a constant rate over 1 bar. Output eases out below 0.08x, since a stopped record makes no sound and a held sample would be a DC step; the fade is curved so a backspin does not tick as it reverses. A live change that moves Deck A's read position (solo, preset, duration or anchor mid-move) crossfades over 8 ms, and a change arriving during that crossfade waits for it to finish. A loop roll engages on the beat where its window starts, and each jump back crossfades over 5 ms.

At speed `1` the mixer reads as before, so audio outside a move is untouched and loop passes are exact copies. At any other speed `double/varispeed.rs` reads through a Hann-windowed sinc with four zero crossings per side, which widens with speed to filter out what would alias (8 taps at normal speed, 32 at 4x, never more than 64) from a table built before playback starts.

**Echo Out** and **Reverb Out** each use one send, so their tails are easy to tell apart from **Echo Wash**, which mixes both with a high-pass sweep.

## Why Signalsmith Stretch

Quick Double stretches a 48-to-64-bar stereo window every time you audition a new candidate Track B while Deck A stays cached in memory. The stretcher has to keep kicks sharp and stereo sub-bass phase-coherent for double drops, preserve sustained vocal and pad pitch without WSOLA grain flutter, produce an exact output frame count so bars never drift, and finish in well under a second on Apple Silicon.

## Measurements

Measured on Apple M3 (`aarch64-apple-darwin`, macOS 27.2.1), `--release` (`opt-level = 3`, thin LTO) at 48 kHz stereo across nine configurations.

### Synthetic DSP benchmark (30 s 128 BPM club test signal stretched +3.125% to 132 BPM, and 90 Hz + 440 Hz tone pair stretched +4%)

- **Length error:** output frame difference from `round(input_frames / tempo_ratio)`.
- **Beat error and jitter:** mean absolute timing offset and standard deviation of kick peaks relative to the stretched beat grid.
- **Peak retention:** mean stretched kick peak amplitude relative to the unstretched signal.
- **Pitch SNR:** least-squares signal-to-residual ratio fitting unshifted 90 Hz and 440 Hz sines (higher is cleaner; negative means pitch moved or WSOLA grain splicing modulated phase).
- **Sub-bass correlation:** L/R Pearson correlation below 150 Hz.

| Backend | Length error | Beat error | Jitter | Peak retention | Pitch SNR | Sub-bass correlation |
|---|---|---|---|---|---|---|
| `signalsmith-stretch` 0.1.3 (`preset_default`) | +0 frames | 4.17 ms | 6.16 ms | 76.4% | 66.3 dB | 1.00000 |
| `signalsmith-stretch` 0.1.3 (`preset_cheaper`) | +0 frames | 5.67 ms | 9.47 ms | 75.7% | 44.4 dB | 1.00000 |
| `rubberband` 0.1.7 (R3 Finer, offline, stereo-locked) | +0 frames | 16.58 ms | 14.44 ms | 64.5% | 67.1 dB | 1.00000 |
| `rubberband` 0.1.7 (R3 Finer, real-time, stereo-locked) | +0 frames | 16.09 ms | 14.18 ms | 64.6% | 67.1 dB | 1.00000 |
| `rubberband` 0.1.7 (R2 Faster, offline, stereo-locked) | +0 frames | 6.44 ms | 9.89 ms | 73.2% | -25.6 dB | 1.00000 |
| `timestretch` 0.17.0 (pure Rust + Accelerate) | -1,364 frames | 13.84 ms | 16.15 ms | 70.6% | 71.2 dB | 1.00000 |
| `soundtouch` 0.5.4 (WSOLA) | -2,060 frames | 4.62 ms | 8.93 ms | 77.6% | 4.3 dB | 1.00000 |
| `overtone-ffmpeg` `atempo` (WSOLA child pipe) | +413 frames | 6.37 ms | 7.79 ms | 76.1% | -7.4 dB | 1.00000 |
| `rubato` 5.0.0 sinc (`Repitch` baseline) | +0 frames | 3.06 ms | 7.73 ms | 77.6% | -39.0 dB | 1.00000 |

### Corpus benchmark (10 `local/music` DnB, Garage, and House tracks, 90 s stereo 48 kHz windows at +3.5% and -5.0%)

Unstretched corpus baseline: mean < 150 Hz L/R sub-bass correlation `0.95200`, mean crest factor `10.32 dB`.

| Backend | Mean time (90 s stereo) | Max time | Throughput | Sub-bass correlation | Crest delta |
|---|---|---|---|---|---|
| `signalsmith-stretch` 0.1.3 (`preset_default`) | 616.8 ms | 653.7 ms | 145.9x RT | 0.95259 | +5.45 dB |
| `signalsmith-stretch` 0.1.3 (`preset_cheaper`) | 429.8 ms | 455.9 ms | 209.4x RT | 0.95240 | +5.59 dB |
| `rubberband` 0.1.7 (R3 Finer, offline, stereo-locked) | 4,162.0 ms | 4,399.9 ms | 21.6x RT | 0.95216 | +5.52 dB |
| `rubberband` 0.1.7 (R3 Finer, real-time, stereo-locked) | 4,149.8 ms | 4,343.3 ms | 21.7x RT | 0.95216 | +5.58 dB |
| `rubberband` 0.1.7 (R2 Faster, offline, stereo-locked) | 698.1 ms | 789.7 ms | 128.9x RT | 0.95273 | +2.81 dB |
| `timestretch` 0.17.0 (pure Rust + Accelerate) | 1,447.2 ms | 1,466.4 ms | 62.2x RT | 0.95490 | +5.51 dB |
| `soundtouch` 0.5.4 (WSOLA) | 4,084.6 ms | 5,386.4 ms | 22.0x RT | 0.95238 | -0.01 dB |
| `overtone-ffmpeg` `atempo` (WSOLA child pipe) | 122.6 ms | 146.1 ms | 734.1x RT | 0.95262 | +0.05 dB |
| `rubato` 5.0.0 sinc (`Repitch` baseline) | 577.7 ms | 618.3 ms | 155.8x RT | 0.95222 | 0.00 dB |

## Candidate evaluation

- **`signalsmith-stretch` 0.1.3 (MIT, 240k+ crates.io downloads, used by GStreamer `gst-plugins-rs`), chosen for Master Tempo:** 6.75x faster than Rubber Band R3 (`617 ms` vs. `4,162 ms` for 90 s stereo), within `0.8 dB` of R3's tonal purity (`66.3 dB` vs. `67.1 dB`), 4x tighter on kick timing (`4.17 ms` vs. `16.58 ms` error) with `76.4%` transient peak retention, exact frame length via `Stretch::exact`, and preserved stereo sub-bass correlation (`0.95259`). `preset_default` beats `preset_cheaper` by `21.9 dB` of tonal SNR at a cost of only `187 ms` per 90 s window.
- **`rubato` 5.0.0 (MIT, already in workspace), chosen for Repitch:** `578 ms` (`155.8x RT`), exact frame length, zero spectral crest expansion. Gives DJs who mix without Master Tempo on CDJs or turntables a true varispeed audition.
- **`rubberband` 0.1.7 (`librubberband` v4.0, GPL-2.0-or-later):** R3 Finer has reference tonal purity (`67.1 dB`) and runs on Apple Accelerate `vDSP`, but `4.16 s` per 90 s window makes rapid Deck B candidate flipping sluggish, and its multi-resolution low-frequency window softens kick peaks (`64.5%` retention, `16.58 ms` timing spread). R2 Faster is still slower than Signalsmith Stretch (`698 ms`) with lower transient and tonal fidelity.
- **`timestretch` 0.17.0 (MIT, pure safe Rust + optional Accelerate):** Clean steady-tone SNR (`71.2 dB`), but `2.3x` slower than Signalsmith Stretch (`1,447 ms`), short by `1,364` frames (`28.4 ms`), and exhibits `16.15 ms` transient jitter.
- **`soundtouch` 0.5.4 (LGPL-2.1) and `overtone-ffmpeg` `atempo` (LGPL):** Time-domain WSOLA splicing preserves raw sample crest factor (`~0 dB` crest delta) but causes severe phase discontinuities on sustained tones (`4.3 dB` and `-7.4 dB` Pitch SNR, audible as flutter on vocals and synth pads beyond about 3 to 4% stretch) and non-exact output frame counts; `atempo` also depends on an external `ffmpeg` binary in development and CI.

Note that all spectral/phase-vocoder stretchers (`signalsmith-stretch`, `rubberband`, `timestretch`) add ~`+5.5 dB` of peak-to-RMS crest factor on brickwall-limited `-0.1 dBFS` club masters due to phase dispersion across frequency bins. Trimming both decks to `-12.0 LUFS` at the drop and running the summed bus through a soft-knee master limiter above `-1.0 dBFS` prevents any inter-sample or transient clipping during playback.
