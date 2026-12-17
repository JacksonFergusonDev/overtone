# GPU visualizers in Rust with wgpu

**Status:** on macOS and Android the app draws Particles, Black Hole, Ink, and Speaker with `crates/visualizer`. On Windows and Linux it still draws the WebGL versions, until someone has tried the wgpu ones there.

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

wgpu keeps one renderer for every platform. Weaker GPUs run the same code with fewer particles and pixels (see [Staying on time](#staying-on-time)), not a separate fallback.

`winit` and `png` are only used by the examples and tests. `glam` provides vector math, `encase` lays out WGSL uniform structs, and `bytemuck` casts flat storage slices and timestamp readbacks.

## How Particles works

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

## How Ink works

Ink is wet paint on a fluid. The music is written into the paint: every ring, stripe, and band is a moment of the track, and the fluid then bends it.

**Ink stores when it was poured, not its color.** Each cell of ink holds an age in seconds, one of four voices, and an amount. Sixty times a second, `ink/score.rs` adds one entry to a list: the color of each voice, how thick the ink was, and how much it glows. `develop.wgsl` looks up the color by age. This has three effects:

- Lines stay sharp however long the fluid stretches them, because a blurred age is still one exact age. A blurred color is a smear. The list is stored as running totals, so the shader gets the exact average over a pixel from two reads, which removes aliasing.
- Mixed ink becomes another real pigment, not brown.
- Nothing needs to decide where a pattern goes. A source that keeps pouring leaves rings, and their spacing is the rhythm.

Each frame runs these shaders:

1. **Fluid** (`stir`, `gather`, `pressure`, `settle`): a 2D fluid, 240 cells along the short side. It adds eddies, whirls, claps, and drag.
2. **Current** (`current`): adds the flow of the look itself, which is an exact formula (`flows.wgsl`), and stores the total at half the ink's resolution.
3. **Ink** (`ink`): moves the ink, 960 cells along the short side, then pours new ink at the look's sources.
4. **Picture** (`develop`, `bloom`, `grade`): finds the color, lights the surface from its thickness with one lamp close above it, and adds wet highlights.

The five looks differ in where ink comes from and how it flows: eight wells that bloom in petals (drops), a spine with rows of teeth combed out of it (marble), cells that each pour from their middle (cells), a folded flower (mandala), and seven flat brushes (brush).

Choices worth keeping:

- The shape of a look comes from formulas, not from forces on the fluid. With forces, every look turned into the same turbulent swirl within a few seconds.
- A change of look crosses the picture as a wavy front. At each point the two flows add up to full strength, and their share depends only on how far the change has come, so turning back partway is smooth. The old ink stays and the new flow carries it off.
- Brushes get thinner during a change instead of fading. Blending the age of a stroke with the age below it made a screen of dots.
- Where ink has been folded too finely to see, neighboring ages are blended until broad lines return (`ink_at`). Adding that as a separate diffusion step was unstable and broke the picture into specks.
- Thickness changes over several entries. A clap that raised a single entry glittered along its line.
- Tone mapping is Khronos PBR Neutral, which keeps pigments saturated. The film curve that Particles uses turned them pastel.
- One bright pigment leads for eight bars. With every pigment equally common, the picture was confetti.
- Brushes drift more slowly than they circle. At equal speeds a brush stopped and turned around within one frame, which tore its stroke.
- Brushes lift while a drop bursts. The burst moved the ink so far between frames that a stroke became a row of steps.
- Kicks push only one spot each. The lines they leave show the beat everywhere, without moving the whole picture.

## How Black Hole works

Black Hole is a port of the page's WebGL version (`blackHoleScene.ts`, `blackHoleShader.ts`, `blackHoleMotion.ts`), which the page still draws when the GPU fails. The maintainer asked for the port so that all four of the best visualizers run the same way, even though Black Hole needs no compute shaders to look the way it does (see [Which visualizers belong in wgpu](#which-visualizers-belong-in-wgpu)). It keeps the original's picture, so changes to one should go to the other while both exist.

`black_hole/motion.rs` turns the music into the same numbers the page's motion class does, and its tests are the page's tests. `black_hole/paths.rs` solves the bent light paths once at startup, as `lightPaths.ts` does, into two half-float tables the GPU blends between. Each frame then runs:

1. **Gas** (`gas.wgsl`): for each pixel of a picture at most 1080 pixels on its short side, finds where its ray crosses the disk in the tables and adds up the gas around each crossing.
2. **Particles** (`dots.wgsl`): places each of the 344,000 particles of the five layers (motes, jets, flares, the drop's shell, and distant dust) where its bent light arrives.
3. **Picture** (`picture.wgsl`): enlarges the gas, adds the ring of light at the shadow's edge, and draws each particle as a soft square, as WebGL draws points.
4. **Glow and grade** (the shared bloom, `grade.wgsl`): adds the glow, bends the picture with the drop's wave, splits the colors at the edges, and develops it with the film curve.

Choices worth keeping:

- Each particle is placed once in a compute pass, and the four corners of its square read the result. Drawing squares straight from a vertex shader worked out every particle four times. On the M3 the two cost the same, because filling the small squares is what takes the time, but weaker GPUs do the arithmetic more slowly.
- The quality steps shrink the picture, the particle count, and the gas, whose short side follows the square root of the detail. The remaining particles get brighter to match.
- The noise volume is seeded the same way every time instead of from `Math.random`, so its pattern differs from the page's but repeats between runs.
- The shared bloom adds about twice the light of the page's, so the grade halves it. It is also a little tighter.
- Singers aren't known natively, since they come from the track's stems, so the background gas and dust follow the mids alone.

## How Speaker works

Speaker is the page's WebGL tower speaker (`speakerScene.ts`, `speakerShader.ts`, `speakerMotion.ts`) with the air around it added, which needs a compute pass for its million specks of dust. The page still draws the WebGL version, without the air, when the GPU fails. The tower, its materials and lights, depth of field, and the film grade are ported as they are, and `speaker/motion.rs` keeps the page's tests for the cones and the camera.

The air shows the sound leaving the speaker. Real sound can't be shown at its own scale: a 50 Hz note is 7 m long and crosses a room in a hundredth of a second. So the picture slows sound to 1.1 m/s and gives each driver a wavelength that shrinks with its pitch, more gently than real sound does: about 90 cm for a 40 Hz note, 60 cm at 100 Hz, 30 cm at 500 Hz, and 9 cm at 8 kHz (`shown_frequency`). Every band travels at the same speed, as real sound does, so higher notes are faster, tighter waves. When a wave leaves and how strong it is come straight from the driver's band; its pitch comes from the loudest band of the spectrum within the driver's range.

Each frame:

1. **Waves** (`motion.rs`): each driver's wave is its strength times the sine of a phase that turns at the shown frequency. The strength follows the driver's band against its own typical level, rising in 15 ms and falling in 50 to 120 ms, so a kick leaves as one front and a held note as a train of them. A sound after silence starts its phase at a push. The wave is sampled 120 times a second into a history of 4.3 seconds per driver, long enough to cross the room.
2. **Speaker** (`scene.wgsl`): traces the tower for each pixel, as the page does, and stores each pixel's distance. Each cone is drawn where its own wave pushes it now, plus the page's blur across the real travel within the frame.
3. **Air** (`air.wgsl`): each speck rests at a place worked out from its number, so specks need no memory and any number of them fills the room evenly. It reads the sound at its distance from each of four sources (subwoofer, woofer, tweeter, and the port, which plays the subwoofer's sound) as it was `distance / speed` seconds ago, straight and off the floor, which is exact for sound in open air. The sound moves it along the way the sound travels and squeezes the air there. The subwoofer and port spread almost evenly in every direction, the woofer less, and the tweeter beams ahead and fades soonest. Strength falls as `0.3 / (r + 0.3)`, which is a spherical wave's 1/r beyond 30 cm. Specks behind the speaker are hidden by its distances, and the rest are added into the picture as single points that land at random within their blur, as in Particles.
4. **Picture** (`blur.wgsl`, `resolve.wgsl`, the shared bloom, `grade.wgsl`): blurs the speaker out of focus at half size, adds the air blended with its last frame, and develops it with the film curve.

Choices worth keeping:

- Three quarters of the dust sits in a slab through the middle of the drivers, lit by a thin sheet of light from above, as acoustics labs show sound in smoke. Dust lit evenly through the whole room showed every wave front at every depth at once, and they added up to an even haze with no fronts in it.
- Each source's front is lit where its own compression peaks (`cos^24` of its phase), on top of a dim picture of the total pressure. Lighting the total pressure alone made fronts as thick as half a wavelength, and where two drivers' waves crossed they blurred into each other.
- The looks view the tower from 50 to 60 degrees off its front, so the sheet faces the camera. From the page's angles it was seen nearly edge on.
- The cones pump with their slowed waves so that a front always leaves a cone as it pushes out. The page's blur across the real travel stays on top, so the cone still shows how far the signal moved it.

## Measurements

Apple M3, macOS 27.2.1, dev profile with optimized dependencies, December 12, 2026. Each is the best of three runs of 240 frames from 57 s into the same garage track, rendered offscreen as fast as possible.

| Visualizer | Picture | Time per frame |
| --- | --- | --- |
| wgpu Particles, 1.5 million particles, 96³ grid | 2560×1720 | 11.8 ms |
| wgpu Particles, 1.5 million particles, 96³ grid | 1280×860 | 9.1 ms |
| wgpu Particles, 500,000 particles, 64³ grid | 2560×1720 | 5.9 ms |
| WebGL Particles, 65,536 particles, in WKWebView | 1280×860 at 2x | 2.8 ms |

Ink, measured the same way later that day while the same Particles benchmark took 10.8 to 10.9 ms:

| Ink look | Picture | Time per frame |
| --- | --- | --- |
| Drops | 2560×1720 | 7.5 ms |
| Marble | 2560×1720 | 7.1 ms |
| Cells | 2560×1720 | 8.7 ms |
| Mandala | 2560×1720 | 7.9 ms |
| Brush | 2560×1720 | 7.5 ms |

Black Hole, measured the same way on December 17, 2026, on the same M3 while other programs kept it much busier: the Particles benchmark took 19 to 22 ms, against 11.8 ms above. Black Hole took about two thirds as long as Particles in every interleaved pair, which suggests about 8 ms on an idle M3. Repeat these on an idle Mac.

| Black Hole | Picture | Time per frame (busy M3) |
| --- | --- | --- |
| Step 1: 344,000 particles, gas 1080 pixels on its short side | 2560×1720 | 13.6 to 14.1 ms |
| The same with almost no particles | 2560×1720 | 9.0 to 9.7 ms |
| Step 2 | 2560×1720 | 9.4 to 9.7 ms |
| Step 3 | 2560×1720 | 5.6 to 6.2 ms |
| Step 4 | 2560×1720 | 3.3 to 3.5 ms |

Speaker, measured the same way on December 17, 2026, on the same M3 while other programs kept it busy: the Particles benchmark took 15.9 ms against 11.8 ms above, so these are likely about three quarters as long on an idle M3. Repeat these on an idle Mac.

| Speaker | Picture | Time per frame (busy M3) |
| --- | --- | --- |
| Step 1: 1.2 million specks, side view | 2560×1720 | 13.1 ms |
| Step 1, close view of the subwoofer | 2560×1720 | 11.7 ms |
| Step 1, view from the floor | 2560×1720 | 12.4 ms |
| Step 1 with almost no specks | 2560×1720 | 9.1 ms |
| Step 2 | 2560×1720 | 9.8 ms |
| Step 3 | 2560×1720 | 6.3 ms |
| Step 4 | 2560×1720 | 4.1 ms |

The speaker itself, traced for every pixel, costs more than the air, as on the page.

The Particles default fits a 60 Hz display on an M3 but not a 120 Hz one, which allows 8.3 ms. Other programs were using the Mac, so repeat these on an idle one before relying on small differences.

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

- **Black Hole:** yes, at the maintainer's request, so that Particles, Black Hole, and Ink run the same way and share the native pace. Most of its work is still tracing light for each pixel, which compute shaders don't make cheaper by themselves, so the port keeps the original's picture rather than changing it (see [How Black Hole works](#how-black-hole-works)). Its dust and gas are the parts that could gain from a simulation later.
- **Pulsar:** not yet. It already draws HDR light in about 6 ms per frame at 1280×860 at 2x.
- **Speaker:** yes, for the air. A million specks that each add up the sound from four sources need a compute pass that adds light straight into the picture (see [How Speaker works](#how-speaker-works)).
- **Visualizers drawn by a single fragment shader** (Oscilloscope, Fractal, and the retro ones): no. The same shader would run on the same GPU and look the same.
- **New visualizers** built on fluids, flocks, cloth, or millions of particles: start them in `crates/visualizer`.

The fluid, lighting, bloom, film look, and music events in this crate can be shared, so each one costs less than the last. Ink reused the bloom, the passes (`gpu.rs`), the hits (`hits.rs`), the changes of look (`change.rs`), and the music events, and needed its own 2D fluid.

## In the app

```text
VisualizerView.tsx ── nativeStage.ts ──IPC──> commands/stage.rs ──> stage/renderer.rs ──> overtone-visualizer
 controls, shuffle,    show, move, hide,                            render thread,         Stage, Particles, Ink
 bar counting          next look, beats                             audio frames
```

- **Layers:** `crates/underlay` puts an empty `NSView` below the web view, and wgpu draws into it. While a native visualizer shows, the page clears its own background in that area. The window stays opaque and its `backgroundColor` matches the page's `--bg`, so it needs no private macOS API.
- **Layers on Android:** `MainActivity` puts a `SurfaceView` below the web view, and `crates/underlay` passes its surface to wgpu's Vulkan backend. Android takes the surface away whenever the view is hidden or the app leaves the screen, and waits for the render thread to let go of it first. The GPU device and the built visualizer stay, so coming back is quick. Sizes come from the surface events, because Tauri's scale factor is always 1 on Android.
- **Unsafe code:** reaching the web view's native window needs `unsafe`, which the workspace forbids. `crates/underlay` is the second reviewed exception, after `crates/coreml`, and holds nothing else.
- **One reader for the audio:** reading an audio frame uses up the drum hits in it. Only the render thread reads frames while a native visualizer shows, and the page asks for the playhead ten times a second instead.
- **One place for timing:** the page still counts bars and shuffles, for native and WebGL visualizers alike, and tells the renderer when to change looks.
- **No gaps:** the app builds every visualizer's shaders at startup but keeps only the first, to save memory. macOS caches the compiled shaders: on a busy M3, Ink took 4 s to build the first time and 0.2 s after that. Building happens on a thread of its own, so the render thread can always answer at once. On Android there is no GPU device until the first surface exists, so nothing is built at startup and each visualizer's first show waits for its shaders. The page keeps its old picture until the first native frame is up. Going the other way, the native picture stays until the page has painted.
- **Cost while hidden:** none. The render thread sleeps until the page asks for a picture. While another window covers Overtone, it checks ten times a second whether it can draw again.
- **If the GPU fails,** the page draws its WebGL version instead.

To add a visualizer, implement `Visualizer` in `crates/visualizer`, then add its name to `VISUALIZERS` and `make` in `app/src-tauri/src/stage/renderer.rs`. The name is the scene's ID in the page. Implement `set_level` too, so it can draw less when the computer is busy.

## Staying on time

`crates/visualizer/src/pace.rs` decides how much every visualizer draws, native or not. It aims for one frame per refresh of the display the window is on, at no more than the display's real pixels.

### Finding the limits

`overtone_underlay::Display` asks macOS for the display's highest refresh rate and its real size. The real size matters because the settings that fit more on screen make macOS draw a larger picture and shrink it. On a 2560×1664 MacBook Air set to "More Space", windows have 3420×2224 pixels, and a third more detail along each side than the display can show would be wasted.

The app looks again once a second while a visualizer shows. That takes a fifth of a millisecond and covers every way the answer can change: moving the window, choosing another resolution, or plugging in a display. In Low Power Mode, or when the Mac is hot, the target is 60 Hz at most, as macOS does itself.

### Measuring

With vsync, the time between frames is the same whether the GPU is half idle or almost full, so it shows when frames are late but not whether there is room for more. `clock.rs` measures the GPU's own time with timestamps around each frame. Two traps on Metal:

- A pass with no work in it never writes its timestamp.
- Copying the timestamps in the same submission as the frame returns old values, because Metal doesn't make the copy wait. They are copied with a later frame, once the GPU reports this one done.

A GPU without timestamps, and the page's WebGL, fall back to the time between frames. Frames are ignored for 1.5 seconds after a resize, a covered window, a gap of a quarter second, or a change of quality.

### Deciding

| | Step down | Step up |
| --- | --- | --- |
| **When** | For a second, frames take over 95% of their time, or over 4% are late on a GPU that is at least 60% busy | For 5 seconds, the better quality would fill at most 75% |
| **How far** | Straight to the best quality that fills at most 90% | Straight to the best quality that fits |

- Having to step down again doubles the wait before the next step up, up to 160 seconds, and five quiet minutes halve it. Whatever the load does, changes get rarer instead of going back and forth.
- A GPU with little to do slows its clock, which makes its frames look more expensive than they are. After three times the normal wait, the policy therefore also tries a step that looks like a tight fit (up to 90%).
- Late frames on an idle GPU change nothing. Something else is holding them up, and drawing less wouldn't help.
- Without timestamps, it goes one step at a time, because it can't tell how far to go.
- Detail always goes before smoothness: a higher rate at the lowest quality beats a lower rate at full quality. Only when the lowest quality is still too slow does each frame stay up for two refreshes, or four on fast displays, but never at less than 24 frames a second. The stage shows the same frame again for the refreshes in between, so the motion stays even where missed frames would make it jerk. With the extra time, quality comes back up a step or two.

Particles has four quality steps. The fluid's grid never changes, because that would restart the fluid.

| Step | Picture | Particles | Fluid | GPU time per frame |
| --- | --- | --- | --- | --- |
| 1 | 100% | 1.5 million | 60 times a second | 15.5 ms |
| 2 | 90% | 1.1 million | 30 times a second | 11.1 ms |
| 3 | 75% | 675,000 | 30 times a second | 8.6 ms |
| 4 | 60% | 330,000 | 30 times a second | 6.8 ms |

These are the best of 8 interleaved runs of `capture --bench --steps N` at 2560×1720 on an M3 MacBook Air that was also busy with other GPU work, so only compare them with each other. Each is the fastest tenth of a run's frames.

On faster displays the fluid still moves 60 or 30 times a second, and its work is split evenly over the frames in between. The particles move in every frame.

### Hiding the changes

`Pace` slides from one quality to the next over about a second, so visualizers only have to draw what they are told.

- **Fewer particles:** a few leave in each frame, and the rest get brighter to match.
- **More particles:** each new one splits off from a random one already there, at the same age and speed. Starting them the normal way drew bright shells in the cloud. Splitting the same few over and over drew clumps.
- **Another size:** the first frame at a new size blends with the last one at the old size. The haze and bloom stay at full size, so the glow doesn't spread. The final pass enlarges the picture with a Catmull-Rom curve and adds film grain at the display's own size.

### Sharing it with the page

The page sends the times of its latest frames twice a second (`pace_visualizer`) and gets back how much to draw. That keeps one policy with one set of tests, at two small messages a second. The alternative was a second copy of the policy in TypeScript, sharing only its constants, and the two could drift apart.

The page's visualizers only change their resolution, or draw on every other animation frame. They aim for 60 frames a second at most, because WebKit doesn't give pages more than that by default, even on faster displays. Elsewhere than macOS and Android the app doesn't know the display's refresh rate yet and assumes 60 Hz.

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

- Check the pace on a 120 Hz display. It has only been measured on a 60 Hz one.
- Start the next session at the quality the last one settled on, if the first seconds turn out to stutter on slow computers.
- Ask Windows and Linux for the display's limits, once native visualizers run there.
- Try it on Windows and Linux, then remove the WebGL Particles. Nothing has run there yet, and the layers need their own version of `crates/underlay`.
