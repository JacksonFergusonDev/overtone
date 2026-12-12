# Apple on-device AI: Music Understanding, Foundation Models, and the rest

Decided December 7, 2026. Spikes in [engineering/spikes/apple-ai](../spikes/apple-ai/README.md). The helper, its Rust client, capability probing, `ot apple status|analyze`, and the Settings card are implemented (see [Implementation](#implementation)). The features that use Music Understanding are planned in the [integration plan](../plans/music-understanding.md).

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

No genre, mood, or stems. The [full output inventory](music-understanding-outputs.md) measures each field, including an undocumented `structurePredictions` block, and lists what Overtone can derive.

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

- A small Swift package builds `overtone-apple`, bundled as a Tauri sidecar. Its deployment target is macOS 13, with each framework behind `#if canImport` (so it builds on older SDKs) and `#available` (so it runs on older systems). The linker weak-links FoundationModels and MusicUnderstanding on its own (checked with `otool -L`), so the helper starts on any macOS 13 or later and reports what it can't do.
- Commands: `capabilities` and `serve` (JSON lines on stdin and stdout). Requests run one at a time in a process; batch analysis starts several processes and keeps each for the whole batch, because the first track in a process loads the models.
- Rust spawns it from a crate so the CLI and app share it, and never on Intel or other platforms.
- Considered: the `foundation-models` crate (0.12.4, MIT or Apache-2.0, a Swift bridge built in `build.rs`) covers Foundation Models only and is young; a static library through `swift-rs` would put Swift in the app process. The Objective-C frameworks (Natural Language, SoundAnalysis) have `objc2-*` crates but need `unsafe`.

### Sharing with other apps

Another app of the maintainer's (Parallax, a book library on the same Tauri and Rust stack) will use some of the same frameworks, but not all: it has no use for Music Understanding, and Overtone has none for its likely Vision or speech features. So the code is split for extraction, not shared yet:

- **Reusable, app-agnostic:** the Swift `HelperKit` module (wire protocol, capability states, `Helper` runner, timeouts), one module per framework (`HelperFoundationModels`, `HelperMusicUnderstanding`), and the Rust `overtone-apple-helper` crate (locating the helper from a `HelperConfig`, `probe` and its cache, `HelperProcess`, Music Understanding result types).
- **Overtone's own:** the `overtone-apple` executable target (which features it links, and later its language-model prompts and `@Generable` types) and `overtone_core::apple` (binary name, environment variable, cache path, the feature list, and the `AppleFeatures` type the app shows).

When a second app needs it, the reusable parts move to their own repository, consumed as a Swift package dependency and a Git dependency pinned to tags. Each app keeps building, signing, and bundling its own helper, because a sidecar is signed with the app that ships it. One shared helper binary was rejected: it would link frameworks each app doesn't use and tie their releases together.

## Availability and what the DJ sees

The helper's `capabilities` answer has one state per feature, cached until the OS build changes:

| State | When | What the DJ sees |
|---|---|---|
| `unsupported` | macOS too old, Mac not eligible (`.deviceNotEligible`), unsupported language or region, helper missing | Nothing. The feature doesn't exist for them |
| `ready` | Probe succeeded | The feature |
| `setup` | `.appleIntelligenceNotEnabled` (macOS 26), `.modelNotReady` | Feature hidden; one line in Settings saying what to do or that the model is downloading |
| `failed` | Supported Mac, but the probe or a later call errors, times out, or the helper crashes | Feature hidden; one line in Settings with the error |

Music Understanding has no availability API, so its probe analyzes a short bundled clip once. A feature that fails mid-session drops to `failed` instead of showing errors in place.

## Implementation

- `native/apple-helper/`: the Swift package. `swift test` covers the protocol, capability reports, probe timeouts, and the result conversion that doesn't need the frameworks; CI runs it on `macos-15` runners, whose Xcode 16 SDK has neither framework, which checks the `#if canImport` guards.
- `scripts/build-apple-helper.sh [--universal]` builds it and stages `app/src-tauri/binaries/overtone-apple-<triple>`; `just dev`, `just build`, and the release workflow run it, and `tauri.sidecars.conf.json` adds the sidecar to bundles. It's kept out of `tauri.conf.json` because Tauri's build script requires every `externalBin` to exist, which would make every `cargo build` need Swift.
- Debug builds find the helper in `target/apple-helper/`; `OVERTONE_APPLE_HELPER` points at any other build.
- Releases build on GitHub's `xcode-27` runner image (macOS 27) with Xcode 27.2 selected, so the helper includes Music Understanding; `APPLE_HELPER_REQUIRE_SDK=1` makes the build fail rather than drop a framework. CI's **Apple helper (Xcode 27)** job builds the universal helper the same way and runs `swift test`, which is the only check that compiles the code behind the framework guards; the `macos-15` jobs check the build without them.
- A universal `tauri build` compiles each architecture separately and checks for that architecture's sidecar each time, so the script stages thin `aarch64` and `x86_64` copies beside the universal one.
- `crates/apple-helper` (`overtone-apple-helper`) and `crates/core/src/apple.rs`. The capability answer is cached in `~/Library/Caches/com.jacksonferguson.overtone/apple-capabilities.json`, keyed by macOS version, helper binary (path, size, modification time), and protocol version, and only when every feature is `ready` or `unsupported`.
- The app asks once per session (`apple_features`) in the background at launch; the webview hides every Apple feature until it answers. Settings' **Apple on-device features** card appears only for `setup` or `failed`, with **Check again**.
- Measured on the M3: the full capability probe takes 1.7 s (the Music Understanding probe analyzes an 8 s generated click track); `ot apple analyze` on a 233 s MP3 takes 3.1 s including process start, with the same result as the spike (132 BPM, E minor, 14 sections). Instrument activity curves are max-pooled to 0.5 s by default; at the framework's 20 points a second a 4-minute track's full analysis was 700 KB of JSON.

## Licensing

Apple's frameworks are system frameworks. On-device Foundation Models, Music Understanding, Natural Language, and SoundAnalysis need no entitlement. Any Rust bindings considered are MIT, Apache-2.0, or Zlib, compatible with GPL-3.0-only.

## Beat This! on the Neural Engine

Decision: on Apple silicon macOS, run the `Beat This!` small beat network as a bundled fp16 Core ML model on `CpuAndNeuralEngine`; keep `rten` for the network everywhere else and as the fallback. The measurements are in the compute-unit spike (`engineering/spikes/compute-unit-usage.md` on the `claude/music-understanding-benchmark-f9ff22` branch).

- **Why.** `rten` runs on the CPU only: about 12 W and 3.65 s of network time for a 169 s track, about 45 J. The fp16 ML Program plans all 745 ops on the Neural Engine, runs in 1.21 s, draws about 1.9 W on the Neural Engine and 1.4 W on the CPU, and uses about 3.2 J. The fp32 build only runs on the GPU (all 709 ops there), which is faster still (0.82 s) but draws more (3.2 W) and competes with the display. Accuracy is unchanged by fp16 (30 of 36 tracks within 0.5 BPM of the tag, both builds).
- **End to end.** Through `analyze_beat_structure` on three tracks from `local/` (M3, release build, decode and structure included): 169 s FLAC 2.27 s on `rten` and 1.15 s on Core ML, 233 s MP3 3.51 s and 1.43 s, 217 s MP3 3.91 s and 1.42 s. The first Core ML call after a cold start took 5.25 s while Core ML compiled the model for the device. During a Core ML run the Neural Engine was powered for 92% of the polls (`scripts/ane-watch.c`) with 35% of one CPU core; the same polls on `rten` showed no Neural Engine use in the spike.
- **What changed.** `crates/audio/src/analysis/beats.rs` loads the mel front end (`mel_spectrogram.onnx`, 264 KB, no learned weights) on `rten` on every platform, from a copy embedded in the binary and written to the model cache folder, so it is never downloaded. The beat network is `crates/audio/models/beat-this-small.mlmodelc` on `aarch64` macOS, embedded and installed to the temporary folder like lossprint's ([`embedded_model.rs`](../../crates/audio/src/analysis/embedded_model.rs)). Intel macOS, Linux, and Windows download `beat_this_small.onnx` as before. The universal build compiles an x86_64 slice with no Core ML beat code.
- **Fixed shape.** The model takes one `[1, 1500, 128]` chunk, the same size the `beat-this` crate already feeds it. A shorter tail chunk is zero-padded and the outputs cut back to its length.
- **Fallbacks.** If Core ML can't load the model, the beat network loads on `rten` (downloaded on first use). If a chunk fails to run, that chunk and the rest of the track run on `rten`. If neither is available, the track gets the DSP placeholder grid, which is never cached.
- **Labels and caches.** `BeatStructure.model_used` is `beat_this_small_coreml` for Core ML and `beat_this_small` for `rten` (also used when a Core ML run fell back mid-track). The beat cache is keyed by audio hash only, so beats already saved by `rten` are kept and not recomputed: nothing forces a library-wide rescan, and a library can hold both. The two disagree slightly (spike: beat F 0.92 against `rten` over 36 tracks, with `rten` reporting half tempo on some drum and bass), so the label says which made a grid.
- **Reproducing the model.** `scripts/convert-beat-this-coreml.py` pins coremltools 9.0, torch 2.7.0, and NumPy 2.2.6 (coremltools 9.0 breaks on newer NumPy), downloads the `small0` checkpoint pinned by SHA-256, and converts it with the approach of tillt/BeatIt's script (MIT). Rerunning it reproduces `model.mil` and `weights/weight.bin` byte for byte; the two `coremldata.bin` files and `metadata.json` differ run to run, so `models/SHA256SUMS` changes when you rerun it.
- **Not done.** Running the Neural Engine and the GPU in parallel, fp32 on the GPU, and moving the mel front end to Core ML.
