# The Quick Double deck view

A picture, drawn with wgpu, of two decks and a mixer whose controls move as the audio engine moves them during a Quick Double transition. It is a teaching tool. It is not a visualizer: it takes no music data, and it is not in the visualizer list, Shuffle, looks, or light transitions, so [the visualizer rules](../visualizers.md) don't apply to it.

## Where the positions come from

The audio crate owns them. `DeckTimeline` (`crates/audio/src/double/view.rs`) is built when a double is loaded and calls the same `evaluate_transition` and `deck_a_source` that the mixer calls, so bass ownership, solo, vocal ducking, loops, backspin, and brake need no second implementation. `PlaybackEngine::deck_view()` returns it with the live controls and the playback position, behind a mutex that the audio callback never takes.

The drawing thread asks once per frame. The position advances once per output buffer, up to about 85 ms apart, so the thread extrapolates from the last new report for up to 150 ms and then holds. Only a new report can show a seek: one behind the last, or more than 50 ms ahead of the extrapolation. Between seeks the time shown never goes back. Knob and fader values follow with a 15 ms time constant, short enough that a 30 ms cut still shows; platters and loop lengths don't smooth.

While paused the values are exact and the thread sleeps until a message wakes it. `PlaybackEngine::on_deck_change` sends one after the engine applies any command, so a seek, a solo, or a new preset shows at once and nothing polls. A resize or a display change wakes it too, and 100 ms after a pause it looks once more, for the callback that was still in flight.

Output latency is not compensated, as nowhere else in playback does it: the position is the frames handed to the device. With Bluetooth output the picture leads the sound by the device's delay.

A platter angle is a function of the deck's read position at 33 1/3 rpm, Deck B's scaled by its stretch ratio, so seeking is exact. "Moving" means a control's value differs between 0.1 s before and after now, so a scrub to the middle of a fade lights that fader.

## Layout and labels

`overtone_visualizer::deck::layout` is the one source of truth. It is a pure function from a picture size, and whether captions are on, to rectangles, named by deck and `DeckControl`, and it scales evenly, so the renderer calls it with device pixels and the page, through the `deck_layout` command, with CSS pixels. The page asks only when the size changes and lays HTML labels over the picture; their boxes are at least 11 px tall in the smallest window. `DeckLayout::margins` reports room for captions to come: the side margins of a wide picture, or, with captions on, a strip below the hardware where the sides are narrower than 260 layout units. Captions are off, and nothing turns them on yet.

## Drawing

One instanced quad per panel and control, each a signed distance field in `shaders/deck.wgsl` with a single key light. No textures and no new dependencies. It draws straight to the surface, in whatever format the stage has (SDR or extended range), and skips tint, held frames, pacing, and transitions.

GPU time at 2560 × 1440 on an M3, from `capture --deck PRESET --bench --size 2560x1440`, was a median of 1.4 ms (release build, filter sweep, loop roll and backspin, load average 6 to 9), with single frames up to 8 ms. The same tool writes stills: `capture --deck eq_blend --bar=-4,1 --size 1252x560 --out FILE.png`. A golden picture, `golden/deck.png`, covers a resting and a moving pose (see [golden images](golden-images.md)).

## Sharing the native stage

The Visualizer view and the deck view share one surface and are never visible together. Their requests can still arrive out of order, because each command runs on its own thread, so every show, move, and hide carries a claim: a number from one counter in the page. The newest numbered place wins, and it is read again on the main thread as the surface is placed. `stage::owner::Arbiter` lets an older request neither take the stage back nor hide the other view's picture. The drawing thread holds one `Tenant` (nobody, visualizer, or deck). Handing the stage to the deck closes the visualizers' shelf as leaving the Visualizer does, so their state is kept, and stops any transition.

The page clears a window for the picture only after the first frame is up, as it does for visualizers, so a stale frame of the other view is never seen. Only the deck's rectangle is clear: a large box shadow paints the rest of Quick Double in the theme's background.

## Not offered

The phone layout and Android have no **Deck** button: at phone width the mixer's knobs would be too small to read.

## Short windows

The full controls and the deck don't both fit in a short window: at 840 × 560 they were 889 px in a 534 px view. With the deck open in a window no taller than 791 px, or no taller than 914 px and no wider than 1100 px, the view folds up: a one-row header, deck cards with only the badge, title, and waveform, and one transport row with the presets in a list. Everything else moves into **Tune**, which opens over the deck and scrolls. At 840 × 560 the header is 39 px, the two cards 142 px, the transport 44 px, and the deck 296 px, with no scrolling. At 1280 × 800 the full layout fits and stays. The thresholds were measured in Chrome with the development mock; a longer header, such as with an error banner, makes the view scroll.
