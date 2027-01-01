# Export copies for USB sticks, CDJs, and phones

`overtone-cli export` writes copies of tracks in another format into a folder. Your originals are only read, and an existing file is never replaced: a second export of the same track is named `Track (2).aiff`.

```bash
overtone-cli export --vibe "Dubs/Deep" --to /Volumes/USB/Dubs
```

Name tracks by id or path, or pass `--vibe` to export the tracks directly in a vibe. Tracks in vibes nested below it aren't included, so export those vibes separately. The Mac and Linux apps include the ffmpeg that exporting uses; `overtone-cli` needs ffmpeg 9 or newer on `PATH` (for example `brew install ffmpeg` on macOS, or a newer static build / `OVERTONE_FFMPEG` on Linux if your distro ships an older version). On Linux, AAC exports use ffmpeg's own encoder, because Apple's isn't available there.

## Export for the players you'll play on

Name the players with `--player` and Overtone checks every track against them before it writes anything:

```bash
overtone-cli export --vibe "Dubs/Deep" --player cdj-2000nxs --to /Volumes/USB/Dubs --dry-run
```

`--dry-run` prints the check and writes nothing. Run it again without `--dry-run` to export. For each track:

- **Plays as it is:** the file is copied with its audio untouched. Only the tags change, to your values in Overtone.
- **Converted:** a format, sample rate, bit depth, or bitrate the players don't read becomes AIFF, which every player reads. AIFF keeps 24-bit when the source has it. 88.2 and 96 kHz drop to 44.1 and 48 kHz for players that don't read them. Converting an MP3 or AAC to AIFF loses nothing more.
- **Left out:** missing files, and files too big for a FAT32 stick (4 GB).

Overtone also checks the stick, and refuses to export until you fix a problem:

- Its format. Every player reads FAT32, and most read Mac OS Extended (HFS+). No player manual lists exFAT or NTFS.
- Free space for the whole export.
- The folder is at most 7 folders below the top of the stick, because players don't play files more than 8 levels deep.
- At most 10,000 files in the folder, the most a player shows.

Tracks with errors found by the integrity check are exported with a warning, so listen to them first. File names lose characters FAT32 doesn't allow, such as `:` and `?`.

Repeat `--player` for a booth with different models; tracks then have to play on all of them. The players Overtone knows are:

| `--player` | FLAC and Apple Lossless | 88.2 and 96 kHz | Mac OS Extended sticks |
|---|---|---|---|
| `cdj-3000` | Yes | Yes | Yes |
| `cdj-2000nxs2` | Yes | Yes | Yes |
| `cdj-2000nxs` | No | No | Yes |
| `cdj-2000` | No | No | Yes |
| `cdj-900nxs` | No | No | Yes |
| `xdj-1000mk2` | Yes | No | Yes |
| `xdj-rx` | No | No | No |

These come from each player's manual. MP3 and AAC must be 44.1 or 48 kHz and at most 320 kbps, as every manual lists. The sources are in [Player compatibility](../engineering/decisions/player-compatibility.md).

In the desktop app, use the **USB stick** card in **Sync**.

The players browse a one-off stick written this way by folder. To browse playlists, waveforms, beatgrids, and Serato cues directly on Pioneer and AlphaTheta CDJs, use a saved USB export profile with **Write CDJ Device Library** turned on (see [Update a stick with a saved profile](#update-a-stick-with-a-saved-profile)).

## Formats

Without `--player`, `--format` picks one format for every track:

| `--format` | What you get | Use it for |
|---|---|---|
| `cdj` (default) | AIFF, 16-bit, 44.1 kHz | Any Pioneer CDJ or XDJ, including players without FLAC or hi-res support |
| `aiff` | AIFF at the source's rate, 16 or 24-bit | Newer players |
| `flac` | FLAC, lossless | Players and apps that read FLAC |
| `wav` | WAV | Software that wants plain PCM |
| `aac` | AAC in `.m4a`, 256 kbps, Apple's encoder | Phones and music apps |
| `mp3` | MP3, 320 kbps | Anything else |

`--sample-rate 44100`, `--bit-depth 16`, and `--bitrate 192` override the defaults. Lowering the bit depth adds dither, and changing the sample rate uses a high-quality resampler.

## What the copies carry

- Tags and artwork from the source, with the values you set or accepted in Overtone (see [Your metadata and where it came from](metadata.md)) in place of the file's. M4A copies also get the key, BPM, label, remixer, catalog number, ISRC, and release date that Overtone holds.
- Not Serato, Rekordbox, or Traktor cue points, loops, or beatgrids. Analyze the copies in your DJ software, or use your DJ software's own export for a USB stick that keeps your cues.

Each copy is decoded again before it's saved, to check its format, sample rate, and length, so a failed encode never leaves a broken file in the folder.

## Update a stick with a saved profile

In **Sync → USB stick**, choose **Use profile**. Name the profile, pick an existing folder on your drive, choose the players, and save. You can keep a profile for each stick or booth. Choose a vibe, use **Check changes** to see what will be written, then choose **Export changes**. Change the selection or settings and check again before exporting.

Turn on **Include nested vibes** to include tracks from the whole branch. **One folder** keeps one copy of each selected track. **Vibe folders** creates a folder for the selected vibe and its included descendants, with a copy in each folder where you assigned the track. Turn on **Write M3U8 playlist** to get a UTF-8 playlist beside the exported folders and files. It uses relative paths so it still works when the drive mounts somewhere else. Open it in software that reads M3U8.

Turn on **Write CDJ Device Library** to build a Pioneer and AlphaTheta Rekordbox Device Library on the stick (`PIONEER/rekordbox/export.pdb` plus per-track `PIONEER/USBANLZ/` `.DAT` and `.EXT` analysis files). CDJ-2000NXS, CDJ-2000NXS2, CDJ-3000, XDJ-1000MK2, and XDJ-RX players then show your exported vibes as playlists, along with track metadata, monochrome and color waveforms, beatgrids from Overtone's cached analysis or track BPM, and hot cues and loops read from Serato tags on the source files. When targeting a removable USB drive with **Write CDJ Device Library** on, pick the top folder of the drive (for example `/Volumes/USB`) so `PIONEER/` sits where CDJs look for it. If an existing `PIONEER/rekordbox/export.pdb` was written by Rekordbox or modified outside Overtone, Overtone reports a conflict and leaves it untouched.

From the CLI, save the profile once and reuse it:

```bash
overtone-cli usb profile save "Club stick" --to /Volumes/USB \
  --player cdj-2000nxs --recursive --layout vibe-folders --playlist --device-library
overtone-cli usb preview "Club stick" --vibe "Dubs"
overtone-cli usb export "Club stick" --vibe "Dubs"
```

You can also pass track IDs or paths to `usb preview` and `usb export`. Use `usb profile list` to see your saved profiles and `usb profile remove "Club stick"` to delete a profile. Saving the same name updates its settings. The app and CLI share profiles when they use the same library.

The preview lists additions, updates, unchanged copies, missing sources, and files changed on the drive. The time estimate covers the pending writes. The space estimate shows the most additional space the export needs at once, including each new version before it replaces the previous one. Overtone reads the destination back after each write and records its checksum in the hidden `.overtone-usb.json` manifest. Leave that file on the drive so Overtone can identify its copies on future runs.

If a managed copy is missing from the drive, the next export can restore it. Overtone leaves externally edited copies, unrelated files, and copies from earlier selections in place. A layout or output format change can add a copy in a new location. If a write is interrupted, reconnect the drive, use the same profile and selection, and check again. The next run skips the copies that finished and retries the rest.
