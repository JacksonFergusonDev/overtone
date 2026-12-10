# Relocating a converted track in Rekordbox's master.db

Research for Phase 6 step 8b ([plan](../../plans/metadata-and-conversion.md#step-8b-relocation-in-dj-apps)), December 10, 2026. No code changed. The implementation waits for the maintainer's manual verification pass.

When Overtone converts `Track.wav` or `Track.aiff` to a verified `Track.flac` beside it ([lossless conversion](../../decisions/lossless-conversion.md)), Rekordbox still points at the original. Relocation updates the existing `djmdContent` row in place, so the row keeps its `ID` and `UUID` and everything keyed to them (cues, beatgrid and ANLZ analysis, playlists, My Tags, history) stays linked.

## The answer

For each live `djmdContent` row whose `FolderPath` is the original file, change these columns and nothing else, in one transaction on Overtone's working copy:

| Column | New value | Basis |
|---|---|---|
| `djmdContent.FolderPath` | The stored string with its final extension replaced by `.flac` (Overtone names the FLAC `source.with_extension("flac")` in `crates/core/src/convert.rs`). Keep the stored prefix byte for byte rather than rebuilding it from the file system, so Rekordbox's Unicode form and case survive. | Copy, source |
| `djmdContent.FileNameL` | The last component of the new `FolderPath`. | Copy, source |
| `djmdContent.FileType` | `5` (FLAC), from `11` (WAV) or `12` (AIFF). | Copy (11 only), source (5, 12) |
| `djmdContent.FileSize` | The FLAC's size in bytes. | Copy, source |
| `djmdContent.BitRate` | `0`, Rekordbox's value for FLAC. | Source and rekordbox-edit research |
| `djmdContent.OrgFolderPath` | The new `FolderPath`, only if it equals the old `FolderPath`; otherwise unchanged. | Source (empty on every row of the copy) |
| `djmdContent.updated_at` | Now, as `YYYY-MM-DD HH:MM:SS.mmm +00:00` in UTC (`rekordbox_timestamp` in `master_db/apply.rs`). | Copy, source |
| `djmdContent.rb_local_usn` | The value returned by incrementing `localUpdateCount` by 1, one per changed row. | Copy, source |
| `agentRegistry.int_1` where `registry_id = 'localUpdateCount'` | Plus the number of changed rows. | Copy, source |

`BitDepth`, `SampleRate`, and `Length` stay as they are. Step 8a only accepts a FLAC whose samples, rate, depth, and length match the source bit for bit, so relocation reads them from the FLAC's STREAMINFO and refuses the track if any of them would change, instead of writing them.

These must not change, and verification checks that they don't:

- On the target row: `ID`, `UUID`, `MasterDBID`, `MasterSongID`, `rb_file_id`, `ContentLink`, `AnalysisDataPath`, `Analysed` (including the Analysis Lock bit `0x80`), `AnalysisUpdated`, `TrackInfoUpdated`, `CueUpdated`, `Length`, `BPM`, `KeyID`, every metadata column, `FileNameS`, `rb_LocalFolderPath`, `ImagePath`, `DeviceID`, `ServiceID`, `DateCreated`, `StockDate`, `created_at`, `usn`, `rb_data_status`, `rb_local_data_status`, `rb_local_deleted`, and `rb_local_synced`.
- Every other row of `djmdContent`.
- Every row of every other table, in particular the ones keyed by `ContentID` or `ContentUUID`: `djmdCue` (`InMsec`, `InFrame`, `CueMicrosec`, `ContentUUID`), `contentCue`, `contentFile`, `contentActiveCensor`, `djmdActiveCensor`, `djmdMixerParam`, `djmdSongPlaylist`, `djmdSongMyTag`, `djmdSongHotCueBanklist`, `djmdSongHistory`, `djmdSongRelatedTracks`, `djmdSongSampler`, and `djmdSongTagList`. `masterPlaylists6.xml` is untouched.
- The ANLZ files under `share/PIONEER/USBANLZ`, in the first version (see question 2).

**Question 2 in one line:** Rekordbox does not need the ANLZ `PPTH` path rewritten to find or play the track, and rewriting it would break the MD5 and size that `contentFile` records for each ANLZ file, which rekordbox-edit leaves stale. Overtone's first version leaves the ANLZ files alone. Rewriting `PPTH` is a later, optional step that needs wave 4's ANLZ writer and `contentFile` bookkeeping.

## Sources and evidence

Claims are marked by where they come from:

- **Copy:** confirmed on a `cp -c` copy of the `local/rekordbox/` library (Rekordbox 7.0.8, opened only in a scratch folder with a throwaway Rust reader over Overtone's bundled SQLCipher; ANLZ files read only, in place). The copy was deleted afterwards.
- **Source:** read in the code of [rekordbox-edit](https://github.com/jviall/rekordbox-edit) at commit `6aaf01400ae62dbf1d0f2a335154c3edaae0eaa0` (0.13.3, MIT, written against pyrekordbox 0.4.4), [pyrekordbox](https://github.com/dylanljones/pyrekordbox) at commit `50b4604d98dfd52740aa9e76d80c3a32dfa451ba` (MIT; its `db6` package is now `masterdb`), or `rbox-masterdb` 0.3.1 (GPL-3.0-only, already the source of Overtone's My Tag bookkeeping). Paths below are relative to each repository.
- **rbe research:** rekordbox-edit's own in-app experiments under `research/`, run on the author's Rekordbox 6 library on Windows. Not reproduced here.

### The local library

The copy holds 96 tracks: 34 MP3 (`FileType` 1), 32 AAC (`FileType` 4), and 30 WAV (`FileType` 11). It has no FLAC or AIFF rows, and neither does `master.backup3.db` (2 MP3, 30 WAV), so the FLAC and AIFF codes and FLAC's `BitRate` rest on source. The 30 WAV rows are short samples (0 to 13 seconds), all 44.1 kHz: 29 at 24-bit with `BitRate` 2116 and one at 16-bit with `BitRate` 1411, which is bit depth times rate times two channels, in kbit/s, rounded down. None of the WAV rows has cues, playlist entries, or My Tags, so links were confirmed structurally (by `ContentID`) on other rows.

Every row has `FolderPath` as an absolute POSIX path starting `/Users/` (96 of 96), `FileNameL` equal to its last component (96 of 96), and `FileNameS`, `OrgFolderPath`, and `rb_LocalFolderPath` empty (96 of 96). `ServiceID` is 0, `rb_local_deleted` 0, `usn` NULL, and `rb_file_id` a distinct number on every row. `AnalysisDataPath` is `/PIONEER/USBANLZ/<3 hex>/<rest of UUID>/ANLZ0000.DAT`, built from the row's `UUID`, and `Analysed` is 105 on all rows (none locked). `localUpdateCount` is 2218, equal to the highest `rb_local_usn` in `djmdContent`. Column types: `FileSize`, `Length`, `BitRate`, `FileType`, and `rb_local_usn` are integers; `ID` and `updated_at` are text.

## 1. Columns and tables that change

**What rekordbox-edit writes.** `convert` (`rekordbox_edit/api/_convert.py`) does this per file, each in its own transaction (lines 494 to 497):

1. Encodes to a temporary sibling named `.rbe-convert-<pid>-<name>` (lines 337 to 343), probes the result with ffprobe (lines 168 to 179), and moves it into place with `os.replace` (line 677).
2. `_apply_converted_record` (lines 182 to 202) sets `FileNameL`, then `FolderPath` (directory joined with the new name, backslashes replaced by `/`), then `OrgFolderPath` only when it equalled the old `FolderPath`.
3. `_sync_audio_columns` (`rekordbox_edit/api/_utils.py` lines 59 to 77) sets `FileType`, `SampleRate` (if probed), `BitDepth` (16 for MP3, else the probed depth), `BitRate` (0 for FLAC, else the probed rate), and `FileSize`.
4. `stamp_usns` (`_utils.py` lines 156 to 185) reserves one USN per row with `UPDATE agentRegistry SET int_1 = int_1 + :count WHERE registry_id = 'localUpdateCount' RETURNING int_1` (lines 128 to 131) and writes it to `rb_local_usn`.
5. `db.session.commit()` (line 686). pyrekordbox's ORM sets `updated_at` on any update (`pyrekordbox/masterdb/models.py` lines 306 to 308, formatted as UTC `+00:00` by lines 120 to 126 and 152 to 168).
6. After the commit, best effort, `_update_anlz_paths` rewrites `PPTH` (lines 706 to 712, see question 2), then the original is deleted if the user asked for that (lines 714 to 720).

It never touches `Length`, `Analysed`, `AnalysisUpdated`, `AnalysisDataPath`, cues, or `contentFile`. rbe research (`research/convert-reanalysis-impact/convert-anlz-cue-impact-verification.md`, Finding 1) diffed the row, every cue row, and a hash of every ANLZ tag around five real conversions: only the content row changed. An older version also left `FileSize` stale and wrote mixed separators (Findings 2 and 3); the current code fixes both.

The manual `edit --FolderPath` path (`rekordbox_edit/api/_field_handlers.py` lines 276 to 357) is the closest thing to a pure relocation: it refuses a new path that doesn't exist, skips probing when the size is unchanged, refuses a file whose probed duration differs from `Length` by more than 1 second when the track has cues or analysis, and also writes `Length`.

**What pyrekordbox writes.** `update_content_path` (`pyrekordbox/masterdb/database.py` lines 2118 to 2225) asserts the new path exists, rewrites `PPTH` in every ANLZ file, sets `FolderPath`, sets `OrgFolderPath` if it matched the old path, sets `FileNameL`, saves the ANLZ files, and commits. It changes no audio columns.

**What Overtone does differently.**

- It changes fewer audio columns. rekordbox-edit resamples to 16-bit 44.1 kHz by default (`_convert.py` lines 47 and 48) and so has to rewrite `BitDepth` and `SampleRate`. Overtone's FLAC is sample-identical, so those must already match and are checked, not written.
- It derives the new `FolderPath` by editing the stored string rather than from the file system. rekordbox-edit and pyrekordbox rebuild it from a path, which on macOS can change the Unicode form (see question 6).
- It writes `BitRate = 0` on rekordbox-edit's evidence: Rekordbox left `BitRate` at 0 through import and analysis of a FLAC (`research/import-track-row-shape/import-track-row-shape.md` lines 111 to 113), and its census found `BitRate = 0` a reliable proxy for FLAC. Not confirmable on the copy, so it is a manual check.
- `FileType` codes: `5` FLAC, `11` WAV, `12` AIFF (`pyrekordbox/masterdb/models.py` lines 177 to 192; `rekordbox_edit/utils.py` lines 66 to 124). WAV is 11 on 30 of 30 rows of the copy.

## 2. ANLZ files and the PPTH tag

**The format.** An ANLZ file is a `PMAI` header (type, header length, file length) followed by tags, each with a 4-byte type, header length, and tag length (`rekordbox_edit/api/_anlz.py` lines 15 to 24). `PPTH` has a 16-byte header, a 4-byte big-endian byte count, then the path in UTF-16BE with a 2-byte NUL that the count includes (`pyrekordbox/anlz/structs.py` lines 127 to 134; `pyrekordbox/anlz/tags.py` lines 348 to 367).

**What the copy shows.** All 288 `.DAT`, `.EXT`, and `.2EX` files parse with that layout; every `PPTH` has a 16-byte header and a NUL-terminated path filling the tag exactly. The 61 `.3EX` files are not ANLZ at all: they are MessagePack whose first key is `embedding`. The path a `PPTH` holds varies:

| Tracks | `.DAT` | `.EXT` | `.2EX` |
|---|---|---|---|
| 30 WAV, 17 MP3, 17 AAC | `?/<FileNameL>` | `?/<FileNameL>` | `?/<FileNameL>` |
| 17 MP3, 15 AAC | empty | empty | `/Contents/<artist>/<album>/<FileNameL>` |

The second group's `.2EX` holds a USB export path (`/Contents/...`, depth 5) that shares only the file name with the row's 10-component `FolderPath`, and its `.DAT` and `.EXT` hold an empty path. Rekordbox 7.0.8 wrote and kept these files that way, so it evidently doesn't keep `PPTH` in step with `FolderPath`. Non-ASCII paths appear in 14 `PPTH` tags, all NFC.

**Rekordbox doesn't need it.** rbe research converted a WAV to AIFF without rewriting `PPTH` and opened it in Rekordbox 6: it played, with all six cues, a normal waveform, and no re-analysis prompt (`convert-anlz-cue-impact-verification.md`, Finding 5). Rekordbox finds the audio through `FolderPath` and the analysis through `AnalysisDataPath`. Re-analysis writes a correct `PPTH` itself (Finding 7).

**What rekordbox-edit does anyway.** After committing the row, `_update_anlz_paths` (`_utils.py` lines 80 to 120) rewrites `PPTH` in each of the track's `.DAT`, `.EXT`, and `.2EX` to `?/<new name>`, by splicing the new tag into the file's bytes and fixing the header's file length (`_anlz.py` lines 62 to 86). Splicing keeps tags its parser doesn't know, notably `PVB2`, which pyrekordbox's `AnlzFile.save()` drops. It writes each file in place with `open(path, "wb")` (no temporary file), warns and moves on if a file is malformed, and never runs if `AnalysisDataPath` is empty. pyrekordbox instead preserves each file's form: `?/<name>` if the old value started with `?/`, otherwise the full new path (`database.py` lines 2189 to 2197).

**Why rewriting it is a liability.** `contentFile` has one row per `.DAT`, `.EXT`, `.2EX`, and `.3EX` file (345 rows for 95 tracks on the copy; one track has none). Its `ID` is `<content UUID>_<URL-encoded Path>`, `Path` is the share-relative path, `rb_local_path` the absolute one, and `Hash` and `Size` are the file's MD5 in lowercase hex and its byte count: all 345 match the files on disk. Each row has its own `rb_local_usn`. These look like Cloud Library Sync bookkeeping (`rb_insync_hash`, `rb_file_hash_dirty`, `rb_file_size_dirty`). Rewriting `PPTH` changes the file's MD5 and, when the name's length changes (`.wav` to `.flac` adds two UTF-16 bytes), its size. rekordbox-edit leaves `contentFile` alone (no reference to it in `rekordbox_edit/`), so after its convert those rows disagree with the files. What Rekordbox or its cloud sync does with that is unknown.

**Decision for Overtone.** Phase A, the first implementation: leave every ANLZ file untouched. `PPTH` keeps naming `Track.wav`, which Rekordbox tolerates, and `contentFile` stays consistent with the files. Phase B, only if manual verification shows a stale `PPTH` matters (for example to USB export or cloud sync): rewrite `PPTH` after wave 4 brings the ANLZ writer from rbxport. Proposed order for Phase B:

1. Find the files from `AnalysisDataPath`'s stem (`ANLZ0000` or `ANLZ0001`), not by listing the folder: pyrekordbox's `get_anlz_paths` (`pyrekordbox/anlz/__init__.py` lines 12 and 45 to 69) takes whatever `ANLZnnnn` file the listing returns last, and rbe research found re-analysis leaves the previous generation orphaned beside the new one.
2. Rewrite only a `PPTH` whose file name equals the old `FileNameL`, keeping its form (`?/` or full path). Leave empty and `/Contents/...` paths alone.
3. Write each new ANLZ file to a temporary sibling by splicing (never a parse and rebuild, which drops `PVB2`), and compute its MD5 and size.
4. In the same database transaction as the row change, update the matching `contentFile` rows: `Hash`, `Size`, `updated_at`, and a fresh `rb_local_usn` each.
5. Back up the ANLZ files with the database, swap the database in, then rename the new ANLZ files over the old ones. The database swap stays the commit point; if an ANLZ rename fails afterwards, restore that file from the backup and report it. A `PPTH` left stale is harmless; a `contentFile` row that names a different file is the state to avoid.

## 3. USN, `updated_at`, and the update counter

- Stamp each changed `djmdContent` row with `rb_local_usn` from `UPDATE agentRegistry SET int_1 = int_1 + 1 WHERE registry_id = 'localUpdateCount' RETURNING int_1`, and set `updated_at` to now. This matches `rbox-masterdb` 0.3.1 `DjmdContent::update` (`src/models/djmd_content.rs` lines 443 to 451 and 534 to 541, where the first copy carries the note "Todo: count changes", so rbox isn't sure of Rekordbox's count either), rekordbox-edit's `stamp_usns`, and the `increment_usn` helper Overtone already has in `master_db/apply.rs`.
- One USN per row, not per column. pyrekordbox's `db.commit()` counts every attribute assignment (`models.py` lines 246 to 249, `registry.py` lines 47 to 62 and 313 to 349), which would spend about eight values on one relocation. rekordbox-edit measured that pyrekordbox's read-then-write increment loses updates under a concurrent writer, and that any unique, increasing stamp works for a consumer that asks for rows above a value (`research/database-concurrency/usn-maintenance.md`). Overtone writes with Rekordbox closed and on a copy, so the race doesn't apply.
- Leave `usn` (the cloud's sequence number), `rb_local_synced`, `rb_data_status`, and `rb_local_data_status` alone, as rekordbox-edit and rbox do. `usn` is NULL on every row of the copy and `cloudAgentRegistry` is empty, so this library has never used Cloud Library Sync.
- Leave `agentRegistry.updated_at` alone: on the copy it still equals `created_at` although the counter is 2218.
- Leave `AnalysisUpdated`, `TrackInfoUpdated`, and `CueUpdated` alone. Rekordbox bumps them on re-analysis (rbe Finding 7), and nothing suggests a path change should.

Whether this is enough for Cloud Library Sync not to revert the change is unknown. What Rekordbox's own **Relocate** command writes is the ground truth and is on the manual checklist below. Until it is checked, relocation refuses a library that shows signs of cloud sync (any `djmdContent.usn` not NULL, any `rb_local_synced = 1`, or rows in `cloudAgentRegistry`) and says why.

## 4. Cue positions

Cues survive by construction. `djmdCue` rows are keyed by `ContentID` and `ContentUUID`, which relocation keeps. Positions are times, not samples or bytes: on the copy, all 82 cue rows (39 on MP3, 43 on AAC) have `InFrame = floor(InMsec × 150 / 1000)`, `CueMicrosec` 0, and the MPEG seek columns (`InMpegFrame`, `InMpegAbs`, `InPointSeekInfo`) zero or empty, and `contentCue` mirrors them as JSON with no path. The beatgrid (`PQTZ`) is in milliseconds and the waveforms on a 1/150 s grid (rbe research, `convert-anlz-cue-impact.md` Finding 2).

A WAV or AIFF to FLAC conversion in step 8a keeps every sample, the rate, and the length, so every millisecond still points at the same audio. rbe research converted a 16-bit 44.1 kHz WAV to FLAC, re-analyzed it, and got the beatgrid back byte for byte with all six cues on the grid (`convert-anlz-cue-impact-experiment2.md`, Finding 8).

Encoder delay doesn't apply. FLAC has none, and neither do WAV or AIFF (PCM). The shift rekordbox-edit worried about is MP3's LAME delay and padding, and only for lossy targets. AIFF-C variants Overtone accepts (`NONE`, `sowt`, `twos`) are PCM too.

One structure does change meaning: `PVB2`. Rekordbox writes this seek index into `.EXT` when it analyses a FLAC (1,187 of 1,188 analysed FLACs in rbe's library, and never for WAV, AIFF, MP3, or AAC; `convert-anlz-cue-impact-experiment2.md` Finding 1). A track relocated from WAV keeps its WAV analysis, so its FLAC has no `PVB2`. Whether Rekordbox then seeks a FLAC accurately (hot cue jumps, loops, needle search) wasn't tested by rekordbox-edit, which only opened a converted AIFF. That is the most important manual check. Re-analysis would add `PVB2` but can overwrite a hand-edited beatgrid unless Analysis Lock (bit `0x80` of `Analysed`) is on (rbe verification Findings 8 and 9), so Overtone never resets `Analysed` and never asks Rekordbox to re-analyse.

## 5. Fitting the existing writer

Relocation reuses the copy, edit, verify, swap flow in `crates/core/src/rekordbox_db.rs` unchanged: refuse protected roots, Rekordbox or `rekordboxAgent` running, or a rollback journal; copy `master.db` and `-wal` and fingerprint the live files; plan on the copy and stop if there is nothing to do; back up `master.db`, `-wal`, `-shm`, and `masterPlaylists6.xml`; apply and verify; checkpoint to one file; reopen and re-plan, which must come back empty; check the process and fingerprint again; then park the WAL, delete `-shm`, and swap. The work is to lift that flow out of `write_tags` so My Tags and relocation share it, and to add a relocation plan, apply, and verify beside the My Tag ones in `crates/sync-rekordbox/src/master_db/`.

**Plan**, on the copy, per conversion waiting for relocation:

- The FLAC is the `output_path` of a `conversions` row with status `pending_relocation`, exists, and its size and modification time are recorded for the swap-time check. The original still exists.
- The live rows (`rb_local_deleted = 0`) whose NFC `FolderPath` equals the original's NFC path. None is skipped and reported, not an error. Rows marked deleted are left alone.
- Each target row has `FileType` 11 for `.wav` or 12 for `.aif`/`.aiff`, `ServiceID` 0, and empty `rb_LocalFolderPath` (never seen filled; refuse until it is understood).
- No live row already has the new `FolderPath` (NFC). If one does, the DJ imported the FLAC into Rekordbox separately: skip and report, since merging two rows would lose one row's cues.
- `SampleRate`, `BitDepth`, and `Length` agree with the FLAC's STREAMINFO (`Length` is whole seconds; rbe research found it rounded down).

**Apply**: one `UPDATE` per target row setting exactly the columns in the table at the top, each stamped as in question 3.

**Verify**, in addition to the existing `integrity_check` and `foreign_key_check`:

- Before writing anything, re-verify the FLAC: it still decodes, its STREAMINFO MD5 matches the decoded audio, and its frame count equals the `frames` recorded in `conversions`. Step 8a verified it against the original, but it may have sat on disk since.
- Snapshot each target row as a full row of `Value`s before applying. Afterwards each target row differs only in the planned columns, and holds exactly the planned values.
- Every other `djmdContent` row and every row of every other table except `agentRegistry` is unchanged, compared as full rows (the `OutsideRows` pattern, widened to all tables). `agentRegistry` is checked only through its `localUpdateCount` row, keeping the rule that Overtone never reads the rows holding account credentials.
- `localUpdateCount` rose by exactly the number of changed rows, the new `rb_local_usn` values are distinct and in `(before, after]`, and none exceeds the counter.
- Each target row's `FolderPath` names a file that exists and is the planned FLAC.
- The ANLZ files and their `contentFile` rows are unchanged (Phase A).
- Right before the swap, besides the database fingerprint, the FLAC's size and modification time are unchanged.

After the swap, mark the conversion relocated for Rekordbox. `conversions.status` today has one value for all apps, so step 8b needs a per-app record before Serato or Traktor relocation can be tracked separately. The original is archived only when every app is relocated and the DJ confirms; nothing is deleted automatically.

## 6. Corner cases

| Case | rekordbox-edit | Overtone |
|---|---|---|
| Rekordbox running | Refuses (`_utils.py` lines 28 to 45, via pyrekordbox's process check) and holds a file lock against other rekordbox-edit runs. | Already refuses Rekordbox and `rekordboxAgent`, and runs one background job at a time. |
| Source missing | Skips as `file_not_found` at encode time (`_convert.py` lines 282 to 290) and when re-checking an approved plan (lines 456 to 461). | Requires the original and the FLAC to exist; skips and reports otherwise. |
| Output already exists | Skips as `output_file_exists` unless `--overwrite` (lines 421 to 426, 462 to 467). | The FLAC exists by design; it must be the one in `conversions`. |
| File doesn't match its `FileType` | Probes and skips as `codec_mismatch` (lines 293 to 304). | Requires `FileType` 11 or 12 to match the original's extension. |
| Already FLAC, or unsupported type | Skips (lines 409 to 420); converts only FLAC, ALAC, WAV, and AIFF. | Only WAV and AIFF reach relocation. |
| Row deleted or changed between plan and apply | Re-checks paths and reports `db_or_fs_changed` or a missing row (lines 447 to 468, 521 to 530). | Fingerprint check plus re-planning on the reopened copy. |
| Duplicate rows for one file | Not handled: each row is classified alone, so two rows plan the same output and the same temporary file (lines 337 to 343, 404 to 444). Read in source, not tested. | Repoints every live row for that path in one transaction. |
| A row already at the FLAC path | Not checked in the database. | Skips and reports. |
| Streaming tracks | Excluded indirectly: their `FileType` isn't in the convertible list and they have no local file. No `ServiceID` check. | Matched only by local path, and `ServiceID` must be 0. |
| Other volumes | The output sits beside the source, so it is on the same volume. `edit` keeps Windows drive letters and mapped drives (`rekordbox_edit/query.py` lines 342 to 377). | Same placement. A FLAC on an unmounted volume is missing, so the track is skipped. Paths on the copy are all under `/Users/`. |
| Unicode normalization | None: compares and writes `Path.resolve()` output as is. | Compares NFC on both sides (`normalize_path` in `master_db/mod.rs`) and writes the edited stored string. On the copy, 8 paths are non-ASCII and 7 of them contain characters that differ between NFC and NFD; Rekordbox stored all of them NFC. |
| Path case | `import` matches case-folded paths because APFS is case-insensitive (`query.py` lines 380 to 400). | Exact NFC match; a row stored in a different case is skipped, which is safe. |
| Analysis Lock | Never writes `Analysed`, so the lock (bit `0x80`) survives. | Same. |
| ANLZ files missing or malformed | Warns and keeps the committed row (`_utils.py` lines 95 to 119). | Not read in Phase A. |
| Track already on a USB export | Documented, not prevented: after conversion, re-export copies the new file and orphans the old one, and edits made on the player for that track never sync back (`research/convert-export-impact/convert-export-impact.md`). | Warn in the relocation preview: re-export affected tracks before the next gig, and sync back any player edits before relocating. |

## 7. Human checks for the manual verification list

To add to [manual verification](../../manual-verification.md) with the feature. Use a throwaway Rekordbox library, as for My Tags.

- [ ] Ground truth: on a scratch library, move a WAV's file and fix it with Rekordbox's own **Relocate**, then diff the `djmdContent` row and `localUpdateCount` before and after (with pyrekordbox or a SQLCipher browser). Note every column Rekordbox changed, how many USN values it used, and whether it touched `contentFile` or the ANLZ `PPTH`.
- [ ] After relocation, Rekordbox opens with no damaged-database prompt, shows the track once, with Kind FLAC, the new file name and size, and plays it.
- [ ] Hot cues, memory cues, loops, and the beatgrid sit exactly where they were on the WAV. Jump to each hot cue and loop several times and listen: with no `PVB2` seek index from a FLAC analysis, seeking must still land on the same beat. Compare against an untouched copy of the WAV in another track if unsure.
- [ ] Needle-search across the waveform and scrub near the end of the track: no glitches, no silence, no drift.
- [ ] Playlists, My Tags, history, rating, color, and comments still show for the relocated track.
- [ ] The track is not marked missing or for re-analysis, and nothing changes after quitting and reopening Rekordbox.
- [ ] Do the same for an AIFF and for a 24-bit WAV.
- [ ] Rekordbox's Bitrate column reads as for FLACs it imported itself (confirms `BitRate = 0`).
- [ ] Export the relocated track to a USB stick and play it on a CDJ or XDJ: cues and beatgrid are right. Note whether the stale `PPTH` in the desktop ANLZ shows up in the exported ANLZ.
- [ ] A track already on a USB before relocation: re-export, and confirm the playlist points at the FLAC and the old copy is orphaned, as rekordbox-edit's research describes.
- [ ] Analyse a relocated track with Analysis Lock off, on a scratch copy only: the beatgrid comes back unchanged and the new analysis has `PVB2`. Then confirm a locked track can't be re-analysed.
- [ ] With Cloud Library Sync on (spare account): relocate, then open Rekordbox on a second computer. Note whether the change arrives, gets reverted, or leaves the other machine pointing at the WAV.
- [ ] Restoring the backup brings back the WAV path.

## What could not be determined

- What Rekordbox's own Relocate writes, including any columns beyond `FolderPath` and `FileNameL` and how many USN values it uses. This is the first manual check.
- Whether Rekordbox seeks a FLAC accurately when its analysis has no `PVB2`.
- Whether a stale `PPTH` matters on Rekordbox 7 for USB export or anything else; the copy only shows it tolerated on the desktop.
- How Cloud Library Sync treats a local edit stamped only with `rb_local_usn` and `updated_at`, and what it does with `contentFile` rows whose `Hash` no longer matches. The copy has never used cloud sync.
- What `FileNameS` and `rb_LocalFolderPath` hold when they aren't empty; they are empty on every row of the copy.
- FLAC and AIFF rows written by Rekordbox: the copy has none, so `FileType` 5 and 12 and FLAC's `BitRate` 0 rest on source and rbe research.
- What `rb_file_id` identifies. It is distinct per row and relocation leaves it alone.

## Port notes

When code is ported, credit these in `THIRD-PARTY-NOTICES.md`, each with its MIT notice:

- **rekordbox-edit** (Copyright (c) 2024 James Viall): the relocation column list and its rules (`OrgFolderPath` only when it matched, FLAC `BitRate` 0) from `rekordbox_edit/api/_convert.py` and `_utils.py`; the corner-case checks listed above; and, for Phase B, the byte-splicing `PPTH` writer in `rekordbox_edit/api/_anlz.py`. The one-statement USN reservation is already Overtone's own `increment_usn`, which needs no credit.
- **pyrekordbox** (Copyright (c) 2022-2025, Dylan Jones): the `PPTH` layout from `pyrekordbox/anlz/structs.py` and `tags.py`, the rule to keep each file's `PPTH` form from `update_content_path`, and the `FileType` codes from `pyrekordbox/masterdb/models.py`.

`rbox-masterdb` (GPL-3.0-only, also by Dylan Jones) is already credited in `crates/sync-rekordbox/src/master_db/mod.rs`; the row-update rule from `DjmdContent::update` goes under that same credit.
