# Manual verification checklist

Use [the short pass](#short-verification-pass) to choose what to test. The sections below hold detailed scenarios, past results, and research questions. Record the build, device, and what you saw when marking a check complete.

Use copies, never your real library. The `local/` testing ground (see [AGENTS.md](../AGENTS.md#audio-files-and-dj-database-safety)) holds APFS clones of the DnB, Garage, and House `My Favourite` folders and copies of your Serato data. Debug builds refuse to write under `~/Music` and the DJ apps' data folders, so run write tests against `local/` or a scratch copy.

Commands below assume a scratch library so your default one stays clean:

```bash
alias ot='cargo run -q --release -p overtone-cli -- --library /tmp/overtone-verify.sqlite'
```

## Short verification pass

For a feature or fix, run the row that covers your change and the detailed cases it affects. For a release, use the rows for the builds and workflows the release includes, then check the applicable [milestones](#checks-tied-to-a-milestone). Use the same scratch tracks across sessions.

| Setup | Start here |
| --- | --- |
| Desktop app on each platform you ship | Open the packaged app, scan a scratch folder, play and scrub a track, then open its inspector at the default and minimum window sizes. See [desktop interface](#desktop-app-interface), [library health](#library-health), [library backups](#library-backups-and-recovery), [playback quality](#playback-quality-listen), and [Linux desktop](#linux-desktop-app). |
| Scratch audio files or a USB stick | Audit a known good and flagged file. If the change writes tags, converts audio, or exports to a player, run that operation on a copy and listen to or reopen the output. See [quality analysis](#quality-analysis-listen-and-look), [field writes](#field-writes-meta-apply), [conversion](#lossless-conversion), and [USB export](#usb-export-for-players). |
| Real DJ app with a throwaway library | Export one test crate or playlist and open it in the target app. Play a track and check that its cue points and other existing DJ data survive. For database writes, verify the backup and the final result. See [Serato](#serato-crate-sync), [Rekordbox XML](#rekordbox-xml-export), [Rekordbox My Tags](#rekordbox-my-tags-masterdb), and [Traktor](#traktor-collection-sync). |
| Android phone and scratch Mac | Play a local track, pair with the Mac, sync, and play a synced track. For an updater change, run the signed-to-signed test. See [Android APK](#android-apk), [companion sync](#desktop-to-mobile-companion-sync), and [Android updater](#android-in-app-apk-updater). |
| Linux home server and phone | Start the service, scan a scratch folder, then pair and play one track. For server or sync changes, run the matching cases in [home server](#home-server-overtone-server). |
| Listening and visual checks | Pick one track with clear vocals and one instrumental. For a change to Track maps, check the vocal lane and phrase or section boundaries. For a visualizer change, check the affected scene during playback, pause, and resize. See [Track maps](#cross-platform-track-maps-umxhq--yamnet-on-rten), [music data on the native stage](#music-data-on-the-native-stage), and [visualizer playback](#visualizer-playback-and-appearance). |
| Distribution and updates | Launch the packaged app on the affected platform and test install or upgrade when packaging, signing, or the updater changed. See [release packaging and updater](#release-packaging-and-updater) and [releasing](releasing.md). |

### Checks tied to a milestone

- **Before relocation step 8b**, run the [relocation groundwork](#relocation-groundwork-before-step-8b) and the real-app round trip for the DJ target you plan to support. These checks determine which files must be updated together.
- **Before shipping cross-platform Track maps**, resolve the instrumental vocal false positive and complete the desktop fallback verification in [#134](https://github.com/JacksonFergusonDev/overtone/issues/134).
- **Before the first signed desktop release**, follow [the release setup](releasing.md#secrets) and verify [packaging and the updater](#release-packaging-and-updater) on the supported builds.

Use the detailed cases when the change affects that behavior, a bug needs reproducing, or a release depends on that coverage. Revisit benchmark and research sections when changing the subsystem they describe.

## Setup

- [ ] Open the app at the default and minimum desktop window sizes and on an Android phone. Check that **Vibes** opens first, **All Tracks** is easy to reach, and nested vibes open their filtered tracks. On Android, check the bottom bar order (**Vibes**, **Sets**, **Double**, **Tools**, **Settings**) and that **Vibes** stays selected while browsing a nested vibe. Open Settings, return to the same vibe, and press Back to return to the vibe list.
- [ ] On a phone, play tracks with and without covers. Check that swipes skip once in each direction, vertical drags do nothing, and Play and Pause work without expanding. Open the player, seek, change volume and collapse with Back. Check Quick Double, Check playback, the Visualizer and rotation.
- [ ] On a phone, switch tabs rapidly in development and release builds. Check feedback on first and repeat taps, edit a nested vibe, and use Back from a filtered library and each tool. Rotate and verify that navigation stays usable.
- [ ] On Android, check that **Phone name** matches the device name in Settings. Edit it and confirm the Mac lists your chosen name after pairing.
- [x] Scan the testing ground: `ot scan local/music`. Expect about 1,151 tracks and no tag read failures. Checked December 10, 2026: 1,151 tracks. `Tokyo Drift` now reads its tags; its empty `LIST` chunk is flagged by the import check instead ("ffmpeg refuses to open the file").
- [x] Run the audit: `ot audit`. Expect roughly 1,082 pass, 39 warning, 25 suspect, 5 inconclusive (analyzer version 6), taking about 4 to 5 minutes on an Apple Silicon Mac (about 12 without Core ML). Checked December 10, 2026 at version 3: 1,089 pass, 34 warning, 23 suspect, 5 inconclusive; the desktop app's audit gave the same counts. Version 4 moved one Warning to Suspect (see the analyzer version 4 measurement). Checked December 27, 2026 on macOS 27.2.1 arm64 (M3) with release CLI and a fresh temporary library: 1,151 analyzed in 286.1 s; 1,082 pass, 38 warning, 26 suspect, 5 inconclusive, 0 unreadable. 64 flagged for review; nothing deleted or moved. Warning and Suspect differ by one each from the reference.

## Library health

- [x] Browser development build with mock findings at 1280 × 860 and 840 × 560. Verified no horizontal clipping, category filtering, dismissal and restoration, and a new history entry after refresh. Checked December 26, 2026 in Chromium on macOS.
- [ ] In a scratch library, scan tracks that have missing tags or covers, duplicate payloads, long leading silence or clipping, and a stored import problem on a copy with Serato data. Run the quality and integrity tools, refresh health, and compare the findings with the track inspector and import check. Listen and inspect the spectrogram before accepting any audio quality finding.
- [ ] At the default and minimum desktop window sizes, navigate the filters and review actions by keyboard. Dismiss a filtered selection, restore it, and return from each linked workflow. Confirm visible controls and finding details fit at both sizes. Partial check December 29, 2026 (macOS 27.2.1 arm64, bundled debug build fc1cb21, 40-track scratch library): searching for one track showed six findings; dismissing its missing-artist finding changed the totals from 202 open and 0 dismissed to 201 and 1. Filtering to dismissed and restoring it returned the counts to 202 and 0. Refresh recorded a second history point. Window sizes, keyboard navigation, and linked workflows remain open.
- [ ] After dismissing one finding and correcting another in a scratch library, refresh and check the category counts against the prior history point. Quit and reopen the app, then check the same library with `overtone-cli --json health --status all`. Reconnect an offline scratch folder and refresh to verify that its present files leave the missing list.

## DJ sets

The maintainer verified these checks in [PR #194](https://github.com/JacksonFergusonDev/overtone/pull/194).

- [x] Drag left on the set waveform, including past its left edge, and check that nearby text stays unselected and the keyboard focus outline stays hidden. Tab to the waveform to check that the outline remains visible for keyboard navigation. Open and close a chapter's lookup menu and check that the button stays in place. On macOS and Android, check Spotify with and without its app installed and Apple Music on the web. Confirm the search term arrives in the app or browser and that opening a regular metadata link still uses the browser.
- [x] On desktop and Android, seek using the top, middle and bottom of the set waveform. Double-click a set on desktop. Open chapter searches and source and description links, and check where the OS opens each service. Add a genre and filter by it. Replace a file without renaming it and check that Sets refreshes its waveform and metadata.
- [x] At both desktop window sizes and on Android, zoom a playing set and check that the waveform moves smoothly under the centered playhead. Drag both ways and release to seek, click either side of center, and check the start and end of the recording. Select another set and confirm the playing set stays marked when you return to the list. With nested folders, check the relative labels and filtering.
- [x] On Android, open a long Opus set without cached analysis. Check that the overview appears before the recording measurements, then fills in with the full waveform. Check the width and alignment of both playback button rows, and try a SoundCloud chapter search while signed in to the installed app. Check that the track title fills the search and that the same query opens on the web when SoundCloud is unavailable.
- [x] In a scratch library, add a dedicated Sets folder nested in a library root and scan the library. Check that its recordings appear only in **Sets** and that removing the Sets folder leaves the recordings on disk. Verify a folder whose recordings are already in All Tracks gives an actionable message.
- [x] At 1280x860 and 840x560, open a chaptered recording from the scratch Sets folder. Check that the cover and metadata match the file and that search by chapter title opens the right set and timestamp. Check zoom, both time skips, the active chapter, and bookmarks after restarting the app. Try an unchaptered recording with a matching cue sheet and a pasted tracklist.
- [x] On Android, select the same folder Seal writes to, switch apps during the system folder picker, then verify that the result goes to **Sets**. In airplane mode, play a long Opus set, seek deep into it, use screen-off playback and lock-screen controls, and check resume after reopening. Play a Library track and then return to a set to check the two share transport without sharing a collection.
- [x] Listen to a nearly mono recording, a narrow stereo recording and a wider stereo recording from the example set folder. Compare the labels with the measured stereo difference, review full-scale peaks by ear, and check that you can label the recording source yourself.
- [ ] With a Sets folder on an exFAT or FAT drive, open a set and wait for its measurements. Eject and reconnect the drive, choose **Refresh**, and check that the waveform and measurements appear at once instead of being analyzed again. Play a set, pause it, eject the drive, play a different set from the drive so it fails, and check that both sets still resume where you left them.

### Song identification

- [x] Compare three unlabeled "ID" chapters of the Pirapus set in `local/dj-sets/` with the songs Shazam named: "Get Low (Drop Top)" at 10:00, Andromedik "Contact" at 22:09, and "Renegade (Every Day)" at 30:26. The maintainer confirmed all three by ear on January 1, 2027.
- [ ] In the desktop app, play a set from a scratch Sets folder and choose **Identify song** without turning it on first. Check the explanation, cancel, and confirm that nothing was looked up. Turn it on, identify a few songs while the set keeps playing, and check the names, times, and links.
- [ ] Identify a song during a blend, in a house or UKG set, and in a bootleg. Note wrong names and songs that should have been found.
- [ ] Go offline and identify a song: the message says Shazam can't be reached, and the next lookup works once you're back online.
- [ ] On Android, identify a song in a playing set and check that its links open.

## Quality analysis (listen and look)

Render a spectrogram for any track with `ot spectrogram <id or path> --out <file>.png`, and list flagged tracks with `ot ls --needs-review`. Record your verdict with `ot review <track> ok|replace`.

- [ ] The 13 "320 kbps" MP3s flagged Suspect look like 128 kbps sources (flat ceiling at 15.4 to 16.8 kHz). Listen for 128k artifacts (swirly hats, smeared cymbals) and look for better copies:
  - Circadian "Energy In Motion"
  - Junk Mail "Lock Stock"
  - Dimension `UK (Bou Remix)[DUB]`
  - Traumatize & Rodeo "Badge Flasher (VIP)"
  - Konflict "Messiah"
  - La Roux "In For The Kill (High Contrast Remix)"
  - Olivia Rodrigo "Deja Vu (Jakar Bootleg)"
  - Oppidan & Cutty Ranks "Armed & Dangerous"
  - Peggy Gou "It Goes Like (Nanana) (Sammy Virji Edit)"
  - Badflite & RYVM "Where the Sun Goes Down"
  - "01. April 14th 2020"
  - Romy & Fred Again "Strong"
  - A$AP Rocky "Lord Pretty Flacko Jodye 2 (Hntr Remix)"
- [ ] The two lossless files flagged Suspect (hard 15.8 kHz ceiling, and an AAC frame grid) are AAC files wrapped as lossless. Did they come from free or promo downloads?
  - "Adele – Rolling In The Deep (Dimension DNB Remix).flac"
  - "A$AP Ferg – Work (Proppa x Rich DietZ… Tech House Edit).wav"
- [ ] Lossless files newly flagged Suspect because their audio carries an MP3 or AAC frame grid (analyzer version 3). Check where each came from (a store's lossless download is unlikely to be a transcode; a converted rip or promo is likely) and listen on good headphones for lossy artifacts in hats and reverb tails. Mark them Verified OK only if you know the source was lossless:
  - "05 Danger (Habstrakt VIP).flac" (AAC grid, full-band spectrum)
  - "[2020] BRAVE/17 - YUCK.flac" and "18 - DAMN.flac" (MP3 grid, full-band spectrum; is the whole album from MP3s?)
  - Danny Byrd "Sweet Harmony" (AAC grid, 18.6 kHz cutoff)
  - Danny Byrd "Red Mist VIP" (MP3 grid, 20.1 kHz)
  - "Face to Face Again (Seba remix)" (MP3 grid, 20.1 kHz)
  - DJ Luck & MC Neat "Poision" (AAC grid, 18.8 kHz)
  - Y U QT "Hyph Mngo Dub" (MP3 grid, 20.3 kHz, weakest at 5 of 9 segments)
- [ ] Lossless files with a steep wall at 19.7 to 20.8 kHz that stay Warning (at lower confidence) because no frame grid was found: Calibre "Even If", RUFUS "Innerbloom", Koven "The Outlines", Eric Prydz "Sunset At Café Mambo", "All That Matters", "Forbidden Feelingz", Jungle "Back On 74", "Can You Feel My Heart (Sota Remix)", SP.MC "Big Request", "Saving Flowers", Salute "Double Luxury" and "feel the same x softly", efan "SO U KNO" and "WHITE NOISE". Spot-check a few by ear and source. If they all turn out genuine, a clean search may be strong enough to make these Pass; if any is a lossy transcode, note its source codec.
- [ ] MP3 Warnings with a 15 to 18 kHz edge but some content above it (Eric Prydz "Generate", Boys Noize, Odd Mob, Oppidan "You & I", Adam F): check where they came from; they may be fine.
- [ ] Spot-check a few Pass tracks' spectrograms against Spek or a similar tool so the rendering and dB scale look right.
- [ ] Integrity check: run `ot audit --integrity`, then `ot ls --damaged`. On `local/` expect about 16 tracks. Listen to the 14 MP3s whose `ot show` lists `bits_left` errors and note whether any audibly glitch; if none do, those warnings should become edge-only or ignored. Listen to the one MP3 with corrupt frames and confirm the damage is audible. December 10, 2026: 16 tracks, as expected; the listening part is still open.
- [x] Re-run `ot audit --all` after reviewing: your Verified OK and replace decisions are kept. Checked December 10, 2026: a Verified OK and a Replace wanted decision both survived `audit --all`.
- [ ] Free test music (`just setup` downloads it to `local/free-music/`; scanned December 15, 2026: 40 tracks, 35 pass, 3 warning, 2 suspect, no decode errors). Listen to the flagged tracks and confirm the verdicts: `DADA156/01USAKingsRap3000.flac` and `DADA156/03USAKingsUSABoogie2000.flac` (suspect: both say decoded from a lossy MP3 or AAC; the second also has 9,300 clipped runs, so listen for harshness), `exp041/milieu_-_01_-_blue_islands.flac` (warning: very quiet ambient, and the trained model says Opus while the spectral rules find nothing; decide which is right by ear and spectrogram), and `exp042/box_-_core_-_01_-_core.flac` and `zero057/06Fingerspitzenfuhl.flac` (warning: a steep low-pass near 20 kHz, with the model calling both clean).

## Duplicate detection

- [ ] In a temporary library, index an original track, the same audio with changed tags, a lossy copy, a regular and extended pair, and a remix with a shared drop. In **Duplicates**, run **Find matches** and check the result labels and both Play buttons. Re-run with **Matching encoded audio only** and check that only the payload match appears. Listen to the full pair before deciding whether the extended version is worth keeping.
- [ ] Check an extended version with an added section in the middle and a radio edit with multiple cuts. Compare the result with what you hear. Check that neither result causes a file or crate change.
- [ ] Check the **Duplicates** view at the default and minimum window sizes. Confirm paths wrap, controls remain reachable, and you can navigate the library while a search runs. Start a search over a large library, choose **Stop**, and check that it ends within a few seconds and keeps the matches found so far.

## Metadata lookup

Use a scratch library (`OVERTONE_LIBRARY=/tmp/lookup.sqlite`) over a few clones from `local/music`.

- [ ] `ot meta lookup <tracks>` with MusicBrainz only: for well-tagged tracks, the suggested album, label, and release date are the original release, not a compilation or DJ mix. Note any wrong matches.
- [ ] Look up a remix, an instrumental, and an extended mix of tracks you know: a remix gets the remix's release (not the original's), an instrumental gets nothing from the vocal version, and an "(Extended Mix)" file still gets the original's album and label. Note any wrong or missing suggestions.
- [ ] Look up tracks that appear on several releases (single, album, then compilations): the suggested album and year are the earliest official single, EP, or album, never a compilation, and the track number is a plain number, not a vinyl side such as "B6". Check that the suggested album is the standard edition, not a deluxe or "Ultimate" one, unless that is the one you own.
- [ ] Look up Calibre "Fire & Water" (about 409 s): the suggested album "Interphaze / Fire & Water" comes from a MusicBrainz recording with no length, tried after the closest-length one had only compilations. Confirm by ear or by the release that it is the same track and version, and note whether trying candidates without a length is too loose.
- [ ] Look up a track with a slightly misspelled artist tag and one by a different artist with a similar name: the typo still gets suggestions, the similar name gets none.
- [ ] Add an AcoustID key (`ot meta config --acoustid-key`), then look up a track with deliberately wrong tags: AcoustID still identifies it.
- [ ] Add a Discogs token and look up a few electronic releases: labels, catalog numbers, and `store_genre` styles are right.
- [ ] A wrong key or token reports that the provider refused it and the run carries on with the others.
- [ ] Accept and reject a few suggestions; `ot meta show` shows accepted values as "lookup: <provider>", and rejected ones don't come back on the next lookup.

## Lossless conversion

Convert clones only: `cp -c` a few Serato-analysed WAV and AIFF files into a scratch folder, add it with `ot roots add`, scan, and run `ot convert --all --write`.

- [ ] Add the converted FLACs to Serato DJ (in a throwaway library): cue points, loops, colors, beatgrid, and the waveform overview match the original WAV's, without reanalysis.
- [ ] Rekordbox and Traktor read the FLAC's title, artist, BPM, key, Comment, and artwork.
- [ ] Listen to a converted FLAC against its WAV: identical (the converter already compares every sample; this checks playback).
- [x] `ot convert <track> --discard` removes only the FLAC. Checked December 10, 2026 on a clone: only the FLAC went; the WAV's checksum was unchanged.

## Import check

Use clones in a throwaway Serato library. `ot scan local/music`, then `ot ls --import-problems` and `ot ls --import-issue ape_tag`.

- [ ] Confirm what Serato's `bcrt` track flag means: open three of the MP3s with `bcrt` set in `local/serato/_Serato_/database V2` (see [import check](decisions/import-check.md#seratos-own-flags)) in Serato DJ and check whether they show as corrupt.
- [ ] Repair clones of three flagged MP3s with APE tags (`ot repair <track> --write`) and import the repaired copies into a throwaway Serato library. If Serato no longer marks them corrupt, APE tags should become a Problem finding and the repair offered for them by default.
- [ ] Import a repaired FLAC that had an ID3 tag in front of it and a repaired `.mp3` renamed to `.m4a` into Serato, Rekordbox, and Traktor: all three read and play them.
- [ ] Import `Tokyo Drift (Keenan Mathias Remix).wav` (empty `LIST` chunk, which ffmpeg refuses) into each app and note which refuse it.
- [ ] Download a file and interrupt it partway (or `head -c` a copy), scan, and check that it is listed as Truncated and that Serato refuses or misreads it. December 10, 2026: a halved MP3 (with a Xing or Info header), FLAC, and WAV are all listed as Truncated. An MP3 without such a header can't be: it's reported as junk after audio, a caution. The Serato part is still open.
- [ ] Import the MP3s the new rules flag on `local/` (trailing junk, a Lyrics3 tag, the Xing byte count on `Tom Santa - Rainfall`) into a throwaway Serato library and note whether Serato flags or misreads any. If none does, the Caution severity is right.
- [ ] Repair clones of the three Lyrics3 MP3s and import the copies into Serato: they play, and the cue points still line up.
- [ ] Import a file whose first frame is an FFmpeg Info frame (any file flagged **Info frame may shift cues**) into Rekordbox and into Traktor, analyse it in both, and compare the beatgrid's first beat and a cue point placed in one app: they should sit about 26 ms apart. Then re-encode a copy with `ffmpeg -i in.mp3 -c copy -write_xing 0 out.mp3` and check that the offset is gone.
- [ ] Open an M4A that Overtone flags for damaged Serato markers (if any appear) in Serato and check that it reanalyses.
- [ ] In the desktop app, the **May not import** chip, the findings in the inspector, **Repair…**, and the warning in **Sync** read clearly at 1280x860 and 840x560.

## Export copies

- [ ] `ot export --vibe <vibe> --to /Volumes/<USB>` (the default `cdj` format): the AIFF copies play on a CDJ, including an older one without FLAC support, with title, artist, and artwork showing.
- [ ] `ot export <tracks> --to /tmp/phone --format aac`: the copies play in Apple Music on a phone with tags and artwork.
- [ ] Listen to a 24-bit/96 kHz track exported with `--format cdj` against the original: no audible difference beyond the lower resolution, no clicks or pitch change.

## USB export for players

Use a spare stick. Format it as FAT32 (MS-DOS) in Disk Utility.

- [ ] `ot export --vibe <vibe> --player cdj-2000nxs --to /Volumes/<USB>/Set --dry-run` lists FLAC and hi-res tracks as converted and the stick as FAT32, and writes nothing.
- [ ] Export for real and plug the stick into a CDJ-2000NXS (or any player without FLAC). Every track loads and plays, with title, artist, and artwork. Copied MP3s and WAVs sound identical to the originals.
- [ ] On a CDJ-3000 or CDJ-2000NXS2, export with `--player cdj-3000`. FLAC and 96 kHz files are copied, not converted, and play.
- [ ] Copy an AAC above 320 kbps (`097 - MJ Cole - Crazy Love.m4a` is 367 kbps) to the stick in Finder and play it on a CDJ. If it plays, the manuals' 320 kbps limit is conservative and Overtone could copy these instead of converting them.
- [ ] Format a stick as exFAT and confirm Overtone refuses it. If you have a CDJ-3000, check whether it reads exFAT sticks with current firmware.
- [ ] On an XDJ-RX (or note if unavailable), confirm an HFS+ stick isn't read, as the manual says.
- [ ] In the desktop app's **USB stick** card, check and export a vibe to a stick. The table lists converted tracks with reasons, and **Export** stays disabled after you change a player until you check again.
- [ ] At 1280×860 and 840×560, open **Sync → USB stick → Use profile**, save a drive and player combination, and reopen the app. Select a parent vibe and check the layout options and preview with the keyboard. Export an initial set and confirm **Check changes** then reports the copies as unchanged.
- [ ] On a spare FAT32 stick, export a vibe with nested folders and the M3U8 option on. Open the playlist in a player that supports M3U8 and browse the same folder tree on the target CDJ. Check that the copied and converted files load and play with the expected tags.
- [ ] On the same stick, edit one source tag, edit a different destination copy in Finder or a tag editor, and remove another destination copy. Verify the preview distinguishes the update, external edit, and missing drive copy. Cancel or interrupt a run while writing, reconnect the stick, and verify the next run skips completed copies and restores only the missing or pending copies. Confirm that an unrelated file on the stick remains readable.
- [ ] On Linux, save a profile pointing into a removable drive mounted under `/media`, `/run/media`, or `/mnt`. Check that the preview and export refuse a disconnected drive when its mount directory still exists. Reconnect it and check that the profile can export to the drive again.

## Tag writing (Comment hashtags)

Do this on clones, never originals: `cp -c -R local/music /tmp/tag-test`, then `ot scan /tmp/tag-test`, add vibes with `ot vibe add <vibe> <tracks…>`, preview with `ot tag mirror`, and write with `ot tag mirror --write`. Include at least one ID3v2.3 MP3, one ID3v2.4 MP3, a FLAC, a WAV, and an AIFF, each previously analyzed in the DJ app (so it carries cues and beatgrids).

- [ ] Serato DJ: cues, loops, beatgrid, track color, and the waveform overview are intact after the write. The Comment shows the hashtags. A smart crate "Comment contains `#vibe`" matches the right tracks.
- [ ] Rekordbox: after Reload Tag, hot cues, memory cues, and the beatgrid are intact, and the Comment shows. Note whether the changed file size or modification time alone makes Rekordbox reanalyze the track.
- [ ] Traktor: after Import Metadata, cues and the beatgrid are intact, the Comment shows, and it doesn't reanalyze.
- [ ] Existing Comment text survives: a file with Mixed In Key text (for example `8A - Energy 6`) or a Rekordbox `/* tag */` block keeps it, with hashtags appended.
- [ ] Files the old writer skipped now write: pick an MP3 with an ID3v2.3 tag holding `TSOP` or duplicate `TXXX` frames, a FLAC with lowercase field names, and a WAV with no tags at all (Overtone appends an `ID3` chunk at the end). After the write, each DJ app shows the Comment and every other field as before, and Serato, Rekordbox, and Traktor still see the WAV's cues.
- [ ] `ot tag restore --write` puts the original Comments back, and the DJ apps show the originals after reloading tags.
- [ ] Finder tags and the creation date on written files are unchanged (Get Info in Finder).
- [ ] WAV with two ID3 chunks (an `ID3` chunk from Mixed In Key, SoundSwitch, or DJUCED, then Serato's `id3` chunk; `local/music` has seven, for example `DON DARKOE - Backside Boys 2024 - 6A.wav`): after a Comment write, Serato still shows the cues, loops, beatgrid, and overview, and its play count keeps counting. Serato, Rekordbox, Traktor, and Mixed In Key each show the new Comment; note which chunk each app reads if any shows the old one.
- [ ] Unsynchronised MP3 tags (`Visages - Early Morning.mp3`, `Oppidan & venbee - over you (Extended Mix).mp3`): after a Comment write and a field write with non-Latin text, the artwork still shows in Finder, Serato, Rekordbox, and Traktor, and each app shows the new values.
- [ ] The experimental-flag MP3 (`Eric Prydz - Pjanoo (High Contrast remix).mp3`): after a write, Serato keeps its cues and beatgrid and shows the Comment.
- [ ] Files lofty couldn't read before (MP3s with a Beatport `UFID` frame such as `Cabin Fever - Hard Goin (Original Mix).mp3`, and `Tokyo Drift (Keenan Mathias Remix).wav` with an empty `LIST` chunk): after a rescan Overtone shows their title, artist, and key, and after a write Serato and Rekordbox still load them with cues intact.

## M4A tag writes

Do this on clones of M4A files that Serato has analyzed (so they carry cues and a beatgrid), one AAC and one ALAC, plus an M4A encoded by another tool (XLD, Music.app, or ffmpeg). Scan the copies with a scratch library, add a vibe, run `ot tag mirror --write`, then set a title, key, BPM with a decimal, label, and track number with `ot meta set` and run `ot meta apply --write`.

- [ ] Serato DJ: cues, loops, beatgrid, track color, autogain, and the overview are intact after rescanning tags. The Comment shows the hashtags, and the new title, key, and BPM show. Note whether Serato reads the label and remixer from an M4A at all.
- [ ] Rekordbox: after Reload Tag, hot cues, memory cues, and the beatgrid are intact, the Comment and new values show, and it doesn't reanalyze. Note which of key, BPM, label, remixer, and ISRC it reads from an M4A.
- [ ] Traktor: after Import Metadata from Files, cues and the grid are intact and the new values show. Note which of BPM (`tmpo` or the decimal value), key, and label it reads.
- [ ] Music.app: the file plays, gapless playback still works (the `iTunSMPB` value is unchanged), and the title, Comment, BPM, and artwork show in Get Info.
- [ ] A CDJ or XDJ plays a written M4A from a USB stick and shows its title and key.
- [ ] `ot tag restore --write` and `ot meta restore --write` put the old values back in every app.
- [ ] An M4A export copy (**Export a copy…**, AAC) shows the key, BPM, and label in the DJ apps.

## Field writes (meta apply)

Do this on clones: `cp -c` a few analysed files (an ID3v2.3 MP3, an ID3v2.4 MP3, a FLAC, a WAV, and an AIFF) into a scratch folder, scan it with a scratch library, set a label, year, grouping, and title with `ot meta set`, and run `ot meta apply --write`.

- [ ] Serato DJ: after rescanning ID3 tags, the new title, label, year, and grouping show, and cues, loops, beatgrid, color, and the overview are intact.
- [ ] Rekordbox: after Reload Tag, the new values show and hot cues, memory cues, and the beatgrid are intact.
- [ ] Traktor: after Import Metadata from Files, the new values show, cues and grid are intact, and it doesn't reanalyze.
- [ ] A FLAC whose label lives in `ORGANIZATION` (or `PUBLISHER`) shows the new label in each app; note any app that reads `LABEL` only.
- [ ] Non-ASCII text (for example `Écoute Records ✓`) shows correctly in all three apps, including in ID3v2.3 files, where Overtone switches the frame to UTF-16.
- [ ] Catalog number, ISRC, release date, and track and disc numbers written by `ot meta apply --write` show in each app that displays them; note which ones each app reads. In particular, check that a FLAC's `3/12` track number shows as track 3 of 12, and that an ID3v2.3 release date in `TXXX:RELEASEDATE` is read by anything at all.
- [ ] `ot meta restore --write` brings the old values back in every app.
- [ ] In the desktop app, the inspector's dot and **Write to file…** appear after editing a field, the confirm dialog lists the change, and **Restore the file's original values** appears after writing.

## Serato crate sync

Test on a throwaway Serato library: a spare macOS user account, or temporarily swap in a copy of `~/Music/_Serato_` and `~/Library/Application Support/Serato` with Serato closed, and restore the originals afterwards. Serato 4 keeps its library in `master.sqlite` and tracks each `.crate` file's size and MD5, so its behavior with externally written crates is the main unknown.

- [ ] With Serato closed, `ot sync serato --dry-run` shows the expected crates under `Overtone`, and `ot sync serato` writes them.
- [ ] On launch, Serato DJ 4 shows the `Overtone` crate with nested vibe crates and the right tracks, in a sensible position in the crate list. December 31, 2026: Serato DJ Pro 5.0.0 imports crates written by hand in the same format. Serato 4, and crates from `ot sync`, are still open.
- [x] The crates survive a second launch: Serato doesn't remove them or rewrite them from its own database. December 31, 2026: passes in Serato DJ Pro 5.0.0 on macOS with a throwaway library.
- [ ] Tracks that weren't in the Serato library before show their metadata correctly.
- [ ] Your own crates outside `Overtone` are unchanged.
- [ ] Renaming a vibe (`ot vibe rename`), syncing again, and relaunching moves the crate; deleting a vibe removes its crate. Backups of replaced crate files appear under `~/Library/Application Support/com.jacksonferguson.overtone/backups/serato/`.
- [ ] `ot sync serato` refuses while Serato DJ is running.
- [ ] Tracks on an external drive sync into that drive's `/Volumes/<Drive>/_Serato_` folder and appear in Serato (no external-drive sample has been tested yet).
- [ ] After syncing a drive, take its tracks out of all their vibes and preview the sync with the drive connected. The preview lists only Overtone's crates on that drive for removal; after applying, Serato shows them gone and your own crates unchanged. Unplug the drive and preview again: a warning names it, and the rest still syncs.
- [ ] Serato DJ 3.x, if you still use it, also picks up the crates.

### Blocks and saved transitions

Use a throwaway Serato library for the sync checks. Serato's own handling of ordered crates passed on December 31, 2026 ([results](decisions/dj-software-sync.md#what-serato-dj-pro-500-does-with-written-crates-december-31-2026)); these check what Overtone writes.

- [ ] Make a block of four tracks that is not in title or artist order, and sync. Serato shows it under **Overtone > Blocks** in block order, without clicking a column.
- [ ] Reorder the block and sync again. The preview says the order changes, and Serato shows the new order.
- [ ] Reorder the crate in Serato, quit, and preview a sync. The preview lists a new order, and applying it brings back Overtone's.
- [ ] Import the Rekordbox XML and load the Traktor collection: the block's playlist is in order in both.
- [ ] In the packaged app, save a transition in Quick Double with a changed nudge, bar offset, and preset. Open it from the block after a restart: it sounds the same.
- [ ] Make a planned set of two blocks and sync. Serato shows it under **Overtone > Planned Sets** with the tracks of both blocks in order.
- [ ] Judge whether the good matches under a block are useful next tracks, and whether the facts between two tracks are the ones you want to see.

### Serato smart crates

Use a throwaway Serato library. The development machine's `local/serato/_Serato_/SmartCrates` is empty, so no real `.scrate` has been parsed yet.

- [ ] Create a few smart crates in Serato (a text rule, a BPM rule, an added-date rule, match all and match any, one inside a parent crate), quit Serato, and run `ot sync serato-smart-crates --serato-dir <_Serato_>`. Each crate's rules, match mode, and track count match what Serato shows. Also run it with `--json`.
- [ ] `OVERTONE_SERATO_DIR=<copy of _Serato_> cargo test -p overtone-sync-serato parses_every_smart_crate_in_a_local_copy -- --nocapture` parses every smart crate cleanly. December 10, 2026: the `local/serato` copy has no smart crates, so this needs smart crates made in Serato first.
- [ ] Make a smart crate named `Overtone` (or `Overtone` with a child named like a vibe), run `ot sync serato --dry-run`, and see the warning and no colliding crate in the plan. After a real sync, Serato shows your smart crate and the other Overtone crates, and the smart crate's rules and tracks are unchanged.
- [ ] After any `ot sync serato`, every smart crate is still listed in Serato with the same rules, and the `.scrate` files are byte-identical to before (`shasum` them before and after).
- [ ] The Sync view's Serato plan lists the smart crates in a collapsed "read-only, never changed" section.

### Serato cues, loops, and beatgrid in `show`

Use clones from `local/music` (`cp -c`), never the originals.

- [ ] `ot show <track>` for a track you set cues and loops on in Serato lists the same number of cues and loops as Serato's cue pads, and the beatgrid BPM matches Serato's BPM display (to two decimals) for a track with a single constant grid.
- [ ] `ot show --json <track>` shows cue positions (`position_ms`), colors, and names that match what Serato shows, including a track whose cues have non-Latin names.
- [ ] A track where you locked the beatgrid in Serato shows `beatgrid locked`.
- [x] A track you've never loaded in Serato shows no Serato line. Checked December 10, 2026: a freshly generated WAV shows no Serato line.
- [ ] After `ot tag mirror --write` on a clone, `ot show` reports the same cues, loops, and beatgrid, and Serato still shows them (reload the track).

## Rekordbox XML export

Use a throwaway Rekordbox library (a spare macOS user account, or back up Rekordbox's data folder first). Importing only reads the XML and adds to the Rekordbox collection, but it does add tracks. Export from the scratch library with `ot sync rekordbox --out /tmp/overtone-verify/rekordbox.xml`.

- [x] `ot sync rekordbox --dry-run --out <file>` lists the expected playlists and writes nothing, and the real run writes the file. A second run reports it is already up to date. Checked December 10, 2026: dry run wrote nothing, the first run wrote the file, the second reported "Already up to date", and a vibe rename rewrote it.
- [ ] In Rekordbox 6 or 7, Preferences > Advanced > Database > rekordbox xml > Imported Library points at the file, and the `rekordbox xml` view in the sidebar shows an `Overtone` folder with the vibe tree. A vibe with child vibes shows as a folder starting with a playlist of its own tracks.
- [ ] Importing a playlist adds its tracks with the right title, artist, BPM, key, and duration, and the tracks play (the `Location` paths resolve).
- [ ] Only if Windows ever ships: Rekordbox on Windows imports a track from a drive letter and one from a network share (`\\server\share`) out of Overtone's XML, and both play.
- [ ] Only if Windows ever ships: Traktor on Windows names each volume after its drive (`VOLUME="C:"`), and a sync finds the tracks already in the collection.
- [ ] Tracks with spaces, `&`, `#`, `%`, parentheses, and accented characters in their file names import and play. Check one name stored in NFD (the form macOS file names usually use) and one in NFC.
- [ ] Renaming a vibe and exporting again shows the new name after Rekordbox reloads the file. Playlists you imported earlier stay in your collection until you delete them yourself.
- [ ] Your own playlists outside the imported `Overtone` folder are unchanged.
- [ ] The export succeeds while Rekordbox is running and the CLI says to re-import. Confirm the process check detects your install: `ot sync rekordbox --json` reports `"rekordbox_running": true` with Rekordbox open and `false` with it closed (the process name and bundle layout are unverified).
- [x] Replacing an existing file leaves a copy under `~/Library/Application Support/com.jacksonferguson.overtone/backups/rekordbox/`. Checked December 10, 2026: the rename run above left the old file under `backups/rekordbox/<timestamp>/`.

## Play history

Built and measured on clones, never with Serato running. See [play history](decisions/play-history.md).

Known limit, nothing to check: the start time of a set played in another time zone is local to that place only when its older `.session` file is there, because that is where Serato keeps the offset. Without one, Overtone uses this computer's time zone.

- [ ] Open **History** in the packaged app and choose **Import from Serato**. It reads your real library, and the numbers look like your own playing. In **Data**, **Rules and export**, check how many plays were found in your library, and that the ones that weren't are tracks you don't have there.
- [x] Chromium development build at 1280 × 860 and 840 × 560 with mock history. Opened **Matches**, reviewed ranked candidates, rejected and restored a candidate, linked and cleared a track, and paged through the list without horizontal clipping. Checked December 27, 2026 on macOS.
- [ ] With the packaged app pointed to scratch copies, review matched and unmatched loads from a real Serato history. Spot-check moved and converted files and distinguish edits by ear or metadata. Compare the load and play breakdown with the original baseline. Review two distinct versions with similar names before accepting a match.
- [ ] In a scratch library, reject a suggestion, link a different track, quit and reopen, and scan after adding a previously missing file. Check that the new file gets a match and your saved decisions are still visible. Compare the same entries with `overtone-cli --json history reconcile --all`.
- [ ] Compare one set you remember with its track list under **Explore**, **Sets**: the tracks, the order, the start time and the date are right.
- [ ] While Serato plays on two decks, open **History** a few times. Serato doesn't stutter or complain, and after you quit Serato and reopen the page the new set appears by itself.
- [ ] Find out when Serato marks a track as played: load one and don't play it, play one for 5 seconds, and play one only in the headphones for over a minute. Then look at the three in **Data**, **Log**.
- [ ] Label a set **Ignored**: the numbers change, and it can be found again under **Ignored** in **Sets**.
- [ ] Turn on the Plays column in **Settings**, **Appearance**, and sort by it.
- [ ] Export a table as CSV and open it in Numbers: accents and commas in titles are right.

## Quick Double deck view

Added with the [deck view](decisions/deck-view.md). The picture itself is covered by tests and stills; it has not been seen running inside the app on any system.

- [ ] In the packaged Mac app, press `V` in Quick Double and play each transition preset. The knobs and faders move when you hear the change, a cut doesn't lag, the platters turn smoothly, a backspin, brake, and loop roll look like they sound, and pausing and scrubbing put every control where it was. Note the delay with Bluetooth output, which isn't compensated.
- [ ] Switch between Quick Double with the deck open and the Visualizer, quickly and in both directions, also by the menu while the deck is starting. No frame of the other picture shows, neither is the wrong size, and the visualizer keeps its scene and look. Repeat with **HDR highlights** on, on a display that supports it.
- [ ] With the deck open, go to Library and back, open and close the shortcuts list and the quick-tag palette, minimize and restore, and resize across the height where Quick Double folds up: the picture follows and never bleeds outside its place. At 840 × 560 with the title bar, both waveforms, the transport, and the whole deck show without scrolling, and **Tune** covers the deck and scrolls.
- [ ] Move the window between displays with different scale factors, and on Windows try 100%, 125%, 150%, and 200% scaling: every label stays on its control.
- [ ] On Windows (DirectX 12) and on Linux (Vulkan, X11 and Wayland), open the deck, resize the window, and switch to the Visualizer and back. Neither was run.
- [ ] In each theme, the picture's surroundings match the rest of the page, and the Deck A and Deck B colors match the waveforms.
- [ ] With **Reduce motion** on, controls still move and the platters only turn during a backspin or brake.
- [ ] With the deck open and playback paused, Activity Monitor shows next to no GPU use.
- [ ] Judge by eye whether it teaches: can a new DJ follow an EQ Blend from the knobs alone?
- [ ] Have someone new to mixing play each preset with captions on. The words match what they see and hear, there is time to read them, and nothing important is covered. Check the explanations of EQ, filters, echo, reverb, and cuts for accuracy.
- [ ] In the packaged app, captions, rings, and lines sit on their controls at 840 × 560, 1280 × 800, and a large window, and in each theme. Screenshots were taken in Chrome with stills behind the page, not in the app.
- [ ] By ear: **Previous move** and **Next move** land early enough to hear the move arrive, **Loop move** repeats without an annoying seam, and **Pause at each** stops as the change is heard, including over Bluetooth.
- [ ] With VoiceOver, playing with captions on announces nothing by itself, and the captions and the list of moves read in order.
- [ ] The Mac menu's **Quick Double** items for captions and moves enable only with the deck open, and their checkmarks follow, including **Without This Move**.
- [ ] By ear, on two tracks with clear bass and vocals, in each preset: **Without this move** (`W`) on every offered move. The difference is the one the **Listen for** line describes, or nothing where the line allows for that. Note any move where leaving it out teaches nothing or misleads, especially the ones marked **It can be subtle.** (the Mid turn in **Double Drop**, the reverb in **Breakdown Blend**, the echo in **Switchup**). Listen also to what says **Too quiet to hear here**, such as **Breakdown Blend**'s high-pass, by turning **Tune**'s filter sweep up and down around it, and judge whether the thresholds suit real tracks.
- [ ] By ear: press `W` repeatedly while a move plays, including during a filter sweep, a backspin, and a loop roll, on speakers and headphones. Nothing clicks or jumps, and two full basslines don't distort or pump unpleasantly.
- [ ] With VoiceOver, turning **Without this move** on or off announces the change once, and nothing else is read as it plays.

## Desktop app commands

Run the desktop app against a copy of your library under `local/` (see AGENTS.md), not real data.

- [x] Start the app with a scratch data folder so it doesn't use your default library: `OVERTONE_DATA_DIR=/tmp/overtone-app pnpm --dir app tauri dev`. Add `local/music` in Settings, scan, and audit; the library fills in without a restart. Checked December 10, 2026 with the release bundle and `OVERTONE_DATA_DIR`: the library filled in after the scan with no restart, and the audit ran. Checked December 26, 2026 on macOS 27.2.1 arm64, dev build 9d503beb: with a scratch data directory, adding local/music and scanning populated 1,151 tracks without a restart (0 missing, 18.0 s). The UI audit was started and cancelled, not run to completion.
- [ ] Playback works for each format WKWebView has to handle: MP3, AAC and ALAC `.m4a`, WAV, AIFF, and FLAC (FLAC in WKWebView is the least certain). Seeking to the middle of a long FLAC or WAV starts within a moment.
- [ ] After adding a folder in the app, audio from that folder plays without restarting (the asset-protocol scope widens in `add_root`).
- [ ] Audio outside library folders can't be loaded by the webview.
- [ ] A removed folder's audio stays playable until the app restarts (Tauri can't narrow the scope again). Confirm that's acceptable.
- [x] A full audit can be cancelled from the UI; finished tracks keep their reports and a second audit starts afterwards. Checked December 10, 2026: 122 tracks kept their reports after Cancel and the second run audited the other 1,029. Bug: cancelling **Audit pending tracks** still starts the automatic track mapping that follows it, which then holds the job slot for about 40 minutes on `local/`. Checked December 26, 2026 on macOS 27.2.1 arm64, dev build 9d503beb with scratch data: cancel finished 34 analyses (32 pass, 1 warning, 1 suspect); the two flagged reports remained in Needs review, and Audit pending restarted with 1,117 remaining. The second run was cancelled after starting; the chained mapping case was not retested.
- [x] Spectrogram PNGs appear under `~/Library/Caches/com.jacksonferguson.overtone/spectrograms/` and are replaced when the audio file changes. Checked December 10, 2026: file names include the file's modification time, so a changed file gets a new image. Old images are never removed (55 files, some from November).
- [ ] While a long job runs (mirroring vibes into Comments for a few hundred tracks, or a Serato, Rekordbox, or Traktor sync), the window stays responsive: you can scroll, select tracks and see their details, and tag vibes. The job's result still matches what you see afterwards. December 10, 2026: during an audit the window stayed responsive (browsing, selecting, the inspector, the quick-tag palette); sync and Comment mirroring jobs not tried.

## Desktop app interface

Check at the default window size (1280x860) and the minimum (840x560). See [Using the desktop app](../docs/desktop-app.md) for the shortcuts.

- [ ] In the packaged app, the sidebar icons look sharp at their 16 px size, and you can tell each view apart without reading its label.
- [ ] In the visualizer picker on a window wider than 1400 px (the icons hide below that), the scene icons look sharp at 14 px, match the scene they name, and the selected scene's dot turns pink. Check both themes.
- [ ] In the packaged app, choose **Settings > Appearance > Sleeve**: the app turns to off-white paper with black text, page titles are in a serif, and the theme survives a restart. The title bar (window buttons and "Overtone") turns paper-colored with dark text at once, and turns back when you switch themes; in **Instrument** it matches the pure black page. Note whether the window flashes navy at launch before the page paints (the window starts navy until the saved theme loads). Open the visualizer and an inspected track: both stay dark. Check the same on an Android phone.
- [ ] In each theme, check the DJ details by eye: the strobe dots creep while Quick Double builds a plan and while the spectrum profile measures, progress bars show LED segments, pressed chips and buttons glow, selected library rows show a pink cue flag at the left edge, the volume and Quick Double sliders have a fader cap you can drag (and a larger one on a phone), and an empty search shows the record and needle. With **Reduce motion** on, the strobe dots hold still.
- [ ] In the packaged app, monospaced text (key caps in the shortcuts list, sort arrows, Quick Double's "→") is JetBrains Mono in all three themes, with no glyph from another font.
- [ ] With **Instrument** on, open the expanded scrubber and confirm the bar numbers on the waveform are drawn in JetBrains Mono, like the labels around them.
- [ ] In the packaged app, choose **Settings > Appearance > Instrument**: the text switches to DM Sans and JetBrains Mono (the fonts load under the app's content security policy), waveforms already on screen change color at once, and the theme is still on after you quit and reopen Overtone, with no flash of navy at launch. Check the same on an Android phone. Partial check December 26, 2026 (macOS 27.2.1 arm64, scratch dev build 9d503beb): Instrument persisted after a dev relaunch, and switching Overtone to Instrument changed the UI immediately. A navy blank window was visible briefly at dev startup before the black library-loading screen. Packaged build, font identity, waveform recoloring, and Android remain unverified.
- [ ] On a phone with an OLED screen, in a dark room, choose the **Instrument** theme: the page and the visualizer's backdrop are fully off, the near-black bars and panels still read as separate from the page, the faint grid is comfortable rather than glaring, and scrolling a long list shows no purple smearing you find distracting.
- [ ] After the CSS modularization, spot-check **Overtone**, **Instrument**, and **Sleeve** across desktop and phone layouts, including **Play History** headings and labels, focus and pressed states, and the **Quick Double** Deck B waveform on light paper in **Sleeve**.
- [ ] Read every (i) explanation (the text is in `app/src/lib/explanations.ts`): each is accurate for how the feature behaves today, plain enough for a DJ who isn't technical, and short. Open a few at the default and minimum window sizes, near the window edges, and on an Android phone, where they open as a sheet and back closes them.
- [ ] Scrolling the Library table with about 20,000 tracks stays smooth, and sorting or typing in the search field doesn't stall noticeably.
- [x] At 840x560 the table drops the Time, Key, and Format columns without overlapping text, and the inspector floats over the table instead of squeezing it. Checked December 10, 2026: no overlap, long artists end in an ellipsis, and the inspector floats over the table.
- [ ] The waveform is crisp on a Retina display, the played part is tinted, and click or drag seeks to the right spot by ear. December 10, 2026: the played part is tinted and `5` seeks to the middle; crispness and seeking by ear are still open. Partial visual retest December 26, 2026 (scratch dev build 9d503beb, macOS 27.2.1 arm64): in the track inspector, clicking at 1:29.70 then dragging to 3:00.09 moved the playhead and elapsed time to those positions, with the played region tinted. Audio and Retina crispness were not assessed.
- [ ] `Space`, `J`, `K`, arrow keys, and `1` to `9` control playback, and none of them fire while typing in the search field or the quick-tag palette. December 10, 2026: `Space`, `I`, `5`, `O`, and `R` work and don't fire while typing in search or the quick-tag palette; `J`, `K`, and the arrows not tried. `?` opens the shortcuts list (confirmed by the maintainer). Checked December 26, 2026 on macOS 27.2.1 arm64, dev build 9d503beb with scratch data: Space toggled playback; J and K switched to the next and previous tracks; 1 sought to 0:33 of 5:30 and Right advanced five seconds. In the quick-tag palette, J, K, 5, Space and Left did not control playback. In search, K, 5 and Space did not control playback. This is a partial retest.
- [ ] `Space` on a focused button toggles playback without also clicking the button. Failed December 26, 2026 on macOS 27.2.1 arm64, dev build 9d503beb with scratch data: focus Search, press Tab to focus Suspect, then Space. The filter activated (1,151 tracks to 1) while playback remained paused at 0:01. A second Space cleared the filter instead of toggling playback. Retested December 29, 2026 in bundled debug build fc1cb21: with a FLAC playing, Tab from Search focused Suspect; Space activated the filter while playback continued.
- [ ] Switch the keyboard to AZERTY (French) and to Dvorak in System Settings > Keyboard > Input Sources. Press the keys printed `J`, `K`, `T`, `I`, and `?`: note whether each runs its shortcut or the one at the same physical key on a US layout. IINA turns off AppKit's per-layout shortcut remapping, and Overtone's shortcuts match keys in the web view, so they may behave differently.
- [x] Open the bundled app, play a track, and quit. `~/Library/Logs/com.jacksonferguson.overtone/Overtone.log` exists, and its first line for the launch names the Overtone version, macOS version, chip, and memory, with no user name or paths. Checked December 29, 2026 with bundled debug build fc1cb21 on macOS 27.2.1 arm64: the launch line reports Overtone 0.1.0, macOS 27.2.1, Apple M3, and 16 GB, without a user name or path.
- [ ] The spectrogram's frequency labels line up with the image, and the dashed cutoff line sits where the energy falls off, in both linear and log scales. December 10, 2026: in linear scale the labels line up. In log scale the cutoff label was clipped at the top edge, and on LAME-style two-step edges the reported cutoff was the end of the faint sfb21 shelf, not the sharp drop (16.7 instead of about 15.5 kHz on `Circadian - Energy In Motion`). Both fixed the same day (analyzer version 4): after re-auditing, check that the label shows below the line in log scale and that the line sits on the drop for that track. December 23, 2026: widened two-step shelf detection to 2.5 kHz and lowered the shelf-over-floor threshold to 6 dB (analyzer version 7) for tracks with wider shelves such as `Oppidan & Cutty Ranks - Armed & Dangerous (Extended Mix) Clean` (15.0 to 16.6 kHz): after re-auditing, confirm the cutoff line sits on the 15 kHz drop rather than 16.6 kHz. Checked December 23, 2026: the cutoff on `Armed & Dangerous` is correct. The version 4 checks on `Energy In Motion` are still open.
- [ ] Open the same three or four tracks in Spek (`brew install spek`) and in the inspector: a genuine full-band FLAC, a 16 kHz transcode, and a track with a 20 kHz wall. Compare by eye: the colours (black through blue, red, and yellow to white), how bright the music reads at each frequency, where the wall sits, the kHz and time ticks, and the dB bar. Brightness should match within a shade or two; note any track where they differ clearly. Old cached images should redraw in the new colours on first open. The free test music has all three: `local/free-music/internet-archive/exp036/exp036_-_101_-_earthman_-_bomvu_precog.flac` (genuine, content to 21.9 kHz), `DADA156/03USAKingsUSABoogie2000.flac` (a 128 kbps MP3 saved as FLAC, wall at 15.8 kHz), and `exp042/box_-_core_-_01_-_core.flac` (a steep low-pass at 20.1 kHz that Overtone judges a genuine master).
- [x] Shrink the window to its minimum size with the inspector open (it floats over the library) and check that the frequency, time, and dB labels don't overlap each other or the image. Checked December 10, 2026: no overlaps at 840x560, but the log-scale cutoff label is cut off (see the spectrogram item above).
- [x] In Needs review, `O` and `R` advance to the next flagged track and playback follows. Judge whether that flow is fast enough for a real triage session. Checked December 10, 2026: both advance and playback follows. Whether it's fast enough for triage is still your call.
- [ ] Dragging selected rows onto a vibe in the sidebar tags them. December 10, 2026: the maintainer found the import overlay took over every row drag, so nothing reached the vibe. Fixed the same day (row drags go through Tauri's drag events, corrected for Tauri's offset from the pointer); the maintainer confirmed in a dev build that the vibe under the pointer lights up and gets the tracks, and that Finder drags still show the import overlay. Recheck once in a release build.
- [ ] The Sync view's Serato Apply, Rekordbox Export, Rekordbox My Tags Apply, Traktor Apply, and Comment tag Apply each match the CLI's result for the same library (run them on the throwaway setups described in the sections above).
- [ ] Focus rings are visible on every control, and text contrast is comfortable in a dark room. December 10, 2026: focus rings seen on the table and fields; not every control checked.
- [x] The inspector's Metadata, Suggestions, and Files sections fit at 840x560 without clipped buttons, and editing a field with the keyboard (Enter saves, Esc cancels) feels quick. Checked December 10, 2026 at 840x560: everything fits; Enter saved a Key edit (source pill, dot, and **Write to file…** appeared), Esc cancelled, Revert restored it.
- [ ] **Look this track up** in a real window with a real network fills Suggestions, and Accept or Replace changes the field's source pill.
- [ ] **Export a copy…** opens the folder picker and the copy plays in Finder's Quick Look. **Convert to FLAC…** on a `local/` clone shows the confirm dialog, then the inspector shows the FLAC, and **Discard the FLAC** removes it. December 10, 2026: **Convert to FLAC…** showed a clear confirm dialog, the inspector showed the verified FLAC, and **Discard the copy** removed it (WAV untouched). **Export a copy…** not tried.
- [ ] **Check files** and batch **Convert to FLAC…** in Settings show progress, Cancel stops them, and an audit can't start while they run. December 10, 2026: **Check files** shows progress, Cancel stops it and the next run resumes with the rest, and an audit is refused while it runs. The **Audit pending tracks** and **Find matches** buttons still look enabled while another job runs. Batch **Convert to FLAC…** not tried.
- [x] After **Check files** on `local/music`, the Library shows a **Damaged** chip with the count `ot ls --damaged` reports, and choosing it lists the same tracks. Checked December 10, 2026: the chip showed 16 and listed the same tracks as `ot ls --damaged`.
- [ ] Native Rust playback plays MP3, AAC/ALAC `.m4a`, WAV, AIFF, and FLAC cleanly at exact pitch across 44.1 kHz and 48 kHz tracks with no clicks or pops on play, pause, seek, or volume change.
- [ ] Load a long FLAC and immediately click near its end on the waveform: playback starts there at once. Play a 1 to 2-hour mix and scrub around it: Overtone's memory in Activity Monitor stays roughly flat (no growth of hundreds of MB), and each seek is silent before the new position with no burst of the old audio. Seek in an MP3 and an AAC `.m4a`: the first moment after each seek sounds clean, with no click or smear. Unplug headphones while playing: sound moves to the speakers without stopping. Disconnect the only output device while playing: playback pauses with a message, and play continues once a device is back. Start the app with no output device available (or with the device busy), play a track, then connect one and play again: the second play works without restarting. Seek repeatedly while playing in Pulsar and check the kicks still line up with the pulses by ear.
- [ ] Opening the **Visualizer** view (from the sidebar or the eye icon in the player bar) renders all six visualizers smoothly at 60/120 fps on Apple Silicon, pauses GPU work when switching back to Library, and resizes cleanly at both 1280x860 and 840x560. Partial check December 26, 2026 (macOS 27.2.1 arm64, scratch dev build 9d503beb): Particles, Black Hole, Pulsar, Ink, Fractal, and Oscilloscope each rendered and animated while playing. Black Hole and Oscilloscope also rendered after reducing the window to about 850x568; controls and timeline remained visible. Frame rate, GPU pause, and exact sizes were not measured.
- [ ] While playing a track in the **Visualizer** view, `Beat This!` (included in the Mac app) locks the `BAR · BEAT` counter and visual pulses to the actual kicks/downbeats by ear, and displays structural sections (intro, buildup, drop, breakdown, outro) along the clickable bottom timeline.
- [ ] In Black Hole, play a house track and a drum and bass track with a clear breakdown and drop. Check that you can tell the elements apart by eye: shock waves across the disk on kicks, thicker and rippling gas on the bass, loops of plasma off the disk on claps, sparks on hats, and knots of light up the jets on downbeats. Check, in the amber look especially, that each kick's ring is easy to follow on its own and that rings only ever travel outward, also while the bass line changes notes. Check that the disk drains before a drop, that it reignites on the drop rather than a beat early or late, and that the shadow stays centered without shaking or twitching. Check at 1280x860 and 840x560, and verify that switching scenes keeps playback running.
- [ ] In Black Hole, judge the drop flash in a dark room at fullscreen, and check that motion stays smooth on a Retina display.
- [ ] In both Library and Visualizer, click Pause and then Play. Check that one click updates the button and audio together. Repeat with Space and with quick pause/resume clicks.
- [ ] In Pulsar, watch the looks change on the configured bar boundary. Check that variations hold while paused or before the beat grid is ready. Open Fractal and check that its looks change on the same bar interval.
- [ ] Set the change interval to 8 bars, then to 16. Verify each interval in Shuffle on a track with an analyzed grid, including after a seek and after pausing near a phrase boundary. No visualizer repeats before the shuffle bag has been exhausted.
- [x] Open Particles while playing a track with quiet passages and heavy drops. Check that the cloud stays calm during quiet sections, visibly expands with bass, bursts outward sharply on kicks before snapping back into shape, flashes brighter on drum hits and treble, and runs smoothly at both window sizes. Checked by the maintainer December 10, 2026: reacts properly to the music; refinements wanted, nothing broken.
- [x] Launch the app. Check that the window opens maximized to fill the screen. Checked December 10, 2026.
- [ ] In Black Hole, wait through two bar intervals. Check that it crossfades from the amber disk to the blue quasar (jets pulse on downbeats) and then to the violet spiral, with the camera swinging smoothly and the shadow staying centered.
- [ ] In Pulsar, play a house track and a drum and bass track with a clear breakdown and drop. Check that you can tell the elements apart by eye: waves across the disk on kicks, vibrating field lines on the bass, glowing cracks and sprays of plasma on claps, glints on hats, the beams flaring on downbeats, and a beam facing you on every other downbeat. Check that the star spins up and the view closes in before a drop, that the supernova lands on the drop rather than a beat early or late, and that ordinary fills don't set one off.
- [ ] In Pulsar, judge the drop flash and the glowing cracks on claps in a dark room at fullscreen, and check that motion stays smooth on a Retina display.
- [ ] Play an audited track and an unaudited track in Fractal from the start. Check that the brightness of the audited one follows its quiet intro and loud drop from its first seconds, while the unaudited one settles within about three seconds.
- [x] In Ink, check that pigment reaches every edge of the window, each kick throws a visible burst, and the scene settles calmly when paused. Checked by the maintainer December 10, 2026: reacts properly to the music; refinements wanted, nothing broken.
- [ ] In Ink, wait through three bar intervals on a track with an analyzed grid. Check that it moves through its three looks with no flash or jump.
- [ ] In Black Hole, Pulsar, and Oscilloscope, change the look twice within a second. The second change blends on from what is on screen, with no jump in color, shape, or camera.
- [ ] Open the **Visualizer** and check that it starts on Particles and that all the visualizer buttons fit at the default and minimum window sizes. Choose Fractal, also by way of Shuffle: a credit appears under the controls without covering the picture's center, fades with them in fullscreen, and opens the author's page in your browser. **Settings > About** lists the same credit.
- [ ] Right after launching the app, open the Visualizer: the picture is up without a wait, and switching between visualizers shows the next one at once while the old one keeps moving until then, with no hitch you can see. Leave the app open for an hour without visiting the Visualizer and check in Activity Monitor that its energy impact and memory stay close to an older version's.
- [ ] Open every visualizer in turn, then go to Library and watch Overtone's memory in Activity Monitor: it drops at once by about what the one on screen held in pictures, and again about a minute later. Open the Visualizer again after that: the last visualizer is up at once, and switching to the others is quick a second or two later. Go to Library and back within a minute: everything is still quick. Return to **Ink** after watching another: its ink is still there, not an empty tank.
- [ ] Switch between all six visualizers (**Particles**, **Black Hole**, **Ink**, **Oscilloscope**, **Fractal**, and **Pulsar**), by hand and in **Shuffle**, thirty times with music playing. The old picture's light travels into the new picture's shape. Nobody has watched this in the app yet, only as frames and a video rendered from a made-up track. Check by eye:
  - It reads as one thing changing shape, not as two pictures on top of each other. Ink to Fractal and back is the hardest case, since both fill the window.
  - Flip through the visualizers with quick clicks: each one is there almost at once, the next starts from what is on screen, and nothing feels like waiting. If it feels slow or rushed, the length is `CLICKED` in `transition/timing.rs`.
  - In **Shuffle**, the change starts on a downbeat and takes about a bar. It should feel unhurried, never like a hold-up. Without a beat grid, or while paused, it starts at once. Seeking while it waits doesn't start it at a random point.
  - Nothing goes white, black, or brighter than the two pictures, and a kick during the change doesn't make the picture jerk.
  - The edges of the window stay filled, with no smears, gaps, or stretched pixels, most of all with **Fractal**, **Ink**, and **Oscilloscope**.
  - The old picture keeps moving during the change, except when you switch again partway. On a slow computer or a big window it may look softer, but nothing in it pops.
  - With **System Settings > Accessibility > Display > Reduce motion** on, nothing travels: one picture softens into the other in place.
  - Resize the window during a switch: it ends at once without a glitch. Switch, then leave the Visualizer at once and come back: the visualizer shows without a ghost of the old one.
- [ ] Open the Visualizer once, then switch to each visualizer for the first time. Check that none stalls on its first frame. Go back to Library, play a new track for a few seconds, then return and check that BPM and the bar counter appear right away.
- [x] Open **Oscilloscope** while playing a track with steady bass notes and transients. Check that the CRT graticule, ticks, and curved bezel look crisp at 1280x860 and 840x560, that the beam locks cleanly on sustained tones with subtle phosphor persistence, settles smoothly to a flat 0V line when paused, and crossfades cleanly through green, cyan, and dual-trace amber on the bar interval. Checked by the maintainer December 10, 2026: reacts properly to the music; refinements wanted, nothing broken.
- [ ] Play a track near its end (both in Library and in Visualizer) and let it finish: playback automatically starts the next playable track in your current list, and stops cleanly after the last track.
- [ ] In the Visualizer, enter fullscreen with `F`, with the fullscreen button, and by double-clicking the canvas (checking that double-clicking a scene button or the timeline does not toggle fullscreen): the window enters macOS fullscreen and only the visualizer shows, with no sidebar or player bar. After about 2.5 seconds without input the controls and pointer fade; moving the mouse brings them back. Leave fullscreen with `Esc`, `F`, double-clicking the canvas again, the fullscreen button, the green window button, and Command-1. Each time the window leaves fullscreen and the sidebar and player bar return without interrupting playback. Check that `[`, `]`, and `S` change scenes and Shuffle, and that Space still plays and pauses.
- [ ] Play a track with a clear drop whose sections don't start on an 8-bar phrase (check the timeline). In Shuffle, the visualizer changes as each section starts, by ear on the drop, and never a bar or two before it. With one visualizer selected, its look changes at the same points.
- [ ] On the largest display available (ideally an external 4K or 5K at 120 Hz if you have one), open Fractal, Black Hole, Ink, and Particles fullscreen for half a minute each. Each runs smoothly; any that stutter at first sharpen or soften briefly and then hold steady, with no repeated flicker between resolutions.

## Playback quality (listen)

- [ ] Set the Mac's output to 48 kHz in Audio MIDI Setup and play a 44.1 kHz track with plenty of hi-hats or cymbals. Compare with the same track in Music: the highs sound the same, with no added grit or whistle. Repeat with a 96 kHz file on 44.1 kHz output.
- [ ] Drag the volume slider from the top to the bottom while a track plays: the loudness falls evenly, with no big jump near either end. Set it to about a third, quit, and reopen: the slider and the loudness are the same. Mute and unmute: the volume comes back to a third.
- [ ] Play a 5.1 file (a surround FLAC or a 6-channel WAV): you hear the center channel, such as dialogue or a lead vocal, in the middle, and nothing clips.

## Output device

- [ ] Connect a controller or audio interface. In **Settings** > **Playback**, choose it while a track plays: playback moves to it at once at the same spot, and other apps keep playing on the system output. Quit and reopen: it's still chosen and playback goes there.
- [ ] Unplug the chosen device while playing: playback pauses with a disconnected message, Settings shows the device as "(disconnected)", and play continues on the system default. Plug it back in, pause for a minute, and play: playback is back on the device.
- [ ] Choose a device in Settings, play a track, and change that device's sample rate in Audio MIDI Setup: playback continues at the same position and pitch, with no disconnected message. Change it again while paused, then play: playback resumes at the same spot.
- [ ] Pause and resume several times in a bass-heavy passage, through headphones: each pause fades out without a click, and no music is skipped or repeated.
- [ ] Choose **System default**, then change the output in Control Center while playing: playback follows.

## System media controls (Now Playing, media keys, AirPods)

- [ ] Play a track with embedded artwork. Control Center's Now Playing and the menu bar show its title, artist, album, and cover, and the progress bar advances in real time. Pause: the bar stops at the right spot. Seek on the waveform: Now Playing jumps to the new position. Play a track without artwork: no stale cover from the previous track. Play a track with a small cover (under 300 px) and one with a non-square cover: both fill the artwork square with no grey bars, and the non-square one shows its middle.
- [ ] Press the keyboard's play/pause key with Overtone in the background, and again with another app focused: playback toggles and the player bar's button follows. Press next and previous: playback moves through the queue and then the list you started from, skipping missing files, exactly as `J` and `K` do. Press play/pause before playing anything: the first queued track starts, or the focused row if the queue is empty.
- [ ] Drag Control Center's scrubber to the middle of a track: playback jumps there, and the waveform playhead follows. Use Control Center's play/pause, next, and previous buttons.
- [ ] With AirPods (or other Bluetooth headphones) connected, double-tap or squeeze to pause and resume, and use the next and previous gestures. Take one AirPod out: note whether playback pauses (macOS sends a pause command) and whether Now Playing stays correct.
- [ ] Launch Overtone without playing anything, then press the play key: Music (or whatever played last) responds, not Overtone. Play a track in Overtone and let it play to its end: Now Playing no longer shows Overtone and the play key goes back to Music. Start Apple Music, play something, then play in Overtone again: the media keys come back to Overtone. Pause in Overtone instead: the play key resumes Overtone.
- [ ] Play a track, then pause. `pmset -g assertions` lists coreaudiod holding `PreventUserIdleSystemSleep` for Overtone's output. After about 45 seconds it's gone. Press play: playback resumes at the same spot with no glitch. Repeat with AirPods connected and note whether the first second after resuming is clipped.
- [ ] Play in the **Visualizer** with the display set to sleep after 1 minute (System Settings > Lock Screen): the display stays on. `pmset -g assertions` lists Overtone's `PreventUserIdleDisplaySleep` "Playing the Visualizer". Pause, or switch to Library while playing: the assertion is gone and the display sleeps as usual.
- [ ] Switch to the **Oscilloscope** visualizer while playing a track: the first look peels the live composite waveform apart into 4 color-coded IFFT frequency bands (Highs, Mids, Bass, Sub), morphs each band directly into 5 pure Fourier sine partials with a warm partial-sum overlay, collapses cleanly into the classic green CRT trace, and peels back out on the next bar cycle without fading out.
- [ ] Run the wgpu Particles prototype on a few `local/` tracks with clear builds and drops, in the prototype window: `cargo run -p overtone-visualizer --example particles -- "<track>"`. Kicks pulse softly from the core without shoving the whole cloud outward, claps throw out plumes, bass turns whirlpools around the core, hats glint, and downbeats shoot a smoke ring each way along the axis. A build draws the cloud into a small, hot core, and the drop bursts it. Press `1` to `5` for the cloud, knot, galaxy, sphere, and hypercube looks. The knot, sphere, and hypercube keep a clear shape through busy sections, shrink without blurring in a build, break apart on a drop, and come back within about two seconds as a different version. Switch between looks: the same particles should flow from one shape into the next over about six seconds, bending rather than fading, with no jump at the start or end. Try it during a drop, switch back partway, and press a third key before the change ends. Press `F` for fullscreen and `D` for the frame rate.
- [ ] In the app on a Mac, open **Particles** and play a track with builds and drops. The picture fills the area behind the controls with no gap or offset, and follows the window while you resize it at default and minimum sizes. Enter and leave fullscreen, switch to other visualizers and back, and open Library and return: there's no empty flash, and the other visualizers look as before.
- [ ] With **Particles** open, leave the change interval at 8 bars and watch two changes of look: the dust melts from one shape into the next and never fades out. Then cover the window with another one, minimize it, and let the Mac sleep and wake. Particles carries on each time, and Activity Monitor shows Overtone's GPU use drop while it's covered.
- [ ] In the app on a Mac, open **Ink** and play tracks from several genres with builds and drops. Turn the sound off for a minute and point at the kick (one spot swells), the bass (the marble combs harder and slow whirls turn, smaller for higher notes), the clap (a stroke cuts across and drags the lines with it), the build (the paint winds into a spiral and darkens), and the drop (a splash in new colors). Nothing shakes, flashes across the whole picture, or crawls.
- [ ] With **Ink** open, step through drops, marble, cells, mandala, and brush, during a groove and during a drop. The same paint should be pulled from one pattern into the next with no fade. Change again before a change ends. After four minutes the picture should still look fresh, and the controls should be readable over the brightest splash.
- [ ] Start the app, open the Visualizer, and choose **Ink** for the first time, then go back and forth between **Ink** and **Particles**. Note any wait before the picture appears.
- [ ] With **Particles** fullscreen on a Mac that's busy (for example, exporting a video or with a few WebGL pages open), watch for five minutes. Within about three seconds of a slowdown it should run smoothly again, with fewer particles and a slightly softer picture. Nothing should pop, flash, dim, or stutter while it changes, including during a change of look, and it shouldn't go back and forth. Stop the other work: full detail returns within a minute, just as quietly. The log has a `visualizer: particles goes to` line for each change.
- [ ] Open **Particles** on a 120 Hz display (a ProMotion MacBook Pro or an external one). The log says the display shows 120 pictures a second, and motion is visibly smoother than at 60 Hz. Move the window to a 60 Hz display while it plays, and change the display's resolution in System Settings: the log follows within a second or two, with no flash and no jump in the picture.
- [ ] On a computer too slow for **Particles** at full rate, such as one running a heavy GPU benchmark, check that the log settles on `30 frames a second` (60 on a 120 Hz display) and that the motion is even rather than jerky.
- [ ] In the app on a Mac, open **Black Hole** (drawn with wgpu) and play a house track and a drum and bass track. The disk, the lensed back of the disk over the shadow, the photon ring, the jets, and all three looks (amber disk, blue quasar, violet spiral) are there. Through a build the disk drains from the outside in, and on the drop it reignites from the inside out, throws off a shell, and ripples the picture. Kicks cross the disk as separate rings, claps throw loops of plasma, hats spark, and downbeats fire knots up the jets. Let it change look twice: the camera glides and the shadow stays centered. Check at default and minimum window sizes and fullscreen, and that the picture fills the area behind the controls with no flash when switching to and from other visualizers.
- [ ] With **Black Hole** fullscreen on a busy Mac, it steps down to fewer particles and a smaller picture without a visible pop, and the log has a `visualizer: blackHole goes to` line for each change.
- [ ] With the computer busy as above, open **Fractal**, **Black Hole**, and **Ink**. Each gets softer until it runs smoothly. Ink keeps its trails when that happens instead of starting over.
- [ ] Play a house track and a drum and bass track with a breakdown and a drop in **Black Hole**, then in **Pulsar**, next to **Particles** and **Ink**. Kick rings, clap flares, hat sparks, downbeat jets or beams, and the drop's light each swell in over a few frames and fade out, with nothing popping on at full brightness in one frame. When the drop lands, Black Hole's light floods back quickly but without a jump.
- [ ] In **Pulsar**, check that a quiet intro or breakdown looks calm, with soft hits and a dim beam, and that a full drop still reads clearly: you can follow single kick rings and clap sprays rather than a wash of light. The camera never shakes on kicks or the drop.
- [ ] In **Pulsar**, check that the spin feels calm in a verse and on a drop, speeds up through a build without becoming disorienting, and settles back gently after the drop. A camera change on the drop glides over a couple of seconds rather than swinging.
- [ ] In **Fractal**, play a house or garage track and a drum and bass track, each with a build and a drop. Turn the sound off for a minute and point at the kick (a ripple runs out through the rings and is gone before the edge), the bass (the pattern swells and the inner rings thicken while the note holds), the clap (a flare runs outward along one side), the hats (glints on the outer rings only), and the downbeat (a ring of light closes in from the edge). Check that a build tightens and slows the rings and darkens the edges, that the drop releases them on the drop rather than a beat early or late, and that the picture never pulses as a whole on the beat, shakes, or flashes the whole frame. It settles and dims when paused.
- [ ] In **Fractal**, wait through eight bar intervals on a track with an analyzed grid. Each of the eight shapes appears in its own color and accent, and every change bends the rings into the next shape with no crossfade, flash, or jump. Judge the rose mandala to spiral and spiral to portal changes in particular: midway the spiral unrolls and briefly zooms, so check that it reads as one pattern moving rather than a glitch. Compare a still with the old version if you remember it: the rings should look like light, brightest in the middle and falling away into black, rather than equal neon outlines over a grey haze.
- [ ] In **Fractal**, check at full size on a Retina display and fullscreen that fine rings toward the edges fade to a soft haze instead of shimmering or forming moire, that ring edges stay smooth while the pattern turns slowly, and that it runs smoothly at 1280x860, 840x560, and fullscreen. In a scratch page on the development Mac, a 2560x1720 frame took about 8 to 14 ms against 7 to 10 ms for the old shader, measured while other builds were running.

## Traktor collection sync

Use a throwaway Traktor setup: a spare macOS user account, or back up `~/Documents/Native Instruments/Traktor <version>/` first. Quit Traktor before each sync. Debug builds refuse to write under `~/Documents/Native Instruments`, so use a release build or a copy of the folder for this pass.

- [ ] `ot sync traktor --dry-run` finds the collection on its own (or lists several installed versions and asks for `--collection`), lists the expected playlists and the tracks Traktor doesn't have, and writes nothing. December 10, 2026: with no Traktor installed it says no `collection.nml` was found and to choose the file; the rest needs a collection.
- [ ] With Traktor Pro 3 and Traktor Pro 4 open, `ot sync traktor` refuses with `dj_app_running`. The process names are unverified: confirm each version is detected, and that it is no longer detected after quitting.
- [ ] After a sync, Traktor Pro 3 (NML version 19) and Traktor Pro 4 (version 20) open the collection without warnings and show an `Overtone` folder at the top level with the vibe tree; a vibe with child vibes shows as a folder starting with a playlist of its own tracks.
- [ ] Playlist tracks load and play, including file names with `&`, accented characters (one stored in NFD and one in NFC), a `:` in a folder or file name, and a stem file (`.stem.mp4`, written as `PRIMARYKEY TYPE="STEM"`).
- [ ] A track on an external drive (`/Volumes/<Drive>/...`) that is in Traktor's collection ends up in the playlist. The volume mapping is unverified.
- [ ] Your own playlists, smartlists, folders (including a folder named `Overtone` inside another folder), cue points, beatgrids, and track ratings are unchanged after the sync and after Traktor quits and rewrites the file.
- [ ] Syncing again with no vibe changes reports "Already up to date" and doesn't touch the file. Changing a vibe and syncing again updates the folder in place, and Traktor keeps it in the same spot.
- [ ] After Traktor quits and rewrites `collection.nml`, a dry run reports "Up to date" (Traktor kept Overtone's layout and UUIDs). If it reports a change, record how Traktor rewrote the folder.
- [ ] Each changed sync leaves a copy under `~/Library/Application Support/com.jacksonferguson.overtone/backups/traktor/`.

## Key and BPM

These compare what Overtone shows with what each app shows for the same tracks. Reading the DJ apps' libraries never writes, so this pass can use your real libraries with the apps open. See [Key and BPM](../docs/key-bpm.md).

- [ ] For 10 tracks across MP3, FLAC, WAV, AIFF, and M4A, the key and BPM in Overtone's table match Serato's (after converting Serato's `Fm` to `4A`). Hovering names the source.
- [ ] A track analyzed only in Rekordbox (no key in its file tags) shows Rekordbox's key and BPM in Overtone after the next launch. Switch Rekordbox's key display between Camelot and musical names, relaunch Overtone, and check both notations read as the same key.
- [ ] A track on an external drive that Serato 4 has analyzed shows Serato's values. This checks the unverified assumption that Serato 4's `location.path` for a drive is `/Volumes/<Drive>`; if it isn't, record what it holds (`sqlite3 -readonly` on a copy of `master.sqlite`: `select id, path from location`).
- [ ] With a Traktor install, a track analyzed in Traktor but not in Serato shows Traktor's key. Check that Traktor's `MUSICAL_KEY` numbers map to the keys Traktor shows (0 is C major, 21 is A minor), and whether `INFO/@KEY` changes with Traktor's key display setting.
- [ ] For a track Mixed In Key analyzed, the inspector's **Key and BPM by source** lists Mixed In Key's key, and it matches what Mixed In Key shows.
- [ ] Listen to two tracks Overtone flags as disagreeing (dotted underline) and judge which source's key is right. Note which app tends to be right, in case the priority order should change.
- [ ] Launching Overtone while Serato, Rekordbox, and Traktor are open doesn't disturb them: no warnings in the apps, and their libraries open normally afterwards.
- [ ] After an audit, a track with no key in its tags or any DJ app shows a key, and hovering it says **Overtone analysis**. Its file is byte-identical to before (`shasum` before and after), and Serato, Rekordbox, and Traktor still show no key for it. December 10, 2026: an audit leaves files byte-identical (checksums before and after); the DJ app part is still open.
- [ ] Listen to five tracks where Overtone's detected key differs from Serato's by more than one Camelot step (the inspector lists both under **Key and BPM by source**), playing a pad or keyboard in each key against the track. Note which is right; this informs whether detected keys should raise the disagreement flag.
- [ ] For three tracks with no key elsewhere, mix each with a track in its detected key (or a neighbouring Camelot key) and check it sounds in key.

## Rekordbox My Tags (master.db)

This writes Rekordbox's live database, so do it on a throwaway setup: a spare macOS user account with its own Rekordbox library, or first copy all of `~/Library/Pioneer/rekordbox/` somewhere safe yourself. Debug builds refuse to write under `~/Library/Pioneer` (protected roots), so use a release build (`cargo build --release -p overtone-cli`) for the real-path checks. Try `--db` against a copy first: `cp -c ~/Library/Pioneer/rekordbox/master.db* /tmp/overtone-rb/` with Rekordbox closed, then `ot sync rekordbox-tags --db /tmp/overtone-rb/master.db`.

- [ ] With Rekordbox and `rekordboxAgent` quit, `ot sync rekordbox-tags --dry-run` lists the vibes as tags to create, and `ot sync rekordbox-tags` reports a backup folder under `backups/rekordbox-db/` holding `master.db`, `master.db-wal` and `master.db-shm` (when present), and `masterPlaylists6.xml`.
- [ ] Rekordbox opens normally afterwards: no "database is damaged" prompt, no forced reimport, and the collection, playlists, hot cues, beatgrids, and history look the same.
- [ ] The My Tag panel shows a fifth column named `Overtone` after Genre, Components, Situation, and the fourth column, with one tag per vibe named like `Dubs/Deep`. Check whether Rekordbox shows more than four My Tag columns at all, and where it puts the `Overtone` one (the category's `Seq` is 5).
- [ ] Tracks carry the right Overtone tags in the My Tag panel, in the track list's My Tag column, and in the Comment's `/* tag */` block if you have "Add My Tag to Comments" turned on. Note whether Rekordbox rewrites that Comment block for tagged tracks without being asked.
- [ ] Your own My Tags and their assignments in Genre, Components, Situation, and the fourth column are unchanged.
- [ ] Renaming a vibe and syncing again (with Rekordbox closed) replaces the old tag with the new one in Rekordbox, and the old tag's tracks lose it.
- [ ] Edit My Tags in Rekordbox (add a tag of your own in Genre, tag a track), quit, sync again: your edits survive. This proves changes Rekordbox left in `master.db-wal` are carried over.
- [ ] With Rekordbox open, the sync refuses with a message naming Rekordbox. After quitting Rekordbox, check whether `rekordboxAgent` keeps running (menu bar icon); if it does, the sync refuses naming `rekordboxAgent`. Confirm both process names match your install (`ps -axo comm | grep -i rekordbox`).
- [ ] Filter by an Overtone My Tag in Rekordbox's My Tag filter and in an intelligent playlist rule: the right tracks appear.
- [ ] If you use Rekordbox cloud library sync or a Rekordbox account, note whether the new tags sync to another device or get reverted. Overtone stamps each new row's `rb_local_usn` from `localUpdateCount` the way rbox does, leaves `usn` empty, and sets `rb_local_synced` to 0; whether Rekordbox's cloud sync picks that up is unverified.
- [ ] With cloud library sync on, after the Overtone tags have reached another device, rename or delete a vibe and sync again. Note whether the old tag also disappears on the other device or comes back on this one. Overtone removes rows outright, while Rekordbox marks them `rb_local_deleted = 1`, which its cloud sync may need to see.
- [ ] Delete one Overtone tag in Rekordbox's My Tag panel and untick another Overtone tag on one track, quit Rekordbox, and sync again. The deleted tag comes back once (not twice) with its tracks, and the track is tagged again.
- [ ] With more than 50 vibes, sync and check that Rekordbox lists every Overtone tag and filters by the ones past the 50th. Rekordbox stops you adding a 51st tag to a category yourself.
- [ ] If you have a SQLCipher browser (for example DB Browser for SQLite with SQLCipher, or pyrekordbox), tag a track in Rekordbox's My Tag panel, quit, and note whether the new `djmdSongMyTag.ID` is a UUID or a number. Overtone writes numbers; rbxport writes UUIDs, as Rekordbox does in its other track-list tables.
- [ ] Export to a USB stick from Rekordbox after a sync and check that CDJs or XDJs show the Overtone My Tags (if your players support My Tag browsing).
- [ ] Restoring works: see [Interrupted syncs and restoring](#interrupted-syncs-and-restoring).

## Interrupted syncs and restoring

Use the throwaway DJ libraries from the sections above and a release build. Automated tests cover a crash after every disk step; these need the real apps or hardware. See [interrupted writes](decisions/interrupted-writes.md).

- [ ] Rekordbox: sync My Tags, quit, add a cue and a playlist in Rekordbox, quit, and choose **Restore…** for that sync in **Sync** > **History**. The preview counts the cue and the playlist as lost. After restoring, Rekordbox opens without a damage prompt and shows the state before the sync.
- [ ] Serato: sync, launch Serato DJ 4, quit, and restore. Serato shows the crates from before the sync, doesn't bring the removed ones back from `master.sqlite`, and your own crates and their order are unchanged.
- [ ] Traktor: sync, let Traktor rewrite `collection.nml` by quitting it, and restore. Traktor opens the collection from before the sync.
- [ ] Undo a restore from its own line in **History** in each app.
- [ ] Cut the power (or hold the power button) during a sync to a throwaway library, start again, and open Overtone. It says it finished or undid the sync, and the DJ app opens normally.
- [ ] Launch Rekordbox while `ot sync rekordbox-tags` is running, a few times at different moments. Either the sync refuses or stops with a message naming Rekordbox, or it finished before Rekordbox read the database. Rekordbox never shows a damage prompt, and after you quit it Overtone finishes the sync.
- [ ] Unplug an external drive during a Serato sync to it. Overtone waits for the drive, still syncs the other folders, and settles the sync after you connect the drive again.

## Apple on-device features

See [Apple on-device AI](decisions/apple-on-device-ai.md).

- [ ] On this M3 (macOS 27), `ot apple status` lists Music Understanding and Foundation Models as `ready`, and `ot apple analyze` on a few `local/` tracks gives tempos and keys that match Serato or are a clean half or double. December 10, 2026: both `ready`. `ot apple analyze` on five tracks: tempos match the tags or are a clean half (87 for 174); keys match on four, and one (tagged Ebm) came back Bm. The maintainer accepted that: DJ apps disagree on some keys too.
- [ ] In the app built with `just build`, the **Settings** view shows no **Apple on-device features** card (everything works), and `~/Library/Logs/com.jacksonferguson.overtone/Overtone.log` has a line `Apple features: Music Understanding Ready, Foundation Models Ready (overtone-apple 0.1.0)`.
- [ ] On a Mac on macOS 26 (or an Intel Mac), the app and `ot apple status` show nothing broken: Music Understanding is `unsupported`, and Settings has no Apple card unless Apple Intelligence is off or downloading, in which case the card says so.
- [x] Play a few `local/` tracks with clear drops and breakdowns (UK garage, house, drum and bass) in the **Visualizer** on this M3 and check by ear that scene changes and section colors land on the real drops and breakdowns, and that `ot apple analyze <file>` labels match what you hear. Note any genre where they don't (see [the plan](plans/music-understanding.md#foundation)). Checked by the maintainer December 10, 2026: reacts properly to the music; refinements wanted, nothing broken.
- [x] In the **Visualizer** on this M3, play a track with a breakdown into a drop: the chip next to the bar counter counts down `DROP IN 8` to `DROP IN 1`, the colors lean toward the drop over its last 2 bars and the center brightens, a flash lands on the drop's first downbeat, and the beat pulses fade out in the breakdown while the drums are gone. During vocals a soft glow breathes around the edges of the frame and disappears in instrumental parts. Check this in at least Core, Tunnel, Synthwave, Ink, and Cathedral. Checked by the maintainer December 10, 2026: reacts properly to the music; refinements wanted, nothing broken.
- [ ] In the app on this M3, run **Settings > Track maps > Map new tracks** on the full library: progress counts up, **Cancel** stops after the tracks in flight, and a second run picks up where it stopped. Playback stays smooth while it runs. Afterwards the library shows **Intro** and **Outro**, and for a few tracks you know, the bar counts match where the vocals come in and stop by ear. **Instrumental** lists no tracks with sung vocals, and **Tempo moves** lists live-played or tempo-changing tracks. Check that the columns hide cleanly at 840x560.
- [ ] In the app on this M3, play a few `local/` tracks with clear breakdowns: the player bar's section strip changes color at the drops and breakdowns you hear, the drum lane goes dark where the drums stop, and the vocal lane lights only while someone sings. Hovering names the right section and bar. `⌥ →` lands on phrase starts in time with the music, `⌥ Shift →` lands on each section, and `⌥ ←` pressed twice quickly moves back two starts. In the track's details, **Arrangement** lists the same sections and the **Drums out** bars match the breakdown. Check the player bar at 840x560.
- [ ] Turn off Wi-Fi, delete `~/Library/Caches/com.jacksonferguson.overtone/models`, and play a track not opened before: the Visualizer still pulses on the beat (Music Understanding's grid), and drum and bass pulses at half tempo.
- [ ] In a signed and notarized release build, `Overtone.app/Contents/MacOS/overtone-apple` is present, signed with the app's identity, and launches (Gatekeeper doesn't block it); check the log line above.

## Trained model second opinion (analyzer version 6)

- [ ] Run **Audit pending tracks** in the app and watch Activity Monitor: the audit should take about 4 to 5 minutes on `local/` with the model on Core ML, and stay under about 500 MB. Note whether the Mac stays responsive.
- [ ] On an Intel Mac, if one is available, audit a few lossless tracks and check the log has no "Core ML model unavailable" warning (Core ML runs there on CPU and GPU).
- [ ] Open Raiser, Zeal and Coppa "Pipebomb" in the inspector: the verdict is Warning, **Spectral check** reads Pass and **Trained model** reads about 99.7% lossy, MP3, both marked, and the reason explains the disagreement. Check the layout at the minimum window size.
- [ ] Open a mapped track (on macOS 27) and an unmapped track in the full-page **Track inspector** (`Shift I`, sidebar expand button, Library **Inspect**, and player bar button): verify that scrolling/pinching zooms smoothly in time and frequency, `Shift`+scroll zooms frequency only, `⌥`+scroll zooms time only, dragging pans smoothly, **14–22 kHz** and **Guides** make transcode shelves clear on the `3200 x 1024` spectrogram, clicking seeks cleanly, the expanded timeline's sections, beat/bar grid, labeled instrument lanes, and optional loudness curve stay vertically aligned with the spectrogram while zooming and panning, layer toggles work, the view stays pinned when another track starts playing, and the layout adapts cleanly at both default (1280x860) and minimum (840x560) window sizes.
- [ ] In the full-page **Track inspector**, open a **Pass** track, a 128k-sourced **Suspect** MP3, an Opus-sourced **Suspect** lossless file, and a frame-grid / trained-model **Suspect** lossless file: verify **Evidence** and **Profile** default OFF for Pass and ON for flagged tracks, the aligned **Mean + Peak-Hold** profile stays locked 1:1 with vertical frequency zoom and keeps the expanded scrubber aligned with the spectrogram, the missing upper band, MP3 shelf, Opus leakage wash, per-window model strip, and frame-grid markers read clearly without overlapping labels, and toggling **Evidence** / **Profile** works cleanly at both 1280x860 and 840x560.
- [ ] Open Bring Me The Horizon "Can You Feel My Heart (Sota Remix)": Suspect, with the reason saying both checks agree on Opus.
- [ ] Review the 7 newly flagged tracks (Pipebomb, ROOM202 "Are U Feelin Me", Hackney Pigeon, Nuh Failer, Sub Focus "I Found You", ARTERIES, Acraze "Do It To It") and mark each Verified OK or Replace wanted, so the false-positive rate on real files can be recorded.
- [ ] Look through the rest of the BRAVE album, which you found suspicious though neither check flags it, and note which tracks look fake.

## Opus and bit depth checks (analyzer version 5)

- [ ] Rip a few tracks you own from YouTube (or any Opus source at about 160 kbps), save them as WAV or FLAC in a scratch folder, and audit them: each should be **Suspect** with a reason saying it stops at 20.0 kHz like an Opus file. Note any that Pass, with their genre, so the 15.5 dB threshold can be revisited.
- [ ] Open a Soul Mass Transit System track and Sammy Virji "Never Let You Go" in the inspector: the reason ends with the padding note (16-bit padded to 24 bits, or about half the audio in passages), and the verdict is unchanged. Verify the **Padded** filter chip in the Library (and `overtone-cli ls --padded`) lists both tracks and excludes genuine 24-bit and 16-bit files.

## Detector benchmark (analyzer version 8)

See the [detector benchmark](spikes/lossless-detector-benchmark.md). The benchmark writes `suspicious-<label>-<split>.tsv` in its work folder, outside the repository, listing the files of yours it flags.

- [ ] Go through the `suspicious` lists, starting with the documented sources (ripping logs, checksums, soundboard folders) that stay **Warning** for a soft shelf the trained model calls clean. If they are genuine, a clean model opinion could clear soft shelves.

## Relocation groundwork (before step 8b)

These need no Overtone code. They decide how step 8b relocates converted tracks, so do them in the manual pass. Use a throwaway library or a spare macOS user, never your real one. The checks for the relocation code itself are in the research docs ([paths](spikes/relocation/paths.md#human-checks-to-add-later), [Rekordbox](spikes/relocation/rekordbox.md#7-human-checks-for-the-manual-verification-list)) and move here when that code lands.

- [ ] Serato DJ 4: with Serato closed, convert a WAV that has a hot cue and a crate entry to FLAC beside it with `ot convert`, then open Serato. Note whether the WAV shows as missing, whether the FLAC appears on its own, and whether **Relocate Lost Files** matches `x.wav` to `x.flac`. If it does, note whether the crate entry keeps its place and the cues, grid, and play count carry over.
- [ ] Serato DJ 4: after any change Serato makes to a track (rename one in Finder and relocate it), check whether `database V2` and the crate files change on quit, to confirm they are exported from `Library/master.sqlite`.
- [ ] Serato with an external drive: add a file from the drive to a crate that also holds a home-folder track. Note which `_Serato_` folder the crate lands in and the `ptrk` string for each track.
- [ ] Rekordbox: on a scratch library, move a WAV and fix it with Rekordbox's own **Relocate**. Diff the `djmdContent` row and `agentRegistry` `localUpdateCount` before and after (pyrekordbox or a SQLCipher browser), and note every changed column and whether `contentFile` or the ANLZ files changed.
- [ ] Traktor: a track whose file name contains `:` and one on an external drive. Record the real `DIR`, `FILE`, `VOLUME`, `VOLUMEID`, and playlist `PRIMARYKEY` strings in `collection.nml`.

## Beat This! on the Neural Engine

- [ ] On an Apple silicon Mac, open a track that has no saved beats in the visualizer, and confirm the Neural Engine is used: in a second terminal run `sudo powermetrics --samplers cpu_power,gpu_power,ane_power -i 500` while the beat analysis runs. Expect Neural Engine power of about 2 W and CPU about 1.4 W, against about 12 W of CPU and no Neural Engine power with the old `rten` path.
- [ ] Compare the beat grid on a few tracks (one house, one drum and bass) by ear against the waveform. The Core ML network matches `rten` on a synthetic loop, but on real tracks the spike measured a mean beat F of 0.92, with `rten` the one reporting half tempo on some drum and bass.
- [ ] On an Intel Mac, confirm beats analyze through the `rten` network included in the app and the badge says Beat This!.

## Hybrid beat grid

See [hybrid beat grid](decisions/hybrid-beat-grid.md). Needs a Mac with macOS 27 and a track mapped with Music Understanding (**Settings > Track maps**), then opened in the Visualizer.

- [ ] Open the tracks the [beat tracker agreement spike](spikes/beat-tracker-agreement.md) found the two disagree on (39 of 112, such as the variable-tempo Threads, Entanglements, Loa, Fire Away, PRE OP, and Carlos): each should show **CHECK GRID** in the Visualizer, a highlighted BPM cell in the library, and a line in track details, and the grid on screen should be the old Beat This! grid. Note any that are wrong in a way the flag doesn't explain.
- [ ] Open a few drum and bass tracks where Music Understanding reports half tempo (87 for a 174 track): the Visualizer should show 174, the bar lines should be on the bass drum pattern's bars at 4 beats each, and the section bands should start on bar lines. Listen with the beat pulses on for drift.
- [ ] Open the four garage tracks with a half-bar phase split (`We're Not The Same`, `Bogeyman`, `over you`, `Once Upon a Time`) and check by ear whether the bar's **1** is where you hear it. Note which source is right so the policy can change if Music Understanding's bars are the wrong half bar.
- [ ] Open a house track and a FLAC: the fused grid's beat pulses should land on the kick, with no gaps in breakdowns (the old grid dropped out there).
- [ ] After opening a fused track, check the library's BPM matches the Visualizer's and that hovering it says it came from Overtone's analysis.
- [ ] Run **Settings > Track maps > Map new tracks** on your library: the progress line should change from **Mapping tracks** to **Checking beat grids**, **Cancel** should stop it, and running it again should pick up where it left off. Then use the library's **Check grid** filter.
- [ ] Pick 5 to 10 flagged drum and bass tracks and listen with the beat pulses on. On 30 drum and bass tracks 23 were flagged, many only because Beat This! skipped the off-beats in places. If Music Understanding's doubled grid sounds right, the midpoint threshold should come down.
- [ ] On a Mac without Music Understanding (macOS before 27, or Apple Intelligence off), or on Windows or Linux if you have one: a track's BPM, beats, and sections in the Visualizer are what they were before, there is no **CHECK GRID**, and nothing in Settings mentions the grid.

## Release packaging and updater

See [Releasing Overtone](releasing.md) for the secret and key setup.

- [ ] Generate the Tauri updater keypair (`pnpm --dir app exec tauri signer generate -w ~/.tauri/overtone-updater.key`), set `TAURI_SIGNING_PRIVATE_KEY` in GitHub Actions secrets, and commit the matching `plugins.updater.pubkey` in `app/src-tauri/tauri.conf.json`.
- [ ] Add `TAP_GITHUB_TOKEN` (and optional Apple Developer ID / notarization secrets) in GitHub Actions secrets before cutting `v0.1.0`.
- [ ] On a Mac without Homebrew's ffmpeg, install the release build and export an MP3 with cover art, convert a WAV to FLAC, and run **Check files**. Confirm all three work with the bundled ffmpeg.
- [ ] On an Intel Mac, open `Overtone_<version>_intel.dmg` from a release dry run. Confirm it launches, and that with no network connection the Visualizer shows a Beat This! grid, not a placeholder.
- [ ] Open the `apple-silicon` `.dmg` from a release dry run on Apple silicon and confirm `Overtone.app` launches cleanly and keeps its full pink icon outline in Finder and the Dock on macOS 26 without clipping at the edges or corners.

## Compute units

- [ ] Confirm watts per unit with root: run `scripts/compute_unit_power.py <flac>` (build steps are in its header). Expect ANE power during lossprint and Music Understanding, and none during `Beat This!`. See [compute unit usage](spikes/compute-unit-usage.md).

## Quick Double

See [Quick Double decision](decisions/quick-double.md) and [Quick Double plan](plans/quick-double.md).

- [ ] Select one drum and bass, one UK garage, and one house track in **Library** and press `D`: **Quick Double** opens within about a second, aligns Deck A and the top compatible Deck B candidate at their first drops, starts 8 bars before the drop, and locks kicks without audible flamming. Check that a hot club master (around `-5 LUFS`) paired with a quieter older master (around `-14 LUFS`) plays at balanced loudness at the drop without clipping.
- [ ] Select two specific tracks in **Library** (`⌘`-click), including a half-time pair (`87 BPM` and `174 BPM`), and press `D`: Overtone folds the tempo (`×2` or `×0.5`) rather than stretching by 50%, and both drops hit together on Bar 1.
- [ ] While Quick Double plays at the drop, press `X` repeatedly to flip **Bass** between Deck A and Deck B, `A` and `B` to solo each deck, `E` to cycle all twelve transition presets (**Breakdown**, **Ext. Phrase**, **EQ Blend**, **Filter Sweep**, **Switchup**, **Double Drop**, **Echo Wash**, **Echo Out**, **Reverb Out**, **Backspin**, **Brake**, **Loop Roll**), `T` to open **Tune** and adjust duration, curve shape, filter sweep/resonance, echo division/wet/feedback, and reverb wet/decay, `,` and `.` (`Shift` for 1 ms) to micro-nudge Deck B, `[` and `]` (`Shift` for 4 bars) to shift Deck B's phrasing, and `R` / `Shift R` / `0` to jump to `-8` bars, `-16` bars, and the drop: confirm the live transitions, filter sweeps, and post-cut echo/reverb tails sound clean without clicks or stale tails after seeking, and confirm the dual waveforms show the matching volume curve, bass handoff strip, filter sweep wedges, and FX tail ticks.
- [ ] In Quick Double, choose **EQ Blend** on two tracks in the same key and listen through all three moves with **EQ swap** at **Instant** and at **16b**, and with the duration at **4b** and **16b**: the quiet entry with Low off sounds like a DJ's EQ setup (30 degrees left is about -3.9 dB), the instant bass swap lands on the drop without a click, and Deck A leaves smoothly. The slow swap is expected to thin the bass: halfway through, both Low knobs are at 0.25, about 6 dB down if the kicks add in phase and about 9 dB if not. Decide whether that dip is acceptable.
- [ ] In Quick Double, listen to **Backspin** and **Brake** at each **Tune** length: the spin-back sounds like a hand throwing a record (4x reverse peak, 2-beat default) and the brake like pressing stop on a turntable (1-bar default), neither has clicks or harsh aliasing, and the gap each leaves before Deck B lands on the drop sounds intentional.
- [ ] In Quick Double, listen to **Loop Roll** on a track with a clear beat at 1, 2, and 4 bars: each loop starts on the beat, the halvings feel on the grid, no jump clicks, and Deck B hits cleanly on the drop.
- [ ] In Quick Double, compare **Echo Out**, **Reverb Out**, and **Echo Wash** at the drop: **Echo Out** is clearly a dry echo with no reverb or filter, **Reverb Out** loses its lows before the tail and stays clear under Deck B, and both tails are loud enough to hear over Deck B without masking its drop.
- [ ] Drag 1 track and 2 selected tracks from **Library** onto **Quick Double** in the sidebar (and confirm dragging 3+ tracks shows **Max 2** and is rejected), drag candidates onto Deck A and Deck B inside **Quick Double** (confirming the replacement overlay), and test the right-click context menus in both **Library** and **Quick Double**.
- [ ] Toggle **Master Tempo** and **Repitch** (`M`) on an in-key pair stretched by 3 to 5%: confirm **Master Tempo** keeps both tracks in key with clean transients and stereo sub-bass, while **Repitch** shifts Deck B's pitch proportionally like a turntable without keylock.
- [ ] On macOS 27 with mapped vocal tracks, pair two vocal tracks in **Vocal-Aware** mode: when only one track sings, the other deck's mids duck smoothly without pumping; when both sing simultaneously, the header shows **Vocal clash** with the bar count and both waveforms shade the colliding bars. Shift Deck B by `+4` or `-4` bars (`Shift ]` / `Shift [`) and confirm the waveform alignment moves live.
- [ ] Load a Serato-cued file from `local/music`: confirm its named Serato hot cues appear in the deck's anchor menu alongside detected drops and re-anchor cleanly when chosen.
- [ ] Press `J` and `K` to step through 5 to 10 Deck B candidates in a row while Deck A stays fixed: confirm switching candidates takes under a second on Apple Silicon and memory stays steady.
- [ ] Check the **Quick Double** view at both default (`1280x860`) and minimum (`840x560`) window sizes: confirm both drop-locked waveforms, the compatibility badges, transport/nudge controls, and candidate list stay reachable and legible without shrinking text.
- [ ] Play a library track, seek to about 1:00, and open **Quick Double**: the player bar disappears and the track keeps playing. Pick a different pair: the track still plays and the double loads paused. Press `Space`: the track stops and the double starts, with no overlap. Go back to **Library**: the double keeps playing and the player bar shows the library track paused. Press play: the double stops and the track resumes where you left it. Go back to **Quick Double** and press `Space`: after a short prepare, the double resumes where it was paused.
- [ ] While a double plays on the Mac, use the keyboard play/pause key, Control Center, and AirPods, on **Quick Double** and on **Library**: they play and pause the double (next and previous step through Deck B candidates), and Now Playing shows `Deck A title × Deck B title` by **Quick Double**. Play a library track, then switch to **Quick Double** without playing the double: the same controls and Now Playing stay with the library track.
- [ ] On Android, play a double with Spotify or SoundCloud playing: Overtone takes audio focus and the other app pauses. Start music in the other app: the double pauses.
- [ ] On an Android phone, open **Quick Double** and pick a Deck A: the candidate list fills the screen above a one-line sheet with play and both titles. Tap the sheet: it opens with the decks, both waveforms drawn at full width, and the controls, and scrolls inside itself without scrolling the list. Swipe back: the sheet closes and you stay in **Quick Double**. Tap candidates with the sheet closed and open: Deck B changes and the sheet's titles follow.

## Cross-platform Track maps (`umxhq` + YAMNet on `rten`)

- [x] Before shipping, run the **Track map models** workflow (`gh workflow run models.yml`): confirm it passes the hash check and publishes `umxhq_vocals.onnx`, `umxhq_drums.onnx`, `umxhq_bass.onnx`, and `umxhq_other.onnx` (35.6 MB each) to the `models-umxhq-v1` prerelease, and that the repository's latest release is still the newest `v*` release. Done December 19, 2026: the run passed, all four public downloads match the pinned BLAKE3 hashes, and the release is a prerelease. No `v*` release existed yet, so there was no latest release to compare.
- [ ] On Linux, Windows, or a Mac before macOS 27, open **Settings > Track maps** and run **Map new tracks** on a small scratch library: confirm the ~158 MB model download completes cleanly once, progress advances, and playback stays responsive. On December 20, 2026, a macOS 27.2.1 debug build launched with `OVERTONE_APPLE_HELPER` pointing to a missing file downloaded all five models into an empty directory, mapped two scratch tracks, and showed both maps on a repeat run. Playback and navigation responded near the end of the run. This exercises the fallback on this Mac.
- [ ] Play a mapped vocal track and an instrumental drum and bass track on a non-macOS-27 machine: verify the player bar and Track inspector show **Vocals / Drums / Bass / Other** stem lanes, `⌥ →` jumps on phrase starts, the vocal lane stays quiet on instrumental synths, and the Visualizer stays on the Beat This! grid without showing **CHECK GRID** or claiming Apple Music Understanding fusion. On macOS 27.2.1 with the helper disabled, the vocal lane followed sung passages and stayed relatively quiet between them on a vocal drum and bass track. On a known instrumental drum and bass track, the lane showed activity throughout despite there being no vocals. Both saved maps used the Open-Unmix and YAMNet fallback. The instrumental check failed.
- [x] On a physical Android phone with no desktop pairing, open a track and map it on demand: confirm the ~158 MB model download completes once, the map appears, and note peak memory, CPU, and how warm the phone gets during `umxhq` + YAMNet inference on a full-length track. Checked December 20, 2026, on a Galaxy S25 with Android 17 and the existing debug build. The cache filled from empty, a 4:32 track got a local map with stem lanes, and the phone did not feel noticeably warmer. See [phone Track maps](decisions/phone-track-maps.md) for measurements.
- [ ] With an empty activity-model cache, play an unmapped track on an unpaired Android phone and open its Track inspector. Confirm it shows **Downloading track map models**, then **Analyzing track map**, with separate progress and time estimates once enough work has finished. On the phone player, check that you can read the stage and estimate while playback continues. Once the map appears, play another unmapped track with the models still cached and confirm only analysis is shown, then reopen a mapped track and confirm its lanes appear without a progress indicator. The tester confirmed both time estimates worked well on the Galaxy S25 using PR #165.
- [x] Pair the phone with a Mac on macOS 27 that has mapped a track, sync, and play that track on the phone: confirm it shows the Mac's map (Music Understanding sections and instruments) without running local stem separation or downloading the models, and that the Visualizer uses it. On the Galaxy S25, pairing and sync succeeded and the inspector showed the full beat grid and stem lanes for `03_Flip_Flop.flac`. The phone database confirmed it fetched and stored the Apple Music Understanding map. The Visualizer displayed the section strip and advanced through bars during playback.

## Standalone quality check

- [x] Drop a `.zip` and `.7z` archive containing mixed lossless and fake-lossless tracks onto the desktop window from **Library**: confirm Overtone switches to **Check**, extracts and analyzes the audio read-only without importing anything into the library, and cleans up temporary files when you click **Clear** or quit. Confirm dropping a `.rar` explains that RAR archives must be extracted first. Checked December 27, 2026 (macOS 27.2.1 arm64, dev build 9d503beb, analyzer v8): mixed ZIP and 7z yielded two Pass and two Suspect results, with All Tracks still 0. SHA-256 of both archives was unchanged; extracted temporary files disappeared after Clear and normal quit. A RAR v5 drop showed the extract-first explanation.
- [ ] On the **Check** view, drop a folder and loose audio files (or pick them with **Check files / archives…** and **Check folder…**): confirm nothing is imported, filter by **Flagged**, click a track from an archive to open its full interactive spectrogram, **Evidence** overlays, **Profile**, and playback (including scrubbing in the player bar), and test **Reveal** / **Reveal archive**. Partial December 27, 2026 (macOS 27.2.1 arm64, dev build 9d503beb): Flagged, archive spectrogram, Evidence/Profile, zoom, playback clock, spectrogram click-seek, and Reveal for loose and archived files worked. Player waveform clicks did not visibly seek on either file; audible playback was not assessed. Left unchecked.
- [x] Run `overtone-cli check <file> <folder> <archive.zip|7z>` and `overtone-cli --json check ...` from the terminal: confirm the verdict table and JSON output match the desktop app and no library database is touched. Checked December 27, 2026 (macOS 27.2.1 arm64, dev build 9d503beb, analyzer v8): a single MP3, its three-file folder, and a ZIP of those files yielded seven Pass rows in the CLI table and JSON, matching desktop verdicts, audio fields, cutoff and reasons. The dedicated nonexistent CLI library path remained absent; desktop All Tracks remained 0.
- [ ] On Android, open **Check** from the bottom bar, pick a `.zip` or `.7z` archive and a folder with the native pickers, and confirm results stream in, full spectrogram inspection and playback work, and nothing is imported into the library.
- [ ] On Android 12 or earlier, check one audio file and one archive, and confirm both finish without a temp folder error.
- [ ] On Android, pick several files from a cloud provider in **Check** with one unavailable (for example, not downloaded while offline), and confirm the rest are checked and the missing one is listed as skipped. Tap **Clear** and confirm the app's cache size drops back in system settings.
- [ ] On Android, turn on **Don't keep activities** in developer options, then pick a folder with **Check folder…** and open **Check** again. Confirm the check runs and the folder isn't added under **Settings > Library folders**.
- [ ] Check the **Check** view and its inspection screen at default (`1280x860`), minimum (`840x560`), and phone (`390x844`) window sizes.
- [ ] In the packaged app, inspect a file from **Check** and a track in the track inspector. In each, `Shift =`, `+` on a numeric keypad, and `=` zoom the spectrogram in by one step (1.5×) per press. On Check's page, scroll to the end of the file details at the default and minimum window sizes. Checked in Chromium with the mock backend on December 31, 2026, with a simulated keypad event; the app's own web view and a real keypad are still open.

## Android APK

Download the `overtone-android-aarch64-debug-apk` artifact from the **Android APK** GitHub Actions workflow and sideload it onto an `arm64-v8a` Android 8.0+ phone.

- [ ] With the published APK installed, run `just android-dev` on the same phone. Check that the launcher shows **Overtone** and **Overtone Dev** with different icons and that each has its own settings and storage permissions. Stop and restart the dev session and confirm the same **Overtone Dev** entry is reused.
- [ ] Install and launch Overtone: on Android 11+, confirm the **All files access** settings screen opens on first launch and granting it returns to the app cleanly without crashing.
- [ ] Decline file access on first launch, then reopen the app: confirm the system screen does not open again, **Settings > Library folders** shows **Allow access**, and the notice goes away after you grant it there. Repeat on an Android 10 device or emulator (legacy storage) and confirm a scan of `/storage/emulated/0/Music` finds tracks.
- [ ] In **Settings > Library folders**, use **Choose folder** to pick a folder in internal storage, on an SD card, and under **Downloads**: confirm each path is right. Pick a cloud folder (such as Google Drive) and confirm the message says Overtone can only use folders on the device.
- [ ] In **Settings > Library folders**, add `/storage/emulated/0/Music` (or a folder holding test copies of FLAC, MP3, and WAV tracks) and run **Scan library**: confirm tracks index with tags and durations.
- [ ] Play a track and scrub the waveform: confirm AAudio output plays cleanly through phone speakers and headphones with no glitches or crashes.
- [ ] Open a track in the inspector and render a spectrogram: confirm the PNG loads via the Tauri asset protocol without CSP errors.
- [ ] Run a quality audit on a handful of tracks, assign a vibe, and write a tag edit to a test copy: confirm the in-place write succeeds on Android shared storage without extended-attribute (`xattr`) or hard-link (`persist_noclobber`) errors.
- [ ] Open the **Visualizer** view and toggle fullscreen: confirm the visualizer renders smoothly and immersive mode toggles without throwing an unhandled window error.
- [ ] In the **Library**, tap near the top and bottom edges of several rows: confirm the row you touch is the one that plays, and tapping the playing track doesn't restart it. Hold a row and confirm the menu opens (no drag starts), then use **Select Several…** to tag two tracks at once.
- [ ] Open **Vibes** in the bottom bar: create, rename, open, and delete a vibe with the on-screen keyboard showing.
- [ ] Rotate the phone both ways on a device with a camera cutout: confirm nothing sits under the cutout, status bar, or gesture bar, and the sidebar scrolls to every vibe in landscape.
- [ ] Open the **Visualizer** view and switch between **Particles**, **Ink**, and **Pulsar** (native Vulkan `wgpu` underlay): confirm each native scene aligns cleanly behind the HUD with no black/white flash, touch controls stay responsive on top, and switching to **Library** or **Settings** hides the native surface cleanly.
- [ ] While a native Vulkan visualizer is active on Android, press Home to background the app, lock and unlock the screen, and return to Overtone: confirm no crash on `surfaceDestroyed` and rendering resumes cleanly on `surfaceCreated`.
- [ ] Rotate the phone between portrait and landscape while a native Vulkan visualizer is active: confirm the `SurfaceView` resizes and realigns cleanly with the visualizer stage.
- [ ] On a phone (360 to 430 px wide), open **Needs review**, tap a track so the **Inspector** opens: confirm the bottom navigation bar and player stay visible and tappable, the close button works, and tapping another tab switches to it.
- [ ] Swipe back (or press Back) with, in turn, a dialog open, the fullscreen Visualizer, the Inspector, and a non-Library tab showing: confirm each step closes only that one thing, ending on **Library**. At **Library**, confirm the first back shows "Swipe back again to go home", a second within two seconds backgrounds the app, and waiting longer shows the hint again.
- [ ] On a phone, confirm the active bottom navigation pill wraps its icon and label symmetrically for every tab, and that Library rows beyond the first are the same height and vertically centered between their borders.
- [ ] Switch directly between **Particles** and **Ink** on Android: confirm each stays as sharp after the switch as on its first show.
- [ ] Right after installing, open a native visualizer and press Home at once, before it appears: confirm the app leaves without freezing, and the visualizer draws when you return.
- [ ] With a native visualizer showing, change the font size or display size in Android's settings and return: confirm the visualizer works when you open it again.
- [ ] In **Settings > Library folders**, add a folder and check the prompt: **Scan folder only** just indexes, **Scan, audit & map** runs scan, then audit, then maps without a busy-job error, and **Not now** does nothing. On a phone, confirm the three buttons are stacked, full width, and easy to tap.
- [ ] Start a library track with embedded art, press Home, then lock the device. Confirm playback continues, the Android media card shows the title, artist, artwork, and moving progress, and the next local track starts while the screen is still locked. Repeat by leaving with Back twice. Open Overtone through the media card and confirm the player shows the current track and position.
- [ ] From Android Quick Settings and the lock screen, pause, resume, seek, and skip both ways. On Android 12 or earlier, verify the notification's play/pause and skip buttons. Skip to a track without cover art and confirm the previous cover clears. In **Quick Double**, verify the card shows both decks and skip changes the Deck B candidate. In **Check**, verify play/pause and seek control the checked file.
- [ ] Let the last track finish and confirm the media card clears. Pause mid-track and confirm the card stays available for quick resume. Swipe Overtone out of Recents while playing and confirm audio and the media card stop.
- [ ] Play something in SoundCloud or Spotify, then play a track in Overtone: confirm the other app pauses. Start the other app again: confirm Overtone pauses and its play button shows paused.
- [ ] While Overtone plays, take a phone call (or play a voice message in a messaging app), then end it: confirm Overtone pauses for it and resumes on its own afterwards. Start a navigation prompt in Google Maps: confirm Overtone gets quieter instead of pausing. Press play in Overtone during a call: confirm it stays silent and starts once the call ends. Let a track end during an album run with SoundCloud paused: confirm SoundCloud doesn't resume between tracks.
- [ ] On Android 12 or later, play a track, lock the phone, and take a call that lasts between 30 seconds and 4 minutes: confirm playback resumes on its own when the call ends, with the screen still locked, and keeps going for at least a minute. Then take a call longer than 5 minutes: confirm the media card goes away and nothing resumes.
- [ ] While Overtone plays through wired or Bluetooth headphones, unplug or disconnect them: confirm playback pauses instead of switching to the speaker.
- [ ] Tap buttons, chips, rows, bottom navigation tabs, and drag the scrubber: confirm no blue highlight flashes over them. Hold a finger on a row, a heading, and the player's track title: confirm no text gets selected. Hold in the search field: confirm you can still select and paste text.
- [ ] On a phone, check the polished layout by feel: Library rows show title over artist, the filter chips scroll sideways in one row, the **Vibes** drawer and the long-press menu slide up as sheets and close with a tap on the dimmed area (without tapping the row under it), and buttons scale slightly while pressed.

## Desktop-to-mobile companion sync

- [ ] On your Mac, open **Settings > Mobile companion**, click **Start host**, then **Pair a phone**: confirm a QR code, the LAN address, and a 6-digit code appear.
- [ ] On your Android phone, open **Settings > Desktop companion** and tap **Scan QR code**: confirm Android asks for the camera once, the code on the Mac's screen is read at arm's length and at an angle, pairing starts by itself, and the camera indicator goes away. Confirm the Mac then says which phone paired and hides the code. During the Galaxy S25 test for PR #165, the scanner preview blurred the code while the stock Camera app could focus on it. The Mac's code looked too small, and pairing succeeded after several adjustments.
- [ ] Scan the Mac's code with the phone's Wi-Fi off and Tailscale connected: confirm pairing works after about 10 seconds, once the Wi-Fi address has timed out.
- [ ] Tap **Don't allow** for the camera: confirm the scanner says how to allow it and that entering the address and code still works.
- [ ] On your Android phone on the same Wi-Fi (or Tailscale), open **Settings > Desktop companion**, enter the Mac address and 6-digit code, and tap **Pair and sync**: confirm your Mac's tracks, Vibes, and waveforms appear in the mobile Library without manually copying files.
- [ ] Tap an uncached track in the mobile Library: confirm it downloads on demand into the phone cache and starts playing with scrubbing and visualizers working.
- [ ] Switch **Audio quality** to **Compact AAC 256 kbps**, pin a Vibe with lossless FLAC tracks, and tap **Download pinned**: confirm the tracks transcode on the Mac via `ffmpeg` (`aac_at`) and play on the phone even in Airplane Mode.
- [ ] On the phone, assign a Vibe, mark a flagged track as **Verified OK**, and edit a metadata field, then tap **Sync now**: confirm all three edits appear in your Mac's desktop Library.
- [ ] Set **Audio quality** to **Compact AAC 256 kbps** and play a 96 kHz or 88.2 kHz FLAC on the phone: confirm it plays, and compare it by ear with the original.
- [ ] With Tailscale connected on both devices, click **Pair a phone** on the Mac: confirm a second `100.x.y.z` address appears, and that pairing through it works with the phone's Wi-Fi off.
- [ ] Quit and reopen Overtone on the Mac with the host running: confirm **Status** shows **Listening** on the same port and **Sync now** works on the phone without pairing again.
- [ ] Give the Mac a new address (or switch to its Tailscale one), then use **Reconnect** on the phone: confirm downloads, pins, and pending edits are still there and **Sync now** works.
- [ ] Tap a large uncached track, then tap a cached one before it finishes: confirm the second starts at once and the first doesn't take over when its download ends.
- [ ] Pin a Vibe and tap **Download pinned**, then clear Overtone's cache in Android's app settings: confirm the pinned tracks still play in Airplane Mode.
- [ ] Open a phone track from the Mac in the visualizer, **Quick Double**, and the track inspector's spectrogram: confirm beats, the double, and the spectrogram load.
- [ ] Map a few tracks on a Mac with Music Understanding, sync the phone, and open one of them on the phone: confirm the Arrangement section matches the Mac's, and that **Quick Double** on the phone picks the same drops as on the Mac for a pair of mapped tracks.
- [ ] Pin a Vibe of mapped tracks, tap **Download pinned**, then put the phone in Airplane Mode: confirm the tracks still show the Mac's sections and Quick Double still finds their drops.
- [ ] On the phone, open a track the Mac hasn't mapped so the phone maps it itself, then map it on the Mac and tap **Sync now** without leaving the track: confirm its Arrangement switches to the Mac's sections without restarting the app.
- [ ] With the Mac asleep, open several tracks whose Mac maps the phone hasn't fetched yet, one after another: confirm only the first waits for the Mac (up to about 10 seconds) and the rest open without waiting.
- [ ] On the phone, load two tracks the Mac hasn't mapped in **Quick Double**: confirm each deck shows **Basic analysis**, that its (i) reads clearly on a phone screen, and that a track with no sections and no Serato cues lists its drop as **Bar 17, guessed**. Then map both on the Mac, sync, and load them again: confirm the labels are gone.
- [ ] On a phone offline before Beat This! has ever downloaded, load a pair in **Quick Double**: confirm both decks show **Minimal analysis**. Judge by ear whether the wording matches how far off the beats are.
- [ ] On the same offline phone, load a pair of pinned tracks the Mac mapped with Music Understanding: confirm neither deck shows a label, since their beats come from the Mac's map.
- [ ] Open a track on the phone whose map the phone made itself: confirm **Reduced analysis** appears beside **Arrangement**, and listen to whether its sections are as far off as the (i) says.
- [ ] On the Mac, click **Revoke** next to the paired phone: confirm **Sync now** on the phone fails as unauthorized, and that **Reconnect** with a newly scanned QR code fixes it without losing downloads.

## Home server (`overtone-server`)

Needs a Linux machine: a Raspberry Pi 5 (and a Pi 4, or a mini PC, if you have them) running Debian 13 or Raspberry Pi OS based on it. Use a copy of some music, never your only copy. The server does not write to the music folder, but the drop-folder checks below copy files into it.

- [ ] Run `ldd overtone-server` on the Pi: confirm no `libasound.so.2` and no `libssl` or `libcrypto`. The container check in the pull request used Debian 13 on arm64 but not a Pi.
- [ ] First scan and audit of a few thousand tracks on a Pi 5, then a Pi 4: note the time, the peak memory (`/usr/bin/time -v`), and that the phone can still sync while it runs. The estimates in `engineering/plans/home-server-sync.md` are scaled from an M3 and are not measurements.
- [ ] Rescan an unchanged library of about 20,000 tracks on the Pi, with the music on a USB disk and then on a network mount: note how long the folder walk takes, and pick the scan interval from that.
- [ ] Copy new files into the drop folder with a Finder copy over SMB, with `rsync -a`, and with an SFTP app: confirm no half-copied file appears in the library, and that 30 seconds is long enough for each client. Note any client that writes in a way the settle time does not cover.
- [ ] While the server runs, pull the power during a scan and again during the audit, then start it: confirm it starts, the library opens, and the next scan finishes what was left.
- [ ] Suspend and resume the machine mid-audit: confirm the audit carries on or restarts cleanly.
- [x] Run the integrity check on Debian 13's ffmpeg 7.1 against a deliberately corrupted FLAC. Superseded: Overtone now requires ffmpeg 9 or newer (`MIN_MAJOR_VERSION = 9` in `crates/ffmpeg/src/locate.rs`), matching the bundled build.
- [ ] Listen to native-AAC transcodes at 256 and 192 kbps against the original FLAC on a few tracks. Confirm they are good enough to leave as the default.
- [ ] Request compact AAC for ten different lossless tracks at once from the phone on a Pi: confirm only one ffmpeg runs at a time (`ps`), all ten arrive, and the phone's five minute timeout is enough.
- [ ] Pair from the terminal over SSH: run `overtone-server pair`, and scan the QR code with the phone's **Scan QR code**. Try your usual terminal and font size, a smaller font, and a light theme with `--light-terminal`. The code was decoded in Node with the phone's decoder, but not by a camera.
- [ ] With `tailscale serve --bg 4242` on the server, pair and sync over `https://<machine>.<tailnet>.ts.net` from the phone on mobile data. This is the first time the Rust client meets a real Tailscale certificate (it uses the bundled root certificates, which accept Let's Encrypt). Also confirm in a **release** APK that Android allows it.
- [ ] Pair a release APK to the server over plain HTTP at the server's `100.x.y.z` address: confirm whether Android's cleartext setting (`usesCleartextTraffic=false` in release builds) blocks the Rust client. The research could not settle this from documents.
- [ ] Run `overtone-server devices revoke` for a paired phone and tap **Sync now** on it: confirm it reports unauthorized, and that **Reconnect** with a new QR code restores it.
- [ ] With a phone and a Mac both paired with the server (or two phones), edit the same Vibe, field, and review while one is offline, then reconnect it: confirm the edit made last wins on both, a field cleared on one stays cleared when the other syncs an older edit, a Vibe renamed on one still takes the other's assignment, and **Settings > Desktop companion** lists what the host didn't take.
- [ ] On your Android phone, turn off automatic date and time and set the clock three hours ahead. Go offline, edit a title, set the clock back to automatic, and wait a few minutes. Edit the same title on the Mac, then sync the phone: confirm the Mac's newer title stays and the phone's edit is listed as turned down. (The phone's steady clock is tested on Linux only.)
- [ ] Restore an older backup of the server's library over the current one and start the server: confirm the log says it started a new catalog epoch, and every phone downloads a full catalog once on its next sync.
- [ ] Restore a copy of the server's whole state folder (database and `catalog-epoch`) taken before the phone's last sync, start the server, and sync that phone: confirm it downloads a full catalog, and a Vibe made on the server afterwards has an ID in the millions. Do the same with the desktop app: restore an older `library.sqlite` over the app's library (once leaving `library.sqlite.catalog-epoch` as it is, once restoring it too), start the app with the companion host on, and confirm the phone takes a full catalog once each time.
- [ ] Sync a phone with a library of about 20,000 tracks over mobile data: note the compressed catalog size, how long the host takes to build it, and the memory the server holds for it. On an M-series Mac, a synthetic library of that size was 1.8 MB compressed and took a quarter of a second to build. A Raspberry Pi was not measured.
- [ ] Mirror a server onto your Mac: pair in **Settings > Home server mirror** with a folder under `local/` (never your real `~/Music`), choose a Vibe, click **Check the server**, then **Mirror now**. Confirm the size matches what lands in the folder, the files play, and Serato, Rekordbox, and Traktor accept them and their crates and cues keep working after a restart of the DJ app.
- [ ] Mirror with a nearly full volume (a small disk image works): confirm **Mirror now** is off when the preview says it does not fit, and that **Mirror now** without a check downloads nothing and says why.
- [ ] Mirror into a folder on an exFAT USB drive, then eject the drive and click **Mirror now**: confirm the files play, and that the second pass says the folder is not there and creates nothing under `/Volumes`.
- [ ] Quit Overtone (or pull the network cable) during a large mirror pass, then mirror again: confirm it resumes the partial file and ends with files that play.
- [ ] Remove a track from the server's library, replace another track's audio on the server (re-encode it), and mirror: confirm the first stays on the Mac under **Removed from the server**, the second arrives as a new file with the old one still there under **Replaced on the server**, and no file was deleted.
- [ ] With a Mac set up as a mirror, confirm **Start host** and **Pair a phone** under **Mobile companion** are off with a note, that a host that was running stopped when you paired and stays off after you reopen Overtone, and that a phone paired with the server can browse and play the server's library.
- [ ] Move a mirrored file into another folder on the server, let the server rescan, and click **Mirror now**: confirm nothing is downloaded, the mirror folder has the same single file, the track in your library is the same one (its cues and crates in Serato, Rekordbox, and Traktor are still there), and it is not listed under **Removed from the server**.
- [ ] Rename a Vibe you chose, on the server and then (separately) on your Mac, and click **Check the server**: confirm it is still ticked under its new name, and that **Mirror now** still mirrors tracks added to it. Delete a chosen Vibe on the server: confirm the card says it is no longer on the server, and untick it to clear the message.
- [ ] Tick several Vibes in a row quickly with the server far away (or a slow network): confirm every tick shows at once, no Vibe disappears from the list, and **Check the server** and **Mirror now** stay off until the last one is saved.
- [ ] Switch the server off (or pull the network cable) during a mirror pass: confirm the pass ends within a few seconds with a message that the server isn't answering, rather than going through every remaining file. Revoke the Mac on the server (`overtone-server devices revoke "Mac mirror"`) and mirror: confirm the message tells you to use **Reconnect**. Eject the mirror disk during a pass: confirm the message says the folder is gone.
- [ ] Give the server a new address (change its port, or reach it through another name), click **Reconnect**, and enter the address: confirm the mirror carries on with its folder, Vibe choices, and unsent edits. Then revoke the Mac on the server, click **Reconnect**, and enter the address and a new `overtone-server pair` code (also try pasting the pairing link): confirm it mirrors again with the same folder and that no phone-style tracks appear in the library. Paste the pairing link of a different server: confirm it is refused.
- [ ] Install the release archive on a clean Raspberry Pi OS (Debian 13) image by the steps in `docs/home-server.md`: confirm the checksum file verifies, the service starts under systemd with the unit as shipped (`systemctl status`, `journalctl -u overtone-server`), a scan and analysis run, `systemctl reload overtone-server` scans at once, and `systemctl stop` stops it within the timeout. Try `systemd-analyze security overtone-server` and note the score.
- [ ] Put the music folder under `/home` and on a USB disk and an SMB mount: confirm the service can read it with `ProtectHome=read-only`, and that it cannot write to it (`sudo -u overtone touch` fails).
- [ ] Run `gh workflow run release.yml --ref <branch>` (a dry run) after merging this stack: confirm both Linux archives and their `.sha256` files are built, `overtone-server --version` matches, the archives unpack flat with the four files, and they run on a Pi and on Ubuntu 24.04.
- [ ] Check the oldest glibc the release archive needs (`objdump -T overtone-server | grep GLIBC_ | sort -uV | tail -1`) against Raspberry Pi OS (Debian 13).
- [ ] Upgrade a server that has a library from the previous release: confirm a copy appears in `library.sqlite.backups/` and the server starts on the migrated library.

## Library backups and recovery

- [ ] With a scratch library in the packaged app, open **Settings > Library backups** at 1280 × 860 and 840 × 560. Reach the snapshot picker, compare controls, checkboxes, and confirmation by keyboard. Check that long paths and lists wrap without horizontal scrolling.
- [ ] Create a snapshot, change a metadata override and quality review, then delete a nested Vibe containing a track. Find the edits in **Change history**. Compare with the saved snapshot and recover the selected Vibes and membership. Check that the metadata and review edits you left unselected are still in the inspector.
- [ ] In the native save dialog, export a library archive. Verify a snapshot from Settings, then import the archive into an empty scratch Overtone profile with the audio available at the saved paths. Compare tracks, Vibes, and history and play one track. Try importing into a populated scratch profile and confirm its existing data remains. Partial check December 29, 2026 (macOS 27.2.1 arm64, bundled debug build fc1cb21): a manual snapshot saved, verified in a temporary library, and compared with no organization differences; the native save dialog exported a library archive and the app reported it verified. Import into a separate empty scratch profile failed with `database error: FOREIGN KEY constraint failed`; the destination still showed 0 tracks. The source had 40 FLAC tracks, a playback history entry, health findings, and no Vibes. Scratch data and archive are at `/tmp/overtone-manual-20261229/`, and the empty destination is `/tmp/overtone-manual-import-20261229/`. Import into the original populated scratch profile was refused with an empty-library message; its 40 tracks and library folder remained visible.
- [ ] Restore a scratch archive from a profile that had sharing enabled and a paired phone. Relaunch and confirm sharing is off and the phone has to pair again.
- [ ] Reduce the backup count and storage limit from Settings. Check that the latest managed snapshot stays and that an exported archive and the backups from DJ sync stay available.

## Linux desktop app

Use a real Linux desktop, not a container: CI already installs both packages and starts them under `xvfb`. Try Ubuntu 24.04 or newer with GNOME, and if you can, KDE Plasma and an arm64 machine. Use copies of music, not a real library.

- [ ] Install the `.deb` from a dry run (`sudo apt install ./Overtone_<version>_linux-x86_64.deb`). Overtone appears in the app launcher with its icon and opens. Remove it with `sudo apt remove overtone`.
- [ ] The AppImage opens with a double click after `chmod +x`, and shows its icon in the dock.
- [ ] Add a folder, scan it, and play FLAC, WAV, AIFF, MP3, and M4A files. Each sounds right, and seeking and the waveform keep up.
- [ ] Media keys on the keyboard and the GNOME (or KDE) media controls show the title, artist, and cover, and play, pause, skip, and seek. When a track ends they go back to the previous player.
- [ ] While the Visualizer plays full screen, the screen doesn't dim or lock. It does again after you leave it.
- [ ] The Visualizer runs smoothly on the machine's GPU. On NVIDIA, note whether the window stays blank; if it does, try `WEBKIT_DISABLE_DMABUF_RENDERER=1`. The wgpu visualizers have their own checks under [GPU visualizers on Windows and Linux](#gpu-visualizers-on-windows-and-linux).
- [ ] Export a track as AAC, MP3, and FLAC and listen to each. The AAC uses ffmpeg's own encoder: note whether it sounds worse than the Mac's at 256 kbps.
- [ ] The keyboard shortcuts overlay (`?`) and the Quick Tag palette say Ctrl and Alt, not ⌘ and ⌥, and Ctrl+K, Ctrl+F, and Ctrl+1 to Ctrl+5 work.
- [ ] **Reveal in the file manager** in Check opens the folder with the file selected.
- [ ] Drag files from the file manager onto the window to import them.
- [ ] The window is legible at its minimum size (840 by 560) and on a HiDPI screen with scaling.

## GPU visualizers on Windows and Linux

Every visualizer is drawn with wgpu on these systems too, and the page has no WebGL. On Linux, Particles, Black Hole, and Ink were seen drawing under the page in a VM on X11 with llvmpipe, and typing still worked after the web view moved. Nobody has run the Windows version, or either on a real GPU, or Linux on Wayland. Run the log with `RUST_LOG=info` to see the `visualizer:` lines.

- [ ] **Linux, X11 and Wayland:** in a GNOME session on Wayland and in an X11 session, open all six visualizers while a track plays. The picture fills the area behind the controls with no gap or offset, the scene picker, title, and timeline stay on top and clickable, and the log names the Vulkan GPU in `visualizer: drawing with`. Resize the window and go fullscreen: the picture follows without a stretched frame lasting more than a moment.
- [ ] **Linux, after the move into the overlay:** typing in the library search, keyboard shortcuts, scrolling, drag and drop of files onto the window, and right-click menus all still work after the Visualizer has been opened once. (The web view moves into a GTK overlay when the app starts its visualizer stage.)
- [ ] **Linux, frame rate:** fullscreen on a 1080p display, **Particles** reaches the display's rate on a discrete GPU, and on integrated graphics it settles at a smaller picture rather than stuttering. The log's `visualizer: drew ... a second` line on leaving the Visualizer gives the rate. Note the rate at 4K: frames are copied back from the GPU there, and this is where that would show.
- [ ] **Linux, hidden window:** minimize the window while **Particles** shows, wait a minute, and check with `top` that Overtone uses little CPU. Restore it: the picture comes back within a second.
- [ ] **Windows 10 and 11:** open all six visualizers while a track plays, on DirectX 12. The picture sits under the page, not over it: the controls stay visible and clickable. Check at 100%, 150%, and 200% display scaling, with the window dragged between two monitors with different scaling, and fullscreen. The log names the GPU in `visualizer: drawing with` and the display's rate, and the picture lines up with the area behind the controls at every scale.
- [ ] **Windows, compiling shaders:** note how long the first show of each visualizer waits (the log's `visualizer: built ... in`). Windows compiles with FXC, which is slow on large compute shaders; note any that fail.
- [ ] **Switching:** open all six visualizers in turn, then switch between them again: the first show of each builds while the old one keeps moving, and the second is instant.
- [ ] **No usable GPU:** on Linux without a Vulkan driver (or with `VK_ICD_FILENAMES=/nonexistent`), and in a Windows VM without GPU acceleration, open **Particles**. With lavapipe or WARP installed it runs slowly at a small size; without them the stage shows "Particles couldn't start on this computer's graphics card", the reason, and **Try again**, and **Shuffle** shows the same message, since none can start.

## Oscilloscope on the native stage

Oscilloscope is drawn by `crates/visualizer` now. Its shaders were checked on Metal, and translated to HLSL (shader model 5.0) and SPIR-V with naga, and rendered frames of all three looks were checked for lit traces on a dark bezel, but no one has looked at it running in the app, or compared it with the WebGL version it replaces.

- [ ] Open **Oscilloscope** while playing a track with steady bass notes, then one with busy drums, and compare it with the old version (a build from before this change). Check that the phosphor green, the amber graticule and ticks, the curved glass, and the bezel look the same at 1280x860, 840x560, and full screen, and that the composite trace is as tall as before. The sines and the partial sum in the second look are about 0.72 times their old height now, so they match the rows.
- [ ] While it plays, check the three looks: the first peels the waveform into four colored bands (Highs, Mids, Bass, Sub), the second turns each band into a pure sine with a warm partial sum over the waveform, and the third folds everything back into one green trace on the 0 V axis. Changes between looks should turn into each other over about a second, with no fade and no jump.
- [ ] A steady note builds up brighter on the glass than a changing waveform, and the afterglow never reads as a second picture during a change of look. Pause: the trace settles to a flat line and the glow dies out within a second.
- [ ] Switch away from **Oscilloscope** and back, and hide and reopen the Visualizer: each time the glass starts dark with a flat trace and the bands peel apart again, as the old version did, and the look you were in stays. Resize the window while a steady note plays: the glow doesn't flash or dim.
- [ ] On a 2560x1720 or larger window, the log's `visualizer: drew ... a second` line stays at the display's rate with **Oscilloscope** shown, and the picture is sharp (the pace only lowers it on a slow GPU).
- [ ] In the second look, the sines and the partial-sum overlay line up with the waveform rows they come from (the overlay follows the composite trace closely on a steady tone).

## Music data on the native stage

The native stage now computes the track's music state (instrument levels, section and next section, anticipation and release, a palette, and the bar phase) and shares one set of music events across visualizers. No visualizer reads it yet, so there is nothing to see until a port does. Check these when the first one does.

- [ ] **A track with a music map:** in a native visualizer that reads `BeatState.music`, a vocal passage lifts the vocal-driven part and an instrumental passage leaves it flat. Check a Mac with Music Understanding and a Linux or Windows computer with Overtone's own maps.
- [ ] **A track whose map isn't ready:** play a track that was never analyzed. The visualizer starts on the audio alone (`music.has_map` false), and picks up the map without a jump a few seconds after the analysis finishes.
- [ ] **Seek:** drag the playhead across a drop and back. Bar-locked motion lands on the beat at once, with no catching up, and the colors glide to the new section instead of cutting.
- [ ] **Shared events:** switch to a visualizer in the middle of a drop. It opens with the drop already in progress, not at rest.
- [ ] **Switch during a vocal:** switch between native visualizers while someone sings. The level that follows the vocal doesn't dip at the switch, and it doesn't dip when the map is loaded again (after an analysis finishes, or a paired Mac refreshes it).
- [ ] **Loudness from the first second:** start a track you've already checked, on a quiet master and on a loud one, in **Particles**, **Ink**, **Black Hole**, and **Fractal**. They move with the music from the first bar instead of spending a few seconds adapting, and switching between them doesn't make any start over.

## Linux setup and platform boundary

The Mac side is checked (see [platform boundary](platform-boundary.md#checked-on-apple-silicon)).

- [x] Decide whether Overtone's minimum ffmpeg version (6) is right for the integrity check. Decided: raised `MIN_MAJOR_VERSION` to `9` in `crates/ffmpeg/src/locate.rs` so the CLI and server match the bundled build and reject older system binaries with instructions to install a newer ffmpeg on `PATH` or set `OVERTONE_FFMPEG`.

## Android in-app APK updater

- [x] Configure signing and publish versioned Android prereleases with both APK filenames and `latest.json`. The [signing issue](https://github.com/JacksonFergusonDev/overtone/issues/150) records the successful publish and manifest check.
- [x] Update in place and keep the paired library. The Galaxy S25 updated from signed build 10219 to 10220 through **Settings > App updates**. The same paired host and three synced tracks remained, Android kept local-network and file access, and **Sync now** authenticated with the existing pairing.
- [ ] Verify local-track retention and the install permission prompt in one pass. On an older signed build that contains the installer fix, add and play a track from a local folder. Turn off **Allow from this source** for Overtone, then use **Settings > App updates > Check for update > Download & install**. Grant permission when prompted, return to Overtone, and tap **Install update**. Confirm it reuses the downloaded APK, shows the newer build after reopening, and plays the local track without requesting storage access again.
- [ ] When changing Android publishing, verify that the workflow keeps the two newest Android prereleases and tags, skips non-Android commits on `main`, and leaves the desktop latest release unchanged. Re-run an older successful Android workflow and confirm it skips publishing a duplicate or older build.

## Visualizer playback and appearance

- [ ] Open the **Visualizer** view and check the scene buttons run Particles, Black Hole, Pulsar, Ink, Fractal, Oscilloscope, with no Flame, Tunnel, or Speaker. Open Particles fresh and confirm it starts on the hypercube, that the next look (press next look or wait) is the cloud, and that the looks then continue knot, galaxy, sphere.
- [ ] Open **Oscilloscope** while playing a track with sustained bass notes, then one with busy drums. Check that the beam glows from its own light (a hot, nearly white core with bloom, not a flat neon line), that a steady note builds up brighter on the glass while changing waveforms leave only a faint, quick afterglow, that the afterglow never looks like a second picture during the look changes (bands peeling out, turning into sines, folding back into one trace), that the graticule is a dim, steady amber that does not pulse with kicks, that the trace height no longer swells with the bass, and that the glass is near black with a soft reflection and the bezel reads as a dark frame at 1280x860, 840x560, and full screen. Pause: the trace settles to a flat line and the glow fades out.
- [ ] In the app on a Mac, open **Fractal** (drawn with wgpu) and play a house track and a drum and bass track. All eight shapes (rings, honeycomb, diamonds, rose mandala, spiral, portal, prisms, star) look as they did in the WebGL version (see them in Git history, `app/src/lib/visualizer/kishimisuFractal.ts`, if you need to compare): rings brightest in the middle and falling away to black, no shimmer or moire in fine rings, one color and accent per shape. Kicks send separate ripples out through the rings, bass swells the pattern, claps flare along one side, hats glint on the outer rings, downbeats close a ring in from the edge, a build tightens and slows the rings and darkens the edges, and the drop releases them behind a shell of light. Nothing pumps on every beat, and a change of shape bends one into the next with no jump. Check at default and minimum sizes, in fullscreen, on a display at 120 Hz, and that the Kishimisu credit still shows under the controls. Leave it running for hours or seek around: the rings never stall or jump. Switch away and back: it starts clean, with no old ripples, and keeps its shape. Also check on Windows (the shaders went through naga to HLSL here, not through FXC itself), Linux, and Android.
- [ ] In the app on a Mac, open **Pulsar** (drawn with wgpu) and play a house or garage track and a drum and bass track, each with a build and a drop. The star turns and locks to the bar, kicks send separate rings across the disk, snares crack the crust and throw plasma, hats glint, downbeats flare, a build pulls the camera in and speeds the spin, and the drop throws the camera back behind a shell of light. Nothing pumps on every beat and the picture never goes to a white wash. Compare with the WebGL version in Git history (`app/src/lib/visualizer/pulsarScene.ts`) if you need to.
- [ ] In **Pulsar**, step through the three looks (lighthouse, disk, magnetar) and check each changes the shape and not only the color, and that a change of look bends one into the next with no jump. Play a track with a vocal and check the dust sings with it, and a track without a map and check the dust still follows the mids.
- [ ] In **Pulsar** on a 120 Hz display, and on a slow computer or a busy one, check the picture stays smooth and about as bright when it draws fewer particles, with no flicker as the pace changes.
- [ ] Switch between **Pulsar** and the other visualizers by hand and in **Shuffle**: the light of one flows into the other, Pulsar opens in the middle of a drop if one is playing, and it starts fresh with no leftover rings or flash.

## Golden images for the visualizers

- [ ] Look at the seven pictures in `crates/visualizer/golden/` (the six `visualizer-*.png` sheets, four moments each, and `transitions.png`, a clicked switch and one of Shuffle's at a quarter, half, and three quarters) and say whether each is a fair picture of its visualizer or transition. They are small (160 x 96 and 80 x 48) and drawn from a made-up track, so they only need to look like the thing. If one looks wrong, fix the visualizer or the script, then regenerate with `OVERTONE_GOLDEN=update cargo test -p overtone-visualizer golden`.
- [ ] Run `cargo test -p overtone-visualizer golden` on another Apple Silicon Mac (an M1 or M4, or after a macOS update) and say whether it passes. It was only measured on one M3, where 77 comparisons over 11 runs were bit for bit identical. A failure on a second machine is a decision to make: regenerate the pictures, loosen the tolerance in `golden.rs`, or run the tests only on the maintainer's machine.

## Visualizer research spikes

- [x] Decide whether a MilkDrop-style kind (Lactea presets) is wanted at all. Decided: no, keep only Overtone's native visualizers. The [Lactea spike](decisions/lactea-milkdrop-spike.md) measured 3 to 7 ms a frame at 2560x1720, and its stills fill the frame with saturated color, which the guidelines rule out.
- [ ] Play a bass-heavy garage or drum and bass track with sustained, sharp-attack bass notes and watch the kick-driven parts of Pulsar and Particles: do kicks flash on bass notes with no drum under them? The [HPSS spike](decisions/hpss-kick-detection-spike.md) found about 100 false kicks a minute on a synthetic worst case and had no ground truth on real tracks.

## Visualizer 120 Hz pacing

Only on a ProMotion Mac. See [120 Hz frame pacing](decisions/visualizer-120hz-pacing.md).

- [ ] In the app on that display, open **Particles** and read the log line `visualizer: Particles goes to ... at 120 frames a second`. It should settle at 120 frames a second at a quality step the eye can't tell from full. Check the motion looks smooth and the picture doesn't pump as the step changes.
- [ ] Switch to another app with cmd+tab and straight back within a second, several times, while a visualizer runs. wgpu issue 11001 says Metal can freeze for about a second: note whether the visualizer stutters.

## Shader hot reload

- [ ] Run `cargo run -p overtone-visualizer --features hot-reload --example particles -- <track> --scene pulsar`, play, and edit a number in `crates/visualizer/src/pulsar/shaders/grade.wgsl`. The picture rebuilds within a few seconds with the track still playing, the visualizer keeps its look, and nothing jumps. Then break the shader (misspell a variable): the window keeps drawing the last good picture and the terminal shows the line and column of the error. Fix it and the picture comes back. (The `capture --watch` path was run and works; the window was not.)

## Visualizer per-pass timing

- [ ] Open Xcode, attach it to the `particles` example (see [per-pass timing](decisions/visualizer-pass-timing.md#xcode-metal-frame-capture-for-the-big-compute-passes)), capture one frame of **Particles**, and check the debugger's times are close to the `capture --passes` table. Note the occupancy and bandwidth of the fluid and dust passes.

## Visualizer HDR

On a Mac whose display has EDR headroom, such as a MacBook Pro's built-in display. See [HDR output](decisions/visualizer-hdr-output.md).

- [ ] In a dim room, open **Particles**, **Black Hole**, **Pulsar**, **Fractal** and **Oscilloscope** and toggle **HDR** on each. Glints and cores go past white and the rest looks the same. Judge whether it is better or only brighter, and that nothing glares or flashes on a drop.
- [ ] Toggle **HDR** while a track plays and while a transition runs: the picture rebuilds within a few seconds and no switch afterwards looks wrong.
- [ ] With **HDR** on, turn the screen's brightness from low to full while **Black Hole** shows its orange look. Highlights dim toward standard white as the room runs out, and no core turns yellow or flat for more than about a second.
- [ ] Step **Black Hole** to its third look and toggle **HDR** twice. It stays in that look.
- [ ] Leave **HDR** on, restart the app, wait a few seconds, then open the Visualizer. The first picture comes as quickly as with **HDR** off, and the log shows the selected visualizer built once.
- [ ] With **HDR** on, drag the window to a display without HDR and back. The picture follows within a second or two, with nothing clipped flat or washed out.

## Visualizer cover tint

See [artwork and key tint](decisions/cover-tint.md).

- [ ] Turn **Cover tint** on and play tracks whose covers are strongly red, green and blue, then one with grey artwork and no key. Each visualizer leans toward the cover within about a second, still reads as itself, and keeps its darkness. Judge whether 25 degrees is visible enough without looking wrong, especially on **Pulsar**'s lighthouse colors and **Ink**'s pigments.
- [ ] With it on and a red, then an orange cover, watch **Black Hole**'s orange look: both pull it toward the cover, never away. Look for seams in smooth gradients on **Fractal** and **Ink**, where neighboring colors could turn opposite ways.
- [ ] With it off, start a track and turn it on: the colors lean within about a second. With it on, skip quickly through tracks on an external drive: the visuals follow each new track at once, and the colors end on the last cover.
- [ ] With it on, switch visualizers and tracks during a transition: the hues ease, with no jump or flash, and the frame rate holds on **Particles**.

## Folder watching (spike, not wired in)

[Crate evaluations](spikes/crate-evaluations/README.md) measured `notify` on the internal APFS volume only. Before wiring a watcher into the server or the app, check the cases the spike couldn't:

- [ ] Run `WATCH_DIR=/Volumes/<drive>/scratch cargo run --release --bin watch_spike` in `engineering/spikes/crate-evaluations` (the folder must exist) for an external APFS drive, an exFAT USB stick, and an SMB share. Note which of them deliver events, how late, and whether the storm loses paths.
- [ ] Unplug the external drive while a storm of files is arriving and confirm the watcher reports an error or a rescan request rather than going quiet.

## Nested vibes and Quick Double scope

- In the desktop app at default and minimum window sizes, create a parent and two sub-vibes. Assign one track to both the parent and a child. Check that the parent counts it once and **Direct tracks only** limits the library to direct assignments.
- Collapse a nested vibe, then move it by dragging and by using **Move to…** with the keyboard. Check the new path, selection, collapsed state, and assignments. Try a destination that already has a vibe with the same name.
- In **Quick Double**, play a pair and switch among **All tracks**, **Shares a vibe with Deck A**, and a selected branch with **Include sub-vibes** on and off. Check that playback continues and that **Next** and **Prev** stay within the results. Rename or move the selected vibe and check that the selected scope follows it. Delete it and check that the app asks for a new scope.

## Import Collection

- At both desktop window sizes, edit several rules while a preview is being built and verify the newest edits win. Check the action row, open a full-screen tree, pinch and Ctrl-scroll over a node, and exit with Escape. Open **Library stats** and compare the reported formats and bitrates with scratch files of known properties.
- With scratch copies, skip the `Everything Else` branch and skip the `My Favourite` level under `DnB`. Add Serato crates named `Drum & Bass` and `Saturday Set` that share some of those tracks. Check the destination, evidence and counts in both views. Approve the folder match and the separate set vibe, refresh, then check that a shared track has both vibes once. Confirm skipped and unavailable tracks require individual review.
- Preview a scratch source with a folder named `Jungle:Breaks`. Check that its suggested vibe reads `Jungle Breaks` and the source path stays intact. Enter an invalid custom name, refresh, and verify that **Edit rule** opens the affected folder’s control inside the tree.
- In a scratch account, open **Import Collection** with a test Music folder, a mounted test volume containing `_Serato_/Subcrates`, and a Rekordbox XML export. Verify the suggestions and counts, then check manual selection with missing sources or denied access. Leave a permission prompt unanswered and check that **Add Serato crates** still opens the folder picker. Confirm that only selected sources enter the preview.
- At 1280 × 860 and 840 × 560 in the desktop app, drag and zoom a deep folder tree, edit a node, switch to the list, and check destinations after refreshing. Confirm repeated layouts start expanded, retain a batch choice, and show individual rules after one exception. Drag from the tree background across its edge and confirm the page text stays unselected. Check that hiding skipped branches preserves explicit rules and that nested Serato crates and Rekordbox playlists appear in their tree views. Select nodes near the edge of the tree and edit their rules in place at both window sizes. Verify that skipped levels are easy to spot, that all source cards and add buttons stay visible, and that mirroring defaults to checked only for new sources.
- On desktop, open **Import Collection** and choose a throwaway collection with repeated selection tiers, direct tracks in a tier, and an album branch. At the default and minimum window sizes, set one tier to skip its level, leave another index only, and override an exception. Refresh the preview and check each destination, count, and skipped branch before applying.
- Reopen the same folder after moving an imported vibe, manually removing one assignment, and adding a track to the scratch folder. Check that the moved ID remains the target, the removed assignment stays removed, and the preview shows the new track. Check that the new track is available in the corresponding Quick Double scope.
- Check cancel and stale preview behavior with the scratch library. Compare the local audio files and DJ software data before and after the workflow.
- Preview a scratch collection with spelling variants, `DnB` and `Drum and Bass`, a likely typo, and unrelated labels with similar words. Verify that each explanation is legible at minimum window size, decisions can be accepted or kept separate, and converging folders require explicit approval.
- Include a readable audio candidate with invalid tags in the scratch folder. Check that the import finishes and lists the warning. Check the album hint with an indexed release folder whose name contains its album title.
- At default and minimum desktop window sizes, use the keyboard and pointer to add two scratch music folders, a Serato `Subcrates` directory, and a Rekordbox XML export. Confirm a suggested match individually and in bulk, choose a different vibe for another group, and make a separate vibe for one unmatched playlist. Leave a gig crate out. Verify the combined counts, missing-reference details, and that the library shows a track in both confirmed vibes.
- With a scratch library, sync your vibes to Serato and to a Rekordbox XML file, then add both to **Import Collection**. Check that the crates and playlists under `Overtone` are marked **Synced by Overtone** and stay out of the bulk actions.
- Make the same scratch playlist in Serato and Rekordbox, with no matching folder or vibe. Check that both offer one shared vibe and that the import creates it once with the tracks from both.
- Export a scratch Rekordbox collection, import it, add a track to a playlist, and export again under a new filename. Check that **Continue from** keeps your choices and adds only the new track, and that **Start fresh instead** drops them.
- Import your own library, or a clone of it, and note which suggested matches you accept, correct and reject. Add the counts to the [evaluation results](plans/collection-import-evaluation.md#results-so-far).
- In Serato, make static and smart crates against scratch audio, including an external drive. In Rekordbox, export a scratch collection with nested playlists and a track in several playlists. Verify the imported groups and file paths against the original memberships and compare the selected source files before and after import.

## Opus and Vorbis playback and companion transcoding

- [ ] On an Android phone, scan a local folder containing a long `.opus` DJ set (1+ hour) and an `.ogg` Vorbis track: confirm both appear with their duration and tags, play cleanly by ear with no clicks or glitches, seek quickly across the full length of the DJ set without hanging, and drive the visualizer cleanly.
- [ ] On a Mac, run `just ffmpeg` (or verify CI's macOS build) to confirm `scripts/build-ffmpeg.sh` builds `libopus` statically for Apple Silicon and Intel, then pair an Android phone, set **Audio quality** to **Compact Opus 160 kbps (Recommended)** and **Compact Opus 128 kbps**, and stream/pin a lossless FLAC: confirm the Mac transcodes to `.opus`, the phone caches and plays it cleanly by ear, and already-lossy `.opus` or `.mp3` files are served as-is without re-encoding.
- [ ] On an Android phone, play a recorded internet radio stream saved as one `.ogg` file made of several joined recordings: confirm that it plays past each join with no error or gap, and that you can seek to a point after a join.
- [ ] Pair a phone that runs the previous Overtone release with this version, with an `.opus` file in the desktop library: confirm that the catalog still syncs. Update the phone's app and confirm that the track then shows as Opus after the next sync.
- [ ] Open a copy of a library made by the previous release: confirm that tracks, Vibes, edits, and quality reports are all still there, then add a folder with `.opus` and `.ogg` files.

## Cache health alerts

- [ ] After the **Cache health** workflow is on `main`, run `gh workflow run cache-health.yml` and confirm it runs. Check that your GitHub notification settings send you failed Actions runs, and that the first failed scheduled run reaches you (GitHub notifies whoever last changed the `cron` line).
- [ ] The next time **Cache health** finds a missing cache, check that it starts the rebuild, that the run saves the cache, and that an Android rebuild publishes no prerelease.

## Play queue

- [ ] On a Mac, play a track from one vibe, open another vibe, queue two tracks from it with `Q`, and put Overtone in the background. Let the track end, or seek near its end: both queued tracks play, then the first vibe goes on where it left off. Now Playing and the media keys follow each change. Partial check December 29, 2026 (macOS 27.2.1 arm64, bundled debug build fc1cb21): in All Tracks, two queued FLACs followed the original track in order after seeking near each end, then playback resumed at the next track in the original list. Vibe scopes, background operation, Now Playing, media keys, and sound by ear remain open.
- [ ] In the packaged Mac app, open the queue with about 30 tracks in it and drag one by its handle, including past the bottom edge so the list scrolls. The row stays under the pointer, the others make room, and no drop overlay for files appears. Drag a track from **Next from** into the queue and another one back. Tauri handles drags itself on macOS, which the browser preview can't show.
- [x] Quit with tracks in the queue and open Overtone again: the queue is still there and nothing plays until you press play. Checked December 29, 2026 (macOS 27.2.1 arm64, bundled debug build fc1cb21): two queued tracks returned in order, with Nothing playing and Play shown after reopening.
- [ ] On an Android phone, hold a track and choose **Add to Queue**, then open the queue from the full-screen player. Drag a track by its handle, scroll the list by swiping elsewhere, tap a track to play it, and press Back: the queue closes and the player stays open. The header clears the status bar and camera.
- [ ] On an Android phone, queue three tracks and lock the screen: each one starts when the last ends. Repeat with tracks that stream from a paired Mac.

## Keyboard, menus, and undo

The browser preview and jsdom cover the logic; these need the packaged app, where WKWebView handles focus and keys itself.

- [ ] In the packaged Mac app, right-click a track, then a vibe in the sidebar: the menu takes the arrow keys, `Enter`, and `Escape`, no focus ring appears around it, and afterwards the arrow keys move through the track table again.
- [x] In the packaged Mac app, click **Settings** in the sidebar and press `Space`: playback starts. Then reach **Sync** with `Tab` and press `Space`: Sync opens and playback doesn't change. Checked December 29, 2026 (macOS 27.2.1 arm64, bundled debug build fc1cb21): Space resumed the paused track after clicking Settings; Shift-Tab reached Sync and Space opened it while the playback clock continued.
- [ ] Press `⌘ 6` to `⌘ 9` and `⌘ Z` in the packaged app: each does what the shortcut list says, and `⌘ Z` in a text field still undoes typing.
- [ ] Drag tracks onto a vibe and choose **Undo**, then mark a flagged track **Verify OK** and press `⌘ Z`: the tags and the review go back, and the track returns to **Needs review** selected.
- [ ] With VoiceOver on, open the menu for a track, a delete dialog, and the shortcut list: each is announced, and focus returns to where you were.
- [ ] On an Android phone, tap **⋯** beside a vibe: the sheet opens, each action works, and Back closes it.

**Dev-only observations (partial, 2026-12-27):** macOS 27.2.1 arm64, HEAD `9d503beb`, `just dev` with a scratch data directory and copied audio. These do not satisfy the packaged-app checks below; leave the boxes unchecked.

- Track context menu: arrows highlighted items without an outline, Enter on Play restarted the track, and Escape closed the menu; Down then moved the track selection. The Scratch vibe menu also accepted Down, Enter and Escape. After escaping that menu, Down did not visibly move the selected track (recheck focus in the packaged app).
- After clicking Settings, Space paused and restarted playback; Shift-Tab reached Sync and Space opened it without pausing. Cmd-6/7/8/9 opened Sets, Check, Duplicates and Visualizer. A dragged Scratch tag was removed by the toast Undo; Verify OK on the scratch suspect was undone by Cmd-Z, returning it selected to Needs review.
- Search accepted `q j 1` and Space; Cmd-Z, Shift-Cmd-Z, X, C, V and A and the corresponding Edit commands acted on text. Table Space, J/K, arrows and 1-9 produced the expected visible playback/selection/seek changes. Beep and sound smoothness were not assessed.
- In the full track inspector, Cmd-= changed zoom from 1x to 1.5x and Shift-Cmd-= to 2.3x. A 1.5-second held Cmd-= produced just one step through this input client; physical-key repeat and keypad plus remain untested.
- Menu observations: Edit > Undo Last Tag or Review removed a scratch drag tag and then became gray. Checked All Tracks and Instrument theme stayed checked when chosen; Mute toggled on and off. Preview Sync > Serato opened a preview without applying. View > Sync restored a minimized window; Playback > Play changed state while it stayed minimized. An unsaved inspector title survived Cmd-3 then Cmd-1. Write Metadata and Restore Original dialogs named the selected scratch track and remained bound to it after Down; only the scratch file was written/restored.
- In the delete-vibe dialog and folder picker, direct Overtone actions inspected were gray, but submenu parents remained navigable with gray children, and native Close Window and Enter Full Screen remained enabled. About showed a generic folder icon and version 0.1.0; no copyright was visible in the dev dialog. These need packaged-app recheck.
- Visualizer F entered fullscreen; Ctrl-Cmd-F exited and the sidebar returned. View showed Enter Full Screen outside and Exit Full Screen inside after using the menu. Other menu shortcuts, VoiceOver, alternate layouts, keypad input, green-button fullscreen, close behavior and packaged verification remain open.

### Mac menu bar

An automated run of the app confirmed that the items follow the page. These need someone at the keyboard, in the packaged app.

- [ ] Read through every menu: the names, order, and shortcuts look right, **Overtone > About Overtone** shows the icon, version, and copyright, **Services** fills in, **Window** lists the window, and **Help** has its search field.
- [ ] Press each shortcut the menus show, once in the track table and once in the search field: each acts exactly once, with no beep. Hold `⌘ =`, then `⇧⌘ =`, then `⌘` with the number pad's `+` in the **Track inspector**: each keeps zooming, one step at a time.
- [ ] In the search field, type `q j 1` and a space: all of it is typed. Then use `⌘ Z`, `⇧⌘ Z`, `⌘ X`, `⌘ C`, `⌘ V`, and `⌘ A`, from the keyboard and from **Edit**: each acts on the text.
- [ ] Press `Space`, `J`, `K`, the arrows, and `1` to `9` in the track table: each acts once, with no beep.
- [ ] Tag tracks by dragging, then choose **Edit > Undo Last Tag or Review**: the tags go back. With no message showing, the item is gray.
- [ ] Hold the down arrow in a long track table with music playing: the cursor and the sound stay smooth, and the **Track** menu is right as soon as you stop.
- [ ] Open the delete dialog of a vibe, then a folder picker: apart from the links in **Help**, all of Overtone's own items are gray. They come back after you cancel.
- [ ] Choose the checked view, the checked theme, and **Mute** twice: each checkmark is right afterwards.
- [ ] With the window minimized, choose **View > Sync**: the window comes back. Choose **Playback > Play** with it minimized: it stays minimized.
- [ ] Choose **Library > Preview Sync > Serato**: **Sync** opens at Serato with the preview, and nothing is written.
- [ ] Try `⌘ W`, `⌘ H`, `⌥⌘ H`, `⌘ M`, `⌃⌘ F`, and `⌘ Q`: each does what it did before the menu bar existed. Leave the **Visualizer**'s fullscreen with `⌃⌘ F`: the sidebar comes back.
- [ ] With a keyboard layout that isn't US, such as German or French, check that `⌘ +`, `⌘ -`, and `⌘ ,` are on usable keys and that `⌘ +` zooms one step.
- [ ] Select a track and choose **Track > Write Metadata to File…**, then press the down arrow at once: the dialog names the track you chose it for. Do the same with **Track > Restore Original Metadata…**.
- [x] Type in a metadata field in the inspector, press `⌘ 3`, then `⌘ 1`: the text is still there, unsaved. Checked December 29, 2026 (macOS 27.2.1 arm64, bundled debug build fc1cb21): the unsaved title remained in its editor after navigating to Sync, back to All Tracks, and reopening the inspector.
- [ ] In **Import Collection**, choose **Full screen** above the tree: the menu's items are gray. Press `⌘ 4`: **Settings** opens and you can click in it.
- [ ] Open the **View** menu in and out of full screen: the last item says **Exit Full Screen**, then **Enter Full Screen**, also after you use the window's green button.
- [ ] With VoiceOver on, go through the menu bar with `⌃⌥ M` and the arrows: it reads each title, shortcut, checkmark, and whether the item is dimmed. Choose **Track > Write Metadata to File…**: it reads the dialog that opens.
- [ ] Close the window with **File > Close Window**, with `⌘ W`, and with the red button, once with music playing: note whether the app quits and whether that's what you want. This comes from Tauri's defaults and is the same as before the menu bar.

### Linux desktop D-Bus client

- [ ] On a Linux desktop, play the visualizer, confirm the screen stays awake, then leave it and confirm normal screen blanking resumes. Try the media keys.
- [ ] Reveal a file from Check, open a set search and a visualizer credit, and confirm the file manager and external apps open while Overtone stays on its own page.

## CDJ USB device library export

Use a spare FAT32 USB stick (or a fresh staging folder copied to the top of a FAT32 stick). Never point a test profile at a live Rekordbox performance stick you rely on.

- [ ] Save a USB profile pointing at the top of the stick (`/Volumes/<USB>`) with **Write CDJ Device Library** turned on (`--device-library` in the CLI), export a vibe branch that includes both lossless and lossy tracks plus tracks with Serato hot cues and loops, and confirm `PIONEER/rekordbox/export.pdb` and `PIONEER/USBANLZ/Pxxx/<8-hex>/ANLZ0000.{DAT,EXT}` appear at the drive root.
- [ ] Plug the stick into a CDJ-3000, CDJ-2000NXS2, CDJ-2000NXS, XDJ-1000MK2, or XDJ-RX (and open it under **Devices** in Rekordbox 6 or 7). Confirm the exported vibes appear in the Playlist menu in the expected hierarchy, tracks load with correct title, artist, genre, key, and BPM, preview and detail waveforms render cleanly in monochrome and RGB modes, beatgrids line up on the first downbeat, and Serato hot cues and loops appear with their labels and colors. On older firmware (CDJ-2000NXS and XDJ-RX), also confirm the browse menu columns (Table 16 plain Short ASCII column names such as GENRE, ARTIST, ALBUM, TRACK, BPM, KEY) display and sort cleanly.
- [ ] Edit one track's title in Overtone, run **Check changes**, and confirm only the changed track copy and `PIONEER/rekordbox/export.pdb` are marked **Update** while unchanged tracks keep their existing ANLZ files. Re-export and confirm the updated title shows on hardware without losing other tracks.
- [ ] Point a profile with **Write CDJ Device Library** at a subfolder on a removable stick (for example `/Volumes/<USB>/Set`) and confirm Overtone refuses with a problem telling you to choose the drive's top folder.
- [ ] Point a profile with **Write CDJ Device Library** at a stick that already has a Rekordbox-created `PIONEER/rekordbox/export.pdb`, run **Check changes**, and confirm Overtone flags `PIONEER/rekordbox/export.pdb` as **Changed on drive** (conflict) and leaves the existing file byte-identical.
- [ ] In **Sync → USB stick → Use profile** at 1280×860 and 840×560, confirm the **Write CDJ Device Library** checkbox, preview row for `PIONEER/rekordbox/export.pdb`, and export confirmation dialog fit cleanly without horizontal clipping.

## Analyzer v9 forensics

Run `ot audit --all` on a scratch library of `local/music` (1,151 tracks) and inspect the tracks whose verdicts changed between analyzer versions 8 and 9.

- [ ] Spot-check the 320 kbps MP3s newly flagged **Suspect** because an AAC frame grid was found inside the decoded MP3 (13 tracks previously Pass and 2 previously Warning on `local/music`, including Culture Shock & Sarah De Warren "All The Things She Said", Deep Notion & T-Lex "On Top", Chris Lorenzo "Pump (1991 Remix)", deadmau5 "Strobe (Layton Giordani Extended Remix)", Odd Mob "Lithium", and MPH "Doubt"). Check where each came from and listen for double-compression artifacts in hats and reverb tails; mark **Verified OK** only if you know the file came straight from a lossless master.
- [ ] Spot-check the 2 320 kbps MP3s newly flagged **Warning** for an inner 18.5 to 18.6 kHz cutoff shelf ("You Don't Know The Reason [LeeDM101]" and "14. Angie (Interlude)") by spectrogram and ear.
- [ ] Confirm that the 4 dark or low-passed 320 kbps MP3s cleared from Warning or Suspect to **Inconclusive** ("07. Adam (Interlude)", "01. April 14th 2020", "05. Berwyn (all that i got is you)", and Fugees "Ready Or Not (Dj Hype Mix)") are genuinely dark masters or vinyl mixes rather than low-bitrate transcodes.
- [ ] Audit a genuine native 96 kHz track (from your own hi-res collection, as `local/music` has no 96 kHz files) alongside a 44.1-to-96 kHz upsampled copy and an MP3-to-96 kHz upsampled copy. Confirm the genuine 96 kHz file passes, both upsampled copies are **Suspect**, and the track inspector's spectrogram header shows the recovered rate (`at 44.1 kHz`) for the upsampled MP3.
