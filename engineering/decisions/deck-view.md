# The Quick Double deck view

A picture, drawn with wgpu, of two decks and a mixer whose controls move as the audio engine moves them during a Quick Double transition. It is a teaching tool. It is not a visualizer: it takes no music data, and it is not in the visualizer list, Shuffle, looks, or light transitions, so [the visualizer rules](../visualizers.md) don't apply to it.

## Where the positions come from

The audio crate owns them. `DeckTimeline` (`crates/audio/src/double/view.rs`) is built when a double is loaded and calls the same `evaluate_transition` and `deck_a_source` that the mixer calls, so bass ownership, solo, vocal ducking, loops, backspin, and brake need no second implementation. `PlaybackEngine::deck_view()` returns it with the live controls and the playback position, behind a mutex that the audio callback never takes.

The drawing thread asks once per frame. The position advances once per output buffer, so the thread extrapolates between updates and snaps on a jump of more than 50 ms. Knob and fader values follow with a 15 ms time constant, short enough that a 30 ms cut still shows; platters and loop lengths don't smooth. While paused the values are exact and the thread looks again every 33 ms, drawing only if the picture changed.

Output latency is not compensated, as nowhere else in playback does it: the position is the frames handed to the device. With Bluetooth output the picture leads the sound by the device's delay.

A platter angle is a function of the deck's read position at 33 1/3 rpm, Deck B's scaled by its stretch ratio, so seeking is exact. "Moving" means a control's value differs between 0.1 s before and after now, so a scrub to the middle of a fade lights that fader.

## Layout and labels

`overtone_visualizer::deck::layout` is the one source of truth. It is a pure function from a picture size to rectangles, named by deck and `DeckControl`, and it scales evenly, so the renderer calls it with device pixels and the page, through the `deck_layout` command, with CSS pixels. The page asks only when the size changes and lays HTML labels over the picture. Wide pictures have side margins, which `DeckLayout::margins` reports for captions to come.

## Drawing

One instanced quad per panel and control, each a signed distance field in `shaders/deck.wgsl` with a single key light. No textures and no new dependencies. It draws straight to the surface, in whatever format the stage has (SDR or extended range), and skips tint, held frames, pacing, and transitions.

GPU time at 2560 × 1440 on an M3, from `capture --deck PRESET --bench --size 2560x1440`, was a median of 1.4 ms (release build, filter sweep, loop roll and backspin, load average 6 to 9), with single frames up to 8 ms. The same tool writes stills: `capture --deck eq_blend --bar=-4,1 --size 1252x560 --out FILE.png`. A golden picture, `golden/deck.png`, covers a resting and a moving pose (see [golden images](golden-images.md)).

## Sharing the native stage

The Visualizer view and the deck view share one surface and are never visible together. Their requests can still arrive out of order, because each command runs on its own thread, so every show and hide carries a claim: a number from one counter in the page. `stage::owner::Arbiter` lets an older request neither take the stage back nor hide the other view's picture. The drawing thread holds one `Tenant` (nobody, visualizer, or deck). Handing the stage to the deck closes the visualizers' shelf as leaving the Visualizer does, so their state is kept, and stops any transition.

The page clears a window for the picture only after the first frame is up, as it does for visualizers, so a stale frame of the other view is never seen. Only the deck's rectangle is clear: a large box shadow paints the rest of Quick Double in the theme's background.

## Not offered

The phone layout and Android have no **Deck** button: at phone width the mixer's knobs would be too small to read. At the minimum window size, 840 × 560, Quick Double scrolls to bring the deck into view, so the waveforms are partly above the fold.
