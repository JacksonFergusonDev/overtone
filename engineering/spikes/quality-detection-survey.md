# Quality detection survey

Researched December 10, 2026. This survey asks what Overtone's fake-lossless and upscale detector still misses and which open-source work could fill the gaps. Nothing was run or ported: sources were read on the web and in this repository, and no third-party binary or model was downloaded.

## Answer

Four things would improve a DJ library the most, in this order:

1. **Effective bit depth check (our own code, about 50 lines).** Overtone never looks at the sample values, so a 16-bit master padded into a 24-bit FLAC or WAV passes. `local/music` has 61 24-bit FLAC and 15 24-bit WAV files to test on.
2. **Opus, Vorbis, and other codec lattices, ported from [choon](https://github.com/tetra-fox/choon) (Rust, MPL-2.0).** It is the only project found that searches Opus and Vorbis decodes the way our frame grid searches MP3 and AAC. Very new, so treat it as a lead to benchmark, not a dependency.
3. **A neural second opinion from [lossprint](https://github.com/maxdjohnson/lossprint) (Rust, MIT code, MIT weights per its model card).** It runs a 1.4M-parameter model in pure Rust and could settle the 19.6-20.8 kHz walls the grid can't. Capped at Warning, never Suspect, like the FLAD plan.
4. **A second-generation grid search on MP3 files themselves.** Speculative, but it targets the biggest part of the library (652 of 1,151 files on `local/` are MP3).

Encoder fingerprinting (mp3guessenc style) adds explanation, not detection, and ranks fifth. No Rust crate replaces any of our hand-written detector code.

## 1. What Overtone flags today

| Signal | Applies to | Code | Library or ours |
|---|---|---|---|
| Spectral wall: median-smoothed Welch mean, 20 dB drop within 1.25 kHz, nothing coming back (peak-hold gap), steepness | All files | `analysis/spectrum.rs`, `analysis/verdict.rs` | Ours, on `realfft` and `rustfft` |
| Expected cutoff per bitrate (LAME lowpass table, AAC 0.5 kHz lower), bitrate measured from packet sizes | MP3, AAC | `analysis/verdict.rs` | Ours |
| Hi-res content check: content above 24.5 kHz in files at 88.2 kHz and up | Hi-res | `analysis/verdict.rs` | Ours |
| Sporadic content above a wall, flat-floor rule for decode clipping | Lossless | `analysis/verdict.rs` | Ours |
| Frame grid: MP3 hybrid filterbank and AAC-LC long-block MDCT (sine and KBD windows), phase search with control phases | Lossless at 48 kHz or below | `analysis/frame_grid/` | Ours, from ISO 11172-3 and 13818-7; one MPL-2.0 window table copied from Symphonia |
| Decoding | All | `analysis/decode.rs` | `symphonia` 0.6.1, ffmpeg fallback through `overtone-ffmpeg` |
| Integrity: full ffmpeg decode with error capture | Opt-in (`audit --integrity`) | `overtone-ffmpeg` | ffmpeg |
| Import checks: container and header structure, Xing/LAME header checksums, frame counts, an MP3 encoder slot that names `Lavf`/`Lavc` or is empty | MP3, FLAC, MP4, IFF | `import_check/` | Ours, on `lofty` for tags |
| Loudness, true peak, clipping (reports, not verdicts) | All | `analysis/true_peak.rs`, `ebur128` | Ours and `ebur128` |

Not present in the code today: any look at sample values (effective bit depth, wasted bits, dual mono), any Opus or Vorbis search, any encoder family guess, any model. The `bits_per_sample` field is only recorded and compared across conversions (`convert.rs`).

## 2. Projects and papers not already covered

Licenses were read from the repository or crate page. GPL-3.0-only compatibility: MIT, Apache-2.0, BSD, and LGPL-2.1 code can be used. MPL-2.0 code can be used if the MPL files stay under MPL (the precedent is `frame_grid/iso_window.rs`). AGPL and proprietary projects are ideas only.

| Project | Language, license | Maintenance | Method | Adds over Overtone |
|---|---|---|---|---|
| [choon](https://github.com/tetra-fox/choon) | Rust, MPL-2.0 on `main` (see the license warning below) | Created 2026-11-17, pushed 2026-12-08, 2 stars, one author, 476 commits | Frame grid for MP3, MP2, AAC, Vorbis, WMA, AC-3, E-AC-3: rerun the codec transform at every offset, an offset with far fewer values above rounding noise in 3 of 4 stretches is a grid. Quantizer-step check to confirm weak grids. Opus: CELT codes 21 band energies per 20 ms frame as whole 6 dB steps, so it counts frames whose band energies sit on that lattice. Re-scans files at the other of 44.1/48 kHz. Flags upsampled, bit-padded, and dual-mono files | Opus, Vorbis, WMA, AC-3, MP2 sources; MP3 or AAC decodes converted between 44.1 and 48 kHz; bit padding and dual mono; encoder family guess |
| [lossprint](https://github.com/maxdjohnson/lossprint) and [model card](https://huggingface.co/maxdj/lossprint) | Rust (inference with `tract`, pure Rust), MIT code, MIT per model card | Created 2026-08-14, pushed 2026-09-03, 22 stars | 1.4M-parameter CRNN on dual-resolution mid/side log spectrograms at the native rate, scored over 14.5 s windows (up to six per track, about 3 s CPU per track). Detects MP3, AAC, Vorbis, Opus, WMA, MP2, Musepack and estimates encoder family and bitrate | A learned verdict that doesn't depend on a cutoff or an aligned grid. Reported 0.24% false positives (6 of 2,469 masters), 99-100% detection except AAC at 94-96% |
| [truelossless](https://github.com/0n4sh0/truelossless) | Rust, MIT | 28 commits, 2 stars, thresholds "tuned on synthetic signals only" | Container sniffing, bandwidth and cliff sharpness, effective bit depth for 16-in-24 padding | Only the bit-depth idea, which is simple enough to write ourselves |
| [AudioAuditor](https://github.com/Angel2mp3/AudioAuditor) | C# (.NET 8), Apache-2.0 per a secondary source, not checked in the repository | Not checked | Cutoff-based upsample detection, a beta AI detector | Nothing new; skip |
| [lossless-verify](https://github.com/tdbdox/lossless-verify) | Python, MIT | 2 commits, 0 stars | 1 kHz band steps, "cliff steepness, not cutoff location" | Nothing beyond our wall rule |
| [fakeflac-go](https://github.com/drichline/fakeflac-go), [lossless_analyzer](https://github.com/axelarator/lossless_analyzer) | Go, and unknown | Small | Spectral share and bitrate estimates; fakeflac-go's README says it gives false negatives | Nothing |
| [mp3guessenc](https://mp3guessenc.sourceforge.io) (already known) | C, LGPL-2.1 per its project page | Last release 0.27.6 beta, 2021-07-31 | Bitstream only: scalefactor usage, padding, bit reservoir, block-type and joint-stereo statistics, LAME/Xing/VBRI tags, CRC checks | See section 3 |
| [flac-verifier](https://github.com/FraysKosher/flac-verifier) (already known) | Rust, AGPL-3.0-or-later, ideas only | 281 commits | Its README lists lattices for MDCT-1024 (Vorbis, AAC-KBD), MDCT-2048 (WMAv2), PQMF-576 (MP3 including V0 and `--lowpass -1`), MDCT-512 (AC-3), CELT-960 (Opus), and low-bit checks for padded 16-in-24, dither, and gain combs. Claims 98.83% balanced accuracy on its own 10,885-file arena | Confirms the same lattice approach as choon. Self-reported numbers only |
| [FLAD](https://github.com/Sg4Dylan/FLAD) (already assessed) | Python, Apache-2.0 | 11 commits | EfficientNet on side-channel spectrograms | The repository now has an `onnx/` folder, but no release asset and no statement on the weights or training data. Still not usable |

Papers:

- **Yang, Shi, Huang (SPIE 2010), [Detecting double compression of audio signal](https://spiedigitallibrary.org/conference-proceedings-of-spie/7541/75410K/Detecting-double-compression-of-audio-signal/10.1117/12.838695.short).** The first double-MP3 detector. Already the basis of our grid idea.
- **Bianchi et al. (EURASIP JIS 2014), [Detection and localization of double compression in MP3 audio tracks](https://link.springer.com/doi/10.1186/1687-417X-2014-10).** Statistics of quantized MDCT coefficients decide single versus double compression and locate the doubly compressed parts. Needs the coefficients from the bitstream, which `symphonia` doesn't expose.
- **Liu et al. (Cognitive Computation 2010), SVM on MDCT statistics.** Reported 55-81% accuracy by bitrate (as summarized by a search result, paper not read). Weak.
- **[Robust lossy audio compression identification (arXiv 2407.21545)](https://arxiv.org/html/2407.21545v1).** A CRNN for MP3, AAC (fdk), and Vorbis. Its useful finding is the failure mode: a model trained on default encoder settings scores 99.8% on matching data and collapses when the cutoff changes, and randomly masking the upper spectrum in training fixes most of it. It reports no released code or weights. This is the reason to benchmark any model on cutoffs it was not trained on.
- **Opus and Vorbis.** No peer-reviewed forensic method was found for either. The only concrete Opus method found is choon's CELT band-energy lattice, which is unreviewed.
- **lossyWAV.** No published or open-source detector was found. The documented marker is the `fact` chunk lossyWAV writes, and a file with that chunk stripped can't be told apart ([Hydrogenaudio discussion](https://hydrogenaud.io/index.php/topic,107081.0.html), not read in full). Choon's README says finer quantization steps than 16-bit rounding leave no holes to count, which probably applies to lossyWAV too. Untested.

### License warning on choon

The `choon` 0.1.0 and 0.2.0 releases on crates.io (2026-11-20 and 2026-11-23) list AGPL-3.0-only. The commit "relicense as MPL-2.0" landed on 2026-11-28, and `main` now carries MPL-2.0 in `Cargo.toml` and `LICENSE`. Only code from a commit after that date may be used, and the history shows the author changed course once, so ask the author to confirm in writing before porting. MPL-2.0 is file-level copyleft, so any ported file stays MPL-2.0 with its header and the rest of Overtone stays GPL-3.0-only (MPL-2.0 section 3.3 allows combining with GPL).

## 3. Specific assessments

### Opus and Vorbis sources

Our grid misses both. Choon reports finding 1,190 of 1,190 public-set and 3,008 of 3,010 library-set Opus decodes (64-256 kbps) and all Vorbis q2-q8 decodes, though its thresholds were tuned on the same files, so this is a ceiling. It documents what it misses: Opus with a level change after decoding (hybrid and under 20 ms frames), mono folded or mid/side converted decodes, and decodes mostly made of pitch post-filtered frames that were cut at the start. Vorbis decodes read as AAC about one time in 13, and q10 slips through (4 of 602). Opus is only checked at 44.1 and 48 kHz, and a stretch needs about 30 seconds of non-silent audio.

Our own port would need the CELT band-energy lattice (RFC 6716 section 4.3) and a Vorbis MDCT-1024 with the Vorbis power-sine window (not KBD; flac-verifier's README says KBD alpha 4 for Vorbis, which is worth checking against the Vorbis I spec before copying either claim). The Vorbis half is a small extension of `frame_grid/mdct.rs` (a new window shape and 2048-point transform). The Opus half is a new file.

Whether we need it at all is the first benchmark question: the FLAD assessment already proposed encoding Opus and seeing if the cutoff rules catch it. Opus low-passes near 20 kHz at most bitrates, so it likely lands on Warning at low confidence today.

### Fake 24-bit and fake 96 kHz

- **Fake 96 kHz.** Already covered: content above 24.5 kHz is required in files at 88.2 kHz and up, and a wall at the CD band edge is Suspect. Choon adds a list of lower-rate band edges (11.025, 16, 22.05, 24 kHz) to name the original rate, and a separate list (18.9, 15, 13.02 kHz) for odd source rates. That is a reason string, not a new detection. A gap remains for a 96 kHz file that carries ultrasonic noise (noise-shaped dither or a leaking resampler) above 24.5 kHz; the wall rule still sees the 22 kHz step, so it is likely covered, but untested.
- **Fake 24-bit.** Not covered at all. Three cases, easy to hard: (a) zero-padded low bits, where the OR of all sample values has 8 trailing zero bits; (b) 16-bit audio with a gain change or 24-bit dither, where the occupied levels of a quiet passage form a comb with step 256 (or step g times 256) instead of a dense set; (c) noise-shaped 16-in-24, where the noise floor in quiet blocks sits near -98 dBFS instead of -140. Choon's `bit_padded` flag fires when `bit_depth_effective <= 16` on a file claiming more than 16, and flac-verifier's README lists padded, dither, and gain-comb checks. Neither source was read far enough to state its exact math, so the method here is ours. Cases (a) and (b) need only a pass over integer samples before conversion to float, in `decode.rs`.
- **32-bit files (decided):** Keep 32-bit files skipped in `bit_depth.rs`. `local/` has only four 32-bit WAVs, 32-bit integer samples do not survive the `f32` decode round-trip losslessly, and 32-bit float WAVs are typically DAW exports rather than padded hi-res masters.

### Encoder fingerprinting

Mp3guessenc is a bitstream-only tool, so it only applies to MP3 files, not lossless decodes, and it has not been released since 2021. Overtone's import check already reads the LAME, Xing, and `Lavf` header slot. What a fuller fingerprint would add is an explanation ("last encoded by Fraunhofer, bitrate 320, lowpass 20 kHz") and one real detector: a file whose header names one encoder family while the frames follow another's scalefactor pattern. Choon takes a different route for decodes: neighbouring-band quantizer step bounds per encoder family plus the decoder delay (LAME 48, Helix 96, Apple AAC 960, libopus 228). Its own numbers show the limits: the step bounds named only 27% of LAME decodes, and it names an encoder family wrongly about one time in 13 for Vorbis. The value is the reason text on a Suspect, not a change in who gets flagged.

### ML classifiers and weights

| Model | Weights license | Provenance | Verdict |
|---|---|---|---|
| lossprint 1.0 | MIT (model card) | 22,250 tracks from 11,004 releases, encoded with real codecs; the music source is not stated | The only usable one found. Embedded in the crate, runs on `tract`, no ONNX Runtime needed. Self-reported numbers on its own held-out set |
| FLAD | Not stated; repository is Apache-2.0 | Not stated | Not usable without a license statement |
| arXiv 2407.21545 | No weights released | Private commercial library | Reference for the robustness lesson only |

Neural verdicts can't give a reason a DJ can check, and the paper above shows they fail quietly when encoder settings change. So a model vote may raise a file to Warning and add a line to the reason, never set Suspect on its own. Whether the training data's provenance matters for shipping GPL-3.0-only software with embedded weights is a license-hygiene question for the maintainer.

### Rust crates that could replace our code

None replaces anything without loss:

- **choon** overlaps `frame_grid/` (MP3 and AAC), but ours is calibrated against `local/` and its output feeds `verdict.rs` directly. Take the additional codecs, not a replacement. Its `measure` and `read` split (slow measuring, fast reading under many thresholds) is a good design to compare with ours.
- **`symphonia-opus` 0.1.3 and `rusty_aac` 2.0.2** are decoders. We don't need either: the files under test are already lossless.
- **`realfft` and `rustfft`** stay (already benchmarked against `phastft`).
- Nothing on crates.io was found for effective bit depth or spectral wall detection.

## 4. Ranked candidates and benchmarks

Every benchmark reads `local/music` only. Create synthetic files in a temporary directory with `tempfile` or a scratch path (not under `local/`), and build any third-party code from source in a separate scratch directory rather than installing a prebuilt binary.

### 1. Effective bit depth (own code)

- **Method.** In the decode loop, before float conversion, accumulate the OR of all sample values, a count of distinct values in samples under 2^10 in magnitude, and the share of samples whose value is a multiple of 256. Report effective bits (a 24-bit file that uses 16 or fewer is "padded"). Handle the gain-comb case by testing whether the occupied levels in quiet blocks sit on a lattice of spacing 256 times some gain between 0.5 and 1.
- **Measure.** On the 61 24-bit FLACs, 15 24-bit WAVs, and 4 32-bit WAVs in `local/` (counted by reading file headers): how many report 16 effective bits, and for each, whether the spectrogram shows a noise floor near -98 dBFS. On synthetic files made with ffmpeg from the 16-bit FLACs: `-sample_fmt s32` (zero padded), `volume=-3dB` before 24-bit output (gain comb), and 24-bit output with TPDF dither (should read as 24 bits, a known miss).
- **Expected.** The zero-padded and gain-comb cases are found every time, dithered ones are not. Real padded files in a DJ library are rare, so expect a handful of hits at most. False positives on genuine 24-bit masters are the risk to measure: a very quiet master with digital silence must not read as padded, so count only blocks above -60 dBFS.
- **Plug-in.** A new finding beside the verdict: `QualityVerdict::Warning` with reason "claims 24-bit, uses 16", Suspect when padded with exact zeros across the whole track. It is independent of the spectral rules, so it applies to files that otherwise Pass. Bump the analyzer version.

**Measured December 10, 2026:** a scan of the 91 FLAC and WAV files in `local/music` that declare 24 or 32 bits (60 s from 0:30, the low byte of each 24-bit sample) found 9 that are 16-bit audio padded with zeros: every track of the Soul Mass Transit System album has 8 trailing zero bits in every sample. `Sammy Virji - Never Let You Go.flac` has a nonzero low byte in only 41% of samples, which needs a closer look. The other 81 use the low byte in 96% or more of samples. Padding doesn't change how a track sounds (16 bits is CD quality), so the finding belongs beside the verdict as information ("16-bit audio in a 24-bit file"), not as Suspect.

### 2. Opus and Vorbis lattices, ported from choon

- **Method.** Encode 20 genuine FLACs from `local/music` (a mix of sparse and dense masters, 44.1 kHz, plus the 48 kHz ones) with ffmpeg to Opus 64, 96, 128, 192, 256 kbps and Vorbis q2, q5, q8, q10, decode to 16-bit FLAC, then run `overtone-cli audit` on the folder. Run choon (built from a post-2026-11-28 commit in scratch) on the same folders and on the 430 lossless files in `local/` unchanged.
- **Measure.** Detection rate per codec and bitrate for Overtone today versus choon; choon's verdicts on the 11 grids Overtone found and on the 13 steep-wall Warnings; its disagreement with Overtone on the other 400 lossless files. Time per file (ours costs about 88 ms for the grid search).
- **Expected.** Overtone's spectral rules put most Opus and Vorbis decodes at Warning, a few at Pass. Choon should lift most to a named source. If choon flags files Overtone calls Pass and the 400 untouched files stay clean, port the Opus and Vorbis scans. If it flags a few `local/` files, listen to those: they are either real hits or the false-positive risk its README admits for lowpassed masters.
- **Plug-in.** Extend `frame_grid::LossyCodec` with `Opus` and `Vorbis`; `verdict.rs` already makes a found grid Suspect. A new codec means a new analyzer version and a one-time reanalysis. Cost grows with each hypothesis, so measure the added time per file.

### 3. lossprint as a second opinion

- **Method.** Build the lossprint CLI from source in scratch (the model is embedded in the crate). Run it over all 430 lossless files and the 61 24-bit files in `local/`, then over synthetic transcodes of 24 genuine FLACs: LAME 320, V0, V2, AAC 256 and 320 (Apple and ffmpeg), Opus 128, Vorbis q5, and the same sources with an added 19 kHz low-pass before encoding to test the robustness lesson from the 2024 paper.
- **Measure.** Its false-positive rate on the files Overtone calls Pass (the model card claims 0.24%, and 0.3 to 1.0% on band-limited masters; `local/` is dance music with many low-passed masters, so expect the upper end). Its detections on the 13 steep-wall Warnings, the 11 grids, and the 24 synthetic sets, by codec and bitrate. Time per track against its 3 s claim on the M3, at 4 threads.
- **Expected.** It helps most on 320 kbps and V0 MP3, the hardest sources for the spectral rules, and on AAC at 256 kbps or more where it claims 94-96%. If it clears more than 3 of the 13 steep walls or flags several of them as transcodes, it is useful for ordering the review queue. Throughput of 3 s per track costs about 15 minutes for the first audit of `local/` on 4 threads, which is more than the current audit.
- **Plug-in.** A second evidence field next to the frame grid: model says lossy with a probability, estimated codec and bitrate. In `verdict.rs` it only lowers or raises confidence within Warning and adds a reason line, never sets Suspect. Run it only on files that already carry a Warning or an Inconclusive verdict to limit the cost. Heavy: a model dependency and a model file in the app.

### 4. Second-generation grid on MP3 files (speculative)

- **Method.** The existing grid search skips MP3 files because they carry their own grid. Re-run the MP3 hybrid filterbank search on decoded MP3 audio but exclude the file's own phase (the decoder delay of 528 + 1 samples plus the LAME encoder delay, from the header). A second zero-rich phase would be a first-generation encode that survived.
- **Measure.** Make 20 sources: encode a FLAC to MP3 128 kbps, decode, re-encode at 320 kbps CBR, and decode again, and also V0 to 320. Controls: a direct 320 encode of the same FLACs and 20 real 320 kbps MP3s from `local/` that the spectral rules already call Pass. Report how many second grids are found and the false-positive rate on the controls and on the 652 MP3s.
- **Expected.** The second encode adds quantization noise at the first grid's zero positions, so the first grid survives only where the second encode also zeroed (high bands, quiet frames). The 128 to 320 case is already Suspect by cutoff, so the new coverage is V0 to 320 and 256 to 320, where it may find little. The papers by Yang and Bianchi work on MDCT coefficients inside the bitstream, which is a stronger test but needs our own Huffman and side-info parser, so only go there if the PCM-domain test shows signal.
- **Plug-in.** A new `FrameGridCheck` mode for MP3 and M4A files, and a Warning for an unexplained second grid. If the benchmark shows nothing, drop it and record the negative result in the decision file.

### 5. Encoder family in the reason text

- **Method.** Read the LAME, Xing, and VBRI header fields and the encoder slot we already parse in `import_check/mpeg.rs`, and compare the header lowpass to the measured wall. For lossless decodes, use choon's offset and window pair (delay 48 for LAME and 960 with a sine window for Apple AAC) from the frame grid phase we already find.
- **Measure.** On the 652 MP3s, how often the header's lowpass disagrees with the spectral wall (a header saying 20.5 kHz over a 16 kHz wall is a 128 kbps source under a LAME re-encode). On the 11 lossless grids, whether the delay gives a consistent encoder name, checked against the known synthetic sources (LAME, Apple, ffmpeg).
- **Expected.** Better reason text, and a few extra MP3 flags where the header disagrees with the audio. No change to lossless verdicts.
- **Plug-in.** Reason strings in `verdict.rs` and the import findings. No new dependency.

## 5. Not verified

- Choon's accuracy figures are the author's, tuned on the same corpus, and the project is three weeks old. I did not read `grid.rs` or `engine.rs`, so the Opus lattice math, the quantizer-step bounds, and the bit-padding rule are described from the README and the threshold names only.
- Lossprint's license on the weights comes from the Hugging Face metadata, and the training audio's source and license are not stated. Its first-release date and the version history are not visible, and the model card's full per-codec tables were not available through the page reader.
- Whether the Vorbis window is KBD alpha 4 (flac-verifier README) or the Vorbis power-sine window (my recollection of the Vorbis I specification) was not checked against the spec.
- AudioAuditor's license came from a secondary source, not the repository.
- The EUSIPCO 2018 paper found in search (a PDF with unreadable text) was not read, and no paper on lossyWAV detection exists in what was found.
- FLAD's `onnx/` folder contents were not listed.
- `local/` bit-depth counts come from reading FLAC STREAMINFO and WAV `fmt` headers only, so AIFF, M4A, and 24-bit files with an ID3 prefix are not counted.
- Overtone's current behavior on Opus and Vorbis decodes, padded 24-bit files, and 96 kHz files with ultrasonic noise is inferred from the code, not measured.

## Benchmarks run after the survey

Run December 10, 2026 on an M3 MacBook Air with the analyzer version 4 release build. Sources: 2-minute excerpts of 6 FLACs from `local/music` that Pass with content to 21.9 kHz, encoded with ffmpeg 8 (`libopus` at 96, 160, and 256 kbps; ffmpeg's built-in `vorbis` encoder at q5, because this ffmpeg has no `libvorbis`), decoded back to 16-bit 44.1 kHz FLAC in a scratch folder, then scanned and audited with `overtone-cli`.

| Source | Pass | Warning | Suspect |
|---|---|---|---|
| Original FLAC | 6 | 0 | 0 |
| Opus 96 kbps | 6 | 0 | 0 |
| Opus 160 kbps | 5 | 1 | 0 |
| Opus 256 kbps | 0 | 6 | 0 |
| Vorbis q5 (ffmpeg's encoder) | 0 | 3 | 3 |

- **Opus is a real blind spot.** At 96 and 160 kbps, 11 of 12 Opus-sourced FLACs Pass: Opus codes the full band to 20 kHz, and resampling from 48 kHz leaves no wall. Only 256 kbps shows a 20 kHz wall, which is a Warning. YouTube serves Opus at about 160 kbps, so a YouTube rip saved as WAV or FLAC almost always Passes today.
- **Vorbis from ffmpeg's encoder is caught, but named wrong.** Its 17.2 kHz wall gives a Warning, and three of six show an "AAC frame grid", because the frame-grid search's Kaiser-Bessel window matches this encoder's. `libvorbis`, which real files come from, was not tested.
- **Padded bit depth is real in this library.** See the measurement under candidate 1.

## lossprint benchmark

Run December 10, 2026 on the M3 MacBook Air with `lossprint` 1.1.0 built from crates.io (`cargo install lossprint --features cli`; the Git checkout has no model, the published crate embeds it and `build.rs` checks its SHA-256), at the default 0.5 threshold, against the analyzer version 5 release build.

**Cost.** The model file is 5.7 MB of ONNX; the CLI binary with `tract` is 27 MB. One track takes 1.9 s on one thread with a 570 MB peak; all 430 lossless files in `local/` took 6.9 minutes on 4 threads (3.7 s of CPU per track) with a 2.3 GB peak.

**Synthetic transcodes.** Six 2-minute excerpts of genuine FLACs, each as Opus 96/160/256, ffmpeg Vorbis q5, LAME 320, V0, 320 with `--lowpass -1`, 320 of a 19 kHz low-passed copy, and Apple AAC 256, plus the originals and the low-passed originals as controls:

| Set | lossprint | Overtone v5 |
|---|---|---|
| 18 Opus | 18 transcode (all labeled `opus`) | 18 Suspect |
| 6 Vorbis | 6 transcode (2 labeled `vorbis`, 4 `ffmpeg_aac`) | 3 Suspect, 3 Warning |
| 24 MP3 (320, V0, no low-pass, pre-filtered) | 24 transcode (all `mp3`) | 22 Suspect, 2 Pass (V0 and no low-pass, both from source 6) |
| 6 AAC 256 | 6 transcode, lowest 0.97 | 5 Suspect, 1 Pass (source 6) |
| 6 originals | 6 clean, highest 0.095 | 6 Pass |
| 6 originals low-passed at 19 kHz | 6 clean, all below 0.01 | 5 Pass, 1 Warning |

The pre-filtered MP3 set is the robustness case from arXiv 2407.21545; lossprint still scored all six at 1.00.

**`local/` (430 WAV, AIFF, and FLAC files), against Overtone's verdicts:**

| Overtone | lossprint clean | lossprint transcode |
|---|---|---|
| Pass (406) | 399 | 7 |
| Warning (14) | 13 | 1 |
| Suspect (10) | 0 | 10 |

- It agrees on all 10 lossless Suspects.
- It scores 12 of the 13 steep 20 kHz Warnings at 0.000 and the 13th at 0.005: support for the standing decision to leave them as Warnings rather than raise them.
- The other Warning, Bring Me The Horizon "Can You Feel My Heart (Sota Remix)", a 48 kHz WAV written by ffmpeg with a wall near 18.5 kHz, it calls Opus at about 106 kbps with probability 1.000. That is a YouTube rip shape our Opus edge rule doesn't cover (a low-bitrate encode cuts below 20 kHz).
- It flags 7 files Overtone passes, all with content to 21-21.9 kHz: Raiser, Zeal and Coppa "Pipebomb" (0.997, `mp3`), ROOM202 "Are U Feelin Me" (1.000, `vorbis`), Sammy Virji "Hackney Pigeon [Unreleased]" (0.84, `ffmpeg_aac`), Killa P and Badness "Nuh Failer (Bakey ID Bootleg)" (0.77), Sub Focus "I Found You" (0.68), BRAVE "ARTERIES" (0.67), and Acraze "Do It To It (Sub Focus Remix)" (0.63). None is confirmed either way. Two are unreleased bootlegs, which are often built from lossy material, and a full-band spectrum to 21.9 kHz rules out a default LAME or Apple AAC encode, so some of the weaker ones are likely false positives on loud, dense masters. If all 7 are false, that is 1.7% of the 406 Pass files, against the 0.24% the model card reports.

**Assessment.** On synthetic transcodes it is better than our rules everywhere we measured, including the source our grid misses. On real files it agrees with every Suspect and clears the steep-wall Warnings, which is the job the survey proposed for it. The 7 unexplained flags are the open question, and the reason to keep it capped at Warning. The cost is real but bounded: running it only on files Overtone doesn't already call Suspect or Pass would be about 20 files on `local/`, a few seconds; running it on every lossless file adds about 7 minutes to the first audit and needs a memory cap (one worker, or two).

**Maintainer review of the 7**, by spectrogram: Hackney Pigeon and Nuh Failer look clearly fake, with a low-pass near 16 kHz that loud content still crosses and, on Hackney Pigeon, striping; Acraze and Pipebomb look suspicious, with an intensity drop near 16 kHz; ARTERIES mildly to moderately suspicious (and other tracks on the same album look suspicious though neither check flags them); ROOM202 low confidence; Sub Focus "I Found You" probably genuine. So at least 4 of the 7 are likely real catches, all of a shape the wall rule misses: a soft shelf, not a 20 dB wall. That decided [analyzer version 6](../decisions/audio-quality-analysis.md#analyzer-version-6-trained-model-second-opinion).

### Core ML conversion

Run December 10, 2026 in a scratch folder (coremltools 9.0, torch 2.15, macOS 27 on the M3). The model's input is a (1, 4, 1024, 1245) float32 log spectrogram per 14.5 s window at 44.1 kHz; it is four conv blocks, two bidirectional LSTMs, and three heads (transcode probability, 7 codec families, log2 bitrate).

**Route.** `onnx2torch` has no LSTM converter, so the network was re-implemented in PyTorch (about 80 lines) with the ONNX weights loaded into it, checked against onnxruntime to 1e-6, traced, and converted to an ML Program. Two workarounds: `2**x` in the bitrate head converted wrong (bitrate off about 50 times), so it is written as `exp(x ln 2)`; and the frame count is fixed at 1245, because dynamic shapes broke the converter, so tracks shorter than 14.5 s would need padding or a second model.

**Accuracy** against onnxruntime, on synthetic inputs only (the spectrogram front end is private in the crate, so real windows couldn't be dumped): fp32 within 3e-7 on every output; fp16 within 0.0021 on the transcode probability and 0.43% on bitrate.

**Cost per 14.5 s window**, from a Swift harness loading the compiled `.mlmodelc`, medians of 50 runs. The machine was busy during the first run (load average 45-50); the two rows rerun at a lower load are marked.

| Backend | Time per window | Peak memory |
|---|---|---|
| tract (lossprint 1.1.0, CPU, one thread) | about 300 ms | about 540 MB |
| onnxruntime CPU | 54-225 ms | about 505 MB |
| Core ML fp16, CPU only | 40 ms (rerun) | 228 MB |
| Core ML fp16, CPU and GPU | 25-29 ms | 170 MB |
| Core ML fp16, CPU and Neural Engine | 10-11 ms | 160 MB |
| Core ML fp16, all units | 3.7 ms (rerun) | 161 MB |
| Core ML fp32, all units (GPU) | 25 ms | 175 MB |

Memory includes about 120 MB of test input held by the harness, so the model itself needs about 40-50 MB on Core ML against about 500 MB on tract. The compiled fp16 model is 2.8 MB. fp32 never runs on the Neural Engine.

**Built** in December 2026: see [Core ML backend](../decisions/audio-quality-analysis.md#core-ml-backend). Enumerated shapes turned out to keep the model off the Neural Engine, so it ships as two fixed-shape models.

**What it would take.** Core ML also runs on Intel Macs (CPU and GPU, no Neural Engine), and the compiled model is the same file for both architectures, so the universal DMG stays one download. Linux and Windows keep `tract`, which also stays the exact reference for tests. The work: the spectrogram front end (private in lossprint, so ported or exposed upstream), a Core ML call from Rust (`objc2-core-ml`), padding for short tracks, the compiled model shipped as an app resource, and a check on real audio that fp16 doesn't flip verdicts near the 0.5 threshold.

## Recommendation

**Status, December 10, 2026:** items 1 and 2 are built in analyzer version 5; see [Analyzer version 5](../decisions/audio-quality-analysis.md#analyzer-version-5-opus-sources-and-padded-bit-depth). The Opus detector came from the spectrum (the 20 kHz band edge onto flat leakage), not from choon's method, and nothing from choon was used.

1. **Build the effective bit depth check now.** It is our own code, small, and found 9 real files. Show it as information ("16-bit audio in a 24-bit file") beside the verdict, not as Suspect.
2. **Build an Opus detector next.** It closes the largest measured gap. Write it from the Opus specification ([RFC 6716](https://www.rfc-editor.org/rfc/rfc6716), whose reference code is BSD-licensed) and use choon only as a reference for the method, unless its author confirms the MPL-2.0 relicense in writing. The 18 Opus files above are its first test set; add YouTube-style 160 kbps rips of a few more genres before calibrating.
3. **Try lossprint after that, as a second opinion on Warnings only,** and benchmark it on the same Opus set and on the 13 lossless 20 kHz Warnings in `local/`.
4. **Skip the second-generation MP3 grid and encoder fingerprinting for now.** Both promise little for a DJ library.
