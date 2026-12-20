# 120 Hz frame pacing for the native visualizers

**Status:** spiked and measured on an M3 with a 60 Hz built-in display, so nothing about a real 120 Hz panel was observed. The spike tools named below (the `present` window example and `capture --govern`) are not committed, so the human checks need them rebuilt or the app's own log. The display-link spike is a standalone program that isn't committed; its source is at the end.

## Verdict

- **`pace.rs` needs no change for 120 Hz.** Its ladder already settles Particles at a lower step and keeps 120 frames a second (below).
- **`CAMetalDisplayLink` in `crates/underlay`: reject for now.** It is feasible in Rust and within the underlay's lint exception, but wgpu 31 can't draw into a drawable the link hands over, so it could only wake the render thread, which `Fifo` already does. Revisit if wgpu takes a display-link change.
- **Needs a human check on a ProMotion Mac**: whether the `Fifo` path really presents at 120 Hz there (see [manual verification](../manual-verification.md#visualizer-120-hz-pacing)). `present` prints `monitor refresh` and the interval statistics, so the check is one command.

## What wgpu 31 has

- [#10643](https://github.com/gfx-rs/wgpu/pull/10643) (`CAMetalDisplayLink` for Metal `Fifo`) was closed on 2026-10-20 without merging, after a maintainer comment about the contributor policy on LLM-written descriptions. wgpu-hal 31.0.1 has no `CAMetalDisplayLink` anywhere. A Metal surface still gets its drawable from `nextDrawable`, and `PresentMode` has only `Fifo` and `Immediate` there.
- [#9937](https://github.com/gfx-rs/wgpu/issues/9937) (open): `Queue::present` in wgpu 30 does an extra submission, which a commenter measured at about 30 us more CPU per frame on Vulkan. Here `queue.present` returns in 0.04 ms on average, so it is invisible next to an 8.3 ms frame.
- [#11001](https://github.com/gfx-rs/wgpu/issues/11001) (open): on Metal, a very quick cmd+tab away and back (under a second, window fully covered) freezes the app for about a second. It is the leftover of the occlusion workaround from [#9141](https://github.com/gfx-rs/wgpu/pull/9141), which wgpu-hal 31.0.1 has: `acquire_texture` returns `Occluded` instead of calling `nextDrawable` once the window has been visible. I couldn't reproduce it without driving the keyboard, so it goes in the manual list.
- [#10302](https://github.com/gfx-rs/wgpu/pull/10302) (merged 2026-10-20, so in 31): `Occluded` is no longer returned before the window has been visible once. The stage's first frame is therefore not skipped.

## Present cadence at 60 Hz

`present` draws Particles at 2560x1720 into a real, topmost window (`Fifo`) for 12 s after a 3 s warm-up. All runs were one at a time on a quiet machine (1 minute load 1.7 to 3.8). Five runs with two frames of latency:

| Interval between presents | Median of the runs | Range across runs |
| --- | --- | --- |
| mean | 16.667 ms | 16.667 to 16.668 |
| sd | 0.76 ms | 0.70 to 0.85 |
| p99 | 18.34 ms | 18.27 to 18.53 |
| max | 18.78 ms | 18.58 to 19.07 |
| intervals over 18 ms, of 720 | 30 | 25 to 47 |
| intervals over 25 ms, of 720 | 0 | 0 |

`get_current_texture` takes the 15 ms the GPU doesn't, `encode+submit` about 1 ms, and `present` 0.04 ms. No frame was missed. The wake-up jitter can differ between sessions, so compare paths only within one set of runs.

**`desired_maximum_frame_latency` must stay at 2.** Five runs of each, interleaved:

| Latency | Mean interval | p99 | GPU time reported |
| --- | --- | --- | --- |
| 1 | 33.5 to 33.9 ms (30 fps) | 34.3 to 50.3 ms | 25.6 to 25.9 ms |
| 2 | 16.665 to 16.668 ms | 18.0 to 18.3 ms | 13.6 to 13.7 ms |
| 3 | 16.665 to 16.668 ms | 18.1 to 18.4 ms | 13.5 to 13.7 ms |

With 1, every frame took two refreshes. My guess is that one drawable in flight serializes the CPU and the GPU. `get_default_config` leaves the default of 2, so there is nothing to change.

## Cost against 8.3 ms

`capture --bench` at 2560x1720, GPU time from `clock.rs`, five runs each, one at a time on a quiet machine, with `--steps N` fixing the quality step. Each run's number is its median frame:

| Step | Size and detail | GPU ms (median of 5 runs, range) | Share of 8.33 ms |
| --- | --- | --- | --- |
| 0 | 100% / 100% | 11.94 (11.74 to 12.24) | 143% |
| 1 | 90% / 75% | 8.68 (8.63 to 8.74) | 104% |
| 2 | 75% / 45% | 7.01 (6.98 to 7.07) | 84% |
| 3 | 60% / 22% | 5.80 (5.79 to 5.87) | 70% |

Particles at full quality takes 1.4 frames at 120 Hz, so it cannot run at 120 Hz without stepping down. `pace.rs`'s guessed costs (1.0, 0.71, 0.54, 0.44) are a little optimistic about the savings: the measured ratios are 1.0, 0.73, 0.59, 0.49. Black Hole needs 6.43 ms (6.41 to 6.44, see per-pass timing) and fits at full quality.

## What `pace.rs` does at 120 Hz

`capture --govern HZ` draws as if for a display of that rate, with the real governor and a real sleep per frame, and prints what it decides (Particles, 2560x1720, 60 s, two runs each):

- **120 Hz:** both runs went to 90% size and 75% detail (step 1) after 2.5 s and made no other change. The median 2 s window showed 120.0 frames a second and 7.1 ms of GPU time (6.5 to 9.1, the highest before the step down). The slowest window, the first, showed 97 fps.
- **60 Hz:** both stayed at full quality. The median window showed 60.0 frames a second (lowest 58.5) and 14.1 ms of GPU time (10.2 to 14.9, rising about 20 s in).

`plans()` builds the ladder as quality steps at one frame per picture first, then the same steps at one frame per two pictures (60 fps on a 120 Hz panel), then four. It only gets to 60 fps on a 120 Hz panel when step 3 at 120 fps (cost 0.44) can't fit, so an M3 or better keeps 120 and a slow one drops straight to 60 fps at a better quality, as `visualizers.md` asks: lower the detail, never the smoothness. Two caveats: the simulated display sleeps, so the GPU idles between frames and may clock differently than behind a real vsync (at 120 Hz it read 7.1 ms for step 1, against 8.68 ms in `--bench`), and the step costs in `NATIVE` could be updated to the measured ratios.

## `CAMetalDisplayLink` from Rust

I built a standalone program (objc2 0.6.5, objc2-quartz-core 0.3.2 with the `CAMetalDisplayLink` feature, objc2-metal 0.3.2) that puts a `CAMetalLayer` in a window and attaches a display link with a delegate. It compiled with no extra crates and ran first time. Three 10 s runs of each, one at a time. Each cell is the median of the three runs:

| Preferred range | Callback interval (mean, p99, max) | Gap between `targetPresentationTimestamp`s (p50, max) | Lead to the deadline |
| --- | --- | --- | --- |
| none | 16.68, 16.89, 27.7 ms | 16.67, 44.3 ms | 16.36 ms |
| 120 | 16.68, 16.95, 28.0 ms | 16.67, 44.2 ms | 16.37 ms |
| 30 | 33.37, 33.56, 43.8 ms | 33.33, 60.8 ms | 33.01 ms |

So the link ticks on the display's schedule, 120 is clamped to this display's 60, and a lower range is honored. Its p99 (16.9 ms) is tighter than the render thread's (18.3 ms), but each run also had one callback about 10 ms late and one skipped presentation slot, possibly at startup (I didn't record when). Each update carries a drawable and a deadline one period ahead.

Feasibility inside the workspace lints: `crates/underlay` denies `unsafe_code` and allows it per item with a `SAFETY:` comment, which is how it already wraps `NSView`. The link needs three such items: `define_class!` for the delegate (the macro expands unsafe), `unsafe impl CAMetalDisplayLinkDelegate`, and `addToRunLoop_forMode`. Everything else (`initWithMetalLayer`, `setDelegate`, `setPreferredFrameRateRange`, `invalidate`) is safe. It needs `objc2-quartz-core` with `CAMetalDisplayLink`, `CAMetalLayer`, `CAFrameRateRange` in `crates/underlay/Cargo.toml` (the crate is already in `Cargo.lock` through wgpu-hal). The layer is wgpu's: after `create_surface(underlay)` the view's layer is a `CAMetalLayer` that the underlay can fetch with `view.layer()`.

Why not: wgpu calls `nextDrawable` itself in `get_current_texture`, so the drawable the link hands over would go unused and the next one would still be waited for on the render thread. The only gain left would be using the link as the clock (wake at the deadline, and set `preferredFrameRateRange` to ask a ProMotion panel for 120 or let it rest at 30 or 60 while the stage repeats a frame). That is what `Fifo` plus `pace.rs`'s `every` already does, so the risk (a second thread and run loop, a layer wgpu also configures) isn't worth it until wgpu can take an external drawable.

## The display-link spike's core (not committed)

```rust
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = State]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl CAMetalDisplayLinkDelegate for Delegate {
        #[unsafe(method(metalDisplayLink:needsUpdate:))]
        fn needs_update(&self, _link: &CAMetalDisplayLink, update: &CAMetalDisplayLinkUpdate) {
            let _drawable = update.drawable();
            let deadline = update.targetTimestamp();
            // ...record Instant::now(), deadline - CACurrentMediaTime()
        }
    }
);

let link = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), &layer);
link.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
link.setPreferredFrameRateRange(CAFrameRateRange { minimum: 120.0, maximum: 120.0, preferred: 120.0 });
unsafe { link.addToRunLoop_forMode(&NSRunLoop::currentRunLoop(), NSRunLoopCommonModes) };
```
