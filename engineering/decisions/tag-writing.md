# Writing tags safely

Decided November 26, 2026; the writer was replaced by the byte-level splicer on November 27, 2026, and extended to other text fields (see [Field writes](#field-writes)) the same day. This records how Overtone reads tags and writes the Comment field that mirrors vibes (see [Vibe tags in audio files and DJ software](vibe-tags.md)), and what a spike on 1,151 real Serato-analysed files showed. M4A writing was added on December 24, 2026 (see [M4A](#m4a)).

## Decision

- **Read** every format with `lofty` pinned to `=0.25.5`, through its concrete file types (`MpegFile`, `FlacFile`, `WavFile`, `AiffFile`, `Mp4File`), never the generic `Tag`. Scans skip artwork and parse in best-attempt mode, falling back to relaxed parsing, then to the MP3's ID3v2 tag alone, then to stream properties only, so one broken frame never hides a track.
- **Write** only the Comment and the [field writes](#field-writes), only for MP3, WAV, AIFF (ID3v2), FLAC (Vorbis comments) and [M4A](#m4a) (`ilst` items), only through `overtone_audio::tags::write_comment` and `write_fields`.
- **Write by splicing, not through a tag library.** `tags::splice` copies the original into a copy made by `overtone_fs::edit_via_copy`, rebuilding only the target `COMM` frame (ID3v2), `COMMENT` field (FLAC) or `©cmt` item (M4A) and copying every other frame, chunk, block, and audio byte verbatim. lofty is no longer involved in writes, so frames it would drop, merge, or normalise survive unchanged.
- **Verify independently.** Before the copy may replace the original, Overtone's own byte-level walkers (`tags::raw`) must account for every byte, and any mismatch discards the copy and names the failed check. The original is never opened for writing.

## Which frame is "Comment"

- ID3v2: the first `COMM` frame with language `eng` and an empty description, or failing that the first `COMM` with an empty description in any language. It is edited in place, keeping its language, description, position and (when the text fits) its encoding. A new frame is `eng`, empty description, Latin-1 for ASCII text and UTF-16 otherwise. Other `COMM` frames (`iTunNORM`, other languages) are untouched.
- FLAC: the first `COMMENT` field (key matched case-insensitively). Its key spelling and position are kept; later `COMMENT` fields are untouched.
- MP4: `©cmt`.
- Grouping is read from ID3v2 `GRP1` when present, else `TIT1` (iTunes 12.5+ moved Grouping to `GRP1`), from Vorbis `GROUPING`, and from MP4 `©grp`. Mirroring never writes it; a field write does (below).
- BPM keeps decimals: ID3 `TBPM` and Vorbis `BPM` are parsed from their raw text (`127,99` reads as 127.99). MP4 uses freeform `BPM`, else `tmpo`.

## The write pipeline

1. Refuse paths under `ProtectedRoots`, then detect the container from file content.
2. Walk the original with the independent walker. Refuse anything it can't fully account for: ID3v2.2, extended headers, footers, compressed, encrypted or grouped frames, unsynchronisation that re-encoding wouldn't reproduce byte for byte (see [Files a write refuses](#files-a-write-refuses)), non-synchsafe v2.4 sizes, empty frames, data inside padding, an ID3v2 tag that doesn't start at byte 0, chunk sizes that don't add up to the RIFF/FORM size, more than two ID3 chunks, an ID3v2 tag in front of a FLAC stream, more than one `VORBIS_COMMENT` block, or several Comment frames with the same language and description.
3. Read the tags the way the scanner does (lofty, tolerant; for MP3 only the leading ID3v2 tag) and cross-check that it and the walker agree on the current Comment. A file lofty can't read even tolerantly is refused, since Overtone couldn't show what it wrote. If the Comment already has the requested value, return `Unchanged` without touching the file.
4. Splice the copy:
   - **ID3v2 (MP3, and the `ID3` chunk of WAV and AIFF):** re-serialise the tag from the walker's frames, each written from its stored ID, flags, and body (re-encoded with the tag's unsynchronisation and data length indicators, which reproduces the original bytes of every untouched frame). A WAV or AIFF file with two ID3 chunks gets the same edit in each, planned from that chunk's own frames. The target `COMM` keeps its position, language, encoding (Latin-1 switches to UTF-16 only when the text needs it), and stored description bytes. A new Comment is appended as `eng`, empty description. The tag keeps its exact size when its padding absorbs the change, so nothing after it moves; otherwise it grows with 2 KiB of fresh padding. In WAV and AIFF the chunk and RIFF/FORM sizes are updated to match. A file without a tag gets an ID3v2.4 tag (MP3) or an `ID3` chunk appended to the RIFF/FORM chunk.
   - **FLAC:** rebuild the `VORBIS_COMMENT` body from the walker's raw entries with only the first `COMMENT` value replaced (its key spelling kept), removed, or appended. The first `PADDING` block grows or shrinks so the metadata keeps its size and the audio doesn't move; if it can't, it is reset to 2 KiB. Block order is unchanged.
5. Copy extended attributes (Finder tags in `com.apple.metadata:_kMDItemUserTags`, Spotlight comments) and the creation date onto the copy.
6. Verify the copy, and discard it on any failure:
   - **Structure:** the copy walks cleanly. With two ID3 chunks, both are still there with the same IDs in the same positions, and each passes the checks below on its own.
   - **ID3 version:** unchanged.
   - **Frames:** every non-Comment frame survives with the same ID, flags and count, in the same order within each ID. Binary frames (`GEOB`, `PRIV`, `APIC`, `UFID`, `POPM`, anything not text) are byte-identical. Text frames must decode to identical strings (with the splicer they are byte-identical too).
   - **Comment value:** exactly one target frame holding the requested text, or none for a removal.
   - **Chunks (WAV/AIFF):** every chunk except the ID3 chunk and JUNK padding directly after it is byte-identical and in order; bytes after the RIFF/FORM chunk are unchanged.
   - **FLAC blocks:** `STREAMINFO` identical; `APPLICATION`, `SEEKTABLE`, `CUESHEET` and `PICTURE` blocks byte-identical as a multiset; the vendor string and every Vorbis field other than `COMMENT` identical bytes in the same order.
   - **Audio payload:** byte-identical, streamed in 1 MiB blocks: MPEG frames between the ID3v2 tag and any ID3v1/APE trailer, FLAC frames after the last metadata block, or the `data` / `SSND` chunk body. MP3 trailers are compared separately.
   - **Re-read:** the scanner's read of the copy equals the original's with only the Comment changed, and stream properties are unchanged.
7. `fsync` the copy. If the original's size or modification time is no longer what it was before step 2, another app saved the file meanwhile, so discard the copy and report the change (`FsError::Changed`) instead of overwriting it. Otherwise atomically rename the copy over the original, then `fsync` the folder. Between that check and the rename a change could still be lost, but the gap is far shorter than the write.

`overtone_core::tags` builds on this: `plan_vibe_mirroring` previews `CommentChange { track_id, path, before, after }` using `tags::apply_vibes_to_comment`; `apply_vibe_mirroring` refuses a change whose file Comment no longer matches the preview (`stale_preview`), records the original Comment in `tag_snapshots` (see [Originals](#originals); dropped again when that write is refused or changes nothing), writes, and refreshes the stored track through `upsert_scanned` with the new size and modification time and the unchanged audio hash, so the next scan reports it unchanged. If the file already differed from the last scan before the write, it may hold other audio, so it is hashed again; `restore_original_comments` writes snapshots back and clears them. Failures are collected per file with stable codes (`stale_preview`, `write_refused`, `verification_failed`, `unsupported_format`, `protected_path`, `io`).

## Field writes

`tags::write_fields` writes the other fields the scanner reads, for the DJ's own values and accepted lookup values (`overtone_core::writeback`, `overtone-cli meta apply`): title, artist, album, album artist, remixer, label, genre, year, BPM, key, grouping, catalog number, ISRC, release date, and track and disc numbers. Comment stays with `write_comment`, and store genre stays in Overtone, because no tag the scanner reads holds it.

- **Same pipeline.** The splicer takes an `Editor` (the frames of the new ID3 tag, the entries of the new Vorbis comment); `CommentEdit` and the field editor share it, `prepare`, `edit_via_copy`, the chunk, block, trailer, and payload checks, and the re-read.
- **Target the frame the scanner reads.** Each field has a priority list of ID3 frames and Vorbis keys, mirroring the reader: year is `TDRC`, `TYER`, `TDOR`, `TORY` and `DATE`, `YEAR`, `ORIGINALDATE`; grouping is `GRP1`, `TIT1`; label is `TPUB` and `LABEL`, `ORGANIZATION`, `PUBLISHER`; and so on. A value replaces the first frame or key that holds a usable value (for Vorbis, the first entry of that key), else the first one present, else a new standard one (`TDRC` in v2.4, `TYER` in v2.3, the first Vorbis key). Aliases and later duplicates are left alone, so other software keeps reading what it read before. Clearing a field removes every frame or key it could be read from. Mixed In Key's base64 JSON in a FLAC's `KEY` isn't a Key the scanner reads, so writes and clears leave it alone and the verifier checks that it survives.
- **Values.** Trimmed; blank clears. A year is stored as its four digits, and a BPM must parse. A replaced frame keeps its flags and, when the text fits, its encoding; otherwise Latin-1 becomes UTF-16 (or stays UTF-8/UTF-16BE in v2.4).
- **Refusals.** Everything `write_comment` refuses, plus more than one frame with an ID the edit touches (two `TPUB` frames, say).
- **Verification.** ID3: frames the edits own hold exactly the planned value (or are gone), and every other frame passes the same comparison as a Comment write. Vorbis: the entries equal the planned list, entries under keys no edit touches are identical and in order, the vendor is unchanged, and a reader independent of the planner finds each new value. Then the scanner's re-read must equal the original's tags with only the edited fields changed.
- **Undo.** `overtone_core::writeback` records what its writes change in each field and drops the record again when a first write is refused or unchanged; `restore_original_tags` puts it back. See [Originals](#originals).

The raw walker's text decoder treats iTunes' `GRP1`, `MVNM`, and `MVIN` as text frames, as lofty does; before, a `GRP1` grouping looked empty to the planner, which picked `TIT1`, and the re-read check refused the write.

On November 27, 2026, 223 `cp -c` clones from `local/music` (120 MP3, 60 FLAC, 40 WAV, 3 AIFF) got a new label with non-Latin-1 text, year, and grouping, plus a cleared key on every fourth and a changed title on every fifth file. `meta apply --write` wrote 217 in 11.7 s and refused 6 (5 WAVs with two ID3 chunks, 1 MP3 whose `UFID` frame lofty can't parse). A Python check sharing no code with Overtone (its own ID3 and FLAC walkers, plus an ffmpeg MD5 of the decoded audio) found decoded audio identical in all 223 files, all 1,112 `GEOB` frames and 473 `SERATO_*` fields unchanged, every other frame and Vorbis entry unchanged, the refused files untouched, and the new values where the scanner reads them. A rescan reported every file unchanged, and `meta restore --write` returned the tags of all 217 to exactly what the first scan read.

### Originals

A restore has to undo what Overtone's writes did, and nothing else. The value the scanner read can't do that: it trims, joins two artists with `; `, cuts a timestamp to a year, holds one number where M4A keeps two BPM items, and reads `June 2015` as no year at all. And a field can be read from several places (ID3 frames, Vorbis keys, `ilst` names) of which a write usually changes one. So `tags::capture_fields` reads every one of them before and after each write, and an `Original` keeps, for each place a write changed, what it held before the first change and after the latest: the frames (ID, flags, body, position, and the tag's version, for both tags of a two-tag WAV), Vorbis entries, or `ilst` items.

- **Storage.** `tag_snapshots.original_value` keeps the value the scanner read, as before, and a second row under `raw:<field>` keeps the `Original` as JSON with hex bytes, added with the first row and updated after each write. No migration is needed, and an older version of Overtone still restores the value. That version deletes only the first row when it does, so the second counts only while both carry the same `captured_at`. A field recorded by an earlier version never gets a second row.
- **Restoring.** `tags::restore_originals` gives each changed place its earlier frames, entries, or items back. The values aren't validated. It goes through the same copy, walkers, and atomic replace as a write, and verifies that those places hold exactly the saved bytes, everything else is unchanged, and every other field reads as it did.
- **Positions.** Each entry goes back at the index it had among the tag's frames, entries, or items. That brings the order back after one write. After several writes, when fields and the Comment are restored separately, or when other entries have come or gone since, unrelated FLAC entries can end up in another order relative to the restored ones.
- **Changes since the write** are treated the same in every format. A place Overtone never changed stays as it is, such as an `ORGANIZATION` added after a label went to `LABEL`, or a `TDOR` edited after a year went to `TDRC`. A changed place is restored only while it still says what Overtone wrote, comparing text, value, or item data, so a value another program merely re-encoded still counts. If any says something else (and not what it held before), the whole field is left as it is, the report says so and gives the earlier value, and the snapshot stays. So is a field whose write was never recorded, if Overtone stopped in between.
- **Previews.** The scanner reads some stored values as nothing: a date of `June 2015`, a BPM of `0`, a `trkn` of 0/12, a `©cmt` typed as binary. `tags::shown_value` shows that text (or says a value can't be read) as the preview's current value, so nothing is overwritten unseen. A blank item still shows as empty.
- **When the bytes no longer fit.** ID3 frame bodies mean different things in ID3v2.3 and ID3v2.4. If another program converted or removed the tag, the value the scanner read before the write is written instead, only if the field still reads as it did right after the write, and the report says so.
- **Earlier snapshots** hold only the value, and restore as before through `tags::restore_values`, which accepts any date text the file held. They write it over later changes, and can't be improved. So does a second row that can't be decoded, which the report mentions.
- **One field never holds up another.** A failed batch is retried field by field, restored fields drop their snapshots, and the rest stay on record and are named in the failure.

The field comes back byte for byte, but the file isn't always byte-identical. A write that needed more room than the tag had adds 2 KB of padding (ID3 and FLAC) or moves the audio (M4A), and a restore leaves the room that way. M4A padding can also end up split differently between `meta` and the atom after `moov`, and a file that had no ID3 tag keeps the empty one the write added.

Measured on December 24, 2026, on clones: each file got a Comment and all 16 writable fields (more than any one write changes, so most ID3 tags outgrew their padding), then was restored. ffmpeg's decoded-audio MD5 matched before and after the write and the restore, and a Python checker sharing no code with Overtone compared everything the write shouldn't touch.

| `local/` | Written and restored | Byte-identical | Larger (tag padding) | No ID3 tag before | Refused, untouched |
| --- | --- | --- | --- | --- | --- |
| MP3 (652) | 649 | 184 | 464 | 1 | 3 |
| FLAC (366) | 366 | 358 | 8 | 0 | 0 |
| M4A (69) | 69 | 69 | 0 | 0 | 0 |
| WAV (61) | 61 | 12 | 46 | 3 | 0 |
| AIFF (3) | 3 | 0 | 3 | 0 | 0 |

No restore came back with different values or order. The larger files gained 2,049 to 4,434 bytes. The three refused MP3s are refused without these changes too: one has several `TKEY` frames, and in two, lofty reads the tag only partway (it doesn't see the genre frame the file holds), so the re-read check fails. ffprobe can't open one WAV before or after (an empty `LIST` chunk).

Those runs restored every place a field is read from. On December 25, 2026, with the restore limited to what Overtone wrote, 103 clones (40 MP3, 30 FLAC, 20 M4A, 10 WAV, 3 AIFF) got the same write and a restore: none lost or changed a value, a tag, or order, and all 30 FLAC and 20 M4A came back byte-identical. With a second write (title, label, year, key, and Comment) before the restore, 4 of the 30 FLAC came back with the same entries in another order, and nothing else differed.

### Release details

Reader version 2 (migration `0008_more_tags.sql`) reads catalog number, ISRC, release date, and track and disc numbers, so field writes can be re-read and lookups can tell when they would replace a value.

- **ID3:** catalog number is `TXXX:CATALOGNUMBER` (the description matched case-insensitively and kept as stored when replaced), ISRC `TSRC`, track `TRCK`, disc `TPOS`, release date `TDRL`, else `TXXX:RELEASEDATE`. New release dates go to `TDRL` in v2.4 and `TXXX:RELEASEDATE` in v2.3, which has no `TDRL`. The planner keys `TXXX` frames by description, so other `TXXX` frames (Serato's among them) pass the ordinary frame comparison. A release date must be `YYYY`, `YYYY-MM`, or `YYYY-MM-DD`, the forms an ID3v2.4 timestamp holds.
- **Vorbis:** `CATALOGNUMBER`, `ISRC`, `RELEASEDATE`, `TRACKNUMBER`, `DISCNUMBER`. lofty splits `TRACKNUMBER=3/12` into a number and `TRACKTOTAL` on read, so the reader joins the number with `TRACKTOTAL` or `TOTALTRACKS` (`DISCTOTAL` or `TOTALDISCS`), and the writer stores `3/12` as `TRACKNUMBER=3` plus `TRACKTOTAL=12`, removing the total when the new value has none. The first run, before this, wrote `TRACKNUMBER=12/12` and the re-read check refused all 40 FLACs untouched.
- **MP4:** freeform `CATALOGNUMBER`, `ISRC`, `RELEASEDATE`, and `trkn`/`disk` as `3/12`.

On November 27, 2026, 147 `cp -c` clones (80 MP3, 40 FLAC, 25 WAV, 2 AIFF) got all five fields (a non-Latin-1 catalog number, ISRC cleared on every sixth). 144 were written; the same 3 structural refusals as before were left untouched. The independent Python check found decoded audio identical in all 147, all 774 `GEOB` frames and 299 `SERATO_*` fields unchanged, every frame and Vorbis entry outside the five fields unchanged, and the new values in `TXXX:CATALOGNUMBER`, `TPOS`, `TDRL` (v2.4) or `TXXX:RELEASEDATE` (v2.3), and the split Vorbis keys. A rescan reported every file unchanged, and `meta restore --write` put back every original value, apart from zero-padded track numbers in 14 FLACs, because lofty reads them as integers and the value read was all that was recorded then. [Originals](#originals) replaced that.

## Spike results

Run with `cargo run --release -p overtone-audio --example tag_spike -- <folder>`. Each file was cloned with `cp -c` into a temporary folder; only clones were written. Each clone got a Comment with `#overtone-spike` appended, a second identical write, then a write restoring the original Comment.

### Corpus

| Format | Files | ID3v2.3 | ID3v2.4 | Written and verified | Refused |
| --- | --- | --- | --- | --- | --- |
| MP3 | 652 | 473 | 174 | 615 | 37 |
| FLAC | 366 | | | 360 | 6 |
| WAV | 61 | 48 | 3 | 49 | 12 |
| AIFF | 3 | | 3 | 0 | 3 |
| M4A | 69 | | | 0 (not supported yet) | 69 |

Vendor data present in the originals (files): `GEOB` "Serato Markers2" (612 MP3, 43 WAV, 3 AIFF), "Serato Markers_" (613, 42, 3), "Serato BeatGrid" (600, 43, 3), "Serato Overview" (623, 49, 3), "Serato Autotags" (623, 49, 3), "Serato Analysis", "Serato Tempo Map", "Serato Offsets_" (377 MP3); UTF-16 twins of the Serato GEOBs (179 MP3); DJUCED and Sony Acid GEOBs; `PRIV` "TRAKTOR4" (39 MP3); FLAC Vorbis `SERATO_MARKERS_V2` (302), `SERATO_BEATGRID` (301), `SERATO_OVERVIEW` (309), `SERATO_AUTOGAIN`, `SERATO_ANALYSIS`, `SERATO_TEMPO_MAP`, `SERATO_PLAYCOUNT`, `TRAKTOR4` (6); FLAC `APPLICATION` "riff" (48) and "SONY" (3); artwork in 484 MP3 (`APIC`) and 302 FLAC (`PICTURE`).

### What survived a Comment write

| Spike | Result |
| --- | --- |
| Per-frame byte diff, every non-Comment ID3v2 frame (MP3 v2.3, MP3 v2.4, WAV, AIFF) | All `GEOB`, `PRIV`, `APIC`, `UFID` frames byte-identical in every written file. Text frames re-encoded with identical text in a minority of files (for example `TXXX` in 52 MP3 and 12 WAV, `TCON` in 16 MP3, `TPE2` in 12, `WXXX` in 124 after the Latin-1 fix). No MP3 changed frame order; 17 WAV files had their ID3 chunk moved (lofty rewrites a grown chunk at the end) and 28 FLAC files had blocks reordered, with every chunk and block still byte-identical. |
| `geob_serato.id3` fixture (14 GEOBs, Latin-1 and UTF-16 twins) | Byte-identical after writes (`serato_mp3_keeps_every_geob_frame_byte_for_byte`). |
| FLAC blocks and Vorbis fields | `STREAMINFO`, `APPLICATION`, `PICTURE`, vendor string and all `SERATO_*` fields byte-identical in all 360 written files; field order and key case kept. |
| Version preservation | ID3v2.3 stayed v2.3 and v2.4 stayed v2.4 in every write (checked on every write). v2.2 is refused. |
| Unsynchronisation and compression | Refused before writing in this run: 3 MP3 with an unsynchronised tag, none with compressed or encrypted frames. lofty decodes these on read but doesn't re-encode them. The splicer writes unsynchronised tags since December 1 (see [Files a write refuses](#files-a-write-refuses)). |
| Malformed or dropped frames | Caught. Without step 3, lofty silently dropped `TSOP`/`TSOA`/`TSOT` from v2.3 tags and merged duplicate `TXXX`, `TKEY`, `POPM` frames; the frame check refused all of them. |
| Idempotent double write | The second identical write returned `Unchanged` and left the file byte-identical, including its modification time, in all 1,024 written files. |
| Audio payload | Byte-identical in every written file (checked on every write). |
| Artwork | `APIC` byte-identical once the MIME string is restored (37 files would otherwise have changed `image/jpg` to `image/jpeg`); FLAC `PICTURE` byte-identical. |
| File metadata through `edit_via_copy` | On APFS, `clonefile` already keeps extended attributes, creation date, permissions and modification time on the copy, and lofty edits the copy in place, so all survive. Overtone also copies extended attributes and the creation date explicitly for non-APFS volumes. Finder tags, a custom xattr, mode 0640 and creation date verified on all written clones and in `finder_tags_creation_date_and_permissions_survive`. The modification time becomes the write time, as it should, so DJ apps can notice the change. |
| Crash safety | `crash_mid_write_leaves_a_valid_file` kills a child process 8 times during back-to-back writes of a 1.7 MB Serato MP3. The original always parsed, its audio and GEOB frames were intact, and the Comment was either the old or a new value. A kill can leave a hidden `.overtone-*.tmp` copy next to the file; it never replaces the original and isn't scanned as audio. |

### Files a write refuses

The tables above are from the November 26 run with the lofty writer, which wrote 1,024 of 1,082 writable files. The splicer re-run on November 27 (same corpus, same spike) wrote and verified 1,067: all 366 FLAC, all 3 AIFF, 645 of 652 MP3 and 53 of 61 WAV, with no text frame re-encoded and no frame, chunk, or block reordered.

On December 1, 2026, the same spike wrote and verified all 1,082: the 1,067 with output identical to the November 27 run (same tag sizes, nothing re-encoded or reordered), plus the 15 below. The 69 M4A files were still refused then; see [M4A](#m4a). A separate run wrote a non-Latin-1 Comment into `cp -c` clones of the 15, and a Python walker sharing no code with Overtone found every stored non-Comment frame (including 124 `GEOB` and 9 `APIC` frames), the ID3 header bytes, every other chunk, and the audio byte-identical; ffprobe read the new Comment in each MP3 and two-chunk WAV.

| Format | Files | Was refused for | Now |
| --- | --- | --- | --- |
| WAV | 7 | Two ID3 chunks | Written into both. |
| MP3 | 3 | Unsynchronised ID3v2.4 tag | Decoded and re-encoded exactly. |
| MP3 | 1 | Experimental header flag | Written; the flag is kept. |
| MP3 | 3 | lofty can't read the tag (`UFID` with an empty owner) | The scanner reads it without that frame; the writer keeps it. |
| WAV | 1 | lofty can't read the file (an empty `LIST` chunk) | The scanner reads it without that chunk; the writer keeps it. |

**Two ID3 chunks.** In all seven files an `ID3` v2.4 chunk from Mixed In Key, SoundSwitch, or DJUCED comes first and Serato's `id3` v2.3 chunk second, holding every Serato `GEOB` and a higher `SERATO_PLAYCOUNT` than the copy in the first chunk. Serato appended its own chunk instead of editing the other, so it evidently reads and writes `id3` (unverified in the app; on the [checklist](../manual-verification.md#tag-writing-comment-hashtags)). Other readers differ: TagLib (and so kid3) and mutagen read the first ID3 chunk and ignore the second, and TagLib deletes both and writes one `ID3` chunk when it saves, which would drop Serato's data; lofty merges the second into the first, later frames replacing earlier ones with the same identity. Writing only one chunk would leave some app reading the old value, so the writer gives both chunks the same edit, each planned from its own frames and verified as if it were the file's only tag, keeps each chunk's ID spelling, position, version, and (when its padding absorbs the change) size, and the re-read check confirms lofty's merged view shows the new value. The Comment cross-check before writing compares the walker's emulation of that merge with lofty's read. Three or more ID3 chunks are still refused. Conversion to FLAC still refuses two-chunk files, because it builds the FLAC tags from one ID3 tag and would drop Serato's.

**Unsynchronisation.** The walker decodes it (ID3v2.3: the whole tag body; ID3v2.4: frames with the frame flag, after stripping a data length indicator, which is now accepted too), so frame bodies hold the bytes a reader sees, and the splicer encodes them again on write: the scheme from mutagen's `unsynch` (see [third-party notices](../../THIRD-PARTY-NOTICES.md#mutagen-mutagenid3-mutagenwavepy)). A tag is accepted only if encoding its decoded frames reproduces the stored bytes exactly, so a write can't change an untouched frame's bytes, and the existing frame comparison (same flags, same decoded body) then implies identical stored bytes. In ID3v2.4 the tag-wide flag makes lofty and mutagen decode every frame but TagLib only frames with their own flag; a frame without it is accepted only when both readings agree (no `FF` that unsynchronisation would change), and an edited or new frame whose bytes need encoding gets the frame flag so all readers agree. A data length indicator is rewritten to the new length. All three corpus files are ID3v2.4 with the tag-wide flag and `APIC` (and in one file `TALB`, `TCON`, `TPE2`) frames carrying unsynchronisation and data length flags, all in the standard form. Non-standard unsynchronisation and invalid encodings are refused.

**Experimental flag.** It doesn't change the layout, mutagen, TagLib, and lofty ignore it, and the header byte is written back as it was.

**Tags lofty rejects.** lofty fails the whole read for a `UFID` frame with an empty owner (Beatport writes `\0\x03track-…` or a URL after an empty owner), even in relaxed mode, and for a `LIST` chunk shorter than 4 bytes, even when reading only stream properties. The scanner now retries such an MP3's tag without those `UFID` frames (re-serialised from Overtone's walker) and such a WAV through a view of the file that hides the short `LIST` chunk, so it reads the title, artist, key, and Serato data it used to miss (`READER_VERSION` 4 rereads every file once). The writer keeps those frames and chunks byte for byte, and its cross-check and re-read go through the same fallbacks.

Refusals are reported to the DJ; the file is never touched. Everything the lofty writer refused for normalising data (`TSOP` in v2.3, duplicate frames, `POPM`, `TDRC` dates, UTF-16 `TXXX`, invalid languages, junk before the first MPEG frame, FLAC key case and dropped fields, the AIFF chunk sizes) is now written with those bytes untouched.

## M4A

M4A writes use the same pipeline as the other formats: Overtone's own walker (`tags::raw::mp4`) and splicer (`tags::mp4`), verified against the original before an atomic rename.

### What real files look like

An independent Python walker surveyed `cp -c` clones on December 24, 2026: the 69 `.m4a` files on `local/` and, more widely, 1,007 `.m4a` and `.mp4` files from the maintainer's library.

| Layout | `local/` (69) | Library (1,007) |
| --- | --- | --- |
| `moov` before `mdat` / after it | 69 / 0 | 973 / 34 |
| One `mdat` / several | 69 / 0 | 1,005 / 2 |
| One track / several | 69 / 0 | 989 / 18 |
| `co64` offset tables | 0 | 0 |
| 64-bit atom sizes at the top level | 0 | 1 |
| Padding after `moov` at the top level | 69 | 980 |
| Padding after `ilst` in `meta` | 69 | 1,007 |
| `meta` with version and flags | 69 | 1,007 |
| Handler `mdir` with manufacturer `appl` / without | 69 / 0 | 991 / 15 (one `meta` has none) |
| Fragmented (`moof`) | 0 | 1 |

The `local/` files all carry ten `com.serato.dj` freeform items, one of them (`primingoffset`) with no value at all, and padding after `ilst` filled with `0x01` bytes. In the library, 940 of 941 `©grp` items are empty, two `tmpo` items are zero, two `©day` items hold a full timestamp instead of a year, and no file holds two of any item Overtone writes.

### Why Overtone's own splicer

`AGENTS.md` asks for existing crates first. On December 24, 2026 the maintained candidates were `lofty` (0.26.0 released, 0.25.5 pinned here), `mp4ameta` 0.13.0, and box libraries (`mp4-atom` 0.18.0, `shiguredo_mp4` 2026.5.0, `re_mp4` 0.6.0, `mp4` 0.14.0, `mp4parse` 0.17.0, the last read-only). The box libraries model atoms as typed structures, so editing through them means re-serialising every atom, which is what this design avoids. A spike wrote one Comment with each tag library into clones of real and generated files:

| | `lofty` 0.25.5 `Ilst::save_to_path` | `mp4ameta` 0.13.0 |
| --- | --- | --- |
| Serato's `primingoffset` item (no value) | Removed | Kept |
| Other items | `tmpo` re-encoded, empty `©wrt` and `©grp` items dropped, items reordered | Unchanged |
| Padding | `free` atom rewritten | Not used: the file grew, the audio moved, and every chunk offset was rewritten |
| Apple's keyed (`mdta`) metadata | Numeric keys destroyed | Added a `©cmt` item that means nothing there |
| Fragmented file | Written | Written, leaving `mfra` offsets stale |

lofty stays the reader; neither writes.

### Fields

The writer targets the item the scanner reads. These are the names [TagLib](https://github.com/taglib/taglib/blob/master/taglib/mp4/mp4itemfactory.cpp) uses, and all 69 `local/` files already hold their key in `initialkey`.

| Field | Item |
| --- | --- |
| Comment, title, artist, album, album artist, genre, year, grouping | `©cmt`, `©nam`, `©ART`, `©alb`, `aART`, `©gen`, `©day`, `©grp` |
| Track and disc number | `trkn`, `disk` (binary, so `A1` is refused and `03` is stored as 3) |
| BPM | `tmpo`, a whole number; a decimal BPM is rounded there and kept exactly in `----:com.apple.iTunes:BPM` |
| Key | `----:com.apple.iTunes:initialkey` |
| Label, remixer, catalog number, ISRC, release date | `----:com.apple.iTunes:` `LABEL`, `REMIXER`, `CATALOGNUMBER`, `ISRC`, `RELEASEDATE` |

Writing genre leaves an old numeric `gnre` item alone, because `©gen` overrides it; writing the genre `gnre` already names removes `©gen` instead, which is how a restore undoes the override. Clearing genre removes both, and a restore then writes `©gen`. Which of the freeform items each DJ app reads from an M4A is unverified, and is on the [checklist](../manual-verification.md#m4a-tag-writes).

### Layout changes

Only the targeted items, the sizes of the atoms around them, and at most one padding atom change. Every other atom is copied byte for byte and in order.

- A replaced item keeps its place, its `mean` and `name`, and the value's type (UTF-8 or UTF-16) and locale. A new item goes at the end of `ilst`. A file without `udta`, `meta`, or `ilst` gets them.
- A change of size goes into the padding after `moov`, else the padding after `ilst`, keeping at least one byte and the fill byte, so the audio doesn't move. Freed space only goes into padding at least as large as itself; otherwise `moov` shrinks, which undoes the growth of a value too large for the padding.
- If no padding takes it, `moov` changes size and every `stco` and `co64` offset past it moves with it. A 32-bit offset that would pass 4 GiB is refused rather than converted to `co64`.
- Removing the last item of a `meta` atom that holds nothing but the handler Overtone writes removes it, and an `udta` left empty.

**Refused**, with the file untouched: fragmented files (`moof`, `mvex`, `sidx`, `mfra`); encrypted files (`enca`, `drms`, `saio`, `senc`, `pssh`); `iloc` items; compressed `moov`; metadata that isn't the iTunes kind (`mdta` keys); several `meta` or `ilst` atoms; several copies of an item being written, or one with several values; offsets outside the audio data; atoms whose sizes don't add up, including trailing bytes; and a `moov` over 256 MiB. Only `moov` is read into memory, after its size is checked against the file.

### Verification

The copy must pass these before it replaces the original: it walks cleanly; the top-level atoms are the same kinds in the same order, byte-identical apart from `moov` and the one resized padding atom; every atom in `moov` outside the tags is byte-identical; each chunk offset points at the same place in the same `mdat`; untargeted items are identical and in order; targeted items hold the planned values; the audio is byte-identical; and the scanner's re-read equals the original's with only the edited fields changed. The content hash covers the `mdat` bodies, so a tag write doesn't change it.

### Restoring

Restoring puts each field's items back as [Originals](#originals) describes, so a blank `©grp`, spaces around an album, a full timestamp in `©day`, a `tmpo` that disagrees with `BPM`, and both `LABEL` and `publisher` come back as they were. Where a restored file isn't byte-identical to the original:

- Padding can end up shared differently between `moov`, the top-level `free` atom, and the one after `ilst`, so the file can differ in size by the length of what was written. This happens when a value was absorbed by padding smaller than twice its length, or didn't fit and later fit on the way back.
- An empty `ilst` that was already there (ffmpeg writes one with `-fflags bitexact`) is removed with its empty `meta` and `udta`.

### Measurements

On December 24, 2026, each file was cloned with `cp -c`, given a Comment and all 16 writable fields (with non-ASCII text, a decimal BPM on every other file, and key, grouping, genre, and album artist cleared on every fifth), and then restored from its recorded originals. A Python checker sharing no code with Overtone compared the untouched items and atoms, chunk offsets, and audio bytes, ffmpeg's decoded-audio MD5 had to match, and `afinfo` and ffprobe had to open the result.

| Files | Written and checked | Refused | Restored byte-identical |
| --- | --- | --- | --- |
| `local/` (69) | 69 | 0 | 69 |
| Library (1,007) | 1,006 | 1 (fragmented) | 956; the other 50 hold the same items in the same order |

Of the 50, 8 are the same size with the padding split differently between `meta` and the atom after `moov`. In 42 the write outgrew the padding and moved the audio, and the restored file is 44 to 846 bytes smaller than the original because the padding after `moov` isn't grown back. Every check passed on all 1,006 written files. The corpus has no ALAC, so ALAC is covered by generated files: an earlier run on 14 AAC and ALAC files from ffmpeg, `afconvert`, and `avconvert` wrote 12 and refused 2 (fragmented, `mdta` keys), and `ot meta apply` then `ot meta restore` returned generated ALAC and AAC files byte for byte.

`crash_mid_write_leaves_a_valid_m4a_file` kills a child process 8 times while it rewrites offsets in a 2 MB M4A; the audio, offsets, and Serato items were intact each time. Layouts and refusals are covered by `tests/write_m4a.rs`, and generated atom trees and damaged files by `tests/write_m4a_properties.rs` (run once with `PROPTEST_CASES=3000`).

## Read throughput

`cargo run --release -p overtone-audio --example scan_bench -- local/music 3` on a MacBook Air M3 (`Mac15,12`, 8 threads, rayon) over 1,151 files: 4,587 to 5,047 files/s on the first pass and 28,617 to 36,205 files/s warm. The first pass was not cold: the page cache already held these files from the spike, and a truly cold read needs root to purge. One WAV failed to read at all because lofty rejects its empty `LIST` chunk; since reader version 4 the scanner reads it through a view that hides that chunk (see [Files a write refuses](#files-a-write-refuses)).

## What the DJ must verify in the DJ apps

Overtone proves the bytes Serato, Traktor and Rekordbox own are unchanged, but not how each app reacts to a changed file. Before enabling mirroring on a real library, take copies of a few analysed MP3 (ID3v2.3 and ID3v2.4), FLAC, WAV, AIFF and M4A files, write a Comment with Overtone, and check:

- **Serato DJ:** cue points, loops, beatgrid, track colour and overview are intact; the Comment shows; a smart crate "Comment contains `#vibe`" matches.
- **Rekordbox:** after "Reload Tag", hot cues, memory cues and the beatgrid are intact, and the Comment shows. Note whether the changed size and modification time alone trigger re-analysis.
- **Traktor:** after "Import Metadata from Files", cue points and the grid are intact and the Comment shows. Traktor stores cues in `collection.nml` and in the `TRAKTOR4` frame, which is byte-identical; check it doesn't re-analyse.

## Regression gate

lofty is pinned to `=0.25.5`. It no longer writes, but it still decides what the scanner reads and so which files pass the cross-check and re-read. Re-run the spike and `cargo test -p overtone-audio` before any bump, and check that it still merges two WAV ID3 chunks the way `merged_id3` in `tags/write.rs` emulates and still rejects the `UFID` and `LIST` shapes the read fallbacks work around (`tests/write_tag_layouts.rs` covers each).
