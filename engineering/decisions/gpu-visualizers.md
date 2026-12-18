# GPU visualizers in Rust with wgpu

**Status:** the app draws every visualizer with `crates/visualizer`, on macOS, Android, Windows, and Linux. The page has no WebGL and no three.js: it picks the visualizer, follows the track's bars, and shows the controls ([#131](https://github.com/JacksonFergusonDev/overtone/issues/131)). On Linux, Particles, Black Hole, and Ink were seen drawing under the page in an Ubuntu 24.04 arm64 VM, on X11 under Xvfb with llvmpipe, the software Vulkan driver, where they settled at 30 frames a second at 60% size. The Windows code compiles, but nobody has run it. Neither has been tried on a real GPU, and Linux not on Wayland (see [manual verification](../manual-verification.md#gpu-visualizers-on-windows-and-linux)).

## Decision

Draw demanding visualizers with [wgpu](https://wgpu.rs) compute shaders from Rust, starting with Particles. On macOS, show them in a native view behind the web page, so the page's controls stay on top.

The app's visualizers used to run in the web view through WebGL 2, which has no compute shaders. A fluid simulation needs them: it writes to 3D grids, and drawing more than a million particles is only fast when a shader can add light straight into the picture. Compute shaders give Particles:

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

Black Hole is a port of the page's former WebGL version (`blackHoleScene.ts`, `blackHoleShader.ts`, `blackHoleMotion.ts`, and `lightPaths.ts`, removed with the other WebGL fallbacks and still in Git history). The maintainer asked for the port so that all four of the best visualizers run the same way, even though Black Hole needs no compute shaders to look the way it does (see [Which visualizers belong in wgpu](#which-visualizers-belong-in-wgpu)). It kept the original's picture.

`black_hole/motion.rs` turns the music into the same numbers the page's motion class did, and its tests were the page's tests. `black_hole/paths.rs` solves the bent light paths once at startup into two half-float tables the GPU blends between. Each frame then runs:

1. **Gas** (`gas.wgsl`): for each pixel of a picture at most 1080 pixels on its short side, finds where its ray crosses the disk in the tables and adds up the gas around each crossing.
2. **Particles** (`dots.wgsl`): places each of the 344,000 particles of the five layers (motes, jets, flares, the drop's shell, and distant dust) where its bent light arrives.
3. **Picture** (`picture.wgsl`): enlarges the gas, adds the ring of light at the shadow's edge, and draws each particle as a soft square, as WebGL draws points.
4. **Glow and grade** (the shared bloom, `grade.wgsl`): adds the glow, bends the picture with the drop's wave, splits the colors at the edges, and develops it with the film curve.

Choices worth keeping:

- Each particle is placed once in a compute pass, and the four corners of its square read the result. Drawing squares straight from a vertex shader worked out every particle four times. On the M3 the two cost the same, because filling the small squares is what takes the time, but weaker GPUs do the arithmetic more slowly.
- The quality steps shrink the picture, the particle count, and the gas, whose short side follows the square root of the detail. The remaining particles get brighter to match.
- The noise volume is seeded the same way every time instead of from `Math.random`, so its pattern differs from the page's but repeats between runs.
- The shared bloom adds about twice the light of the page's, so the grade halves it. It is also a little tighter.
- The background gas and dust follow the mids alone. The singers are known natively now, since the track's music map has a vocal lane (see [Music data on the native stage](#music-data-on-the-native-stage)), but using them here is follow-up work.

## How Oscilloscope works

Oscilloscope is a port of the page's former WebGL version (`oscilloscopeScene.ts`, `oscilloscopeShader.ts`, and `oscilloscope.ts`, deleted in the same change and still in Git history). It is an instrument, so nothing in it reacts to the beat: the trace is the waveform, its four frequency bands, and five sine partials of the window (the strongest sine in each of five frequency zones, lowest first), and it needs no `MusicEvents` or `Levels`. It is the first visualizer to draw through the [rig](#the-rig), and its picture is the page's.

`oscilloscope/motion.rs` is the page's `OscilloscopeTrace` with its tests: it triggers on the first rising zero crossing, smooths the bands and partials, tracks how far each row swings from 0 V, and peels the bands apart once after each show. The partials come from the audio frame, so `Frame` gained `partials` (cycles, amplitude, and phase of each of five). Each frame runs these passes, all through the rig:

1. **Beam** (`beam.wgsl`, a rig light pass): draws the trace alone into an HDR picture, inside the curved glass. The waves are read from a storage buffer of floats, where the page packed them into an 8-bit texture. The core is far brighter than 1, and the bloom makes the halo.
2. **Glow** (`glow.wgsl`, a light pass with group 3 inputs): mixes the beam into the previous frame's glow at half the size, keeping `exp(-dt / 0.12)` of it, as the page's phosphor did. Two glow pictures swap each frame, with one input group for each way round. When the picture changes size, the old glow is drawn into the new one, so a steady note doesn't dim.
3. **Face** (`face.wgsl`, into the rig's picture): the glass, graticule lit by its amber lamp, bezel, the beam, and half of the glow.
4. **Bloom and grade** (the rig's bloom, `grade.wgsl`): adds the bloom, darkens the corners, and develops the picture with the rig's film look.

The three looks keep turning into each other rather than fading, by the same weights as the page (`variants`, turning over 1.2 s): the waveform peeled into four bands, each band as the sine of its zone with a fifth splitting out of the highs and the partials' sum drawn over the waveform, and one classic trace.

Choices worth keeping:

- The beam's smoothing kernel adds up to 1, so the sampled rows stand as tall as the analytic sines and the partial sum. The page's kernel added up to 0.72, which made the rows shorter than the sines drawn over them; `amp` is now 0.62 × 0.72, so the rows keep the height they had and the sines drop to match them.
- Rows are sampled by linear interpolation by hand, so there is no 8-bit quantisation in the trace, and the trace's samples map exactly to the screen from edge to edge instead of by half a texel.
- The beam is 0.0046 of the glass's half height wide, which is the same on-screen thickness whatever the picture's size above about 500 pixels on its short side, so a smaller picture under load only makes it softer. The quality steps shrink the picture (at most 1800 pixels on its short side, then enlarged), because the shader's cost is per pixel and the trace is cheap. It asks the stage for `pace::PIXELS`'s steps (down to half the picture) through `Visualizer::steps`, since the picture's size is its only lever; the default is `pace::NATIVE`, tuned on Particles.
- The page reset Oscilloscope every time you opened it. The stage keeps visualizers built, so `Visualizer::show` is called each time one takes the stage, and Oscilloscope clears its trace, replays the peel-out, and darkens the glass (keeping its look).
- The grain, the film look, and the bloom are the rig's, and the page's grade added the bloom at the same strength, so the picture matches without a tuned share.
- A light pass with group 3 inputs leaves group 2 as a gap in its pipeline layout (wgpu takes `None` there), so it sets no bind group for it.

Measured at 2560×1720 on an M3 MacBook Air with `capture --scene oscilloscope --bench`: 2.3 ms of GPU time for the bands, 2.8 ms for the sines, and 2.0 ms for the classic trace, in the fastest tenth of frames. That is well inside the 12 ms budget, so the step ladder only has to protect slow GPUs.

## How Fractal works

Fractal is a port of the page's former WebGL version (`kishimisuFractal.ts`, `fractalMotion.ts`, and its test, deleted in the same change and still in Git history). The maintainer considers its rework finished, so the port keeps the look. It is inspired by the shader art of Kishimisu, who is credited in the app, the changelog, and the source headers. Credit isn't permission: whether the first look's folding-rings technique can stay under Overtone's license is an [open item in the visualizer audit](../plans/visualizer-audit.md).

Fractal is one fragment shader that works out every pixel from the time and the music, so wgpu gives it nothing new to compute. It runs on the shared [rig](#the-rig) because the WebGL version drew HDR light, bloomed it, and graded it with `filmGrade`, which is what the rig is. `fractal/motion.rs` turns the music into the page's numbers, and its tests are the page's tests, with the new ones below. Each frame runs:

1. **Rings** (`rings.wgsl`, drawn with `Rig::light`): four layers of folded, tiled distance shapes make rings of light. Every look's shape weights are blended, so a change of look bends one pattern into the next. Kicks push the rings outward, claps flare along a sector, hats glint on the outer rings, a downbeat closes a ring in from the edge, and the drop sends out a shell.
2. **Bloom** (the rig's).
3. **Grade** (`grade.wgsl`, `Rig::grade`): splits the colors a little toward the edge, adds the bloom, dims the rim in a build, and develops the picture with the film look.

Choices worth keeping:

- Each kick's waveform shapes its ripple around the circle. The page uploaded them as a small texture; here they are a storage buffer, and the shader blends between neighboring samples itself.
- Hits swell in over a few frames (kicks 0.06 s, claps 0.08 s, hats 0.05 s, the drop's shell 0.15 s) instead of appearing at full strength in one, as [the guidelines](../visualizers.md) ask. Each swell reaches the page's full strength and then falls as the page's did, so peaks are as bright as before. The one difference from the page is those few frames of swell-in, where the page's hits appeared at once.
- Long sessions stay exact. The rings' phase is a 64-bit number in Rust, and the shader gets it wrapped to a turn (the waves repeat every turn, so nothing changes on screen). The spiral look's slide of the rings is sent wrapped at 1,000 radians, which shows as one step after about four hours of play at the usual flow. The rotation wraps at a full turn. A 32-bit phase would stall after about an hour, once a build's slow flow fell below its resolution.
- The page reset Fractal every time you opened it, so `show()` clears the hits, the downbeat ring, the drop, the bass swell, and the drained light, puts the size back, and finishes any change of look, as the page did. It keeps the look.
- Each ring layer is a function called four times, not a loop, because the derivative it uses (`fwidth`) must not sit inside a loop for Direct3D's FXC compiler. The kick loop doesn't use derivatives.
- The kick waveforms are uploaded only when a kick stores a new one.
- Fractal has more looks than the shared looks code covers, so `motion.rs` keeps its own eight shape sets and blends them over three seconds, as the page did. The page's next look is always the following one, which is also what the stage does.
- The shader never read the vocal level, so there was nothing to replace.
- The only way to draw less is a smaller picture (`set_level`), so Fractal asks for the picture-only quality steps (`pace::PIXELS`), which change the picture's size and nothing else: the rings cost the same on every pixel. The grade samples the picture with filtering, and rings narrower than a few pixels fade to their average, so a smaller picture stays calm. The picture is capped at 2,160 pixels on its short side, so a 5K display in fullscreen draws 3840×2160 and enlarges it, which the soft, filtered rings hide.
- The page's `fwidth` ring widths and moire guard are unchanged, so the rings stay smooth at any picture size.

## How Pulsar works

Pulsar is a port of the page's former WebGL version (`pulsarScene.ts`, `pulsarShader.ts`, `pulsarMotion.ts` with its test, and `hitHistory.ts`, deleted in the same change and still in Git history). It keeps the look and the musical behaviour but is not pixel for pixel the same picture. It runs on the shared [rig](#the-rig), like Fractal, because the WebGL version drew HDR light, bloomed it, and graded it with `filmGrade`.

Six layers of particles are placed each frame by the rig's compute pass from their seeds: the field lines of the star's magnetic dipole (105,000), the accretion disk (145,000), the beams (60,000), the quake plasma a snare throws off the crust (42,000), the shell of a drop (130,000), and the dust that sings with the vocal (14,000). That is the page's 496,000 particles. The quake and blast layers are placed and drawn only while a snare or a drop has them in flight. `pulsar/motion.rs` turns the music into the page's numbers (it is `pulsarMotion.ts` with its tests, plus the new ones) and reads the shared music events, levels, and music map from the `Moment` rather than keeping its own copies.

1. **Fog** (`fog.wgsl`, a rig light pass at a fixed low resolution, 22 ray steps): the haze the star glows through, tinted by the section's colors, thickened by dust and tension.
2. **Star** (`star.wgsl`, a light pass that reads the fog through group 3, drawn first into the rig's picture): the surface, its limb, the crust that cracks on a snare, and the spectrum written round the equator. Past the glow's reach the nine reads of the spectrum are skipped.
3. **Particles** (the six layers, additive, with depth of field).
4. **Bloom** (the rig's) and **grade** (`grade.wgsl`, `Rig::grade`): bends the picture away from the drop's front, splits the colors a little, darkens the edges in a build, and develops the picture with the film look.

Choices worth keeping:

- Colors are `beat.music.palette`, which already glides and leans toward the next section, so Pulsar does not ease them again. Bar timing is `beat.phase` and `beat.bar_seconds`, keeping the last bar length while the grid is lost, as `pulsarMotion.ts` did. The spin locks to the bar while there is a grid.
- Singing is `max(vocal * 0.85, mids * (1 - drive) * 0.6)`, as the page's shader had it, with the map's eased vocal level.
- Build-ups come from the shared events' tension, which includes the map's anticipation.
- Hits swell in over a few frames (`envelope`), as [the guidelines](../visualizers.md) ask.
- `show()` clears Pulsar's own hits, drop, flare, bass swell, energy, kick, and glints, as the page's reset did, and nothing shared: the events and levels belong to the stage's conductor.
- The spectrum is smoothed as the page's `damp` was (rising in 0.032 s, falling in 0.14 s). The star's turn is kept within one turn so it stays exact over long sessions.
- A kick's waveform is copied to the GPU only when a kick stores a new one, and the spectrum every frame.
- To draw less, the quality steps draw a share of every layer's particles (`Dots::set_shown`) and light each remaining particle more to keep the picture as bright. Taking the first particles of a layer thins it evenly only because every seed is drawn independently of its index. All layers shrink by one factor, so a count above what a layer can hold (`MAX_PARTICLES`) cannot happen. The picture and the fog also shrink on the slowest steps.
- The three looks (lighthouse, disk, magnetar) blend over 1.2 s, as the page's did.
- The shaders avoid writing through dynamic indexes into arrays and vectors, which Direct3D's FXC compiler rejects.

## Measurements

Apple M3, macOS 27.2.1, dev profile with optimized dependencies, December 12, 2026. Each is the best of three runs of 240 frames from 57 s into the same garage track, rendered offscreen as fast as possible.

| Visualizer | Picture | Time per frame |
| --- | --- | --- |
| wgpu Particles, 1.5 million particles, 96³ grid | 2560×1720 | 11.8 ms |
| wgpu Particles, 1.5 million particles, 96³ grid | 1280×860 | 9.1 ms |
| wgpu Particles, 500,000 particles, 64³ grid | 2560×1720 | 5.9 ms |
| WebGL Particles (since removed), 65,536 particles, in WKWebView | 1280×860 at 2x | 2.8 ms |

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

Pulsar, measured the same way on December 18, 2026, with the release profile (`cargo run --release`), at the default 496,000 particles, in the fastest tenth of frames. The machine was not checked to be idle, so repeat on an idle one before relying on small differences. The default step ladder (`pace::NATIVE`) thins the particles and shrinks the fog and picture, and Pulsar uses it:

| Pulsar | Picture | GPU time | Time per frame |
| --- | --- | --- | --- |
| Step 0 | 2560×1720 | 6.2 ms | 6.8 ms |
| Step 1 | 2560×1720 | 4.9 ms | 5.3 ms |
| Step 2 | 2560×1720 | 3.3 ms | 3.6 ms |
| Step 3 | 2560×1720 | 2.0 ms | 2.3 ms |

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
- **Pulsar, Oscilloscope, and Fractal:** yes, and all three have moved (see [How Pulsar works](#how-pulsar-works), [How Oscilloscope works](#how-oscilloscope-works), and [How Fractal works](#how-fractal-works)), at the maintainer's request, so that every visualizer runs in one place and the page could drop WebGL and three.js. They gain little from compute shaders on their own, so they move onto the shared [rig](#the-rig) and keep their pictures, with what wgpu adds (storage buffers, any number of passes, and a shared clock) used where it helps. Oscilloscope is the first to have moved (see [How Oscilloscope works](#how-oscilloscope-works)): its waveform lives in a storage buffer of floats and its afterglow is a ping-pong pass.
- **The retro visualizers:** no. They are drawn by a single fragment shader each, and the same shader would run on the same GPU and look the same.
- **New visualizers** built on fluids, flocks, cloth, or millions of particles: start them in `crates/visualizer`.

The fluid, lighting, bloom, film look, and music events in this crate can be shared, so each one costs less than the last. Ink reused the bloom, the passes (`gpu.rs`), the hits (`hits.rs`), the changes of look (`change.rs`), and the music events, and needed its own 2D fluid.

## The rig

`rig.rs` is the shared kit for visualizers that draw light in HDR, what WebGL's `HdrStage` was to the page's visualizers, so that each one ports shader by shader. A scene draws its light into one HDR picture, with full-screen passes and with particles; the rig blooms it; and the scene's grade turns picture and bloom into the frame. It holds:

- **Particles placed once per frame:** a scene writes `fn place(seed, index) -> Point`. A compute pass runs it once per particle and stores the result, and one shared pipeline draws a four-corner square per particle that adds a soft dot of light, widening to an even disc out of focus. Drawing straight from the vertex shader would run `place` for every corner, which weaker GPUs pay for, the reason Black Hole places its matter the same way. WebGL's points were capped at 64 px on many GPUs and vanished whole once their center left the screen; these are any size and fade out at the edge pixel by pixel.
- **Seeds and noise made the same way every time:** four numbers per particle, for up to 150,000 particles per layer, and the tiling 64³ volume of smooth noise that Black Hole also uses (`noise.rs`). WebGL drew both from `Math.random`, so every launch looked a little different.
- **Bloom with a share per level:** the same thirteen-tap downsample, with brightness-weighted taps on the first level so a single hot particle doesn't flicker, and tent upsampling that adds each level's share, as `HdrStage` had. The native visualizers' bloom (`gpu::Bloom`) is the same idea with weights on every level and fixed shares. The rig keeps its own so the ports keep their look; once they are settled, folding both into one bloom with these as settings is worth a try.
- **The film look:** the shared AgX (`screen.wgsl`) with WebGL's slightly flatter contrast and saturation, and grain that changes 24 times a second, as `filmGrade` had.

Shaders join `screen.wgsl` and `rig.wgsl` (group 0: seeds, noise, samplers, size, and clock), then the scene's own WGSL (group 1), then `dots_place.wgsl` for particles or `film.wgsl` for the grade (group 2: picture and bloom). A pass that reads what another drew, such as a fog drawn at low resolution, gets it in group 3 from a layout the scene makes. `rig.resolution` is the picture's size, so a pass into a smaller target works from `Corner.at`, not from pixel positions. Struct-valued `const`s are avoided, because Metal would need a global constructor it refuses.

## In the app

```text
VisualizerView.tsx ── nativeStage.ts ──IPC──> commands/stage.rs ──> stage/renderer.rs ──> overtone-visualizer
 controls, shuffle,    show, move, hide,                            render thread,         Stage, Particles, Ink
 bar counting          next look, beats, music map                  audio frames
```

- **Layers:** `crates/underlay` puts an empty `NSView` below the web view, and wgpu draws into it. While a native visualizer shows, the page clears its own background in that area. The window stays opaque and its `backgroundColor` matches the page's `--bg`, so it needs no private macOS API.
- **Layers on Windows:** `crates/underlay` adds a child window below the WebView2's window, and wgpu draws into it through DirectComposition (`Dx12SwapchainKind::DxgiFromVisual`) on Direct3D 12. Windows stacks DirectComposition content in the order of the child windows, so the web view stays on top. A plain swapchain on the child window would cover the page instead. The child window has no redirection bitmap and lets clicks through. The web view's background is made transparent when the stage starts.
- **Layers on Linux:** a native window can't sit behind the page there. On X11, a child window always covers what GTK draws into its parent, so the page's controls would disappear behind the picture. Instead `crates/underlay` moves the WebKitGTK view into a `gtk::Overlay`, above a `gtk::DrawingArea`, and the stage draws into a texture whose frames are copied back to memory (`Stage::open_offscreen` and the `Sink` trait) and painted there by cairo. That works the same on X11 and Wayland. GTK paints on its own frame clock and the stage waits for each frame to be painted before drawing the next, which keeps it at the display's pace, and a window that isn't painted counts as covered. The copy costs time: about 8 MB a frame at 1920×1080, which the pace pays for with a smaller picture on a slow computer. A Wayland subsurface could skip the copy there, at the price of a second path for X11.
- **Layers on Android:** `MainActivity` puts a `SurfaceView` below the web view, and `crates/underlay` passes its surface to wgpu's Vulkan backend. Android takes the surface away whenever the view is hidden or the app leaves the screen, and waits for the render thread to let go of it first. The GPU device and the built visualizer stay, so coming back is quick. Sizes come from the surface events, because Tauri's scale factor is always 1 on Android.
- **Unsafe code:** reaching the web view's native window needs `unsafe`, which the workspace forbids. `crates/underlay` is the second reviewed exception, after `crates/coreml`, and holds nothing else.
- **One reader for the audio:** reading an audio frame uses up the drum hits in it. Only the render thread reads frames. The page reads the playhead about seven times a second while a track plays and fills in between.
- **One place for timing:** the page counts bars and shuffles (`sceneDirector.ts`) and tells the renderer when to change looks. Shuffle skips native visualizers that can't start.
- **No gaps:** on macOS the app opens the GPU a second after launch and builds the selected visualizer, on a thread of its own. The others are built in parallel once the Visualizer opens, so the render thread can always answer at once. Elsewhere this happens the first time the Visualizer opens: Windows compiles shaders again on every launch (FXC keeps no cache), Linux would move the web view into its overlay while you use the app, and Android has no GPU device until the first surface exists. The one you ask for starts building at once rather than waiting behind the others. Built visualizers stay ready while the Visualizer is open, without their pictures (see [Memory](#memory)), so switching back to one draws its first frame within about 10 to 40 ms, and the one on screen keeps moving while the next one builds. macOS caches compiled shaders: on a busy M3, Ink took 4 s to build the first time and 0.2 s after that. See [Opening and switching](#opening-and-switching).
- **Switching:** the stage uses one of six transitions (`transition.rs`, `transition.wgsl`), chosen at random on each switch and never the same kind twice in a row. See [Transitions](#transitions).
- **Cost while hidden:** no drawing: the render thread sleeps until the page asks for a picture, and while another window covers Overtone, it checks ten times a second whether it can draw again. The memory it keeps is in [Memory](#memory).
- **If the GPU fails:** without a hardware GPU that can run the visualizers, the stage opens the system's software renderer (WARP on Windows, llvmpipe or lavapipe on Linux) and the pace draws fewer, smaller frames. If that fails too, or the GPU is lost, the page says which visualizer couldn't start and why, with a **Try again** button, instead of drawing nothing. A system without a native stage (iOS, or the page in a browser) says that the visualizer runs only in the app. The page has no copy of these visualizers to fall back to: keeping a second version of each in WebGL meant every change had to be made twice.

To add a visualizer, implement `Visualizer` in `crates/visualizer`, then add its name to `VISUALIZERS` and `make` in `app/src-tauri/src/stage/renderer.rs`. The name is the scene's ID in the page. Implement `set_level` too, so it can draw less when the computer is busy, and `rest`, so it frees its pictures when it is off screen.

## Music data on the native stage

The page's WebGL engine, now only in Git history, read the track's music map (`musicMap.ts`), the live beat state (`frame.ts`), the music events (`musicEvents.ts`), and section colors. The "Page's engine" column records what it used, so nothing gets lost. The native stage began with only the audio frame and the beat structure, so ports had to fall back (Pulsar's mids for vocals, its own bar tracker). It now gets everything a visualizer can use, from Rust. Music maps exist on every platform (Apple Music Understanding on macOS 27 and later, Overtone's own umxhq, YAMNet, and Beat This! analysis elsewhere), so the vocal lane is not an Apple-only feature.

| Data | Page's engine | Native stage | A visualizer can use it for |
| --- | --- | --- | --- |
| Instrument levels (vocal, drum, bass, other) from the map's activity curves | Yes (`uVocal`, `uDrums`, `uBassLine`, `uOther`, eased) | Yes: `BeatState.music.vocal`, `drums`, `bass`, `other`, eased the same | Singing, the rhythm section, and the rest each drive their own part |
| Section now and next (kind, energy, progress) | Section kind only, for palettes and the HUD | Yes: `music.section`, `music.next` | Look changes, section-specific behavior |
| Anticipation and release | Yes (`uAnticipation`, `uRelease`), though its last scenes drew none of those uniforms, the beat pulses, or the palette | Yes: `music.anticipation`, `music.release`. With a map only: without one both are 0 | A run-up that gathers and a landing on the downbeat after a section without drums and bass |
| Seconds and bars to the next section | Seconds, for the drop detector's pick-up; bars, for the HUD countdown | Yes: `music.seconds_to_next`, `bars_to_next`, and the shared events read them with a map | Counting in |
| Palette (primary, secondary, accent, intensity) | Yes (`uPrimary`, `uSecondary`, `uAccent`, from the section kind, leaning into the next) | Yes: `music.palette`, in linear light, gliding. The lean into the next section needs a map; without one the palette follows the beat structure's section alone | A scheme that follows the track instead of a fixed one |
| Bar phase, bar length, beat in bar, beat and downbeat pulses | Yes (`LiveBeatState`) | Yes: `BeatState.phase`, `bar_seconds`, `beat_in_bar`, `beat_pulse`, `downbeat_pulse` | Anything locked to the bar, with no bar tracker of its own |
| Bar number and section from the beat structure | Yes | Yes: `BeatState.bar`, `section` (unchanged) | The shared events and cadence |
| Music events (kick, snare, hat, downbeat, drop, drive, tension, bass pitch) | Yes, one set for the whole engine | One `MusicEvents` kept by the renderer's `Conductor` and passed to every visualizer in its `Moment`. With a map it uses the map's section, seconds to the next section, and raw anticipation (the tension target is the largest of the roll, the run-up, and the anticipation) | Warm across switches: a visualizer shown mid-drop no longer opens with drive and tension at zero |
| Tempo (`bpm`) | The beat structure's, in the HUD | Yes: `music.bpm` (the map's, else the beat structure's) | Tempo-scaled motion; drum and bass often reads at half |
| Normalized levels (`loudness`, `bass`, `mids`, `highs`) seeded from the track's audited loudness | Yes (`AudioLevelTracker`, one for the engine, seeded in `VisualizerView`) | One `Levels` in the `Conductor`, in the `Moment`, seeded from the stored loudness report (integrated loudness and range) even when the track has no map | Levels that are right from the first second and don't start cold after a switch |
| Short-term loudness and integrated loudness from the map | No (the page's levels come from the live audio) | Yes: `music.loudness_lufs`, `integrated_lufs` | A quiet passage that is quiet for the track, known a few seconds ahead of the audio meter |
| Frame fields the engine packs but `Frame` dropped: stereo level and peak, correlation, spectral flux and centroid, short-term loudness, per-mix kick and hat attack, and `ended` | Yes, the page parsed all of them | Yes: now `Frame.rms`, `peak`, `correlation`, `onset_flux`, `centroid`, `short_term_lufs`, `kick`, `hi_hat`, `ended`. (`Frame.partials`, the strongest sine in each of five frequency zones, came with Oscilloscope.) | Stereo width for Oscilloscope, brightness for color, a pitch ladder from the partials |
| Instrument spans, phrase and segment starts, per-section energy curve | No (the scrubber and Quick Double use them) | Not sent: `music.section.energy` carries the section's energy | Phrase starts could drive a look cadence, but `BarCadence` counts bars already |
| Key (`key_bpm.key`), BPM from tags and DJ apps | No | No | A key-to-hue mapping would be possible, but it is a library fact, not a moment in the track, so it isn't wired |
| Quality verdict, vibes, tags, DJ cue points, loops | No | No | Not music data the picture should follow. Vibes are the DJ's curation, which Overtone leaves to them |
| `variable_tempo` (the map's summary says the grid drifts), and the library's true peak (`true_peak_dbtp`) | No | No | Neither is a moment of the track. A drifting tempo could stop a visualizer from trusting `bar_seconds`, and a true peak could scale bloom, but nothing needs them yet |
| Quick Double's two-deck state (both decks' positions, the match, the stretch) | No: Quick Double has no visualizer, and pauses the library track while it is open | No | A visualizer of the mix would need its own frames for the second deck, which the audio engine doesn't pack |
| Artwork colors | No: the engine's colors come from the section palette alone | No | Nothing reads artwork today; an album-art palette would be a new feature |
| Drops and builds | Only as detected from the audio (`MusicEvents`) and as `anticipation` from section ends. The map has no drop list | As above: `MusicEvents.dropped`, `tension`, and `music.anticipation` | Already covered |

How it gets there:

- **The page says which track, Rust reads the rest.** `setNativeTrack(trackId, reload)` (`nativeStage.ts`, command `set_native_track`) names the playing track, or `null`. The page calls it again when the map object changes (a first analysis, or one refreshed from a paired Mac), with `reload` set; a show only asks Rust to keep what it has. The command first tells the renderer the track, which makes it forget any other track's map and loudness at once, then loads the stored map (`music_map::load_any`) and the loudness report (integrated loudness and range) from the library, and sends both tagged with the track. The renderer drops an answer for a track that is no longer playing. On a load error it sends none, then returns the error. It never starts an analysis. Calls are made in order, so a slow load can't land after the next track's. Beats still arrive through `setNativeBeats`.
- **One conductor per stage** (`music.rs`): `Conductor::step` runs once per drawn frame on the render thread, whichever visualizer is showing. It builds `BeatState` from the beat structure (bar phase and the rest, from the position alone, as `evaluateBeatState` does), adds the `MusicState` at the playhead (a port of `musicMap.ts`, with the page's tests), updates the shared `MusicEvents` and `Levels`, and eases the layers and palette. Seeks and track changes need nothing special: everything but the easing is a function of the position. A new map doesn't reset the eased layers, so they glide as the page's do. `Conductor::beat_at(position)` reads the same state for any position without stepping anything. After the last downbeat, `phase` and `bar_seconds` borrow the previous bar's length, so they must not be used to time a landing on a next downbeat.
- **What a visualizer reads:** `Visualizer::update(&mut self, dt, moment: &Moment)`, where `Moment { frame, beat, events, levels }` holds references. Visualizers keep no events or levels of their own: a switch changes who reads the conductor and nothing in it, and `show()` resets only a visualizer's own motion. Particles, Black Hole, Ink and Fractal read the shared events and levels with the same algorithms as before. Oscilloscope reads neither. Its picture is the signal alone.
- **No map yet:** `music.has_map` is false and the layers are 0. Sections, bars, and tempo come from the beat structure if there is one, but anticipation, release, and the palette's lean are 0, as on the page. The vocal fallback is always `max(vocal * 0.85, mids * (1 - drive) * 0.6)`, as Pulsar's shader has it, so it needs no check of `has_map`: with no map `vocal` is 0 and the mids term remains.
- **Pause:** pulses, layers, anticipation, and release settle to 0 over a few frames. The section stays known.

## Staying on time

`crates/visualizer/src/pace.rs` decides how much every visualizer draws. It aims for one frame per refresh of the display the window is on, at no more than the display's real pixels.

### Finding the limits

`overtone_underlay::Display` asks macOS for the display's highest refresh rate and its real size. The real size matters because the settings that fit more on screen make macOS draw a larger picture and shrink it. On a 2560×1664 MacBook Air set to "More Space", windows have 3420×2224 pixels, and a third more detail along each side than the display can show would be wasted.

The app looks again once a second while a visualizer shows. That takes a fifth of a millisecond and covers every way the answer can change: moving the window, choosing another resolution, or plugging in a display. In Low Power Mode, or when the Mac is hot, the target is 60 Hz at most, as macOS does itself.

### Measuring

With vsync, the time between frames is the same whether the GPU is half idle or almost full, so it shows when frames are late but not whether there is room for more. `clock.rs` measures the GPU's own time with timestamps around each frame. Two traps on Metal:

- A pass with no work in it never writes its timestamp.
- Copying the timestamps in the same submission as the frame returns old values, because Metal doesn't make the copy wait. They are copied with a later frame, once the GPU reports this one done.

A GPU without timestamps falls back to the time between frames. Frames are ignored for 1.5 seconds after a resize, a covered window, a gap of a quarter second, or a change of quality.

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

### Finding the limits on Windows and Linux

- **Windows:** the refresh rate of the monitor the window is on (`EnumDisplaySettingsW`), capped at 60 while battery saver is on. Windows scales by drawing larger, so every pixel of the window is a real one.
- **Linux:** the refresh rate GDK reports for the window's monitor, or 60 when it doesn't say. GTK 3 scales by whole numbers, so every pixel is a real one there too. There is no standard way to ask whether the system is saving power.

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

## Opening and switching

Measured on an M3 MacBook Air, December 17, 2026, with timings logged from the page and the render thread while a script opened the Visualizer and stepped through every visualizer twice. "Cold" moves the app's and WebKit's shader caches aside first.

| What | Before | After opening at launch |
| --- | --- | --- |
| Page frozen while the Visualizer opens (WebGL setup and shader compiling) | 115 to 160 ms, 860 ms cold | gone with WebGL; opening the page is not measured again yet |
| GPU device opened | on first visit, 21 to 141 ms | a second after launch (macOS) |
| Native visualizers built | on first visit, one at a time: 10 to 35 ms each warm, about 1 s cold | all three by 1.3 s after launch (macOS), in parallel; since then only the selected one, see [Memory](#memory) |
| First frame after switching to Black Hole (debug build) | 185 ms, rebuilt every time | 22 to 27 ms |
| First frame after switching to Particles or Ink | 24 to 31 ms | 5 to 6 ms |
| Page frozen while switching to a WebGL visualizer | 40 to 105 ms | gone: no visualizer uses WebGL |

Every switch between these visualizers, now all six, uses one of the transitions below with the old visualizer kept live. The shaders compile on a thread of their own once the stage opens, so the first switch waits for nothing; one made before they are ready is a plain cut. The old visualizer is drawn with the same `Moment` from the one `Conductor` as the new one, so the shared events and levels never reset on a switch, and `show()` runs only when a visualizer really takes the stage.

Beat analysis of the playing track ran during these runs without stalling the page. The first-frame times in this table are from before idle visualizers gave up their pictures, which adds up to a few tens of milliseconds ([Memory](#memory)).

## Transitions

A switch picks a wipe (straight, clock, or iris, with a crisp edge at a slight angle, as in the Star Wars films), a match transition (the new picture opens first where the old one is brightest, or the picture zooms into the old one's brightest point and out of the same point in the new one, after the Tintin films), dust, a film burn, a beat cut, or a datamosh.

- **Both pictures live.** The stage draws the visualizer you leave into one 8-bit texture and the one you chose into another, every frame, and `transition.wgsl` combines them as a function of the transition's progress alone. The old visualizer is updated and rendered through `Stage::draw_with`; the render thread passes it while `Stage::leaving` names it. Without it (a caller that uses `draw`), the transition runs from the last picture drawn at the switch. Like the old dissolve, the transitions work on graded pictures, so every visualizer gets them whatever its own grade.
- **No room for two.** Each visualizer's `Pace` keeps its last measured GPU frame time (from `clock.rs`). At the switch, `Stage::choose` adds the old visualizer's time, the arriving visualizer's (or the old one's, if it has not been seen), and the picked transition's cost (`Transitions::cost`, scaled by pixel count) and asks `Pace::fits` whether that stays under 90% of the frame, the governor's own step-down target, with the visualizer on screen drawing at full quality and rate. If not, it tries again with the old visualizer drawn small (its share of time taken from the visualizer's own lowest step in `steps()`), and if that still does not fit it picks a cheap transition (a wipe, the brightness match, or the cut) and draws the old one small. Drawn small means only fewer pixels, down to the visualizer's own lowest step, with its detail untouched so nothing in it pops; the visualizer's own upscale makes it soft, so the transition does no blur of its own. Nothing is frozen. The new visualizer's governor ignores the frames of a transition, as it does any switch (`disturb`).
- **Timing.** A switch you click starts at once and lasts a beat, or the fewest beats that reach the kind's shortest length. A switch made by Shuffle lasts a bar where that fits the kind's range. Without a beat grid, a transition lasts a fixed length: 0.9 s for a wipe, 1.2 s for a match, 1.4 s for dust and a film burn, 1.5 s for a datamosh. The beat cut lasts until its cut plus half a second, in which the new picture comes out of black: in Shuffle it cuts at once, on the downbeat that the switch waited for. A click cuts on the next downbeat or beat if one is within a quarter of a second, and otherwise at once. Lengths are in `transition/timing.rs`. **Flashes.** Nothing turns white or brighter than the two pictures: white glare was jarring against visualizers that are mostly black, so the zoom, the film burn, and the cut go through black instead. Those three and the iris darken the whole picture for a moment and are rationed (`transition::flashes`, `Transitions::allowed`): never within 2 seconds of the start of another, never on a switch that interrupts a transition, and never when the page reports `prefers-reduced-motion` (passed as `reduced_motion` with each `show_native_visualizer`), so nothing exceeds three general flashes a second.
- **Shuffle waits for the downbeat.** The page tells Rust that Shuffle picked the visualizer: `show_native_visualizer` takes an optional `shuffled` flag, absent for every other caller, which is `false`. Choosing the Shuffle button yourself is a click, not a shuffle. The render thread keeps drawing the old visualizer until the bar counter of the playhead (from the player's position, not the audio frame, so no drum hits are used up) turns over, which is the next downbeat. It gives up after two bars, and does not wait without a beat grid or while the music is paused. `Wait` in `timing.rs` holds that logic.
- **Switching during a transition.** A new switch freezes what is on screen by drawing the running transition once into a new texture, and starts from it. Because every transition depends only on its progress, this has no jump. That one frozen picture is not live (the stage's `leaving` then names no one, so the old visualizer is not drawn over it), and it is the one case where half the screen stops moving, for the length of the next transition. Asking again for the visualizer that is already arriving leaves the transition alone. The old visualizer keeps its pictures while a transition draws it.
- **What it holds.** Two screen-sized 8-bit pictures while a transition lasts. When it ends, they are kept for the next transition, and dropped when the stage rests or resizes. The datamosh adds a copy of the new picture from the frame before and a motion texture of one texel per 32 pixels. Dust holds nothing extra: each particle is placed in the vertex shader from its number and one load of the old picture, one particle per 3 pixels, never more than 700,000. Hiding, resizing, or following another visualizer ends a transition. The shaders compile on a thread of their own, started when the stage opens (`Stage::warm`), so no render or drawing thread waits for them; a switch before they are ready is a plain cut.
- **How each works.** The wipes are a signed distance to an edge, antialiased over 1.5 pixels. The match transition thresholds the old picture's brightness against a level that sweeps from its brightest value to black, softened and roughened with noise, with a compute pass that finds the old picture's centre of brightness once at the start. Dust places one particle per 3 pixels in its vertex shader, in the colour of the old picture at that spot, releases them in a sweep along the wind broken up by noise, and draws them as additive strips. The film burn measures distance from one corner with a ragged edge, browns and chars the old picture ahead of the edge, draws a thin broken line of embers along it, and brings the new one up out of black. The datamosh estimates motion for each 32-pixel block from the new picture and the one before it (Lucas and Kanade, plus a brightness gradient for pictures that hardly move), and uses it to drive the old picture's pixels: blocks of three sizes come loose one by one and melt through sine whirls, trailing five echoes whose hues turn the further they get. The old colours then take on the new picture's light and dark, and patches of blocks snap to the new picture, which starts out warped and hue-shifted and unwinds. The whirls are sines because noise there took 13 ms.

Measured at 2560×1720 on this Mac (an M-series GPU), December 18, 2026, as the GPU time of a whole frame from `clock.rs` with two trivial visualizers, so only the differences between rows mean anything: a frame with no transition took about 2.0 ms (the clear and the copy back to memory, which the window doesn't do). The datamosh was measured again after it was reworked the same day, with the app running beside it, so its figures are rough and high. Run it again with `cargo test -p overtone-visualizer --lib cost --release -- --ignored --nocapture`.

| Transition | At 25% | At 50% | At 75% | Both live, old one small, at 50% |
| --- | --- | --- | --- | --- |
| Wipe, straight | 0.5 ms | 0.2 ms | 0.1 ms | 0.1 ms |
| Wipe, clock | 0.1 ms | 0.1 ms | 0.1 ms | 0.1 ms |
| Wipe, iris | 0.1 ms | 0.1 ms | 0.2 ms | 0.1 ms |
| Match, brightness | 0.3 ms | 0.3 ms | 0.3 ms | 0.3 ms |
| Match, zoom | 0.6 ms | 2.2 ms | 2.2 ms | 2.1 ms |
| Dust | 6.3 ms | 6.3 ms | 5.5 ms | 10.2 ms |
| Film burn | 1.0 ms | 1.1 ms | 1.4 ms | 1.4 ms |
| Beat cut | 0.5 ms | 0.1 ms | 0.1 ms | 0.1 ms |
| Datamosh | 3 to 5 ms | 3 to 5 ms | 5 to 8 ms | 3 to 5 ms |

The film burn's uneven edge depends only on the picture and the seed, so it is drawn once into a texture a quarter of the size on the first frame (`burn_noise`); that took the burn from 3.8 ms to about 1.1 ms (measured by removing the noise: 0.96 ms, so the bake got nearly all of it). The "old one small" column now costs the same as the others, since shrinking the old visualizer is done by the visualizer itself and the transition samples it with the same single tap. `Transitions::cost` uses a round number from each row, scaled by pixel count, to decide at the switch whether a transition fits.

These add to the two visualizers' own cost. The fit check (`Stage::choose`) uses each visualizer's own measured frame time and its own lowest step, so it needs no per-visualizer figures; the visualizer being left keeps its pictures until the transition ends. Dust and the zoom cost the most; the dust's particles are the first thing to trim on a slower GPU, with a wider spacing. They have only been measured on one Mac, and on a 60 Hz display. The first column group was measured on December 18, 2026 after the review changes (the dust is now placed in its vertex shader from one texture load per particle, with no buffer or compute pass, and the datamosh uses 32-pixel blocks); the clear and copy back no longer show in the baseline.

## Memory

Pictures sized to the window are most of what a visualizer holds, so only the visualizers being drawn have them (`Visualizer::rest`, `stage/shelf.rs`):

- **Open:** every visualizer stays built, so that switching is quick. Those off screen rest without pictures. The one a transition leaves rests when the transition ends.
- **Closed:** every picture is freed at once. A minute later (`LINGER`) all but the visualizer asked for last are dropped, so opening the Visualizer again is quick. The minute is there so that a look at the Library doesn't cost building them all again, which takes longest on Windows.
- **At launch, on macOS:** only the selected visualizer is built. The others are built on threads of their own once the first picture is up.
- **On Android:** each is built when it is first asked for, since phones have less memory. All pictures are freed when the system takes the surface away.

Nothing is drawn after hiding, and wgpu frees memory only as later work finishes, so the render thread waits for the GPU once after letting go (`release`).

What each visualizer adds to the process on an M3 MacBook Air with 16 GB, at 2560×1720, December 18, 2026, from `cargo run --release -p overtone-visualizer --example memory -- SCENE`. Memory is what `footprint` counts, the GPU's included, less the 8 MB of an empty process. Times run to the first finished frame, with macOS's shader cache warm, over two runs or more.

| Visualizer | Drawing | Resting | Dropped | First frame after resting | First frame after dropping | Ordinary frame |
| --- | --- | --- | --- | --- | --- | --- |
| Particles | 225 MB | 115 MB | 26 to 29 MB | 41 to 42 ms | 34 to 40 ms | 13 to 23 ms |
| Black Hole | 118 MB | 38 MB | 32 MB | 21 to 31 ms | 42 to 61 ms | 7 ms |
| Ink | 99 MB | 53 MB | 26 to 28 MB | 16 to 27 ms | 28 to 40 ms | 7 to 8 ms |
| Oscilloscope | 184 MB | 35 MB | 68 MB | 12 to 13 ms | 17 to 22 ms | 3 ms |
| Fractal | 123 MB | 32 MB | 61 MB | 18 ms | 23 to 29 ms | 4 ms |
| Pulsar | 141 MB | 45 MB | 66 MB | 18 to 27 ms | 34 to 43 ms | 6 ms |
| All six | 687 MB | 193 MB | 46 MB | 74 to 80 ms | 142 to 152 ms | |

- Ink keeps its tank, about 25 MB, while it rests. Its ink takes a while to build up, and would be gone each time you came back.
- Dropping one doesn't give everything back: the driver keeps some, and for three of the six more was counted after dropping than while resting.
- The rebuild times hold only where the system caches shaders. With that cache cold, building took 0.2 to 1.3 s each, and Windows compiles again on every launch. That is why visualizers rest rather than being dropped while the Visualizer is open.

## Crates considered

Surveyed December 18, 2026, against wgpu 31. None is adopted.

- **`naga_oil` 0.23, `wgsl_bindgen` 0.23, and `wgpu-profiler` 0.28** need naga or wgpu 30, and `naga_oil` is archived.
- **`wesl` 0.6** (imports and conditions for WGSL) and **`wgsl_to_wgpu` 0.20** (typed bind groups from shaders) do work with it. They would replace the `shader!` macro and hand-written bind groups, which work and are tested. Worth a spike if shared shader code grows, checking that FXC still accepts what they write.
- **Sharing targets between visualizers** needs no crate. wgpu's transient attachments don't apply, since later passes read the pictures.
- **wgpu's `PipelineCache`** works only on Vulkan, so it could help Android start faster.
- **DXC instead of FXC** is an option of wgpu's on Windows (`Dx12Compiler`). It means shipping two DLLs or linking DXC in, and needs a real Windows GPU to judge.

## Still to do

- Share each rig's seeds (2.4 MB) and noise (256 KB) between visualizers, and look at what Particles holds besides its pictures (115 MB at rest), if memory matters more later.
- Measure the transitions on a Windows and a Linux GPU, and with real visualizers rather than clears, to see how often the old visualizer has to be drawn small. Consider a half-resolution datamosh if it shows up on a slower GPU.
- Check the pace on a 120 Hz display. It has only been measured on a 60 Hz one.
- Start the next session at the quality the last one settled on, if the first seconds turn out to stutter on slow computers.
- Try Particles, Ink, and Black Hole on real Windows and Linux GPUs, on DirectX 12 and Vulkan, at several DPI scales ([manual verification](../manual-verification.md#gpu-visualizers-on-windows-and-linux)).
- Copy frames back on Linux in a pipeline of two buffers instead of waiting for each, if the copy shows up in the frame time.
- On Windows, consider DXC instead of FXC (the default) if a shader is slow to compile or fails there.
