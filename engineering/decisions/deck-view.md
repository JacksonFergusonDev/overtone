# The Quick Double deck view

A picture, drawn with wgpu, of two decks and a mixer whose controls move as the audio engine moves them during a Quick Double transition. It is a teaching tool. It is not a visualizer: it takes no music data, and it is not in the visualizer list, Shuffle, looks, or light transitions, so [the visualizer rules](../visualizers.md) don't apply to it.

## Where the positions come from

The audio crate owns them. `DeckTimeline` (`crates/audio/src/double/view.rs`) is built when a double is loaded and calls the same `evaluate_transition` and `deck_a_source` that the mixer calls, so bass ownership, solo, vocal ducking, loops, backspin, and brake need no second implementation. `PlaybackEngine::deck_view()` returns it with the live controls and the playback position, behind a mutex that the audio callback never takes.

The drawing thread asks once per frame. The position advances once per output buffer, up to about 85 ms apart, so the thread extrapolates from the last new report for up to 150 ms and then holds. Only a new report can show a seek: one behind the last, or more than 50 ms ahead of the extrapolation. Between seeks the time shown never goes back. Knob and fader values follow with a 15 ms time constant, short enough that a 30 ms cut still shows; platters and loop lengths don't smooth.

While paused the values are exact and the thread sleeps until a message wakes it. `PlaybackEngine::on_deck_change` sends one after the engine applies any command, so a seek, a solo, or a new preset shows at once and nothing polls. A resize or a display change wakes it too, and 100 ms after a pause it looks once more, for the callback that was still in flight.

Output latency is not compensated, as nowhere else in playback does it: the position is the frames handed to the device. With Bluetooth output the picture leads the sound by the device's delay.

A platter angle is a function of the deck's read position at 33 1/3 rpm, Deck B's scaled by its stretch ratio, so seeking is exact. "Moving" means a control's value differs between 0.1 s before and after now, so a scrub to the middle of a fade lights that fader.

## Layout and labels

`overtone_visualizer::deck::layout` is the one source of truth. It is a pure function from a picture size, and whether captions are on, to rectangles, named by deck and `DeckControl`, and it scales evenly, so the renderer calls it with device pixels and the page, through the `deck_layout` command, with CSS pixels. The page asks only when the size changes and lays HTML labels over the picture; their boxes are at least 11 px tall in the smallest window. `DeckLayout::margins` reports room for captions to come: the side margins of a wide picture, or, with captions on, a strip below the hardware where the sides are narrower than 260 layout units. The page passes whether captions are on to both `deck_layout` and `show_deck`, and the caption boxes go in those margins.

## Moves

A move is one thing a DJ would call one action on the controls: its kind, deck, the controls it turns, start and end bars from the drop, and start and end values. `deck_moves` (`crates/audio/src/double/moves.rs`) finds them by sampling the same evaluator the mixer uses every 1/128 of a bar and never looks at the preset's name, so **Tune** settings, a filter turned to zero, the bass owner, solo, and the anchors are right by construction. Two Lows trading places is one bass swap, two channel faders crossing or trading places is one crossfade or cut, Mid and High moving together is one move, and sends opening on both decks together are one move. The list takes no tempo: the evaluator is asked about a 300 s bar, so the 30 ms anti-click ramps fall between samples and a cut is one step. Sampled at real tempos, a cut could split into two moves. Only faders are split by speed, into a fade and a cut. A knob's angle follows gain by a square root, so its speed says more about the curve than the hand. Changes you can't hear are left out: a knob on a deck whose fader is down, and a platter that resets after its deck is gone. A test varies the settings and checks that every audible change is in a move and that no move names a still control. A move's kind, deck, and number among those make a stable identity.

Vocal ducking is not a move. It follows the vocal curves of the two tracks, so it would change with the audio and not the settings, and the list says so when it is on.

## Captions

The words are in one table typed by kind (`app/src/lib/deckCaptions.ts`), and vary only with what the move itself says: its deck, whether it happens before, on, or after the drop, and how far it goes. They describe controls and sound, never the tracks. Which captions show is computed for the whole timeline at once, so a seek and playing to the same place agree. A caption appears a bar before its move and stays at least 1.5 s, at most two show, each keeps its side while it shows, and when more compete the newest and most instructive win. A caption that gave up its place only comes back to the same side. Where four moves share the same bars, as on Deck A in **Echo Wash** or the Mid and High turns under an **EQ Blend** swap, some are only in the list. The words that speak of a fader closing are used only when the list shows it closing.

The captions are HTML with SVG lines over the picture. Their places come from the Rust layout's rectangles (`app/src/lib/captionLayout.ts`): below the hardware in a narrow view, beside it in a wide one. A line runs along a clear band and then down a gap between columns, so it covers no knob. One that would cross the other caption's line is left out, and the numbered ring on the control ties the two together. Nothing is announced to a screen reader as it changes; the list of moves is the accessible form.

## Stepping

Moves that start within a quarter bar of each other are one stop. Previous and next land a bar before a stop; Previous first returns to the current stop if you are more than half a bar into it. The stop you stepped to stays current until the next one starts, even while an earlier move plays in its lead, such as a loop roll before its cut. Otherwise the current stop is the last to have started. Loop and pause run in the page on a 20 ms timer over the engine's existing seek, so a loop's seam can be that much late, and pausing waits for the engine to pause and then seeks back to the exact start of the move. A jump further than the time that passed counts as a seek, so the 1 s timers of a hidden window still work, though a loop there can run up to 1 s late, and stop instead of repeating if it ends at the timeline's end. A seek by hand or a change to the moves ends a loop.

## Leaving a move out

**Without this move** replays a transition with one move not made. The skipped move is `DoubleLiveControls::without` (kind, deck, and number among those). It exists only in the live controls: saved transitions, blocks, and the planner never see it. `skip::held` (`crates/audio/src/double/skip.rs`) is the one place that says what leaving a move out means, in one exhaustive match:

| Move | What is held | From |
| --- | --- | --- |
| Bass swap | Both Lows at noon | The move before on the same control, or the start |
| Low, Mid, High turned down or back | The knob where it was before the move | Just before the move |
| Low-pass or high-pass, either direction | The filter at noon | The move before on the filter, or the start |
| Echo throw, reverb wash | That send at zero, on both decks for a joint move | The move before on that send, or the start |
| Backspin, brake, loop roll | The platter playing on at normal speed | The move before on the platter, or the start |
| Deck A fader down or cut | The fader where it was | Just before the move |
| Deck B fader down or cut, fader up, crossfade, cut | Nothing: not offered, since the new track would never arrive |  |

A hold ends where the next move on the same control starts, and covers no other control. A move that would hold nothing is not offered, and neither is one you couldn't hear. Vocal ducking is decided from the faders as the transition has them, so leaving a move out never starts or stops a duck, and a held Mid keeps the duck's dip.

`LiveMix` resolves the identity to at most two holds when the controls are set, on the control thread, and is `Copy`, so applying them allocates nothing. The mixer and the deck view both evaluate through it. If the changed controls no longer make the move, `without` is cleared and the page says so, and no other move is skipped in its place. Putting a move back or taking it out while playing goes through the gain, EQ, filter, and send smoothing and Deck A's source crossfade, which tests check with a tone at 44.1 and 48 kHz.

### Whether you would hear it

`audible::compare` (`crates/audio/src/double/audible.rs`) runs on the control thread with the list of moves and renders nothing. For each deck it takes fader × isolator gain × filter magnitude at 55, 150, 1,000, 5,000, and 9,000 Hz, from the same formulas as the DSP, and for sends the send level after EQ and filter. Over the move with a bar either side it finds the difference between the transition with and without the hold, relative to the whole mix at that frequency (never less than one deck at -10 dB), since the rest of the mix masks it. A platter or loop that reads different audio differs by the whole deck. The move's figure is the largest difference that lasts half a beat:

| Figure | `DeckMove::compare` | In the page |
| --- | --- | --- |
| Below -18 dB (about 1 dB of level) | `too_quiet` | Not offered: **Too quiet to hear here** |
| -18 to -8 dB (about 3 dB of level) | `subtle` | Offered, with **It can be subtle.** |
| -8 dB and up | `clear` | Offered, and preferred by `W` |

Moves the new track needs are `needed`. Both decks are assumed to have the same level at every frequency, so a verdict says nothing about the tracks. An echo or reverb counts by what is sent into it: its tail renders quieter (-19 to -27 dB for the subtle defaults), but is heard in the gaps between hits. A test renders tones through the mixer with and without each hold, and checks the band levels, or for sends, platter, and loop the added signal, against the verdicts with 3.5 dB to spare.

A bass swap also reports `lone_bass` when the two basslines are never both within -12 dB at 55 Hz with it left out, as in **Filter Sweep**, where the high-pass has already removed Deck A's. The caption then names the one bassline you hear move, not a clash.

Each `DeckMove` carries its holds, so the page draws the waveform overlay with the move left out by applying them to its own evaluation, with none of the rules written twice. A move that holds nothing there is how the page knows not to offer it.

The page keeps the move out only while you can see that it is out: it loops the move, keeps its caption up, and restores the transition on anything that moves you away (another move, the end of the loop, a seek, a change to the controls or tracks, closing the deck, saving, playing a library track, or leaving Quick Double).

## Drawing

One instanced quad per panel and control, each a signed distance field in `shaders/deck.wgsl` with a single key light. No textures and no new dependencies. It draws straight to the surface, in whatever format the stage has (SDR or extended range), and skips tint, held frames, pacing, and transitions.

GPU time at 2560 × 1440 on an M3, from `capture --deck PRESET --bench --size 2560x1440`, was a median of 1.4 ms (release build, filter sweep, loop roll and backspin, load average 6 to 9), with single frames up to 8 ms. The same tool writes stills: `capture --deck eq_blend --bar=-4,1 --size 1252x560 --out FILE.png`. A golden picture, `golden/deck.png`, covers a resting and a moving pose (see [golden images](golden-images.md)).

## Sharing the native stage

The Visualizer view and the deck view share one surface and are never visible together. Their requests can still arrive out of order, because each command runs on its own thread, so every show, move, and hide carries a claim: a number from one counter in the page. The newest numbered place wins, and it is read again on the main thread as the surface is placed. `stage::owner::Arbiter` lets an older request neither take the stage back nor hide the other view's picture. The drawing thread holds one `Tenant` (nobody, visualizer, or deck). Handing the stage to the deck closes the visualizers' shelf as leaving the Visualizer does, so their state is kept, and stops any transition.

The page clears a window for the picture only after the first frame is up, as it does for visualizers, so a stale frame of the other view is never seen. Only the deck's rectangle is clear: a large box shadow paints the rest of Quick Double in the theme's background.

## Not offered

The phone layout and Android have no **Deck** button: at phone width the mixer's knobs would be too small to read.

## Short windows

The full controls and the deck don't both fit in a short window: at 840 × 560 they were 889 px in a 534 px view. With the deck open in a window no taller than 794 px, or no taller than 854 px and no wider than 1159 px, or no taller than 946 px and no wider than 1100 px, the view folds up: a one-row header, deck cards with only the badge, title, and waveform, and one transport row with the presets in a list. Everything else moves into **Tune**, which opens over the deck and scrolls. At 840 × 560 the header, the two cards (with 32 px waveforms), the transport, the row of stepping controls, and the deck with its caption strip (282 px) show with no scrolling. At 1280 × 800 the full layout fits and stays. The thresholds were measured in Chrome with the development mock; a longer header, such as with an error banner, makes the view scroll.
