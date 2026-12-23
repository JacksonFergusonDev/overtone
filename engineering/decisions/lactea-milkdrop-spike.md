# Lactea (MilkDrop engine) spike

Spike of [Lactea](https://github.com/M0Rf30/lactea) 0.3.7 (crates.io `lactea`), a pure-Rust MilkDrop 2/3 and projectM-compatible preset engine on wgpu. Evaluation only: nothing is integrated. The harness was a throwaway standalone crate outside the workspace and is not committed.

## Verdict

**Reject as a visualizer, keep as a reference.** It is technically sound and cheap, but it produces a kind of picture that the [visualizer guidelines](../visualizers.md) rule out (a full-frame preset wallpaper that is neither a World nor an Instrument), and the preset supply has an unclear license. If the maintainer wants MilkDrop-style feedback, port the effect into the rig instead (see the end).

## Facts checked

| Question | Answer |
| --- | --- |
| License | The crate is `MIT OR Apache-2.0`. Parts are derived from MilkDrop 2 and BeatDrop, both BSD-3-Clause (`THIRD_PARTY_NOTICES.md`; `include.fx` is copied verbatim into `lactea-hlsl`). All three are compatible with GPL-3.0-only. Shipping needs the Nullsoft and BeatDrop copyright notices, the three-clause text, and the disclaimer reproduced in the app's credits, as `credits.ts` already does for other ports |
| MSRV | Lactea needs Rust 1.88. The workspace sets no `rust-version` and pins the toolchain to 1.100.1 in `rust-toolchain.toml`, so a bump touches nothing. The 1.87 in the brief does not match the repo |
| wgpu | Lactea depends on `wgpu = "31"` with `default-features = false`, features `std` and `wgsl`. The workspace uses 31.0.1, and the spike resolved to the same `wgpu 31.0.1` and `naga 31.0.1`, so they unify |
| Dependency weight | 111 crates in the spike's tree, including wgpu. The library has no C dependencies and no window or audio device. Its own JPEG decoder, expression engine, and HLSL to WGSL translator are native |
| API | `Engine::new(device, queue, EngineConfig)`, `load_preset(bytes, name, Transition)`, `push_pcm_f32(interleaved, channels)`, `render(encoder, target_view, FrameClock)`. It takes PCM, not our spectrum frame, and runs its own FFT |
| Presets | Not bundled in the crate. The repo's `examples/web/presets` holds 15 presets by the Lactea author, with no per-preset license file that I found. The wider MilkDrop corpus (projectM's collections) has mixed or unstated authorship, so shipping any of it needs a per-preset license audit, or commissioning our own |

## Measured

Apple M3, 2560x1720, `Rgba8Unorm` target, a real house track fed as PCM (60 s from 1:00 of a file in `local/music/House`), 300 frames after 60 warm-up frames, each frame submitted and waited on. Five runs, one at a time on a quiet machine (1-minute load average 1.81 to 1.95, on AC power, no thermal warning). Each cell is the median of the five runs, with the range. Earlier runs under load gave 6.8 to 20 ms and are not trusted.

| Preset | Mean | p95 | Max |
| --- | --- | --- | --- |
| Nebula Forge | 6.49 ms (6.47 to 6.53) | 7.26 ms (7.14 to 7.34) | 7.63 ms (7.57 to 7.76) |
| Liquid Chrome Kaleidoscope | 4.37 ms (4.34 to 4.43) | 4.88 ms (4.83 to 5.09) | 5.49 ms (5.40 to 5.91) |
| Event Horizon | 2.99 ms (2.98 to 2.99) | 3.26 ms (3.25 to 3.33) | 3.92 ms (3.86 to 4.08) |
| Bioluminescent Abyss | 4.91 ms (4.85 to 4.95) | 5.65 ms (5.46 to 5.71) | 6.24 ms (5.98 to 6.37) |
| Lightcycle Highway | 3.68 ms (3.65 to 3.68) | 4.12 ms (4.07 to 4.22) | 4.76 ms (4.55 to 4.93) |
| Fractal Sanctum | 7.08 ms (7.07 to 7.09) | 7.88 ms (7.87 to 7.99) | 8.66 ms (8.33 to 8.79) |
| Liquid Silk | 5.10 ms (5.05 to 5.11) | 5.87 ms (5.79 to 5.88) | 6.66 ms (6.26 to 7.70) |

This is wall time per frame with a full GPU wait, so it includes CPU preset evaluation. All seven fit the 12 ms budget with room to spare, including their worst frames (8.8 ms at most). Process memory went from about 60 MB to 182 MB over seven presets built one after another (the engines were dropped in turn, so the growth is partly the driver keeping memory, as `memory.rs` warns); the first preset added about 50 MB.

## Visual judgment

Stills of Nebula Forge, Liquid Chrome Kaleidoscope and Event Horizon look like classic MilkDrop: saturated, multi-hue, and filling the whole frame, with no near-black margin and no focal subject lit from inside the scene. Against the guidelines:

- **Kind.** It is neither a World (one physical thing the music pushes on) nor an Instrument (the signal shown accurately). It is a pattern generator whose picture is chosen by preset authors, which is the "pattern that gets brighter with the volume" case the guidelines exclude. A new kind needs maintainer approval, and the four-part request would have to say what the kick, bass, build, and drop each do in a preset. Presets answer that differently each time, so the engine cannot promise it.
- **Rules it breaks:** "Leave darkness", "Use depth", "Few colors at once", "Modern film, not early computer graphics" (no HDR, no film curve), and "Each element gets its own reaction" (presets get the raw waveform and FFT, not our kick, bass, and drop events).
- **Transitions.** Lactea blends presets itself, which would sit beside our own transition between visualizers.

## Alternative: port MilkDrop-style feedback into the rig

The rig (`rig.rs`) has no frame-feedback pass. The effect that gives MilkDrop its look is a warp of the previous frame, decayed and then added to, which can be one ping-pong pair of HDR textures plus one full-screen pass per visualizer that wants trails. That keeps our events, HDR grade, and darkness, and avoids the preset licensing question. Not built or measured in this spike. A rough expectation is that one extra full-resolution pass is a small part of the 12 ms budget, but the memory for a second 2560x1720 RGBA16F texture (about 35 MB) is real. Ink already has its own fluid, so Particles and Pulsar are the candidates, and each needs its own look review.

## Needs a human

Listed in [manual verification](../manual-verification.md#visualizer-research-spikes): the call on whether a MilkDrop-style kind is wanted at all.
