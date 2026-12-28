# Benchmarks and property tests

Decided December 19, 2026, from the [crate evaluations spike](../spikes/crate-evaluations/README.md): criterion for benchmarks, proptest for the byte-level writers and parsers. Both are dev-dependencies, so neither reaches a shipped binary.

## criterion

`just bench` runs `crates/audio/benches/hot_paths.rs`: the audio hash, the tag read, and the spectral analysis.

- **Why over divan.** On a quiet machine the two agreed within a few percent on three of four benchmarks. criterion can save a baseline and compare against it, and is better maintained. It costs about 6 more seconds in a clean build of a trivial bench. The measurements are in the [quiet-machine rerun](../spikes/crate-evaluations/README.md#quiet-machine-rerun).
- **Comparing a change.** Run `just bench -- --save-baseline before`, make the change, then `just bench -- --baseline before`.
- **Run it on a quiet machine.** Under a load average above 85, criterion's estimates were 4 to 25 times too high. For the same reason it isn't a CI gate. Clippy's `--all-targets` still compiles the benches, so they can't rot.

## proptest

Every byte splicer, binary/XML parser, archive extractor, and crash-safe writer has property tests and fault-injection harnesses:

- **Audio tag splicers and MP4 chapters (`crates/audio`):** `tests/write_comment_properties.rs` writes Comments into generated MP3, FLAC, WAV, and AIFF files and checks byte-identical audio and non-target frames, blocks, and chunks. `tests/write_m4a_properties.rs` covers generated M4A atom trees (`stco`/`co64`, `moov`/`mdat` ordering, padding absorption, and multi-field restore). `tests/write_fields_properties.rs` exercises full multi-field `write_fields` plus `restore_originals` round-trips across MP3 (ID3v2.3/v2.4, tag/frame unsynchronisation, experimental flag, UTF-8/UTF-16/Latin-1, `GEOB`/`PRIV`/`APIC`, ID3v1 trailers), FLAC (`VORBIS_COMMENT`, `PICTURE`, `PADDING`, `SEEKTABLE`, `APPLICATION`, Mixed In Key `KEY` JSON), WAV (single and dual `ID3`/`id3` chunks, odd-byte padding), and AIFF, plus refusal checks for ID3 structural hazards and deeply nested MP4 atom trees. `src/analysis/dj_set/mp4/proptests.rs` fuzzes the QuickTime chapter track and Nero `chpl` atom parsers on arbitrary bytes, pathological sizes (`size == 0`, `size == 1` with 64-bit `largesize`, `size < 8`), and generated round-trip fixtures.
- **Serato binary codecs (`crates/sync-serato`):** `tests/properties.rs` tests `.crate` TLV streams, track paths, crate filenames, and `neworder.pref`. `tests/codec_properties.rs` fuzzes and round-trips `.session` and `history.database` TLV decoders, `.scrate` smart crates, `Serato Markers_` (ID3 serato32 and MP4), `Serato Markers2`, `Serato BeatGrid` (including NaN, infinite, duplicate, and reversed marker positions), and the multi-container Serato tag locator.
- **Traktor streaming XML patcher (`crates/sync-traktor`):** `tests/properties.rs` generates TP3/TP4 `collection.nml` documents with unmodeled attributes, `<GRID>`, `<STEMS>`, `<CUE_V2>`, multiline `KEY_LYRICS`, XML entities, comments, CDATA, BOM/no-BOM, LF/CRLF, Unicode paths, nested user `Overtone` folders, and decoy `COUNT` strings inside preceding attributes, checking byte-identical passthrough, `verify`, idempotency, removal, malformed XML rejection, and `location_for`/`path_from_key` round-trips.
- **Rekordbox URI, XML, PDB, and ANLZ (`crates/sync-rekordbox`):** `tests/xml_uri_properties.rs` checks raw-byte `Location` URI percent-encoding round-trips (including non-UTF-8 Unix path bytes and invalid escape rejection) and `rekordbox.xml` write/read round-trips with control-character sanitization and malformed XML rejection, alongside the `pdb/` and `anlz/` property tests.
- **Sync journal, library snapshots, selective recovery, and archive extraction (`crates/core`, `crates/library`):** `crates/core/tests/journal_fault_injection.rs` injects crashes at every phase boundary across Serato, Rekordbox XML, Rekordbox `master.db`, and Traktor (asserting roll-forward or exact roll-back, zero leftover `.overtone-*.tmp` files, and exact restore), tests mid-swap multi-file Serato recovery, missing/corrupted staged copies, and proptest mutations/truncations of `journal.json`. `crates/library/tests/backup_recovery_faults.rs` tests partial/truncated/corrupted/symlink files in `.backups/`, retention pruning under failure states, stale SQLite sidecars, tampered/fuzzed portable archives, and randomized selective recovery under conflicting vibe renames, swaps, and track deletions. `crates/core/src/check/archive.rs` includes property tests for ZIP path-traversal, symlink, hidden/special entry refusal, and mutated/truncated ZIP safety.
- **Why.** These are the parsers and writers that edit real files, and their guarantees are properties over any layout, which hand-picked fixtures sample thinly. proptest shrinks a failure to a minimal input. The fixtures from real software stay: they hold layouts a generator wouldn't think of.
- **Cases.** 48 to 256 per property by default, so routine `cargo nextest` runs stay fast. Deep campaigns run with `PROPTEST_CASES=4000` on pure-memory parsers and `PROPTEST_CASES=2000` on file/SQLite suites.
- **Failures.** Inputs are random on each run, so a property can fail on a change that didn't cause the bug. The failing input is saved under a `proptest-regressions/` folder beside the test. Commit it, or convert the bug into a permanent deterministic unit regression test.

## Adversarial campaign findings (December 28, 2026)

A deep campaign (`PROPTEST_CASES=4000` on byte/XML/URI/PDB/ANLZ/chapter/archive parsers and `PROPTEST_CASES=2000` on multi-field tag splicers, library backups/recovery, and sync journal recovery) uncovered and fixed six real issues (and verified one safety boundary):

- **MP4 deep-nesting stack overflow (`crates/audio/src/tags/raw/mp4.rs`, `crates/audio/src/tags/mp4.rs`):** `refuse_nested_item_locations` and `collect` had no recursion depth bound on nested `udta` or `trak`/`mdia`/`minf`/`stbl` boxes; both now reject nesting deeper than 32 levels cleanly.
- **MP4 64-bit `meta` header and non-zero flags (`crates/audio/src/tags/mp4.rs`, `crates/audio/src/tags/original.rs`):** `is_new_meta` read version/flags at `+8` instead of `meta.atom.body().start`, `region` removed `meta` with non-zero flags or 64-bit headers when clearing the last item (failing verification), and `original::meaning` assumed 8-byte item and child `data` headers; all three now handle 64-bit `largesize` headers and non-zero flags consistently.
- **MP4 chapter parser size and run edge cases (`crates/audio/src/analysis/dj_set/mp4.rs`, `quicktime.rs`):** `children` now checks `end - offset < 16` before reading a 64-bit `largesize`, rejects `largesize == 0` instead of extending to `end`, avoids collecting all children across multiple `udta` atoms when locating `chpl`, and advances past `stsc` entries with `first < chunk`.
- **Serato BeatGrid non-finite and non-positive BPM (`crates/sync-serato/src/tags/beatgrid.rs`):** `BeatGrid::first_bpm` could return `Some(inf)` or negative values when markers had duplicate or reversed positions, or non-positive terminal BPM; it now returns `None` unless the BPM is finite and positive. Checked arithmetic was also added to `markers2.rs`, `locate.rs`, and `raw/flac.rs`.
- **Traktor `SUBNODES COUNT` attribute quoting (`crates/sync-traktor/src/scan.rs`):** `attr_value_span` did a substring scan without tracking attribute quotes, so a preceding attribute containing `COUNT="99"` could be patched instead of the real `COUNT` attribute; it now tokenizes XML attributes respecting quotes.
- **Rekordbox percent-escape validation and invalid BPM (`crates/sync-rekordbox/src/uri.rs`, `xml_read.rs`):** `location_from_uri` accepted signed escapes such as `%+1` because Rust's `u8::from_str_radix` accepts `+`, and `parse_xml` accepted `NaN`, `inf`, `0`, and negative values in `AverageBpm`; all are now rejected cleanly.
- **ID3v2 numeric genre code safety:** `PROPTEST_CASES=2000` confirmed that writing a bare ID3v1 genre code like `"00"` into `TCON` causes `lofty` to read back `"Blues"`, and Overtone's re-read check catches the discrepancy and leaves the original file untouched (covered by a permanent regression test).

### Real-world APFS clone verification (`local/music/`)

Run on December 28, 2026 via `real_world_apfs_clone_write_and_restore_campaign` (`cp -c` clones into a temporary directory, multi-field `write_fields` + `write_comment`, audio payload hash and tag readback verification, then `restore_originals` and SHA-256 comparison against the untouched original):

| Format | Total | Written and restored | Exact SHA-256 match | Padding diff (exact tags & audio) | Refused, untouched |
| --- | --- | --- | --- | --- | --- |
| MP3 | 652 | 649 | 639 | 10 | 3 |
| FLAC | 366 | 366 | 360 | 6 | 0 |
| M4A | 69 | 69 | 69 | 0 | 0 |
| WAV | 61 | 61 | 58 | 3 | 0 |
| AIFF | 3 | 3 | 3 | 0 | 0 |

All 1,148 written files preserved their audio payload hashes and restored every original tag with zero `kept` or `by_value` fallbacks, and the 3 structurally refused MP3s remained byte-identical.
