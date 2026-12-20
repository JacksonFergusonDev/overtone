# Timing each pass of a visualizer frame on the GPU

**Status:** adopted. `crates/visualizer/src/probe.rs`, its calls in `particles/gpu.rs`, `black_hole/gpu.rs`, and `rig.rs` (`place`), and `capture --passes`. Measured on an M3 (aarch64-apple-darwin, macOS 27). It is off unless `probe::enable` is called, which only `capture` does, and Particles then keeps its one compute pass.

## Verdict

- **`wgpu-profiler`: reject.** Its latest release is 0.28.0 (2026-07-31), which depends on `wgpu ^30`. The workspace uses wgpu 31, so the crate would pull in a second wgpu and its `QuerySet` and `CommandEncoder` types would not match ours. There is no newer release to wait for. It also couldn't do better here: Metal only stamps the edges of a pass (no `TIMESTAMP_QUERY_INSIDE_PASSES`), so its scopes would be passes, which is all `probe.rs` records.
- **Per-pass stamps in our own code: adopted.** With the probe off the app records the same passes as before.

## How it works, and what Apple's GPUs allow

`probe::compute(label)` returns `ComputePassTimestampWrites` with a begin and an end stamp for the next pass. `probe::after` adds a one-dispatch compute pass that reads a render target, to mark when the render pass that drew it is over. `probe::resolve` and `probe::read` bring the stamps back. `capture --passes` runs each frame alone, waits for it, and prints the median over 220 frames.

What I found about the stamps (these are limits of the measurement, not of the visualizers):

- **Compute passes are reliable.** Each is stamped at its own begin and end, and the end of one is within a microsecond of the begin of the next when the second reads the first.
- **Render passes are not.** A heavy render pass's own stamps come out with the end before the begin, and a compute marker after it lands 1 to 3 ms before the frame's first compute pass. So a render pass can't be timed by its own stamps. `GpuClock` still works because it takes only the end of a trailing render pass, which is later than any compute begin. I get the grade pass by difference: the frame time `clock.rs` reports, minus the span from the first compute begin to the last compute end.
- **Independent compute passes overlap.** The haze pass starts in the same microsecond as the splat pass, so each pass is shown twice: `alone` (its begin to its end) and `chain` (the time it adds to the frame after the pass before it). Haze adds nothing, because it runs inside the splat's time.
- **A pass with no work gets no stamp on Metal** (already noted in `clock.rs`), so the marker does one dispatch.
- Splitting Particles' one compute pass into one per stage costs nothing I could measure: `clock.rs` reads a median of 11.81 ms with the split (`--passes`) and 11.94 ms without (`--bench`), though the two modes also differ in how many frames are in flight.

## Particles at 2560x1720, full quality

Five runs, one at a time on a quiet machine (1 minute load 1.7 to 3.8), on a drum and bass track at 60 s (Pendulum, Louder Than Words, from `local/music`). Each run's number is the median of 220 frames:

| Pass | ms (chain), range of 5 runs | Share | What it does |
| --- | --- | --- | --- |
| fluid | 3.72 to 3.85 | 32% | stir, 10 rounds of pressure, settle, on the 96x96x96 grid |
| dust | 2.04 | 17% | moves the 1.5 million particles |
| light | 0.39 | 3% | the light pass that lets particles shade each other |
| splat | 1.97 to 1.99 | 17% | adds the particles' light to the picture |
| haze | 0.58 to 0.65 alone | 0% | runs inside the splat's time |
| resolve | 1.02 to 1.03 | 9% | blends the new picture with the last (motion blur) |
| bloom | 0.65 to 0.66 | 6% | the glow's down and up passes |
| grade (by difference) | 1.86 | 16% | the 9-tap Catmull-Rom enlarge, the glow, the film curve, and grain, at full resolution |
| **Whole frame by `clock.rs`** | **11.77 to 11.90** | | the compute passes span 9.92 to 10.04 ms |

So the budget goes to the fluid, the particles' move and splat (together 66%), then the grade (16%). The one thing worth a look is the grade: it is a full-screen pass costing about as much as the particle splat, for a picture that is mostly near black. The fluid is the biggest single cost, and `FLUID_COSTS` already lets it skip steps when the frame runs late (`work.contains`).

## Black Hole at 2560x1720

| Pass | ms, range of 5 runs | Share |
| --- | --- | --- |
| gas (compute: gas and the dots' motion) | 2.82 | 44% |
| picture (render: ring and points) | 2.19 to 2.21 | 34% |
| glow (compute: bloom) | 0.75 to 0.76 | 12% |
| grade (by difference) | 0.64 | 10% |
| **Whole frame by `clock.rs`** | **6.44 to 6.48** | |

The picture's time comes from a marker after a render pass, so it is the least certain number here, though the parts add up to the `clock.rs` frame time.

Measure on a quiet machine: with other builds running, the same frames read several milliseconds slower.

## Xcode Metal frame capture for the big compute passes

Per-pass stamps say which pass is slow; the Metal debugger says why (occupancy, memory bandwidth, shader hot spots, per-dispatch times and timeline). I didn't run it here (it is Xcode's GUI), but this is how to get a capture of the fluid, dust, and splat passes:

1. Build with debug info on the shaders if you want source lines: wgpu compiles WGSL to MSL at run time, so the debugger shows generated MSL. Set `MTL_CAPTURE_ENABLED=1` in the environment of the process you capture.
2. Run `cargo run --release -p overtone-visualizer --example particles -- <track> --scene particles` (it presents every frame, so Xcode has a frame boundary).
3. In Xcode, **Debug > Attach to Process** and pick it, then press the camera button in the debug bar (**Capture GPU workload**).
4. In the capture, the **Summary** and **Timeline** show each pass's time, **Counters** the occupancy and bandwidth, and double-clicking a dispatch opens its shader, bindings, and the 3D grid textures.

Programmatic capture (`Device::start_graphics_debugger_capture`) is `unsafe` in wgpu 31, so the workspace's `forbid(unsafe_code)` rules it out for these crates.

## Where to look next

- Run `capture --passes` on Ink, Pulsar, Fractal, and Oscilloscope, which are not instrumented yet (their passes go through `rig::begin`, which has no compute stamps to give).
- Use it after any change to a shader to see which pass moved, instead of the frame total: on a quiet machine most passes repeat to within 0.02 ms across runs, and the fluid to within 0.13 ms.
