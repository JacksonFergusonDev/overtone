# Benchmarks and property tests

Decided December 19, 2026, from the [crate evaluations spike](../spikes/crate-evaluations/README.md): criterion for benchmarks, proptest for the byte-level writers and parsers. Both are dev-dependencies, so neither reaches a shipped binary.

## criterion

`just bench` runs `crates/audio/benches/hot_paths.rs`: the audio hash, the tag read, and the spectral analysis.

- **Why over divan.** On a quiet machine the two agreed within a few percent on three of four benchmarks. criterion can save a baseline and compare against it, and is better maintained. It costs about 6 more seconds in a clean build of a trivial bench. The measurements are in the [quiet-machine rerun](../spikes/crate-evaluations/README.md#quiet-machine-rerun).
- **Comparing a change.** Run `just bench -- --save-baseline before`, make the change, then `just bench -- --baseline before`.
- **Run it on a quiet machine.** Under a load average above 85, criterion's estimates were 4 to 25 times too high. For the same reason it isn't a CI gate. Clippy's `--all-targets` still compiles the benches, so they can't rot.

## proptest

`crates/audio/tests/write_comment_properties.rs` writes a Comment into generated MP3, FLAC, WAV and AIFF files and checks that the audio and every other frame, block and chunk come out byte-identical. It also damages files and checks that nothing panics. `crates/sync-serato/tests/properties.rs` checks that `.crate` files, track paths, crate filenames and `neworder.pref` round trip.

- **Why.** These are the parsers and writers that edit real files, and their guarantees are properties over any layout, which hand-picked fixtures sample thinly. proptest shrinks a failure to a minimal input. The fixtures from real software stay: they hold layouts a generator wouldn't think of.
- **Cases.** 48 to 256 per property, so the 10 properties finish in a few seconds. `PROPTEST_CASES=4000 cargo nextest run -p overtone-audio -p overtone-sync-serato` runs deeper.
- **Failures.** Inputs are random on each run, so a property can fail on a change that didn't cause the bug. The failing input is saved under a `proptest-regressions/` folder beside the test. Commit it, so later runs replay it first.
