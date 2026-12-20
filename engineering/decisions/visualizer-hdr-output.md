# 10-bit and HDR (EDR) output for the native visualizers

**Status:** adopted as an opt-in on macOS: the **HDR** button in the Visualizer, off by default. Measured on an M3 (aarch64-apple-darwin, macOS 27, built-in display, 60 Hz, 2.0 EDR headroom).

## Verdict

- **10-bit (`Rgb10a2Unorm`) as a banding fix: reject.** The grade's film grain already dithers away the banding 8 bits would show.
- **EDR (`Rgba16Float` with `ExtendedSrgbLinear`): adopt.** It costs no measurable frame time, wgpu turns EDR on by itself, and the shared film curve needs one constant. Whether it looks better needs an EDR display and a person (see [manual verification](../manual-verification.md#visualizer-hdr)).

## How it ships

`agx_look` in `screen.wgsl` takes the `headroom` as a value that can change every frame: 1 on a standard surface, and on a 16-bit float one whatever the display can do right now, at most 2. Only light past 1 reaches into it. `Stage::set_hdr` changes the surface and the renderer rebuilds its visualizers, each with the look it had. The renderer turns it on only when the person asked and the display under the window has potential headroom.

**The picture follows the display's current headroom**, which shrinks as the screen gets brighter. Scaling to a fixed 2 would let the display clip red and green separately, which turns an orange core yellow. The renderer asks for the current headroom with the refresh rate, once a second while it draws, and the stage carries it to the grades in `pace::Level`. The picture goes up to a new value over about a second and down to it at once. **Ink** uses its own tone mapper, which keeps pigments' hues, and stays in standard range.

The spike's measurements follow. The tools it names (`present`, `CAPTURE_FORMAT`, `OVERTONE_SPIKE_GRADE`) are not committed.

## What the code already does

`stage.rs` opens the surface as `Bgra8UnormSrgb` (or `Rgba8UnormSrgb`) with `SurfaceColorSpace::Auto`, so the hardware encodes sRGB on store and the grade writes linear light in 0 to 1. The grade is AgX: nothing it writes is above 1.0, so there is no HDR to show today.

## Who turns EDR on

wgpu's Metal backend does (`wgpu-hal-31.0.1/src/metal/surface.rs`, `configure`): for any HDR color space (`SurfaceColorSpace::is_hdr`) it calls `setWantsExtendedDynamicRangeContent(true)` on the `CAMetalLayer` before it sets the layer's `colorspace`. `crates/underlay` does not need to touch the layer. I checked it on the real display too: `Surface::display_hdr_info().headroom.current` stays 1.0 while the `bgra8` path draws, and goes to 2.0 (the display's `potential`) while `rgba16f` with `extlinear` draws. That held in all five runs of each path, with 12 s between runs so the headroom could fall back.

What the Metal backend advertises on this machine:

| Format | Color spaces |
| --- | --- |
| `Bgra8UnormSrgb`, `Bgra8Unorm` | sRGB, Display P3, PassThrough |
| `Rgb10a2Unorm` | sRGB, Display P3, BT.2100 PQ, BT.2100 HLG, PassThrough |
| `Rgba16Float` | sRGB, extended sRGB (linear and encoded), Display P3 (plain and extended), PQ, HLG, PassThrough |

`Surface::display_hdr_info` on macOS needs the main thread (it reads `NSScreen`), and the stage draws on its own thread, so it logs a warning and returns `None` there. The underlay already polls the screen on the main thread for `Display::showing`; add `maximumExtendedDynamicRangeColorComponentValue` there and send it down with the refresh rate. Plain `current` is 1.0 until something is drawing in EDR, so gate on `potential > 1.0`.

## Frame time

Particles at 2560x1720 in a real, topmost window, Fifo, 12 s after a 3 s warm-up. Five runs of each, interleaved, one at a time on a quiet machine (1 minute load 1.7 to 3.8). GPU time is from `clock.rs`. Each number is the median of the five runs' means, with the lowest and highest run:

| Surface | Color space | Grade | GPU ms | Frame interval ms (mean, p99) |
| --- | --- | --- | --- | --- |
| `Bgra8UnormSrgb` | Auto | as shipped | 13.52 (13.39 to 13.57) | 16.667, 18.34 |
| `Rgb10a2Unorm` | Srgb | OETF in the shader | 13.55 (13.52 to 13.63) | 16.667, 18.35 |
| `Rgba16Float` | ExtendedSrgbLinear | as shipped, linear | 13.57 (13.49 to 13.62) | 16.667, 18.39 |
| `Rgba16Float` | ExtendedSrgbLinear | highlights to 2.0x | 13.57 (13.50 to 13.70) | 16.667, 18.45 |

The medians differ by at most 0.05 ms, less than the spread between runs of the same path. No frame went over 25 ms in any of the 20 runs. The window number is higher than the 11.9 ms `capture --bench` reports for the same visualizer. The likely reasons are that the GPU clocks differently at the display's pace and that it is shared with the compositor, but I didn't test either.

Memory (arithmetic, not measured): a drawable at 2560x1720 is 17.6 MB in 8 bits and 35.2 MB in `Rgba16Float`. Three drawables go from about 53 MB to about 106 MB. `Stage` also keeps a held frame and the transitions' pictures in `config.format`, so those would double too.

## Banding

The grade adds grain before the sRGB encode: `noise * (0.0025 + 0.02 * sqrt(graded) * (1 - graded))`, with noise in -0.5 to 0.5 (`particles/shaders/grade.wgsl`, `shaders/film.wgsl`). In the dark range that spans 6 to 11 codes peak to peak in 8 bits (linear 0.002 to 0.02).

- **A dark ramp** (linear 0 to 0.02 across 2560 px, arithmetic): without grain, 8-bit bands are 64.0 px wide and 10-bit bands 16.4 px wide. With the production grain, the mean run of one level is 1.15 px in 8 bits and 1.03 px in 10 bits. The grain removes the bands at either depth.
- **A real Particles frame** (`CAPTURE_FORMAT=rgba16f CAPTURE_ANALYSE=1 capture ... --at 62`, picture held at 16 bits, quantized on the CPU): RMS error against the 16-bit picture in the darkest range (luma code under 20) is 0.22 codes at 8 bits and 0.055 at 10 bits. Distinct levels in that range: 21 and 81. With grain off (`OVERTONE_SPIKE_GRADE=nograin`), runs along a row are 5.8 px at 8 bits and 4.4 px at 10 bits, because most of that range is flat black (nothing to band). Stretched 8x (`frame0-8bit-x8.png`, `frame0-10bit-x8.png`) I saw no contour lines in either, though that stretch saturates everything above code 32, so it only shows the darkest falloff.

Particles has almost no smooth dark gradient: the background is black and the bloom falls off under a speckle of particles. The visualizers with large soft gradients (Black Hole's disk glow, Fractal) were not checked and are the ones to look at if banding ever shows up.

## Risks and open questions

- **Flashing.** Brighter peaks make a flash brighter. `visualizers.md` already says no full-screen flashes; HDR peaks in glints would need to stay small and local, and `transition::flashes` was written for SDR.
- **Transitions and the held frame** blend and blit in `config.format`. They were not run on `Rgba16Float`, so how they behave there is unknown.
- **Other platforms.** Windows (DXGI scRGB) and Android have their own paths in wgpu and weren't tried. Keep this macOS-only and opt-in until they are.
- **The look.** What gets above 1.0 is an artistic choice (which hits, how far). The spike only proves it can be drawn.
- **Gamut.** `ExtendedSrgbLinear` keeps sRGB primaries. Display P3 would show more saturated colors, but the palettes would need converting.
