# Music Understanding against Beat This!: beats, bars, and tempo

Measured 2026-12-11 on 112 tracks from `local/music`, macOS 27.2.1 on an M3. The question: when both are available, do Apple's Music Understanding and `Beat This!` agree, where is each stronger, and does Overtone combine them correctly?

## Answer

Neither is the better beat tracker overall. They are good at different things, and Overtone's current rule (Beat This! for everything, Apple only as a fallback) throws away what Apple does better.

- **Tempo octave: Beat This! is right, Music Understanding is not.** Against the file's BPM tag, Beat This! reports half tempo on 1 of 104 tracks. Music Understanding reports half tempo on 20 of 104, and on 23 of 47 drum and bass tracks by its own beats (87 for a 174 track).
- **Tempo precision and grid: Music Understanding is better.** Its mean beat interval is within 0.5 BPM of the tag (allowing for octave) on 100 of 104 tracks, against 94 of 104 for Beat This!. Its beats sit on the same constant grid as Serato's (median spread against Serato's grid 0.01 ms, against 12.5 ms for Beat This!, which snaps to a 20 ms frame grid), and it never leaves a gap in the beats.
- **Downbeats: Music Understanding is better.** Its bars are always 4 beats and keep the bar phase of Serato's grid marker on 73 of 93 comparable tracks (78%), against 55 of 98 (56%) for Beat This!, which also changes bar phase partway through 34 tracks.
- **Where Music Understanding fails:** about 1 track in 20 has a variable or unclear tempo, and it returns a wrong global tempo and a drifting grid (six tracks here, F 0.29 to 0.55 against Beat This!). Beat This! is right on most of those.
- **The two agree on 73 of 112 tracks (65%)** by a simple test (same tempo up to a factor of 2, and 70 ms beat match of at least 0.9). On those 73 the tempo is right in both on all 68 that have a reference. The other 39 are where a human should look.

**Recommendation:** keep Beat This! as the authority for the tempo octave and as the baseline, and use Music Understanding's beats, bars, and mean-interval tempo for the grid when the two agree. When they disagree, keep the Beat This! grid and flag the track for review. Details and what to change are in [Recommendation](#recommendation).

## What Overtone does today

| What | Source that wins | Where |
| --- | --- | --- |
| BPM in the visualizer | Beat This!: `estimate_bpm` (trimmed mean of intervals near the median, folded into 70-190). Music Understanding's `beatsPerMinute` only when the Beat This! models can't load | `analyze_track_beats` in `app/src-tauri/src/commands/player.rs`, `estimate_bpm` in `crates/audio/src/analysis/beats.rs` |
| Beats and downbeats (`BeatStructure`) | Beat This!. Music Understanding's beats and bars only when the models can't load (`music_map::beat_structure`) | same |
| Sections and phrase boundaries | Music Understanding whenever a stored map exists, replacing the DSP segmentation. The Beat This! beat grid underneath is not changed (`music_map::apply_structure`) | `crates/core/src/music_map.rs` |
| BPM in the library | Music Understanding's `beatsPerMinute` field, saved as the analyzed BPM, ranked below every other source. The Beat This! tempo is not saved to the library (not wired, per [key and BPM](../decisions/key-and-bpm.md)) | `music_map::save` |
| Half and double | A tooltip offers BPM/2 and BPM x 2 only when the shown BPM came from analysis (Music Understanding). Nothing reconciles the two systems; `bpm_disagrees` is set when sources are more than 1 BPM apart, which includes a half-time reading | `app/src/lib/format.ts` |

Two consequences show up in the numbers below: the library BPM comes from the system with the worse octave and a less accurate tempo field, and the sections drawn over the visualizer follow Apple's bars while the grid under them is Beat This!'s.

## Method

- **Sample:** 112 tracks, stratified by folder (47 drum and bass, 36 house, 29 garage), 67 mp3 and 45 FLAC, median 276 s, longest 600 s, two over 8 minutes, plus the 7 largest files. 104 have a BPM tag, 100 have a Serato beat grid (40, 34, 26 by genre); the rest are the control for "no reference".
- **Beat This!:** the Core ML fp16 build on the Neural Engine ([compute units](compute-unit-usage.md)). It is the same network and mel front end as `rten`, so `rten` was run as a spot check on 80 of the tracks.
- **Music Understanding:** `overtone-cli apple analyze --only rhythm --json`, beats, bars (downbeats), and `beatsPerMinute`. Section starts came from `--only structure` on 38 of the tracks.
- **References:** (1) the BPM tag Serato wrote; (2) the Serato beat grid in the file (`Serato BeatGrid`), a single constant-tempo marker in 895 of the 898 files that have one. Serato's grid is not independent ground truth: 898 of the 1,018 FLAC and mp3 files in the library have one, so many are Serato's own analysis rather than DJ-reviewed, and the marker is assumed to be bar 1. For drum and bass Serato's grid is half tempo (87 for 174): the grid BPM is half the tag on 37 of 40 drum and bass tracks.
- **Scoring:** beat F-measure with a 70 ms and a 30 ms window, greedy one-to-one matching. "Agree on tempo" allows a factor of 2. Offsets are the median signed offset of matched beats (Apple minus Beat This!).

## Tempo

Absolute error against the tag and against Serato's grid BPM, allowing for octave (so this is precision, not the octave choice):

| Tempo from | Within 0.5 BPM of tag | Within 0.5 BPM of Serato grid | Within 0.2 BPM of tag |
| --- | --- | --- | --- |
| Music Understanding, mean beat interval | 100 of 104 | 99 of 100 | 98 |
| Music Understanding, `beatsPerMinute` field | 94 of 104 | 93 of 100 | 88 |
| Beat This! Core ML, trimmed mean | 94 of 104 | 94 of 100 | 82 |
| Beat This! `rten`, trimmed mean (73 and 71 tracks) | 66 of 73 | 69 of 71 | 49 |

Music Understanding's `beatsPerMinute` field is worse than the mean interval of its own beats on 9 tracks (by 0.6 to 9 BPM), all of them with beat intervals varying by 5% or more. Overtone saves the field.

The octave choice, against the tag, using the tempo each system reports (Beat This! as the app shows it):

| | Within 0.5 BPM | Half of tag | Double of tag | Other |
| --- | --- | --- | --- | --- |
| Music Understanding, all (104) | 70 | 20 | 4 | 10 |
| Music Understanding, drum and bass (42) | 15 | 18 | 4 | 5 |
| Music Understanding, house (36) | 30 | 2 | 0 | 4 |
| Music Understanding, garage (26) | 25 | 0 | 0 | 1 |
| Beat This!, all (104) | 88 | 1 | 6 | 9 |
| Beat This!, drum and bass (42) | 29 | 0 | 6 | 7 |

- Drum and bass decides it. Music Understanding is at half tempo on 23 of 47 drum and bass tracks by its beats (22 more at full tempo, 2 other), 2 of 36 house, 1 of 29 garage. Beat This! differs from the tag's octave on 7 of 104 (one half, and six doubles that are tags at half tempo), Music Understanding on 24 of 104 (20 halves, 4 doubles).
- The 6 Beat This! "doubles" and 4 Music Understanding "doubles" are drum and bass tracks whose tag itself is half (86 to 89.3, all with a Serato grid at the same half tempo). They are a library choice, not an error, which is why the octave should be flagged rather than corrected.
- The half-time grid is mostly a valid grid at 2x. On the 26 tracks where Music Understanding is at half of Beat This!, the median share of its beats within 70 ms of a Beat This! beat is 94% (86% within 30 ms), and they cover 52% of Beat This!'s beats, so they are every second beat. 16 of the 26 are at least 90% valid, and the other 10 are tracks with drifting tempo or a 10 to 20 ms offset. Serato's own grid is half tempo on drum and bass, so Apple's 87 matches the DJ's grid and the visualizer's 174 does not.
- Where Apple's tempo is wrong beyond an octave, the cause is variable tempo: beat intervals vary by 13% to 18% (coefficient of variation) on Threads, Entanglements, Loa (drum and bass), Fire Away (garage), PRE OP and Carlos (house), against 0 to 0.03 on steady tracks. Beat This! is within 1 BPM of the Serato grid or tag at the right octave on Fire Away, Entanglements, and Threads, and 3.4 BPM off on Loa. Both fail on PRE OP (a 43 s track) and Carlos.

## Beat grid

Tracks where the two agree on tempo (82 of 112, factor 1):

| | Beat F, 70 ms | Beat F, 30 ms |
| --- | --- | --- |
| Drum and bass (22) | 0.93 | 0.88 |
| House (32) | 0.92 | 0.68 |
| Garage (28) | 0.89 | 0.77 |
| All (82) | 0.91 (median 0.95) | 0.77 (median 0.84) |

- **Offset.** Music Understanding's beats are earlier than Beat This!'s by a median of 11 ms per track (flac 8.7, mp3 11.8), but not constant: 4.8 ms on drum and bass, 19.5 ms on house, 8.7 ms on garage, and the spread inside a track is 11.5 ms (median), which is Beat This!'s 20 ms frame grid. 21 of 82 tracks are more than 20 ms apart. The 30 ms score is low for that reason, not because the beats are on different hits.
- **Against Serato's grid on FLAC**, Music Understanding's median offset is +1.3 ms (24 of 34 tracks within 10 ms) and Beat This!'s is +9.8 ms (14 of 33). So Beat This! runs about 10 ms late, and Music Understanding is on Serato's grid.
- **mp3 has a large constant offset** that neither system explains: against Serato's grid both are early, Music Understanding by 43.8 ms and Beat This! by 33.2 ms (median over 47 and 45 tracks), where FLAC is within 10 ms. Apple's offset from Beat This! is the same on mp3 and FLAC (-11.8 against -8.7 ms), so it is how Serato positions mp3 grids (likely encoder delay), not a decoder difference between the two. A grid or cue written back to Serato for an mp3 needs this checked, which is one more reason the grid offset must not be taken from one system's decode without a check.
- **Grid beats found within 30 ms**, after removing each track's own constant offset: Music Understanding median 1.00 on FLAC (32 of 37 tracks at least 0.9) and 1.00 on mp3 (45 of 57); Beat This! 0.89 (18 of 38) and 0.87 (28 of 61). Within a track the error against Serato's grid has a median standard deviation of 0.01 ms for Music Understanding and 12.5 ms for Beat This!.
- **Drift.** Median drift of Apple minus Beat This! across a whole track is 5 ms (90th percentile 12 ms), and only 5 of 82 tracks drift more than 20 ms (a live-played garage track reaches 60 ms). There is no systematic latency growth. The `rten` and Core ML builds give the same beats to the frame (median offset 0 ms), and `rten` against Music Understanding scores 0.90, Core ML 0.90.

## Downbeats and bars

- **Bar length.** All 112 tracks have bars of exactly 4 beats from Music Understanding, as the [outputs inventory](../decisions/music-understanding-outputs.md) found. Beat This! has 4-beat bars for a median 82% of bars (drum and bass 84%, house 79%, garage 61%), and fewer than 90% in 74 of 112 tracks. It allows other bar lengths and uses them often.
- **Agreement.** Downbeat F (70 ms) between the two on the 82 same-tempo tracks is 0.79 (drum and bass 0.87, house 0.81, garage 0.70). Where Music Understanding's downbeat falls on a Beat This! beat, it falls on that track's Beat This! downbeat (bar position 0) in 78 of 82 same-tempo tracks and on all 26 half-time tracks. The exceptions are 3 tracks where Apple's downbeat sits 2 beats into Beat This!'s bar for most of the track and 1 where it sits 1 beat in, all garage (consistency 41% to 80%): the two systems put the bar start half a bar apart.
- **Against Serato's bar structure** (marker taken as bar 1, constant grid, so only a rough check). Share of tracks whose downbeats fall on the marker's bar positions at least 90% of the time: Music Understanding 73 of 93 comparable tracks, Beat This! 55 of 98. Both 50, Music Understanding only 22, Beat This! only 4, neither 16. A constant wrong phase (consistently the wrong beat, so likely the marker is not bar 1 or the tracker has the wrong beat): Music Understanding 14 tracks, Beat This! 9. Bar phase that changes partway through a track: Music Understanding 6, Beat This! 34. House is where Beat This! is weakest (14 of 34 consistent).
- **Where they split by one or two beats**, ear check: the four garage tracks with a constant offset (`We're Not The Same`, `Bogeyman`, `over you`, `Once Upon a Time`).

## Robustness

| | Music Understanding | Beat This! (Core ML) | Beat This! (`rten`, 80 tracks) |
| --- | --- | --- | --- |
| Tracks with a stretch with no beats (gap over 2.5 intervals and 2 s) | 0 of 112 | 35 of 112 | 26 |
| Tracks with 4 s or more of gaps in total | 0 | 22 | 21 |
| Tracks with a gap over 8 s | 0 | 10 | 11 |
| Beats cover less than 90% of first-to-last beat | 0 | 4 | 1 |

- Music Understanding fills breakdowns with the extrapolated grid, so a grid is always available, which suits cue and mix points. Beat This! drops out in breakdowns and intros (a 55 s total gap in a garage track, a 57 s gap in a house track, first beat at 21.7 s and 27 s on two drum and bass tracks). Which is "right" in a beatless breakdown is a matter of taste, but a DJ grid should not have holes.
- Music Understanding's constant-looking grid is only suspect on tempo-variable tracks. Its beat intervals vary by more than 3% on 14 tracks, 6 of them beyond 10%, which is where its tempo and phase go wrong.
- Long mixes: the two 9 and 10 minute tracks (a 600 s Daft Punk FLAC, a 551 s drum and bass edit) are tracked by both to within 0.1 BPM of the tag. On the 551 s track Beat This! has one 7 s gap and a beat F of 0.85 against Apple's grid.
- Section starts: of 603 Music Understanding section starts in 38 tracks, 100% are on its own bars, but 83.6% are within 70 ms of a Beat This! downbeat (92.2% of a Beat This! beat; garage 70%, drum and bass 92%). So 16% of the section bands the visualizer draws sit off the bar lines of the grid drawn with them.

## Speed and cost

Already measured in [compute units](compute-unit-usage.md): Music Understanding about 3.4 s a track and 1.6 W on the Neural Engine, Beat This! about 1.2 s a track on the Neural Engine. The library pass already runs Music Understanding on every track, so using its beats adds no analysis.

## Recommendation

Keep both, and change who owns what. Evidence for each line is above.

1. **Octave and the "is this half time" flag: Beat This!.** It differs from the tag's octave on 7 of 104 tracks (6 of them tags that are at half tempo), Music Understanding on 24 of 104. Do not use Music Understanding's tempo as the displayed BPM on its own, as the library does today.
2. **Tempo value: Music Understanding's mean beat interval, not its `beatsPerMinute` field.** 100 of 104 against 94 of 104. Fold it to Beat This!'s octave (multiply by 2 when Apple is at half). Stop saving the field as the analyzed BPM.
3. **Grid and downbeats when both exist and agree: Music Understanding's beats and bars.** They are gapless, always 4/4, on Serato's grid within 10 ms on FLAC, and hold bar phase far more often than Beat This! (73 of 93 against 55 of 98). On half-time tracks add the midpoints as beats and split each bar in two, since all 26 half-time tracks put Apple's downbeat on a Beat This! downbeat. This also makes the section bands line up with the bar lines (today 16% do not).
4. **Disagreement flag, not an override.** Mark a track "tempo or bars disagree" when the tempos differ by anything other than a factor of 2, or the 70 ms beat match (after halving) is under 0.9, or Apple's beat intervals vary by more than 10%. That is 39 of 112 tracks here (the first two conditions only; the variation test would catch the 6 variable-tempo tracks, which are all among them), mostly a human decision (drum and bass half or double, garage bar phase). Keep the Beat This! grid on flagged tracks, per the project rule that Overtone flags for review rather than silently overriding.
5. **Beat This! stays required.** Not "prefer Music Understanding and skip Beat This!": the octave, the variable-tempo tracks, Windows, Linux, and macOS before 27 all need it.

Not recommended: always Beat This! with Music Understanding only as a tempo second opinion. It leaves the worse grid and bar phase in place and keeps 16% of section bands off the bar lines for no measured gain.

## What this does not establish

- No hand-checked beat or downbeat positions. Serato's grid is a soft reference: it is a constant grid, often Serato's own analysis, with the first marker assumed to be bar 1. "Beat This! is 10 ms late on FLAC" means late relative to Serato.
- 112 tracks from one DJ's library (three genres). Techno, hip hop, and live-played material are untested; the one hip hop and live-leaning cases (Daft Punk, Justice, a mash-up) were fine on tempo but are few.
- The mp3 offset against Serato is measured, not explained. It needs a check in Serato before any grid is written to it.
- Core ML fp16 stood in for Beat This!; `rten` was run on 80 tracks as a spot check and agrees (beat F 0.91 between them, same tempo and gap behavior). I did not run the production streaming path of the app, though the crate documents it as bit for bit the same as the one-shot call used here.
- Whether the half-time-grid midpoints are exactly right on tempo-variable drum and bass tracks: 10 of 26 half-time tracks had under 90% of Apple's beats within 70 ms of Beat This!, so the midpoint step needs the same agreement check.
- The 70 ms and 30 ms scores treat both systems symmetrically; a human checking by ear would be the real test, starting with the 39 flagged tracks.
