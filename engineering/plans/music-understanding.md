# Music Understanding integration plan

How Overtone uses Apple's Music Understanding framework (macOS 27, Apple silicon) beyond the helper added in [PR #30](https://github.com/JacksonFergusonDev/overtone/pull/30). The framework's outputs and their measured behavior are in [Music Understanding: everything it returns](../decisions/music-understanding-outputs.md), and the availability rules (hidden when unsupported, reported in Settings only when a supported Mac fails) are in [Apple on-device AI](../decisions/apple-on-device-ai.md).

Everything here is a measurement the DJ can check: tempo, beats, bar-aligned structure, which instruments play when, and loudness. Nothing assigns vibes, crates, or energy ratings.

## Pull requests

The PRs form one GitHub stack: each targets the branch of the PR below it, and the stack merges into `main` together. A, B, and C depend only on the foundation in code, but they are stacked in that order so each can be reviewed on its own; D and E need B.

| PR | Scope | Depends on |
|---|---|---|
| Foundation | Full analysis from the helper, a stored per-track record, analysis on demand, section labels from instrument activity | #30 |
| A: visualizers | Anticipation of section changes, vocal and instrument layers, structure-aware scene changes | Foundation |
| B: library analysis | Background pass over the whole library, new columns and filters, analyzed BPM | Foundation |
| C: scrubber and details | Section bands and instrument lanes on the scrubber, phrase and section jumps, a structure summary in track details | Foundation |
| D: cue suggestions | Phrase-start cue suggestions the DJ accepts, exported through Rekordbox XML | B |
| E: beatgrid check | Compare Serato, Rekordbox, and Traktor beatgrids with the analyzed beats and flag grids that are off or drift | B |

## Foundation

- **Helper.** `musicUnderstanding.analyze` returns everything the inventory lists except `structurePredictions` (undocumented, see the inventory): the beat and bar grid, all three structure levels, key ranges, pace ranges, the four 20 Hz activity curves with their ranges, integrated loudness, and the 10 Hz short-term loudness curve. Non-finite loudness (`-inf` in silence) is encoded as -70 LUFS, the value the visualizer already uses for silence. Bump `helperProtocolVersion` if the response shape changes incompatibly.
- **Model.** A `MusicMap` type in `crates/model` (ts-exported) holding the grid, structure, labeled sections, activity curves, and loudness curve. Curves come from the helper at 0.1 s and are quantized to bytes (activity 0 to 255, loudness in thirds of an LU from -70 LUFS) for storage and IPC.
- **Storage.** One row per track in a new table, keyed by track and `audio_hash`, with the algorithm (`apple-music-understanding`), the macOS build that produced it, and an Overtone version for the derived parts (section labels). A changed file, a new derivation version, or a new macOS build marks the row stale. Rows survive the feature becoming unavailable, but nothing new is computed then.
- **On demand.** The app analyzes the playing track when it has no fresh row, as `analyze_track_beats` does for Beat This!, so A and C work before B exists. One helper process serves the session.
- **Section labels.** `crates/core/src/music_map.rs` labels each section from its mean drum and bass activity and short-term loudness. A section is full when drums average at least 0.45 and bass at least 0.35 (or 60% of the track's median section bass, for tracks mixed with little bass). Sections before the first full one are intro, after the last full one outro. Full sections within 2.5 LU of the loudest full section are drops, quieter ones verses. Other sections are breakdowns, except the last of a run (or a short one of 4 bars or fewer) right before a full section, which is a buildup. Energy is the section's loudness over the 12 LU below the loudest section. On the 8 inventory tracks this gave the arrangement a DJ would count in UK garage, French house, progressive house, and drum and bass; disco house without breakdowns comes out as one long run of drops. Vocals don't affect the labels.
- **Beat grid choice.** Beat This! stays the visualizer's beat grid: it downloads its models on first use, so it is there for almost every DJ, and it keeps drum and bass at full tempo. Music Understanding's labeled sections and section starts replace the DSP segmentation whenever a map exists, and its grid stands in only when the Beat This! models can't load (`model_used` is then `apple_music_understanding`). Showing Music Understanding's grid first and swapping it later was considered and dropped: the visualizer would change tempo mid-track for drum and bass.
- **CLI.** `overtone-cli apple analyze` prints the labeled sections and the derived facts, and `--json` emits the `MusicMap`.

## A: visualizers

The live analysis already reacts to kick, bass, and hi-hat. What the map adds is knowledge of what comes next and of vocals.

- **Anticipation.** Scenes get the time to the next section boundary and the next section's label. Tension builds over the last phrase before a change and releases on the downbeat where drums return.
- **Vocal layer.** The vocal activity curve drives an element that only exists while someone sings.
- **Instrument layers.** Drum, bass, and other activity drive separate elements, so a breakdown visibly loses its rhythm layer.
- **Structure-aware motion.** `sceneMotion.ts` changes scenes on real 8 and 16 bar sections, the palette follows the derived labels, and an optional overlay shows bar and phrase counts.
- Scenes keep working without a map (unsupported Macs), falling back to today's behavior.
- **Built, and since moved to Rust** (`crates/visualizer/src/music.rs`, see [GPU visualizers](../decisions/gpu-visualizers.md#music-data-on-the-native-stage)). The first version, in the page: `lib/visualizer/musicMap.ts` reads the map at the playhead: instrument levels, the next section, bars to it, a run-up value over its last phrase (scaled by how much the next section lifts: drops most, breakdowns least), and a release on the first downbeat of a full section after one without drums and bass. The engine feeds these to every scene as uniforms (`uVocal`, `uDrums`, `uBassLine`, `uOther`, `uAnticipation`, `uRelease`), gates the beat pulses by drum activity, and leans the palette toward the next section. Every screen-space scene runs its output through one shared `musicStage` layer (the vocal halo, run-up lift, and release flash); the three-dimensional scenes (Fractal, Particles) get the palette, gated pulses, and uniforms through `SceneContext` but no extra layer yet.

## B: library analysis

- **Pass.** A background job after the audit, not inside it, because the helper decodes files itself. About 3.5 s per track, so about an hour for 1,151 tracks one at a time; measure whether parallel sessions help before choosing a concurrency. Cancellable, resumable, and visible in the same progress UI as the audit. It runs only when the feature is ready.
- **Columns and filters.** Vocal-free intro and outro in bars, drumless intro and outro in bars, instrumental (no vocal ranges), variable tempo (beat interval spread), and section count.
- **Analyzed BPM.** Saved as a `KeyBpmSource::Analysis` reading with algorithm `apple-music-understanding`, ranked last like the analyzed key, with half and double offered. Drum and bass comes back at half tempo, so never present it as the only value.
- **Not written to files or DJ apps.** Analyzed values stay in Overtone's database, as the [key and BPM decision](../decisions/key-and-bpm.md#integration-and-provenance) requires. Writing cues is D.

### Library pass

`overtone_core::music_pass` runs the pass: each worker owns a helper process and takes the next track from a shared queue, and the calling thread saves each result as it arrives, so a cancelled pass keeps its work and the next one resumes. A track the framework can't read is stored as a row with no map, so it isn't retried until its audio or `DERIVE_VERSION` changes. Nothing is stored when the file couldn't be opened (an unplugged drive) or the helper process failed, so that track keeps any map it has and waits for the next pass. If a helper fails mid-request, that worker starts a fresh one for its next track; if a helper won't start, the worker stops and its tracks wait for the next pass.

Concurrency, measured on the M3 (4 performance cores) with 8 tracks from `local/music`, each a fresh `overtone-cli apple analyze` process:

| Helper processes | Wall time | Speedup |
|---|---|---|
| 1 | 24.8 s | 1.0x |
| 2 | 17.5 s | 1.4x |
| 3 | 16.5 s | 1.5x |
| 4 | 15.2 s | 1.6x |

Two sessions is the default: most of the gain, and the Mac stays free for playback. A full pass of 24 tracks in one folder took 46 s (1.9 s a track), so the 1,149-track testing library takes about 37 minutes. The app runs it from **Settings > Track maps** and right after **Audit pending tracks**, never on its own at launch; `overtone-cli apple map` runs it from the terminal.

### Summary

Each map stores a `MusicSummary` beside it (migration 0013) so the library loads it without decoding maps: section count, vocal-free and drumless intro and outro in whole bars, instrumental, and tempo movement. Thresholds, set on 12 tracks from the testing ground:

- **Instrumental**: vocals for less than 5% of the track or 12 s, whichever is longer. Daft Punk's "Voyager" has 10 s (4.4%) of vocoder activity; the next lowest, a drum and bass track with vocal chops, had 23 s (7.8%).
- **Tempo moves**: the 10th to 90th percentile spread of the tempo over 16-beat windows exceeds 2% of the median. Quantized tracks measured 0 to 0.3%. One drum and bass track measured 23%: the framework's grid drops from 172 to 140 BPM for a stretch, which a DJ app's fixed grid wouldn't follow either, so the flag is named for what it measures ("Tempo moves") rather than "live-played".

The library shows vocal-free intro and outro bars as **Intro** and **Outro** columns (drumless bars on hover) and offers **Long intro** (16 or more vocal-free bars), **Instrumental**, and **Tempo moves** filters, all only once some track has a map. The analyzed BPM is stored as an `analysis` reading with algorithm `apple-music-understanding`; its tooltip offers half and double, since one garage track in the pass came back at 67 BPM.

## C: scrubber and track details

- **Scrubber.** Section bands colored by label, a thin four-lane strip (vocal, drum, bass, other) under the waveform, and phrase tick marks. Hover shows the section, bar number, and which instruments play.
- **Keyboard.** Jump to the next or previous phrase and section. Fits the keyboard-fast listening goal and makes previewing a track quick.
- **Track details.** A structure summary: section count and lengths, vocal-free intro and outro, and where drums drop out.
- Verify at the default and minimum window sizes.
- **Built.** The playing track's map loads as it starts (analyzed then if it has none), into one store shared with the Visualizer (`app/src/store/musicMaps.ts`). The scrubber grows from 40 to 52 px when a map is present so the waveform keeps its height under the 3 px section strip and 11 px of lanes; the map layer is drawn once to an offscreen canvas and copied each frame, so playback redraws cost the same as before. Lane opacity follows each instrument's activity curve. `⌥ ←`/`⌥ →` jump by phrase and `⌥ Shift ←`/`⌥ Shift →` by section; pressing back within 0.75 s of a start goes to the one before, so repeated presses keep moving. Track details gains **Arrangement**: a strip of sections sized by bars, the summary's intro and outro, and the gaps of 4 bars or more between drum spans (from the loaded map, so for tracks that have played this session). Helpers are in `app/src/lib/arrangement.ts`.

## D: cue suggestions

Suggest hot cues at phrase starts where something enters (first downbeat, vocal entry, drums returning). The DJ accepts or edits them, and accepted cues export through the existing Rekordbox XML writer as `POSITION_MARK` elements. Writing Serato `Markers2` into files needs the GEOB encoders the [DJ software sync decision](../decisions/dj-software-sync.md) defers, so it comes later and follows the backup and atomic-write rules.

## E: beatgrid check

Compare the beatgrids Serato, Rekordbox, and Traktor stored (already read by the sync crates) with the analyzed beats. Flag a grid whose downbeat is off by more than a few milliseconds or whose fixed tempo drifts away from a variable-tempo track. A flag for review, never an automatic fix.
