# Artwork and key tint for the visualizers

**Status:** adopted as an opt-in: the **Cover tint** button in the Visualizer, off by default. The code is `crates/visualizer/src/tint.rs`.

## Design

- **Only technical facts.** The inputs are the artwork and the key. Nothing reads vibes or tags.
- **Every pixel leans the same way.** A spike tinted the section palette, but only **Pulsar** reads it, at 6 and 10 percent, so nothing visible changed. Instead the stage draws the visualizer aside and turns each pixel's hue in OKLab the short way round toward the target, keeping lightness and chroma. Every visualizer gets it with no change of its own.
- **Not one angle for the whole picture.** The first version measured the angle from a fixed cyan blue and turned every hue by it, so only colors near cyan blue moved toward the cover. An orange look moved away from both a red and an orange cover, in opposite directions. A test now checks that no color ends farther from the target than it started.
- **Quiet.** A hue turns by 25 degrees times the sine of its distance to the target. That is the most at a quarter of the wheel, and nothing at the target and at the hue opposite it, where the two ways round meet and a jump would show as a seam. The target is the artwork's dominant hue, which the key pulls a fifth of the way toward its own. Without a colored cover the key is the target. Grey artwork with no key gives no tint.
- **Nothing waits for the cover.** Reading and decoding it can take seconds on a sleeping drive, so it happens after the music map is sent, on its own, and only while the tint is on. Turning the tint on looks up the track that is playing. An answer for a track that has since ended is dropped.
- **Cost.** With the button off, or no hue for the track, there is no extra pass or texture. With it on, one full-screen pass and one full-size picture (about 17 MB at 2560x1720). The pass's GPU time was not measured.

## Crates against hand-written

Run on 89 cover images extracted from the tracks in `local/music` (embedded art, scaled to 600 px wide), each scaled to at most 64x64 first. Timings are the median of eleven runs, one at a time on a quiet machine (1-minute load average 1.75 to 1.82), where each run's figure is its median, 95th percentile, or maximum over the 89 images.

| | Hand-written | `kmeans_colors` 0.7.1 + `palette` 0.7.7 |
| --- | --- | --- |
| What it does | Median cut in OKLab, 8 boxes, score by population times chroma squared | Hamerly k-means (k=8) in Lab, centroids converted to OKLab, same scoring |
| Extract time, median | 0.19 ms (0.186 to 0.190) | 0.49 ms (0.49 to 0.53) |
| Extract time, p95 and max | 0.30 ms, 0.31 ms | 0.89 ms, 0.99 ms |
| Image decode and 64 px resize (common to both) | 2.9 ms median | 2.9 ms median |
| Release binary of the test program | 1,648,016 bytes | 1,669,728 bytes (21 KB more) |
| Dependency crates (normal edges) | 25 (the `image` tree) | 52 (adds 27) |
| Determinism | Yes | Yes with a fixed seed |
| Lines | about 90 for extraction, about 25 for OKLab | 0 for the algorithms |

The two agree on the dominant hue to within 1 degree at the median and within 20 degrees on 62 of 66 images that both gave a hue; they differ on which images count as colorless (23 against 18 of 89). Speed is irrelevant here (this runs once per track, off the render thread) and the size cost is small, so the deciding factor is dependency count and maintenance: `kmeans_colors` pulls in `palette` and its macro crates for a conversion that is 30 lines. `palette` 0.7.7 declares MSRV 1.71 and `kmeans_colors` 0.7.1 declares none, so neither is a toolchain problem. Prefer the hand-written module. `image` is already a workspace dependency, and decoding the embedded art is the only part that costs real time.
