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
- Some findings can be fixed without touching the audio: a wrong extension, an ID3v2 tag in front of `fLaC`, junk between an MP3's tags and its first frame, and an MP3's APE tag. A repair writes a new file next to the original, built only from byte ranges of the original. It keeps the copy only if its audio payload hash (`blake3-payload-v1`) equals the original's and the check no longer reports the fixed issues. `create_new_via_temp` never replaces an existing file.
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

## Not covered

- Damage inside the audio stays the integrity check's job. The import check resyncs past it instead of reporting it.
- M4A gets structural checks only (truncated atoms, a missing `moov`, fragmented files, codec). Serato's MP4 freeform atoms aren't validated.
- An empty `LIST` chunk could be repaired by dropping it and rewriting the RIFF size. That rewrites a header field rather than copying byte ranges, so it isn't offered yet.
