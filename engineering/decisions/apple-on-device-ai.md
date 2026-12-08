# Apple on-device AI: Music Understanding, Foundation Models, and the rest

Decided December 7, 2026. Spikes in [engineering/spikes/apple-ai](../spikes/apple-ai/README.md). Nothing is implemented yet.

## Summary

- **Integrate Music Understanding first** (macOS 27+). It gives beats, bars, a tempo, key ranges, sections and phrases, per-instrument activity (vocal, drum, bass, other), loudness, and pace, at about 3.4 s a track on an M3. Use it as another analysis source and as structure for the visualizer, never as the only BPM or key.
- **Foundation Models second, suggestions only** (macOS 26+). It runs fine from a helper binary, but changes data it was told to keep (measured below), so every output is a pending suggestion the DJ reviews, through the existing provenance flow.
- **Bridge with a bundled Swift helper binary** that speaks JSON lines over stdin and stdout, as ffmpeg does. The workspace forbids `unsafe`, both frameworks are Swift-only, and a child process keeps framework crashes out of the app.
- **Hide what isn't available.** Features appear only when the helper reports them ready. Settings explains only when the Mac should support a feature and it still fails.
- Not now: ShazamKit and MusicKit (need App Services on the App ID), App Intents (needs Xcode's metadata step in the bundle), Private Cloud Compute (needs a managed entitlement and App Store or TestFlight distribution, not Developer ID), MediaIntelligence (faces and video only), Speech (tuned for speech, not full mixes), Image Playground, Translation.

## OS and hardware

Measured on an Apple M3 MacBook Air, 16 GB, macOS 27.2.1, Xcode 27.2.

| Framework | Minimum macOS | Other requirements | Runtime check |
|---|---|---|---|
| Music Understanding | 27.0 | None documented; macOS 27 runs only on Apple silicon | None. Gate on `#available(macOS 27, *)` and handle thrown errors |
| Foundation Models (on-device) | 26.0 | Apple Intelligence eligible Mac, supported device and Siri language, not a China-region Mac, up to 14 GB of model storage | `SystemLanguageModel.default.availability`: `.available` or `.unavailable(.deviceNotEligible, .appleIntelligenceNotEnabled, .modelNotReady)`, plus `supportsLocale` |
| Natural Language | 10.14 to 14 by API | None | Per API (`NLContextualEmbedding` assets may need a download) |
| SoundAnalysis built-in classifier | 12.0 | None | None |

Apple Intelligence can't be turned off on macOS 27, so `.appleIntelligenceNotEnabled` only happens on macOS 26. This M3 reports the AFM 3 Core Advanced model with an 8,192-token context. Sources: [detecting available models](https://developer.apple.com/documentation/foundationmodels/detecting-available-apple-foundation-models), [Music Understanding](https://developer.apple.com/documentation/musicunderstanding), [WWDC26 session 253](https://developer.apple.com/videos/play/wwdc2026/253), [Private Cloud Compute for developers](https://developer.apple.com/private-cloud-compute/).

## Music Understanding

`MusicUnderstandingSession(asset:)` reads any file AVFoundation opens (MP3, FLAC, AIFF, WAV, M4A all worked). `analyze()` or `analyze(for:)` returns a `Codable` `SessionResult`:

- `rhythm`: beat times, bar starts, one global `beatsPerMinute`.
- `key`: key signatures over time ranges, so key changes show up.
- `structure`: `sections`, `segments`, and `phrases` as time ranges, without labels (no intro or drop names).
- `instrumentActivity`: presence ranges and a 0 to 1 activity curve for vocal, drum, bass, and other.
- `loudness`: BS.1770 integrated, momentary, short-term, and peak.
- `pace`: events per minute over time ranges.

No genre, mood, or stems.

### Measured against Serato's tags

29 tracks (every 40th audio file under `local/music`), full analysis, one at a time:

| Measure | Result |
|---|---|
| Time per track | median 3.4 s, about 74x realtime (Beat This! takes about 16 s, see [key and BPM](key-and-bpm.md)) |
| BPM within 0.5 | 14 of 24 tagged tracks |
| BPM half or double | 9 of 24, every drum and bass track (87 instead of 174); the beat grid itself is half-time, not just the number |
| BPM other | 1 (tagged 96.7, detected 87) |
| Key exact | 14 of 25 (56%) |
| Key relative | 1 of 25 |

libkeyfinder, which Overtone already ports, matched Serato on 66.9% of 1,031 tracks, so it stays the key source. The research subagent's four-track run found the same pattern (half-time on a 138 BPM track, two keys a fifth away). 29 tracks is too few for a ranking; run it through the [key and BPM spike](../spikes/key-bpm/run.sh) harness before using it as a reading.

### What to build with it

1. An `apple-music-understanding` source in the analyzed key and BPM readings, ranked below file, DJ, and DJ app values like the other analyzers. Offer half and double tempo, as [key and BPM](key-and-bpm.md) already decides.
2. Visualizer structure: fill `BeatStructure` (beats, downbeats from bar starts, phrase boundaries, sections) when Beat This! models aren't downloaded or for a faster first result. Sections have no labels, so `SectionKind` still comes from Overtone's own heuristics or stays generic.
3. Technical mixing facts in the track details: vocal-free intro and outro length (from `vocal` ranges), instrumental tracks (no vocal ranges), and phrase-aligned cue suggestions that the DJ accepts. These are measurements, not curation. Pace looks like an energy rating, so show it as raw data at most and never crate from it.

## Foundation Models

Guided generation (`@Generable`) worked from a command-line binary with no app bundle or entitlement. Calls took 0.7 to 5 s, under 1 s once warm.

- **Tag cleanup** (`fm-tag-cleanup.swift`): split "Sammy Virji ft. Flowdan - If U Need It (Extended Mix) [FREE DOWNLOAD]" correctly, but turned "NUFFSEDD" into "Nuffsed", dropped "(Baddest Of Them All)" from a title, and the subagent saw it swap artist and title on "salute - gbesoke". It can only produce pending suggestions with a visible diff.
- **Typed search to a filter** (`fm-search-filter.swift`): with every field optional, 3 of 6 queries came out fully right. It dropped "over 170", "a minor", and "between 130 and 135". With an example in the instructions, the example leaked into every answer. A usable version parses BPM and key with ordinary code, asks the model only for the rest, and shows the parsed filter as editable chips before running it.

Prompts must be versioned, because the model changes with OS updates.

## Bridge: a Swift helper binary

- A small Swift package in the repo builds `overtone-apple`, bundled as a Tauri sidecar beside ffmpeg. Its deployment target is macOS 26, with Music Understanding behind `if #available(macOS 27, *)`, so it weak-links.
- Commands: `capabilities`, `analyze <path>` (Music Understanding, `Codable` result as JSON), and `suggest-tags` / `parse-search` (Foundation Models). Analysis batches run several helper processes for parallelism.
- Rust spawns it from a crate under `crates/` so the CLI and app share it, and never spawns it below macOS 26.
- Considered: the `foundation-models` crate (0.12.4, MIT or Apache-2.0, a Swift bridge built in `build.rs`) covers Foundation Models only and is young; a static library through `swift-rs` would put Swift in the app process. The Objective-C frameworks (Natural Language, SoundAnalysis) have `objc2-*` crates but need `unsafe`.

## Availability and what the DJ sees

The helper's `capabilities` answer has one state per feature, cached until the OS build changes:

| State | When | What the DJ sees |
|---|---|---|
| `unsupported` | macOS too old, Mac not eligible (`.deviceNotEligible`), unsupported language or region, helper missing | Nothing. The feature doesn't exist for them |
| `ready` | Probe succeeded | The feature |
| `setup` | `.appleIntelligenceNotEnabled` (macOS 26), `.modelNotReady` | Feature hidden; one line in Settings saying what to do or that the model is downloading |
| `failed` | Supported Mac, but the probe or a later call errors, times out, or the helper crashes | Feature hidden; one line in Settings with the error |

Music Understanding has no availability API, so its probe analyzes a short bundled clip once. A feature that fails mid-session drops to `failed` instead of showing errors in place.

## Licensing

Apple's frameworks are system frameworks. On-device Foundation Models, Music Understanding, Natural Language, and SoundAnalysis need no entitlement. Any Rust bindings considered are MIT, Apache-2.0, or Zlib, compatible with GPL-3.0-only.
