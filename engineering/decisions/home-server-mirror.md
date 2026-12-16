# Home server: mirror mode on a Mac

Decided December 16, 2026. This records how a Mac keeps real copies of a home server's tracks, and the rules it follows with your files. The plan is [Home server sync](../plans/home-server-sync.md).

## Why not the phone's way

A phone's tracks are placeholders: a synthetic path (`companion://...`), audio fetched on tap into a cache, evicted when space runs short, and deleted when the server drops the track. A Mac's DJ software (Serato crates, Rekordbox `master.db`, Traktor `collection.nml`) stores file paths, so a mirrored track needs a real path that never changes, and a file that is never evicted or deleted. Reusing `companion_tracks` would also have broken four queries that mean "placeholder" (music-map analysis, catalog import, cache drop, the edit hooks).

## Decision

- **A separate mechanism.** Migration 0021 adds `mirror_hosts` (server, folder, scope) and `mirror_tracks` (which local track is which server track, and a state). A mirrored track is an ordinary track, so the Mac scans, audits, and analyzes it like any other. Server-side analysis is not imported for linked tracks.
- **Original audio only.** A compact AAC copy in a DJ library would pass for lossless and defeat the audit.
- **The files are the Mac's.** `plan_mirror` (pure, table-tested) decides what to do, and `run_mirror` does it. Nothing deletes, overwrites, or moves a file:
  - A download goes to a hidden partial file (`.<audio hash>.part`) in the mirror folder, picks up where it stopped (the server answers `Range`), and is checked against the server's audio hash before it takes its place. A file that does not match is discarded (it is Overtone's own partial file) and fetched again next time.
  - It is placed by a no-clobber rename (`create_new_via_temp`), under the server's file name made safe (no separators, no leading dot), or `name (2)` and so on if that name is taken. A file already in the folder is never replaced. The name is fixed after the first write.
  - A track the server drops is flagged `gone`, and its file and track stay. If the server's audio for a track changes, the new audio is downloaded as a new file and linked, the old track is flagged `superseded`, and the old file stays.
  - Unlinking removes the links and the server's pairing. Every file and track stays.
- **Existing files are matched, not duplicated.** A track on the Mac with the same audio hash becomes the link without a download. Two Mac tracks with one hash, or a server track with no hash, are listed for the user instead of being linked.
- **Union at first link.** When a track is linked or downloaded, the server's Vibes for it are added to it here (creating them if needed). Nothing is removed. Alternative: server wins.
- **Mirror only what you choose.** The default is the Vibes you pick, with the size shown first (**Check the server**). Everything is a choice behind a confirmation, because a full mirror of a lossless library can be hundreds of gigabytes. A pass refuses to start when the files will not fit, and checks free space before each download, leaving 256 MiB spare.
- **Edits go the other way through the existing outbox.** The edit hooks now recognise a mirrored track (the lookup falls back to `mirror_tracks`), so Vibes, overrides, and reviews edited on the Mac reach the server on the next pass, which pushes the outbox before it plans.
- **One role at a time.** While a mirror is set up, **Start host** is off in **Settings > Mobile companion** and says to pair the phone with the home server. A phone paired with both would see every track twice, edits made on the phone against the Mac would not be forwarded to the server, and the Mac sleeps. This is a rule in the screen, not in the code.

## Known gaps

- Edits made on the server (by a phone, say) reach the Mac only when a track is first linked. A mirror does not pull them afterwards yet, so a Vibe a phone adds to a mirrored track later does not appear on the Mac. The ongoing pull needs the same time rules as the host side (the Mac is a client with real edits of its own), and was left for a follow-up.
- `Range` resume is tested over localhost and in a container, not over a flaky link.
- The Mac keeps a track's file name from the first download. If the DJ renames or moves a mirrored file, the library makes a new track and flags the old one missing, as for any file (paths are permanent). The link stays with the old track.
- Not checked with Serato, Rekordbox, or Traktor (a manual item).

## Checked

- Table-driven tests of the plan (`crates/companion/src/mirror.rs`), and end-to-end tests against an in-process server with temporary folders (`crates/companion/tests/mirror.rs`): download, check, place, link; link an existing file; duplicates and a missing hash; Vibe scope and the Vibe union; a name already taken (the user's file is byte-identical afterwards); the server drops a track; the server replaces audio (both files stay); a full disk (no partial file); a half-finished download resumes; a damaged partial file is refused and the next pass is clean; stopping.
- A real run of the engine (a temporary example program, not kept) on a Mac against the Debian 13 container server with the 40 FLAC files of `local/free-music`: pairing with a code made by `overtone-server pair`, one pass downloaded 40 files (1,085,009,925 bytes) in 5.5 s over localhost, no partial file was left, a second pass found all 40 already mirrored, the Mac library had 40 tracks, and SHA-256 of every mirrored file equalled its source's. Over a real network the time will be very different.
