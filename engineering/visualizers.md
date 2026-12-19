# Visualizer guidelines

What an Overtone visualizer is, and the rules every one of them follows. Read this before you add or change one. When a rule here is wrong, change it here instead of working around it in one visualizer.

Most rules come from the maintainer's reactions to earlier versions, and say so where the reason isn't obvious.

## Identity

**A visualizer is one real thing that the music acts on.** It's made of matter and light, it exists whether or not music is playing, and each part of the track does something different to it. You should be able to turn the sound off and still point at the kick, the bass, and the drop.

There are two kinds so far:

- **Worlds** are physical things you look into: a neutron star, a black hole, a cloud of dust. The music pushes on them, and they respond the way matter would. Pulsar, Black Hole, and Particles set the standard.
- **Instruments** show the sound itself, accurately, on a believable device: Oscilloscope draws the waveform and its four frequency bands. An instrument never shows something the signal doesn't contain.

**A new kind needs the maintainer's permission.** These two aren't meant to be the last, but don't build a visualizer that is neither until the maintainer says yes to its kind. Ask with:

1. A name for the kind, and one sentence on what its visualizers are.
2. Why the idea doesn't work as a World or an Instrument.
3. The first visualizer of that kind, and what the kick, the bass, a build, and a drop each do in it.
4. Any rule on this page it would break, and why.

Once it's approved, add the kind to the list above, with any exceptions it was given. Every other rule here still applies to it. Without that permission, a picture that is neither, such as a pattern that gets brighter with the volume, doesn't belong.

## Reacting to the music

- **Each element gets its own reaction.** Kicks, bass, claps and snares, hats, downbeats, builds, and drops each change a different part of the picture. One "energy" value driving everything makes every sound look the same.
- **Strong, but local.** A hit changes its own part of the scene and fades out before it reaches the rest. Kicks that shoved the whole Particles cloud outward flattened everything else that was going on, however good they looked alone.
- **Bass is sustained, drums are brief.** Bass swells, bends, and vibrates for as long as a note lasts. A drum hit rises fast and decays.
- **Nothing switches on in one frame.** Every hit swells in over a few frames and fades out (`envelope` in `levels.rs`). Light that appears at full strength at once looks jagged next to Particles and Ink, however quickly it fades. Black Hole and Pulsar taught this one.
- **Follow the music's energy.** Scale hits and steady glow by how loud and full the music is, so a quiet passage stays calm and a loud one stays readable. Pulsar once looked frantic in breakdowns and turned to a wash of light on drops.
- **Builds gather, drops release.** Matter pulls inward, drains, or tightens as tension grows, and the drop lets it all go. The wait is what makes the drop land, so start the build early and hold it.
- **The drop lands on the drop.** Hear it in the audio. Section labels arrive late, can be missing, and often call a drop a verse, so they only make the detector more willing (`MusicEvents`, `events.rs`).
- **Quiet passages are quiet.** Levels are relative to the track's own loudness, so a quiet master still moves. When playback pauses, the scene settles and never freezes mid-flash.
- **Never act on one long formula.** Waves and pulses travel from the moment they started. Anything driven by `time × level` jumps or runs backwards when the level changes.

## Composition

- **Give it structure.** The shape should be recognizable from a single still: a knot, a disk, field lines. Fluid or noise alone always drifts back to the same soft blob.
- **Leave darkness.** The subject sits in the middle against near black, with light coming from things in the scene. Controls stay readable over every visualizer without a backing.
- **Use depth.** Foreground, focus, and shadow make it a place. Flat patterns that fill the frame read as wallpaper.
- **Nothing shakes.** The camera glides, and the subject stays centered.
- **No full-screen flashes.** A drop's light comes from the thing that lit up, and falls off with distance.

## Looks and transitions

- **Looks differ in shape, not only color.** Each visualizer has at least three, and returning to one brings back a variation of it. Repetition was the first complaint about the old Pulsar.
- **Change by transforming, not by fading.** The same matter becomes the next shape: particles stream from one structure to the other, a waveform peels into its bands. You should never see two pictures on top of each other, or the old one dissolve. The one exception is switching from one visualizer to another, by you or by **Shuffle**: two visualizers share no matter, so the stage uses one of six transitions chosen at random, never the same twice in a row (`transition.rs`): a wipe with a crisp edge, a match transition that grows the new picture out of the old one's light, dust, a film burn, a beat cut, and a datamosh. Each is a deliberate effect with a start, a path, and an end, not a fade: the old visualizer keeps moving through it, none overlays two pictures at half strength, and none looks like a glitch. A transition lasts about a beat, or a bar in Shuffle, and ends on the new picture exactly. Transitions never turn white or brighter than their two pictures, which are mostly black: what covers a change is darkness (`no_transition_is_brighter_than_its_pictures` checks this). The four that go black for a moment (the iris, the zoom into the brightest point, the film burn, and the beat cut, `transition::flashes`) start at least two seconds apart, never start on top of another transition, and are left out when the page reports `prefers-reduced-motion`, so nothing exceeds three general flashes a second (WCAG 2.3.1). Adding one means adding a case in `transition.wgsl` that is a function of progress alone.
- **The path matters as much as the ends.** Keep structure visible all the way. Neighbors travel together, and the old pull fades exactly as the new one grows.
- **Change on the music.** A look changes when a section starts or every 8 or 16 bars within it (`BarCadence`), and never just before a drop.

## Picture quality

- **Modern film, not early computer graphics.** Work in HDR light, with bloom, a film curve, fine grain, depth of field, and motion blur. Avoid uniform neon outlines, flat fills, and colors clipped to pure hues.
- **Smooth before detailed.** Choppy motion, jagged edges, and crawling noise ruin a scene faster than a missing effect. Check edges and slow movement at full size, and anything that moves fast for gaps between frames.
- **Few colors at once.** A look has one palette with one accent. Mixing every hue turns to grey.
- **Full rate on the display it's on.** Budget 12 ms of GPU time at 2560×1720 on an M3, the cost of Particles. When a computer can't keep up, lower the detail, never the smoothness.

## Building one

- **Motion is separate from drawing.** A motion class turns events into positions and strengths, and tests cover it without a GPU.
- **Share the pipeline.** Build new visualizers in `crates/visualizer`. Draw HDR light through the [rig](decisions/gpu-visualizers.md#the-rig) (`rig.rs`), and use the music events (`events.rs`) and hits (`hits.rs`). Reach for compute shaders where the picture gains from them ([what benefits](decisions/gpu-visualizers.md#which-visualizers-belong-in-wgpu)).
- **One implementation for every system.** Scale quality down for weaker hardware instead of writing a fallback version. A wgpu visualizer has no WebGL copy: when the GPU fails, the page says so.
- **Credit the source.** A port or an adaptation names its author and links the project in the app (`credits.ts`), the changelog, and the source file, and follows its license. Ask authors who publish without a license, or write your own.
- **Try it on real tracks.** Use at least a house or garage track and a drum and bass track, each with a build and a drop, and look at stills and at motion. Add what only a person can judge to the [manual checklist](manual-verification.md).

## Before you call it finished

1. Is it a World, an Instrument, or a kind the maintainer approved?
2. With the sound off, can someone point at the kick, the bass, the clap, and the drop?
3. Is the shape recognizable from one still of each look?
4. Does anything shake, flash the whole frame, jump, or crawl?
5. Does it look different four minutes in?
6. Can you read the controls over its brightest moment?
7. Is it a subject that no other visualizer already has?

The [visualizer audit](plans/visualizer-audit.md) measures the current ones against this list.
