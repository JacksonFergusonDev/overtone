# Lossless detector benchmark

Measured December 24, 2026 on the maintainer's M3, on their own lossless library. It asks how often the quality detector catches fake lossless and fake bitrate files, how often it flags genuine ones, and what analyzer version 8 changes. Only aggregate counts are recorded here; file lists stay on the maintainer's Mac.

## Answer

**Lossless files made from lossy ones are almost always caught, and fake bitrate files often aren't.** Analyzer version 8 turns more resampled fakes from Warning into Suspect. It doesn't change what is missed or what is falsely flagged.

| Fresh held-out sample (40 sources, 38 groups, 4,712 files) | Version 7 | Version 8 |
|---|---|---|
| Fake lossless missed (transcodes, disguised or not; 2,158 files) | 38 (1.8%) | 38 (1.8%) |
| Fake lossless marked Suspect | 67% | 73% |
| Fake bitrate missed (1,200 files) | 45% | 45% |
| CD audio upsampled to 96 kHz missed (40 files) | 92% | 92% |
| Genuine files and honest encodes flagged, from sources not already flagged (1,217 files) | 36 (3.0%) | 36 (3.0%) |
| Of those, MP3s made from audio low-passed at 12 kHz (74 files) | 28 | 28 |
| Everything else genuine or honest (1,143 files) | 8 (0.7%) | 8 (0.7%) |

No file lost a flag. 121 files went from Warning to Suspect: 120 disguised fakes and one processed copy of a source that was already flagged.

**Honest mono and old material.** Of the 37 sources not already flagged, none of the dual-mono, single-channel, old-recording or ffmpeg AAC encodes is flagged, and 2 of 148 near-mono and narrow ones are. MP3s made from audio low-passed at 12 kHz are the exception: the spectral rules, unchanged here, read the 12 kHz edge in a 256 or 320 kbps file as an upscale and flag 28 of 74. A file like that from your own library deserves a listen before you replace it.

**Mono and ffmpeg AAC fakes.** Every transcode decoded from a mono MP3 or an ffmpeg AAC file is Suspect or Warning. Re-encodes are another matter: 38 of 40 single-channel MP3 128 kbps files saved again at 320 kbps pass (one channel at 128 kbps gets as many bits as each channel of a 256 kbps stereo file, so there is less to find).

The tables below come from the first held-out set (64 sources), which is larger but has been looked at; a review of it led to one version 8 rule being removed, which is why the fresh sample above was drawn.

## Method

**Sources.** 2,766 candidate files held 1,753 lossless ones (1,517 FLAC, 211 PCM WAV and AIFF, 25 APE), 133 hours across 1,645 recordings, mostly 16-bit 44.1 kHz (250 files at 24-bit 44.1 kHz, 64 at 48 kHz, 7 at 96 kHz). M4A files were checked by codec and none were ALAC. Files are only read, through APFS clones.

**Splits.** Files that share a recording (normalised artist and title) or an album folder form one group, and each group goes whole into the development set (1,113 files) or the held-out set (640), by a seeded hash. Recordings the detector had been calibrated on are forced into development. Every rule and threshold was chosen on development files.

**What the held-out files have seen.** Version 7 scored the full held-out files before the version 8 rules were designed, though those results weren't used to design them. The first held-out variant run was planned for 80 sources and stopped at 64, and its tables were also made at 48 sources on the way. A review then used its results to question the model rule. After that rule was removed and the code committed, a fresh sample of 40 sources was drawn from held-out groups that no variant had been made from, and scored once.

**Ground truth.** A file in a lossless container isn't proof of a lossless source, and picking the files the detector passes would be circular. So false alarms are reported for all files and separately for two groups whose origin is known without asking the detector: **documented** (a ripping log, checksum file or cue sheet beside the audio, or a soundboard folder; 170 files) and **store** (a Bandcamp comment tag; 64 files). The remaining 1,519 are **unverified**, and some of them are certainly fakes.

**Variants.** A stratified, seeded sample takes one file per recording, and a 75 s excerpt from each is turned into about 87 files (about 120 in the fresh sample, which added the mono, narrow, low-passed and ffmpeg AAC kinds): decoded transcodes, the same transcodes disguised (resampled, upsampled, padded to 24 bits, dithered, gain changed, trimmed, time-stretched, two lossy generations), low-bitrate files re-encoded at high bitrates, and as negatives the untouched excerpt, processed but never lossy copies of it, and honest lossy encodes, including dual mono, single-channel, near-mono, narrow, low-passed and old-recording stand-ins. Encoders: LAME 4.1; Apple AAC and HE-AAC (`aac_at`, `afconvert` from macOS 27.2); ffmpeg 9.1's AAC, libopus, MP2, AC-3, E-AC-3 and WMA; libvorbis (`oggenc` from vorbis-tools 1.4.3); Musepack 1.30.1. No ATRAC encoder is available, and no Fraunhofer one: Homebrew has disabled its `fdk-aac-encoder` formula.

**Scoring.** The driver runs the same `analyze` call as a library audit, with the trained model. A fake is **missed** when its verdict is Pass. A genuine file is a **false alarm** when it is Warning or Suspect. Intervals are 95%, from resampling whole groups, since variants of one source and tracks of one album aren't independent; when every outcome agrees, they are Wilson intervals on the number of groups.

## Results

All numbers below are from the first held-out set unless marked, and describe version 8 as it is now. "Missed" means Pass.

### Fake lossless

3,314 transcodes and disguised transcodes. Version 8 changes no miss here; it turns Warnings into Suspects, from 72% to 78% overall.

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

Missed share for a low-bitrate file re-encoded as MP3 320 kbps, MP3 V0 or AAC 256 kbps (192 files a row). The frame grid search only runs on lossless files, so versions 7 and 8 give the same results: 49% of the 1,152 files are missed.

| Low-bitrate source | Missed | Suspect |
|---|---|---|
| MP3 96 kbps | 2% | 96% |
| MP3 128 kbps | 10% | 24% |
| AAC 128 kbps | 62% | 7% |
| MP3 160 kbps | 41% | 19% |
| MP3 192 kbps | 84% | 1% |
| Opus 96 kbps | 97% | 0% |

### False alarms

**Real lossless files.** Both versions flag the same 93 of 640 held-out files. By what is known about their origin: documented 0 of 91 (95% interval 0 to 10%), store 4 of 37, unverified 89 of 512 (17%, of which 62 are Suspect). On the 1,113 development files: documented 6 of 79, store 1 of 27, unverified 100 of 1,007. Forty of the held-out flags are an MP3 or AAC frame grid that the model agrees with, which is strong evidence of a fake, so much of the unverified rate is probably real fakes. None of it has been confirmed by ear.

**Processed genuine audio and honest encodes.** 14 of the 64 sampled sources have their own untouched excerpt flagged, which makes everything made from them suspect too. From the other 50, 6 of 791 files are flagged (0.8%, 95% interval 0 to 2.4%). Over all 64 sources, 12% of the 1,011 negatives are flagged.

**Real MP3 and AAC files** of 224 kbps or more (a seeded sample of 500 per split, from 5,130): 48 held-out files are flagged (9.6%), and 26 development ones.

### What catches what

Flagged fakes by the evidence in the report. A file can have several; "model only" means the spectral rules passed it.

| Fakes | Flagged | Spectrum | Frame grid | Opus edge | Model | Model only |
|---|---|---|---|---|---|---|
| Transcodes | 1,807 | 664 | 602 | 182 | 1,796 | 359 |
| Disguised | 1,458 | 165 | 933 | 42 | 1,457 | 318 |
| Fake bitrate | 575 | 575 | 0 | 0 | 0 | 0 |

The trained model matters: without it the spectral rules pass 22% of the lossless fakes. It reads FLAC, WAV and AIFF but not ALAC, so expect ALAC fakes to be caught less often.

**Reasons.** The named codec is right for every flagged AAC, Vorbis, WMA and Musepack transcode, 95% of MP3 (1,093 of 1,145), 97% of MP2 and 86% of Opus. It is never right for AC-3 and E-AC-3, which neither the rules nor the model know. When a reason names a source bitrate, it is within 25% of the truth for 88% of MP3 transcodes and 74% of AAC, but only 13% of Opus, 20% of Vorbis, and few fake bitrate files, so read it as a hint.

**By source.** Missed lossless fakes stay between 0 and 2% for every genre folder, sample rate, bit depth and provenance group. The groups differ only in how many of their sources are already flagged.

## Changes in analyzer version 8

**Frame grid after resampling.** A decode converted from 44.1 to 48 kHz, or back, loses its grid at the new rate. When a 44.1 or 48 kHz file shows none, the sampled passages are converted to the other rate and searched again ([decision](../decisions/audio-quality-analysis.md#analyzer-version-8-resampled-grids)). On the 1,113 full development files it changed one verdict (Warning to Suspect, a 48 kHz file with an MP3 grid at 44.1 kHz) and found a second grid in a file that was already Suspect. On the 640 full held-out files and the 1,151 files of a test library it changes none. It doesn't work on a file trimmed after it was resampled: a review found none of 14 such files.

**Cost.** The second search runs only when the first finds nothing, and adds about 4% to a lossless file (a median of 25 ms over 40 files of 44.1 kHz audio; one thread, loudness and key analysis skipped, best of three rounds on a busy M3). MP3 and AAC files cost what they did.

**Removed before release: the model's bitrate estimate for MP3 and AAC files.** Scoring files that declare 224 kbps or more, and flagging an estimate under 180 kbps, caught more fake bitrate files but flagged genuine ones, mostly mono and narrow stereo. [The decision](../decisions/audio-quality-analysis.md#analyzer-version-8-resampled-grids) has the numbers.

**Not adopted or not tried.**

- **Clearing soft-shelf Warnings the model calls clean.** Eight of the 1,113 development files (4 of them documented) are soft-shelf Warnings with a model probability under 1%, and no development fake relied on a soft shelf alone against a clean model. It would be the first case of the model clearing a spectral finding, so it waits for the maintainer to listen to those files.
- **Steep 20 kHz walls** stay Warning, as decided for version 3.
- **A second encoder grid inside an MP3 or AAC file** was not tried: the file's own grid is the strongest one present.
- **AC-3, E-AC-3 and upsampled CD audio** have no new rule. Why the upsampled files pass wasn't investigated.

## Changes in analyzer version 9

Measured December 27, 2026 on the M3 (release builds of version 8 and version 9 scoring the exact same excerpts and files side by side) against a 1,144-file inventory from `local/music` (429 lossless: 214 dev, 215 held-out; 715 high-bitrate lossy: 368 dev, 347 held-out). All rules and thresholds in [analyzer version 9](../decisions/audio-quality-analysis.md#analyzer-version-9-lossy-to-lossy-and-hi-res-upsample-forensics) were chosen on the development split (24 sources) and synthetic fixtures, then evaluated once on the held-out split (24 unseen sources, 2,818 variant files covering all plain transcodes, disguises, upsamples, fake-bitrate re-encodes, genuine controls, and honest lossy encodes).

### Summary (held-out split, 24 unseen sources, 2,818 variant files)

| Metric | Version 8 | Version 9 |
|---|---|---|
| Plain fake lossless missed (696 files) | 20 (2.9%) | 20 (2.9%) |
| Disguised fake lossless Suspect rate (594 files) | 69.5% (413/594) | 76.8% (456/594) |
| Of those, upsampled to 96 kHz Suspect rate (48 files) | 6.2% (3/48) | 95.8% (46/48) |
| CD audio upsampled to 96 kHz missed (24 files) | 95.8% (23/24) | 4.2% (1/24) |
| CD audio upsampled to 96 kHz marked Suspect (24 files) | 0.0% (0/24) | 87.5% (21/24) |
| Fake bitrate missed (720 files) | 52.6% (379/720) | 19.7% (142/720) |
| Fake bitrate marked Suspect (720 files) | 15.8% (114/720) | 58.8% (423/720) |
| Held-out real lossless files flagged (215 files) | 14 (6.5%) | 14 (6.5%) |
| Genuine excerpts and controls flagged (184 files) | 10 (5.4%) | 10 (5.4%) |
| Honest lossy encodes flagged, all 24 sources (600 files) | 10 (1.7%) | 9 (1.5%) |
| Honest lossy encodes flagged, 23 clean sources (575 files) | 3 (0.5%) | 1 (0.2%) |
| Of those, MP3s of 12 kHz low-passed audio (48 files, all sources) | 5 (10.4%) | 0 (0.0%) |
| Held-out real high-bitrate lossy files flagged (347 files: 292 MP3, 55 AAC) | 17 (4.9%) | 22 (6.3%, 0 of 55 AAC) |

On the development split (24 sources, focused on upsamples, fake-bitrate re-encodes, and negatives): CD-to-96 kHz misses fell from 83.3% (20/24) to 0.0% (0/24; 95.8% Suspect), disguised 96 kHz Suspect rate rose from 4.2% (2/48) to 97.9% (47/48), fake-bitrate misses fell from 51.1% (368/720) to 21.5% (155/720; Suspect 17.6% to 55.3%, with cross-encoder AAC improved further after phase-excluded dual-window search), honest 12 kHz low-passed MP3 false alarms fell from 16.7% (8/48) to 0.0% (0/48), and full dev lossless files had 0 verdict changes (17/214 in both).

### Held-out fake bitrate breakdown by source codec

| Low-bitrate source | n | Missed, v8 | Missed, v9 | Suspect, v8 | Suspect, v9 |
|---|---|---|---|---|---|
| MP3 96 kbps | 96 | 0.0% | 0.0% | 74.0% | 85.4% |
| MP3 128 kbps | 96 | 20.8% | 5.2% | 16.7% | 74.0% |
| AAC 128 kbps (Apple + FFmpeg) | 192 | 46.4% | 19.3% | 9.9% | 63.5% |
| AAC 128 kbps (Apple `aac_at`) | 96 | 75.0% | 32.3% | 0.0% | 47.9% |
| AAC 128 kbps (FFmpeg `aac`) | 96 | 17.7% | 6.2% | 19.8% | 79.2% |
| MP3 160 kbps | 96 | 55.2% | 5.2% | 4.2% | 72.9% |
| MP3 192 kbps | 96 | 94.8% | 29.2% | 0.0% | 27.1% |
| Opus 96 kbps | 96 | 100.0% | 39.6% | 0.0% | 50.0% |
| Dual-mono MP3 128 to 320 kbps | 24 | 25.0% | 25.0% | 16.7% | 16.7% |
| Single-channel MP3 128 to 320 kbps | 24 | 100.0% | 95.8% | 0.0% | 0.0% |

Of the 565 held-out fake-bitrate files flagged by version 9 (up from 328 in version 8), 214 are caught by cross-codec or dual-window frame grids, 58 by the lossy Opus edge detector, and 293 by spectral rules (inner shelves, LAME low-pass expectations, and the flat-splatter guard). The main remaining blind spots are `Opus 96 -> MP3 320` (where LAME 320's 20.5 kHz low-pass removes Opus's 20 kHz leakage band), same-encoder `AAC 128 -> AAC 256` (whose inner and outer grids share both window shape and phase), and single-channel `MP3 128 -> MP3 320`.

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

Once you have looked at a held-out run, add `--skip-used now` to the next `run` to sample only groups it didn't touch.

It needs ffmpeg, `lame`, `oggenc` and `mpcenc` (`brew install ffmpeg lame vorbis-tools musepack`); a missing encoder only drops its variants. Add `inventory --lossy` and `genuine --lossy` to score your high-bitrate MP3 and AAC files too. To compare two builds on the same files, pass `run --also <label>=<driver>`. Runs resume where they stopped, use at most four threads, keep a few sources' files on disk at a time, and stop when free space runs low. The work folder holds your file paths, so keep it outside any repository.
