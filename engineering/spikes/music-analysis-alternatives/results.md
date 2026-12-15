# Benchmark results: section boundaries and instrument activity without Music Understanding

Measured 2026-12-11 to 2026-12-13 on an M3, macOS 27.2.1, on 50 tracks from `local/music` (every 23rd file: 25 drum and bass, 18 house, 7 garage). Music Understanding's output is the reference throughout, so every score is agreement with Apple and not accuracy against hand labels.

## In short

- **Sections:** the DSP detector Overtone originally shipped agreed weakly with Apple (F1 0.49 within 2 s on the earlier 50-track split; 0.57 on held-out tracks 25-49 here). An ablation showed most of the prototype's gain came from the similarity metric, height-sorted peak picking, and 8 log-spaced spectral bands computed from the existing 4 Hz FFT rather than 43 Hz mel + chroma features. Porting those changes into `segment_structure` raised agreement across all 50 tracks from 0.496 to 0.611 within 2 s (+0.115, 95% CI +0.080 to +0.149) with no measurable CPU or memory overhead.
- **Instrument activity:** Open-Unmix `umxhq` tracks Apple's drum and bass curves well and vocals poorly. Exporting the four stems to ONNX (`35.6 MB` each, 16 standard ops) and streaming fixed 10 s chunks one stem at a time in pure Rust on `rten` (with Parseval frame power and no ISTFT) cuts peak memory from 11 GB to 183 MB mean (253 MB max) across all 50 tracks, runs at 16.2x realtime (15.4 s per 249 s track), and slightly beats the whole-track PyTorch + ISTFT Spearman and AUC on every stem.
- **What Linux and Windows have today:** the upgraded section detector in `segment_structure` (`crates/audio/src/analysis/beats.rs`). They still have no activity curves wired into the library or visualizer and no three-level hierarchy. [research.md](research.md) missed the shipped detector.

## Section boundaries

Tracks 25-49 (held out), Beat This! bar grid for every candidate. The prototype's knobs were chosen on tracks 0-24; the shipped detector was not tuned at all, which favors the prototype.

Against Apple's sections (8 and 16 bar blocks):

| Candidate | F1 within 0.5 s | F1 within 2 s | Precision, recall (2 s) | Boundaries per track |
| --- | --- | --- | --- | --- |
| Shipped detector | 0.356 | 0.485 | 0.67, 0.40 | 8.7 |
| Prototype | 0.425 | 0.627 | 0.72, 0.58 | 11.7 |
| Blind 4-bar grid | 0.264 | 0.435 | 0.32, 0.70 | 34.4 |
| Blind 8-bar grid | 0.243 | 0.386 | 0.37, 0.42 | 17.5 |
| Blind 16-bar grid | 0.193 | 0.299 | 0.39, 0.25 | 9.0 |

Prototype minus shipped, paired bootstrap 95% interval: -0.02 to 0.16 within 0.5 s (could be chance), 0.06 to 0.23 within 2 s.

Against Apple's segments (4 bar blocks), within 2 s: shipped 0.368, prototype 0.636, blind 4-bar grid 0.632. The shipped detector enforces an 8 bar minimum gap, so it isn't aiming at this level, and the prototype does no better than a blind grid here.

On Apple's own bar grid the prototype scores 0.70 within 0.5 s, against 0.43 on the Beat This! grid. Grid phase and half time matter as much as the detector. Overtone's hybrid grid already uses Apple's bars where the two agree, which Linux and Windows can't.

### Section detector ablation and Rust port (2026-12-13)

Re-ran on 50 tracks from `local/music` (every 23rd mp3, flac, m4a, wav, aiff in `find | sort` order: 25 drum and bass on tracks 0-24, 8 garage and 17 house on tracks 25-49, so tracks 25-49 are a cross-genre held-out test). [ablate_structure.py](ablate_structure.py) isolated features, similarity metric, kernel width, peak picking, and grid bonus on the Beat This! bar grid.

Leave-one-out from the full prototype (`mel40 + chroma12`, `L=8`, `exp(-d/median)`, `z > -0.5`, 16-bar grid +0.5, height-sorted peak picking) on held-out tracks 25-49:

| Variant | F1 within 0.5 s | F1 within 2 s | Precision, recall (2 s) | Delta 2 s vs original shipped (95% CI) |
| --- | --- | --- | --- | --- |
| Original shipped (`beats.rs`) | 0.438 | 0.569 | 0.81, 0.45 | baseline |
| Full prototype (`mel40 + chroma12`) | 0.470 | 0.698 | 0.78, 0.64 | +0.130 (+0.068 to +0.185) |
| Drop chroma (`mel40` only) | 0.463 | 0.686 | 0.77, 0.63 | +0.118 (+0.062 to +0.170) |
| Drop mel (`chroma12` only) | 0.470 | 0.677 | 0.78, 0.61 | +0.108 (+0.039 to +0.173) |
| Drop grid bonus | 0.483 | 0.701 | 0.81, 0.63 | +0.133 (+0.071 to +0.190) |
| Cosine similarity instead of `exp(-d/median)` | 0.465 | 0.661 | 0.75, 0.60 | +0.092 (+0.032 to +0.151) |
| Left-to-right greedy pick instead of height-sorted | 0.458 | 0.666 | 0.76, 0.60 | +0.097 (+0.036 to +0.153) |
| Higher threshold (`z > 0.3` instead of `-0.5`) | 0.432 | 0.624 | 0.82, 0.51 | +0.055 (+0.002 to +0.109) |
| Existing 4 Hz 3-feature coarse + prototype SSM/pick | 0.459 | 0.674 | 0.77, 0.61 | +0.106 (+0.060 to +0.156) |
| 4 Hz 8 log-spaced bands (same FFT) + prototype SSM/pick | 0.475 | 0.671 | 0.75, 0.62 | +0.103 (+0.056 to +0.148) |

When tuned identically on tracks 0-24 (DnB) and evaluated on held-out tracks 25-49 (Garage + House), every rich feature set selected `L=4, thr=0.3, grid=8, gw=0.5`, and 4 Hz 8-band (`0.489 / 0.657`) captured roughly 90% of the full 43 Hz librosa `mel40 + chroma12` gain (`0.503 / 0.668`) with zero extra FFTs, zero resampling, and zero chroma computation.

Ported into `segment_structure` in `crates/audio/src/analysis/beats.rs` (8 log-spaced bands from 30 Hz to 16 kHz extracted from the existing 4 Hz 2048-point FFT, z-scored `exp(-d/median)` SSM, edge-padded `L=4` Foote checkerboard, 8-bar best-phase bonus +0.5, height-sorted peak picking with `z > 0.3` and 8-bar minimum gap) and re-scored through the real Rust binary:

| Split | Original shipped (0.5 s / 2 s F1) | Ported Rust (0.5 s / 2 s F1) | Delta 2 s (95% CI) |
| --- | --- | --- | --- |
| All 50 tracks | 0.393 / 0.496 | 0.472 / 0.611 | +0.115 (+0.080 to +0.149) |
| Tracks 0-24 (DnB) | 0.347 / 0.423 | 0.471 / 0.588 | +0.164 (+0.117 to +0.209) |
| Tracks 25-49 (Garage + House, held out) | 0.438 / 0.569 | 0.473 / 0.634 | +0.066 (+0.020 to +0.108) |

Hardware-counter cost of the ported `segment_dump` on tracks 0-4: mean 7.6 G instructions, 1.85 G cycles, 84 MB peak memory (indistinguishable from the original 7.9 G / 2.1 G / 84 MB).

## Instrument activity

Open-Unmix `umxhq`, four targets, no Wiener filtering (`niter=0`), CPU, one thread, whole tracks. Stem level per 50 ms relative to the mix, compared with Apple's 20 Hz curve and on/off ranges, all 50 tracks.

| Stem | Spearman with Apple's curve | AUC for Apple's on/off | F1 at one threshold (held out) | F1 if always "on" |
| --- | --- | --- | --- | --- |
| Drums | 0.77 | 0.93 | 0.91 | 0.89 |
| Bass | 0.81 | 0.95 | 0.87 | 0.71 |
| Vocals | 0.52 | 0.76 | 0.68 | 0.60 |
| Other | 0.50 | 0.85 | 0.94 | 0.92 |

Drums and "other" are on most of the time, so their F1 says little; read AUC. A low vocal score can't tell which side is wrong. Listening to the disagreements would.

### Chunked Open-Unmix `umxhq` in pure Rust via `rten` (2026-12-13)

Exported all four `umxhq` stem networks (`vocals`, `drums`, `bass`, `other`) to ONNX (opset 17, 16 standard ops including `LSTM`, `35.64 MB` FP32 each, `142.6 MB` total, max abs diff `<= 4.5e-6` against PyTorch). [umx_rten_bench.rs](umx_rten_bench.rs) loads one stem model at a time through the `rten` runtime already in the workspace (zero new dependencies), decodes stereo audio via Symphonia, streams fixed 430-frame (~10 s) STFT magnitude chunks with 86-frame (~2 s) overlap on each side, and computes 20 Hz stem power directly from the output magnitudes via Parseval's theorem without running ISTFT.

All 50 tracks (mean duration 249.1 s), scored against Apple with [score_activity.py](score_activity.py):

| Stem | Spearman with Apple's curve | AUC for Apple's on/off | Held-out F1 (tracks 25-49) |
| --- | --- | --- | --- |
| Drums | 0.800 | 0.933 | 0.945 |
| Bass | 0.831 | 0.962 | 0.864 |
| Vocals | 0.540 | 0.778 | 0.715 |
| Other | 0.570 | 0.862 | 0.912 |

Agreement matches or edges out whole-track PyTorch + ISTFT on every stem while dropping peak memory from 11 GB to 183 MB mean (253 MB max, even on a 6 m 49 s track). Mean wall time is 15.4 s per 249.1 s track (16.2x realtime, multi-threaded `rten`), retiring 468.6 G instructions and 147.3 G cycles (45.3 CPU-s). The prototype computes the STFT four times (once per stem) and pays 1.67x chunk overlap (`430 / 258`); caching the STFT once and using a 20 s chunk with 1 s overlap should cut instructions by roughly 40%.

### Follow-up: `umxhq` precision, chunking, Core ML, and vocal activity (2026-12-13)

- **ONNX FP16 / int8 on `rten` 0.24.0:** `rten` does not support `FLOAT16` ONNX initializers (`17.83 MB`/stem, `rel_err = 0.0038` in ORT) or ORT's `com.microsoft/DynamicQuantizeLSTM` int8 op (`9.05 MB`/stem, `rel_err = 0.326` in ORT). Pure-Rust `rten` therefore uses FP32 ONNX (`35.64 MB`/stem, `142.6 MB` for 4 stems).
- **20 s chunks / 1 s overlap (Track 0, 1-thread ORT):** switching from 10 s / 2 s (`1.67x` compute) to 20 s / 1 s (`1.11x` compute) dropped instructions `214.1 G -> 143.8 G` (-33%), cycles `80.4 G -> 40.4 G` (-50%), and CPU time `28.7 s -> 10.7 s` (2.7x faster) while slightly improving agreement (`vocal 0.449 -> 0.479`, `drum 0.737 -> 0.742`).
- **Core ML FP16 & ANE (`ane-watch`, 80 chunks of `umxhq_vocals`):** `coremltools 9.0` converts `umxhq` cleanly to a `17.83 MB` FP16 ML Program (`rel_err = 0.0025`). `CPU_AND_NE` and `ALL` power the Neural Engine (`69%` / `66%` of polls) at `35.1 ms` per 10 s chunk (`~71x` realtime for 4 stems). `CPU_ONLY` (Core ML BNNS + AMX) runs in `9.1 ms`/chunk (`~275x` realtime for 4 stems, `rel_err = 0.0045`) because sequential 3-layer BiLSTM GEMMs have lower dispatch overhead on AMX than ANE. Because macOS 27+ already has Apple Music Understanding, Core ML `umxhq` would only benefit macOS 14-26 Apple Silicon Macs; using one on-demand `rten` FP32 path for all non-Music-Understanding platforms keeps release packaging simpler.
- **Vocal ear-check and dedicated vocal detectors:** listening to the five largest Apple vs `umxhq` vocal disagreements confirmed Apple was right and `umxhq` was wrong: `Sub Focus - Triple X` and `Cesco - Esoteric` have no vocals at all, yet `umxhq` routed formant-like synths into its vocal stem (up to 92% of total local stem energy on `Esoteric`). Benchmarked five permissively licensed alternatives:

| Vocal detector | License | Size | `Triple X` (no vocals) | Vocal Spearman | Vocal AUC | Held-out F1 | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `umxhq` vocals alone (`rten`) | MIT | 35.6 MB | 95% FP | 0.540 | 0.778 | 0.715 | Leaks EDM synths |
| Silero VAD v5 (raw mix) | MIT | 2 MB | 0% | 0.417 | 0.749 | 0.307 | Drowned out by drums |
| Silero VAD on `umxhq` vocals (10 tracks) | MIT | 2 MB | 5% | 0.369 | 0.728 | — | Misses melodic singing |
| `elemusic-voicedetect-v1` on `umxhq` | Apache-2.0 | 6.4 MB | 99% FP | — | — | — | Calibrated for Spleeter, ~30 s/track CPU |
| PANNs `Cnn14_DecisionLevelMax` (10 tracks) | MIT / CC-BY-4.0 | 312 MB | 0% | 0.443 | 0.765 | — | Heavy, weak on melodic DnB |
| `UVR-MDX-NET-Voc_FT` (Track 13 only) | MIT | 64 MB | 79% FP | — | — | — | 158.5 s CPU on one track (`7337 G` instr) |
| YAMNet ONNX (`andrelgomes/yamnet-onnx`, 50 tracks) | Apache-2.0 | 16.1 MB | 24-30% | 0.500 | 0.786-0.801 | 0.707 | Pure-Rust `rten`: `0.035 s` per 10 s (`289x` realtime) |
| **50/50 fusion: `umxhq` dB + YAMNet log-prob (50 tracks)** | **MIT + Apache-2.0** | **+16.1 MB** | **25%** | **0.649** | **0.859** | **0.723** | Complementary errors; `Peach` 20% vs Apple 15% |

All 26 ops in `yamnet.onnx` run natively on `rten` 0.24.0 (`0.035 s` for 10 s of 16 kHz mono audio = `289x` realtime, `< 1 s` per track, zero new Cargo dependencies).

## Cost per track (mean 245 s)

Instructions retired and cycles are hardware counters, chosen because the machine was busy. They count CPU work only, so Neural Engine and GPU work is invisible: the Apple and Beat This! rows understate total cost and can't be compared to the CPU-only rows as energy.

| Pipeline | Instructions | Cycles | Peak memory | Scope |
| --- | --- | --- | --- | --- |
| Music Understanding, all analyses | 80 G | 22 G | 529 MB | Whole process, Neural Engine not counted |
| Shipped Beat This! and detector | 7.9 G | 2.1 G | 84 MB | Whole process with decode, Core ML beat network not counted |
| Prototype features and novelty | 2.4 G | 0.85 G | not isolated | Python, no decode, no beat tracking |
| Open-Unmix `umxhq` (PyTorch, whole track) | 123 G | 40 G | up to 11 GB | Separation only, 13 CPU-seconds, one thread |
| Open-Unmix `umxhq` (pure Rust `rten`, chunked, no ISTFT) | 469 G | 147 G | 183 MB mean (253 MB max) | Whole process with decode, 4x STFT, 1.67x overlap, 15.4 s wall (16.2x realtime) |

The 11 GB is the process high-water mark from separating whole tracks in one pass. A shipped version would have to process chunks.

## Not established

- No hand-checked boundaries or activity. Apple can be wrong.
- One DJ's library, three genres, half drum and bass.
- No Linux or Windows run. Counters on an M3 don't translate directly to x86.
- Open-Unmix was run in PyTorch. Exporting it to ONNX and running it with `rten` or `ort` is untried, as is Core ML conversion.
- The prototype is Python (librosa). Its cost is not an estimate for a Rust port.

## Reproducing

Scripts read `local/music` and write only to a scratch folder. Make a Python 3.12 venv with `numpy scipy librosa soundfile torch torchaudio openunmix`, put track paths in `tracks.txt`, one per line, and build [music-understanding-raw.swift](../apple-ai/music-understanding-raw.swift) and [shipped_dump.rs](shipped_dump.rs). Dump Apple's result for track N (counting from 0) to `apple/N/0.json` and the shipped one to `shipped/N.json`. Then:

```bash
python -I tune_structure.py apple tracks.txt shipped tune.json
```

```bash
python -I activity_umx.py apple 50 umx 100000
```

```bash
python -I score_activity.py umx activity.json
```

[structure_dsp.py](structure_dsp.py) alone scores the prototype on Apple's grid. Open-Unmix downloads about 136 MB of MIT weights from Zenodo on first run.

## Handoff

**Goal (from the maintainer):** macOS, Linux, and Windows should get music analysis of similar quality, without adding significant complexity to builds and releases. Benchmarks should prefer cost measures that a busy machine doesn't distort.

**Done on 2026-12-13:**

- Ran the section-boundary ablation ([ablate_structure.py](ablate_structure.py)) and ported the winning zero-overhead pieces (8 log-spaced bands from the existing 4 Hz FFT, z-scored `exp(-d/median)` SSM, edge-padded `L=4` Foote kernel, 8-bar best-phase bonus, height-sorted peak picking) into `segment_structure` in `crates/audio/src/analysis/beats.rs`. Agreement with Apple rose from 0.496 to 0.611 F1 within 2 s across all 50 tracks (held-out Garage + House: 0.569 to 0.634) with no measurable CPU or memory increase.
- Exported Open-Unmix `umxhq` to ONNX and proved chunked pure-Rust `rten` inference without ISTFT ([umx_rten_bench.rs](umx_rten_bench.rs)) across all 50 tracks: 183 MB mean peak memory (253 MB max, down from 11 GB), 16.2x realtime, matching or slightly beating whole-track PyTorch on every stem, with zero new Cargo dependencies.

**Next steps (wiring cross-platform `MusicMap` into Overtone for Linux, Windows, and macOS < 27):**

1. Add an on-demand model cache module in `crates/audio` for the four `umxhq` 20 s-chunk FP32 ONNX models (`142.6 MB`) plus `yamnet.onnx` (`16.1 MB`, Apache-2.0), verified by pinned BLAKE3 hashes (same pattern as `beat_this_small.onnx`). Keep macOS 27+ on Apple Music Understanding with zero extra downloads.
2. Implement the pure-Rust `rten` activity analyzer in `crates/audio`: resample to 44.1 kHz (for `umxhq`) and 16 kHz mono (for `yamnet.onnx`), compute the 44.1 kHz STFT once, stream 20 s chunks with 1 s overlap, fuse `umxhq` vocal dB + YAMNet vocal log-prob 50/50, and calibrate the curves + hysteresis spans to `MusicMap` (`crates/core/src/music_map.rs`).

**Data:** Apple dumps and other intermediate output lived in a session scratch folder and are not kept. The 50 tracks are every 23rd audio file (mp3, flac, m4a, wav, aiff) of `local/music` in `find | sort` order, starting with the first. Re-running takes under 20 minutes.
