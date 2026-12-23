# Find files DJ apps may refuse

A file can play in Music or VLC and still be refused when you import it into Serato, Rekordbox, or Traktor. Those players recover from problems that DJ apps' importers don't. Overtone checks every file when it scans and tells you which ones are likely to fail, before you find out mid-import.

The check reads each file's headers and tags, never changes the file, and takes a few seconds for a thousand tracks.

## See what was found

After a scan, `overtone-cli scan` says how many tracks DJ apps may refuse. To list them:

```bash
overtone-cli ls --import-problems
```

`overtone-cli show <track>` lists every finding for one track, with the specifics, such as "the header says 6:12, but the frames stop at 4:48". `ls --import-issue <issue>` lists tracks with one kind of finding, such as `ls --import-issue truncated`.

In the desktop app, choose the **May not import** chip in **All Tracks** to list those tracks. The inspector's **Sound** section lists each finding for the selected track. The **Sync** view warns when tracks in your vibes may not import. Syncing still includes them, so you decide.

## What the findings mean

These are likely to stop an import:

- **Wrong extension:** the file holds a different format from the one its name says, such as AAC saved as `.mp3`.
- **Unreadable structure:** no audio structure Overtone recognizes, often a failed download saved as a web page or a file of zero bytes.
- **Truncated:** the end of the audio is missing, usually from an interrupted download. Download it again.
- **Tag before FLAC stream:** an MP3-style tag was put in front of a FLAC file.
- **Repeated tags** and **Junk before audio:** extra tags or stray bytes at the start of an MP3.
- **Stream changes format:** the sample rate or MPEG version changes partway through, as when files are joined.
- **Damaged ID3 tag** and **Damaged Serato data:** tags, or Serato's cue and beatgrid data (in MP3, FLAC, and M4A files), that don't parse. Serato rewrites its own data when it analyses the file again.

These are unusual but often fine: a wrong or missing length in the header, a checksum left over from volume tools such as MP3Gain (or MP3 frames that fail their own CRC), a bad seek table, an unusual format (such as 32-bit floating-point WAV, or an MP3 with fewer than 10 frames), large artwork, an APE tag, or an unusual ID3 tag. A FLAC with two Vorbis comment blocks, two seek tables, or two STREAMINFO blocks is an unusual tag too, and so is an MP3 whose channels switch between mono and stereo (a stream change).

These are cautions too, and each says exactly what it found:

- **Junk after audio:** bytes after the last MP3 frame that aren't a tag, or a last frame cut short. Overtone can't remove these without changing the audio it fingerprints, so there is no repair.
- **Lyrics3 tag:** an old lyrics tag at the end of an MP3 that many readers don't know.
- **Bad Xing or Info header:** the MP3's length header states the wrong number of bytes, describes a different format from the audio, or appears twice or not in the first frame.
- **Info frame may shift cues:** the MP3's first frame is an Info or Xing frame written by FFmpeg, or with no encoder named. Traktor counts it as audio and Rekordbox skips it, so the same cue point or beatgrid sits about 26 ms apart in the two apps. **This is not an import problem:** every DJ app still opens the file. It matters when you use both Traktor and Rekordbox. Overtone offers no repair, because removing the frame would change the audio; you can re-encode with `ffmpeg -write_xing 0`. This finding is hidden by default, because it is common in MP3s encoded with FFmpeg. To show it in the desktop app, turn it on in **Settings** under **Import check**. In the CLI, `overtone-cli show <track> --all-findings` includes it, and `overtone-cli ls --import-issue ambiguous_first_frame` always lists the affected tracks.
- **Invalid FLAC metadata:** a picture, cue sheet, or Vorbis comment that breaks the FLAC format's own rules, such as a field name with unusual characters or text that isn't UTF-8.

## Repair a file

Some findings can be fixed without touching the audio: a wrong extension, a tag in front of a FLAC stream, junk before an MP3's audio, and an MP3's APE tags and Lyrics3 tags.

```bash
overtone-cli repair
overtone-cli repair --write
```

The first command previews each repair and what it leaves out. Add `--write` to write the copies. Pass track ids or paths to repair only those. In the desktop app, choose **Repair…** in the inspector.

Overtone writes a repaired copy next to the original, such as `Track (repaired).flac`, or `Track.m4a` when only the extension was wrong. It keeps the copy only if its audio is byte for byte the same as the original's. The original isn't touched and stays the track Overtone and your DJ software use until relocation, a later step that moves them to the copy together so cue points stay attached. `overtone-cli convert --pending` lists the waiting copies, and `overtone-cli convert <track> --discard` deletes a copy.

Junk after the audio and truncated files can't be repaired: the missing audio isn't in the file.
