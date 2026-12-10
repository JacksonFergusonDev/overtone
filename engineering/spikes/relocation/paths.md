# Path encoding for relocating converted tracks

Research for [Phase 6 step 8b](../../plans/metadata-and-conversion.md#step-8b-relocation-in-dj-apps), written December 10, 2026. It covers Serato, Traktor, and Rekordbox XML. Rekordbox `master.db` is covered elsewhere. No Rust code changed.

The case is narrow: Overtone converts `Track.wav` or `Track.aiff` to `Track.flac` in the same folder, so the volume and folder never change. Only the file name's extension, plus a few facts about the file's contents, change. That makes every app's job a small rewrite, as long as the new name is built from the old name's bytes and the app's own volume fields are copied, never rebuilt.

## Read this first

- Serato DJ 4 is not driven by `database V2` or the crates any more. On the development machine `Library/master.sqlite` is the authoritative store, and `database V2`, `neworder.pref`, and all 140 crates are an exported mirror: `root.sqlite` holds each file's size and MD5 (142 of 142 match the files on disk) and `dbv2_status.last_export_time` equals the mtime of `database V2` to the second. Rewriting only the legacy files is a bet that Serato 4 re-imports them. The existing decision doc says "appears to", and nothing here proves it. The relocation design for Serato needs a throwaway-library test before any code (see [Serato 4](#serato-dj-4-mastersqlite-is-the-real-store)).
- Every Serato path on this machine is volume-relative with no leading slash, byte-identical between `database V2` (`pfil`), crates (`ptrk`), and `master.sqlite` (`asset.portable_id`), and in the exact Unicode form and case the file system reports. Nothing here uses an external drive, so the external layout is still unconfirmed by bytes.
- `database V2` stores the file type, size, bitrate, sample rate, and file mtime next to the path. A path-only rewrite leaves a `wave` or `aiff` type and the old size on a `.flac` file.
- Traktor and Rekordbox XML need no volume change and no new IDs. Traktor needs one `FILE` edit plus every `PRIMARYKEY` that equals the old key. The Rekordbox XML Overtone writes already regenerates from the library on every export, with stable `TrackID`s, so it needs no relocation code at all once the library row points at the FLAC.

## What changes, per app

For all three apps the new name is the old name with the extension swapped on raw bytes (`Path::with_extension` keeps the stem's bytes). Never normalize it. Same folder, same volume.

| App | Where the path lives | Rewrite | Must stay the same | Basis |
|---|---|---|---|---|
| Serato `database V2` | `otrk/pfil` (UTF-16BE, volume-relative, no leading slash) in the `_Serato_` that owns the volume | `pfil`, `ttyp` (`wave` or `aiff` to `flac`), `tsiz`, `tbit`, `tsmp`, `ufsb`, `utme`. Review `tlen` | `tadd`, `uadd`, `utpc`, `ulbl`, `tbpm`, `tkey`, `bbgl`, `sbav` and the other flags | Confirmed on `local/` |
| Serato crates `Subcrates/*.crate` | `otrk/ptrk` (same string as `pfil`) | `ptrk` in place, same position in the crate. Fix the `otrk` and `ptrk` length prefixes | Everything else. An `otrk` holds only `ptrk` in all 10,228 sampled | Confirmed on `local/` |
| Serato smart crates `SmartCrates/*.scrate` | `otrk/ptrk` as a cache of the last match, and rules that can test `filename` (field 4) | Undetermined. Safest first cut: leave alone and report | Rules | Source only. `local/` has none |
| Serato 4 `master.sqlite` | `asset.portable_id` and `file_name` (row id and `container_asset` link by id) | See [Serato 4](#serato-dj-4-mastersqlite-is-the-real-store). Undecided | `asset.id`, `time_added`, `dj_play_count`, `color`, `is_beatgrid_locked` | Schema confirmed on `local/`. Writing untested |
| Serato file tags | Cues, loops, grid in the audio file | Step 8a copies them. Not a path matter | | Existing |
| Traktor `collection.nml` entry | `ENTRY/LOCATION @FILE` (VOLUME, VOLUMEID, DIR unchanged) | `FILE` only. In `INFO`: `FILESIZE` (KB), `BITRATE` (bps). Review `PLAYTIME` and `PLAYTIME_FLOAT` | `VOLUME`, `VOLUMEID`, `DIR`, `AUDIO_ID`, `FLAGS`, `IMPORT_DATE`, `CUE_V2`, `TEMPO`, `MUSICAL_KEY`, `STEMS` | Source and synthetic fixtures. No real NML here |
| Traktor playlists | Every `PRIMARYKEY KEY="VOLUME + DIR + FILE"` anywhere in `PLAYLISTS` | Each key equal to the old key becomes the new key. Do it across the whole file, not only playlists Overtone made | `TYPE="TRACK"`, `UUID`, `ENTRIES` | Source and fixtures |
| Rekordbox XML `TRACK` | `Location="file://localhost/..."` | `Location`, `Kind` (`FLAC File`), `Size`, `BitRate`. `SampleRate` and `TotalTime` only if they differ | `TrackID`. Playlists use `KeyType="0"` (the id), so no playlist edit | Source, repo code, and tests |

## Serato

### Format, as read from real data

`database V2` is a flat sequence of records: four ASCII tag bytes, a big-endian `u32` length, then the payload. The first letter of the tag sets the payload type: `t` and `p` are UTF-16BE text, `u` is a big-endian `u32`, `s` a `u16`, `b` one byte (0 or 1), `o` and `r` hold nested records (`serato-tags` `scripts/database_v2.py` L9-17, commit `26cbdf2`). The file is one `vrsn` followed by one `otrk` per track. The same container holds crates, where an `otrk` holds one `ptrk`.

Read from `local/serato/_Serato_/database V2` (confirmed on `local/`, 6,670 tracks):

| Field | Meaning | Real example (no track names) |
|---|---|---|
| `pfil` | Path, UTF-16BE, no leading slash | all 6,670 start with `Users/` |
| `ttyp` | File type string | `mp3` 4,117, `flac` 1,198, `quicktime` 941 (`.m4a` and `.mp4`), `wave` 358, `aiff` 55, `oggvorbis` 1 |
| `tlen` | Length as display text | `06:15.01` |
| `tsiz` | Size as display text | `17.2MB` |
| `tbit` | Bitrate as display text | `320.0kbps`, `1411.2kbps`, `1792.0kbps` (FLAC) |
| `tsmp` | Sample rate as display text | `44.1k`, `48.0k`, `96.0k` |
| `ufsb` | File size in bytes, `u32` | equals the file's size for 6,098 of 6,655 existing files |
| `utme` | File modified time, `u32` Unix seconds | equals the file's mtime for 6,330 of 6,655 |
| `uadd`, `tadd` | Date added | keep |
| `utpc` | Play count | keep |
| `ulbl` | Track color, `0xFFFFFF` when unset | keep |
| `sbav` | Batch analysis version (0 or 513) | keep |
| `bhrt` | Has read tags | keep |
| `bmis`, `bcrt`, `bbgl`, `bply`, `blop`, `bitu`, `bovc`, `biro`, `bwlb`, `bwll`, `buns`, `bkrk` | Flags | `bbgl` (beatgrid locked) is 0 on all 6,670 |

Only `vrsn`, `otrk`, `ttyp`, `pfil`, `tsng`, `tlen`, `tbit`, `tsmp`, `tbpm`, `tadd`, `uadd`, `tkey`, `bbgl`, `tart`, `utme`, and `bmis` are named in `serato-tags` (L19-44). The meanings of the rest are Overtone's own reading: for 6,634 tracks that appear in both stores, `ufsb`, `utme`, `uadd`, `utpc`, `ulbl`, `bmis`, `bcrt`, `bhrt`, `bbgl`, and `sbav` equal `master.sqlite`'s `file_size`, `time_modified`, `time_added`, `dj_play_count`, `color`, `is_missing`, `is_corrupt`, `has_read_tags`, `is_beatgrid_locked`, and `batch_analysis_version` for the same path, with no exception. The other flags (`bply`, `blop`, `bovc`, `biro`, `bwlb`, `bwll`, `buns`, `bkrk`) were not matched and are only guesses from their names. The 36 tracks with no `master.sqlite` row were presumably removed after the last export.

### What to rewrite

- `pfil` and every `ptrk`: new volume-relative path, no leading slash, UTF-16BE, in the form the file system reports (see [Unicode](#unicode-and-case)). Changing the extension from `.wav` (3 characters) to `.flac` (4) lengthens the payload by 2 bytes, `.aif` by 2, and `.aiff` by 0, so the `ptrk` and `otrk` length prefixes (and `pfil` and `otrk` in `database V2`) must be recomputed. Overtone's `CrateFile::parse` and `to_bytes` already round-trip these files losslessly (`crates/sync-serato/src/codec.rs`), but there is no in-place replace method, only `set_track_records`.
- Crate membership is by path string alone: crates hold no ids. Rename the `ptrk` where it is, so the track keeps its place in the crate.
- Overtone's own `Overtone%%*.crate` files rebuild from the library on the next sync (`plan.rs` L385-430 keeps records matched by `path_key` and replaces the rest), so they need no special handling once the library row has the new path. User crates and `database V2` are new territory.
- Leave `History/Sessions/*.session` alone. 120 of 122 sessions contain UTF-16BE `Users/` paths, and they are a record of what was played.
- `neworder.pref` lists crate names, not tracks (see `neworder.rs`), so it is untouched.

### Fields that depend on the file type or size

Update together with `pfil`, because they describe the file Serato scanned:

- `ttyp`: `wave` and `aiff` become `flac`. The mapping seen on real data is by extension: `.wav` to `wave`, `.aif` and `.aiff` to `aiff`, `.flac` to `flac`, `.mp3` to `mp3`, `.m4a` and `.mp4` to `quicktime`, `.ogg` to `oggvorbis`. The `flac` value is confirmed by 1,198 real FLAC tracks.
- `ufsb` (bytes) and `tsiz` (text such as `17.2MB`). The text rounds to one decimal in MB. `master.sqlite` stores `file_size` in bytes.
- `tbit` and `tsmp`: for FLAC the real values are text such as `1792.0kbps` and `44.1k`. The FLAC bitrate is the file's own average, not the WAV's, so a stale `1411.2kbps` is wrong for a FLAC.
- `utme`: the file's mtime. The new FLAC has a new one.
- `tlen`: a display string with centiseconds. A lossless conversion should keep the frame count, so this normally stays. Recompute from the FLAC's sample count if the converter reports a different length.

What happens when these are stale or the path is new is undetermined. The 557 of 6,655 existing files whose `ufsb` no longer matches the file (and 316 whose `utme` is older than the file) show that Serato tolerates stale values for a while, but that is a copy of the library taken after tag edits, not a test. Whether Serato re-reads tags, re-analyzes, or marks the track lost when `ufsb` or `ttyp` disagrees with the file needs a human check. If the path is new, Serato will not find an asset for it and will treat it as a new track: `analysis_flags` is `793` for 8,095 of 22,060 assets and shows nothing about which bits mean what, so whether the new track gets re-analyzed also needs a check. Beatgrid-locked tracks (`bbgl` = 1, 6 in `master.sqlite`, 0 in `database V2`) must keep the flag.

### Serato DJ 4: `master.sqlite` is the real store

This is what `local/serato/Library/master.sqlite` shows (opened read-only with `immutable=1`, confirmed on `local/`):

- `asset` holds one row per track: `portable_id` (the volume-relative path, no leading slash, not NULL), `file_name`, `file_size`, `file_bit_rate`, `file_sample_rate`, `type`, `format` (`flac`, `mp3`, `m4a`, `wav`, `aiff`, `ogg`, `mp4`, `streaming`), `is_missing`, `analysis_flags`, and more. A unique index is `(location_id, portable_id COLLATE NOCASE)`, so Serato itself treats paths as case-insensitive.
- `location` has four rows, all with `path` NULL. Location 2 holds the 6,670 home-volume tracks, whose `portable_id` values equal the `pfil` values. Location 4 holds 14,729 streaming assets (`streaming:/` prefix) and location 6 holds 661 assets whose `portable_id` starts `Contents/`. None starts with a slash.
- Crate membership is by id: `container_asset.asset_id` and `space_asset`. History keeps its own copy of the path (`history_entry.portable_id`). Updating an `asset` row in place would keep crate membership, the way Rekordbox's `djmdContent` would.
- `root.sqlite` has `last_seen_dbv2_library(filename, size, md5_hash)` for `database V2`, `neworder.pref`, and each crate, and `dbv2_status` (`last_import_time` November 18, `last_export_time` November 21, matching the mtime of `database V2`). The recorded size and MD5 match every file. This is what a re-import check would compare, and it is why legacy edits might be noticed, but no behavior was observed.
- `master.sqlite` has triggers (`after_asset_update` recalculates normalized columns, `on_asset_delete` writes to `removed_asset` and `updated_location`) and a revision counter on `location`. A raw SQL write bypasses whatever sync Serato does on `updated_location`.

Options for the relocation design, none tested:

1. Rewrite the legacy files only and let Serato 4 re-import. It may add a new asset for the new path and leave the old one behind as missing, losing nothing but leaving duplicates.
2. Update `master.sqlite` rows in place with Serato closed, through the guarded verified-copy writer used for Rekordbox. This keeps crate links, but today's decision says Overtone never touches either SQLite file, and the triggers and `updated_location` bookkeeping have not been reverse engineered.
3. Do both (the DJ's data and the mirror agree).
4. Leave Serato to its own Relocate Lost Files tool and give the DJ a list.

A throwaway Serato library test comes first (see the [human checks](#human-checks-to-add-later)).

### Volumes and `_Serato_` ownership

From the existing decision doc and the code (`paths.rs` L1-60), not from real data: boot volume files belong to `~/Music/_Serato_` with `ptrk` equal to the absolute path minus the leading slash, and files under `/Volumes/<Drive>` belong to `/Volumes/<Drive>/_Serato_` with `ptrk` relative to the drive root, with no `Volumes/<Drive>` prefix. No external drive was mounted (`/Volumes` holds only the `Macintosh HD` symlink to `/`, and no `_Serato_` folder exists under it), and every one of the 6,670 `pfil` and 10,228 `ptrk` values begins `Users/` (the 7,331 non-streaming `portable_id` values begin `Users/` or `Contents/`, none with a slash). So the external layout is source knowledge only and is flagged as unverified in the existing doc too. `serato-tags` says nothing on volumes (a grep for `volume`, `relative`, and `pfil` in its docs finds nothing).

For this feature the owner never changes, because the FLAC lands beside the source. Relocation needs only to find the `_Serato_` that already holds the old path and edit it there. Edit all of: that folder's `database V2`, its `Subcrates`, and (once decided) `master.sqlite`'s matching `location`. A crate that exists in the home `_Serato_` may list tracks from other drives. This is also the way the existing doc reads it, but it is unverified.

## Traktor

### Format

Facts from the repo's fixtures (`crates/sync-traktor/tests/fixtures/collection-tp4.nml`, synthetic) and `crates/sync-traktor/src/key.rs` (L1-130):

- `ENTRY/LOCATION` has `DIR`, `FILE`, `VOLUME`, `VOLUMEID`. On the startup disk, `VOLUME` and `VOLUMEID` are both the disk name (`Macintosh HD`). An external drive in the fixture has `VOLUME="Gig"` and `VOLUMEID="5f3a9c21"`, which is invented, because no real collection was available.
- `DIR` replaces each `/` with `/:` and starts and ends with `/:`, for example `/:Users/:dj/:Music/:`. `FILE` is the plain name. A key is `VOLUME + DIR + FILE`, for example `Macintosh HD/:Users/:dj/:Music/:a.mp3`. Playlists refer to tracks only by this key in `PLAYLIST/ENTRY/PRIMARYKEY[@TYPE="TRACK"][@KEY]`, and stem files use `TYPE="STEM"`.
- `INFO` has `BITRATE` in bits per second (`320000`), `PLAYTIME` in whole seconds, `PLAYTIME_FLOAT`, `FILESIZE`, `FLAGS`, `IMPORT_DATE`. The fixtures carry `FILESIZE="8000"` for a file with no size. The unit is not stated in the fixtures. `Traktor-NML-to-Rekordbox-XML` `rekord_to_nml.py` L98 (commit `e1fbccb`) has a commented line `int(float(filesize) / 1024)`, which implies kilobytes. Treat KB as source-read only.
- `ENTRY` has `AUDIO_ID`, `MODIFIED_DATE`, `MODIFIED_TIME`. `AUDIO_ID` looks like an audio fingerprint, so a lossless conversion should not need to change it. Not verified.

### What to rewrite

- `LOCATION @FILE` and nothing else in `LOCATION`. Never rebuild `VOLUME` or `VOLUMEID`. Copy them as found. This avoids needing to know the external format at all, which none of the three sources confirms (see [gaps](#gaps-in-overtones-current-path-code)).
- Every `PRIMARYKEY @KEY` in the file equal to the old key. Traktor playlists, history, and `$ROOT` folders all use the same element, and Overtone's own splice only knows the Overtone folder, so this needs a new patch mode over many spans, not the existing single-folder splice (`patch.rs` L1-111).
- `INFO @FILESIZE` and `@BITRATE` (and `PLAYTIME` fields if the duration moved).
- Keep `CUE_V2`, `TEMPO`, `GRID`, `MUSICAL_KEY`, `LOUDNESS`, `STEMS`, `MODIFICATION_INFO`. Cues and grids are tied to the entry, not the path, which is why the entry must be edited in place and never re-added.
- The NI community report that Traktor beatgrids drift on FLAC (cited in the plan) is not a path matter and stays a manual by-ear check. Traktor also stores analysis inside some files (`TRAKTOR4` ID3 `PRIV`, RIFF `NITR`, per the decision doc). What it does for FLAC is undetermined here.

The patcher must keep the project rules: refuse while Traktor runs, back up first, no `serde` round trip, and a verifier that every byte outside the touched spans is unchanged. The current `verify` checks that everything outside the Overtone folder is identical, which would reject this change, so it needs a second mode that allows exactly the listed spans.

## Rekordbox XML

Overtone's XML export writes a `TRACK` with `TrackID` (Overtone's own track id), `Kind`, `Size`, `BitRate`, `SampleRate`, `TotalTime`, and `Location`, and playlists refer to tracks with `KeyType="0"` and `Key=<TrackID>` (`crates/sync-rekordbox/src/xml_write.rs` L68-103 and L129; `crates/core/src/sync.rs` L196-240 and L240-275). The format notes in pyrekordbox (`docs/source/formats/xml.md` L103 and L310-313, commit `50b4604`) say `Location` is essential and `KeyType` is `0` (Track ID) or `1` (Location).

So there is nothing to rewrite in a file on disk. Overtone does not edit an XML in place: it regenerates the whole file from the library, so after the library row points at the `.flac` (new `Kind`, `Size`, `BitRate`, `Location`) the next export is correct and `TrackID`s stay the same. The one step is to re-export after relocation and note that a file exported before is stale. There are no cues or grids in Overtone's XML (`TEMPO` and `POSITION_MARK` are never written), so nothing needs to stay linked. The XML is a plain import: Rekordbox makes its own collection rows from it, so the XML cannot relocate tracks already in Rekordbox. That is `master.db`.

`Kind` for FLAC is `FLAC File` in Overtone. Real Rekordbox writes the string in the app's language (the pyrekordbox tutorial has `Kind="Mp3-Datei "` with a trailing space, `docs/source/tutorial/xml.md` L24). Whether Rekordbox cares about the string on import is not determined.

## Unicode and case

Confirmed on `local/`:

- `database V2`: 6,582 of 6,670 `pfil` are ASCII-only, 84 are NFC, 4 are NFD, none are mixed. All 88 non-ASCII paths exist on disk and every segment's spelling equals the directory listing byte for byte. No path differs in form from the file system.
- Crates: 10,228 `ptrk`, of which 10,120 are ASCII, 101 NFC, 7 NFD. Of 6,408 distinct paths, every one is a byte-identical string in `database V2`. None is in a crate and missing from `database V2`. 262 `database V2` tracks are in no crate.
- Case: all 6,394 existing distinct crate paths and all 6,655 existing `pfil` match the file system's case exactly. The disk is APFS, case-insensitive (`diskutil info /` reports `APFS` without "Case-sensitive").

So Serato stores whatever form the file system returned. APFS does not normalize, it keeps the creating program's form and compares ignoring normalization, so an NFD name and an NFC name look up the same file. The relocation consequences:

- Build the new name from the old name's bytes. Do not run any normalization.
- Compare old and new keys with NFC-insensitive equality, and also case-insensitively. For Serato, `path_key` and `same_path` fold NFC only (`paths.rs` L66-77), while Serato's own index is `NOCASE`. A relocation that compares old paths to find the crate entries would miss an entry written in a different case. Real data has none, so this is a robustness point, not a bug seen.
- Traktor: Overtone's key matching is NFC-insensitive and returns "the collection's own spelling" (`scan.rs` L31-33, L54-57), which is the right thing. For the patch, replace the `FILE` value with the old value plus the new extension, in the collection's spelling. The form Traktor itself writes is undetermined, and so is its case behavior.
- Rekordbox: `location_uri` encodes raw bytes with no normalization (`uri.rs` L1-45, test `keeps_nfc_and_nfd_distinct`), and decoding is the inverse. What Rekordbox expects is undetermined.

## External volumes

| App | Layout | Source |
|---|---|---|
| Serato | `/Volumes/<Drive>/_Serato_` owns files on that drive. `ptrk` and `pfil` relative to the drive root. Boot files in `~/Music/_Serato_` | Overtone `paths.rs` and the decision doc. Unverified by bytes. Serato 4's `location.path` is NULL for all four locations here, so how it records a drive is unknown |
| Traktor | `VOLUME` = drive name. `DIR` relative to the drive. `VOLUMEID` is an id Traktor chooses | Overtone `key.rs` L1-14 (survey). Neither converter confirms it, see below |
| Rekordbox XML | The plain absolute path in `Location` (`file://localhost/Volumes/<Drive>/...`). No separate volume field | Overtone code and tests. dj-data-converter only models Windows drive letters |

The two converters model Windows drive letters only: dj-data-converter's `url->location` and `location->url` use `VOLUME` only when it matches `[A-Z]:` (`src/converter/traktor/location.clj` L39-48 and L64-74, `src/converter/str.clj` L32-38, commit `a0edb2e`), and `Traktor-NML-to-Rekordbox-XML` hard-codes `Macintosh HD` and sets `VOLUMEID` to the same string (`utils.py` L112-160, `rekord_to_nml.py` L68-74, commit `e1fbccb`; there is a `TODO fix here for Windows`). Neither supports an external macOS volume.

## Gaps in Overtone's current path code

1. Serato, `/Volumes/Macintosh HD`: the boot disk appears as `/Volumes/Macintosh HD`, a symlink to `/` (seen in `/Volumes` here). `serato_dir_for` (`paths.rs` L29-42) sends a path through it to `/Volumes/Macintosh HD/_Serato_` with a relative `ptrk`, not to `~/Music/_Serato_` with a `Users/...` string. Traktor handles this by luck, because `volume_for` returns the same name as the startup volume. Resolve the symlink or `/System/Volumes/Data` before choosing the `_Serato_` folder. Follow-up (December 10, 2026): it can't arrive this way today, because the scanner canonicalizes every root and file (`crates/core/src/scan/walk.rs`), which resolves the symlink. `serato_dir_for` now also treats any `/Volumes/<Name>` that resolves to `/` as the boot volume, so it doesn't depend on that.
2. Serato, boot paths outside `/Users`: anything not under `/Volumes` is placed in `~/Music/_Serato_`, which is the rule everything on this machine follows (all under `Users/`). Whether Serato does the same for something like `/opt/audio` is unverified.
3. Serato, case: `path_key` and `same_path` fold only NFC (`paths.rs` L66-77). Serato 4's own unique index is `NOCASE` and APFS is case-insensitive. The in-place relocation should compare with `casefold` after NFC (the other direction is unsafe: never write a different case).
4. Serato, no tools: the codec has no in-place `ptrk` replace and nothing reads or writes `database V2` beyond `read_database_v2` (path, BPM, key only). `library.rs` L84-118 reads `location.path` then `portable_id`, and assumes a non-empty `location.path` is a volume root, which has not been checked for an external drive.
5. Traktor, the colon rule: `encode_name` turns a literal `:` into `//` (`key.rs` L19-24, L45-52). The only support in the repo is its own survey and a synthetic fixture. Neither converter escapes colons (dj-data-converter's `nml-dir-regex` is `(?:/:.+)*/:` and it never rewrites `:`). A mistake here puts the wrong key in every playlist. Relocation avoids it by changing only the extension of the existing `FILE` text, but the colon case needs a check in the real Traktor (a file with a `:` in its name).
6. Traktor, volumes: `volume_for` and `traktor_key` build `VOLUME` from the folder under `/Volumes`, and `startup_volume` is a guess (most common volume under `/Users/:`). Fine for matching, but a patcher must never construct `VOLUME` or `VOLUMEID`, only copy.
7. Traktor, single-purpose splice: `patch` and `verify` handle only the Overtone folder (see above).
8. Rekordbox XML, encoding: `location_uri` percent-encodes everything but `A-Za-z0-9-._~/`. The dj-data-converter fixture leaves parentheses and similar characters literal (`test-resources/rekordbox.xml` L5: `Whatever%20You%20Do%20(Instrumental)`), and Rekordbox's own exports probably do as well. Both forms decode to the same path, but whether Rekordbox accepts `%28` is unverified. The decoder (`location_from_uri`) does not treat `+` specially, which is correct for paths.
9. Rekordbox XML, `Kind`: English strings only (see above). Low risk.

None of these is a bug confirmed on real data. Items 1, 3, and 5 are the ones most likely to hurt.

## Unknowns

- How Serato 4 reacts to externally edited `database V2` and crates (re-import, ignore, or overwrite from `master.sqlite`).
- What Serato does when `ttyp`, `ufsb`, or `utme` disagree with the file.
- Whether Serato re-analyzes a track at a new path and what each `analysis_flags` bit means.
- The external-drive layout in every Serato store, and the owner when a crate spans drives.
- Whether `.scrate` cached tracks or `filename` rules are re-evaluated on load.
- Anything in a real Traktor collection: the colon rule, the external `VOLUME` and `VOLUMEID`, `FILESIZE`'s unit, what `AUDIO_ID` hashes, and FLAC beatgrid handling.
- What Rekordbox does with a `Location` that has parentheses encoded.

## Human checks to add later

For `engineering/manual-verification.md`, all with a throwaway library or a spare macOS user, never the real one:

- [ ] Serato DJ 4, throwaway library, one WAV with a hot cue and a crate entry: convert it, rewrite only `database V2` and the crate, start Serato. Record whether the FLAC appears, whether the old row stays as missing, whether the crate entry keeps its place, and whether cues and grid load from the file.
- [ ] Same test without editing the mirror files, to see what Serato does with a new file beside a missing one, and whether Relocate Lost Files can match `x.wav` to `x.flac`.
- [ ] Same test with `database V2` edited and `root.sqlite`'s `last_seen_dbv2_library` untouched, then with `master.sqlite` edited in place (Serato closed), to choose between the options above. Check that Serato does not revert the edit on quit.
- [ ] Serato: after a path-only rewrite versus a rewrite that also updates `ttyp`, `ufsb`, `tsiz`, `tbit`, `tsmp`, `utme`, check by ear and by the analysis state whether the track is re-analyzed, loses its beatgrid lock, or shows a wrong bitrate.
- [ ] Serato with an external drive: record which `_Serato_` folder and which `pfil` and `ptrk` string it writes for a file on the drive, with a crate that holds both home and drive tracks. Check the `/Volumes/Macintosh HD` symlink case in the same test.
- [ ] Serato: a name in NFD form (accent typed on a Mac keyboard) and one in different case. Confirm the rewritten `ptrk` still resolves.
- [ ] Serato smart crates: a smart crate with a `filename contains .wav` rule and one with a tracks cache, before and after the rewrite.
- [ ] Traktor, throwaway collection: convert one track in two playlists and a history, patch `FILE` and every `PRIMARYKEY`, open Traktor. Check the track keeps its cues and beatgrid and both playlist entries, by ear that the grid has not drifted on the FLAC, and that `FILESIZE` and `BITRATE` are what Traktor writes after its own re-analysis.
- [ ] Traktor: a file with `:` in its name and a track on an external drive. Record the real `DIR`, `FILE`, `VOLUME`, `VOLUMEID`, and key strings.
- [ ] Rekordbox XML: export after a conversion and check the track in the `rekordbox xml` view has `Kind` FLAC, plays, and keeps its playlist. Include a title with parentheses and an ampersand, and an NFD name.

## Appendix: tables for later cross-app work

Brief, not yet ported. Numbers are as the sources give them, not checked against the apps.

**Cue types.** dj-data-converter maps a Traktor `CUE_V2 @TYPE` to a marker kind: `0` cue, `1` fade-in, `2` fade-out, `3` load, `4` grid, `5` loop (`src/converter/traktor/cue.clj` L17-24). `HOTCUE` is `-1` (not a hot cue) or `0` to `7` (L30-31). Rekordbox `POSITION_MARK @Type` has only `0` (cue) and `4` (loop), and `Num` `-1` means a memory cue, `0` to `7` a hot cue (`rekordbox/position_mark.clj` L14-23, L57-60). Everything that is not a loop becomes `Type="0"`. Traktor `START` and `LEN` are milliseconds, Rekordbox `Start` and `End` seconds, and `End` only for loops.

**Cue colors.** dj-data-converter gives Rekordbox cues fixed colors by marker kind (`position_mark.clj` L73-84): cue green `40,226,20`, fade-in and fade-out pink `222,68,207`, load yellow `195,175,4`, grid white `255,255,255`, loop orange `255,140,0`. Memory cues carry no color. `Traktor-NML-to-Rekordbox-XML` has a 16-color Rekordbox palette (`consts.py` L71-90: pink `222,68,207`, orchidea `180,50,255`, violet `170,114,255`, mauve `100,115,255`, blue `48,90,255`, sky `80,180,255`, cyan `0,224,255`, turquoise `31,163,146`, celadon `16,177,118`, green `40,226,20`, lime `165,225,22`, kaki `180,190,4`, yellow `195,175,4`, orange `224,100,27`, red `230,40,40`, magenta `255,18,123`) and a nearest-color rule from RGB to a Traktor cue type (L93-113). Its track colors map Rekordbox RGB to Traktor `COLOR` numbers 1 to 7: red, orange, yellow, green, blue, purple, pink (L7-15).

**Keys.** dj-data-converter has no key table. `Traktor-NML-to-Rekordbox-XML` maps Rekordbox `Tonality` to Traktor `MUSICAL_KEY @VALUE`: 0 to 11 is C, Db, D, Eb, E, F, Gb, G, Ab, A, Bb, B, and 12 to 23 is the same twelve in minor (`consts.py` L17-42). It also maps `VALUE` to an Open Key code, but the table is marked uncertain by its own comment ("you would need to check others", L44-68) and Overtone's own `key.rs` reading of `MUSICAL_KEY` already follows the NI format, so do not port that second table.

## Port notes

Nothing has been ported yet. When tables or code are, add these to `THIRD-PARTY-NOTICES.md`, each with the MIT text:

- `digital-dj-tools/dj-data-converter`, MIT, "Copyright (c) 2018 digital-dj-tools": for the cue type table, the Rekordbox cue colors, and any `DIR` and `Location` handling written from its logic. The task is to port tables, not Clojure code.
- `Segolene-Albouy/Traktor-NML-to-Rekordbox-XML`, MIT, "Copyright (c) 2023 Ségolène Albouy": for the palette, the track-color map, and the `MUSICAL_KEY` table.
- `Holzhaus/serato-tags`: already credited, but the existing entry describes the tag crate. If `crates/sync-serato` writes `database V2` fields, extend it to say the field names (`ttyp`, `pfil`, `tlen`, `tbit`, `tsmp`, `utme`, `bbgl`, `bmis`, and the type-letter rule) come from `scripts/database_v2.py` (MIT). The docs there are CC BY-SA 4.0 and nothing from them is copied.
- `pyrekordbox`, MIT, "Copyright (c) 2022-2025, Dylan Jones", only if text from its XML format notes is reused. This document cites it and takes no code.
- The field mapping between `database V2` and `master.sqlite`, and the numbers above, are Overtone's own findings from `local/` and need no credit.

## Sources

- Overtone at `1824cec`: `crates/sync-serato/src/paths.rs`, `plan.rs`, `codec.rs`, `library.rs`; `crates/sync-traktor/src/key.rs`, `scan.rs`, `patch.rs`; `crates/sync-rekordbox/src/uri.rs`, `xml_write.rs`; `crates/core/src/sync.rs`; `engineering/decisions/dj-software-sync.md`.
- `digital-dj-tools/dj-data-converter` at `a0edb2e` (MIT).
- `Segolene-Albouy/Traktor-NML-to-Rekordbox-XML` at `e1fbccb` (MIT).
- `Holzhaus/serato-tags` at `26cbdf2` (scripts MIT, docs CC BY-SA 4.0).
- `pyrekordbox` at `50b4604` (MIT), documentation only.
- Real data: `local/serato/_Serato_/database V2`, `Subcrates/*.crate`, `History/Sessions`, and `local/serato/Library/master.sqlite` and `root.sqlite` (opened read-only with `immutable=1`). Read with throwaway scripts kept outside the repository. Counts and patterns only, no track names recorded.
