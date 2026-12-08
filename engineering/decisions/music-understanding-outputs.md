# Music Understanding: everything it returns

This is the full inventory of what `MusicUnderstandingSession` on macOS 27.2 gives back, measured on 8 tracks from `local/music` (UK garage, French house, drum and bass, dancehall, progressive house, disco house, and a slowed R&B edit), one of them analyzed twice. It is the reference for deciding what Overtone stores and shows. The decision about whether and how to use the framework is in [Apple on-device AI](apple-on-device-ai.md).

Reproduce with [music-understanding-raw.swift](../spikes/apple-ai/music-understanding-raw.swift) (dumps the full `Codable` result per track) and [characterize.py](../spikes/apple-ai/characterize.py) (the measurements below).

## In short

One `analyze()` call (3 to 5 s per track, about 75x realtime) returns:

- a beat grid with downbeats that follows tempo drift, plus one global BPM
- key ranges (one per track in this sample)
- a three-level, unlabeled, bar-aligned structure: sections, segments, phrases
- 20 Hz activity curves and on/off ranges for vocals, drums, bass, and other
- BS.1770 integrated loudness plus 10 Hz momentary and short-term curves
- pace ranges, which turn out to be "how often something changes", quantized to tempo fractions
- an undocumented `structurePredictions` block with the raw model outputs at 20 Hz

Results are deterministic: the same file analyzed twice gives identical output. The framework ships four Core ML models (DownbeatTracker, InstrumentActivityModel, KeyModel, StructuralFeaturesModel). There is no genre, mood, energy rating, section label, time signature, or stem audio.

## Documented outputs

Times come back as `CMTime` with timescale 44100, so they are sample-accurate at 44.1 kHz.

### Rhythm

| Field | What it is | Measured |
|---|---|---|
| `beatsPerMinute` | One global tempo | Integer for quantized tracks (132, 160, 175), fractional for live-played ones (116.98, 130.08) |
| `beats` | Every beat time | Follows drift: Justice's beat intervals range 491 to 533 ms (112.6 to 122.3 BPM), Daft Punk's 439 to 492 ms. Quantized tracks have identical intervals to the millisecond |
| `bars` | Downbeat times | Every bar start is a beat. Every bar in all 8 tracks held exactly 4 beats, so 4/4 is assumed and there is no time-signature output |

Drum and bass still comes back at half tempo (87.5 for a 175 track) with a half-time grid, as the [earlier sample](apple-on-device-ai.md#measured-against-seratos-tags) found. The first beat is the true first beat (0.00 to 0.36 s in this sample), which gives a grid offset directly.

### Key

`ranges` of key signatures with tonic (keeping the enharmonic spelling) and mode. All 8 tracks returned a single range covering the whole track, so key changes are possible in the format but rare in dance music. Accuracy was 14 of 25 exact against Serato earlier, below Overtone's libkeyfinder port.

### Structure

Three nested levels of time ranges with no labels. Measured across all 8 tracks:

- Every range at every level starts on a bar, and each level tiles the track with no gaps.
- Every section start is a segment start, and every segment start is a phrase start. It is a strict hierarchy.
- Phrases are almost always 2 bars, segments 4 bars, sections 8 or 16 bars. Odd lengths (1, 3, 5, 6, 7, 9 bars) appear at track edges and in tracks with irregular arrangements (Fire Burn, Fragments of Time).
- Counts for a 4-minute track: about 14 sections, 30 segments, 65 phrases.

In DJ terms, sections are the 8 and 16 bar blocks a DJ counts in, and phrase starts are the candidate cue and mix points.

### Instrument activity

For each of `vocal`, `drum`, `bass`, `other`:

- `activity`: a 0 to 1 curve at 20 Hz (one point per 50 ms).
- `ranges`: where the instrument is present. The curve outside ranges never exceeds about 0.25 and the median inside is 0.5 to 0.75, so ranges are a threshold near 0.25 with smoothing. Ranges can be as short as 0.1 s (single vocal chops).

Instrumental tracks (Justice, Prydz) return no vocal ranges at all. A breakdown shows up clearly: drums fall to about 0.25 and bass to near 0 while `other` stays up.

### Loudness

| Field | What it is | Measured |
|---|---|---|
| `integrated` | BS.1770 integrated loudness | Matches ffmpeg's `ebur128` to 0.1 LU on 3 tracks (-10.67 vs -10.7, -3.88 vs -3.9, -10.63 vs -10.6) |
| `momentary` | 400 ms window, every 100 ms | `-inf` in digital silence, so a consumer must handle non-finite floats |
| `shortTerm` | 3 s window, every 100 ms | Same timing as momentary |
| `peak` | Highest level | Clamped at about 0 dB (-0.0003) even where ffmpeg measures +1.3 to +2.5 dBFS overs, and its time is always the end of the track. Not usable as a peak or clipping measure |

The live `loudnessResults` stream gives the same values every 100 ms during analysis.

### Pace

`ranges` with a value in "events per minute". Every value in this sample is the tempo divided by a power of two or by 3 times a power of two: BPM/2, /4, /8, /12, /16, /24, /32. At 132 BPM the values were 8.25, 16.5, and 33. So pace reads as how many bars or half-bars pass per change in the arrangement, not as a perceived energy. Pace ranges change only at section starts (in all 47 ranges measured), and a track has 2 to 12 of them.

## Undocumented: `structurePredictions`

The `Codable` encoding of the result contains a `structurePredictions` object that the documentation and the Swift interface don't expose. It holds the StructuralFeaturesModel's raw outputs, each a float array at `predictionResolution` = 0.05 s (so 20 Hz, aligned with the activity curves):

| Key | Shape | What it is |
|---|---|---|
| `sections`, `segments`, `phrases` | 1 x N | Boundary probability per frame, 0 to 1. Peaks sit on the reported range starts |
| `detectionThreshold` | scalar | 0.33, the cut-off used to pick boundaries from those curves |
| `kinds` | 1 x 3 x N | Logits over 3 classes |
| `pace` | 1 x 41 x N | Logits over 41 pace bins |

What the `kinds` classes mean, from comparing the mean softmax per section with loudness and drum, bass, and vocal activity:

- Class 2 dominates the first and last sections when they are near-silent or fading (0.69 to 0.93 at fades), and it rises on short transitional sections (a 1-bar pickup, a stop).
- Class 0 dominates every full-band section, and class 1 never leads.
- Breakdowns (drums 0.25, bass near 0, 8 dB quieter) look the same as drops in `kinds`.

So `kinds` separates "music" from "edge or transition", not intro, breakdown, build, and drop. It doesn't give the section labels Apple's own structure output leaves out.

Relying on this block is risky: it is not public API, it is only reachable by encoding the result to JSON, and it can change or vanish in any macOS update. The boundary probabilities could feed a confidence value; nothing else in it is worth that risk.

## What Overtone can derive

From the documented outputs alone, these are measurements a DJ can check, not curation:

| Fact | From | Notes |
|---|---|---|
| BPM, with half and double offered | `rhythm` | Second opinion beside Beat This! |
| Beat grid offset and downbeats | `beats`, `bars` | Fills `BeatStructure` without the Beat This! download |
| Variable tempo flag | Beat interval spread | Live-played tracks (Justice, Daft Punk) stand out at 8 to 11% spread; quantized tracks have none. Warns the DJ that a fixed grid will drift |
| Phrase and section boundaries | `structure` | Bar-aligned 8 and 16 bar blocks; candidates for cue suggestions and the visualizer's section bands |
| Vocal-free intro and outro length, in bars | `vocal` ranges and `bars` | The mixing fact DJs ask for most |
| Instrumental track | No `vocal` ranges | Clean on this sample (2 of 2 instrumentals) |
| Drumless intro and outro | `drum` ranges | Whether the track can be mixed in over another track's drums |
| Breakdown locations | Drum and bass activity dropping inside a section | Derived from activity, since `kinds` can't tell them apart; label them as "drums out", a measurement, rather than as a named part |
| Per-instrument timeline | Activity curves | Could color the waveform or the visualizer; 20 Hz is enough for display |
| Integrated loudness | `loudness.integrated` | Matches ebur128; Overtone already measures this, so it is a cross-check only |
| Loudness curve | `shortTerm` | 10 Hz, ready for an overview strip |
| Key | `key` | Weaker than libkeyfinder; at most a third opinion |

Not derivable: genre, mood, energy rating, named sections, time signature, true peak, clipping, stems.
