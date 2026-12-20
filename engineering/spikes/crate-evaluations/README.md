# Crate evaluations: divan, proptest, notify, stratum-dsp

Measured 2026-12-18 on an M3 (aarch64-apple-darwin, Rust 1.100.1). The question: which candidate crates are worth adopting, and which should be rejected? Every number below comes from the code in this folder, which is outside the Cargo workspace and never shipped.

**Machine load matters.** Other sessions were building on the same Mac during the December 18 runs, with a load average of 85 to 245 on 8 cores. The benchmarks were run again one at a time on a quiet machine on December 19, and [that rerun](#quiet-machine-rerun) changed the divan verdict. The verdicts below include it. The sections after the rerun record the loaded runs.

## Verdicts

| Candidate | Verdict | One line |
| --- | --- | --- |
| divan 0.1.21 | Reject | On a quiet machine its advantage is compile time alone (3.7 s against 9.5 s). Its last release was April 2025. |
| criterion 0.8.2 | Adopt, dev-only | Stable when benches are run by hand on a quiet machine, and it can compare against saved baselines. Don't trust it on a loaded one. |
| proptest 1.12.0 | Adopt | Found no bug in the splicer, the walkers, or the Serato codec, which is a result in itself. Shrinking is excellent. Properties run in about 9 s for 768 cases, or 3 minutes for 16,000. |
| notify 9.0.0 | Adopt later, as a hint only | Latency is 2 to 25 ms and no path was lost in a 5,000-file storm, but events are coalesced and unreliable as facts. Use them to wake the existing scan, never to decide what changed. |
| notify-debouncer-full 0.8.0 | Reject | Not needed: a scan decides by path and file state. It lost paths only under heavy load. |
| stratum-dsp 2.2.0 | Reject for key; adopt later for a cheap library-wide BPM | Key 58.0% exact against libkeyfinder's 68.6%. BPM 77.7% within 0.5, up from 40.5% at 1.1.0. See [stratum-dsp](#stratum-dsp-220). |

## Quiet-machine rerun

December 19, 2026, the same Mac and code, each measurement run alone (load average about 2 to 12, mostly from the previous step).

### divan against criterion

| Benchmark | divan median, 5 runs | criterion estimate, 5 runs |
| --- | --- | --- |
| `audio_hash_wav_60s` | 5.32 to 5.35 ms | 5.32 to 5.43 ms |
| `analyze_flac_30s` | 53.8 to 54.3 ms | 53.7 to 54.7 ms |
| `read_metadata_flac` | 23.1 to 25.3 µs | 22.9 to 23.5 µs |
| `serato_crate_parse/2000` | 59.9 to 64.7 µs | 96.7 to 100.2 µs |

The two agree within a few percent except on the parse. That gap is most likely the harnesses timing different things: divan drops the returned value outside the timed region, and criterion's `iter` drops it inside. A clean build of a trivial bench took 3.7 s (16 s CPU, 19 crates) for divan and 9.5 s (49 s CPU, 45 crates) for criterion.

Adopt criterion. Benches are run by hand on a quiet Apple Silicon machine, where noise no longer separates the two. criterion's saved baselines answer "did this get slower?", and 6 s of compile time in a dev-dependency is a small price.

### The rest

- **proptest:** all properties passed. The run took 9.5 s, 8.2 s of it in the tag suite.
- **notify:** latency median 12.1 ms, max 12.3 ms. No path was lost in 6 raw storm runs. The debouncer also delivered every path in all 6 runs, so the earlier losses came with heavy load.
- **stratum-dsp 2.2.0:** median 1,730 ms per track (median length 235 s) run sequentially, against 271 ms for libkeyfinder, which does the key only. That is 6 times as long, not 8 to 9, and 2.5 times the crate's claim of about 0.7 s. Accuracy is deterministic and was not re-measured on the full subset. Beat This! was not timed, so the BPM backfill saving is still an estimate from its earlier loaded figure.

## divan against criterion

Four benchmarks, written once for each harness: `benches/divan_bench.rs` and `benches/criterion_bench.rs`.

- `audio_hash_wav_60s`: `overtone_audio::hash::audio_hash` over a 60 s 44.1 kHz stereo 16-bit WAV (10.6 MB).
- `analyze_flac_30s`: `analyze` (decode, Welch spectrum, verdict) over a 30 s FLAC with loudness skipped. The spectrum code is crate-private, so this is the public path that runs it.
- `read_metadata_flac`: the scanner's per-file tag read.
- `serato_crate_parse`: `CrateFile::parse` of a 100-track and a 2,000-track crate.

Run them with `cargo bench` in this folder.

### Ergonomics

- divan: `#[divan::bench]` on a plain function, `args = [...]` for parameters, `Bencher` for setup that stays out of the timing, `sample_count` per bench. A bench is a function; filters work like `cargo test`. The output is a tree with fastest, slowest, median, mean, samples, and iterations.
- criterion: `criterion_group!` and `criterion_main!`, closures, `benchmark_group` for parameters and sample size. More ceremony, but familiar and widely documented.
- Both work with `harness = false` and `cargo bench --no-run` builds them for a CI smoke check.
- Neither gates a CI run on a regression. criterion can save and compare baselines (`--save-baseline`, `--baseline`, plus `critcmp`), which divan can't. Shared CI runners measure at best 20% noise anyway, so the plan is to run benches by hand on the Apple Silicon machine, as `examples/hash_bench.rs` does today, and record them in `engineering/decisions/`.
- divan can count allocations (`divan::AllocProfiler`), which criterion can't. The workspace forbids `unsafe` in its own crates; divan's allocator wrapper lives in divan.

### Compile cost

A throwaway crate with one trivial bench, built clean in release (`cargo bench --no-run`), CPU time under the same load:

| Harness | Crates compiled | User CPU |
| --- | --- | --- |
| divan 0.1.21 | 19 | 40 s |
| criterion 0.8.2 (`default-features = false`, `cargo_bench_support`) | 45 | 103 s |

Dev-dependency only: neither reaches a shipped binary.

### Run-to-run noise

Each harness ran the four benchmarks five times in a row (divan under load 85 to 100, criterion at 100 to 245, so those runs aren't comparable), then six interleaved pairs of divan and criterion on `audio_hash_wav_60s` and the 2,000-track parse, so both saw the same machine state. The unloaded cost of the hash is about 9 ms (10.6 MB at 1.2 GB/s from the page cache).

| Statistic | `audio_hash_wav_60s` over 6 interleaved runs | `serato_crate_parse/2000` over 6 interleaved runs |
| --- | --- | --- |
| divan fastest | 8.91 to 9.13 ms | 90.8 to 104.4 µs |
| divan median | 11.2 to 13.0 ms | 110 to 144 µs |
| criterion estimate (point estimate, with 95% interval) | 35.5 to 74.9 ms (intervals as wide as 24 to 93 ms) | 1.21 to 2.45 ms |

- divan's minimum is stable to 2.5% under a load average of 200, and its median stays within 45% of it. That is the right statistic for a noisy machine: contention only adds time.
- criterion reports a mean-based estimate, which contention inflates by 4 to 8 times on the hash and 13 to 25 times on the parse here, and its interval widened to match. It warned that it could not finish 100 samples in the target time.
- On a quiet machine both would agree. The finding is about which harness gives a usable number on a runner you don't control.

### Verdict

Superseded by the [quiet-machine rerun](#quiet-machine-rerun): adopt criterion. The loaded runs had favored divan, because contention inflates criterion's mean-based estimate.

## proptest on the tag writer and the Serato codec

`tests/proptest_tags.rs` and `tests/proptest_serato.rs`, through the public API only.

### Properties

- MP3, FLAC, WAV, and AIFF: generate a file with random structure, call `write_comment` with a random Comment (including `None`, whitespace, emoji, and newlines), then check that
  1. the write succeeds;
  2. `hash_payload` is unchanged;
  3. the Comment reads back as requested;
  4. every other ID3 frame, FLAC block (apart from padding and the Vorbis block), and WAV or AIFF chunk is byte-identical and in order;
  5. the bytes after the audio are untouched, and the form size still adds up.
- The generators cover ID3v2.3 and v2.4, tag-level unsynchronisation (v2.3), per-frame unsynchronisation with a data length indicator (v2.4), `FF` and `E0` byte runs in frame bodies, 0 to 3,000 bytes of padding, an existing target Comment or none, other `COMM` frames, an ID3v1 trailer, FLAC `APPLICATION`, `SEEKTABLE`, `PADDING`, and existing `VORBIS_COMMENT` blocks in any order, and WAV or AIFF files with unknown chunks of odd length (pad bytes), one or two ID3 chunks, and trailing bytes.
- Damaged files: flip 1 to 5 bytes in the first 600 bytes of a valid MP3, FLAC, or WAV. Whatever `inspect` and `write_comment` decide, nothing may panic, and a successful write must leave the payload hash alone.
- Serato: well-formed TLV streams (nested up to 3 levels, unknown tags) round trip to the same bytes; arbitrary bytes never panic, and when `CrateFile::parse` accepts them `to_bytes` returns them exactly; a single changed byte in a real-looking crate never panics; track paths of any Unicode text survive `set_track_paths`, `to_bytes`, `parse`, `track_paths`; `crate_filename` and `parse_crate_filename` round trip; `NewOrder` round trips.

### Results

- **No bug found.** At the default 256 cases (128 for the container tests), then at 4,000 cases per property for the tag tests and 20,000 for the Serato tests, every property held. The existing hand-written tests and the independent-walker verification already cover this ground. A clean result is evidence the splicer is sound for these layouts, not that proptest is weak.
- **The failures it did report were all in the generators**, which is where a first run spends its time, and each came with a minimal input: an empty `UFID` frame (the walker refuses empty frames by design), a `.crate` leaf with a container tag, and a test-side rule that misread a UTF-16 `COMM` frame. Shrinking cut each failing case to a minimal input: a tag with no frames, no padding, and the Comment `"🎧"`; an AIFF with one 2-byte chunk; a single empty frame. That is the strongest part of the crate.
- **One observation worth a look, not a bug:** an AIFF file with a malformed `COMT` chunk (the AIFF comments chunk, here 2 bytes of garbage) makes the writer refuse, because lofty then reads no Comment from the edited copy and the re-read check fails. The original stays untouched, so the safety net worked. It does mean such files are unwritable. The generator now avoids `COMT`.
- Every run was a release build, so debug-only overflow checks didn't run.
- Time: the tag suite takes 9 s in release for 768 cases (4 properties), 3 min 20 s for 16,000. Serato properties take 0.02 s for 1,500 cases and 8.6 s for 120,000. File-writing properties cost about 12 ms per case under load.
- Persisting failures: proptest writes `*.proptest-regressions` files beside the test; commit them so a failure stays a regression test. The spike doesn't, because it found none.

### Verdict

Adopt proptest as a dev-dependency for the byte-level code in `crates/audio/src/tags/`, the `.crate` codec, and the key parser in `overtone-model`. Don't make it a replacement for the real-file fixtures in `tests/fixtures/third_party`, which catch layouts the generators don't think of. For fuzzing at scale or on untrusted files, `cargo-fuzz` (libFuzzer) is the alternative: coverage-guided and far deeper per hour, but nightly-only and not part of `cargo test`. Use it later if the import check starts to matter for hostile input; the existing `import_check_fuzz.rs` replays fuzzer findings.

## notify and notify-debouncer-full

`src/bin/watch_spike.rs`, run in a fresh temporary folder on APFS (FSEvents). Run it with `cargo run --release --bin watch_spike`. License: notify is CC0-1.0 and `notify-debouncer-full` is MIT OR Apache-2.0, both compatible with GPL-3.0-only; the cargo-deny allow-list needs `CC0-1.0`. MSRV 1.91 and 1.91, under the pinned 1.100. notify 9 has 8 dependencies, `notify-debouncer-full` adds a few more.

### Measurements

| Scenario | Result |
| --- | --- |
| Latency, create a file and wait for the first event naming it (60 samples) | min 2.2 ms, median 12.6 ms, p95 20.7 ms, max 24.4 ms |
| Storm: 5,000 files in 50 folders, 4 KiB each, written in 0.9 to 2.9 s | 16,219 to 16,452 events (about 3.3 per file: create, data, metadata), last event 0.5 s after the last write, **0 of 5,000 paths missing** in 3 runs |
| `cp -c -R` of 2,000 files (200 KB each) into the watched folder | 2,127 events, all 2,000 paths seen, done 10 ms after `cp` finished |
| Rename a file in its folder | A create, rename, metadata, and data event for the old name, then a rename for the new one. No tracker id pairs them |
| Move into a subfolder, then delete it | Rename events on both paths; the delete arrives as a rename for the path followed by a remove |
| Remove a folder with a file in it | The file's create, metadata, data, and remove events, then the folder's |
| Atomic replace (temp file renamed over the original, as Overtone's tag writes do) | Rename events for both names, then create, metadata, and data on the original's name: indistinguishable from a fresh file |
| With `notify-debouncer-full` (500 ms), the same 5,000-file storm, 5 runs | Ran clean once (5,050 paths). In the other 4 runs, only 4,471 to 4,710 of 5,050 distinct paths arrived (3,978 in one), each with a rescan event (`EventKind::Other`) |
| Debouncer, one rename across folders | One stitched `RenameMode::Both` event with both names |
| Debouncer, 50 rapid writes to one file | One event |

### What this means for Overtone

- **Events describe where to look, not what happened.** FSEvents coalesces flags per path, so a path can show create, rename, modify, and remove at once, and the kind says little about the final state. An atomic replace looks like a new file. A consumer that reads kinds will get edge cases wrong; one that treats every event as "this path is dirty, stat it" is correct on all of them.
- **"Library paths are immutable" ([AGENTS.md](../../../AGENTS.md#audio-files-and-dj-database-safety)).** Overtone never renames or moves accepted files, so a rename or delete event for a library path means something outside Overtone changed it. That is what the scan already finds: a missing file is marked missing, a new path is a new track, and a moved file shows up as both. Watching adds no new case. The settle time (`ScanOptions::min_age`, 30 s on the server) still applies, because a file copied in is first seen mid-write.
- **The periodic rescan stays.** The debounced storm lost paths and reported a rescan request, and FSEvents has more ways to drop events (kernel and user drops, volume mounts, history gaps). The plan in [home server sync](../../plans/home-server-sync.md) already keeps the timer as the safety net; this spike confirms the timer must stay, and the watcher may only shorten the wait. Network mounts and Linux inotify limits (the plan's other two reasons) were not measured here.
- **Design that works:** a watcher thread sends the changed path's folder over a channel into the existing `scan_now` notification (`crates/server/src/runtime.rs`), coalescing for the settle time. Any error or rescan flag falls back to a full scan. The scan decides everything.
- **Is `notify-debouncer-full` needed? No.** Its 500 ms delay duplicates the scan's settle time, it lost paths in this run, and its rename stitching tells the scan nothing it can't learn from a walk. A 100-line coalescing loop over raw `notify` does the job. Whether the loss came from the debouncer or from FSEvents under a load of 200 is not established: the raw runs, in which the consumer drained the channel while the writer ran, lost nothing, but they ran at lower load.

### Verdict

Adopt later: notify 9 as a latency hint for the home server and the desktop app's folder watch, behind the existing scan and timer. Not worth building before the server's timer has shown to be too slow. Reject notify-debouncer-full.

## stratum-dsp 2.2.0

[`engineering/decisions/key-and-bpm.md`](../../decisions/key-and-bpm.md) rejected stratum-dsp 1.1.0 (its Cargo manifest said 1.x; the record names 1.1.0) for key accuracy of 32.6% exact against Serato and a median of 9 to 13 s per track. Renovate has since bumped the spike's dependency to 2.2.0 (#83), which broke the harness; the fix is in this branch. This is the same harness, the same evenly spaced 300 tracks (264 with a Serato key), and the same Serato 4 reference, with Beat This! left out (`SKIP_BEAT=1`) because it is not under test and takes 16 s a track.

### What changed in 2.x

From the crate's own changelog and README:

- 1.3.0: key detection rework. Faraldo electronic-dance-music key templates (`TemplateSet::FaraldoBraw`), a key confidence calibrated on GiantSteps MTG Key, and the first public benchmark. Its own score for 1.2.0, before the rework, was 45.5% MIREX weighted and 30.5% exact on GiantSteps Key, close to the 32.6% exact measured here for 1.1.0.
- 1.4.0: a new beat tracker, a tempo and phase state-space model after Krebs, Böck and Widmer 2015, replacing a fixed grid laid from the first onset.
- 1.5.0: tempo octave choice. When the tempo is below 90 and the snare and hat onsets repeat every half beat, the BPM is doubled, so 174 BPM drum and bass is no longer reported as 87. This is the half-time failure that sank 1.1.0 here.
- 2.0 (breaking API): config passed by reference, `Option<Key>` instead of C major with confidence 0 when key detection can't run, `Key::alphanumeric()` (Camelot) and `Key::open_key()` replace the nonstandard `numerical()`, 18 experiment switches deleted after each failed to gain 0.5 points. Defaults produce the 1.5 results.
- 2.2.0: `analyze_audio` 3.4 times faster than 2.1.0 (357 ms against 1,231 ms per 2-minute track, Linux, one thread, unloaded), same results.
- Its own figures on GiantSteps Key (604 tracks): 63.6% weighted score, 56.3% exact key. It no longer quotes the 72.1% exact the 1.x README claimed.

### Results on the same 264 tracks

| | stratum-dsp 1.1.0 (old record) | stratum-dsp 2.2.0 | libkeyfinder (chosen) |
| --- | --- | --- | --- |
| Key exact | 32.6% | **58.0%** | 68.6% |
| Key Camelot-adjacent | 63.3% | 81.8% | 90.2% |
| Key MIREX | 49.7 | 69.4 | 79.4 |
| Key exact: DnB, garage, house | n/a | 60.5%, 43.4%, 64.8% | 68.8%, 56.6%, 79.6% |
| BPM within 0.5 | 40.5% | **77.7%** | Beat This! (trimmed mean) 80.3% |
| BPM octave error | 50.0% | 13.3% | 3.8% |
| BPM within 0.5, drum and bass only | 8.3% | 69.4% | Beat This! 73.9% |
| BPM other or none | 6.8% | 7.2% | 9.5% |

stratum-dsp agrees with libkeyfinder on 70.0% of all 300 tracks (41.0% at 1.1.0).

### Speed

Absolute times can't be compared with the old record: the old run saw a load average of 19 to 35, this one 90 to 240. Ratios to the C++ baselines in the same run can.

| | Old record (1.1.0) | This run (2.2.0) |
| --- | --- | --- |
| Median ms, sequential, 20 tracks | 13,298 | 11,089 |
| Median ms, 5 at a time, 300 tracks | 8,799 | 31,084 |
| stratum-dsp / libkeyfinder, sequential | 17.2 | 9.3 |
| stratum-dsp / libkeyfinder, parallel | 16.3 | 8.0 |
| stratum-dsp / (qm-dsp key + tempo), sequential | 7.9 | 3.5 |

So 2.2.0 is about twice as fast against the same baselines, short of the changelog's 3.4 times (which compares 2.2.0 with 2.1.0, not with 1.1.0). It does key and BPM and a beat grid in that time, where libkeyfinder does only the key at about a ninth of the cost. An unloaded run would put it near the README's 0.7 s for a 4-minute track; the loaded numbers can't confirm that.

### Verdict

Reject for the key: still 10.6 points of exact matches and 10 MIREX points behind libkeyfinder, behind it in every folder, and 8 to 9 times slower in the same run. The libkeyfinder port has shipped, so there is nothing to fall back from. The choice recorded in the decision stands.

Adopt later for BPM only. 2.2.0 is no longer a failure: 77.7% within 0.5 BPM against 80.3% for Beat This!, drum and bass at the right octave 69.4% of the time. Beat This! already runs for every track Overtone plays, so it adds nothing there. The gap it could fill is the library-wide BPM backfill, where the follow-up in the decision file notes Beat This! costs about 16 s a track in the audit. If that cost blocks the backfill, stratum-dsp 2.x (pure Rust, MIT OR Apache-2.0, a few seconds a track for key, BPM, and beat grid together) is the cheaper estimator, at the price of 13% octave errors.

Re-run `engineering/spikes/key-bpm/run.sh` (with `SKIP_BEAT=1` for a faster pass) if accuracy is revisited.

## What this commit changed outside the spike

- `engineering/spikes/key-bpm/` no longer compiled: Renovate bumped `stratum-dsp` to 2.x (#83), which passes the config by reference and returns `Option<Key>`. The harness now builds, and `SKIP_BEAT=1` leaves out Beat This! so the stratum-dsp comparison doesn't wait for the slowest step.

## Reproducing

```bash
cd engineering/spikes/crate-evaluations
cargo bench                                  # divan and criterion
cargo test --release                         # proptest, 256 cases each
PROPTEST_CASES=4000 cargo test --release     # deeper
cargo run --release --bin watch_spike        # notify; or latency | storm | clone | rename | debounced
```
