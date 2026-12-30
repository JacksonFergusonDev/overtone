# Audio quality analysis and spectral forensics

Decided November 26, 2026. This records how Overtone detects suspected fake lossless files, upscaled lossy files, and fake hi-res containers, why verdicts only flag tracks for human review, and which Rust crates power the pipeline.

## Problem

DJ libraries commonly pick up files whose container claims higher fidelity than the underlying audio:

- **Fake lossless (lossy-to-lossless transcode):** an MP3, AAC, Opus, or Vorbis file decoded and re-wrapped into `FLAC`, `WAV`, `AIFF`, or `ALAC`.
- **Upscaled lossy (lossy-to-lossy transcode):** a 128 kbps or 192 kbps MP3 re-encoded at 320 kbps.
- **Fake hi-res:** 44.1 kHz or 48 kHz CD/lossy material upsampled into a 96 kHz or 192 kHz container with empty upper spectrum.

## Detection approach

1. **Decode actual PCM audio, ignoring container claims.** Decode across `FLAC`, `WAV`, `AIFF`, `ALAC`, `MP3`, and `M4A/AAC` using pure-Rust `symphonia`. Record declared container format, sample rate, bit depth, and reported bitrate alongside the decoded PCM stream.
2. **Windowed FFT spectral cutoff estimation.** Sample multiple windows across the active body of the track (skipping leading/trailing silence) using a Blackman-Harris window via `rustfft` to minimize spectral leakage from loud low-end sub-bass (critical for electronic and dub music). Compute the average and peak-relative power spectral density and locate the effective high-frequency shelf/cliff:
   - ~16 kHz hard shelf inside a 320 kbps or lossless container strongly indicates a ~128 kbps lossy origin.
   - ~18 to 19 kHz shelf indicates ~192 kbps origin.
   - ~20 to 20.5 kHz brick-wall shelf inside a lossless container indicates a 320 kbps MP3/AAC transcode (true 44.1 kHz lossless typically carries energy up to ~21 to 22.05 kHz).
   - Empty spectrum above 22.05 kHz inside a 96 kHz or 192 kHz container indicates fake hi-res upsampling.
3. **Additional integrity signals (Phase 2+):** peak clipping / true-peak ceiling checks, dynamic range / LUFS loudness measurement, and optional brick-wall steepness scoring (distinguishing an encoder low-pass cliff from a gentle analog roll-off).
4. **Parallel batch scanning.** Use `rayon` across tracks; compile `overtone-audio` at `opt-level = 3` in dev builds so library scans stay fast during development.

## Prior art surveyed

- **`lossless-checker`** (`NaughtyDogOfSchrodinger/lossless-checker`, Rust): pure-Rust reference architecture using `symphonia` + `rustfft` with Blackman-Harris windowed FFTs and peak-relative cutoff cliffs for fake lossless and fake hi-res detection.
- **`flaccheck`** (`dasunNimantha/flaccheck`, Rust): multi-tier forensic detectors (spectral cutoffs, brick-wall fingerprints, MDCT quantization residuals, fake hi-res padding).
- **`flac-detective`** (Python): traffic-light verdict model (`AUTHENTIC`, `WARNING`, `SUSPICIOUS`, `FAKE_CERTAIN`).
- **Spek** and **Fakin' The Funk**: manual visual spectrogram verification (Spek) and proprietary Windows-only GUI batch checking (Fakin' The Funk).

## Safety invariant: flag, never auto-delete

Spectral cutoff heuristics have known false positives on genuinely warm or lo-fi recordings, vinyl rips, older masters, and heavily low-passed dubs or electronic productions. Therefore:

- Overtone assigns a structured verdict (`Pass`, `Warning`, `Suspect`, or `Unchecked`) with measured cutoff frequency, confidence, and reason.
- Flagged tracks are never deleted or quarantined automatically. Instead, the desktop app pairs each flagged track with an **in-app spectrogram view** (rendered in `overtone-audio` and displayed in the UI) and instant playback so you can verify by eye and ear, then mark a track as **Verified OK** (dismissing the false positive) or **Replace / Remove**.

## Waveform peaks and spectrogram rendering

Because `overtone-audio` already decodes every track during ingest and quality scanning, it computes and caches two compact visual assets in the same pass:

- **Downsampled waveform peak array** (for example, 800 to 1,200 min/max amplitude buckets per track) stored in SQLite or app cache for instant clickable scrubbing in the Tauri frontend.
- **Spectrogram image** (PNG, generated on demand or cached for flagged tracks) so you never need to leave Overtone for Spek when checking a suspicious file.

## Spectrogram compared with Spek

Decided December 1, 2026. DJs judge a transcode by comparing against [Spek](https://github.com/alexkay/spek) (0.8.5), so the same file should look alike in both. Reading Spek's source and comparing renders of four `local/` files gave these differences and decisions:

| | Spek 0.8.5 | Overtone before | Overtone now |
|---|---|---|---|
| Window and FFT | Hann, 2048 points at any sample rate (21.5 Hz bins at 44.1 kHz) | 4-term Blackman-Harris, 8192 points (16384 above 88 kHz), shared with the verdict analysis | Unchanged. Finer bins are averaged into 512 rows, and the shared window keeps the image consistent with the verdict |
| Level | `10 log10(abs(X)^2 / n^2)`, no window correction, averaged in dB, 0 to -120 dB | Tonal dBFS (a sine reads 0 dB), averaged as power, same range | Offset so broadband noise reads what Spek shows: -9.8 dB at 8192 points (-7.3 for window and FFT length, -2.5 for averaging in dB) |
| Palette | SoX default; also "spectrum" and "mono" | Magma | SoX, ported from Spek. The other two weren't ported: `analysis/mod.rs` doesn't export a palette option, and one default is what DJs recognize |
| Frequency axis | Linear 0 to Nyquist, 1, 2, 5, 10, or 20 kHz steps with 3 label heights between ticks, labelled "N kHz" | Fixed steps, bare numbers | Same rule, measured against the image's real height; log axis kept |
| Time axis | 0:00 to the end, steps of 1 s to 30 min with 1.5 label widths between ticks | None | Same rule |
| Colour scale | Palette bar with dB ticks (0 to -120) | None | Same |

What Overtone keeps over Spek: the optional log frequency axis, the cutoff marker with its measured frequency, and an image rendered in the same pass as the verdict (no second decode). The cached image name now carries a spectrogram version (`SPECTROGRAM_VERSION` in `app/src-tauri/src/commands/quality.rs`), separate from the analyzer version, so a rendering change regenerates images without reanalyzing the library.

A sine reads about 2.5 dB lower than in Spek (-14.5 against -12 dB) because noise, not tones, sets the calibration. Side by side on a genuine full-band FLAC, a 15.8 kHz ceiling, and a 20.4 kHz wall, the palette, the wall positions, and the brightness of the mid and treble bands agree to within a shade. Overtone's columns look slightly noisier because it averages fewer frames per pixel.

## Analyzer version 1

`overtone_audio::analysis::analyze` decodes each file once, read-only, with `symphonia` 0.6.1 (pinned) and accumulates everything in that pass: a Welch-averaged spectrum of the mono mix (4-term Blackman-Harris, 75% overlap, FFT size chosen for about 5.4 Hz bins at any sample rate: 8192 at 44.1/48 kHz, 16384 at 88.2/96 kHz), a 99th-percentile peak-hold per 16-bin band, 1,200 min/max waveform buckets, sample peaks, clipping runs, and optionally a spectrogram. Thresholds and the reasoning behind each rule are in `crates/audio/src/analysis/verdict.rs`.

- **Wall detection.** A wall is the lowest frequency from 11 kHz up where the median-smoothed mean spectrum falls at least 20 dB between 250-1000 Hz below and above it (12 dB onto a floor flat to within 1 dB over 2 kHz or more, which is what clipping splatter or dither looks like), the mean never rises more than 10 dB past it, and the peak-hold above it stays at least 20 dB under the program just below it. Its local slope over 500 Hz is reported in dB/octave; 250 dB/oct or more with a flat floor is a hard (encoder-like) wall.
- **Sporadic content.** If the peak-hold rises 12 dB over the floor somewhere more than 1.5 kHz above a wall, some passages carry treble a lower-bitrate source could not have kept. In a lossy file this is usually an encoder dropping its top band in busy passages, so the verdict is at most Warning. In a lossless file a hard wall at 15-17.2 kHz stays Suspect with lower confidence, because decoding a loud MP3 to 16-bit clips and splatters into the empty band.
- **Waveform encoding.** The library stores waveform peaks as an opaque blob from `Waveform::encode`: one version byte (1), then a signed 8-bit min and max per bucket (`round(x * 127)`), about 2.4 KB per track.
- **Spectrogram.** 8-bit indexed PNG, Spek's SoX palette (magma before December 1, 2026), 0 to -120 dB on Spek's level scale, linear or log frequency, rendered from the same FFT frames (no second decode), written atomically through `overtone-fs`. See [Spectrogram compared with Spek](#spectrogram-compared-with-spek).
- **Failures.** HE-AAC (declared, or implied by an AAC stream at 24 kHz or less) and 32-bit FLAC are refused before decoding. Since analyzer version 2, HE-AAC is also caught after decoding when an AAC stream yields about half its declared frames (Apple's encoder signals SBR in a way Symphonia misses, so it silently decodes only the half-rate core), and every file Symphonia refuses or fails on is decoded through ffmpeg instead when ffmpeg is installed ([ffmpeg](ffmpeg.md)); its report says so. Damaged packets are skipped. A truncated file is analyzed on what it holds. Panics are caught per track with `catch_unwind`, which needs unwinding, so the workspace release profile keeps the default `panic = "unwind"`.

### Thresholds

| Rule | Lossless 44.1/48 kHz | Hi-res (88.2 kHz and up) | MP3 / AAC |
|---|---|---|---|
| Hard wall 15-17.2 kHz, nothing above | Suspect (128 kbps origin) | Suspect (fake hi-res) | Suspect if 1.5 kHz or more under the bitrate's expected cutoff, Warning if 0.7 kHz under, else Pass |
| Hard wall 17.2-19.6 kHz | Suspect if at least 600 dB/oct, 30 dB drop and 30 dB peak-hold gap, else Warning | Suspect | as above |
| Hard wall 19.6-20.8 kHz | Warning (a 320 kbps transcode or a genuine master); lower confidence since version 3 when no frame grid is found | Suspect | as above |
| Hard wall under 15 kHz | Warning (low bitrate or deliberate filter) | Suspect | as above |
| Soft shelf (80-250 dB/oct) under 20.8 kHz | Warning | not flagged on its own | as above |
| Wall with sporadic content above | Warning (Suspect kept at 15-17.2 kHz) | not flagged | Warning if under the Suspect margin, else Pass |
| No wall, content reaches 20.8 kHz | Pass | Pass if content above 24.5 kHz, else Warning | Pass if within 0.7 kHz of the expected cutoff |
| No wall, content stops earlier | Inconclusive | Warning | Warning if 1.5 kHz under the expected cutoff and the program is louder than -75 dB, else Inconclusive |
| Under 2 s of audible audio | Inconclusive | Inconclusive | Inconclusive |

Expected lossy cutoffs come from LAME 3.100's lowpass table less tolerance for other encoders: 112-143 kbps 15.5 kHz, 144-175 kbps 16.8 kHz, 176-223 kbps 17.8 kHz, 224-287 kbps 18.8 kHz, 288 kbps and up 19.5 kHz; AAC 0.5 kHz lower. The bitrate is measured from compressed packet sizes, not read from tags, so embedded artwork doesn't inflate it.

## Analyzer version 2: ffmpeg fallback and integrity checks

Decided November 27, 2026 (Phase 6 step 4). The spectral heuristics are unchanged; version 2 only means more files can be analyzed, so an audit after upgrading reanalyzes everything once. On `local/` the verdicts are identical to version 1 (1,092 pass, 39 warning, 15 suspect, 5 inconclusive, in 105 s on 4 threads). None of the 69 M4A files there are HE-AAC: all decode within 0.06% of ffmpeg's length.

`overtone-cli audit --integrity` decodes each file in full with ffmpeg (`-err_detect crccheck+bitstream+buffer`) and stores every error line beside the verdict. It is a separate, opt-in pass because it costs as much as the audit. Two refinements came from running it on `local/` (1,151 files, 106 s):

- **Artwork noise.** ffmpeg probes embedded artwork even when only audio is mapped, so a mislabelled cover ("Invalid PNG signature" on a JPEG) looked like damage. Lines from image decoders and "Last message repeated" are dropped.
- **Junk at the edges.** 36 files, mostly MP3s, report "Header missing" only in their last seconds, where zero padding or leftover bytes sit before an ID3v1 tag. A file with errors is checked again without its first 0.5 s and last 2.5 s; if that decodes cleanly it is recorded as edge-only, which `ls --damaged` leaves out and `show` explains.

That leaves 16 files with errors inside the music: 14 MP3s on which ffmpeg reports `bits_left` warnings in most frames (from 2 to 47,011 lines), one MP3 with corrupt frames, and one WAV ffmpeg can't open at all (lofty can't read its chunk sizes either). Whether the `bits_left` files sound damaged is a listening check in the [manual verification checklist](../manual-verification.md).

### Loudness, peaks, and leading silence (Phase 6 step 6)

The same pass measures integrated loudness (EBU R128) and loudness range (EBU Tech 3342) with `ebur128` 0.1.11 (MIT, a port of libebur128), true peak (4x oversampled) and sample peak over all channels, clipped runs (3 or more consecutive full-scale samples in a channel, already counted for the verdict), and leading silence (time before the first sample above -60 dBFS). They are stored in `loudness_reports` and shown by `overtone-cli show`. They are reports only: Overtone never changes gain or trims silence, which would shift every cue point.

Cost, from `cargo run --release -p overtone-audio --example loudness_bench` on 20 files (97 minutes of audio, single-threaded): the full analysis took 15.4 s, of which integrated loudness alone costs 3.8 s, loudness range 1.1 s more, sample peak 0.6 s, and true peak 3.8 s. Per-sample K-weighting and oversampling cost about as much as the rest of the analysis, so the first audit of a library takes roughly twice as long: 238 s for the 1,151 files on `local/`, against 105 s before, though that run came right after a 106 s integrity pass on the same fanless Mac, so some of it is thermal. Later audits only analyze new tracks. A meter in f32 with NEON, or running it on its own thread beside the FFT, are the options if this matters.

True peak and sample peak no longer come from `ebur128`. `analysis::true_peak` uses the same 48-tap polyphase filter, coefficients, and summation order, so its readings are bit-identical (tested against `ebur128` at 44.1, 48, 96, and 192 kHz, mono to 5.1, at several block sizes), but it skips every 8-frame block whose loudest input times the filter's largest gain can't beat the running peak. The filter has no feedback, so skipping is exact. Sample peak is the per-channel maximum the analysis already tracked. `ebur128` now only measures integrated loudness and loudness range. From `cargo run --release -p overtone-audio --example analysis_bench` on 39 files from `local/music` (164 minutes, FLAC, MP3, M4A, and WAV, single-threaded, warm cache, mean of two runs), analysis fell from 25.6 s to 21.6 s (16%), with identical loudness, true peak, sample peak, and verdicts for every file. Gating blocks of 8 frames measured 21.6 s, 16 frames 21.7 s, 32 frames 21.9 s, 64 frames 22.2 s, and 128 frames 22.8 s.

Rendering a spectrogram in the app reruns the analysis. When the stored report is from the current analyzer and the file hasn't changed since, it now skips loudness and keeps the stored values (`AnalysisOptions::skip_loudness`): 11.9 s for the same 39 files, against 26.3 s before.

On `local/`: average integrated loudness -7.5 LUFS (from -29.1 to -1.6), 1,067 of 1,151 files with a true peak above 0 dBTP, 703 with clipped runs, and 48 with half a second or more of leading silence (up to 6.1 s). Modern club masters are loud and clip routinely, so these are information for the DJ, not verdicts.

## Analyzer version 3: frame-grid detector

Decided December 1, 2026. The spectrum can't tell a LAME V0 or 256 kbps AAC transcode from a genuine file, because those encoders keep content to the top of the band (S5 below), and it can't tell a 320 kbps transcode from a master with its own 20 kHz low-pass. Version 3 adds a second signal for lossless containers that doesn't depend on the spectrum: the frame grid a lossy encoder leaves in decoded audio. The code is `crates/audio/src/analysis/frame_grid/`.

### Method

An MP3 encoder cuts audio into granules of 576 samples and an AAC-LC encoder into frames of 1024, transforms each one, and quantizes the coefficients, many of them to exactly zero. Decoding inverts the transform, so running the encoder's own analysis transform on the decoded audio at the original alignment gives the quantized coefficients back, and every zero reads at the 16-bit rounding floor. One sample off, the zeros fill in with leakage from their neighbours. A decoded lossy file therefore has one phase (sample offset modulo the frame length) at which an unusual share of coefficients vanish, the same phase throughout the track. Genuine audio has no such phase. This is the "inverse decoder" idea (Moehrs, Herre and Geiger, AES 2002) used in MP3 double-compression forensics (Yang, Shi and Huang, 2009).

- **Transforms.** MP3: the MPEG-1 Layer III analysis filterbank (32-band polyphase filter from ISO/IEC 11172-3 Annex C, 18-line MDCT over a 36-sample sine window, long blocks only, alias-reduction butterflies), written from the standard. AAC: a 2048-sample MDCT with each of the two long windows AAC-LC can signal: sine (Apple's encoder) and Kaiser-Bessel-derived with alpha 4 (ffmpeg's encoder). Each hypothesis needs its own window; a sine scan doesn't see a KBD grid.
- **Counting.** A coefficient counts as zero below 4 times the RMS that 16-bit rounding noise alone produces in that transform. Lines from 0.5 to 16 kHz are counted. Above 16 kHz, a low-passed source (lossy or genuine) is empty at every phase, which only dilutes the contrast; counting up to 20 kHz missed one of four Apple 256 kbps transcodes.
- **Segments.** While the analysis streams, the mono mix is sampled in segments of 8,192 samples, first every 65,536 samples; past 16 segments every other one is dropped and the spacing doubles, so 8 to 16 segments cover any track. Segments under -50 dBFS are skipped, and fewer than 4 usable segments means no search.
- **Search.** For each hypothesis, two segments (at a third and two thirds of the usable ones) are scanned at every phase (576 or 1024) over 4 MP3 granules or 3 AAC frames. A phase standing 8 robust standard deviations (1.4826 times the median absolute deviation, floored at the binomial standard deviation) above the segment's other phases becomes the candidate. Every usable segment then compares the candidate (8 granules or 6 frames) with control phases (the 17 other granule starts that share its 32-sample polyphase offset for MP3, 16 phases 61 samples apart for AAC). A segment confirms the grid when its zero share is 4 standard deviations above the controls and 1.5 times their mean. A grid counts when at least 3 segments, and a third of all usable segments, confirm it.
- **Scope.** Only lossless containers at 48 kHz or below. MP3 and AAC files carry their own grid, and hi-res files made from lossy audio were resampled, which erases it.

### Verdict rules

- Lossless file with a grid: **Suspect** whatever the spectrum shows, confidence 0.75 + 0.2 times the share of confirming segments. The reason names the codec, the confirming segments, and the cutoff if there is one, or says the source was a high-bitrate encode that keeps content to the top of the band.
- Lossless file with a hard wall at 19.6-20.8 kHz, no sporadic content above it, and a search that ran and found no grid: still **Warning**, at lower confidence (0.2-0.35 instead of 0.35-0.6), with a reason saying no grid was found. A clean search only rules out an MP3 or AAC long-block grid; an Opus, Vorbis, or resampled source leaves none either. The first version 3 build made these Pass, which took 13 files on `local/` out of review on absence of evidence; the maintainer chose to keep them up for review instead (December 1, 2026).
- Everything else is unchanged. A clean search doesn't clear lower walls: a 15-19.6 kHz wall in a lossless file is still most likely a lossy source, possibly one the search can't see (below).

### Alternatives considered

- **flaccheck's quantization detector** (MIT). Its "MDCT residual" runs a 1024-point MDCT without a window at six fixed positions, never searching for the encoder's frame alignment, so it can't find a lattice that only exists at one phase; its MP3 check is the largest band-to-band energy ratio (a cutoff detector) plus granule energy variation, which any music has. Neither was ported or used as a dependency.
- **flac-verifier** (AGPL): its README describes per-codec MDCT lattice checks; only the idea was used, no code.
- **A plain MDCT for MP3.** A 1152-sample sine MDCT at hop 576 found no grid in V0 transcodes; the hybrid filterbank is needed.
- **mp3guessenc** (LGPL) for reading the LAME header of MP3 files was left out of this package: it doesn't help lossless files, where the grid detector now does the work.

The only new dependency is `rustfft` 6.4.1 (MIT or Apache-2.0, already in the tree through `realfft`), for the complex FFT inside the AAC MDCT. The ISO synthesis window table is copied from Symphonia 0.6.1 into its own file, which stays MPL-2.0 (`frame_grid/iso_window.rs`); the analysis window is that table divided by 32.

### Measurements

Synthetic transcodes, made from 40 s of four genuine CD-quality FLACs from `local/music` (`cargo run --release -p overtone-audio --example frame_grid_survey -- <list>`):

| Source | Grid found | Verdict before | Verdict now |
|---|---|---|---|
| Genuine (4) | 0 | 4 Pass | 4 Pass |
| LAME V0 (4) | 4 MP3 | 3 Pass, 1 Warning | 4 Suspect |
| LAME 320 kbps (4) | 4 MP3 | 1 Pass, 3 Warning | 4 Suspect |
| LAME 128 kbps (4) | 4 MP3 | 3 Suspect, 1 Warning | 4 Suspect |
| Apple AAC 256 kbps (4) | 4 AAC (sine) | 4 Pass | 4 Suspect |
| ffmpeg AAC 256 kbps (4) | 4 AAC (KBD) | 4 Pass | 4 Suspect |

Robustness on two of the sources: the grid survives a 24-bit decode, a -3 dB gain change, `lame --decode` instead of ffmpeg, LAME V2, Apple AAC 320 kbps, and a V0 encode at 48 kHz. It does not survive resampling the decoded V0 to 48 kHz. Genuine files with a -3 dB gain change or an extra 19 kHz low-pass show no grid.

On `local/` (1,151 files, release CLI against a temporary library, `audit --all`, 4 threads): 1,090 pass, 33 warning, 23 suspect, 5 inconclusive, against 1,092, 39, 15, and 5 for version 2 (as first measured, before the 13 clean steep walls below went back to Warning: 1,103, 20, 23, 5). The search ran on all 430 lossless files (the 69 M4A files are AAC and skip it) and found a grid in 11. Chance candidates (a phase that passed the scan but wasn't a grid) confirmed in at most 2 segments; the 11 grids confirmed in 5 to 16. Changed verdicts:

- **Pass to Suspect (3):** "05 Danger (Habstrakt VIP)" (AAC, 11 of 14 segments), and "17 - YUCK" (MP3, 6 of 16) and "18 - DAMN" (MP3, 9 of 10) from the album *BRAVE*, both at the same grid phase, which suggests the same decoder made the whole album.
- **Warning to Suspect (5):** Danny Byrd "Sweet Harmony" (AAC, 16 of 16, 18.6 kHz cutoff), Danny Byrd "Red Mist VIP" (MP3, 15 of 16, 20.1 kHz), "Face to Face Again (Seba remix)" (MP3, 8 of 9, 20.1 kHz), DJ Luck & MC Neat "Poision" (AAC, 9 of 13, 18.8 kHz), and Y U QT "Hyph Mngo Dub" (MP3, 5 of 9, 20.3 kHz).
- **Warning at lower confidence (13):** steep 19.7-20.8 kHz walls with no grid (Pass in the first version 3 build): Bring Me The Horizon "Can You Feel My Heart (Sota Remix)", Koven "The Outlines", "Forbidden Feelingz", Jungle "Back On 74 (waypoint edit)", Calibre "Even If", efan "SO U KNO" and "WHITE NOISE" bootlegs, SP.MC "Big Request", "Saving Flowers", Salute "Double Luxury" and "feel the same x softly", RUFUS "Innerbloom", "All That Matters", and Eric Prydz "Sunset At Café Mambo".

The two lossless Suspects from version 2 ("Rolling In The Deep (Dimension DNB Remix)" and "Work (Proppa x Rich DietZ…)") stay Suspect and now show AAC grids, so their sources were AAC, not MP3 as the spectrum suggested.

Cost: on 42 lossless files from `local/music` (single thread, warm cache, loudness skipped, two runs each), analysis took 36.2 s with the search against 32.5 s without, about 88 ms per file or 11%. Lossy files skip the search. The full audit took 386 s against 351 s for version 2, but those runs were a day apart on the fanless M3 and the difference is within the thermal spread seen in S8.

### Limitations

- Resampled, time-stretched, or otherwise processed lossy sources lose the grid (version 8 [recovers 44.1/48 kHz conversions](#analyzer-version-8-resampled-grids)), and Opus, Vorbis, and AAC short blocks or other frame sizes aren't searched. A clean search therefore only clears 19.6-20.8 kHz walls, and those 13 files are listed for a listening check.
- A track that is mostly one sample-exact lossy loop could in principle show a grid. None did on `local/`.
- Two segments are scanned per hypothesis. A transcode whose two scanned segments are both dense, loud passages can be missed; one of 24 synthetic transcodes needed the lower 16 kHz band limit to be found.

## Analyzer version 4: cutoff at the step of a two-step edge

Decided December 10, 2026, after the maintainer saw the reported cutoff sit above the visible drop on a spectrogram. LAME at around 128 kbps leaves a two-step edge: a sharp step at the sfb21 boundary near 16 kHz, a faint shelf of sparse content for up to a kilohertz, then the floor. On `Circadian - Energy In Motion.mp3` (320 kbps from a 128 kbps source) a Welch spectrum reads about +13 dB to 15.5 kHz, -8 dB at the step, -14 to -23 dB across the shelf to 16.5 kHz, -48 dB at 16.7 kHz, and -64 to -69 dB from 17.1 kHz. Version 3 placed the cutoff halfway down the whole fall, at the end of the shelf: 16.7 kHz.

Version 4 keeps finding and measuring the wall the same way (steepness, floor, and kind still come from the halfway point) and only moves the reported cutoff to the step when all of these hold: the curve stays at least `SHELF_BELOW_DB` (12 dB) under the music for `SHELF_MIN_HZ` to `SHELF_MAX_HZ` (0.4 to 1.3 kHz) below the halfway point, the level falls at least `STEP_MIN_DB` (12 dB) across 400 Hz at the top of that run, the shelf sits at least `SHELF_OVER_FLOOR_DB` (10 dB) over the floor, and the step is at or under `SHELF_STEP_MAX_HZ` (17 kHz). The sporadic-content test ("some passages reach…") measures from the end of the shelf, because the shelf's own content isn't evidence of a higher-bitrate source.

The 17 kHz limit came from the first calibration run, which had no limit: it read the transition band of 320 kbps MP3 low-passes (20.5 to 20.1 kHz) and of a WAV master's own roll-off (20.95 to 20.35 kHz, turning a Pass into a Warning) as shelves, and measuring the sporadic test from the step turned one Suspect into a Warning. Results on `local/` are under [Measurements](#measurements).

## Analyzer version 7: wider and fainter two-step shelves

Decided December 23, 2026, after re-auditing with version 6 still placed the cutoff at 16.6 kHz on tracks whose spectrogram dropped around 15.0 kHz with a faint shelf to 16.6 kHz (for example `Oppidan & Cutty Ranks - Armed & Dangerous (Extended Mix) Clean`). `find_wall`'s `drop_at` uses a +/-1 kHz window, so two steps up to about 2.2 kHz apart merge into one cluster and land on the larger shelf-to-floor drop, while version 4's `SHELF_MAX_HZ` stopped looking back at 1.3 kHz and anchored its music reference at a fixed offset below the wall end.

Version 7 widens `SHELF_MAX_HZ` to 2.5 kHz, lowers `SHELF_OVER_FLOOR_DB` to 6 dB, and scans `[end - SHELF_MAX_HZ, end - SHELF_MIN_HZ]` (clamped to `SCAN_MIN_HZ..=SHELF_STEP_MAX_HZ`) directly for a step. A step falls at least `STEP_MIN_DB` (12 dB) across 500 Hz, with at least `STEP_SHARPNESS` (0.65) of that fall within 200 Hz. The shelf above it averages at least `SHELF_BELOW_DB` (12 dB) under the local music just below the step and never peaks within `SHELF_PEAK_BELOW_DB` (8 dB) of it. The cutoff goes to the halfway crossing of that step. That closes the 1.3 to 2.2 kHz blind spot, handles faint shelves and small ripples in the shelf, and keeps rejecting dips where real treble returns before the wall.

- **Sharpness.** Without it, any fade of about 24 dB/kHz or more into a wall passed as a step. A straight fade has 0.4 of its fall within 200 Hz, and at most 0.60 where the fade begins (synthetic spectra, 20 to 44 dB/kHz). The three wide or faint steps checked in real tracks measured 0.69 ("Get Physical"), 0.84 ("Armed & Dangerous"), and 0.86 ("Nefertiti").
- **The lowest step wins.** A shelf can drop again on its way up, sometimes by more than the first step, so the cutoff is the first step, where the music ends, not the largest.
- **Verdicts use the low-pass.** An encoder's low-pass is the end of the shelf (`shelf_end_hz`), not the step. LAME at 160 kbps and V4 can leave a step at 16.0 kHz and a shelf to its low-pass at 17.3 kHz, and judging the step alone called those files re-encoded. A lossy file whose shelf reaches the cutoff expected at its bitrate is now judged by the shelf's end. Lossless files are always judged by it, and so is the likely origin in the reason. The reported cutoff is still the step.

Measured December 23, 2026:

- **Library.** All 1,151 files in `local/music`, compared with version 6 on the spectral rules and the frame grid, without the trained model: 11 cutoffs moved, all in MP3s. Seven moved by 50 Hz. The other four are "Armed & Dangerous" (16.65 to 15.0 kHz), Culture Shock "Get Physical" (16.7 to 15.0 kHz), Peggy Gou "It Goes Like (Nanana)" (16.15 to 15.75 kHz), and "Nefertiti (David Walters Remix)" (16.1 to 15.7 kHz). One verdict changed: "Get Physical", a 192 kbps MP3, went from Warning to Suspect.
- **LAME encodes.** 30 s of each of 24 FLACs from `local/music`, encoded with `lame` at CBR 128, 160, 192, 224, and 256 kbps and at V2, V4, and V5: 11 of 192 cutoffs moved against version 6 and no verdict changed. Judging the step alone had turned 3 of the 48 files at 160 kbps and V4 from Pass to Warning. The 128, 160, and 192 kbps encodes decoded back to WAV kept their verdicts too (72 files).

## Analyzer version 6: trained model second opinion

Decided December 10, 2026, after the [lossprint benchmark](../spikes/quality-detection-survey.md#lossprint-benchmark) and the maintainer's review of the files it flagged.

**Choice.** WAV, AIFF, and FLAC files are also scored by [lossprint](https://github.com/maxdjohnson/lossprint) 1.1.0 (`lossprint` crate, pinned with `=`; MIT code, MIT weights per the [model card](https://huggingface.co/maxdj/lossprint)). It is a 1.4M-parameter CRNN on log spectrograms, run in pure Rust with `tract`, model embedded in the crate and checked by SHA-256 at build time. No other usable model was found (see the survey). It reads ALAC no more than it reads lossy files, so ALAC and lossy files are left to the spectral rules and the frame grid. The training audio's source isn't stated; the weights' own license is MIT.

**Why.** On 66 synthetic transcodes it was right every time, including the MP3 V0 and AAC 256 encodes of one source our frame grid misses and MP3s made from a 19 kHz low-passed copy. On `local/` it agreed with all 10 lossless Suspects, scored 12 of the 13 steep 20 kHz Warnings at 0.000 (the 13th at 0.005), called one Warning Opus at 106 kbps, and flagged 7 Pass files. The maintainer judged at least 4 of the 7 likely fake by spectrogram: a soft low-pass near 16 kHz that loud content still crosses, a shape our 20 dB wall rule doesn't catch.

**How it is weighed** (`analysis/second_opinion.rs`). The model can't say why, so it never decides alone:

| Spectral rules | Model (threshold 0.5) | Verdict | Reason adds |
|---|---|---|---|
| Pass or Inconclusive | lossy | Warning, confidence = model probability | The disagreement and where to look |
| Warning | lossy at 0.9 or more | Suspect | That both checks agree |
| Warning | lossy below 0.9 | Warning | That the model agrees |
| Suspect | lossy | Suspect | That the model agrees |
| Warning | clean | Warning | That it points to a genuine master |
| Suspect | clean | Suspect, confidence × 0.8 | The disagreement, and to trust the specific spectral evidence |
| Pass or Inconclusive | clean | unchanged | nothing |

The report keeps the spectral rules' own verdict and confidence (`spectral_verdict`, `spectral_confidence`) and the model's probability, codec, and bitrate (`model`), so the inspector shows both and marks them when they disagree. Re-rendering a spectrogram reuses the stored opinion instead of scoring again.

**Cost.** About 1.9 s of CPU per track. One scoring run peaks near 500 MB, so at most 2 run at once (a semaphore), whatever the audit's thread count. A full audit of `local/` (1,151 tracks, 430 of them scored) took 716 s on the M3 at 4 threads, against about 5 minutes at version 5, with a 1.7 GB peak.

**Results on `local/`:** 1,082 pass, 39 warning, 25 suspect, 5 inconclusive. The only changes from version 5 are the 7 Pass files the model flagged (now Warning) and Bring Me The Horizon "Can You Feel My Heart (Sota Remix)" (Warning to Suspect, Opus at about 106 kbps).

**Next.** The soft 16 kHz shelf the model catches is worth a spectral rule of our own, so the reason can point at it.

### Core ML backend

Decided December 10, 2026, from the [Core ML spike](../spikes/quality-detection-survey.md#core-ml-conversion). On macOS the model runs on Core ML; Linux and Windows keep `tract` through the `lossprint` crate, which also stays the exact reference. The analyzer version stays 6, because no verdict changed (below).

**Pipeline.** `second_opinion/front_end.rs` is a port of lossprint 1.1.0's private decoder and spectrogram (`src/audio.rs`, `src/spectrogram.rs`, MIT, credited in `THIRD-PARTY-NOTICES.md`). Porting beat asking upstream to expose it: it is about 300 lines whose behavior the weights pin, so it won't drift, and a new API would wait on an upstream release. `scripts/convert-lossprint-coreml.py` (pinned in `scripts/uv.lock`) re-implements the network in PyTorch, loads the ONNX weights (LSTM gates reordered from ONNX's i, o, f, c to PyTorch's i, f, g, o), writes the bitrate head as `exp(x ln 2)`, checks the port against onnxruntime, and compiles one fp16 ML Program per frame count to `crates/audio/models/` with `SHA256SUMS`. The `.mlmodelc` files are embedded with `include_bytes!` and written once to a content-named folder in the temporary directory, because Core ML loads compiled models only from disk. Only the weights are byte-reproducible; `coremldata.bin` changes on every compile.

**Two fixed shapes.** A 14.5 s window is 1,245 frames in the 44.1 kHz family (44.1, 88.2, 176.4 kHz) and 1,356 in the 48 kHz family. One model with both as enumerated shapes converted, but Core ML kept it off the Neural Engine (15 ms a window instead of 3.4-4.0 ms), so there are two fixed-shape models sharing one weights file, embedded once (2.8 MB; `check-added-large-files` excludes `crates/audio/models/`). Windows of any other length go to `tract`: tracks under 14.5 s or just over it, and other sample rates. None of the 430 files in `local/` needed that. 8-bit weights would fit under the 2 MB hook limit (1.4 MB) but moved probabilities by up to 0.008 and bitrates by 4% on synthetic input, against 0.002 and 0.1% for fp16, so fp16 ships.

**Safety exception.** Every `objc2-core-ml` call is `unsafe`, which the workspace forbids. They live in one crate, `crates/coreml` (`overtone-coreml`, about 150 lines), whose lints deny `unsafe` except on blocks marked `#[allow(unsafe_code)]` with a SAFETY comment; callers get a safe `Model::load` and `Model::predict`. Apple doesn't document concurrent predictions on one `MLModel` as safe, so predictions take a lock. At 4 ms a window it never mattered: 8 threads were still faster than 4. Each prediction drains its own autorelease pool, because Rust threads have none.

**Accuracy on `local/`** (`examples/lossprint_backends.rs compare`, all 430 lossless files, read-only): both backends scored every file. The largest probability difference was 0.0019 (mean 0.00005), bitrates differed by at most 0.22%, the most likely codec never changed, and no verdict flipped at 0.5 or 0.9. `tests/lossprint_coreml.rs` repeats the check on synthetic 44.1 and 48 kHz stereo and mono files, and checks that a 10 s file falls back to `tract`.

**Cost on the M3** (macOS 27, release build):

| Measure | tract | Core ML |
|---|---|---|
| One 14.5 s window, model only | about 300 ms, 500 MB | 3.4-4.0 ms (compute units ALL), about 50 MB |
| Scoring the 430 files, 1 thread | | 133 s, 211 MB peak |
| Scoring the 430 files, 4 threads | 518 s, 1.38 GB peak | 40 s, 404 MB peak |
| Scoring the 430 files, 8 threads | | 34 s, 616 MB peak |
| Full audit of `local/` (1,151 tracks), 4 threads | 716 s, 1.7 GB peak (version 6 baseline) | 258 s, 382 MB peak, the same 1,082 pass, 39 warning, 25 suspect, 5 inconclusive |

The audit is now faster than version 5's (about 5 minutes) was without the model. The model's share of a track is now about 24 ms; the rest is decoding six windows and their FFTs. The 2-slot semaphore stays on the `tract` path only. Intel Macs run the same files on CPU and GPU (about 10 ms a window on the M3's GPU); this wasn't measured on Intel hardware.

## Analyzer version 5: Opus sources and padded bit depth

Decided December 10, 2026, from the [quality detection survey](../spikes/quality-detection-survey.md) and its benchmarks.

### Opus edge

Opus codes nothing above its last band edge at 20 kHz, at any bitrate. Decoded, the band above holds a flat wash of leakage 17-26 dB under the music, not the noise floor a mastering low-pass leaves and not the sloping treble of a full-band master. Before version 5, FLACs decoded from Opus at 96 and 160 kbps passed (11 of 12), because the step is smaller than the 20 dB a wall needs, and 256 kbps ones were Warnings.

`Grid::opus_edge` looks for, on the smoothed mean spectrum: a step of `OPUS_MIN_STEP_DB` to `OPUS_MAX_STEP_DB` (15.5 to 40 dB) from 19.3-19.85 kHz to the floor from 20.25 kHz to the top; the halfway crossing within 150 Hz of 20.0 kHz; at least 70% of the step within 200 Hz below to 300 Hz above the edge; and a floor with a standard deviation of at most 1.2 dB and at most 1.25 dB between its lower and upper halves. It needs 1.5 kHz of floor, so 44.1 kHz files and up. A lossless file with the edge is **Suspect**, after the frame grid and before the wall rules.

Calibration, measured on the 18 encodes in the survey (6 genuine FLACs at 96, 160, and 256 kbps with `libopus`) and on `local/`:

| Measure | Opus encodes | Genuine files |
|---|---|---|
| Step | 17.2-26.2 dB | at most 14.1 dB |
| Floor tilt | at most 0.89 dB | 0.65-6.4 dB (Damager 0.65; the benchmark originals with a step over 5 dB, 1.84 and up) |
| Floor spread | at most 0.92 dB | up to 4.07 dB |
| Share of step at the edge | 0.80-0.97 | 0.04-0.81 |

The closest genuine file is Sammy Virji "Damager", a 24-bit Qobuz download with a gentle roll-off from 18 kHz into a flat floor: step 14.1 dB, sharpness 0.78. The first threshold (14 dB) flagged it, so the minimum step sits halfway between it and the weakest Opus encode. That margin rests on 18 encodes of 6 tracks, so a YouTube rip with a quieter top octave could slip under it; noise encodes, which leave a 57 dB step, show the other end of the range is real too. The limits are left there on purpose: past 40 dB, an Opus edge can't be told from a master's own 20 kHz low-pass onto a dither floor.

Not covered: Opus re-encoded to MP3 or AAC (the lossy rules run instead), and Vorbis, whose `libvorbis` encodes weren't available to test.

### Effective bit depth

`bit_depth::BitDepthCheck` recovers the integers from the decoder's `f32` samples for files declaring 17 to 24 bits (exact in `f32`) and ORs their bit patterns, overall and per one-second block. All low bits zero means the audio is that many bits padded; 10% or more of audible blocks with the low 8 bits zero means 16-bit passages spliced into 24-bit audio. A genuine 24-bit block has all 8 low bits zero by chance with odds far below one in a million. Padding doesn't change the sound, so the finding is added to the report's reason and the verdict stays as the spectrum decides.

On `local/`, 91 files declare 24 or 32 bits. The 9 tracks of the Soul Mass Transit System album are 16-bit padded to 24, and Sammy Virji "Never Let You Go" is 16-bit in passages covering about half the track (60-105 s and 150-180 s are padded; the rest uses all 24 bits). 32-bit files are skipped, because `f32` can't hold their low bits.

### Results on the library

`ot audit --all` at version 5 on a copy of `local/`: 1,089 pass, 33 warning, 24 suspect, 5 inconclusive, the same verdicts as version 4. No track there has the Opus edge.

## Analyzer version 8: resampled grids

Decided December 24, 2026, from the [detector benchmark](../spikes/lossless-detector-benchmark.md). The rule was chosen on its development files.

**Frame grid after resampling.** A lossy decode converted between 44.1 and 48 kHz loses its grid at the new rate. When a 44.1 or 48 kHz lossless file shows no grid, the sampled segments are converted to the other rate (`analysis/frame_grid/resample.rs`, a windowed-sinc filter, 48 half-taps, Kaiser beta 10) and searched again. The converter lands each output sample on an instant of the original sample grid, so the encoder's frame alignment survives. Segments are now captured at 9,600 samples so that 8,192 remain after conversion; the native search still reads the first 8,192. A grid found this way is Suspect like any other, and the reason names both rates. In a resampled time stretch or pitch change there is no rate to convert back to, so those are still left to the model. A file trimmed after it was resampled loses the alignment too: a review found none of 14 such files. On a clone of `local/music` (1,151 files) the rule changes no verdict.

**Rejected: the model's bitrate estimate for lossy files.** The model hears every MP3 and AAC file as lossy, so only its bitrate estimate could say anything about one. The rule tried was: score MP3 and AAC files declaring 224 kbps or more, and flag one the model estimates under 180 kbps. It was removed before release, after review:

- The model's authors evaluated it on decoded audio in lossless containers, not on lossy input, so its estimate of an MP3 has no published accuracy.
- The estimate falls as the stereo image narrows. On 30 development sources encoded honestly at 256 and 320 kbps, the median was 257 kbps for ordinary stereo, 198 kbps with the side channel cut to 0.3%, and 156 kbps for dual mono. It flagged 48 of 60 dual-mono encodes and 44 of 60 single-channel ones. ffmpeg's own AAC encoder was also often flagged.
- On the held-out set, it had changed 7 of 191 honest encodes, all from four sources excluded as already flagged.
- A setting with no honest encode flagged on the 30 sources (skip files whose side is more than 30 dB under the mid, and raise the flag only under 170 kbps) left a margin of 4 kbps, chosen on the same files it was measured on, and caught 13 of the 50 MP3 128 to 192 kbps re-encodes that the spectral rules pass (of 96).
- It cost about 310 ms per high-bitrate file on macOS (about 2 s without Core ML).

A rule of this kind needs a model evaluated on lossy input.

## Analyzer version 9: lossy-to-lossy and hi-res upsample forensics

Decided December 27, 2026, from the three blind spots documented in the [detector benchmark](../spikes/lossless-detector-benchmark.md): upsampled 96 kHz files passing when upsampling clips, fake-bitrate lossy-to-lossy re-encodes passing at roughly 50%, and honest 256/320 kbps MP3s of 12 kHz low-passed material falsely flagged. Every rule and threshold was tuned on the development split and synthetic fixtures, then evaluated once on the held-out split. No new external dependencies were added.

### Hi-res upsample forensics (88.2 and 96 kHz)

Upsampling a loud or clipped 44.1/48 kHz master to 96 kHz introduces inter-sample clipping that sprays dead-flat white splatter across 25 to 47 kHz (-82 to -110 dB). Version 8 checked `has_content_above(24.5 kHz)` against `-115 dB`, so that splatter fooled both `genuine_up96` (95.8% missed on held-out) and `mp3_320_up96` / `aac_at_256_up96` (only 6.2% Suspect on held-out, because splatter also tripped `sporadic_content_to_hz`).

- **Ultrasonic band analysis (`Grid::hires_ultrasonic`).** Measures the band above `HIRES_ULTRA_LO_HZ` (25.5 kHz, requiring at least 4 kHz span): `empty` when mean `< -120.0 dB` and 95th-percentile peak-hold `< -100.0 dB`; `flat_splatter` when standard deviation `<= 3.0 dB`, lower-to-upper half tilt `<= 4.0 dB`, and `ultra_hold_p95 - ultra_mean <= 20.0 dB`. Computes the Nyquist drop across 20 kHz (`17.5..19.6 -> 20.5..22.5` and `25..29 kHz`), 22.05 kHz (`19.0..21.2 -> 25..29 kHz`), and 24 kHz (`20.5..23.2 -> 25.5..29.5 kHz`). A hard wall at or below 24.5 kHz ignores `sporadic_content_to_hz` when the ultrasonic band is empty or flat splatter. Otherwise, an empty or flat-splatter ultrasonic band with a drop of at least `HIRES_UPSAMPLE_SUSPECT_DROP_DB` (18 dB) is **Suspect**, 14 to 18 dB is **Warning**, and passing requires non-empty content with `ultra_hold_p95 >= CONTENT_MIN_DB` (-115 dB). Synthetic genuine 96 kHz masters (wideband pink noise, -12/-24 dB/oct analog roll-offs, vinyl rip with -90 dB hiss and 30 kHz cartridge resonance, soft 24 kHz mastering filter, and 30 kHz band-limited master) all pass.
- **Downsampled frame-grid recovery.** For 88.2 and 96 kHz lossless containers, `GridCapture::for_rate` doubles the capture length (`CAPTURE_LEN_HIRES = 20,000`) and spacing, then downsamples each segment via the Kaiser-windowed sinc resampler to 44.1 kHz (and 48 kHz if clean) using `HIRES_DOWNSAMPLE_NOISE_MULTIPLE = 16.0` to tolerate mild inter-sample clipping splatter. Recovered grids record `resampled_to_hz` in `ForensicFrameGrid` (displayed as `at 44.1 kHz` in the track inspector) and mark the file **Suspect**.

### Lossy-to-lossy ("fake bitrate") forensics

- **Cross-codec and dual-window frame grids (`GridCapture::finish_lossy`).** On MP3 and AAC files at `MIN_LOSSY_BITRATE_KBPS` (224 kbps) or above and 48 kHz or below, the outer encoder's quantization noise sits around -36 to -40 dB below signal RMS rather than at the 16-bit rounding floor. Scaling the zero threshold to `CROSS_CODEC_RMS_ALPHA * median_segment_rms * transform_gain` (`0.015`, floored at `4x` 16-bit noise) recovers an inner AAC grid (sine or KBD) inside an MP3 and an inner MP3 grid inside an AAC. When an AAC file shows no MP3 grid, Overtone identifies the outer file's own window shape and phase at the native `4x` noise floor, then searches the opposite window shape at the cross-codec threshold while excluding phases within `DUAL_WINDOW_EXCLUDE_RADIUS` (8 samples mod 1024) of the outer phase. That phase exclusion prevents Sine/KBD overlap (~96% on the same frame boundary) from causing self-leakage on sparse honest AAC files while catching cross-encoder AAC re-encodes (such as Apple `aac_at` to FFmpeg `aac` or back, whose priming offsets differ by 64 samples). A confirmed inner grid is **Suspect**.
- **Opus edge inside high-bitrate lossy files (`Grid::opus_edge_lossy`).** Runs on 48 kHz MP3 and AAC files at 224 kbps or above. Uses a `20.35..20.95 kHz` leakage floor for AAC (where AAC's own high-band roll-off starts near 21 kHz) and `20.35..22.5 kHz` for MP3, requiring a step of `12.0` to `40.0 dB` and sharpness `>= 0.72`, with floor `sd <= 1.2 dB` and lower-to-upper half tilt `<= 1.25 dB` for `step_db < 25 dB`, or post-edge `sd <= 3.5 dB` (`20.5 kHz..floor_hi`) for `step_db >= 25 dB`. Steps `>= 15.5 dB` are **Suspect**; `12.0..15.5 dB` are **Warning**. Note that LAME 320 kbps CBR applies its own 20.5 kHz low-pass, which erases Opus's leakage band above 20 kHz, so `Opus 96 -> MP3 320` remains out of reach while `Opus 96 -> AAC 256` and `Opus 96 -> MP3 V0` are caught.
- **LAME header low-pass parsing (`analysis/lame_header.rs`).** Pure safe Rust parser that skips stacked ID3v2 tags, reads the first MPEG frame's Xing/Info and LAME/Lavc/Lavf extension, verifies its non-zero CRC-16/ARC checksum before trusting `lowpass_hz`, and stores `lame_lowpass_hz` in `TrackForensics`. When a verified LAME header declares a low-pass of 19.6 kHz or above (such as LAME V0's 22.1 kHz), `effective_lossy_cutoff_hz` raises the expected cutoff up to `LAME_EXPECTED_CAP_HZ` (19.6 kHz), closing the gap where 240 to 260 kbps V0 files used the 224 to 287 kbps table value (18.8 kHz) and missed 160 and 192 kbps origins. The header never lowers the expected cutoff below the bitrate table, so 32 kHz 320 kbps MP3s made from 96 kbps sources stay Suspect.
- **Inner re-encode shelves and flat-splatter guard.** For lossy files at 224 kbps or above whose outer wall sits at or above `REENCODE_OUTER_MIN_HZ` (19.0 kHz), `reencode_step_above_shelf` scans `(end - 3000).max(11_000)..=(end - 700).min(19_200)` for a sharp step (`>= 12 dB` over 500 Hz, sharpness `>= 0.65`) onto a flat shelf (`sd <= 4.0 dB`, at least `14 dB` below music with peak at least `10 dB` below music and `8 dB` over the outer floor), catching 192-to-320 kbps MP3 re-encodes. In addition, `judge_lossy` ignores `sporadic_content_to_hz` when the post-wall floor is dead-flat white clipping splatter (`sd <= 1.2 dB` across at least 2 kHz), keeping loud 192-to-V0 re-encodes flagged.
- **Pre-wall roll-off guard (`Grid::is_pre_rolled_off`).** Honest 256 and 320 kbps MP3s encoded from steeply low-passed or dark material (such as a 12 kHz 24 dB/oct filter) reach -80 to -115 dB by 16 to 18 kHz, where LAME's ATH/sfb21 quantization drops the quiet tail abruptly and mimics an encoder cliff. When the spectrum below the wall is already at or below -76 dB, at least 28 dB below 1 to 8 kHz, at least 20 dB below 8 to 11 kHz, and rolling off at 38 dB/oct or steeper from 11 to 12.5 kHz (or deeper: `<= -95 dB`, `>= 22 dB`, `>= 18 dB`, `>= 28 dB/oct`), `judge_lossy` returns **Inconclusive** instead of a false alarm.

### Cost and `local/` audit summary

Measured on the M3 (macOS 27.2.1, release build, single thread, warm cache, best of two passes):

| Sample (40 files each) | Version 8 median (total) | Version 9 median (total) | Delta |
|---|---|---|---|
| Lossless (44.1/48 kHz) | 612.5 ms (23.43 s) | 614.0 ms (23.60 s) | +1.5 ms (+0.2%) |
| High-bitrate lossy (30 MP3, 10 AAC) | 260.0 ms (10.46 s) | 286.0 ms (11.45 s) | +26.0 ms (+10.0%) |

On all 1,144 lossless and high-bitrate (`>= 224 kbps`) lossy files in `local/music` (429 lossless + 715 lossy: 646 MP3 and 69 AAC; the library contains no native 96 kHz files):

- **Lossless (429 files):** 398 pass, 20 warning, 11 suspect (identical to version 8, zero verdict changes).
- **High-bitrate lossy (715 files):** 664 pass, 15 warning, 27 suspect, 9 inconclusive (against 679, 18, 13, 5 in version 8). All 69 real AAC files pass. Twenty-one MP3 verdicts changed: 13 Pass to Suspect and 2 Warning to Suspect with confirmed inner AAC frame grids (4 to 14 confirming segments), 2 Pass to Warning with 18.5 to 18.6 kHz inner re-encode shelves, and 4 Warning or Suspect to Inconclusive on dark interludes and a 1996 jungle vinyl mix. All changed tracks are listed for listening verification in [manual verification](../manual-verification.md#analyzer-v9-forensics).

## FLAD assessment

Assessed December 1, 2026, from the source of [FLAD](https://github.com/Sg4Dylan/FLAD) (Apache-2.0, 53 stars, last push May 2026). Nothing was ported or run: the repository holds the training and evaluation scripts, and the trained model is a separate 30 MB `model.zip` release asset that was not downloaded.

### What it detects

FLAD guesses the source codec of a file as one of Lossless, AAC, MP3, or Opus. Its method, from `utils.py` and `eval.py`:

- It takes the side channel, `(L - R) / 2`, resampled to 48 kHz. Stereo only: a mono file has no side channel, and the script indexes `y[1]`.
- It cuts the side channel into 2 s clips and computes a 512-point STFT of each, keeping only 2.4 to 20 kHz. Clips that are nearly silent or have low variance are skipped, and the rest are sampled at random in proportion to their variance.
- Each clip becomes a 400 x 400 spectrogram image, which an EfficientNet-B0 classifier (trained with PyTorch, run through ONNX Runtime) labels. Up to 20 clips per file vote. The file is Lossless only if every clip says so; otherwise the most common codec wins.
- Training data: FLAC files resampled to 48 kHz with soxr, encoded by ffmpeg at 128 kbps to Opus, AAC, and MP3, with and without a small random gain jitter as noise. The README reports 798 of 800 correct (99.75%) on a test set of the same construction.

The README says only that it avoids the bands where cutoffs show. The side channel was presumably chosen because lossy stereo coding leaves its marks there, but the repository doesn't say.

### Does it add anything beyond analyzer version 3?

Little for the files Overtone checks, and it can't be trusted yet where it would add most.

- **Overlap.** Version 3 already finds MP3 and AAC-LC long-block grids exactly, at any bitrate we tested (V0, 320 kbps, AAC 256 kbps), and says which codec and how many segments confirm it. FLAD's MP3 and AAC classes only learned 128 kbps encodes from one ffmpeg build, so it is weaker where version 3 is already strong (high bitrates).
- **Opus.** This is the real gap: version 3 doesn't search Opus (variable frame sizes, 48 kHz resampling erases any 44.1 kHz grid), and a YouTube or SoundCloud Opus rip wrapped in FLAC is a plausible bad file. Opus files do reach a DJ library, but rarely. Whether the spectral rules already catch Opus (it low-passes near 20 kHz at most bitrates, which would read as a wall at Warning) is untested.
- **Evidence.** The 99.75% comes from a synthetic set built the same way as the training set. There is no test on real transcodes, other bitrates, other encoders (Apple, FhG, Vorbis), or resampled sources. A classifier like this is likely to fail quietly out of distribution, and Overtone's rule is to flag for human review with a reason that can be checked. A neural verdict can't give a reason beyond "the model said so".
- **Cost.** An ONNX Runtime dependency (the `ort` crate, native library bundling) plus a 30 MB model of unknown training provenance (music not identified, license of the weights not stated beyond the repository's Apache-2.0), 20 inferences per file on the CPU, and a second decode path for the side channel and 48 kHz resample. Version 3 costs about 88 ms per file.
- **Scope.** Mono files are out of scope, and the 2.4 to 20 kHz crop assumes the 48 kHz resample, so files at 44.1 kHz are resampled first.

### Is it worth porting later?

Not now. It would be worth a spike if two things turn up: Opus-origin files in real libraries that version 3 and the spectral rules miss, and a labelled set of real transcodes to measure it on. Both are cheap to test before any port:

1. Encode `local/music` FLACs to Opus at 96 to 192 kbps with ffmpeg, decode back to FLAC, and run `overtone-cli audit`. If the cutoff rules and the frame grid already flag them the gap is small.
2. If they pass, fetch `model.zip` into scratch, run `eval.py` on the same files and on 128 kbps and 320 kbps MP3 and AAC transcodes, and compare false positives on genuine FLACs from `local/`.

If both look good, port the preprocessing (side channel, 512-point STFT, 2.4 to 20 kHz crop, dB scaling, bicubic resize) and run the model with `ort`, behind a Suspect-never rule: a FLAD vote alone caps at Warning. Training our own model on a broader set (more encoders, bitrates, and resampling) would be the better route than the shipped weights.

## Measurements

Measured November 26, 2026 on an Apple M3 MacBook Air (fanless, 4 performance and 4 efficiency cores, macOS 27.2.1, rustc 1.100.0, release build) against `local/music`: 1,151 audio files (366 FLAC, 652 MP3, 69 M4A, 61 WAV, 3 AIFF), 80 hours of audio, all at 44.1 or 48 kHz. Files were only read. The runner lives outside the repository; the numbers come from its per-file timings.

### S1: decode throughput and failures

Single thread, a 191-file sample (every sixth file, 833 minutes of audio), files in the page cache:

| Codec | Files | Decode only | Full analysis | Decode share |
|---|---|---|---|---|
| FLAC 16-bit | 64 | 1,930x realtime | 900x | 46% |
| MP3 | 105 | 1,580x | 850x | 54% |
| AAC (M4A) | 12 | 1,240x | 720x | 59% |
| WAV | 9 | 7,700x | 1,500x | 19% |
| AIFF | 1 | 8,300x | 1,560x | 19% |
| All | 191 | 1,720x | 875x | 51% |

A five-minute track takes about 0.35 s on one core. Over the whole corpus no file fails to decode. Two MP3s with large embedded PNG artwork first failed with "too many undecodable packets", because decoding stopped after 64 consecutive bad packets and resynchronising past the artwork needs more; the limit is now 100,000, and a file with no audio still fails cleanly. The corpus has no HE-AAC files (all 69 M4A files are AAC-LC), and no panics occurred.

### S2 and S3: where the time goes

From the S1 numbers, per second of 44.1 kHz audio on one core: decoding takes about 0.58 ms (51%), FFTs about 0.19 ms (17%: 21.5 real 8192-point FFTs at 8.9 us each with `realfft`), and the rest (window multiply, power and peak-hold accumulation, mono mix, waveform and clip tracking) about 0.37 ms (32%).

FFT is just over the 15% threshold, so S2 compared `phastft` 0.4.1: a complex FFT of N/2 points, the core of a packed real FFT of N, takes 5.4 us for N = 8192 against 8.9 us for `realfft`'s whole real transform. Even ignoring the real-FFT post-processing, switching would save at most 7% of total time, so `realfft` stays. Halving the overlap (hop N/2) is the cheaper lever if analysis ever needs to be faster.

### S5: detection on real transcodes

24 genuine CD-quality FLACs from the corpus (90 s of each, from 60 s in), encoded with LAME 4.0 and macOS AAC, decoded to 16-bit, and rewrapped as FLAC:

| Source | Pass | Warning | Suspect | Median cutoff |
|---|---|---|---|---|
| Genuine | 24 | 0 | 0 | full band |
| MP3 128 kbps | 0 | 0 | 24 | 16.6 kHz |
| MP3 192 kbps | 2 | 19 | 3 | 18.7 kHz |
| MP3 256 kbps | 2 | 19 | 3 | 19.4 kHz |
| MP3 320 kbps | 5 | 19 | 0 | 20.1 kHz |
| MP3 V2 | 2 | 20 | 2 | 18.7 kHz |
| MP3 V0 | 23 | 1 | 0 | full band |
| AAC 128 kbps | 1 | 22 | 1 | |
| AAC 256 kbps | 24 | 0 | 0 | full band |

128 kbps sources are caught every time, and 192-320 kbps sources mostly land on Warning, as intended. LAME V0 and 256 kbps AAC keep content to Nyquist and can't be detected from the spectrum; analyzer version 3 catches them with the [frame-grid detector](#analyzer-version-3-frame-grid-detector). Decoding these loud masters clipped, which put a flat floor 15-20 dB under the program above the cutoff; the flat-floor rule exists because of this.

The synthetic fixtures behave as designed: brick walls at 16 and 19 kHz are Suspect, 20.5 kHz is Warning, 12 and 60 dB/oct roll-offs pass, a 96 kHz file with content to 20 kHz is Suspect, and a full-band 96 kHz file passes.

### S5: verdicts over the DJ's library

| Format | Pass | Warning | Suspect | Inconclusive |
|---|---|---|---|---|
| FLAC (366) | 350 | 15 | 1 | 0 |
| MP3 (652) | 614 | 20 | 13 | 5 |
| M4A (69) | 69 | 0 | 0 | 0 |
| WAV (61) | 56 | 4 | 1 | 0 |
| AIFF (3) | 3 | 0 | 0 | 0 |

The 15 Suspects, checked against their spectrograms:

- 13 "320 kbps" MP3s with a flat 15.4-16.8 kHz ceiling and nothing above it for the whole track, the signature of a 128 kbps source re-encoded at 320 kbps: Circadian "Energy In Motion", Junk Mail "Lock Stock", Dimension "UK (Bou Remix)", Traumatize & Rodeo "Badge Flasher (VIP)", Konflict "Messiah", La Roux "In For The Kill (High Contrast Remix)", Olivia Rodrigo "Deja Vu (Jakar Bootleg)", Oppidan & Cutty Ranks "Armed & Dangerous", Peggy Gou "It Goes Like (Nanana) (Sammy Virji Edit)", Badflite & RYVM "Where the Sun Goes Down", "April 14th 2020", Romy & Fred Again "Strong", and A$AP Rocky "Lord Pretty Flacko Jodye 2 (Hntr Remix)". Several are free-download bootlegs, where this is common.
- "Rolling In The Deep (Dimension DNB Remix)" (FLAC) and "Work (Proppa x Rich DietZ x Smith & Sorren Tech House Edit)" (WAV): a hard 15.8 kHz ceiling through most of the track, with brief content above it only in the loudest passages. Most likely lossy sources wrapped as lossless.

Of the Warnings, 13 lossless files have a steep wall at 20.1-20.8 kHz, which a 320 kbps transcode and some genuine masters share. The rest are MP3s with a 15-18 kHz edge and sporadic content above it, a few quiet ambient interludes whose content stops near 16 kHz, and two 192 kbps MP3s with a 16.7 kHz wall. None of these can be settled from the spectrum alone.

### Analyzer version 4 on the library

Measured December 10, 2026 with `ot audit --all` on a scratch copy of the `local/` library (1,151 tracks, 283 s with 4 threads): 1,089 pass, 33 warning, 24 suspect, 5 inconclusive, against 1,089, 34, 23, and 5 at version 3. Eight cutoffs moved, all on two-step edges in MP3s, each from 16.5-16.7 kHz down to 15.5-15.8 kHz, where the spectrogram shows the drop. No wall above 17 kHz moved. One verdict changed: Wilkinson "Afterglow", a 192 kbps MP3, went from Warning to Suspect, because its step at 15.8 kHz is 2 kHz under what 192 kbps reaches and is the shape of a 128 kbps source.

### S8: threads and thermals

Whole corpus, files in the page cache:

| Threads | Wall time | Throughput | First vs last quarter |
|---|---|---|---|
| 4 (cool start) | 96 s | about 3,000x realtime | |
| 8 | 79 s | 3,740x | 3,744x to 3,553x (-5%) |
| 4 (straight after the 8-thread run) | 124 s | 2,380x | 2,574x to 2,399x (-7%) |

Throughput scales almost linearly to 4 threads, the performance cores. Eight threads add 25-50% by also using the efficiency cores but keep the whole machine busy. Sustained load throttles the fanless M3: the same 4-thread scan ran 22% slower straight after the 8-thread one, and throughput sags 5-7% within a run. `pmset -g therm` recorded no thermal warning levels; `powermetrics` needs root and was not run. `DEFAULT_AUDIT_THREADS` is 4, which scans this library in under two minutes while leaving headroom for playback and the UI. Results are identical across thread counts.

### Parallel spectrogram fast path

Measured December 12, 2026 on Apple Silicon (`aarch64-apple-darwin`) with `crates/audio/examples/spectrogram_bench.rs` at `3200 x 1024` under `/usr/bin/time -l` (hardware PMU `instructions retired` and `cycles elapsed`, unaffected by background load on the machine):

| Track (format) | Mode | Instructions retired | Cycles elapsed | CPU time (user+sys) | Wall time | PNG size |
|---|---|---|---|---|---|---|
| Break & SOLAH - Raise Your Hands (FLAC) | Baseline (full, stale report: loudness + Core ML) | 16.69 B | 5.29 B | 2.73 s | 3.69 s | 2.40 MB |
| Break & SOLAH - Raise Your Hands (FLAC) | Baseline (current report: forensics + 1-thread FFT) | 7.14 B | 1.56 B | 0.57 s | 0.60 s | 2.40 MB |
| Break & SOLAH - Raise Your Hands (FLAC) | Fast (`render_spectrogram`: mono decode + `rayon` STFT) | 4.15 B | 1.05 B | 0.29 s | 0.25 s | 2.49 MB |
| Mozey - I Can Be Your Future (MP3) | Baseline (current report) | 6.80 B | 1.50 B | 0.85 s | 0.89 s | 2.08 MB |
| Mozey - I Can Be Your Future (MP3) | Fast (`render_spectrogram`) | 4.52 B | 1.05 B | 0.29 s | 0.23 s | 2.14 MB |
| Ashanti - Foolish Bootleg (WAV) | Baseline (current report) | 6.47 B | 1.23 B | 0.64 s | 0.66 s | 2.36 MB |
| Ashanti - Foolish Bootleg (WAV) | Fast (`render_spectrogram`) | 3.15 B | 0.58 B | 0.16 s | 0.09 s | 2.46 MB |

On the FLAC track, `render_spectrogram` cuts hardware cycles by 80% against a stale/full re-render (5.29 B to 1.05 B, 14.5x faster wall time) and by 33% to 53% against a current-report re-render (2.4x to 7.0x faster wall time). Mean frequency-row difference across all 1,024 rows against `SpectrogramBuilder` is 0.82 dB (1.74 out of 255 palette steps), and stationary tone parity is within 1 palette step across both linear and log axes. Keeping `png::Encoder`'s default filter (`Compression::Fast`) saves ~800 KB per PNG over `Filter::NoFilter` for only ~17 M cycles (~15 ms).
