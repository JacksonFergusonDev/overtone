# Lossless detector benchmark

Measured December 24, 2026 on the maintainer's M3, on their own lossless library. It asks how often the quality detector catches fake lossless and fake bitrate files, how often it flags genuine ones, and what analyzer version 8 changes. Only aggregate counts are recorded here; file lists stay on the maintainer's Mac.

## Answer

On the held-out set, **lossless files made from lossy ones are almost always caught, and fake bitrate files often aren't**.

| Held-out result (64 sources, 5,539 files) | Version 7 | Version 8 |
|---|---|---|
| Fake lossless missed (transcodes, disguised or not; 3,314 files) | 49 (1%) | 49 (1%) |
| Fake lossless marked Suspect | 72% | 78% |
| Fake bitrate missed (1,152 files) | 49% | 35% |
| Fake bitrate from 96, 128 or 160 kbps MP3 missed (576 files) | 18% | 11% |
| CD audio upsampled to 96 kHz missed (62 files) | 81% | 81% |
| Negatives flagged, from sources not already flagged (791 files) | 6 (0.8%) | 6 (0.8%) |
| 640 real lossless files flagged | 93 (14.5%) | 93 (14.5%) |
| 500 real high-bitrate MP3 and AAC files flagged | 48 (9.6%) | 50 (10.0%) |

Version 8 adds two rules: a second frame grid search after converting between 44.1 and 48 kHz, and a comparison of the trained model's bitrate estimate with what a high-bitrate MP3 or AAC file declares.

## Method

**Sources.** 2,766 candidate files held 1,753 lossless ones (1,517 FLAC, 211 PCM WAV and AIFF, 25 APE), 133 hours across 1,645 recordings, mostly 16-bit 44.1 kHz (250 files at 24-bit 44.1 kHz, 64 at 48 kHz, 7 at 96 kHz). M4A files were checked by codec and none were ALAC. Files are only read, through APFS clones.

**Splits.** Files that share a recording (normalised artist and title) or an album folder form one group, and each group goes whole into the development set (1,113 files) or the held-out set (640), by a seeded hash. Recordings the detector had been calibrated on are forced into development. Every rule and threshold was chosen on development files, and the held-out set was scored once, after the code was final.

**Ground truth.** A file in a lossless container isn't proof of a lossless source, and picking the files the detector passes would be circular. So false alarms are reported for all files and separately for two groups whose origin is known without asking the detector: **documented** (a ripping log, checksum file or cue sheet beside the audio, or a soundboard folder; 170 files) and **store** (a Bandcamp comment tag; 64 files). The remaining 1,519 are **unverified**, and some of them are certainly fakes.

**Variants.** A stratified, seeded sample takes one file per recording, and a 75 s excerpt from each is turned into about 87 files: decoded transcodes, the same transcodes disguised (resampled, upsampled, padded to 24 bits, dithered, gain changed, trimmed, time-stretched, two lossy generations), low-bitrate files re-encoded at high bitrates, and as negatives the untouched excerpt, processed but never lossy copies of it, and honest lossy encodes. Encoders: LAME 4.1; Apple AAC and HE-AAC (`aac_at`, `afconvert` from macOS 27.2); ffmpeg 9.1's AAC, libopus, MP2, AC-3, E-AC-3 and WMA; libvorbis (`oggenc` from vorbis-tools 1.4.3); Musepack 1.30.1. No ATRAC encoder is available.

**Scoring.** The driver runs the same `analyze` call as a library audit, with the trained model. A fake is **missed** when its verdict is Pass. A genuine file is a **false alarm** when it is Warning or Suspect. Intervals are 95%, from resampling whole groups, since variants of one source and tracks of one album aren't independent; when every outcome agrees, they are Wilson intervals on the number of groups.

## Results

All numbers are held-out unless marked. "Missed" means Pass.

### Fake lossless

3,314 transcodes and disguised transcodes. Version 8 changes no miss here; it turns Warnings into Suspects.

| Source codec (plain transcode) | n | Missed | Suspect | Warning |
|---|---|---|---|---|
| MP3, 128 to 320 kbps, V0, V2 | 384 | 0 | 99% | 5 |
| Opus, 64 to 256 kbps | 320 | 0 | 99.7% | 1 |
| MP2, 192 and 320 kbps | 128 | 0 | 95% | 7 |
| AAC (Apple, ffmpeg, HE-AAC) | 320 | 1 | 86% | 44 |
| WMA, 128 and 192 kbps | 128 | 0 | 82% | 23 |
| Musepack q5 and q7 | 128 | 0 | 65% | 45 |
| Vorbis q3 to q9 | 256 | 0 | 50% | 129 |
| E-AC-3, 192 kbps | 64 | 1 | 12% | 55 |
| AC-3, 192 and 448 kbps | 128 | 47 (46 at 448) | 9% | 69 |

| Disguise | n | Missed | Suspect, version 7 | Suspect, version 8 |
|---|---|---|---|---|
| Resampled 44.1 to 48 kHz or back | 320 | 0 | 44% | 85% |
| Encoded at 48 kHz, saved at 44.1 kHz | 114 | 0 | 56% | 92% |
| Two lossy generations | 192 | 0 | 100% | 100% |
| Start trimmed | 128 | 0 | 95% | 95% |
| Gain changed | 128 | 0 | 95% | 95% |
| Padded to 24 bits | 128 | 0 | 94% | 94% |
| Dithered | 128 | 0 | 91% | 91% |
| Pitch changed | 64 | 0 | 84% | 84% |
| Tempo changed 2% | 128 | 0 | 15% | 15% |
| Upsampled to 96 kHz | 128 | 0 | 15% | 15% |

### Fake bitrate

Missed share for a low-bitrate file re-encoded as MP3 320 kbps, MP3 V0 or AAC 256 kbps (192 files a row).

| Low-bitrate source | Missed, version 7 | Missed, version 8 | Suspect, version 7 | Suspect, version 8 |
|---|---|---|---|---|
| MP3 96 kbps | 2% | 2% | 96% | 96% |
| MP3 128 kbps | 10% | 9% | 24% | 80% |
| AAC 128 kbps | 62% | 30% | 7% | 16% |
| MP3 160 kbps | 41% | 22% | 19% | 47% |
| MP3 192 kbps | 84% | 76% | 1% | 5% |
| Opus 96 kbps | 97% | 72% | 0% | 2% |

### False alarms

**Real lossless files.** Both versions flag the same 93 of 640 held-out files. By what is known about their origin: documented 0 of 91 (95% interval 0 to 10%), store 4 of 37, unverified 89 of 512 (17%, of which 62 are Suspect). On the 1,113 development files: documented 6 of 79, store 1 of 27, unverified 100 of 1,007. Forty of the held-out flags are an MP3 or AAC frame grid that the model agrees with, which is strong evidence of a fake, so much of the unverified rate is probably real fakes. None of it has been confirmed by ear.

**Processed genuine audio and honest encodes.** 14 of the 64 sampled sources have their own untouched excerpt flagged, which makes everything made from them suspect too. From the other 50, 6 of 791 files are flagged in both versions (0.8%, 95% interval 0 to 2.4%). Over all 64 sources, 12% of the 1,011 negatives are flagged in both versions; version 8 moves 12 of them, all from already flagged sources, up one step.

**Real MP3 and AAC files** of 224 kbps or more (a seeded sample of 500 per split, from 5,130): held-out, version 7 flags 48 and version 8 flags 50 (one MP3 and one AAC go from Pass to Warning), and 8 MP3 Warnings with a cutoff under 19 kHz become Suspect. Development: 26 and 28.

### What catches what

Flagged held-out fakes by the evidence in the report. A file can have several; "model only" means the spectral rules passed it.

| Fakes | Flagged | Spectrum | Frame grid | Opus edge | Model | Model only |
|---|---|---|---|---|---|---|
| Transcodes | 1,807 | 664 | 602 | 182 | 1,796 | 359 |
| Disguised | 1,458 | 165 | 933 | 42 | 1,457 | 318 |
| Fake bitrate | 742 | 575 | 0 | 0 | 496 | 167 |

The trained model matters: without it the spectral rules pass 22% of the lossless fakes (27% in version 7). It reads FLAC, WAV and AIFF but not ALAC, so expect ALAC fakes to be caught less often.

**Reasons.** The named codec is right for every flagged AAC, Vorbis, WMA and Musepack transcode, 95% of MP3 (1,093 of 1,145), 97% of MP2 and 86% of Opus. It is never right for AC-3 and E-AC-3, which neither the rules nor the model know. When a reason names a source bitrate, it is within 25% of the truth for 88% of MP3 transcodes and 74% of AAC, but only 13% of Opus, 20% of Vorbis, and 16% of fake bitrate files, so read it as a hint.

**By source.** Missed lossless fakes stay between 0 and 2% for every genre folder, sample rate, bit depth and provenance group. The groups differ only in how many of their sources are already flagged.

## Changes in analyzer version 8

Both rules were chosen on development files. [Audio quality analysis](../decisions/audio-quality-analysis.md#analyzer-version-8-resampled-grids-and-re-encoded-lossy-files) records them.

- **Frame grid after resampling.** A decode converted from 44.1 to 48 kHz, or back, loses its grid at the new rate. When a 44.1 or 48 kHz file shows none, the sampled passages are converted to the other rate and searched again. On the 1,113 full development files it changed one verdict (Warning to Suspect, a 48 kHz file with an MP3 grid at 44.1 kHz) and found a second grid in a file that was already Suspect.
- **Re-encoded lossy files.** An MP3 or AAC file declaring 224 kbps or more is scored by the model, and an estimate under 180 kbps makes it Warning, or Suspect if the spectrum already said Warning. On development data (proposed threshold, then what it did):

| Estimate threshold | Honest encodes flagged (95) | MP3 160 to 320 caught (32) | MP3 192 to 320 caught (32) | Real files the spectrum passed, newly flagged (500) |
|---|---|---|---|---|
| 170 kbps | 0 | 17 | 5 | 2 |
| **180 kbps** | 1 | 28 | 7 | 2 |
| 190 kbps | 2 | 32 | 16 | 4 |
| 200 kbps | 2 | 32 | 27 | 8 |

A higher threshold catches more but also flags more real files (2 at 180 kbps, 8 at 200), nothing says which of those are genuine, and a false alarm costs more than a miss.

**Cost.** The second grid search runs only when the first finds nothing, and adds about 4% to a lossless file (a median of 25 ms over 40 files of 44.1 kHz audio; one thread, loudness and key analysis skipped, best of three rounds on a busy M3). Scoring a high-bitrate MP3 or AAC file with the model costs much more: about 310 ms a file, which makes the quality pass 1.8 times as long for those files (40 files). On a 1,151-file test library, 652 of them MP3s, the benchmark driver at four threads took 174 s with version 7 and 255 s with version 8. A library audit also measures loudness and key, so it should slow by a smaller share; that wasn't measured.

**On the test library.** Across those 1,151 files, version 8 changes 8 verdicts, all 320 kbps MP3s flagged by the model: 5 Warning to Suspect (content ending between 15 and 16.9 kHz) and 3 Pass to Warning. The 3 keep content to about 20.2 kHz, as genuine 320 kbps encodes do, and their estimates are 158, 178 and 179 kbps, so they may be false alarms. Listen to them before trusting the 180 kbps threshold.

**Not adopted or not tried.**

- **Clearing soft-shelf Warnings the model calls clean.** Eight of the 1,113 development files (4 of them documented) are soft-shelf Warnings with a model probability under 1%, and no development fake relied on a soft shelf alone against a clean model. It would be the first case of the model clearing a spectral finding, so it waits for the maintainer to listen to those files.
- **Steep 20 kHz walls** stay Warning, as decided for version 3.
- **A second encoder grid inside an MP3 or AAC file** was not tried: the file's own grid is the strongest one present, and the model's estimate already separates most low-bitrate sources.
- **AC-3, E-AC-3 and upsampled CD audio** have no new rule. Why the upsampled files pass wasn't investigated.

## Limits

- **One library.** Mostly electronic music plus some live recordings, one person's sources. Run it on yours before trusting the rates.
- **Ground truth is partial.** Only 234 of the 1,753 files have a documented or store origin, and the library copy had a review decision on just one track.
- **Excerpts.** Variants are 75 s excerpts, so a whole track gives the search more passages.
- **Sample size.** 64 held-out sources in 46 groups. When a rate is 0 or 100%, the interval is still about 8 points wide.
- **Encoders.** Only those listed. ATRAC, Fraunhofer MP3, iTunes' own MP3 encoder and old LAME versions weren't tested, and the model may have been trained on some of the ones that were.

## Run it on your own files

```bash
cargo build --release -p overtone-audio --example detector_bench
cd scripts
uv run --locked python detector_bench.py inventory --source ~/Music/Lossless --work ~/detector-bench
uv run --locked python detector_bench.py genuine --work ~/detector-bench --label now
uv run --locked python detector_bench.py run --work ~/detector-bench --label now --split heldout --sources 80
uv run --locked python detector_bench.py report --work ~/detector-bench --label now --split heldout
```

It needs ffmpeg, `lame`, `oggenc` and `mpcenc` (`brew install ffmpeg lame vorbis-tools musepack`); a missing encoder only drops its variants. Add `inventory --lossy` and `genuine --lossy` to score your high-bitrate MP3 and AAC files too. To compare two builds on the same files, pass `run --also <label>=<driver>`. Runs resume where they stopped, use at most four threads, keep a few sources' files on disk at a time, and stop when free space runs low. The work folder holds your file paths, so keep it outside any repository.
