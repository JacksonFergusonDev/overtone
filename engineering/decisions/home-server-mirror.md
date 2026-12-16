# Home server: mirror mode on a Mac

Decided December 16, 2026. This records how a Mac keeps real copies of a home server's tracks, and the rules it follows with your files. The plan is [Home server sync](../plans/home-server-sync.md).

## Why not the phone's way

A phone's tracks are placeholders: a synthetic path (`companion://...`), audio fetched on tap into a cache, evicted when space runs short, and deleted when the server drops the track. A Mac's DJ software (Serato crates, Rekordbox `master.db`, Traktor `collection.nml`) stores file paths, so a mirrored track needs a real path that never changes, and a file that is never evicted or deleted. Reusing `companion_tracks` would also have broken four queries that mean "placeholder" (music-map analysis, catalog import, cache drop, the edit hooks).

## Decision

- **A separate mechanism.** Migration 0021 adds `mirror_hosts` (server, folder, scope) and `mirror_tracks` (which local track is which server track, and a state). A mirrored track is an ordinary track, so the Mac scans, audits, and analyzes it like any other. Server-side analysis is not imported for linked tracks.
- **Original audio only.** A compact AAC copy in a DJ library would pass for lossless and defeat the audit.
- **The files are the Mac's.** `plan_mirror` (pure, table-tested) decides what to do, and `run_mirror` does it. Nothing deletes, overwrites, or moves a file:
  - A download goes to a hidden partial file (`.<audio hash>.part`) in the mirror folder, picks up where it stopped (the server answers `Range`), and is checked against the server's audio hash before it takes its place. A file that does not match is discarded (it is Overtone's own partial file) and fetched again next time.
  - It is placed by a no-clobber rename (`create_new_via_temp`, which on a disk without exclusive renames, such as exFAT, first reserves the name with an empty file), under the server's file name made safe (no separators, no leading dot), or `name (2)` and so on if that name is taken. A file already in the folder is never replaced. The name is fixed after the first write. A file whose name is not that of an audio file is refused.
  - If a pass stops after placing a file and before adding it to the library, the next pass finds the file by its name, size, and audio hash, and links it instead of downloading a second copy. One file that fails does not stop the others.
  - The folder must exist. Overtone does not create it: a missing folder usually means a disk that is not connected, and creating it would fill the Mac's own disk. The folder is checked before the pairing code is used, because the code works once.
  - A track the server drops is flagged `gone`, and its file and track stay. If the server's audio for a track changes, the new audio is downloaded as a new file and linked, the old track is flagged `superseded`, and the old file stays.
  - Unlinking removes the links and the server's pairing. Every file and track stays.
- **Existing files are matched, not duplicated.** A track on the Mac with the same audio hash becomes the link without a download. Two Mac tracks with one hash, or a server track with no hash, are listed for the user instead of being linked.
- **Union at first link.** When a track is linked or downloaded, the server's Vibes for it are added to it here (creating them if needed). Nothing is removed. Alternative: server wins.
- **Mirror only what you choose.** The default is the Vibes you pick, with the size shown first (**Check the server**). Everything is a choice behind a confirmation, because a full mirror of a lossless library can be hundreds of gigabytes. A pass that will not fit downloads nothing, and free space is checked again before each download, leaving 256 MiB spare. Free space is unknown on a disk that macOS hides from Finder, and then neither check runs.
- **Edits go the other way through the existing outbox.** The edit hooks now recognise a mirrored track (the lookup falls back to `mirror_tracks`), so Vibes, overrides, and reviews edited on the Mac reach the server on the next pass, which pushes the outbox before it plans. The card shows how many wait, and lists the ones the server turned down.
- **Deleting a Vibe on the Mac does not delete it on the server.** The Mac holds part of the server's library, so the Vibe may be on tracks the Mac never mirrored. Creating and renaming a Vibe do reach the server. Alternative: send the delete too, as a phone does. A phone shows the whole library, so there the user sees what goes.
- **One role at a time.** While a mirror is set up, **Start host** is off in **Settings > Mobile companion** and says to pair the phone with the home server. A phone paired with both would see every track twice, edits made on the phone against the Mac would not be forwarded to the server, and the Mac sleeps. The app enforces it: pairing with a server stops the Mac's host, and the host refuses to start (also at launch) until the mirror is ended.

## Known gaps

- Edits made on the server (by a phone, say) reach the Mac only when a track is first linked. A mirror does not pull them afterwards yet, so a Vibe a phone adds to a mirrored track later does not appear on the Mac. The ongoing pull needs the same time rules as the host side (the Mac is a client with real edits of its own), and was left for a follow-up.
- Vibes and edits a track already had on the Mac when it was linked are not sent to the server. Only edits made afterwards are.
- Edits made with `overtone-cli` are not sent. The hooks are in the app's commands, as they are for a phone.
- **Stop mirroring** does not revoke the Mac on the server. Run `overtone-server devices revoke "Mac mirror"` there.
- A mirrored file you delete on the Mac is not downloaded again while its track is in the library. Remove the track from the library (or stop mirroring and set it up again) to get it back.
- On an exFAT disk, macOS reports an accented file name in two forms, depending on how it is asked. Adding the mirror folder as a library folder there lists such a track twice. This is how the scanner treats any exFAT folder, and APFS and HFS+ are not affected.
- `Range` resume is tested over localhost and in a container, not over a flaky link.
- The Mac keeps a track's file name from the first download. If the DJ renames or moves a mirrored file, the library makes a new track and flags the old one missing, as for any file (paths are permanent). The link stays with the old track.
- Not checked with Serato, Rekordbox, or Traktor (a manual item).

## Checked

- The engine was run against real exFAT and HFS+ disk images (accented, odd, and duplicate names), and again against a Debian 13 container with the 40 FLAC files, into a folder reached through a symlink: 40 files in 4.7 seconds over localhost, a second pass found all 40 mirrored, and every SHA-256 equalled its source's. With the same 1.1 GB and a 64 MB exFAT disk it downloaded nothing, and with the disk ejected it stopped with an error and created no folder.
- Table-driven tests of the plan (`crates/companion/src/mirror.rs`), and end-to-end tests against an in-process server with temporary folders (`crates/companion/tests/mirror.rs`): download, check, place, link; link an existing file; duplicates and a missing hash; Vibe scope and the Vibe union; a name already taken (the user's file is byte-identical afterwards); the server drops a track; the server replaces audio (both files stay); a full disk (no partial file); a half-finished download resumes; a damaged partial file is refused and the next pass is clean; stopping.
- A real run of the engine (a temporary example program, not kept) on a Mac against the Debian 13 container server with the 40 FLAC files of `local/free-music`: pairing with a code made by `overtone-server pair`, one pass downloaded 40 files (1,085,009,925 bytes) in 5.5 s over localhost, no partial file was left, a second pass found all 40 already mirrored, the Mac library had 40 tracks, and SHA-256 of every mirrored file equalled its source's. Over a real network the time will be very different.
