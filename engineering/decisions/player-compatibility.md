# Player compatibility for USB exports

Decided November 28, 2026. Implemented in `crates/core/src/players.rs` (profiles and the check) and `crates/core/src/export.rs` (`export_for_players`).

## Decision

- A player export takes the players you'll play on and checks every track before it writes anything. A track the players read as it is gets copied with its audio stream untouched (ffmpeg `-c:a copy`, new tags only). A track they don't read is converted to AIFF. A track that can't go on the drive at all, because it's missing or too big for FAT32, is left out with a reason.
- With several players, a track must play on all of them, so the check uses what they all read.
- Conversions always produce AIFF. Every profiled player reads it, ID3 tags carry BPM and key, and lossy sources lose nothing more. Bit depth stays 24 when a lossless source is deeper than 16, otherwise 16. The sample rate stays the same when the players read it. Otherwise it drops to the highest rate they read in the same family (multiples of 44.1 or 48 kHz) that isn't above the source, and falls back to 44.1 kHz.
- The check also reads the drive the folder is on (via `sysinfo`'s disk list): its format, free space, how deep the folder is, and how many files it already holds. Problems with the drive refuse the export. Damaged tracks (integrity errors) still export, with a warning.
- A folder on the Mac's own disk (not under `/Volumes`) gets a note instead of drive checks, so you can stage an export and copy it to a stick later.
- File names are cleaned for FAT: `" * / : < > ? \ |` and control characters become `_`, trailing dots and spaces go, and names are cut to 200 characters.
- Plain files only. A stick written this way is browsed by folder on the players. Writing Rekordbox's `export.pdb` or Device Library Plus (possible with `rbox`, see [DJ software sync](dj-software-sync.md)) is a later phase.

## Profiles

Every value comes from the player's operating instructions on ManualsLib. Pioneer's own support site (`support.alphatheta.com`) refuses automated fetches. Where a table was ambiguous, the profile takes the narrower reading.

| Player | FLAC and ALAC | 88.2 and 96 kHz | USB formats | Manual page |
|---|---|---|---|---|
| CDJ-3000 | Yes | Yes | FAT16, FAT32, HFS+ | [p. 13](https://www.manualslib.com/manual/1909473/Pioneer-Dj-Cdj-3000.html?page=13) |
| CDJ-2000NXS2 | Yes, from USB and SD only | Yes, from USB and SD only | FAT16, FAT32, HFS+ | [p. 7](https://www.manualslib.com/manual/1196325/Pioneer-Cdj-2000nxs2.html?page=7) |
| CDJ-2000NXS | No | No | FAT16, FAT32, HFS+ | [p. 7](https://www.manualslib.com/manual/712075/Pioneer-Cdj-2000nxs.html?page=7) |
| CDJ-2000 | No | No | FAT, FAT32, HFS+ | [p. 7](https://www.manualslib.com/manual/711831/Pioneer-Cdj-2000.html?page=7) |
| CDJ-900NXS | No | No | FAT16, FAT32, HFS+ | [p. 6](https://www.manualslib.com/manual/906825/Pioneer-Cdj-900nxs.html?page=6) |
| XDJ-1000MK2 | Yes | No | FAT16, FAT32, HFS+ | [p. 6](https://www.manualslib.com/manual/1203907/Pioneer-Xdj-1000mk2.html?page=6) |
| XDJ-RX | No | No | FAT16, FAT32 | [p. 4](https://www.manualslib.com/manual/966425/Pioneer-Xdj-Rx.html?page=4) |

What every manual agrees on, and the check uses for all players:

- WAV and AIFF (and FLAC and ALAC where supported) at 16 or 24-bit. None of them lists 32-bit.
- MP3 and AAC at 44.1 or 48 kHz, MP3 at 32 to 320 kbps, and AAC LC at 16 to 320 kbps. Some manuals also list MPEG-2 Layer 3 and AAC at 16 to 32 kHz. The CDJ-3000 table doesn't clearly list them, so the check converts those rates.
- Folders at most 8 layers deep, with the top of the drive counted as the first, so the export folder may sit at most 7 folders down. At most 10,000 files are shown in one folder.
- No manual lists exFAT or NTFS. Some third-party guides say the CDJ-3000 reads exFAT after a firmware update. Until that's confirmed on hardware, exFAT is refused.

## Measured on real files

A scratch library of 10 cloned tracks from `local/music` (MP3, AAC, WAV, AIFF, FLAC):

- For a CDJ-3000, 8 tracks copy and 2 convert. The 2 are AAC at 349 and 367 kbps (ffprobe agrees), above the manuals' 320 kbps ceiling.
- For a CDJ-2000NXS plus XDJ-RX booth, 6 tracks copy and 4 convert to AIFF (2 FLAC, 2 AAC).
- A copied WAV has the same audio payload hash (`blake3-payload-v1`) as its source, and Overtone's title in its tags (test `player_export_copies_what_plays_and_converts_the_rest`).

## Open questions

- Whether AAC above 320 kbps actually fails on the players, or the manuals are only conservative. Checked by ear in the [manual verification checklist](../manual-verification.md#usb-export-for-players).
- exFAT on the CDJ-3000 and the CDJ-3000X, and profiles for newer players (CDJ-3000X, XDJ-AZ, OPUS-QUAD) and other brands (Denon, Rane).
