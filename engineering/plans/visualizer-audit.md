# Visualizer audit

How Overtone's 15 visualizers measure up to the [visualizer guidelines](../visualizers.md), as of December 12, 2026. These are the recommendations as first made; the change that acts on them records the decisions.

**How it was done:** each visualizer was opened in the app on the same garage track and judged from a still in the middle of the first drop (the following breakdown for Tunnel), plus its source. Stills don't show motion, so check the **Rework** and **Remove** rows while watching a track before acting on them.

## Summary

| Visualizer | Recommendation | Why |
| --- | --- | --- |
| Pulsar | Keep | A standard-setter. Remove its small camera shake. |
| Black Hole | Keep | A standard-setter. |
| Particles | Keep | A standard-setter, with looks that change shape. |
| Oscilloscope | Keep | An honest instrument on a believable screen. Its looks already turn into each other. |
| Speaker | Keep | An honest instrument. Each driver follows its own band. |
| Ink | Rework (in progress) | A handful of separate blurry smears. Being rebuilt on the fluid simulation. |
| Tunnel | Rework | Strong depth and a clear kick reaction, drawn in flat neon outlines. |
| Cathedral | Rework | The strongest structure of the older ones, but bright stone fills the frame. |
| Fractal | Rework | Intricate and smooth, but flat, with the same weight from edge to edge. |
| Core | Remove, or rebuild as another subject | A sphere with a ring, which Pulsar now does far better. |
| Afterimage | Remove | Jagged lines cover the frame, with no subject to look at. |
| Lattice | Remove | A cloud of identical cubes. Particles' hypercube covers the idea. |
| Mosaic | Remove | Flat panes fill the frame, with no depth or darkness. |
| 8-Bit | Remove | Deliberately retro, so it contradicts the modern look. |
| Synthwave | Maintainer's choice | Also retro, but a well-composed scene with a clear subject. |

Following all of it leaves nine or ten visualizers instead of fifteen. Only Pulsar, Black Hole, and Particles separate kicks, claps, hats, downbeats, builds, and drops into events. Every other one reads shared levels, so a rework starts by moving it to `MusicEvents`.

## Reworks, in order

1. **Tunnel.** Keep the kick-driven flight. Rebuild the walls from real material on `HdrStage`: lit panels, haze, and light sources that pass by. Builds narrow it and drops open it into a large space.
2. **Cathedral.** Keep Martin's arches and the credit. Turn the light down so it enters through the windows as beams, and let claps, hats, and drops light different parts of the nave.
3. **Fractal.** Give it a center and depth, so you travel into it instead of looking at a surface.

## Small fixes

- **Pulsar's shake:** `PulsarMotion.shake` still jolts the camera by up to 0.7% of the picture after a kick or drop. Black Hole and Particles were built not to shake at all.
- **Two rules that meet in the music layer:** the older visualizers add a faint glow from the center, at most 10% of full brightness, when the drums return (`uRelease`). It falls off from the middle, so it isn't a full-screen flash, but it does sit on top of the scene. Drop it from each one as it's reworked.

## Credits to settle before a public release

- **Fractal:** its first look uses Kishimisu's well-known folding-rings technique, and the code names Kishimisu, but nothing in the app or the source says where it came from. Shadertoy shaders are non-commercial, share-alike (CC BY-NC-SA 3.0) unless their author says otherwise, and that isn't compatible with Overtone's GPL-3.0. Find out which version it was based on, then ask for permission, or rewrite that look during the rework. Credit Kishimisu either way.
- **Cathedral:** the source file and the changelog credit Martin, but the app doesn't. The [collection it comes from](https://github.com/projectM-visualizer/presets-cream-of-the-crop/blob/master/LICENSE.md) says most presets never had a license and treats them as public domain, which is an assumption rather than permission.

## Removing one

Take it out of `SCENES` and the engine, delete its shaders and tests, and say so in the changelog. Check what a saved choice of that visualizer falls back to, and pick a new default if Core goes.
