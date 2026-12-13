# Benchmark results: section boundaries and instrument activity without Music Understanding

Measured 2026-12-11 to 2026-12-13 on an M3, macOS 27.2.1, on 50 tracks from `local/music` (every 23rd file: 25 drum and bass, 18 house, 7 garage). Music Understanding's output is the reference throughout, so every score is agreement with Apple and not accuracy against hand labels.

## In short

- **Sections:** the DSP detector Overtone already ships agrees weakly with Apple (F1 0.49 within 2 s). A prototype with richer features reaches 0.63 on the same Beat This! grid. That is worth pursuing, but it is not parity.
- **Instrument activity:** Open-Unmix `umxhq` tracks Apple's drum and bass curves well and vocals poorly. It is much faster than the research estimated for HTDemucs (about 19x realtime on one M3 core), but it needs chunking to be shippable.
- **What Linux and Windows have today:** section boundaries and labels from `segment_structure` in `crates/audio/src/analysis/beats.rs`. They have no activity curves and no three-level hierarchy. [research.md](research.md) missed the shipped detector.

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

## Instrument activity

Open-Unmix `umxhq`, four targets, no Wiener filtering (`niter=0`), CPU, one thread, whole tracks. Stem level per 50 ms relative to the mix, compared with Apple's 20 Hz curve and on/off ranges, all 50 tracks.

| Stem | Spearman with Apple's curve | AUC for Apple's on/off | F1 at one threshold (held out) | F1 if always "on" |
| --- | --- | --- | --- | --- |
| Drums | 0.77 | 0.93 | 0.91 | 0.89 |
| Bass | 0.81 | 0.95 | 0.87 | 0.71 |
| Vocals | 0.52 | 0.76 | 0.68 | 0.60 |
| Other | 0.50 | 0.85 | 0.94 | 0.92 |

Drums and "other" are on most of the time, so their F1 says little; read AUC. A low vocal score can't tell which side is wrong. Listening to the disagreements would.

## Cost per track (mean 245 s)

Instructions retired and cycles are hardware counters, chosen because the machine was busy. They count CPU work only, so Neural Engine and GPU work is invisible: the Apple and Beat This! rows understate total cost and can't be compared to the CPU-only rows as energy.

| Pipeline | Instructions | Cycles | Peak memory | Scope |
| --- | --- | --- | --- | --- |
| Music Understanding, all analyses | 80 G | 22 G | 529 MB | Whole process, Neural Engine not counted |
| Shipped Beat This! and detector | 7.9 G | 2.1 G | 84 MB | Whole process with decode, Core ML beat network not counted |
| Prototype features and novelty | 2.4 G | 0.85 G | not isolated | Python, no decode, no beat tracking |
| Open-Unmix `umxhq` | 123 G | 40 G | up to 11 GB | Separation only, 13 CPU-seconds, one thread |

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

**Proposed next step, not yet approved:** port the prototype's approach into `segment_structure` in `crates/audio/src/analysis/beats.rs`, then score it with these scripts. The alternative offered was to check some disagreements by ear first.

**What differs between the two detectors:**

- Shipped: per bar `[rms, sub_bass, high_ratio]`, checkerboard half-width 4 bars plus energy and sub-bass jumps, threshold 1.15 times mean novelty, minimum gap 8 bars.
- Prototype: per bar 40 log-mel bands, 12 chroma (weighted 10x before normalizing), and log energy, z-scored across the track; similarity `exp(-distance / median distance)` with a checkerboard kernel; peaks above a z-score threshold, with a bonus on the best-phase bar grid.
- Winning prototype settings for sections (chosen on tracks 0-24): half-width 8 bars, minimum gap 8, threshold -0.5, grid 16 bars with bonus 0.5. For segments: half-width 4, gap 4, threshold -0.5, grid 8, bonus 1.0.

Which of the changes (features, kernel width, threshold, grid bonus) earns the gain has not been measured. Test that before porting all of it, because chroma and mel features cost more in Rust than three energy values.

**Open questions for the maintainer:** whether Apple's outputs may be used as training labels for a shipped model, and whether activity curves are worth about 136 MB of Open-Unmix weights.

**Data:** Apple dumps and other intermediate output lived in a session scratch folder and are not kept. The 50 tracks are every 23rd audio file (mp3, flac, m4a, wav, aiff) of `local/music` in `find | sort` order, starting with the first. Re-running takes under an hour.
