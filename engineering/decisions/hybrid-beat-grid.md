# Hybrid beat grid: Beat This! for the octave, Music Understanding for the grid

When both Beat This! and Apple's Music Understanding have analyzed a track, Overtone uses each for what it measured best and flags disagreement for a person to check. The measurements and the reasoning are in the [beat tracker agreement spike](../spikes/beat-tracker-agreement.md); this page records what was built and the choices the spike left open.

## Policy

1. **Beat This! decides the tempo octave** and whether a track is half time.
2. **The tempo is Music Understanding's mean beat interval** (60 over the average gap from its first to its last beat), folded to Beat This!'s octave. The framework's `beatsPerMinute` field is no longer saved as the analyzed BPM.
3. **When the two agree, the grid is Music Understanding's**: its beats, and its bars as downbeats. On half-time tracks (Music Understanding at half Beat This!'s tempo) a beat is added halfway between each pair and each bar is split in two, so the grid is at Beat This!'s octave.
4. **When they disagree, the Beat This! grid stays and the track is flagged** (`GridReview`). Nothing is overridden silently.
5. **Beat This! stays required.** With only one source, behavior is unchanged: Beat This! alone, or Music Understanding alone when the Beat This! models can't load.
6. Music Understanding's sections still replace the DSP ones whenever a map exists, so on a fused grid the section bands start on the bar lines.

## Agreement test

All thresholds are named constants in `crates/core/src/beat_fusion.rs`.

| Constant | Value | Meaning |
| --- | --- | --- |
| `MATCH_WINDOW_SEC` | 0.070 | Beats within 70 ms are the same beat (greedy one-to-one) |
| `MIN_BEAT_MATCH` | 0.9 | Same tempo: F-measure of the two beat lists. Half time: share of Music Understanding's beats on a Beat This! beat |
| `MIN_MIDPOINT_MATCH` | 0.9 | Half time: share of the added midpoints on a Beat This! beat |
| `MAX_INTERVAL_VARIATION` | 0.10 | Coefficient of variation of Music Understanding's beat intervals |
| `TEMPO_RATIO_TOLERANCE` | 0.03 | How close the tempo ratio must be to 1 or 2 |

The checks run in this order and the first failure sets the reason:

1. Tempo ratio is not 1, 2, or 1/2: `tempo_disagrees`.
2. Music Understanding at double Beat This!'s tempo: `octave_disagrees`. Fusing would need to pick which of every two of its beats to keep, so it is left to a person.
3. Beat match (or midpoint match on half time) under the threshold: `beats_disagree`. This is the check the spike found 10 of 26 half-time tracks fail.
4. Interval variation above the threshold: `tempo_varies`.

The spike defined the beat match and the 10% variation but not the tempo ratio tolerance. 3% is a judgment: steady tracks agree within 0.5 BPM, and anything looser than 3% that still matches beats is caught by the other checks. Revisit it with the manual checks below.

## Where things live

- `overtone_core::beat_fusion::fuse` is pure: Beat This! `BeatStructure` and the stored `MusicMap` in, a `Fusion` out (the structure to show, the `Outcome`, the measurements, and a `reason()` string with the numbers). `combine` adds the cases of no map and of a placeholder Beat This! grid.
- The Beat This! cache (`beats/<audio hash>.json`) holds Beat This! alone. The fusion is rebuilt from the cache and the stored map each time a track is opened, which is cheap, so a cached grid never mixes sources and a re-analysis by either source is picked up.
- `BeatStructure.model_used` names a fused grid `<beat this model>+apple_music_understanding`. `BeatStructure.grid_review` carries the flag. Older caches without the field load as no flag.
- The flag and the fused tempo are saved to the library (`beat_fusion::save`) by the library pass and when a track is opened in the Visualizer. The pass (`music_pass`) maps first, then runs Beat This! on each mapped track not yet compared, one at a time because both models use the Neural Engine. `analyzed_key_bpm.grid_checked_version` records what has been compared; a new map, changed audio, or a higher `BPM_ANALYZER` version makes a track due again. **Bump that version with any threshold change**: the next pass then recomputes every flag from cached results. On 30 drum and bass tracks on an M3 the grid stage took 48 s (1.6 s a track) with nothing cached and 7 ms with the beats cached. The flag is `analyzed_key_bpm.bpm_review` with the audio hash it was computed from, so it is ignored once the audio changes. It reaches the app as `KeyBpm.bpm_review`.
- The existing `bpm_disagrees` flag compares tempo readings from files and DJ apps, and deliberately excludes Overtone's own analysis. The grid flag is a separate field because it compares two analyses and is about the beat grid, not only the tempo.

## Check on real tracks

On 21 tracks from `local/music` (7 each of drum and bass, garage, and house, every 11th file, Core ML Beat This!), 14 fused (12 at the same tempo, 2 at half time) and 7 were flagged: 14 of 21 is 67%, close to the spike's 65% agreement rate. Five of the 7 flags were half-time tracks whose midpoints matched under 90% (68% to 87%) while Music Understanding's own beats matched at 90% or more, which is the failure the spike warned about. One was a tempo that differed by more than a factor of 2 and one was a same-tempo track with a beat match of 0.85. None were single-source. This is a sample, not a measurement; the manual checks below decide whether the flagged tracks were right to be flagged.

On a second sample of 30 tracks, all drum and bass (every 8th file of `local/music`, run through the library pass), 23 were flagged: 19 `beats_disagree` and 4 `tempo_disagrees`. Ten of the 19 had at least 90% of each source's beats matching and failed only on the midpoints (60% to 88%), which is what Beat This! dropping to half time for part of a track looks like. Listen to some before changing `MIN_MIDPOINT_MATCH`.

## Existing data

No library-wide rescan, and no data is deleted.

- Stored Music Understanding maps stay valid (`DERIVE_VERSION` is unchanged).
- Analyzed BPMs already saved from the framework's `beatsPerMinute` stay until the track is opened in the Visualizer with a fused grid, which replaces the value. Map passes don't save that value; the grid stage of the same pass supplies the fused one. A track that is flagged keeps its old value (the Beat This! tempo is still not saved to the library).
- Beat This! caches are unchanged.

## Not done

- A flagged track can't be marked as checked, and you can't choose which grid it keeps, so it stays under the **Check grid** filter.
- Phrase boundaries from the DSP segmentation stay when a track has no Music Understanding sections. They are not snapped to the fused bars.
