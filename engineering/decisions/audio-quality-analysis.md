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

## Analyzer version 1

`overtone_audio::analysis::analyze` decodes each file once, read-only, with `symphonia` 0.6.1 (pinned) and accumulates everything in that pass: a Welch-averaged spectrum of the mono mix (4-term Blackman-Harris, 75% overlap, FFT size chosen for about 5.4 Hz bins at any sample rate: 8192 at 44.1/48 kHz, 16384 at 88.2/96 kHz), a 99th-percentile peak-hold per 16-bin band, 1,200 min/max waveform buckets, sample peaks, clipping runs, and optionally a spectrogram. Thresholds and the reasoning behind each rule are in `crates/audio/src/analysis/verdict.rs`.

- **Wall detection.** A wall is the lowest frequency from 11 kHz up where the median-smoothed mean spectrum falls at least 20 dB between 250-1000 Hz below and above it (12 dB onto a floor flat to within 1 dB over 2 kHz or more, which is what clipping splatter or dither looks like), the mean never rises more than 10 dB past it, and the peak-hold above it stays at least 20 dB under the program just below it. Its local slope over 500 Hz is reported in dB/octave; 250 dB/oct or more with a flat floor is a hard (encoder-like) wall.
- **Sporadic content.** If the peak-hold rises 12 dB over the floor somewhere more than 1.5 kHz above a wall, some passages carry treble a lower-bitrate source could not have kept. In a lossy file this is usually an encoder dropping its top band in busy passages, so the verdict is at most Warning. In a lossless file a hard wall at 15-17.2 kHz stays Suspect with lower confidence, because decoding a loud MP3 to 16-bit clips and splatters into the empty band.
- **Waveform encoding.** The library stores waveform peaks as an opaque blob from `Waveform::encode`: one version byte (1), then a signed 8-bit min and max per bucket (`round(x * 127)`), about 2.4 KB per track.
- **Spectrogram.** 8-bit indexed PNG, magma palette, 0 to -120 dBFS, linear or log frequency, rendered from the same FFT frames (no second decode), written atomically through `overtone-fs`.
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

- Resampled, time-stretched, or otherwise processed lossy sources lose the grid, and Opus, Vorbis, and AAC short blocks or other frame sizes aren't searched. A clean search therefore only clears 19.6-20.8 kHz walls, and those 13 files are listed for a listening check.
- A track that is mostly one sample-exact lossy loop could in principle show a grid. None did on `local/`.
- Two segments are scanned per hypothesis. A transcode whose two scanned segments are both dense, loud passages can be missed; one of 24 synthetic transcodes needed the lower 16 kHz band limit to be found.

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

### S8: threads and thermals

Whole corpus, files in the page cache:

| Threads | Wall time | Throughput | First vs last quarter |
|---|---|---|---|
| 4 (cool start) | 96 s | about 3,000x realtime | |
| 8 | 79 s | 3,740x | 3,744x to 3,553x (-5%) |
| 4 (straight after the 8-thread run) | 124 s | 2,380x | 2,574x to 2,399x (-7%) |

Throughput scales almost linearly to 4 threads, the performance cores. Eight threads add 25-50% by also using the efficiency cores but keep the whole machine busy. Sustained load throttles the fanless M3: the same 4-thread scan ran 22% slower straight after the 8-thread one, and throughput sags 5-7% within a run. `pmset -g therm` recorded no thermal warning levels; `powermetrics` needs root and was not run. `DEFAULT_AUDIT_THREADS` is 4, which scans this library in under two minutes while leaving headroom for playback and the UI. Results are identical across thread counts.
