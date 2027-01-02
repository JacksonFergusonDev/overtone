# DJ software sync: Serato, Rekordbox, and Traktor Rust ecosystems

Decided November 26, 2026. This records our evaluation of the Rust crate ecosystems for Serato DJ, Pioneer/AlphaTheta Rekordbox, and Native Instruments Traktor Pro, and the exact integration strategy chosen for each platform.

## Summary of decisions

| Platform | Target format(s) | Crate decision | Integration strategy |
| --- | --- | --- | --- |
| **Serato DJ** | `_Serato_/Subcrates/*.crate` (and future read-only Serato 4 `master.sqlite`) | **Custom ~50 to 100 LOC TLV reader/writer** (do not depend on `triseratops` for crates) | Write `.crate` files directly; let Serato auto-import referenced tracks on launch; never mutate `database V2`. |
| **Rekordbox 6/7** | `rekordbox.xml` first, then `master.db` (SQLCipher) | **`rbox`** (`0.3.1`, `GPL-3.0-only`) | Phase 3: write `rekordbox.xml` via `rbox_xml` (pure Rust, zero DB risk). Phase 5: guarded `master.db` sync via `rbox-masterdb` with process check and automatic pre-write backups. |
| **Traktor Pro 3/4** | `collection.nml` | **Custom ~300 to 500 LOC streaming patcher** on `quick-xml` (no usable crates.io crate) | Stream all XML events unchanged and patch only targeted `<ENTRY>` and `<PLAYLISTS>` nodes; never use `serde` full struct roundtripping. |

---

## 1. Serato DJ (`crates/sync-serato`)

### Ecosystem evaluation

- **`triseratops`** (`Holzhaus/triseratops`, `v0.0.3`, released Nov 2023, `MPL-2.0`): the only real Serato crate published on crates.io. Crucially, its `library` module (`.crate` subcrates and `database V2`) is **read-only**, explicitly marked unstable, tested against only a single 4-track fixture, and has no Smart Crate (`.scrate`) or Serato DJ 4.x `master.sqlite` support. Its embedded audio tag module (`Markers_`, `Markers2`, `BeatGrid`, `Autotags`, `Analysis`, `Overview`) supports read/write roundtripping across ID3, FLAC, and MP4 (paired with `id3` or `lofty`), but has 5 open real-world parsing bugs filed Sept 2026 (`#42` to `#46`: base64 `=`/`==` padding, newline-terminated `Markers2`, omitted trailing `BeatGrid` footer bytes, and 0-marker beatgrids) and no crates.io release since Nov 2023. Mixxx itself does not use `triseratops` in production.
- **`seratodj`** (`v0.0.0`, Jan 2021): obsolete placeholder before rename to `triseratops`.
- **Unpublished GitHub references:** `chrisle/serato-connect-rs` (read-only, useful reference for Serato DJ 4.x `master.sqlite` schemas); `CurePortal/Cueit` (writes Serato `GEOB` cue frames directly via `id3` without `triseratops`).

### Chosen strategy

- **Roll a custom zero-dependency `.crate` binary reader/writer.** The `.crate` format is a minimal stream of big-endian TLV records (`[4-byte ASCII tag][u32 BE length][payload]`):
  1. `vrsn`: UTF-16BE string `"1.0/Serato ScratchLive Crate"` (no BOM).
  2. One `otrk` container record per track, wrapping a `ptrk` record containing the **volume-relative** track path encoded as UTF-16BE (for example `Users/name/Music/Track.flac` on the macOS root volume, or `Music/Track.flac` on an external drive, omitting the leading `/` or `/Volumes/<DriveName>/`).
  3. Optional UI column/sort records (`ovct`/`tvcn`/`tvcw`, `osrt`/`brev`), preserved when reading/updating existing crates.
- **Subcrate nesting** is encoded directly in the filename inside `_Serato_/Subcrates/` using `%%` as the separator (for example `Dubs%%Deep.crate`).
- **Avoid writing `database V2`.** Serato reads `.crate` files and imports referenced tracks automatically on launch. Writing `database V2` risks schema drift across undocumented fields and is legacy as Serato DJ 4.x moves its primary store to plaintext SQLite (`~/Library/Application Support/Serato/Library/master.sqlite` on macOS).
- **Backup before overwrite:** snapshot any existing `.crate` files managed by Overtone before writing via temporary file + atomic rename.
- **Reading cues, loops, and beatgrids is done** (see [below](#reading-cues-loops-and-beatgrids-november-30-2026)), with a read-only parser of our own rather than `triseratops`.
- **Deferred:** if Overtone later needs to *edit* Serato cues/loops/beatgrids inside audio files, either fork `triseratops` (patching issues `#42` to `#46`) or write targeted `GEOB` encoders over the splicer in `overtone_audio::tags`. The reader's types are the starting point for the encoders, and its tests show what a write must preserve.

### Format notes from real crates (November 26, 2026)

Checked against 140 real crates (10,228 tracks) from Serato DJ 4. These correct and extend the notes above.

- **`osrt` and `ovct` are always written.** Serato puts a `vrsn` record, then one `osrt` (sort column `tvcn` and reverse flag `brev`), then 7 to 10 `ovct` column records (`tvcn` name, `tvcw` width as a decimal string), then the `otrk` tracks. 138 of 140 sampled crates have an `osrt`; new crates should include one. `CrateFile::new()` writes the eight standard columns with width `0` (automatic), as 105 of 140 crates do.
- **`ptrk` is the on-disk Unicode form.** Serato stores the file name exactly as the file system returns it. 7 sampled paths are NFD-only and 101 are NFC-only. Overtone never normalizes a `ptrk` it writes, and compares paths with NFC-insensitive equality.
- **Files tile exactly.** No magic number, padding, or checksum, so parsing is strict: any length that overruns its container is an error, and unknown tags are preserved so parse then serialize returns the original bytes (verified for all 140 crates and `neworder.pref`).
- **One `_Serato_` folder per volume.** Boot volume files belong to `~/Music/_Serato_` with `ptrk` equal to the absolute path minus the leading `/`. Files under `/Volumes/<Name>` belong to that volume's `_Serato_` with `ptrk` relative to the volume root. The external volume layout is unverified by bytes. A volume that is not mounted is skipped with a warning. A volume from this library's own successful sync history whose tracks have all left their vibes loses its Overtone crates; Overtone never scans mounted drives for crates to remove.
- **Owned namespace.** Overtone manages crates only under one top-level crate (default `Overtone`), such as `Overtone%%Dubs%%Deep.crate`, and writes every parent in the chain. It never touches crates outside that namespace. Existing files are updated by replacing only the `otrk` list, so `osrt`, `ovct`, and unknown records survive.
- **Serato DJ 4 context.** Serato 4 keeps its authoritative library in `Library/master.sqlite` and treats `.crate` files and `neworder.pref` as an exported mirror. It records each legacy file's size and MD5 in `last_seen_dbv2_library` (in `root.sqlite`) and appears to re-import files whose hash differs when it starts. Overtone does not touch either SQLite file. Serato DJ Pro 5.0.0 keeps externally written crates ([below](#what-serato-dj-pro-500-does-with-written-crates-december-31-2026)); Serato 4 is untested.
- **Serato must be closed.** `apply` refuses to write while a process runs from a `Serato DJ*.app` bundle (ignoring `seratodj-monitor` helpers). A sync checks again before each volume's folder, and a folder that fails does not stop the others.
- **`neworder.pref`** is UTF-16BE with `\n` line breaks and lists crates depth-first, parents before children. New crates go after their parent's subtree. Overtone does not create the file when it is missing.

### What Serato DJ Pro 5.0.0 does with written crates (December 31, 2026)

Tested on macOS with a throwaway library and generated tracks. Serato 3 and 4, external drives and **Rescan ID3 Tags** were not tested.

- **Written crates are kept.** Crates written while Serato is closed are imported at launch and survive later launches. New tracks are listed by file name until they are loaded or analyzed. Reordering, adding and removing tracks, adding a crate, and deleting a crate file all take effect at the next launch.
- **Custom order is `osrt` with `tvcn` = `#` and `brev` = 0.** The `otrk` order is then the order shown.
- **The sort is read only when Serato first sees a crate.** Changing it in an existing crate doesn't change the view. Deleting the crate for one launch and writing it again with `#` does. So Overtone writes `#` only in new crates for blocks (`CrateFile::new_ordered`), and leaves the sort of existing crates alone.
- **A repeated track is dropped** on import, and Serato rewrites the file without it. Overtone exports the first one only, so that the next plan doesn't see a difference.
- **A new order made in Serato is written back** to the `.crate`. For a block's crate, Overtone records what it last wrote (`serato_block_crates`), and when the file holds the same tracks in another order, the sync leaves it alone until you [take that order or replace it](../../docs/blocks.md#reorder-a-block-in-serato). For other crates with an order, Overtone's wins at the next sync, and the preview lists it as a new order.
- **`neworder.pref` sets the crate order** when crates are in custom sort. A crate without an entry goes first among its siblings.
- **`Serato Markers2` cues written from outside show when the track is loaded.** A `Serato Markers_` tag overrides their position and color and hides added ones, so a cue writer has to remove or update it. Pads show about 10 characters of a cue's name. A changed Comment also shows on load.

### Reading cues, loops, and beatgrids (November 30, 2026)

`overtone_sync_serato::tags` (`crates/sync-serato/src/tags/`) reads `Serato Markers2` (hot cues with names and colors, saved loops, track color, BPM lock, Flip summaries), the legacy `Serato Markers_` table, and `Serato BeatGrid` from MP3, FLAC, WAV, AIFF, and MP4 files. It never writes. `read_serato_tags(path)` returns a `SeratoTags` value, and each tag decodes on its own, so a damaged BeatGrid is reported in `issues` without hiding good cues. `overtone-cli show <track>` prints a one-line summary, and `--json` includes the full value. Ogg Vorbis isn't read (Overtone doesn't import it).

- **Why not `triseratops`.** It is MPL-2.0 and its real-world bugs (`#42` to `#46`) are still open. A reader of our own needs no tag library and handles those cases directly.

- **Where the bytes come from.** The reader finds the data itself instead of using `overtone_audio::tags::raw`, whose walkers refuse any file they can't account for byte by byte (they guard writes, and refuse about one file in ten). The reader accepts unsynchronised and truncated ID3 tags, UTF-16 `GEOB` descriptions, duplicate ID3 chunks, and trailing junk, and keeps the frames before a cut. MP3 and the `ID3` chunk of WAV and AIFF use `GEOB` frames; FLAC uses base64 `SERATO_MARKERS_V2` and `SERATO_BEATGRID` Vorbis comments; MP4 uses `----:com.serato.dj:markersv2`, `markers`, and `beatgrid` atoms. All of them are normalised to the `GEOB` form before decoding.

- **Quirks handled.** Base64 with or without `=` padding, with linefeeds every 72 characters, a trailing newline (including after a full last line), and NUL padding to the tag's old length (`#43`, and `#42` for the padding). One stray character after the last full group (the extra `A` fix for `Markers2`, dropped for `BeatGrid`, matching Mixxx). A `BeatGrid` with no footer byte, or extra ones (`#44`), and with zero markers (`#46`). Cue and loop names are UTF-8. A `Markers_` table is classified by each entry's type byte, not its slot, and MP4 uses 19-byte entries where ID3 uses 22.

- **Never panics.** Malformed input is a `TagError` naming the tag. Tests truncate and corrupt tags at every offset, and cover hand-built bytes for each container, real tag bytes from `Holzhaus/serato-tags` (`tests/fixtures/serato-tags/`), and the `id3` crate's Serato fixture.

- **Writes keep it intact.** `crates/sync-serato/tests/tag_write_safety.rs` copies a Serato-tagged MP3 and FLAC into a temporary folder and checks that `read_serato_tags` returns an identical value before and after `write_comment` and `write_fields`.

- **Real files.** `cargo test --release -p overtone-sync-serato --test real_tags -- --ignored --nocapture` with `OVERTONE_SERATO_TAG_SAMPLES` pointing at a music folder reads every file. On the 1,151 files in `local/music`, 1,033 had Serato data and all of them decoded cleanly, 118 had none, and 0 failed:

  | Format | With Serato data | Without | Failed |
  | --- | --- | --- | --- |
  | MP3 | 609 | 43 | 0 |
  | FLAC | 302 | 64 | 0 |
  | WAV | 50 | 11 | 0 |
  | AIFF | 3 | 0 | 0 |
  | M4A | 69 | 0 | 0 |

  Together they hold 745 hot cues, 631 saved loops, and 1,025 beatgrids (4 with more than one marker). A separate Python decoder that shares no code with the reader counted the `Markers2` cues and loops in the 607 MP3s whose descriptions it could find and agreed on every file.

- **Licensing.** Layouts follow the MIT-licensed format notes in `Holzhaus/serato-tags`, and the behaviors above were cross-checked against Mixxx's GPL-2.0-or-later `src/track/serato/`. No source was copied. Notices are in `THIRD-PARTY-NOTICES.md`.

---

### Smart crates are read, never written (December 1, 2026)

Serato lists smart crates (`_Serato_/SmartCrates/*.scrate`) and regular crates in one tree. Overtone doesn't create, edit, or delete smart crates, but it reads them so that a sync never makes a regular crate that collides with one. The reader is `overtone_sync_serato::smart` and the field and comparison codes come from `bvandercar-vt/serato-tools` (MIT, credited in `THIRD-PARTY-NOTICES.md`).

- **Format.** The same TLV container as a `.crate`, with `vrsn` `1.0/Serato ScratchLive Smart Crate`, then `rart` and `rlut` (each holding a one-byte `brut`: match all rules, update live), one `rurt` per rule, then the usual `osrt`, `ovct`, and `otrk` records (the sort, columns, and the tracks the rules matched when Serato last saved). A rule holds `trft` (comparison, UTF-16BE such as `cond_greq_uint`), `urkt` (field number, u32 BE), and one value: `trpt` (text), `trtt` (date text such as `5/13/2020`), or `urpt` (u32 BE). The comparison's suffix (`str`, `time`, `uint`) decides which value tag Serato uses. Fields: song 6, artist 7, album 8, genre 9, filename 4, bpm 15, comment 17, grouping 19, remixer 20, label 21, composer 22, year 23, added 25, key 51, plays 79. Smart crate names nest with `≫≫` rather than `%%`.
- **Lossless and tolerant.** The codec takes a list of container tags (`CrateFile::parse_with_containers`), so a parse and serialize returns the original bytes, unknown records included. Unknown field numbers and comparisons are kept as `Unknown`. A rule that can't be decoded is listed in `issues` and the rest still reads. Only structural damage (a length that overruns its container) is an error, and a file that fails still appears in the listing because its name still counts. Tests truncate and flip every byte of a sample.
- **Sync plans.** `plan_sync` reads `SmartCrates` and skips any crate it would create whose name matches a smart crate (case and Unicode normalization insensitive, either separator), or that sits below a skipped crate. The plan warns with the names. Crates that already exist are never skipped, so a smart crate added later doesn't stop updates or deletes of Overtone's own crates. `SeratoSyncPlan::smart_crates` lists them for display: `ot sync serato --dry-run`, the desktop Sync view, and `ot sync serato-smart-crates [--serato-dir]`, which also prints each rule.
- **Not done.** Evaluating the rules against Overtone's library (to show which tracks a smart crate would hold) is skipped. The rules test Serato's own fields, such as plays and added date, that Overtone doesn't hold, so a partial evaluation would mislead.
- **Real data.** `local/serato/_Serato_/SmartCrates` is empty on the development machine, so the opt-in `OVERTONE_SERATO_DIR=<_Serato_ copy> cargo test -p overtone-sync-serato smart -- --nocapture` has nothing real to parse here. The reader was checked against the `TestSmartCrate.scrate` fixture from serato-tools (four rules, ten columns, eight tracks), which it parses byte-exact.

## 2. Rekordbox (`crates/sync-rekordbox`)

### Ecosystem evaluation

- **`rbox`** (`dylanljones/rbox`, `v0.3.1`, Oct 2026, `GPL-3.0-only`): built by the author of `pyrekordbox`, this is the only comprehensive read/write Rust library covering the full Rekordbox stack via modular feature flags:
  - `xml` (`rbox_xml`): pure-Rust read/write for `rekordbox.xml` (tracks, nested playlists, cue points, beatgrids) using `quick-xml` + `serde`.
  - `master-db` (`rbox-masterdb`): Diesel ORM over SQLCipher for Rekordbox v6 and v7 local `master.db`.
  - `one-library` (`rbox-onelib`) and `device-library` (`rbox-devlib`): read/write for modern OneLibrary / Device Library Plus (`exportLibrary.db` on CDJ-3000X, XDJ-AZ, OPUS-QUAD, OMNIS-DUO) and legacy `export.pdb` / `exportExt.pdb`.
  - `anlz` and `setting`: read/write for `.DAT`/`.EXT`/`.2EX` analysis files and `*SETTING.DAT`.
  - **Caveats:** early `0.3.x` API churn; `GPL-3.0-only` license; `master-db` and `one-library` require SQLCipher + OpenSSL on macOS (macOS system SQLite lacks SQLCipher, so builds require either `rbox`'s `bundled-vendored-openssl` feature or Homebrew `sqlcipher` + `OPENSSL_DIR`).
- **`rekordcrate`** (`Holzhaus/rekordcrate`, `v0.3.0`, Oct 2026, `MPL-2.0`): mature, pure-Rust parser used in the Mixxx ecosystem, but **read-only** and limited to USB exports (`export.pdb`, `USBANLZ`, `xml`, settings) with no `master.db` or OneLibrary support.
- **`rekordbox-pdb`** (`fragmede/rekordbox-pdb-rs`, `v0.1.0`): zero-dependency surgical in-place editor for legacy `export.pdb` only; no `master.db`, XML, OneLibrary, or `ANLZ`.

### Chosen strategy

- **Phase 3 (Safe interchange first):** use `rbox` with only the `xml` feature (`rbox_xml`) to generate `rekordbox.xml` containing tracks, metadata, and nested playlist trees. Zero SQLCipher build friction and zero risk of corrupting Rekordbox's live database.
- **Phase 5 (Seamless native sync):** enable `rbox`'s `master-db` feature behind strict, non-bypassable safety invariants:
  1. Refuse to open `master.db` for writing if a `rekordbox` process is running.
  2. Automatically copy `master.db` (plus `-wal` and `-shm` files) into a timestamped backup directory under Overtone's app data folder before every write session.
  3. Keep `rekordbox.xml` export available as a read-only dry-run or safe fallback.
- **USB exports deferred:** let Rekordbox's own Sync Manager export to CDJ USBs from the updated `master.db` until direct USB export (which requires generating or preserving `ANLZ` waveforms and beatgrids) is explicitly needed.

---

## 3. Traktor Pro (`crates/sync-traktor`)

### Ecosystem evaluation

- **crates.io is empty for Traktor:** `traktor` (`v0.1.0`, May 2017) is an abandoned 3 KB stub depending on `xml-rs ^0.4`, predating Traktor Pro 3 and 4 by years.
- **GitHub reference apps (internal workspace crates, not published):**
  - **`adamtdm/ReTraktor`** (`crates/retraktor-formats/src/nml.rs`, Apache-2.0, active Nov 2026): clean schema reference for NML v19/v20 (Traktor Pro 3 and 4), including `/:` POSIX path encoding, `<CUE_V2>`, TP4 flexible beatgrids (`<GRID BPM="..."/>` inside `<CUE_V2 TYPE="4">`), `<STEMS>`, and multiline attributes such as `INFO/@KEY_LYRICS`. Not lossless on write because `to_xml()` regenerates XML from structs and drops unmodeled elements.
  - **`suitux/Backspn`** (`crates/formats/src/nml.rs`, GPL-3.0, active Nov 2026): read/import focused.

### Chosen strategy

- **Build a custom `collection.nml` module (~300 to 500 LOC) using `quick-xml` (`0.42+`).**
- **Lossless streaming passthrough on write (required):** never deserialize `collection.nml` into Rust structs and re-serialize with `serde`, which silently strips undocumented TP3/TP4 attributes, multiline attribute values, `<INDEXING>`, `<SORTING_INFO>`, smartlists, and stem flags. Instead, stream every XML event from `quick-xml::Reader` to `quick-xml::Writer` unchanged, intercepting and patching only the specific `<ENTRY>` or `<PLAYLISTS>` nodes Overtone owns.
- **Path encoding:** map POSIX paths to Traktor's `<LOCATION VOLUME="..." DIR="/:Users/:name/:Music/:" FILE="..."/>` and playlist `<PRIMARYKEY TYPE="TRACK" KEY="VOLUME+DIR+FILE"/>`.
- **Windows volumes:** a path on `C:` uses `VOLUME="C:"` with `DIR` relative to the drive. This only keeps the Windows build working and is unverified against Traktor on Windows.
- **Audio tags:** Traktor stores proprietary cues/grids/stripes in an undocumented binary `TRAKTOR4` payload inside ID3 `PRIV` frames (and `NITR` RIFF chunks in WAV). No Rust crate parses it; use **`lofty`** for standard tags so opaque `TRAKTOR4` frames are preserved untouched.
- **Safety guardrails:** refuse to write while Traktor is running (Traktor overwrites `collection.nml` on exit), save a timestamped backup first, and write via temp file + atomic rename.

## Rekordbox XML: written with quick-xml, not rbox

Decided November 27, 2026, after a spike of `rbox` 0.3.1 with only its `xml` feature. It builds without SQLCipher, but it still pulls in about 85 crates (its `rbox-core` dependency brings `image`, `rayon`, and `sysinfo`) and its serializer has two output problems: every unset field is written as an empty attribute (`Size=""`, `BitRate=""`), and it prepends `file://localhost/` to the absolute path, producing `file://localhost//Users/...`. Rekordbox writes `file://localhost/Users/...`.

`overtone-sync-rekordbox` writes the file itself with the `quick-xml` writer: `DJ_PLAYLISTS Version="1.0.0"`, a `PRODUCT` element, a `COLLECTION` of `TRACK` elements carrying only the attributes Overtone knows, and a `PLAYLISTS` tree of folder (`Type="0"`) and playlist (`Type="1"`, `KeyType="0"`) nodes under `ROOT`. `Location` is `file://localhost` plus the absolute path, percent-encoded except unreserved characters and `/`, taken byte for byte from the path on disk without Unicode normalization. No `TEMPO` or `POSITION_MARK` elements are written, so the export carries no cue or beatgrid data. `rbox` stays the plan for `master.db` in Phase 5. Sources: Pioneer's rekordbox XML format list and the [pyrekordbox XML notes](https://pyrekordbox.readthedocs.io/en/latest/formats/xml.html).

### Windows `Location` paths

Releases target macOS, but the Windows build writes the form Rekordbox uses there: `file://localhost/C:/Users/dj/Music/a.mp3`, with the drive colon unencoded, forward slashes, and every other byte of the UTF-8 name percent-encoded. [pyrekordbox's XML format notes](https://pyrekordbox.readthedocs.io/en/stable/formats/xml.html) document the same shape. A network share is written as `file://server/share/...`, the RFC 8089 form. No source says how Rekordbox writes shares, so treat that one as a guess until someone imports it. macOS and Linux encode the raw path bytes as before.

## Traktor: splice the Overtone playlist folder into collection.nml

Decided November 27, 2026, after a survey of the NML format and a `quick-xml` 0.42 spike. The only crate on crates.io (`traktor` 0.1.0, 2017) is abandoned. A `Reader` to `Writer` event passthrough reproduced every sample NML byte for byte (entities such as `&#xA;` in `KEY_LYRICS`, `&quot;` in TP4 `STEMS` JSON, attribute order and quoting, CRLF), except that it drops a UTF-8 byte order mark.

`overtone-sync-traktor` therefore never rewrites the file as a whole. It scans the file once to collect every `COLLECTION` entry's `VOLUME` + `DIR` + `FILE` key and the byte span of the `NODE TYPE="FOLDER" NAME="Overtone"` directly under `$ROOT`, then copies the original bytes around that span unchanged and writes a newly generated subtree in its place (adjusting the `$ROOT` `SUBNODES COUNT` when the folder is added or removed). Everything outside the Overtone folder stays byte-identical, which the writer verifies before replacing the file.

- **Keys:** `VOLUME` + `DIR` + `FILE`, where `DIR` turns each `/` into `/:` and a literal `:` into `//`, for example `Macintosh HD/:Users/:me/:Music/:a.mp3`. Library paths are matched to collection entries ignoring Unicode normalization, and the collection's own spelling is written. Tracks missing from the Traktor collection are skipped and reported, never added.
- **Layout:** Traktor's own style (no indentation, LF, explicit end tags); playlist UUIDs are derived from the vibe path so reruns are stable.
- **Safety:** refuses while Traktor Pro 3 or 4 is running (it rewrites `collection.nml` on quit), backs up the file to Overtone's backups folder first, and writes through a temporary file and atomic rename.

Sources: [alchimestre/traktor-nml](https://github.com/alchimestre/traktor-nml), [wolkenarchitekt/traktor-nml-utils](https://github.com/wolkenarchitekt/traktor-nml-utils) fixtures, [ReTraktor](https://github.com/adamtdm/ReTraktor), and Native Instruments' [collection backup article](https://support.native-instruments.com/support/solutions/articles/69000879494-how-to-restore-the-traktor-track-collection-from-a-backup). Test fixtures are synthetic, modeled on those files, because real collections contain other people's track metadata.

## Rekordbox master.db: own My Tag writer over rusqlite with SQLCipher, not rbox

Decided November 27, 2026, after a spike of `rbox` 0.3.1 with `master-db` on copies of a real Rekordbox 7.0.8 `master.db` (`db_version` 6000). `rbox` reads and writes it, but it pins `libsqlite3-sys = "=0.38"`, and Overtone's `rusqlite` 0.43 needs `^0.40`. Cargo allows only one crate linking `sqlite3` per build, so the two cannot share a binary. The workarounds were a separately built helper process, or downgrading the whole workspace to `rusqlite` 0.40 and keeping it in lockstep with `rbox` from then on.

Overtone only writes My Tags to `master.db` (playlists go through `rekordbox.xml`, see [vibe tags](vibe-tags.md)), and that is a small, well-defined write: rows in `djmdMyTag` and `djmdSongMyTag` plus the `agentRegistry` `localUpdateCount` bookkeeping. So the workspace keeps `rusqlite` 0.43 and switches its bundled SQLite to the SQLCipher build (`bundled-sqlcipher-vendored-openssl`, SQLCipher 4.20 on SQLite 3.54.1, compiled from source with no Homebrew dependency). An unkeyed database behaves exactly like plain SQLite, so Overtone's own library is unaffected: library and core tests pass unchanged, and scanning the 1,151-file `local/` testing ground took 9.9 s cold, the same as before within run-to-run noise. `overtone-sync-rekordbox` opens `master.db` with Rekordbox's published SQLCipher passphrase (the same for every installation, as documented by pyrekordbox and used by `rbox`) and ports `rbox`'s My Tag bookkeeping: random integer IDs, UUIDs, timestamps, and per-row `rb_local_usn` stamped from an incremented `localUpdateCount`.

Spike findings that shape the design:

- My Tags are a two-level tree: categories (`Attribute = 1`, `ParentID = "root"`) holding tags (`Attribute = 0`). Overtone owns one category named `Overtone` and writes one tag per vibe named by its full path, such as `Dubs/Deep`.
- `djmdContent.FolderPath` holds each track's absolute path. Tracks Rekordbox doesn't know are skipped and reported, never added: added rows would have blank metadata and no analysis.
- The database runs in WAL mode, and opening it creates `-wal` and `-shm` files, so Overtone never opens the live file. Planning and applying both work on a copy, and the edited copy replaces the original only after `PRAGMA integrity_check` and a row check pass, with Rekordbox closed and the database, its WAL files, and `masterPlaylists6.xml` backed up first.
- `agentRegistry` also holds Rekordbox account credentials. Overtone reads only the `localUpdateCount` row and never logs the table.

### Cross-check against rbxport's master.db writer

Checked November 30, 2026 against [rbxport](https://github.com/chrisle/rbxport) at commit `243aa6b` (GPL-2.0-or-later): `rbl-db` (`lib.rs`, `cipher.rs`, `key.rs`, `write.rs`, `my_tag_comment.rs`) and `rbl-backup`. rbxport writes the live `master.db` directly and derives much of its row shape from static analysis of Rekordbox 7.2 and from a 38,681-track library. Claims were tested against a `cp -c` copy of the `local/rekordbox/` `master.db` (Rekordbox 7.0.8, `DBVersion` 6000, 96 tracks, `localUpdateCount` 2218). No rbxport code was copied.

One difference was an Overtone bug, now fixed:

- **Rows marked deleted were read as live.** Rekordbox keeps a deleted row and sets `rb_local_deleted = 1`: rbxport reads this from Rekordbox's `deleteMyTag`, and Rekordbox's own `djmdSongMyTag` indexes are `(MyTagID, rb_local_deleted, ID)` and `(ContentID, rb_local_deleted)`. Overtone already skipped deleted `djmdContent` rows but not deleted My Tag rows, so a tag you deleted in Rekordbox, or a track you untagged there, still counted as present: the next sync reported it unchanged and left it gone in Rekordbox. A deleted `Overtone` category also counted, so a second, live one was refused as ambiguous. Every My Tag read, and every `Seq` and `TrackNo` computation, now skips rows marked deleted, and Overtone never updates them. Tests: `a_tag_deleted_in_rekordbox_is_created_again`, `a_track_untagged_in_rekordbox_is_tagged_again`, and `a_deleted_overtone_category_is_ignored` in `crates/sync-rekordbox/src/master_db/tests.rs`.

The other differences, by area. "No effect" means both approaches give a database Rekordbox reads the same way, as far as the evidence goes. "Unknown" items are in [manual verification](../manual-verification.md#rekordbox-my-tags-masterdb).

| Area | Overtone | rbxport | Verdict |
| --- | --- | --- | --- |
| Passphrase | Hard-coded published key | Decrypts `dp` from the agent's `options.json` with Blowfish, falling back to a fixed `dp` it found byte-identical on 7.2.11 macOS and 7.2.14 Windows | No effect: both give the same key. If a future Rekordbox changes it, Overtone fails safely with "couldn't decrypt it". |
| Cipher settings | `PRAGMA key` only, SQLCipher 4 defaults | `PRAGMA cipher = 'sqlcipher'` and `legacy = 4` before the key | No effect: those are SQLite3 Multiple Ciphers pragmas, which SQLCipher ignores; rbxport also links SQLCipher. |
| SQLCipher first-use race | None | `cipher::ready()` keys throwaway in-memory databases until SQLCipher's process-wide setup finishes | No effect seen. The window exists in the bundled SQLCipher 4.20 source (`SQLITE_EXTRA_INIT` runs after `sqlite3_initialize` releases its lock), but 1,800 fresh processes of 32 threads keying at once never failed on an M-series Mac. Overtone opens its own library before any `master.db`. Revisit if a keyed test ever fails with "An error occurred with PRAGMA key or rekey". |
| Durability pragmas | `synchronous = EXTRA`, `fullfsync`, `foreign_keys` | Adds `checkpoint_fullfsync` and `read_uncommitted = false` | No effect: `fullfsync` already covers checkpoints, and Overtone edits a private copy. |
| Where writes happen | A copy, checkpointed and swapped in after verification | The live file, in place | rbxport's approach is riskier; Overtone keeps its own. |
| Process check | Refuses while Rekordbox or `rekordboxAgent` runs | Same, because the agent syncs with the cloud | Same. |
| `djmdMyTag.ID` | Random 28-bit decimal (rbox), at least 100 | Random 32-bit decimal, not 0 to 4 or `0xFFFFFFFF` (Rekordbox's `addNewMyTag`) | No effect: Rekordbox's own tag IDs in the local copy reach 4130350875, and both are text keys checked for clashes, deleted rows included. |
| `djmdSongMyTag.ID` | Random 28-bit decimal (rbox) | UUID v4 string | Unknown. The local copy has no song-tag rows, but Rekordbox's other join tables there (`djmdSongPlaylist`, `djmdSongHistory`, `djmdSongSampler`) all use UUID strings, so Rekordbox likely does too. The column is `VARCHAR(255)`, and a decimal key is still a unique string. |
| UUIDs, timestamps, status columns | UUID v4; `YYYY-MM-DD HH:MM:SS.mmm +00:00` in UTC; `rb_data_status`, `rb_local_data_status`, `rb_local_deleted`, `rb_local_synced` 0; `usn` NULL | Same | Same, and matches Rekordbox's rows in the local copy. |
| `rb_local_usn` and `localUpdateCount` | rbox rules: one per created or deleted row, two per added track, renumbered rows stamped with the next value | One value per edit, written to the counter at commit; the next value is the highest of the counter and five tables' `rb_local_usn` | No effect known. Rekordbox's default tags in the local copy got one value each (76 to 103), and the counter equals the highest row value (2218), so it never trails its rows. Overtone's counter stays at or above every value it stamps, which `verify` checks. |
| `agentRegistry.updated_at` | Not touched | Updated with the counter | rbxport differs from Rekordbox: in the local copy the counter is 2218 but `updated_at` still equals `created_at`. |
| Removing a tag | Hard delete, its song-tag rows hard-deleted, later siblings' `Seq` shifted down | `rb_local_deleted = 1` on the tag and its song-tag rows, siblings renumbered 1..N under one value | Unknown: Rekordbox marks rows deleted, and its cloud sync may need that to delete them on other devices. Locally, a removed row and a marked one both disappear. Overtone keeps hard deletes until a cloud-sync check shows they matter. |
| Untagging a track | Hard delete, later `TrackNo` shifted down | `rb_local_deleted = 1`, no renumbering | Unknown, as above. |
| Tags per category | No limit | Refuses past 50, where Rekordbox greys out the category's **+** | Unknown: Overtone writes one tag per vibe into one category, so a library with more than 50 vibes goes past what Rekordbox lets you create. Whether Rekordbox shows and filters the extra tags is unverified. |
| Categories | Adds a fifth category, `Overtone`, with a random ID and UUID at `Seq` 5 | Never creates categories; treats IDs 1 to 4 as Rekordbox's fixed ones | Unknown, already the open question in manual verification. Rekordbox's four categories have IDs and UUIDs `1` to `4`, and rbxport reads `addNewMyTag` as reserving IDs 0 to 4, which suggests Rekordbox expects exactly four. |
| "Add My Tag to Comments" | Doesn't touch `Commnt` | Rewrites the `/* Tag / Tag */` block itself when Rekordbox's `writeMytag` setting is on | Unknown: Rekordbox writes that block only when you edit tags in its panel, so after an Overtone sync the comment block may be stale until you edit the track in Rekordbox. Already a manual check. |
| Backup | Clones `master.db`, `-wal`, `-shm`, and `masterPlaylists6.xml` byte for byte into a timestamped folder, kept forever | `VACUUM INTO` a standalone snapshot, staged and renamed into place, newest 5 kept; `rbl-backup` adds ZIP archives of the whole library | No effect on safety: Overtone's copy is exact and taken under the fingerprint check. rbxport also keeps `automixPlaylist6.xml`, which Overtone never changes. |
| Restore | `sync restore` or the **History** list, after `integrity_check` and through a journal | `restore_backup` validates with `integrity_check`, converts to a rollback journal, and renames over the live file; `rbl-backup` journals every rename so an interrupted restore is rolled back or finished on the next start | See below. |

**rbl-backup ideas.** Overtone now has both: a journal for every write to DJ software with a recovery pass, and a restore that checks the backup first. See [interrupted writes and restoring backups](interrupted-writes.md). Pruning old backups is still deferred: APFS clones cost little until the live file changes.
