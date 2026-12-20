# Golden-image tests for the visualizers

**Status:** spiked and working on a branch, measured on an M3 Mac. Not merged.

## Decision

Draw each visualizer and each transition from a scripted piece of music, headless, and compare the result with a small stored PNG. The tests are `every_visualizer_matches_its_golden_picture` and `every_transition_matches_its_golden_picture` in `crates/visualizer/src/stage/golden.rs`, with the pictures in `crates/visualizer/golden/`. The comparison is a hand-written PSNR and SSIM (about 60 lines), not the `image-compare` crate.

## How it works

- **The script** is a made-up 128 BPM track with no audio in it, only the numbers a frame carries (`frame_at`): a groove, a build that goes quiet half a second before the drop, and the drop at 8 s. It runs through the app's own `Conductor`, so events, levels, the beat grid, and the section state are the real ones.
- **Visualizers** are drawn directly into an `Rgba8UnormSrgb` texture at 160 x 96, one fixed 1/60 s step at a time (720 steps), at reduced particle and grid counts so a run is quick. A sheet of four moments is kept for each: the groove, the top of the build, the first moments of the drop, and its tail.
- **Transitions** go through a real offscreen `Stage` with its clock frozen (the stage already has test hooks for this), switching between live Pulsar and Oscilloscope. Each of the nine ways (`WAYS` in `stage.rs`) is captured at a quarter, half, and three quarters of its length, on a 80 x 48 sheet.
- **Skipping:** a test returns early with a note when there is no GPU, the backend isn't Metal, or the adapter is a software renderer. `OVERTONE_GOLDEN=skip` skips it by hand. On a virtual machine's GPU (`Apple Paravirtual device`, as on CI's macOS runners) everything is drawn and the distances are printed, but not judged.
- **Regenerating:** `OVERTONE_GOLDEN=update cargo test -p overtone-visualizer golden`, then look at the pictures before committing. A failing comparison writes what it drew and a diff (8 times amplified) to `$TMPDIR/overtone-golden/`.
- **Locking:** the tests take the same turn lock as the stage tests, because Metal loses devices when many run at once.

## Measurements

Apple M3 (8 cores), debug build. Run times were measured again on a quiet machine (load average about 2).

| What | Result |
| --- | --- |
| Size on disk | 7 PNGs, 744 KB in all (film grain keeps them from compressing better). The repo's large-file limit is 2,000 KB per file. |
| Run time, quiet machine | 6.1 s for both tests together, median of 7 runs (6.1 to 7.3 s, the first being cold): 0.24 to 0.78 s per visualizer and 2.3 s for the transitions. |
| Run time, busy machine | 42 s to 214 s for the same work with other builds running (load average up to about 200), so it follows how busy the GPU and CPU are. |
| Run-to-run determinism | 18 full runs of both tests, in separate processes, 11 of them while the GPU was shared with other builds: every one of 126 comparisons was bit for bit identical (0 values changed, PSNR infinite). No flakiness seen. |
| Different adapter | On a GitHub macOS runner (CI run of 2026-12-20) four visualizers passed, **Particles** read 32 dB and SSIM 0.955 and **Pulsar** 42 dB and SSIM 0.979 (under 0.97 would fail; the particle picture is under both limits), the same on a retry. The transitions read 38.7 dB once and passed on the retry, so that GPU does not repeat itself. Other physical Apple GPUs and macOS updates are still not measured. |

### Choosing the tolerance

`sensitivity_report` (ignored by default, run with `--ignored --nocapture`) prints how far some small changes move the metrics, against the stored pictures:

| Change | PSNR (dB) | SSIM |
| --- | --- | --- |
| Drawn again | infinite | 1.0000 |
| 2 out of 255 added or taken from every value | 42.1 to 43.1 | 0.976 to 0.999 |
| 1 out of 255 on a tenth of the values | 58 to 59 | 0.9994 or better |
| Shows the frame one step late | 24.4 to 37.9 | 0.835 to 0.981 |
| Shows the frame three steps late | 20.0 to 31.9 | 0.695 to 0.917 |
| 5% brighter | 33.9 to 46.5 | 0.998 or better |
| A different visualizer | 11 to 15 | 0.07 to 0.62 |

The thresholds are 40 dB and SSIM 0.97. Rounding noise of 2/255 on every value passes. A single step of timing drift, which a change to a motion class or an event detector would cause, fails by 2 to 16 dB. A 5% brightness change fails in five of six visualizers (Pulsar's 46 dB passes, since it is mostly black). If a driver update trips the test with no real change, look at the diff first, then either regenerate or loosen the threshold with the numbers in hand.

### `image-compare` against hand-written metrics

[`image-compare`](https://crates.io/crates/image-compare) 0.5.0 (August 2025, MIT, about 2.6 million downloads, depends on `image`, `rayon`, and `itertools`) was run on the same pairs. Its hybrid score and MSSIM both rank the changes the same way as PSNR and SSIM, and cost about the same (tens of milliseconds a picture, timed only on a busy machine and not timed again). Its MSSIM is harsher on noise (0.64 to 0.97 for the 2/255 case) and gives negative values for a few three-step shifts. It saves no real code, because the comparison, diff image, and thresholds are ours either way, and it adds a dependency. Rejected for now; the hand-written PSNR is 15 lines and the SSIM 35.

## Cost and risk

- **Cost:** about 750 KB of PNG in the repository and about 6 s of tests on a quiet machine (part of pre-push if the hook runs the crate's tests). Regenerating is one command.
- **Risk:** goldens are tied to Apple Silicon Metal, so the comparison runs on a person's Mac (the pre-push hook), not in CI. Another Mac model or a macOS update might need them regenerated or the tolerance loosened. Judging them in CI would need a set recorded on the runner, and its transitions did not repeat.
- **What it doesn't catch:** whether a picture looks good. It catches that a picture changed. Every intended visual change means regenerating and looking at the sheets.
