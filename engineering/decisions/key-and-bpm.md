# Key and BPM from tags and DJ app libraries

Overtone shows a key and BPM for every track that any of these sources has analyzed: the file's standard tags, other data in the file, and the Serato, Traktor, and Rekordbox libraries. The user guide is [Key and BPM](../../docs/key-bpm.md).

## Sources and priority

`KeyBpm::resolve` in `crates/model/src/key_bpm.rs` collects one reading per source and picks the first with a value, in this order:

| Source | Where | BPM | Key |
|---|---|---|---|
| File | Standard tags, then `TXXX` frames named `BPM`, `INITIALKEY`, `INITIAL_KEY`, or `KEY`, and Vorbis `INITIAL_KEY` | `TBPM`, Vorbis `BPM`/`TEMPO`, MP4 `tmpo` or freeform `BPM` | `TKEY`, Vorbis `INITIALKEY`/`KEY`, MP4 freeform `initialkey` |
| Mixed In Key | `GEOB` frame described `Key`, Vorbis `KEY` | none | base64 JSON `{"key":"3A",...}` |
| Serato | `GEOB` `Serato Autotags`, then Serato 4 `master.sqlite` or `database V2` | Autotags: `01 01`, then NUL-terminated text; `asset.bpm`; `tbpm` | `asset.key`; `tkey` |
| Traktor | `collection.nml` | `TEMPO/@BPM` | `INFO/@KEY` when it parses, else `MUSICAL_KEY/@VALUE` |
| Rekordbox | `master.db` | `djmdContent.BPM / 100` | `djmdKey.ScaleName` via `KeyID` |

- The file comes first because it travels with the track and is what the scan already reads. On the testing ground, standard tags give a BPM and key for 1,073 of 1,151 files.
- For the key, a reading Overtone can parse wins over one it can't, whatever the order, so a comment-style key in `TKEY` doesn't hide a real key elsewhere.
- Every reading is kept in `KeyBpm::readings`. `bpm_disagrees` is set when another reading is more than 1 BPM away (MP4 `tmpo` truncates 101.99 to 101), and `key_disagrees` when another reading parses to a different key. On the testing ground, 19 of 1,151 tracks disagree, almost all Mixed In Key against Serato, plus half-time BPMs.

## Key parsing

`MusicalKey` in `crates/model/src/key.rs` reads Camelot (`8A`, `08A`), Open Key (`1m`, `12d`), and musical names (`Am`, `A minor`, `E m`, `Bbmaj`, `C♯m`) into a pitch class and mode, and formats Camelot, Open Key, and Serato-style names. Text it can't read is kept and shown as written. Every key spelling found in the testing ground's tags and in Serato 4's `key` column parses, apart from comment text such as `5A - Energy 6`.

## Storage

- Values found in the file outside the standard tags go in `EmbeddedKeyBpm`, stored in `tracks.embedded_*` (migration `0010_key_bpm.sql`). `TrackTags` keeps holding the standard tags only, so tag writes and their read-back verification are unchanged. Reader version 3 makes the next scan reread every file.
- DJ app readings go in `dj_key_bpm`, one row per track and app. An import replaces one app's rows. An app whose library isn't found or fails to read keeps its old rows, so an unplugged drive loses nothing.
- `Track::key_bpm` is resolved when tracks load. The desktop table, sorting, and inspector, and the CLI's `ls` and `show`, use it. The Rekordbox XML export, Comment writes, and `meta` fields still use the file's tags.

## Reading DJ app libraries safely

Everything is read-only, and none of it needs the app closed.

- Serato 4's `master.sqlite` and Rekordbox's `master.db` are copied with their `-wal` into a temporary folder (`rekordbox_db::working_copy`) and opened there, because SQLite can create `-wal` and `-shm` files beside any database it opens. A copy taken while the app runs is at worst slightly behind it.
- `database V2` reuses the `.crate` TLV codec. `collection.nml` is read with quick-xml after the existing `scan` finds the startup volume, and paths come from `path_from_key`.
- Matching is by NFC-normalized absolute path against every library track.

Serato 4 is preferred over `database V2` when `master.sqlite` exists, because `database V2` is a legacy mirror there. On the testing ground both list the same 6,670 local tracks, all but one with a BPM and key.

## Unverified

These are in the [manual verification checklist](../manual-verification.md#key-and-bpm):

- The `location.path` Serato 4 stores for an external drive. Overtone joins it with `portable_id`, which assumes it holds `/Volumes/<Drive>`. Only boot-volume and streaming locations exist on the testing ground.
- Traktor's `MUSICAL_KEY` mapping (0 to 11 major from C, 12 to 23 minor from C), from the format survey. There is no Traktor install here.
- Whether `INFO/@KEY` in Traktor follows the display notation setting.
