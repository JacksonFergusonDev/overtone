# Import check: what DJ app importers refuse

Decided November 29, 2026. Implemented in `crates/audio/src/import_check/` (the rules and repairs), `crates/core/src/import_check.rs` (scan-time runs, sync preflight, repairs recorded as conversions), and migration `0009_import_checks.sql`.

## Problem

A downloaded MP3 or FLAC can play in Music, QuickLook, or VLC and still be refused by Serato as corrupt. Overtone's existing checks don't catch this, because they are tolerant on purpose:

- `audit --integrity` decodes with ffmpeg, which skips leading junk, resyncs past bad frames, and ignores headers that contradict the stream. If a file plays, ffmpeg usually passes it too.
- The content hash's container walkers accept ID3v2 in front of `fLaC`, repeated ID3v2 tags, and junk before the first MP3 frame, and hash a truncated FLAC or MP3 as whatever is there ([content hashing](content-hashing.md)).

DJ app importers read headers strictly and refuse instead of recovering. None of Serato, Rekordbox, or Traktor documents what it refuses.

## Decision

- A separate, header-level check asks whether the file is built the way a strict reader expects. It never decodes samples, so it runs on every new or changed file at the end of each scan (2.3 to 3.5 s for the 1,151 files on `local/`, against 12.7 s for the whole scan) and stores one row per track. `CHECKER_VERSION` rechecks unchanged files when a rule changes.
- Findings have a severity. **Problem** means the structure is wrong and strict importers are likely to refuse it: wrong extension, unreadable structure, truncation, a tag in front of FLAC, repeated ID3v2 tags, junk before MP3 audio, a stream that changes format, a damaged ID3 tag, or damaged Serato data. **Caution** means the file is valid but unusual: length disagreements, no length in the header, a LAME checksum mismatch, a bad seek table, an unusual format, large artwork, an APE tag, or an unusual ID3 tag.
- Truncation is found from what the headers promise, not from decoding. For FLAC, the end of the last frame is compared with STREAMINFO's total samples. That frame is found by scanning the last 256 KiB for frame headers with a valid CRC-8 whose fields agree with STREAMINFO, and keeping the last header that an earlier header leads straight into, which rules out false syncs in compressed audio. For MP3, the frames walked are compared with the Xing, Info, or VBRI frame count, resyncing past damage so a damaged middle isn't mistaken for a missing end.
- Some findings can be fixed without touching the audio: a wrong extension, an ID3v2 tag in front of `fLaC`, junk between an MP3's tags and its first frame, and an MP3's APE and Lyrics3v2 tags. A repair writes a new file next to the original, built only from byte ranges of the original. It keeps the copy only if its audio payload hash (`blake3-payload-v1`) equals the original's and the check no longer reports the fixed issues. `create_new_via_temp` never replaces an existing file.
- The original is never changed. A repaired copy is recorded as a conversion waiting for relocation, exactly like a FLAC conversion, so scans skip it and relocation (Phase 6 step 8b) moves Overtone and the DJ apps to it in lockstep. `convert --pending` and `--discard` cover repairs too.
- Syncing still includes tracks with findings. The Sync view and `overtone-cli sync` warn about tracks in vibes with Problem findings, and the DJ decides.

## Calibration on `local/`

The first run flagged 495 of 1,151 files, almost all of them false positives on files Serato already reads:

- 300 were `SERATO_ANALYSIS_FLAGS`, a FLAC-only field that isn't wrapped like a GEOB frame. Only the eight `SERATO_*` keys that hold GEOB frames are now checked.
- 9 FLAC `SERATO_OVERVIEW` fields decode with one stray trailing byte, the same stray base64 character the converter tolerates. One extra byte is now allowed.
- 3 `Serato Markers2` fields hold two blobs back to back, apparently from a tool that appended instead of replacing. Serato reads these files, so it must stop at the first entry name it doesn't recognize, and the check now does the same.

After those fixes: 200 files with findings, 2 of them Problems (2 MP3s with junk before the audio), 1 damaged tag, and the rest cautions (171 APE tags, 21 LAME checksum mismatches, 5 unusual formats, 3 large artworks, 3 unusual tags). The damaged tag is the WAV that ffmpeg refuses to open: it has an empty `LIST` chunk, which ffmpeg rejects ("too short LIST tag").

### Serato's own flags

Serato's `database V2` stores a per-track boolean `bcrt`. It is set on 436 of 6,670 tracks, all of them MP3s, which fits what is commonly reported as Serato's corrupt flag, but that meaning isn't confirmed (a check is on the [manual verification checklist](../manual-verification.md#import-check)). 27 of the 650 MP3 clones in `local/music` carry it.

| Signal | Flagged by Serato (27) | Not flagged (582) |
|---|---|---|
| APE tag | 26 | 137 |
| APE tag over 100 KB (artwork in APE) | 18 | 19 |
| LAME music CRC mismatch | 3 | 18 |
| No finding at all | 1 | 439 |

APE tags are by far the strongest predictor: 26 of 27 flagged files have one, against 1 of the 446 MP3s without one. The tags themselves are well formed. All 163 pass a strict structural check (footer, header, item count, keys), so the tag's presence matters, not its layout. A LAME checksum mismatch, which is what MP3Gain's edits leave behind, doesn't predict the flag, so it stays a caution.

APE tags stay a caution because most files with one aren't flagged (137 of 163), but stripping one is a repair. Whether a stripped copy clears Serato's flag is the deciding manual check: if it does, APE tags should become a Problem.

### Repairs

Each of the 173 repairable files on `local/` was cloned with `cp -c` into a scratch folder and repaired there (`cargo run --release -p overtone-audio --example import_check_corpus -- local/music --repair-into <dir>`). All 173 verified, with matching payload hashes and the fixed issues gone, and none failed. The copies were deleted afterwards.

## Prior-art additions

A survey of other validators and parsers (mp3val, MP3 Diags, Mutagen, libFLAC, and others) found checks we lacked. Those verified against source were added. `CHECKER_VERSION` is now 2, so every library is rechecked once.

### What came from where

- **mp3val** (GPL-2.0-or-later, so its ideas and algorithms can go into GPL-3.0-only code). Read through the Rust port at `kourylape/mp3val` (README: "GNU General Public License v2.0 or later") to confirm what each check compares. No code is copied: the checks are reimplemented in `import_check/mpeg.rs` and `import_check/tail.rs`, and the module header credits the source. Ported: bytes after the last frame that aren't a tag, and a last frame cut short (**Junk after audio**); the Xing or VBRI byte count against the frames walked, counting the info frame and excluding tags (**Bad Xing or Info header**); frame CRC-16 for protected Layer III frames, which covers the last two header bytes and the side information (polynomial 0x8005, start value 0xFFFF; reported as **Audio checksum mismatch**); several APE tags in one file. A RIFF-wrapped MP3 was already reported as **Wrong extension** by the WAV check when the format tag is 0x50 or 0x55.
- **MP3 Diags** (GPL-2.0-only, not compatible with GPL-3.0-only). Ideas only, written from the idea without reading its code or reusing its message text: a second MPEG stream after the first (**Stream changes format**, found by searching 64 KiB past the last frame for three chained frames of another format), a first frame at a different bitrate than every other frame, fewer than 10 frames, a duplicate Xing, Info, or VBRI header or one that isn't in the first frame, an info frame whose format disagrees with the audio, ID3v2.4 data-length-indicator mismatches, UTF-8 text in an ID3v2.3 tag, an ID3v1 tag before the audio, Lyrics3 tags (**Lyrics3 tag**), and APE tags whose header and footer disagree.
- **libFLAC** `src/libFLAC/format.c` (BSD-3-Clause, Copyright (C) 2000-2009 Josh Coalson, 2011-2025 Xiph.Org Foundation). `FLAC__format_picture_is_legal`, `FLAC__format_cuesheet_is_legal`, and the Vorbis comment entry rules are reimplemented in `import_check/flac.rs` for blocks read from bytes, with the copyright notice kept in the module header. They are reported as **Invalid FLAC metadata**. Beyond libFLAC's checks, a picture block whose field lengths don't add up and a cue sheet whose tracks don't fill the block are also reported. Values must be valid UTF-8 without U+FFFE and U+FFFF; libFLAC also accepts five- and six-byte sequences that UTF-8 forbids, which we don't.
- **Mutagen** `tests/data` (GPL-2.0-or-later) and **libFLAC** `test/` (BSD-3-Clause): 25 and 11 small files in `crates/audio/tests/fixtures/third_party/`, with a README giving sources, commits, and licenses. `import_check/third_party.rs` asserts what each produces and why. The same module damages every one of them (cuts and random byte changes) and checks that the checker never panics. `ooming-header.flac`, a Vorbis comment claiming gigabytes, is answered without reading them.

### New issues

All four are Caution: none is a structure that strict importers are known to refuse.

| Issue | Label | Covers |
|---|---|---|
| `trailing_junk` | Junk after audio | Bytes after the last frame that aren't a tag, or a last frame cut short |
| `lyrics_tag` | Lyrics3 tag | Lyrics3v1 or v2 at the end of an MP3 |
| `bad_info_header` | Bad Xing or Info header | Wrong byte count, an info frame in another format than the audio, duplicate or misplaced headers |
| `bad_flac_metadata` | Invalid FLAC metadata | Illegal picture, cue sheet, or Vorbis comment |

Everything else maps onto existing issues with a specific detail: a second stream is `stream_changes`, CRC failures are `audio_checksum`, several or broken APE tags are `ape_tag`, ID3v2.4 length indicator and v2.3 UTF-8 problems are `unusual_tag`, an ID3v1 tag before the audio is `junk_before_audio`, and too few frames or an odd first frame is `unusual_format`.

### Repairs

- Stripping trailing garbage is **not offered**. The payload hash (`blake3-payload-v1`) runs from the first frame to where the trailing *tags* begin, so garbage that isn't a tag, and a cut final frame, are inside the payload. A copy without them hashes differently, and a repair is only kept when the hash is unchanged. A test (`the_payload_hash_covers_trailing_junk`) pins this down. Widening the hash to skip garbage would change every stored hash, and weakening the gate for one repair is not acceptable. The finding stays non-repairable, and the detail says what is there.
- mp3val's fix that drops a frame before a desync is not ported: it removes audio.
- New: the repair strips Lyrics3v2 tags with the APE tags, and now strips every APE tag when there are several. Both are inside the stripped tag run, so the payload hash is unchanged. Lyrics3v1 has no length field, so it sits inside the payload and isn't repairable.

### Calibration on `local/`

| | before | after |
|---|---|---|
| Files with findings | 200 of 1,151 | 208 |
| `ape_tag` | 171 | 171 |
| `audio_checksum` | 21 | 21 |
| `large_artwork` | 3 | 3 |
| `unusual_format` | 5 | 5 |
| `unusual_tag` | 3 | 3 |
| `junk_before_audio` | 2 | 2 |
| `damaged_tag` | 1 | 1 |
| `trailing_junk` | | 7 |
| `lyrics_tag` | | 3 |
| `bad_info_header` | | 1 |
| `bad_flac_metadata` | | 0 |

- The new rules add findings to 11 files and none to any FLAC, so FLAC legality has no false positives on the library's FLACs. No file has a frame failing its CRC, fewer than 10 frames, a duplicate Xing header, a first frame at another bitrate, a mismatched length indicator, or UTF-8 in a v2.3 tag, and those rules cost nothing there.
- Xing byte counts: 539 MP3s state one. 537 match the frames walked exactly. One is off by exactly one frame (the cut last frame, which the encoder counted). One is 182,841 bytes over: `Tom Santa - Rainfall`, which also carries a 0.2 MB APE tag and fails its LAME checksum, so something rewrote the file after encoding. That is the only `bad_info_header`. Because 99.6 percent match exactly, the check allows two frames of difference and reports beyond that. It is skipped when the frame count already disagrees or the last frame is cut short, since those are reported on their own.
- Trailing junk: of 7 files, 2 are a cut last frame (877 of 1,045 and 293 of 1,044 bytes), 1 is 461 zero bytes, and 4 are 2 to 126 stray bytes. None is among the 27 files Serato flags with `bcrt`, and the base rate is 4 percent, so the finding doesn't predict that flag. That fits Caution.
- Lyrics3: 3 files, none flagged by Serato. All three repair cleanly.
- Of the 11 files with new findings, one (`Tom Santa`) is flagged by Serato, and it already was by its APE tag.
- Repair run: 175 of 175 repairable files verified (up from 173: the 3 Lyrics3 files, one of which also has an APE tag), none failed, copies deleted.
- Scan-time cost is unchanged within noise (3.4 to 4.5 s for 1,151 files, against 3.6 s before). The CRC loop runs only on protected frames.

### Not done

- The Xing header's missing byte field, TagLib's trailing second ID3 chunks in WAV and AIFF, and the Rekordbox strictness question have no evidence that any importer refuses them, so they have no rules.

## Second round of prior art

A verifier read the remaining sources and the accepted items were added. `CHECKER_VERSION` stays at 2 (version 2 had not shipped).

- **Fixtures.** Lofty (MIT OR Apache-2.0, commit `0dad332`), TagLib (LGPL-2.1 or MPL-1.1, `f151d86`), and a copy of Mixxx's `free_mode_garbage.mp3` cut to 13,575 bytes (GPL-2.0-or-later, `1a79b8f`) are in `crates/audio/tests/fixtures/third_party/`, with a README for sources and licenses. `import_check/third_party.rs` records what the checker really reports for each, run once before locking the assertion. Where the verifier's reading of the code disagreed with the run, the run was checked: `mpeg-in-wave.wav` is **Wrong extension** (the WAV check treats format tag 0x55 as MP3 in a wrapper, by design), Lofty's `junk.mp3` has 417 zero bytes before the frames, which aren't reported as junk (only non-zero bytes are), and the Mixxx file needed cutting at a whole frame to come out clean after repair. `tests/import_check_fuzz.rs` runs the check over every fixture, fuzz crash and out-of-memory cases included, under five extensions, and fails if any takes 500 ms or panics. Allocation by a claimed size isn't measured, because the workspace forbids the unsafe code a counting allocator needs; `Source::read_up_to` never reads past the end of the file, and every capacity in the parsers comes from a byte or is capped.
- **Duplicate once-only FLAC blocks** (Lofty's strict mode and Symphonia's demuxer both refuse them, libFLAC doesn't): two STREAMINFO, SEEKTABLE, or VORBIS_COMMENT blocks are an **Unusual ID3 tag** (Caution), naming the block and the count. Lofty's `two_vorbis_comments.flac` triggers it.
- **`ambiguous_first_frame`** (Caution, label "Info frame may shift cues"). The first MP3 frame is an Info or Xing frame whose encoder slot is Lavf, Lavc, or empty. Traktor counts it as audio and Rekordbox skips it, so cues and grids sit about 26 ms apart between the apps (the dj-data-converter issue 3 write-up of the two apps' behaviour, corroborated by Mixxx pull request 2119; its author measured 6 percent of one library affected). **This is not an import refusal**, so it is a Caution, the label says "may shift cues", the detail says DJ apps still import the file, and the docs say so. There is no repair, since removing the frame changes the payload hash; the user's route is re-encoding with `-write_xing 0`. LAME's own frame gives no finding. On `local/`: 162 of 651 MP3s (25 percent), all written by FFmpeg (161 Info frames and 1 Xing frame, none with an empty slot), 6 of them among the 27 Serato flags, which is about the base rate. That is noisy for a warning, but it is only a cue-offset note and never counts toward "may not import", and a quarter of this library really is affected for anyone who uses both apps. Because it would bury the other findings, it is hidden unless the library setting `import_check.show_info_frame` is on (off by default; **Settings > Import check** in the app). The finding is always stored, so the setting takes effect without a rescan. Hidden findings are left out of the inspector, `show` (unless `--all-findings`), the sync preflight, and the scan's "with findings" count; `ls --import-issue` still lists them, since that asks for them by name.
- **Channel mode.** A stream that switches between mono and stereo (joint stereo, stereo, and dual channel count as one) is a **Stream changes format** finding. Nothing on `local/` does.
- **Serato M4A markers.** A small walker in `import_check/mp4.rs` (`moov` > `udta` > `meta` > `ilst` > `----` with `com.serato.dj` and `markers`) feeds the value to `serato.rs`: after the base64 and the wrapper, the payload must start `02 05` and be 6 + 19 per marker + 4 bytes long (one stray byte is allowed, as in the other Serato fields). It is **Damaged Serato data**, as for ID3 and FLAC. All 69 `.m4a` files on `local/` pass. Serato isn't known to refuse a file for this; the rule is consistency with the ID3 and FLAC ones, from the serato-tags docs (MIT) and the fixed length they describe.

### Findings from the verifier that were rejected

- Serato forum post that blames APE tags: a one-line guess with no analysis; the APE caution rests on our own 26 of 27 measurement.
- Mixxx issue 5927 (a Xing header disagreeing with the stream): speculation from 2011 about TagLib, with no file and no importer involved.
- Mixxx issue 7768 (Xing header without a byte count): a 2014 TagLib and Mixxx duration bug; the field is optional, and TagLib itself falls back to scanning frames.
- Traktor "ID3 tags could not be read" threads: no thread names a file-level cause (old Traktor tags, WaveLab stripping metadata).
- mp3check: its checks are the mp3val ones already ported; the only extra was channel-mode switching, taken as above.
- mpck (Checkmate): every check maps to one we have, and it has no fixtures.
- eyeD3: no test audio in the repository, and its LAME tag CRC offset is right only for MPEG-1 stereo; ours is computed per header.
- MediaInfo: one conformance check (a padding bit), which a cut last frame already covers.
- samples.ffmpeg.org: no license, and its defects are in the decoder, not the headers.
- Symphonia code: ideas only; the duplicate-block rule came from it and from Lofty, and nothing else was new.

## Not covered

- Damage inside the audio stays the integrity check's job. The import check resyncs past it instead of reporting it.
- M4A gets structural checks only (truncated atoms, a missing `moov`, fragmented files, codec). Serato's MP4 freeform atoms aren't validated.
- An empty `LIST` chunk could be repaired by dropping it and rewriting the RIFF size. That rewrites a header field rather than copying byte ranges, so it isn't offered yet.
