# Play history: what counts, how it's matched, and which statistics survive

Overtone imports Serato's play history, stores it in its own library, and shows it on the **History** page and through `overtone-cli history`. The [plan](../plans/play-history.md) records what Serato stores and what was checked before building. This file records what was decided and measured. All counts come from read-only clones of one DJ's Serato folder and Overtone library, so treat the thresholds as fitted to one person until a second history has been looked at.

## The fact everything rests on

Serato records when a track was loaded and when that deck was next loaded. It doesn't record when a track was heard, faded in or faded out, and it doesn't record the pitch fader. So time on deck is never called play length, BPMs are the tracks' own, and nothing on the page claims a mix length or a mix-out point.

## Rules

One place, `crates/core/src/play_history/plays.rs`, decides what counts. The page, the CLI and the exports all send the same `HistoryQuery` (rules, period, set filter) to it, and a test checks that the report, log, CSV, track, set and comparison views agree for every kind of filter.

- **Play:** marked played by Serato, at least 60 seconds on deck, and not a repeat: the same track loaded again within 30 minutes with no other play in between. A track that comes back after another one counts again, as an A, B, A mix is two plays of A (64 cases in the history below). Moving 60 to 45 or 90 seconds changes the totals by about 5% and keeps 48 to 50 of the top 50 tracks.
- **Set:** plays in one Serato session with no gap over 30 minutes, and at least 5 of them.
- **Time playing:** the time from each play to the next, counting at most 10 minutes for one track. The last counts its time on deck, up to 4 minutes. It's an estimate and is shown rounded, as "about 120 hours".
- **Period:** a set belongs to the local date it started, so one that passes midnight isn't split.
- **Labels:** gig, practice and ignored are the DJ's own and are never guessed. An ignored set leaves every statistic and stays in the log. A label is stored on every load of the set's night, counted or not: from its first play to its last, and the loads just outside that don't count under today's rules. So it holds when a rule change drops the first play or splits the set. When rules bring labels together, two different labels never share a set: the set is divided where the label changes. A gig or practice set takes in unlabeled plays beside it, such as those played after it was labeled. An ignored set doesn't, so only what was ignored leaves the statistics. The gig, practice and mixed filters leave out plays that aren't in a set.

The three thresholds can only be changed on the Data level, and go back to the defaults at the next start.

## Storage

Migration 29 stores sources, sessions, entries and set labels. Plays, sets, automatic matches and statistics are worked out on each request against the current library. Migration 31 adds explicit associations and rejections keyed by recorded path and the file and tag evidence used for matching. Different sizes, durations or other evidence form separate review groups. Loads without a recorded path use their entry ID. Reviewed loads keep their decision group when a later import updates their metadata. Decisions reference the library track ID. Marking a library file missing keeps the track record and its decisions. Removing the track record removes those decisions.

History that disappears from Serato stays in Overtone. The tables have no companion triggers, so nothing goes to phones or a home server.

## Reading Serato safely

- `master.sqlite` is copied with its `-wal` into a temporary folder and only the copy is opened, because SQLite can create files beside a database it opens. The size and modification time are compared before and after, and `PRAGMA quick_check` runs on the two history tables of the copy. If either fails it tries again, three times in all, then reports an error and stores nothing from that place.
- The older `.session` files add the UTC offset and the controller name, and are the only source for Serato DJ 3. One damaged file is reported and doesn't lose the others.
- A time before 2000 or more than a day after the import can't be right. A load with one is left out, a release time with one is dropped, and the place is reported as partly read. The message is stored with the place, so it still shows when the file hasn't changed since. Charts by month and week are bounded too, so one wrong date can't make centuries of them.
- Two computers can start in the same second. Sessions with the same start merge only if one deck was loaded with the same title or path at the same moment in both.
- One import is one transaction, and importing again changes nothing.
- The first import needs a click. After that, opening the page looks only at places already imported from, and reads them only if their size or modification time changed.

A test copies a database 8 times while another thread writes to it in WAL mode, and checks that every copy holds whole transactions. Importing while the real Serato is playing is on the [manual checklist](../manual-verification.md#play-history).

## Matching

Automatic matching considers the exact path, the same file name under two matching parent folders, the same file name, the same stem with a different audio extension, artist and title, and punctuation-normalized names and tags. The path comparison ignores slash spelling and normalizes Unicode, while the suffix comparison can follow a drive change. Present tracks take precedence over missing records. Lower tiers require corroboration from recorded metadata, duration, same-format size, or tempo and key. Known disagreements in title, artist, duration or filename version text prevent an automatic match. The duration tolerance is two seconds, and tempo comparison allows half and double time. Normalization folds case and separators while preserving words that distinguish edits and remixes. Candidate rank is a rule-based confidence label. Only a unique eligible candidate at the strongest tier is linked, with same-format file size as the tiebreaker. Rejecting the chosen track leaves the load open for review, and rejecting a candidate in a tie cannot decide the tie.

The original matcher was measured on clones of Serato history and an Overtone library with 1,152 tracks:

| Match | Loads (4,552) | Plays (2,314) |
|---|---|---|
| Same path | 0 | 0 |
| Same file name | 2,752 | 1,361 |
| Same name, other extension | 1 | 0 |
| Artist and title | 32 | 18 |
| Several tracks fit | 10 | 7 |
| Not in the library | 1,609 | 851 |
| Streamed | 148 | 77 |

So 60% of plays match, or 62% without streamed ones. The plan's stand-in, Serato's own list of 6,670 files, gave 88%. The difference is the library: this one holds 1,152 files, under a different folder from the one Serato plays from, which is also why no path matches. A looser comparison of names (letters and digits only) finds no further matches, so the remaining plays are of tracks the library doesn't have. Of the file name matches, 99% carry the same title in both, or one title inside the other.

Those clones were unavailable during reconciliation development. Deterministic tests cover drive and folder relocation, format conversion, punctuation differences, reused names and conflicting versions, tied candidates, persisted decisions and a subsequent scan. The earlier measurement remains the baseline for a future comparison with a read-only Serato copy.

Plays without a match still count everywhere except where an Overtone track is needed (vibes, played and owned, quality flags, not played). Those say how many plays they cover.

**Not played lately** picks its candidates from the sets you're looking at, but judges when a track was last played by the whole history. Judged inside the filter, 12 of 38 tracks listed under "Mixed on two decks" had been played since.

## Statistics added after the plan

Each had to hold up on the real history and have an honest minimum. The figures are from the measurement above.

| Statistic | Minimum | On this history | Decision |
|---|---|---|---|
| New tracks per set | 5 sets after the first 10 | 859 of 1,935 (44%) | Kept. The first 10 sets are shown as early and left out of the total, because everything looks new at the start of a record |
| Shared with the set before, and similar sets | 2 sets | 72 of 121 sets share nothing | Kept as a count per set, the most similar sets, and a grid of the latest 40 |
| First, busiest and last month of a track | 5 plays for the busiest | | Kept as a strip of plays by month. No "phase" labels: they would be guesses |
| Gini and effective tracks | 50 plays | 0.42 against 0.29 by chance, and 479 tracks against 810 | Kept beside their baselines |
| Played and owned | Half the plays and half the library have the tag | Record label fails (33% of plays) and shows only its coverage | Kept for BPM, key, decade, artist, label and genre |
| Played together | 3 sets for each track, 3 shared | 22,791 pairs tested, 163 pass, about 4 expected by luck | Kept, with both numbers in the sentence above the list |
| Key move grid and BPM moves by direction | 100 and 30 changes | 827 up, 844 down, 308 the same | Kept as distributions, with a bar of its own for no change: inside "0% to +2%" it looked like a tendency to go up. There's no tendency to go up or down, so nothing says there is |
| Calendar | 1 play | | Kept |
| Decks | 1 play | 98% on decks 1 and 2 | Kept as a plain table |
| Compare two years or sets | None | | Kept |
| Artists | 1 play | 637 artists | Kept. The artist is the tag as written, so "A & B" is its own artist. Splitting names would guess |

The [plan](../plans/play-history.md#rejected) lists what was rejected and why, such as best openers, peak-time tracks and seconds played. Three more were rejected while building:

- **A false discovery rate beside pairs played together.** The page says how many pairs passed and how many luck would pass, which is the same information in plainer words: about 4 of 163.
- **A trend in new tracks.** The share per block of 12 sets goes 88, 56, 24, 47, 72, 37, 55, 30, 28, 44%. It moves with busy spells, so a line through it would mislead.
- **Weekday or hour as a finding.** The spread is what chance gives. The counts are there, with a sentence saying so.

### Chance baselines

All are exact and use no random numbers, so a report is the same every time.

- **Key, BPM and pairs:** the same sets in a random order. In a set of `n` plays any ordered pair is adjacent with probability `1/n`. Half of key changes go to a near key against 28% by chance, 72% stay within 6% BPM against 55%, and 33 pairs return in 3 or more sets against 2.5.
- **Concentration:** each play picks at random from a crate just big enough that as many tracks get played as really were. Picking from the played tracks alone looked simpler and was wrong: every track in the history has been played at least once, and random picks miss some, so the two curves crossed. The top tenth of tracks gets 37% of plays against 21%.
- **Played together:** the chance of each number of shared sets when one track keeps its sets and the other's are drawn again, averaged over which of the two is drawn. Longer sets are more likely to be drawn, by weights fitted so that every set keeps its size and every track its number of sets on average, and a set that already has the first track has one place fewer. A pair passes at odds under 1 in 1,000. What luck would pass is the sum, over every pair tested, of the odds at the smallest number of sets that would pass.

The first version of played together used a Poisson tail. It gives real odds to a track sharing more sets than it is in, so for tracks in 3 to 5 sets it asked for too much and expected too many: 38 pairs passed, with "about 10" expected, while shuffled histories passed 0.4. The new test was checked by swapping tracks between sets, which keeps every set's size and every track's number of sets and uses none of the arithmetic above:

| On the real history | Pairs that pass |
|---|---|
| As played | 163 |
| Expected by the page | 4.2 |
| 100 shuffles of all sets | 2.9 on average, 8 at most |
| 20 shuffles only between sets at most 5, 10 or 20 apart | 3.7, 4.2 and 2.8 on average, 7 at most |

The expectation is a little high, which is the safe side. The last row shows that tracks being popular in the same months doesn't explain the pairs. `luck_agrees_with_shuffled_sets` repeats the comparison on a synthetic history, within 3%.

## Time zones: `jiff`

Sessions without an offset need the local time at that moment, daylight saving included. Two crates were compared on an M3:

| | `jiff` 1.1.1 | `time` 0.3.55 |
|---|---|---|
| License | Unlicense or MIT | MIT or Apache-2.0 |
| MSRV | 1.85 | 1.88 |
| New crates | 2 (`jiff`, `jiff-core`) | Already in the lockfile, plus `num_threads` for local offsets |
| 1 million local offsets | 12 ms | 560 ms |
| With several threads running | Works | Can return an error on some Unix systems |

Both gave the same offsets. **`jiff`** was chosen because the app always has several threads, and because tests can pass any time zone.

## Charts

The app has no chart library, and bars, one line, a scatter line and a cell grid didn't justify one. `HistoryCharts.tsx` draws them as SVG. Each chart has a table behind a button, and the pointer or the arrow keys read out one mark at a time.

Every mark uses the accent color. Against the card behind it that is 6.7:1 in Overtone, 7.2:1 in Instrument and 4.5:1 in Sleeve, and axis text is at least 5.2:1. The accent and the gray look nearly the same to someone with deuteranopia (OKLab ΔE 1.8 in Overtone), so a bar to compare with is hollow and a chance line is dashed.

## Timings

On an M3 with other builds running, release CLI, whole process including start-up (15 ms):

| Step | Time |
|---|---|
| First import: copy, check, read both sources, store 4,552 entries | 103 to 113 ms |
| Import again | 85 to 132 ms |
| Load and work out the whole report | 90 to 113 ms |
| The entry log as CSV | 80 to 86 ms |

In headless Chromium with the real report, the Overview drew in 64 ms. Explore, Transitions, Mixing and the others took 17 to 82 ms, and Habits, with about 2,500 cells, 238 ms.
