# Serato play history plan

Status: investigated, not built. This plan covers a read-only import of Serato's play history, the statistics it can support, a page to explore them, and a CLI command. Every number comes from a clone of one maintainer's Serato folder under `local/serato/`, read with throwaway scripts. Only aggregate counts appear here. One library is one DJ's habits: the thresholds below need a second library before anyone calls them general.

## What matters most

1. **Serato records when a track was loaded and when the deck was next loaded, not when it was heard.** On the same deck, the next entry starts in the same second the previous one ends in 4,066 of 4,088 cases (99.5%). `end_time - start_time` is therefore time on the deck. Summed over the history it gives about 2,400 hours, against about 120 hours of plausible playing. Real play length, mix-out point and mix length can't be read from this data.
2. **`master.sqlite` holds everything the older files hold, except the UTC offset and, for migrated sessions, the controller.** All 122 `.session` files and their 4,085 distinct entries are in it, plus 5 newer sessions and 229 entries. Import both: the database for entries, the files for those two session facts and for people still on Serato DJ 3.
3. **Half of the past plays point at a path that no longer exists.** Matching on path alone finds 42% of entries that have a file. Adding a unique file name brings it to 92%.
4. **The data supports modest claims.** What gets played, how concentrated it is, pace, key moves and recurring pairs hold up against a chance baseline. Openers, closers, peak-time tracks and favorite weekdays do not.

## Inventory

### `master.sqlite` (Serato DJ 4)

`history_session` has 127 rows and `history_entry` has 4,314. Times are Unix seconds, UTC. The entry row is a snapshot of the track's metadata when it was loaded.

| Field | Filled | Meaning | Confidence |
|---|---|---|---|
| `history_session.start_time`, `end_time` | 100% | First load, and the last release. The start equals the first entry's start in 126 of 127 sessions, the end equals the last entry's end in 117 | High |
| `history_session.name` | 100% | The local calendar date by default. It equals the start converted with the recorded offset in all 122 sessions that have one. Users may be able to rename it, so don't parse it | High |
| `history_session.notes`, `label`, `comment` and similar | 0% | User notes, unused here | Unknown |
| `history_entry.start_time` | 100% | Loaded onto the deck | High: it equals the previous track's release on that deck |
| `history_entry.end_time` | 99.7% | Released by the next load or the end of the session. `-1` in 12 rows | High |
| `played` | 81% are 1 | Serato's own played mark, equal to `dj_recently_played` in every row. It includes 125 entries on deck for under 5 seconds, so it means "was started", not "was used" | Medium: Serato's exact trigger is unknown |
| `deck` | 100% | 1 to 4. Decks 1 and 2 hold 98.5% | High |
| `bpm` | 95% of real plays are above 0 | The track's stored BPM, rounded to whole numbers in migrated rows. The pitch fader isn't recorded | High |
| `key`, `key_value` | 94.5%, 84% | Key as text, in mixed notations and with some junk such as web addresses. `key_value` is Serato's parse, -1 when it can't | High |
| `genre` | 75% | Tag text. Blank or "Other" for 37% of real plays, 166 spellings | High, low usefulness |
| `name`, `artist`, `album` | 99.9%, 84%, 70% | Tags when loaded | High |
| `portable_id`, `file_name` | 100% | Path, with and without a leading slash, or a streaming URI | High |
| `file_size`, `format`, `length_ms`, `file_bit_rate` | about 5% | Only in entries Serato DJ 4 recorded itself (229 rows). Migrated rows have 0 or null | High |
| `device`, `app_name`, `app_version` | 5% | Controller, or `Offline`. Only in native rows | High |
| `dj_play_count` | 3% | See rejected statistics | High |
| `asset_id`, `location_id` | 35%, 41% | Links to the current library, cleared by `ON DELETE SET NULL`. When set, `asset_id` agrees with the path in all 1,512 cases | High |
| `time_modified` | 100% | Bookkeeping, sometimes hours after the release. Not used | Low |

The history tables read without registering `serato_asset_string_comparator`. A trigger calls Serato's own functions, but only on writes. `root.sqlite` and its three backups have no history tables, and the one `master.sqlite` backup holds the same rows as the live copy.

### `.session` files and `history.database` (Serato DJ 3 and earlier)

Both are TLV: `oent` or `oses` holding `adat`, whose fields are `[u32 id][u32 length][payload]`. The meanings below were checked against the migrated rows, not taken from a specification.

| Field | Meaning | Check |
|---|---|---|
| 1 | Entry id | Unique per entry, but a file can hold an entry twice |
| 2, 6, 7, 8, 9, 15, 17, 21, 23, 51 | Path, title, artist, album, genre, BPM, comment, label, year, key | BPM and genre equal the database in every compared row, and key in 97% |
| 28, 29, 31 | Loaded, released, deck | All 4,085 entries pair with a database row by load time and deck |
| 45 | Seconds on deck | Equals 29 minus 28 in all 4,073 entries that have an end |
| 48 | Session id | Equals the file name in every file |
| 50 | Played mark | Equals `played` |
| 63 | Controller | Per session in `history.database` for all 122, but only 26% of entries |
| `oses` 43, 44, 41 | Session start, end, date | Equal the database for all 122 |
| `oses` 59 | UTC offset in seconds, signed 32-bit | Converts all 122 starts to the session's own date |
| 39, 52, 68, 69, 70, 72, 78 | 52 repeats 50 and 72 looks like a streaming id. The rest are unknown | Not used |

A session file can repeat a block of entries: 1,143 entries appear twice, always inside one file. Keep the last copy. Counting raw records would overstate plays by 28%.

`database V2` lists one record per track, with a play count (`utpc`) and a played flag (`bply`) but no sessions or times. Judging by file names only, `Metadata` holds per-track sidecars for a few files and `Reports` holds crash reports. Neither was decoded.

### What Overtone already has

Vibes, resolved BPM and key, genre, duration, quality verdicts and reviews, loudness, and music maps (sections, intro and outro length, vocals) join through the matched track. `tracks.added_at` is when Overtone first scanned the file, not when the DJ got it.

### Other apps

- **Rekordbox:** the local `master.db` has `djmdHistory` (3 sessions) and `djmdSongHistory` (29 rows): session, track and order, with row creation times, but no deck, release or played mark. Whether `created_at` tracks the play is unchecked.
- **Traktor:** history NML files are believed to hold start time, duration and deck for each track. There is no local sample, so this is unverified.

So deck, release time, played mark and offset must all be optional in the schema, and statistics that need them must say when they are missing.

## Reconciliation

| Case | Rule |
|---|---|
| Session in both | Same app and same start second. Take entries from `master.sqlite`, and offset and controller from the older files |
| Entry in both | Same session, load second, deck and occurrence number. Three load-second and deck pairs repeat, so the occurrence number is needed |
| Only in `.session` files | Import from there. This is the Serato DJ 3 case |
| Only in `master.sqlite` | Import. The offset falls back to the Mac's time zone at that instant |
| Later missing from Serato | Keep it and mark when it was last seen. Clearing history in Serato must not erase it here |

None of the 5 native sessions has a `.session` file, so Serato DJ 4 doesn't seem to write them. Falling back to the Mac's zone would have been right for 121 of the 122 sessions with a recorded offset and an hour off for the other, which is the risk for new sessions on a trip.

## Data quality

- **Test loads.** For entries marked played on a controller, the log of time on deck has two peaks, near 10 seconds and 5 minutes, with a valley around 45 to 60 seconds. On the offline player there is only the short peak: people preview there.
- **Left loaded.** 174 entries stayed on deck over an hour, and 39 of 127 sessions span over 8 hours, up to 91 hours. A Serato session is an app launch, not a set.
- **Ends.** 12 entries have no end and 3 have zero length. They are kept in the log and left out of real plays.
- **Clock.** Entry order and load time agree in all 127 sessions, and no session overlaps another.
- **Repeats.** 21 real plays follow the same track within 30 minutes, 10 of them on the same deck. Collapse them into one play.
- **Streaming.** 148 entries (3.4%), 77 of them real plays. They can't match a file, and they count.

### Rules

**Real play:** marked played, on deck for at least 60 seconds, and not a repeat of the track just before it within 30 minutes. This keeps 2,273 of 3,497 marked entries.

| Minimum seconds on deck | Real plays | Tracks | Mixed sets | Shared with the 60 s top 50 |
|---|---|---|---|---|
| 30 | 2,514 | 1,104 | 93 | 47 |
| 45 | 2,353 | 1,063 | 93 | 50 |
| 60 | 2,273 | 1,042 | 92 | 50 |
| 90 | 2,158 | 1,002 | 96 | 48 |
| 120 | 2,075 | 979 | 97 | 45 |

Between 45 and 90 seconds, totals move by about 5% and the ranking barely changes. The weak point is a track left in the headphones for over a minute: it counts, and nothing in the data can tell.

**Set:** real plays in one Serato session with no more than 30 minutes between loads, and at least 5 of them. A set is **mixed** when at least half its changes switch decks. That gives 118 sets, 92 of them mixed, holding 1,875 plays. A 15 minute gap gives 98 mixed sets and a 60 minute gap 88. Offline sessions almost never qualify (1 of 92).

**Practice or gig:** the data can't say. Overtone shows the shape of a set and lets the DJ label it practice, gig or ignored. It never guesses.

**Time playing:** the gap from each real play to the next in its set, capped at 10 minutes. The last one counts its time on deck, up to 4 minutes. It gives 120 hours. Caps of 5 and 30 minutes give 110 and 125, so show it rounded and marked as an estimate.

## Matching

No copy of an Overtone library was available, so these rates use Serato's 6,670 local assets as a stand-in. Expect a lower rate where Overtone scans fewer folders.

| Tier | Entries | Evidence |
|---|---|---|
| Same path, NFC-normalized, leading slash ignored | 1,738 (41.7% of 4,166 with a file) | Title agrees for 99.2% |
| Same file name, one candidate | 2,089 (50.1%) | Title 98.9%, artist 100%, BPM 95.8% and key 88.4%, against 97.2% and 93.2% for path matches |
| Same name with another extension, or artist and title with one candidate | 19 (0.5%) | Too few to judge |
| More than one candidate | 50 (1.2%) | Left unmatched. The candidates share a length in every case and a size in 40, so they are mostly copies of one file |
| None | 270 (6.5%), 132 files | Deleted or renamed |

Where the path gives the answer, a unique file name chose the same file in 1,712 of 1,712 cases and never a wrong one. That is optimistic, because those files still exist: a deleted file whose name was reused would match wrongly. So a name match also needs the title, BPM (allowing half and double) or key to agree. All 2,089 pass that check.

File size exists for 5% of entries and duration for 5%, so neither can be a general tier. Use them to break ties when present. Artist and title alone is weak: it found several candidates for 50 of the 1,738 known answers, and 235 lacked one of the two.

Unmatched plays still count, under the title and artist Serato stored, grouped by streaming URI or file name. They are left out only of statistics that need an Overtone track, and those show how many plays they cover. 88% of real plays match.

## Statistics

"Holds up" means it was computed on this history and compared with a baseline where one applies.

### Kept

| Statistic | Definition and denominator | Minimum | On this history | What a DJ does with it |
|---|---|---|---|---|
| Plays, tracks, sets, hours | The rules above | 1 | 2,273, 1,042, 118, about 120 h | Orientation |
| Activity over time | Real plays and sets per month | 1 | Uneven, with long breaks, so no trend line | See busy and quiet spells |
| Most played | Real plays, and the number of sets a track is in | 1 | 611 tracks (59%) were played once | Find staples |
| Concentration | Share of plays from the top 10% of tracks, beside the share if every track were equally likely | 50 plays | 37%, against 23% | See how much you lean on favorites |
| Not played lately | In at least 5 mixed sets, then absent from the last 15 or more | 5 sets | 40 of 75 tracks. For 30 of them, a gap that long is under 5% likely at their earlier rate | Rediscover tracks |
| Never played | Library tracks with no real play | Any | About 5,800 of 6,670 | Dig through what you own |
| Vibe coverage | Tracks in a vibe played at least once, over the vibe's size, shown as "12 of 48" beside the library's rate | 10 tracks | Crates as a stand-in: 94 with 10 or more tracks, median 26% | See which vibes get used |
| Pace | Median seconds between loads of consecutive real plays | 8 plays | 2:39 overall. Per set, the middle half is 2:24 to 3:24 | Compare quick and long mixing |
| Set shape | BPM (half and double folded) and key by play order | 5 plays | Fits the data. Sets rise and fall about equally often (24 and 23 of 78) | Replay how a set moved |
| Key moves | Share of changes that stay, move one Camelot step, or go to the relative key, beside the same set in random order | 30 changes with both keys | 51% against 27% in random order | Check whether you mix in key |
| BPM moves | Difference between stored BPMs, folded | 30 changes | 73% within 6% | See your usual jump. Say it ignores the pitch fader |
| Pairs you return to | A straight into B in 3 or more sets, with how many sets held both | 3 sets | 30 pairs in mixed sets. Over all sets, 32 against 3 expected in random order | Remember transitions that work |
| Time of day and weekday | Set starts in local time, as counts | 20 sets | Descriptive only. The weekday spread is what chance gives (chi-squared 9.0, critical value 12.6) | Curiosity |
| Quality flags on played tracks | Tracks with an unreviewed Warning or Suspect verdict, by real plays | 1 | Not measured, needs an Overtone library | Replace the files that matter first |
| Second outing | Tracks used again in another set within 90 days of the first, among those with 90 days of history after it | 30 tracks | 32% of 958 | See how often new tracks stick |

### Rejected

| Statistic | Why |
|---|---|
| Seconds played, mix length, mix-out point | The release is the next load, not the fade. The time two tracks shared decks has a median of 155 s and only bounds the blend. Show time on deck in the raw log, under that name |
| Share of a track played | Same reason. Time on deck exceeds the track's length for 36% of entries where the length is known |
| Best openers and closers | The top opener opened 3 of 118 sets. Show each set's first and last track and rank nothing |
| Peak-time tracks | For 75 tracks with 5 or more placements, the spread of average positions (0.116) is what random order gives (0.109), and 5 look significant where 4 would by chance |
| Discovery lag | 200 of 869 tracks were played before Serato says they were added, because re-adding resets the date. Overtone's date is worse |
| Serato's play count | Serato writes it into the file as a `SERATO_PLAYCOUNT` tag (found in 283 of 300 sampled files), so it travels with a file from another DJ: the highest is 1,138 for a track with no history here, and 86 tracks have a count but no plays |
| Genre breakdown as a headline | 37% blank or "Other". Offer it at the deepest level with its coverage |
| Skipped tracks | A short load could be a preview, a mistake or a doubled deck |
| Energy over a set | A music map's energy is relative to its own track, so it can't be compared between tracks |

### Honest numbers

- Below its minimum, a statistic shows its count and "not enough sets yet", never a percentage.
- Shares show their denominator. A comparison with chance is worded as one ("about what a random order would give").
- Prefer counts to scores. Rate rankings are avoided, so no hidden shrinkage is needed. If one is added, shrink it toward the library's rate and say so.
- The set is the unit of evidence, since plays within a set aren't independent.
- The chance baseline is computed exactly. In a set of `n` plays in random order, a given ordered pair is adjacent with probability `1/n`, so no random numbers are needed and results are repeatable.
- Scanning 1,900 pairs will turn up some by luck. At 3 or more sets, roughly 1 in 10 is expected to be chance. At 2 it would be 1 in 4.
- Everything describes the past. The page doesn't recommend tracks or suggest vibes.

## Pipeline

1. **Copy.** Clone `master.sqlite` and its `-wal` into a temporary folder with `working_copy`, as the key and BPM import does. Never open the live file, because SQLite can create files beside it. Record size and modification time before and after, run `PRAGMA quick_check` on the copy, and retry up to three times if either says the copy is torn. This is what makes it safe while Serato runs.
2. **Read** in `crates/sync-serato/src/history/`: one reader for the database and one for the TLV files, both giving the same plain records. A damaged session file is reported and skipped.
3. **Reconcile and store** in one transaction. Importing twice changes nothing. An unchanged source is skipped by its size and modification time. Nothing is ever deleted because Serato no longer has it.
4. **Match** entries to tracks and store the result with its method and matcher version. Rebuild after an import, a scan or a version change.
5. **Derive on read** in `crates/core/src/play_history/`: real plays, sets and statistics are pure functions of entries, matches and rules. Reports carry the rules and a `derivation_version`.

Timings on the clone: copying 0.03 s, `quick_check` 0.03 s, reading 4,314 entries 0.03 s, parsing 122 session files 0.09 s, and rebuilding plays and sets 1 ms, all in Python. Storing derived rows would add invalidation for no gain, so only entries and matches are stored.

### Schema (migration 29)

```sql
CREATE TABLE play_history_sources (
    id INTEGER PRIMARY KEY,
    app TEXT NOT NULL,              -- 'serato', later 'rekordbox', 'traktor'
    kind TEXT NOT NULL,             -- 'serato_master', 'serato_sessions'
    path TEXT NOT NULL,
    fingerprint TEXT NOT NULL,      -- sizes and modification times
    imported_at INTEGER NOT NULL,
    reader_version INTEGER NOT NULL,
    UNIQUE (app, kind, path)
) STRICT;

CREATE TABLE play_history_sessions (
    id INTEGER PRIMARY KEY,
    app TEXT NOT NULL,
    source_key TEXT NOT NULL,       -- Serato: the start second
    started_at INTEGER NOT NULL,    -- Unix ms, UTC
    ended_at INTEGER,
    utc_offset_s INTEGER,           -- NULL when the source has none
    device TEXT,
    seen_in INTEGER NOT NULL,       -- bits: 1 database, 2 session files
    last_seen_at INTEGER NOT NULL,
    UNIQUE (app, source_key)
) STRICT;

CREATE TABLE play_history_entries (
    id INTEGER PRIMARY KEY,
    session_id INTEGER NOT NULL REFERENCES play_history_sessions (id) ON DELETE CASCADE,
    loaded_at INTEGER NOT NULL,
    released_at INTEGER,
    deck INTEGER,
    occurrence INTEGER NOT NULL DEFAULT 0,
    marked_played INTEGER CHECK (marked_played IN (0, 1)),
    path TEXT, file_name TEXT, stream_uri TEXT,
    title TEXT, artist TEXT, album TEXT, genre TEXT,
    bpm REAL, musical_key TEXT,
    file_size INTEGER, duration_ms INTEGER,
    seen_in INTEGER NOT NULL
) STRICT;
CREATE UNIQUE INDEX play_history_entries_identity
    ON play_history_entries (session_id, loaded_at, ifnull(deck, 0), occurrence);

CREATE TABLE play_history_matches (
    entry_id INTEGER PRIMARY KEY REFERENCES play_history_entries (id) ON DELETE CASCADE,
    track_id INTEGER NOT NULL REFERENCES tracks (id) ON DELETE CASCADE,
    method TEXT NOT NULL,           -- 'path', 'file_name', 'stem', 'artist_title'
    matcher_version INTEGER NOT NULL
) STRICT;
CREATE INDEX play_history_matches_track ON play_history_matches (track_id);

-- The DJ's own label, keyed by a set's first entry so it survives a rule change.
CREATE TABLE play_history_set_labels (
    first_entry_id INTEGER PRIMARY KEY REFERENCES play_history_entries (id) ON DELETE CASCADE,
    label TEXT NOT NULL CHECK (label IN ('gig', 'practice', 'ignored')),
    labeled_at INTEGER NOT NULL
) STRICT;
```

These tables get no companion revision triggers: history stays on the Mac and isn't synced to phones or a home server. A rule change can move a set's first entry, in which case its label applies to whichever set now contains that entry.

## Page

A new **History** view under Sets in the sidebar, with three levels as tabs. A period picker (all time, 12 months, 90 days) and an "all sets, gigs only, practice only" filter apply to all of them. It stays mounted, and draws the last report at once while a new one loads.

**Overview**, for anyone. One sentence ("You've played 1,042 different tracks in 118 sets"), four numbers, plays by month, ten most played tracks with covers, tracks not played lately, and the latest sets. No tables, jargon or percentages without a plain sentence.

**Explore**, for a DJ with a question.

- **Tracks:** plays, sets, first and last played, what usually came before and after it, and its vibes. Never played and quality-flagged tracks are filters.
- **Sets:** a list, then one set as an ordered track list with BPM and key by play order, pace, and the label control.
- **Transitions:** pairs you return to, key moves and BPM moves, each beside its chance baseline.
- **Vibes:** how much of each vibe has been played. Read only.

**Data**, for power users. The full entry log with every stored field and why an entry wasn't counted, sortable and filterable. Distributions of time on deck, pace, BPM and key change. The two thresholds, adjustable, with the effect on the totals shown live. Match rates by tier and a list of unmatched files. A definition of every metric, with its formula, denominator, minimum and coverage. Export of entries, plays, sets, tracks and pairs as CSV, and the whole report as JSON.

**Reuse:** `TrackTable`'s virtualized rows (`@tanstack/react-virtual`), `InfoButton` with new entries in `lib/explanations.ts` for the definitions, the verdict badges, the key display setting, `ContextMenu` and `TrackDetailsPanel` for a track, and the CSS variables of all three themes. There is no chart library in the app. The charts are bars, a histogram and a step line, so plain SVG components are enough. Each needs a text alternative.

**First run:** an empty state that says what is read, that Serato's files are never changed, and one **Import from Serato** button. Later visits refresh by themselves when the source changed.

**Elsewhere, kept modest:** a "Played 12 times in 9 sets, last in May" line in track details that opens the track in History, and an optional Plays column in the library table, off by default.

## CLI

```text
overtone-cli history import [--serato-master PATH] [--serato-dir PATH]
overtone-cli history summary [--since DATE] [--until DATE]
overtone-cli history tracks | sets | transitions | vibes [--limit N]
overtone-cli history show SET
overtone-cli history export --format csv|json --table entries|plays|sets|tracks|pairs
```

All take `--json`, which prints only the payload. The rule options `--min-seconds` and `--max-gap` match the page's. Reports are the same types the app uses.

## Tests

All fixtures are synthetic. A builder in the test code writes a small `master.sqlite` with Serato's history columns and a matching set of `.session` files from one description of a night, so the two readers can be compared.

- **Readers:** repeated blocks, missing end, negative offset, unknown fields, truncated file, odd-length UTF-16, both path spellings, a streaming entry, a missing column.
- **Reconciliation:** each case in the table above, importing twice, either source first, a session that grew since the last import, history cleared in Serato, two loads in one second on one deck.
- **Safety:** the source folder is byte-identical afterwards with no new files, a copy with a `-wal` is read, and a source that changes during the copy is retried.
- **Matching:** each tier, a reused file name with different tags, two candidates, a track removed and rescanned.
- **Rules:** values on both sides of every threshold, a deck left loaded overnight, midnight, a time zone change, single-deck listening.
- **Statistics:** hand-computed answers on a small history, every minimum on both sides, and the exact pair baseline compared with enumerating every order of a short set. Property tests: totals equal the sum of their parts, and entry order doesn't matter.
- **Migration** from 28, the CLI's JSON, and the page's empty, small-sample and full states.

Checks for a person: import while Serato is playing, compare one set with memory, and find out when Serato marks a track played.

## Open questions

- Serato DJ 3 without 4 was tested only through the older files that 4 left behind.
- External drives have their own `_Serato_` folder. Whether any of them gets its own history is unknown; the reader can look and take what it finds.
- Local time for sessions with no recorded offset needs a time zone lookup in Rust for the CLI. `time` is already in the lockfile, and `jiff` is the alternative to survey before choosing.
