# Cross-platform alternatives to MusicUnderstandingSession

Research only, done December 11, 2026. Nothing here was built or benchmarked. Facts marked "verified" were read from the cited page or API in this session. "Unverified" means it comes from memory or a secondary summary and must be checked before anyone relies on it. The Apple side is documented in [music understanding outputs](../../decisions/music-understanding-outputs.md) and [Apple on-device AI](../../decisions/apple-on-device-ai.md).

**Correction (2026-12-13):** this survey missed that Overtone already ships a DSP section detector on every platform, and its CPU speed concern about separation doesn't hold for Open-Unmix. See [results.md](results.md) for measurements.

## In short

Overtone already ships cross-platform answers for two of the four capabilities, and they beat Apple's on this library. The open gaps are structure and per-instrument activity, and neither has a clean permissively licensed drop-in.

| Capability | Recommended shortlist | Status |
|---|---|---|
| Beats, downbeats, tempo | Beat This! (already shipped via the `beat-this` crate on `rten`), with the trimmed-mean tempo fix from [key and BPM](../../decisions/key-and-bpm.md) | Done. Beat This! got 73.9% of drum and bass tempos right with no octave folding against Serato, where Apple halves every one. Optional: BeatNet as a second opinion, madmom only as a reference |
| Key | Keep the libkeyfinder port. Benchmark two newcomers: keysh (ONNX, 0.67 MB, MIT code, but non-commercial weights) and MusicalKeyCNN `keynet.pt` (MIT code, 1.9 MB) | libkeyfinder is 66.9% exact against Serato on 1,031 local tracks. A small CNN may beat it, but needs a license-clean retrain or a license check |
| Structure | 1) A DSP route on the Beat This! bar grid (no model). 2) All-In-One architecture, ideally the Raveform EDM weights, as the accuracy ceiling. 3) SongFormer only as a research reference | All-In-One needs separated stems as input and NATTEN, so it is heavy. SongFormer depends on non-commercial MuQ weights |
| Instrument activity | 1) A small purpose-trained activity model (distill from Demucs stems on licensed data). 2) HTDemucs or Open-Unmix `umxhq` stems reduced to activity curves, as the quality reference | Nothing small and permissive exists off the shelf. Full separation is far slower than Apple's single pass |
| Loudness | `ebur128` 0.1.11 (already used) | Done |
| All-in-one | All-In-One (`allin1`) gives beats, downbeats, tempo, and labeled segments in one pass. Essentia and BeatNet bundle several tasks but fail on license or accuracy | None replaces Apple's single call |

Verdict: a cross-platform ONNX or Rust stack can match or beat Apple on beats, downbeats, tempo, and key today, because Overtone already runs the two best open components. It cannot yet match Apple on structure and instrument activity at Apple's price (about 75x realtime for everything in one call). The best open structure models need a Demucs-class separation front end, which the Demucs README puts at about 1.5 times the track duration on CPU. Matching Apple there means either accepting a slow, optional, background job on Linux and Windows, or training small purpose-built models on data Overtone is allowed to use. The licensing situation is the harder constraint than the engineering: most of the strong open structure and key weights are CC BY-NC or have unclear training-data terms.

## Capability 1: beat, downbeat, tempo

| Candidate | Code license | Weights license | Reported accuracy | Size and speed | Runtime | Notes |
|---|---|---|---|---|---|---|
| [Beat This!](https://github.com/CPJKU/beat_this) (ISMIR 2024) | MIT | MIT, with a caveat: "some of the training files are fully copyrighted or under limited Creative Commons licenses" (README, verified) | Table 2 of the [paper](https://arxiv.org/abs/2407.21658) on GTZAN (held out): beat F1 89.1, CMLt 79.8, AMLt 89.8, downbeat F1 78.3, no DBN. Cross-validation beat F1: Ballroom 97.5, Hainsworth 91.9, Harmonix 95.8, SMC 62.7 (verified from the HTML paper) | About 20M parameters (78 MB checkpoint), small model about 2M (8.1 MB). Local measurement: small model 16 to 19 s per 4-minute track under heavy machine load, so treat as an upper bound | PyTorch; community ONNX exports on Hugging Face (for example `nilsbc/beat-this-onnx`, `musetric/beat-this-onnx`); Rust port [`beat-this` 1.1.0](https://crates.io/crates/beat-this) (MIT) with a pure-Rust `rten` backend and optional `ort` backend | Already in Overtone. Trained on 18 datasets (4,556 tracks), none of them GiantSteps, so GiantSteps tempo is a fair test. Beat F1 is strong, continuity (CMLt) is weaker than a DBN. No Core ML export found on Hugging Face |
| [madmom](https://github.com/CPJKU/madmom) | BSD | CC BY-NC-SA 4.0 (the `LICENSE` file says all model and data files are non-commercial and asks commercial users to contact the authors, verified) | Not collected; Raveform reports madmom beat F1 0.947, downbeat F1 0.669 on its EDM test set | Small RNNs, fast on CPU | Python and Cython | Unusable for shipping. Already recorded as skipped in [oss reference projects](../../decisions/oss-reference-projects.md). Keep only as an evaluation reference |
| [BeatNet](https://github.com/mjhydri/BeatNet) | CC BY 4.0 (repo license, verified) | Shipped in the repo under that license (verified from the file layout; training data terms unverified) | Not read. The README has badges for online GTZAN results only | Small CRNN, real-time design | PyTorch, depends on madmom for the DBN or particle filter | CC BY on code is awkward for GPL-3.0-only (a data license, not a software one). Online-first design; the offline mode still uses madmom's DBN. Low priority |
| [Beat Transformer](https://github.com/zhaojw1998/Beat-Transformer) | MIT | Unverified | Not collected | Unverified | PyTorch | Last push 2024-04. Beat This! supersedes it on the numbers in the Beat This! paper (unverified comparison) |
| [Beat This! Live](https://arxiv.org/abs/2611.34277) and LC-Beating | Unverified | Unverified | Secondary summary only: GTZAN beat F1 80.6 to 86.7 over BeatNet+. Unverified | Causal models | Unverified | Online trackers for live use. Not relevant to offline library analysis |
| Essentia TempoCNN, [DeepRhythm](https://github.com/bleugreen/deeprhythm), [tempo-cnn](https://github.com/hendriks73/tempo-cnn) | AGPL-3.0 (all three) | Essentia models CC BY-NC-SA 4.0 (verified on the [models page](https://essentia.upf.edu/models.html)) | Not collected | Small CNNs | TF, PyTorch | Tempo classifiers, no beats. AGPL code and NC weights both fail the license screen |
| qm-dsp, aubio, stratum-dsp | GPL-2.0+, GPL-3.0, MIT or Apache | n/a | Measured locally: qm-dsp 53.8% within 0.5 BPM, aubio 23.5%, stratum-dsp 40.5% on 264 tracks | Fast | C++, C, Rust | Already rejected on drum and bass half-tempo errors (see [key and BPM](../../decisions/key-and-bpm.md)) |
| All-In-One (below) | MIT | MIT tag on Hugging Face | Harmonix only | Heavy | PyTorch | Beat and downbeat as a side output of structure analysis |

Half-tempo on drum and bass: no source I read reports a tempo octave rate for Beat This! on EDM beyond Overtone's own measurement. Raveform notes only that AMLt forgives double and half tempo. Test on GiantSteps tempo (Beatport EDM, 664 previews) with the standard Acc1 and Acc2 metrics, and on the local drum and bass folder.

## Capability 2: key

| Candidate | Code license | Weights license | Reported accuracy | Size and speed | Runtime | Notes |
|---|---|---|---|---|---|---|
| libkeyfinder (Rust port in `crates/audio/src/analysis/key/`) | GPL-3.0-or-later, fine for GPL-3.0-only | n/a (DSP) | Local: 66.9% exact, 85.4% Camelot-adjacent, MIREX 76.0 against Serato on 1,031 tracks. A third-party quote of [Knees et al. 2015](https://huggingface.co/dmckean44/keysh) has KeyFinder at 45.36% exact on GiantSteps (older version, secondary source) | 38 ms per minute of audio | Pure Rust | Incumbent. Matches C++ on 1,151 of 1,151 tracks |
| [keysh](https://huggingface.co/dmckean44/keysh) | MIT | CC BY-NC-SA 4.0 (model card, verified) | Self-reported on its own card, not independently checked: GiantSteps+ MIREX .819 and 78.3% exact, original GiantSteps labels .760 and 71.8% exact, FMA electronic .719. The card also quotes a Kuartz benchmark putting it level with Mixed In Key 11 | 162k parameters, 0.67 MB ONNX, about 80 ms per song plus 31 ms for tuning on one CPU thread (self-reported) | ONNX; input is a `librosa` CQT (22.05 kHz, 144 bins, hop 4096), which would have to be ported to Rust | Trained on 2026-12-07, so brand new and with one maintainer; the card says the network was designed by an AI model. NC-SA because some training sources (MAESTRO, Hooktheory labels) are NC. The card states that weights trained only on freely usable data can be licensed freely and ships training scripts. Training data includes Beatport previews (CC BY-SA 4.0 labels) and YouTube audio used for training only. A retrain on clean data is the route to a shippable model |
| [MusicalKeyCNN](https://github.com/a1ex90/MusicalKeyCNN) (Korzeniowski and Widmer, ISMIR 2018) | MIT | Unstated for `keynet.pt` (1.9 MB); trained on GiantSteps-MTG | README table on GiantSteps: weighted 73.51, 66.72% correct. Same table lists Mixed In Key 8.3 at 75.70 and Rekordbox 7.12 at 65.53 (README, verified as printed) | 1.9 MB, small CQT CNN | PyTorch; OpenKeyScan ([rekordcloud](https://github.com/rekordcloud/openkeyscan-analyzer), MIT) packages it | Easiest model to convert and ship. GiantSteps is its own test set, so it cannot be evaluated there by Overtone without leakage checks (it trains on the MTG set; confirm no overlap with the test set) |
| KeyMyna ([paper](https://arxiv.org/abs/2604.10021)) | Unstated in the repo | MLP heads on Myna-Vertical, hosted on Google Drive | Repo README only: GiantSteps weighted 75.91, accuracy 72.02. Not independently verified | Unverified | PyTorch | Research code with anonymous authorship text. Skip |
| Essentia key (`KeyExtractor`, Edma, Temperley profiles) | AGPL-3.0 | n/a | Third-party quote: 30.46% exact on GiantSteps (2015) | Fast | C++ | Fails license screen, and weak accuracy |
| Mixxx or qm-dsp key | GPL-2.0+ | n/a | Measured locally: 45.8% exact | Fast | C++ | Already rejected |

Takeaway: the realistic upside is a small CNN trained on licensed data, evaluated against libkeyfinder on `local/music` and GiantSteps. A key CNN is the easiest of all candidates to run on Core ML, ONNX, and `tract`.

## Capability 3: structure and phrase boundaries

Apple gives three bar-aligned, unlabeled levels. DJs want phrase boundaries (8, 16, 32 bars) and drop, breakdown, buildup edges, not "verse" and "chorus".

| Candidate | Code license | Weights license | Reported accuracy | Size and speed | Runtime | Notes |
|---|---|---|---|---|---|---|
| [All-In-One](https://github.com/mir-aidj/all-in-one) (Kim and Nam, WASPAA 2023) | MIT | MIT (Hugging Face model repo tag; `taejunkim/allinone`, 17 `.pth` files, verified) | Table in the SongFormer README on Harmonix: ACC 0.740, HR.5F 0.596, HR3F 0.730. The paper's own numbers were not retrievable | Reports 73 s for 10 songs (33 min) on an RTX 4090. SongFormer's table lists 9 to 12 s per song on an L40 | PyTorch with NATTEN (needs a source build on Windows); input is Demucs-separated stems, so the Demucs weight license question applies | Last commit 2023-10. Trained on Harmonix (912 Western pop tracks, annotations MIT). Predicts beats, downbeats, tempo, and labeled segments. Heavy to ship |
| All-In-One retrained on [Raveform](https://transactions.ismir.net/articles/10.5334/tismir.288) (TISMIR 2026) | MIT (`mir-aidj/raveform` repo) | The `taejunkim/allinone` repo contains `raveform-fold3-mrkbf2f8.pth`, but the Raveform page links no weights and says v2 "will be released soon" (verified). License unverified | Paper: Raveform test set beat F1 0.991, downbeat F1 0.965, HR.5F 0.835. madmom beat F1 0.947, downbeat F1 0.669. Beat This! was not evaluated in the paper | Same as All-In-One | Same | The best fit for DJ music: 1,423 expert-annotated EDM tracks with labels Intro, Buildup, Breakdown, Drop, Cooldown, Bridge, Outro. Dataset is CC BY 4.0 per the article; the web page states no license. Audio is not distributed (YouTube IDs) |
| [SongFormer](https://github.com/ASLP-lab/SongFormer) (Oct 2025) | CC BY 4.0 (repo `LICENSE`, verified) | The HF card says CC BY 4.0, but inference loads MuQ weights, which are CC BY-NC 4.0 (MuQ README, verified) and MusicFM weights (MIT on Hugging Face, trained on the Million Song Dataset) | Own README: Harmonix ACC 0.795 to 0.807, HR.5F 0.696 to 0.703, HR3F 0.78 | 688M float32 parameters on the model card, 2 to 4 s per song on an L40 | PyTorch, custom code | Non-commercial MuQ dependency is a dealbreaker for shipping, though fine for a research baseline |
| EDMFormer ([summary](https://www.emergentmind.com/topics/edm-98), March 2026) | Unverified | Unverified | Third-party summary: EDM-98 HR.5F 0.616 against 0.569 for SongFormer. Unverified | Uses MuQ and MusicFM embeddings into a SongFormer encoder | PyTorch | Inherits the MuQ license problem. EDM-98 is 98 tracks with no stated license |
| MusicFM, MERT, MuQ, CLAP | MusicFM MIT; MERT and MuQ weights CC BY-NC 4.0 (verified on Hugging Face); CLAP code CC0 | MusicFM `pretrained_msd.pt` MIT per its card | n/a (foundation models) | 95M to 330M parameters (MERT) | PyTorch | Embeddings for custom heads. Only MusicFM passes the license screen. MusicFM's README says it released the FMA-trained model "to avoid potential licensing complications", which hints that the MSD one has some |
| [MSAF](https://github.com/urinieto/msaf) and classic novelty methods (Foote, SF, CNMF) | MIT | n/a | Not collected; classic methods are known to score well below neural ones on Harmonix (unverified) | Fast, CPU | Python, easy to port | Boundaries only, no labels. Useful as a baseline and as the base of a DSP route |
| Custom DSP route: beat-synchronous chroma, MFCC, and energy features on the Beat This! bar grid, novelty curve snapped to 4/8/16/32 bar grid, using the loudness and instrument curves | n/a | n/a | To be measured | Milliseconds per track | Pure Rust | The cheapest way to get bar-aligned phrase boundaries on all three platforms. Raveform's own paper uses 4- and 8-measure regularity only as an annotation prior (verified), so a grid prior is defensible |

## Capability 4: instrument and stem activity

Apple returns 20 Hz vocal, drum, bass, and other activity curves directly from a small Core ML model. The open equivalents either separate stems (heavy) or do not exist.

| Candidate | Code license | Weights license | Reported quality | Size and speed | Runtime | Notes |
|---|---|---|---|---|---|---|
| [HTDemucs](https://github.com/adefossez/demucs) (the original `facebookresearch/demucs` repo is archived) | MIT | Unclear. README: "The license of the weights is not clear: MusDB contains some data that were only usable for research purpose", and the 6-source model "likely means CC-NC-BY" (verified) | 9.0 dB SDR on MUSDB HQ (README); 9.2 with sparse attention and fine-tuning | About 80 MB per model in Core ML conversions (4 stems). README: CPU time "roughly equal to 1.5 times the duration of the track" | PyTorch; many community ONNX exports; `demucs.cpp` (MIT, ggml and Eigen, no Python) | Best known quality. Too slow for a whole library on CPU. Weight license is a risk to shipping, and a cause for concern for any model trained on its output |
| HTDemucs Core ML conversions: [`dexxdean/htdemucs-coreml`](https://huggingface.co/dexxdean/htdemucs-coreml) (MIT, 10 s segments, FP32 about 400 MB or FP16 about 200 MB), [`john-rocky/CoreML-Models`](https://github.com/john-rocky/CoreML-Models) (Apache-2.0, 80 MB, 7.8 s segments), schism-audio, GOVO | Per repo | Inherit Demucs | Conflicting claims: one port says FP16 reconstruction is "catastrophically" broken and keeps FP32 on CPU, another publishes FP16 with a residual of -62.5 dB on the Neural Engine (search summaries, unverified) | Unknown on Core ML. An MLX port reports about 73x realtime on an M4 Max (unverified, not Core ML) | Core ML | Conversion workarounds are documented: real-valued STFT and ISTFT (no `complex64`), manual multi-head attention decomposition, precomputed overlap-add indices |
| [Open-Unmix](https://github.com/sigsep/open-unmix-pytorch) `umxhq` | MIT | `umxhq` MIT on [Zenodo](https://zenodo.org/records/3370489) (verified). `umxl` is CC BY-NC-SA 4.0 (README, verified) | Lower than Demucs; the README claims state of the art for SiSEC 2018 only | Small BiLSTM, fast | PyTorch, ONNX exports on Hugging Face | Trained on MUSDB18-HQ, whose own terms are research-oriented. Clean code license |
| [Spleeter](https://github.com/deezer/spleeter) | MIT | README states only the code license; weights license unverified | README: "100x faster than real-time" on a GPU (verified as printed) | Small U-Net | TensorFlow; ONNX conversions on Hugging Face (one card flags the license as ambiguous) | Older, lower quality. Same training-data uncertainty |
| BS-RoFormer, Mel-Band RoFormer, MDX23C, SCNet (training zoo: [ZFTurbo](https://github.com/ZFTurbo/Music-Source-Separation-Training), MIT) | MIT | Varies per checkpoint, many community trained on private data | BS-RoFormer paper: 9.80 dB SDR on MUSDB18HQ without extra data ([arXiv](https://arxiv.org/abs/2309.02612)) | Large; GPU-oriented | PyTorch, ONNX exports exist | Best quality, worst cost and unclear weights. Reference only |
| AudioSet taggers (PANNs, YAMNet, AST) and Essentia MTG-Jamendo instrument models | PANNs code MIT (verified); others unverified | Essentia models CC BY-NC-SA (verified); PANNs and YAMNet unverified | Clip or 0.5 s level labels, not 20 Hz stem activity | Small to medium | TF, PyTorch, ONNX | Possible teacher signals, not drop-ins |
| [Basic Pitch](https://github.com/spotify/basic-pitch) | Apache-2.0 | Apache-2.0 per README | Note transcription, not stem activity | Tiny | Ships TF, Core ML, TFLite, and ONNX models in one package (verified) | Useful as a polyphonic "other instruments present" cue, not as a vocal or drum detector |

Practical conclusion: build a small frame-level activity model rather than a separator. Distill from Demucs stems or Apple's own outputs on music Overtone is allowed to train on (the license question for the teacher's weights still applies). Apple's curves are deterministic and available on macOS, which makes them usable as pseudo-labels for a research benchmark but not as training data for a shipped model without a license check (unverified legal question; ask the maintainer).

## Capability 5: loudness

`ebur128` 0.1.11 (MIT, port of libebur128) already computes integrated loudness, loudness range, and true peak in the audit pass. Apple's BS.1770 values are redundant. Nothing to add.

## Runtimes and shipping cost

| Runtime | Version and status (crates.io, verified) | Fit |
|---|---|---|
| `rten` | 0.28.0, updated 2026-11-08 | Pure Rust, already runs Beat This!. Best for CNNs and transformers it supports |
| `tract` | 0.23.11, 2026-11-27 | Pure Rust ONNX, already runs lossprint on Linux and Windows |
| `ort` | 2.0.0-rc.15, 2026-10-19, still a release candidate | ONNX Runtime bindings. Needs a native library. Execution providers for Core ML, DirectML, CUDA exist in ONNX Runtime (unverified in this session) |
| `candle-core` | 0.11.1 | Pure Rust, PyTorch-like. Would need models re-implemented |
| `burn` | 0.23.0-pre.3 | Pre-release |
| Core ML from Rust | `objc2-core-ml` 0.3.2 (2025-10), `coreml-rs` 0.5.4 (2025-06, stale) | Overtone already embeds `.mlmodelc` files and uses a helper for lossprint, see [audio quality analysis](../../decisions/audio-quality-analysis.md#core-ml-backend) |

Rules of thumb from that precedent: re-implement the network in PyTorch, load the ONNX weights, convert to a fixed-shape fp16 ML Program, and keep `tract` or `rten` as the exact reference and the Linux and Windows path. That model kept probability differences under 0.002. An enumerated-shape model was kept off the Neural Engine on that project (15 ms instead of 3.4 to 4.0 ms), so fixed shapes should be the default. coremltools does not read ONNX directly in current releases (unverified), which is why the lossprint script rebuilt the network.

## License and build-complexity summary

| Candidate | Verdict | Reason |
|---|---|---|
| Beat This! | Ship (done) | MIT code and weights, pure-Rust port. Training-data caveat is documented by the authors |
| libkeyfinder port | Ship (done) | GPL-3.0-or-later code |
| keysh | Benchmark, do not ship as is | NC-SA weights. Shippable only if retrained on clean data |
| MusicalKeyCNN | Benchmark | MIT code, weights license unstated, tiny |
| madmom | Reference only | NC weights |
| Essentia and essentia.js | Do not use | AGPL-3.0 code, CC BY-NC-SA weights (proprietary license on request) |
| DeepRhythm, tempo-cnn | Do not use | AGPL-3.0 |
| All-In-One | Benchmark, ceiling for structure | MIT, but Demucs front end, NATTEN, and an old codebase |
| Raveform weights | Benchmark if the license is confirmed | Weights exist in the repo, license not stated on the page |
| SongFormer, EDMFormer | Research reference only | MuQ weights are CC BY-NC |
| MERT, MuQ | Do not use | CC BY-NC 4.0 |
| HTDemucs | Reference and teacher | Weight license "not clear" per the author |
| Open-Unmix `umxhq` | Benchmark as a light separator | MIT weights on Zenodo, trained on MUSDB18-HQ |
| Spleeter | Low priority | Weights license unverified |

Build complexity: anything that needs Python, PyTorch, NATTEN, or TensorFlow at runtime is out. Candidates that survive as shippable are models small enough to export to ONNX and run on `rten` or `tract` with a downloaded file, plus Core ML builds on macOS.

## Risks

- **Weights licensing.** NC weights, Demucs's unclear terms, and training-data caveats affect nearly every strong model. Record each decision in `engineering/decisions/` before shipping.
- **Single-maintainer and brand-new models.** keysh is days old and self-benchmarked. Treat its numbers as claims.
- **Serato as ground truth.** Overtone's own measurements show Serato disagrees with every tool on some drum and bass tempos. Prefer public expert-labelled sets for the headline numbers and use local tracks as a sanity check.
- **Evaluation leakage.** Beat This! `final*` and `small*` were trained on Harmonix, Ballroom, Hainsworth, SMC, and the others in Table 1, so only GTZAN is fair for them in the paper's own setup. All-In-One was trained on Harmonix (use its `harmonix-foldN` models for held-out folds). MusicalKeyCNN trains on GiantSteps-MTG.
- **Apple parity is not the target.** Apple's structure is unlabeled; open models give labels Overtone does not need and cannot automate (see the repo rule against automated vibe assignment). Measure boundaries only.
- **Conflicting Core ML claims.** Reports on HTDemucs FP16 disagree; do not assume a result before measuring.

## Benchmark plan

### Datasets

| Dataset | Use | Size and terms | Notes |
|---|---|---|---|
| [GiantSteps tempo](https://github.com/GiantSteps/giantsteps-tempo-dataset) | Tempo, octave errors | 664 two-minute Beatport previews; no license in the repo (unverified) | Not in Beat This!'s training list, so fair for it |
| [GiantSteps key](https://github.com/GiantSteps/giantsteps-key-dataset) | Key | 604 previews; license unstated | Standard key test set. GiantSteps+ is a corrected variant referenced by the keysh card |
| [Beatport EDM Key](https://zenodo.org/records/1101082) | Key | 1,392 tracks, CC BY-SA 4.0 per the keysh card | Do not mix with models trained on it |
| [Harmonix Set](https://github.com/urinieto/harmonixset) | Beats and structure | 912 pop tracks, annotations MIT, audio not included | Leakage for Beat This! and All-In-One except the fold models |
| [Raveform](https://mir-aidj.github.io/raveform/) | EDM beats, downbeats, phrase boundaries | 1,423 annotated tracks; CC BY 4.0 per the article, no license on the page; audio via YouTube IDs, not distributed | The most relevant public structure set for DJ tracks. Audio acquisition needs the maintainer's judgment |
| EDM-98 | EDM boundaries | 98 tracks, license unstated | Small. Optional |
| GTZAN with beat annotations, Ballroom | Beat F1, CMLt, AMLt | Public | GTZAN is the fair held-out set for Beat This! |
| `local/music` (maintainer's, git-ignored, never modify) | Sanity checks: BPM and key against Serato tags, drum and bass half-tempo, DJ-genre coverage | 1,151 files in the testing ground; Serato 4 `master.sqlite` has key for 1,032 and BPM for 1,031 | Read-only. Use `cp -c` clones in the scratchpad if any file must be touched. Reuse `engineering/spikes/key-bpm/score.py` and `tags.py` for matching |

### Metrics

- Beats and downbeats: F-measure (70 ms window), CMLt, AMLt via `mir_eval`. Tempo: Acc1 and Acc2 with 4% tolerance, plus an explicit half and double count for drum and bass.
- Key: exact, fifth, relative, parallel, and the MIREX weighted score, as in [key and BPM](../../decisions/key-and-bpm.md), plus Camelot-adjacent.
- Structure: boundary hit rate at 0.5 s and 3 s (`mir_eval.segment.detection`), and a DJ-specific metric: fraction of predicted boundaries within one beat of a reference boundary, and fraction landing on an 8-bar grid from the first downbeat.
- Activity: no public ground truth. Use (a) agreement with Apple's curves on macOS (correlation and range F1), (b) agreement with Demucs stem energy on a 50-track subset, and (c) a 20-track hand-checked subset by ear.
- Cost: seconds per track, x realtime, peak RSS, model size on disk, and energy.

### Harness

A Python script in a uv venv under the scratchpad (or `engineering/spikes/music-analysis-alternatives/`, outside the Cargo workspace like the existing spikes). It must not touch production builds.

1. Decode once with ffmpeg to mono 44.1 kHz float32 (as in the key and BPM spike), plus a stereo 44.1 kHz copy for separators. Cache decoded audio in the scratchpad.
2. One adapter per candidate with a common function: audio path in, JSON out (beats, downbeats, tempo, key, boundaries, activity ranges, wall time).
3. Write per-track JSONL, then a scorer that emits CSV per metric and per genre folder.
4. Run with `python3 -I` for any script that reads untrusted data.
5. Apple baseline: reuse `music-understanding-raw.swift` and `characterize.py`.

### What to convert to Core ML, and how hard

| Model | Expected difficulty | Blockers to check |
|---|---|---|
| keysh or MusicalKeyCNN | Easy | Plain CNN. Rebuild in PyTorch from ONNX weights like lossprint. CQT front end stays outside the model (port to Rust). Fixed 30 s excerpt shape |
| Beat This! small and final | Medium | Rotary embeddings and attention alternating over frequency and time, dynamic length. Use fixed chunk sizes. Mel front end is separate (the Rust crate already computes it). Not found on Hugging Face as Core ML |
| All-In-One | Hard | Neighborhood attention (NATTEN) has no Core ML op; would need a manual banded-attention rewrite. Needs a separation model in front |
| HTDemucs | Hard but done by others | Complex STFT, `nn.MultiheadAttention` tracing, overlap-add scatter. Existing `.mlpackage` conversions to benchmark first, instead of converting from scratch |
| Open-Unmix `umxhq` | Medium | BiLSTM and STFT. Stateless fixed chunks |
| Small activity model | Easy by construction | Design with Core ML in mind (fixed input, no complex ops) |

Convert with `coremltools` to fp16 ML Programs. Compare against the reference runtime on at least 50 tracks (max and mean output difference, decisions flipped), exactly as the lossprint spike did. Test both fixed and enumerated shapes and record which units Core ML actually uses.

### Speed, memory, energy on Apple Silicon

- Speed: wall time per track divided by track duration (x realtime), median and p90 over at least 50 tracks, run one track at a time with nothing else running (the earlier spike's timings were inflated by a load average of 19 to 35). Report cold and warm model-load time separately.
- Peak RSS: `/usr/bin/time -l` (maximum resident set size and peak memory footprint) per process, or `resource.getrusage` in the harness.
- Energy: `sudo powermetrics --samplers cpu_power,gpu_power,ane_power -i 1000` during a 5-minute loop per candidate; integrate mW over the run to get joules per track. Needs the maintainer to run it with sudo; verify the sampler names on macOS 27 first.
- Compute unit split: run each Core ML model with `cpuOnly`, `cpuAndGPU`, `cpuAndNeuralEngine`, and `all`, and record each.
- CPU-only timings for Linux and Windows estimates: run every ONNX candidate under `onnxruntime` CPU with a fixed thread count (1, 4, 8) and in `rten` or `tract`. State the clock and core count of the M-series machine and scale conservatively. Treat cross-platform numbers as estimates; real Linux and Windows runs are needed to confirm, ideally on the Portability workflow runners.

### Order of work

1. Baseline: Apple versus Beat This! versus libkeyfinder on GiantSteps tempo, GiantSteps key, and the local drum and bass folder.
2. Key: keysh and keynet against libkeyfinder, then decide whether to train a clean-data model.
3. Structure: All-In-One (harmonix and the Raveform checkpoint if its license allows) versus the DSP route versus Apple, on Raveform and Harmonix fold models.
4. Activity: Open-Unmix, Demucs, and Apple's curves on a 50-track subset, then decide whether to train a small model.
5. Core ML conversions for whichever candidates survive.

## Open questions for the maintainer

- Is a retrained key or activity model on licensed data acceptable work, or should the cross-platform build simply omit structure and activity?
- **May Apple's outputs be used as training labels for a model Overtone ships? (decided):** No. Overtone will not distill Apple Music Understanding outputs into shipped models, to avoid violating Apple's terms of service.
- Can Raveform audio be acquired for local evaluation only?
- What license do the Raveform weights in the `taejunkim/allinone` Hugging Face repo carry? The card says MIT but the Raveform page links no weights.

## Sources

- [Beat This! repository](https://github.com/CPJKU/beat_this) and [paper](https://arxiv.org/abs/2407.21658)
- [beat-this-rs](https://github.com/danigb/beat-this-rs)
- [madmom LICENSE](https://github.com/CPJKU/madmom/blob/main/LICENSE)
- [BeatNet](https://github.com/mjhydri/BeatNet)
- [All-In-One](https://github.com/mir-aidj/all-in-one), [weights](https://huggingface.co/taejunkim/allinone), [paper](https://arxiv.org/abs/2307.16425)
- [Raveform](https://transactions.ismir.net/articles/10.5334/tismir.288) and [project page](https://mir-aidj.github.io/raveform/)
- [SongFormer](https://github.com/ASLP-lab/SongFormer), [MuQ](https://github.com/tencent-ailab/MuQ), [MusicFM](https://github.com/minzwon/musicfm), [MERT](https://huggingface.co/m-a-p/MERT-v1-330M)
- [Essentia models](https://essentia.upf.edu/models.html), [Essentia](https://github.com/MTG/essentia)
- [keysh](https://huggingface.co/dmckean44/keysh), [MusicalKeyCNN](https://github.com/a1ex90/MusicalKeyCNN), [OpenKeyScan](https://github.com/rekordcloud/openkeyscan-analyzer), [KeyMyna](https://github.com/echo-cipher/keymyna)
- [Demucs](https://github.com/adefossez/demucs), [demucs.cpp](https://github.com/sevagh/demucs.cpp), [HTDemucs Core ML](https://huggingface.co/dexxdean/htdemucs-coreml), [CoreML-Models](https://github.com/john-rocky/CoreML-Models)
- [Open-Unmix](https://github.com/sigsep/open-unmix-pytorch), [Spleeter](https://github.com/deezer/spleeter), [BS-RoFormer](https://arxiv.org/abs/2309.02612), [Basic Pitch](https://github.com/spotify/basic-pitch)
- [GiantSteps tempo](https://github.com/GiantSteps/giantsteps-tempo-dataset), [GiantSteps key](https://github.com/GiantSteps/giantsteps-key-dataset), [Harmonix Set](https://github.com/urinieto/harmonixset)
