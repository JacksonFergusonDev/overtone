# GPU visualizers in Rust with wgpu

**Status:** on macOS the app draws Particles with `crates/visualizer`. On Windows and Linux it still draws the WebGL Particles, until someone has tried the wgpu version there.

## Decision

Draw demanding visualizers with [wgpu](https://wgpu.rs) compute shaders from Rust, starting with Particles. On macOS, show them in a native view behind the web page, so the page's controls stay on top.

The app's visualizers run in a web view through WebGL 2, which has no compute shaders. A fluid simulation needs them: it writes to 3D grids, and drawing more than a million particles is only fast when a shader can add light straight into the picture. Compute shaders give Particles:

- A 96×96×96 fluid simulation that the music stirs, instead of a formula for the flow.
- 1.5 million particles instead of 65,536, which shade each other from the light.
- Depth of field and motion blur for no extra cost, because each particle lands at a random point within its own blur every frame.

### Why wgpu

| Option | Platforms | Notes |
| --- | --- | --- |
| **wgpu 31** | Metal, Vulkan, Direct 12, WebGPU | One set of WGSL shaders. MIT or Apache-2.0, MSRV 1.87, pure Rust API. |
| Metal through `objc2-metal` | Apple only | Newest Apple features first, but a second renderer for every other platform, and `unsafe` calls that the workspace forbids. |
| WebGPU in the web view | Depends on each system's web view | No Rust renderer needed, but Linux's WebKitGTK doesn't ship it. |

wgpu keeps one renderer for every platform. Weaker GPUs run the same code with fewer particles and a coarser grid (`Quality`), not a separate fallback.

`winit` and `png` are only used by the examples and tests. `bytemuck` packs the shader parameters.

## How it works

Each frame, `Particles::update` turns an audio frame and the beat grid into pushes and colors (`events.rs`, `levels.rs`, and `particles/motion.rs`), and `Particles::render` runs these shaders in order:

1. **Fluid** (`curl`, `stir`, `gather`, `pressure`, `settle`): moves the fluid along with itself, adds the music's pushes, then evens out the pressure with 10 rounds of red-black relaxation, starting from the last frame's answer.
2. **Dust** (`dust`): moves every particle with the fluid and counts how many are in each cell.
3. **Light** (`light`): finds how much light reaches each part of the cloud through the dust.
4. **Picture** (`splat`, `haze`, `resolve`, `bloom`, `grade`): adds up the particles, the glow between them, and the film look.

Choices worth keeping:

- A drop's burst and a build's pull use an exact formula (`pour` in `common.wgsl`) instead of the pressure solve. Ten rounds can't carry a push that strong across the grid, and the cloud ended up with square corners.
- Kick waves push dust more slowly than they travel. Faster dust rides along on the wave and drops off in visible lines.
- Kick waves fade out before they reach the edge of the cloud. At full strength across the whole cloud, every kick flattened the detail that the other events had stirred up.
- Three of the five looks (knot, sphere, and hypercube in `shapes.wgsl`) give every particle a place in a shape and pull it back there. With the fluid alone in charge, every look turned into a similar cloud. A drop lets go for about a second, then the shape returns as its next version.
- A change of look keeps the same particles (`change.rs`, `dust.wgsl`). A wide front sweeps through the old shape, and each particle it reaches spends about four seconds between two pulls, the old one fading as the new one grows. The two always add up to full strength: when both were weak halfway, the particles lagged behind the turning shapes and blurred into a blob.
- On the way, each particle keeps looking for a closer spot in the new shape, two tries per frame. Random spots sent neighbors across each other as smoke, while close ones let whole lines bend into the new shape. Doing all the tries when the front arrives took much longer, because a GPU works on particles in groups and each group waits for its slowest one.
- The galaxy is flat, so its arms unroll over the whole sphere. Pulled straight out, they only filled the equator.
- The sphere's pattern needs at least six waves around it. With fewer, no part of it stands still and the particles bunch into dots.
- New particles start on thin sheets. Filling the cloud evenly hides the fluid's motion.
- Strays fade out and start again. Holding them at a border piled them into a hard rim.

## Measurements

Apple M3, macOS 27.2.1, dev profile with optimized dependencies, December 12, 2026. Each is the best of three runs of 240 frames from 57 s into the same garage track, rendered offscreen as fast as possible.

| Visualizer | Picture | Time per frame |
| --- | --- | --- |
| wgpu Particles, 1.5 million particles, 96³ grid | 2560×1720 | 11.8 ms |
| wgpu Particles, 1.5 million particles, 96³ grid | 1280×860 | 9.1 ms |
| wgpu Particles, 500,000 particles, 64³ grid | 2560×1720 | 5.9 ms |
| WebGL Particles, 65,536 particles, in WKWebView | 1280×860 at 2x | 2.8 ms |

The default fits a 60 Hz display on an M3 but not a 120 Hz one, which allows 8.3 ms. Other programs were using the Mac, so repeat these on an idle one before relying on small differences.

To measure again, run the `capture` example with `--bench`:

```bash
cargo run -p overtone-visualizer --example capture -- "<track>" --at 57 --size 2560x1720 --bench
```

## Which visualizers belong in wgpu

wgpu's advantage over WebGL 2 is compute shaders: the GPU can keep a large state, write anywhere in it, and carry it to the next frame. Particles are one use of that. A visualizer gains from wgpu when its picture needs one of these:

- **Simulated matter:** fluid, smoke, fire, cloth, sand, liquid surfaces, flocks, or anything whose pieces push on each other.
- **Shapes that rebuild themselves:** a mesh or surface generated again each frame, such as metaballs that merge, terrain that erodes, or crystals that grow.
- **Light through a volume:** fog, clouds, or beams lit in a 3D grid, so light is shadowed and scattered instead of painted on.
- **Pictures built from many samples:** flame fractals, strange attractors, and caustics, where millions of points land on the image and their density becomes the brightness.
- **Very many objects:** hundreds of thousands of things, where the GPU also decides which ones to draw.

It gains little when every pixel can be worked out on its own from the time and the music, as in a ray-marched scene, a tunnel, or a waveform on a screen. The same shader on the same GPU costs and looks about the same. For the current ones:

- **Ink:** the best candidate. It smears the previous frame to suggest a fluid, and this crate already has a real one.
- **Pulsar and Black Hole:** not yet. They already draw HDR light in about 6 ms per frame at 1280×860 at 2x. Most of Black Hole's work is tracing light for each pixel, which compute shaders don't make cheaper by themselves. Their dust and gas are the parts that could gain, so revisit them once Particles runs inside the app.
- **Visualizers drawn by a single fragment shader** (Oscilloscope, Subwoofer, Cathedral, and the retro ones): no. The same shader would run on the same GPU and look the same.
- **New visualizers** built on fluids, flocks, cloth, or millions of particles: start them in `crates/visualizer`.

The fluid, lighting, bloom, film look, and music events in this crate can be shared, so a second wgpu visualizer costs less than the first.

## In the app

```text
VisualizerView.tsx ── nativeStage.ts ──IPC──> commands/stage.rs ──> stage/renderer.rs ──> overtone-visualizer
 controls, shuffle,    show, move, hide,                            render thread,         Stage, Particles
 bar counting          next look, beats                             audio frames
```

- **Layers:** `crates/underlay` puts an empty `NSView` below the web view, and wgpu draws into it. While a native visualizer shows, the page clears its own background in that area. The window stays opaque and its `backgroundColor` matches the page's `--bg`, so it needs no private macOS API.
- **Unsafe code:** reaching the web view's native window needs `unsafe`, which the workspace forbids. `crates/underlay` is the second reviewed exception, after `crates/coreml`, and holds nothing else.
- **One reader for the audio:** reading an audio frame uses up the drum hits in it. Only the render thread reads frames while a native visualizer shows, and the page asks for the playhead ten times a second instead.
- **One place for timing:** the page still counts bars and shuffles, for native and WebGL visualizers alike, and tells the renderer when to change looks.
- **No gaps:** the app builds the shaders at startup, and the page keeps its old picture until the first native frame is up. Going the other way, the native picture stays until the page has painted.
- **Cost while hidden:** none. The render thread sleeps until the page asks for a picture. While another window covers Overtone, it checks ten times a second whether it can draw again.
- **If the GPU fails,** the page draws its WebGL Particles instead.

To add a visualizer, implement `Visualizer` in `crates/visualizer`, then add its name to `VISUALIZERS` and `make` in `app/src-tauri/src/stage/renderer.rs`. The name is the scene's ID in the page.

### Where the time goes

GPU time for each step at 2560×1720 on an Apple M3, from timestamp queries over three runs of the benchmark above. Other programs were using the GPU, so these are the fastest tenth of frames:

| Step | Time |
| --- | --- |
| Draw the particles (`splat`) | 2.8 ms |
| Even out the pressure (`pressure`, 20 half passes) | 2.6 ms |
| Move the particles (`dust`) | 2.5 ms |
| Move the fluid (`curl`, `stir`, `gather`) | 1.4 ms |
| Collect the picture (`resolve`) | 1.2 ms |
| Haze, lighting, and `settle` | 1.2 ms |

No step stands out, and there's no cheap speedup left that keeps the picture. Pressure passes shaped along rows in memory (16×4×1 instead of 4×4×4) were slower. Inside the app, with other programs busy on the same Mac, Particles reached 33 frames a second at 2980×1904. Quality that follows the load matters more than faster shaders.

## Still to do

- Lower `Quality` automatically when frames run late, as the WebGL visualizers do with their resolution.
- Try it on Windows and Linux, then remove the WebGL Particles. Nothing has run there yet, and the layers need their own version of `crates/underlay`.
