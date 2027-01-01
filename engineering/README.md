# Overtone engineering

[User documentation](../docs/dj-software-support.md) lives in `docs/`. This directory holds contributor references, implementation plans, and the evidence behind architectural decisions. See [PROGRESS.md](../PROGRESS.md) for the current maintainer handoff.

## Guidelines

- [Visualizer guidelines](visualizers.md): what a visualizer is, and the rules they all follow

## Decisions

- [Architecture, data model, and UI stack](decisions/architecture-and-ui.md)
- [Golden-image tests for the visualizers](decisions/golden-images.md)
- [Artwork and key tint for the visualizers](decisions/cover-tint.md)
- [10-bit and HDR output for the visualizers](decisions/visualizer-hdr-output.md)
- [Timing each pass of a visualizer frame](decisions/visualizer-pass-timing.md)
- [WESL for shared shader code](decisions/wesl.md)
- [120 Hz frame pacing for the visualizers](decisions/visualizer-120hz-pacing.md)
- [MilkDrop presets through Lactea](decisions/lactea-milkdrop-spike.md)
- [Percussive and harmonic split for kick detection](decisions/hpss-kick-detection-spike.md)
- [Shader hot reload in the visualizer examples](decisions/shader-hot-reload.md)
- [Audio quality analysis and spectral forensics](decisions/audio-quality-analysis.md)
- [Audio-only content hashing](decisions/content-hashing.md)
- [Library duplicate detection](decisions/duplicate-detection.md)
- [Library snapshots and selective recovery](decisions/library-backups.md)
- [Library health evidence and snapshots](decisions/library-health.md)
- [ffmpeg as a child process](decisions/ffmpeg.md)
- [Worktree build folders](decisions/worktree-build-folders.md)
- [Linux desktop app](decisions/linux-desktop.md)
- [macOS menu bar](decisions/macos-menu-bar.md)
- [Metadata lookup](decisions/metadata-lookup.md)
- [Import check: what DJ app importers refuse](decisions/import-check.md)
- [Lossless conversion to FLAC](decisions/lossless-conversion.md)
- [Player compatibility for USB exports](decisions/player-compatibility.md)
- [CDJ USB device library export (`export.pdb` and ANLZ)](decisions/usb-device-library.md)
- [DJ software sync: Serato, Rekordbox, and Traktor Rust ecosystems](decisions/dj-software-sync.md)
- [Interrupted writes to DJ software and restoring backups](decisions/interrupted-writes.md)
- [QR codes for pairing a phone](decisions/pairing-qr-codes.md)
- [Home server: binary, ingest, and safety](decisions/home-server.md)
- [Home server: pairing from the terminal](decisions/home-server-pairing.md)
- [Home server: edits from several devices](decisions/home-server-conflicts.md)
- [Home server: mirror mode on a Mac](decisions/home-server-mirror.md)
- [Home server: packaging](decisions/home-server-packaging.md)
- [Track maps on phones](decisions/phone-track-maps.md)
- [Vibe tags in audio files and DJ software](decisions/vibe-tags.md)
- [Collection label matching](decisions/collection-label-matching.md)
- [Writing Comment tags safely](decisions/tag-writing.md)
- [Key and BPM from tags and DJ app libraries](decisions/key-and-bpm.md)
- [Test runner and dependency checks](decisions/test-runner-and-dependency-checks.md)
- [Benchmarks and property tests](decisions/benchmarks-and-property-tests.md)
- [Changelog notes: one file per change](decisions/changelog-notes.md)
- [System media integration: Now Playing, media keys, and display sleep](decisions/system-media-integration.md)
- [GPU visualizers in Rust with wgpu](decisions/gpu-visualizers.md)
- [Play queue and what plays next](decisions/play-queue.md)
- [Play history: what counts, matching, and statistics](decisions/play-history.md)
- [DJ Sets catalog and recording analysis](decisions/dj-sets.md)
- [Song identification](decisions/song-identification.md)
- [Playback output: resampling, downmixing, and device choice](decisions/playback-resampling.md)
- [Open source projects to port from or study](decisions/oss-reference-projects.md)
- [Apple on-device AI: Music Understanding, Foundation Models, and the rest](decisions/apple-on-device-ai.md)
- [Music Understanding: everything it returns](decisions/music-understanding-outputs.md)
- [Hybrid beat grid: Beat This! for the octave, Music Understanding for the grid](decisions/hybrid-beat-grid.md)
- [Quick Double: time-stretching, drop alignment, and isolator DSP](decisions/quick-double.md)

## Plans and operations

- [Releasing Overtone](releasing.md)
- [Manual verification checklist](manual-verification.md)
- [Scripts: Python toolchain and what is written in what](scripts.md)
- [Platform boundary: what Linux can verify and what needs Apple Silicon](platform-boundary.md)
- [Implementation roadmap](plans/implementation-roadmap.md)
- [Desktop UI plan (built, historical)](plans/desktop-ui.md)
- [Import Collection and nested vibes](plans/collection-import.md), with its [label matching](plans/collection-import-matching.md) and [evaluation](plans/collection-import-evaluation.md)
- [Phase 6 plan: metadata provenance, lookup, ffmpeg, and format conversion](plans/metadata-and-conversion.md)
- [Music Understanding integration plan](plans/music-understanding.md)
- [Quick Double plan](plans/quick-double.md)
- [Visualizer audit](plans/visualizer-audit.md)
- [Android APK port plan](plans/android-port.md)
- [Desktop-to-mobile companion sync plan](plans/desktop-companion-sync.md)
- [Home server sync plan](plans/home-server-sync.md)
- [Serverless file sync + oplog plan (deferred)](plans/syncthing-oplog-sync.md)
- [Serato play history plan](plans/play-history.md)

## Spikes

Measurements and research behind the decisions, kept as they were written.

- [Apple on-device AI programs](spikes/apple-ai/README.md)
- [Beat tracker agreement](spikes/beat-tracker-agreement.md)
- [Compute unit usage](spikes/compute-unit-usage.md)
- [Crate evaluations](spikes/crate-evaluations/README.md)
- [Music analysis alternatives](spikes/music-analysis-alternatives/research.md) and [results](spikes/music-analysis-alternatives/results.md)
- [Quality detection survey](spikes/quality-detection-survey.md)
- [Lossless detector benchmark](spikes/lossless-detector-benchmark.md)
- [Relocation: paths](spikes/relocation/paths.md) and [Rekordbox](spikes/relocation/rekordbox.md)
