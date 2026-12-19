# Key and BPM from tags and DJ app libraries

Overtone shows a key and BPM for every track that any of these sources has analyzed: the file's standard tags, other data in the file, and the Serato, Traktor, and Rekordbox libraries. The user guide is [Key and BPM](../../docs/key-bpm.md).

## Sources and priority

`KeyBpm::resolve` in `crates/model/src/key_bpm.rs` collects one reading per source and picks the first with a value, in this order:

| Source | Where | BPM | Key |
|---|---|---|---|
| File | Standard tags, then `TXXX` frames named `BPM`, `INITIALKEY`, `INITIAL_KEY`, or `KEY`, and Vorbis `INITIAL_KEY` | `TBPM`, Vorbis `BPM`/`TEMPO`, MP4 `tmpo` or freeform `BPM` | `TKEY`, Vorbis `INITIALKEY`/`KEY`, MP4 freeform `initialkey` |
| Mixed In Key | `GEOB` frame described `Key`, Vorbis `KEY` | none | base64 JSON `{"key":"3A",...}` |
| Serato | `GEOB` `Serato Autotags`, then Serato 4 `master.sqlite` or `database V2` | Autotags: `01 01`, then NUL-terminated text; `asset.bpm`; `tbpm` | `asset.key`; `tkey` |
| Traktor | `collection.nml` | `TEMPO/@BPM` | `INFO/@KEY` when it parses, else `MUSICAL_KEY/@VALUE` |
| Rekordbox | `master.db` | `djmdContent.BPM / 100` | `djmdKey.ScaleName` via `KeyID` |

- The file comes first because it travels with the track and is what the scan already reads. On the testing ground, standard tags give a BPM and key for 1,073 of 1,151 files.
- For the key, a reading Overtone can parse wins over one it can't, whatever the order, so a comment-style key in `TKEY` doesn't hide a real key elsewhere.
- Every reading is kept in `KeyBpm::readings`. `bpm_disagrees` is set when another reading is more than 1 BPM away (MP4 `tmpo` truncates 101.99 to 101), and `key_disagrees` when another reading parses to a different key. On the testing ground, 19 of 1,151 tracks disagree, almost all Mixed In Key against Serato, plus half-time BPMs.

## Key parsing

`MusicalKey` in `crates/model/src/key.rs` reads Camelot (`8A`, `08A`), Open Key (`1m`, `12d`), and musical names (`Am`, `A minor`, `E m`, `Bbmaj`, `C♯m`) into a pitch class and mode, and formats Camelot, Open Key, and Serato-style names. Text it can't read is kept and shown as written. Every key spelling found in the testing ground's tags and in Serato 4's `key` column parses, apart from comment text such as `5A - Energy 6`.

## Storage

- Values found in the file outside the standard tags go in `EmbeddedKeyBpm`, stored in `tracks.embedded_*` (migration `0010_key_bpm.sql`). `TrackTags` keeps holding the standard tags only, so tag writes and their read-back verification are unchanged. Reader version 3 makes the next scan reread every file.
- DJ app readings go in `dj_key_bpm`, one row per track and app. An import replaces one app's rows. An app whose library isn't found or fails to read keeps its old rows, so an unplugged drive loses nothing.
- `Track::key_bpm` is resolved when tracks load. The desktop table, sorting, and inspector, and the CLI's `ls` and `show`, use it. The Rekordbox XML export, Comment writes, and `meta` fields still use the file's tags.

## Reading DJ app libraries safely

Everything is read-only, and none of it needs the app closed.

- Serato 4's `master.sqlite` and Rekordbox's `master.db` are copied with their `-wal` into a temporary folder (`rekordbox_db::working_copy`) and opened there, because SQLite can create `-wal` and `-shm` files beside any database it opens. A copy taken while the app runs is at worst slightly behind it.
- `database V2` reuses the `.crate` TLV codec. `collection.nml` is read with quick-xml after the existing `scan` finds the startup volume, and paths come from `path_from_key`.
- Matching is by NFC-normalized absolute path against every library track.

Serato 4 is preferred over `database V2` when `master.sqlite` exists, because `database V2` is a legacy mirror there. On the testing ground both list the same 6,670 local tracks, all but one with a BPM and key.

## Unverified

These are in the [manual verification checklist](../manual-verification.md#key-and-bpm):

- The `location.path` Serato 4 stores for an external drive. Overtone joins it with `portable_id`, which assumes it holds `/Volumes/<Drive>`. Only boot-volume and streaming locations exist on the testing ground.
- Traktor's `MUSICAL_KEY` mapping (0 to 11 major from C, 12 to 23 minor from C), from the format survey. There is no Traktor install here.
- Whether `INFO/@KEY` in Traktor follows the display notation setting.

## Analyzing key and BPM ourselves

Decision: analyze key with a Rust port of libkeyfinder, and BPM from the Beat This! beats Overtone already computes, with a better tempo estimate than the one in `beats.rs` today. Don't adopt stratum-dsp or aubio. Analyzed values are a new, lowest-priority source and never overwrite a value from the file, the DJ, or a DJ app.

The spike lives in [`engineering/spikes/key-bpm/`](../spikes/key-bpm/run.sh), outside the Cargo workspace. `run.sh` rebuilds it and reruns every measurement below.

### Method

- Every candidate gets the same input: ffmpeg decodes each file to mono 32-bit float at 44.1 kHz. The C and C++ baselines run through a small C ABI shim (`shim/shim.cpp`) linked into a throwaway binary.
- Candidates:
  - **stratum-dsp** 1.1.0 (Rust, MIT OR Apache-2.0): `analyze_audio` with the default config.
  - **libkeyfinder** 2.2.8 (C++, GPL-3.0-or-later, from Homebrew): `keyOfAudio` on the whole track.
  - **qm-dsp** at `e34a3cc` (C++, GPL-2.0-or-later): `GetKeyMode` with Mixxx's settings, taking the key that covers the most frames, and `TempoTrackV2` with Mixxx's complex spectral difference detection function.
  - **aubio** 0.4.9 (C, GPL-3.0-or-later): the `default` tempo tracker, window 1024, hop 512.
  - **Beat This!** small (`beat-this` 1.1.0 on rten, the models Overtone already caches).
- BPM from beat times is computed two ways: 60 / median interval (what `estimate_bpm` in `crates/audio/src/analysis/beats.rs` does) and 60 / mean of the intervals within 10% of the median ("trimmed mean").
- Reference: Serato 4's `master.sqlite` (from a `cp -c` copy), matched by path suffix. It has a key for 1,032 of the 1,151 testing-ground tracks and a BPM for 1,031. The plan was to treat agreement between Serato and Rekordbox as stronger ground truth, but the Rekordbox `master.db` copy holds 96 tracks, none of them on the testing ground or in Serato's library, so Serato is the only reference. The files' own `TKEY` and `TBPM` tags aren't independent either: they match Serato on 1,028 of 1,031 keys and 959 of 962 BPMs, because Serato writes them. Serato's values are estimates too: among the misses are drum and bass tracks Serato calls 120 or 130 BPM that every candidate puts between 171 and 175.
- Key classes against Serato: exact; fifth (same mode, one step round the Camelot wheel); relative (same Camelot number, other letter); parallel (same tonic, other mode); other. Camelot-adjacent is exact, fifth, or relative: the keys a DJ can mix into. The MIREX score weights exact, fifth, relative, and parallel 1, 0.5, 0.3, and 0.2.
- BPM classes: within 0.5 BPM; octave error (within 1 BPM of double or half); x3/2 or x2/3; other.
- The fast candidates (libkeyfinder, qm-dsp, aubio) ran on all 1,151 tracks. Every candidate ran on an evenly spaced 300-track subset, 264 of them with a Serato value (157 drum and bass, 53 garage, 54 house).

### Key accuracy against Serato

| Candidate | Tracks | Exact | Fifth | Relative | Parallel | Other | Camelot-adjacent | MIREX |
|---|---|---|---|---|---|---|---|---|
| libkeyfinder (all tracks) | 1,031 | 66.9% | 15.7% | 2.7% | 1.9% | 12.7% | 85.4% | 76.0 |
| qm-dsp (all tracks) | 1,031 | 45.8% | 16.3% | 11.8% | 4.8% | 21.2% | 73.9% | 58.4 |
| libkeyfinder (subset) | 264 | 68.6% | 20.1% | 1.5% | 1.5% | 8.3% | 90.2% | 79.4 |
| qm-dsp (subset) | 264 | 48.1% | 17.4% | 12.1% | 5.3% | 17.0% | 77.7% | 61.5 |
| stratum-dsp (subset) | 264 | 32.6% | 23.9% | 6.8% | 15.5% | 21.2% | 63.3% | 49.7 |

- libkeyfinder leads in every folder. Exact matches across all tracks: drum and bass 70.4%, garage 55.6%, house 67.2%.
- stratum-dsp's 32.6% is far below the 72.1% its README claims. Its errors spread across fifths and parallel keys.
- The candidates agree with each other less than with Serato (libkeyfinder and qm-dsp 49.3%, stratum-dsp and libkeyfinder 41.0%).
- stratum-dsp's `numerical()` notation isn't Camelot (it calls C major `1A`), so only its pitch class and mode would be usable.

### BPM accuracy against Serato

On the 264-track subset:

| Candidate | Within 0.5 | Within 1 | Octave error | x3/2 or x2/3 | Other or none | Within 0.5 or octave |
|---|---|---|---|---|---|---|
| Beat This! (trimmed mean interval) | 80.3% | 86.7% | 3.8% | 0.0% | 9.5% | 84.1% |
| Beat This! (median interval, as in `beats.rs`) | 11.0% | 22.3% | 1.5% | 0.0% | 76.1% | 12.5% |
| qm-dsp (trimmed mean interval) | 53.8% | 58.7% | 29.9% | 6.1% | 5.3% | 83.7% |
| stratum-dsp | 40.5% | 40.5% | 50.0% | 2.7% | 6.8% | 90.5% |
| aubio (trimmed mean interval) | 23.5% | 40.9% | 12.1% | 14.0% | 33.0% | 35.6% |

On all 1,031 tracks, qm-dsp is within 0.5 BPM on 58.5% and aubio on 33.0%.

- Drum and bass decides the ranking. stratum-dsp reports half tempo for almost every drum and bass track (8.3% within 0.5 BPM, 91.1% allowing octave errors), and so does qm-dsp (28.7% and 79.0%). Beat This! gets 73.9% of drum and bass right with no octave folding. On house, Beat This! and stratum-dsp both reach 92.6%.
- Most of Beat This!'s remaining misses are 0.5 to 1.5 BPM off (172.9 against 172, 135.9 against 135). A least-squares fit of beat time against beat index over the steady part of the track should close much of that gap. Not measured yet.
- **Bug found:** `estimate_bpm` in `crates/audio/src/analysis/beats.rs` takes 60 / median interval. Beat This! places beats on a 20 ms frame grid, so the median interval is a whole number of frames and the BPM snaps to a coarse grid: 128 BPM comes out as 125.0 or 130.4. It is within 0.5 BPM of Serato on 11% of tracks, and the visualizer shows it (`VisualizerView.tsx`). Switching to the trimmed mean is a small fix this spike didn't make, because another branch is editing `crates/audio/src/analysis/`.

### Speed

Per track on the M3 (8 cores, median track length 4 minutes). Another agent's build kept the load average between 19 and 35 during the runs, so treat these as upper bounds and compare ratios rather than absolute times. The first column is the median from the 300-track run (5 tracks at a time), the second from 20 tracks run one at a time under the same load.

| Step | Median ms, parallel run | Median ms, sequential run |
|---|---|---|
| Decode (ffmpeg to mono 44.1 kHz) | 445 | 3,277 |
| libkeyfinder | 539 | 771 |
| qm-dsp key | 155 | 193 |
| qm-dsp tempo | 1,023 | 1,496 |
| aubio tempo | 285 | 372 |
| stratum-dsp (key and BPM together) | 8,799 | 13,298 |
| Beat This! small (rten) | 16,166 | 19,438 |

stratum-dsp's README claims 150 to 350 ms per track; here it takes 9 to 13 seconds. Beat This! is the costliest step, but Overtone already runs it for the visualizer and caches the result, so a BPM derived from it adds nothing once a track's beat grid exists. A library-wide pass costs about four tracks per minute per core.

### stratum-dsp 2.2.0, rerun on 2026-12-18

stratum-dsp had moved from 1.1.0 to 2.2.0 (new key templates, a new beat tracker, and a half-tempo correction for drum and bass). The same harness, tracks, and Serato reference gave these results on the 264-track subset (Beat This! left out, `SKIP_BEAT=1`). Method, speed ratios, and the changelog summary are in [crate evaluations](../spikes/crate-evaluations/README.md#stratum-dsp-220).

| | stratum-dsp 1.1.0 | stratum-dsp 2.2.0 | libkeyfinder |
|---|---|---|---|
| Key exact | 32.6% | 58.0% | 68.6% |
| Key Camelot-adjacent | 63.3% | 81.8% | 90.2% |
| Key MIREX | 49.7 | 69.4 | 79.4 |
| BPM within 0.5 | 40.5% | 77.7% | Beat This! 80.3% |
| BPM octave error | 50.0% | 13.3% | Beat This! 3.8% |

The key decision stands. libkeyfinder (now ported) still leads in every folder (house 79.6% against 64.8%, garage 56.6% against 43.4%), and stratum-dsp took 8 to 9 times as long in the same run (17 times at 1.1.0), and 6 times as long on a quiet machine (1.7 s against 0.27 s a track). For BPM, 2.2.0 is no longer a failure, and it is the one result that could change a plan: the [BPM follow-up](#follow-ups) says a library-wide BPM needs Beat This! in the audit at about 16 s per track. stratum-dsp 2.x gives 77.7% within 0.5 BPM, with drum and bass at the right octave 69.4% of the time, for a few seconds a track. Adopt it later, as the audit-time BPM estimator for tracks with no beat grid, only if that cost blocks the BPM backfill.

### Recommendation

- **Key: port libkeyfinder to Rust in `crates/audio/src/analysis/key.rs`.** It is the most accurate candidate by a wide margin and fast. The library is small (spectrum analysis, chromagram, tone profiles, and a classifier), and its only dependency, FFTW, maps onto the `realfft` Overtone already uses. A port avoids a C++ toolchain, a bundled FFTW dylib, and the `unsafe_code = "forbid"` exception an FFI would need (`libkeyfinder-sys` exists, but it has 4 stars and one release). Check the port against the C++ library on the testing ground through this spike's shim, and require identical keys on at least 99% of tracks.
- **BPM: derive it from the Beat This! beats.** Use a robust fit instead of the median interval, keep the raw tempo, and never fold octaves silently. Offer half and double as alternatives, because drum and bass at 87 or 174 is the DJ's choice. qm-dsp's tempo tracker is a reasonable fallback when the Beat This! models aren't downloaded (1 to 1.5 seconds per track, 83.7% allowing octave errors) and could be ported later. Never report the 124 BPM placeholder grid from `dsp_fallback_beats` as a BPM.
- **Don't adopt stratum-dsp.** Its key accuracy is half of libkeyfinder's, it halves drum and bass tempos, and it takes about 16 times as long as libkeyfinder. Revisit only if a later release fixes the key detector. It did not: 2.2.0 reaches 58.0% exact (see the rerun above), 10.6 points behind.
- **Don't use aubio** for tempo: 23.5% within 0.5 BPM.

### Licensing

- A Rust port of libkeyfinder (GPL-3.0-or-later) can be distributed under Overtone's GPL-3.0-only. Keep its copyright notices in the ported files and credit it in the third-party notices. That code can't later be relicensed more permissively.
- qm-dsp is GPL-2.0-or-later, so a port of its tempo tracker is also fine.
- The Beat This! code and small model weights are MIT and already in use.
- stratum-dsp (MIT OR Apache-2.0) would have been fine. It is rejected on quality, not license.
- The spike links FFTW (GPL-2.0-or-later) through Homebrew's libkeyfinder. Nothing it builds ships.

### Integration and provenance

As planned before the port; what shipped is in [Key analysis: the LibKeyFinder port](#key-analysis-the-libkeyfinder-port) below.

- Add `KeyBpmSource::Analysis` (shown as "Overtone analysis"), ranked after every other source in `KeyBpm::resolve`, so an analyzed value only fills in a track that no tag, Mixed In Key, Serato, Traktor, or Rekordbox reading covers. On the testing ground that is about 80 files.
- Store analyzed values in their own table, one row per track, with the algorithm and its version, so a better analyzer can rerun only stale rows. They never go into `tracks.embedded_*` or `dj_key_bpm`.
- Never write an analyzed value to a file tag or a DJ app's library automatically. Writing one is an explicit action by the DJ, through the existing tag-writing path.
- Use analyzed values for the existing disagreement flags: an analyzed key that isn't Camelot-adjacent to the resolved one, or an analyzed BPM that differs by more than an octave error, is worth showing for review. It never replaces the DJ's value. (Deferred; see below.)
- Run analysis in the background with `rayon`, sharing the decode with the beat-grid analysis so each file is decoded once.

## Key analysis: the LibKeyFinder port

`crates/audio/src/analysis/key/` ports LibKeyFinder 2.2.8 (commit `941e517`) file for file: `lowpass.rs` (the FIR low-pass filter and decimation from `lowpassfilter.cpp` and `KeyFinder::preprocess`), `chroma.rs` (`chromatransform.cpp`, `spectrumanalyser.cpp`, `chromagram.cpp`), `classifier.rs` (`keyclassifier.cpp`, `toneprofiles.cpp`), `window.rs`, and `constants.rs`. Each file keeps upstream's copyright line and GPL-3.0-or-later notice, and [THIRD-PARTY-NOTICES.md](../../THIRD-PARTY-NOTICES.md) credits it.

- **realfft instead of FFTW** for the 16,384-point forward transform and the 2,048-point inverse transform that designs the filter. Upstream's filter design writes a mirrored spectrum that is off by one bin, but a complex-to-real transform reads only the first half, so the port passes exactly the values FFTW reads.
- **Streaming.** `KeyAnalyzer` takes blocks as the analysis pass decodes them and gives the same key as upstream's `keyOfAudio` on the whole track, not its progressive API (which clears the filter's delay line at every block, so it depends on block size). The filter computes only the samples the decimation keeps, holds each output back until it knows whether the track end (where upstream trims to a multiple of the decimation factor and zero-pads) is within reach, and runs four outputs side by side for speed, each summed in upstream's order. A unit test checks the streaming output equals filtering the whole buffer, bit for bit, at block sizes from 1 to the whole signal.
- **Floating point.** Clang contracts upstream's `sum += a * b` loops into fused multiply-adds on Apple Silicon (`otool -tv` on Homebrew's `libkeyfinder.dylib`: the filter, chroma kernel, cosine similarity, and window functions). The port uses `f64::mul_add` in the same places, and plain multiplies and adds elsewhere (the FFT magnitude, the profile norms).
- Integer arithmetic is kept where upstream has it: the decimated rate is `sample_rate / factor` in integers (48 kHz gives 4,363 Hz), and the factor divides `sample_rate / 2` in integers. Rates below about 4.35 kHz have no factor and give no key instead of upstream's division by zero.
- No `unsafe`.

### Agreement with the C++ library

`engineering/spikes/key-bpm/port-check/` decodes each file once with Overtone's decoder, mixes to mono with the analysis pass's arithmetic, and feeds the same `f32` samples to the port (in decoded blocks) and to Homebrew's LibKeyFinder 2.2.8 (`keyOfAudio` on the whole track). Build it with `cargo build --release --manifest-path engineering/spikes/key-bpm/port-check/Cargo.toml`, run `keyport-verify run local/music 4 > results.jsonl`, and score it with `python3 -I engineering/spikes/key-bpm/port-check/score.py results.jsonl`.

- **Identical keys on 1,151 of 1,151 testing-ground tracks (100%)**, 1,113 at 44.1 kHz and 38 at 48 kHz, every file decoded. There were no mismatches to explain.
- The averaged 72-band chroma vectors agree to a median relative difference of 4.1e-16 per band (largest 1.5e-14), a few units in the last place. The closest call on the testing ground, a track whose best and second-best keys score 1.0e-5 apart, is still about ten orders of magnitude clear of that.
- The unit test `chroma_matches_the_cpp_library` pins nine bands of the C++ chroma for upstream's own A minor triad test signal to 1e-12.

### Speed of the port

Measured in the same run, 4 tracks at a time, on the M3 while other agents' builds kept the load average between 18 and 72, so treat absolute times as upper bounds.

| Step, per track (median 4 minutes) | Median ms | Mean ms | 90th percentile ms |
|---|---|---|---|
| Decode (Symphonia, mono mix) | 446 | 561 | 1,083 |
| Rust port | 151 | 183 | 335 |
| C++ LibKeyFinder (`keyOfAudio`) | 804 | 980 | 1,943 |

The port takes 38 ms per minute of audio and a fifth of the C++ library's time (median ratio 0.20). Most of the difference is upstream filtering every sample through `std::deque` iterators before it throws nine in ten away.

### Where it runs

Key analysis runs inside the audit's analysis pass (`AnalysisOptions::key`, `analyze_source` in `crates/audio/src/analysis/mod.rs`), on the same mono blocks the Welch spectrum and the frame grid capture read, so no file is decoded twice. It only appends one `push` per block and one field to `Analysis`, independent of the frame grid search. The spectrogram re-render (`analyze_one`, `overtone-cli spectrogram`) leaves it off.

A separate `key-bpm --analyze` step was the alternative. It would need its own decode (about three times the cost of the key analysis itself), and an audit already visits every track, so the audit is the cheaper home. Backfill stays in the audit: `audit::pending_ids`, used by `audit_pending`, `overtone-cli audit`, and the app's **Audit**, selects tracks needing a quality report plus tracks whose key analysis is missing, from an older version, or from audio that has since changed. On an existing library the first audit after this change therefore analyzes every track once more.

### Storage and provenance

- `analyzed_key_bpm` (migration `0011_analyzed_key_bpm.sql`) holds one row per track: the key as `MusicalKey::name` spells it, `key_algorithm` (`libkeyfinder`), `key_version` (`KEY_ALGORITHM_VERSION`, 1), the `audio_hash` the key was computed from, and the time, with matching `bpm_*` columns for a later BPM analyzer. A NULL key with an algorithm set means analyzed and nothing found (silence, or a file that couldn't be decoded), so it isn't retried until the version or audio changes.
- `Library::track` and `Library::tracks` add the row as a `KeyBpmSource::Analysis` reading. `KeyBpm::from_readings` ranks it last, and for the key it loses even to tag text Overtone can't parse, so the analysis only fills tracks with no tag, Mixed In Key, or DJ app value.
- Nothing writes analyzed values to tags, `tracks.embedded_*`, `dj_key_bpm`, or any DJ app.
- **Disagreement flags: not raised by the analysis yet.** The readings show it, but `key_disagrees` and `bpm_disagrees` ignore `Analysis` readings. Raising the key flag when the analyzed key isn't Camelot-adjacent (`MusicalKey::is_camelot_adjacent`, already implemented) would add about 150 flags on the testing ground, against 19 today, given LibKeyFinder's 85% Camelot-adjacent agreement with Serato. Decided December 2, 2026: leave it off. LibKeyFinder matches Serato exactly on only about two thirds of tracks, so most of those flags would point at the analyzer's error rather than a wrong tag, and a flag that is mostly noise trains the DJ to ignore it. Revisit if the listening checks in the [manual verification checklist](../manual-verification.md#key-and-bpm) find wrong tag or DJ-app keys that the analysis would have caught; flagging only when the top key wins by a wide margin is the middle ground to measure first.

### Follow-ups

- **BPM.** Not wired. The table and `Library::save_analyzed_bpms` are ready. The cheap path is the app's `analyze_track_beats` saving the Beat This! trimmed-mean tempo (`estimate_bpm`) when it computes or loads a model result, as algorithm `beat-this`; but that only covers tracks opened in the visualizer, and a library-wide BPM needs Beat This! in the audit, at about 16 s per track. Decide the octave rule for the disagreement flag at the same time.
- Whether the analyzed key should raise the disagreement flag (above).
- A key confidence (the margin between the best and second-best score, `key_scores`) could be stored to sort the least certain keys first for review.
