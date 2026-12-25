# Play history: what counts, how it's matched, and which statistics survive

Overtone imports Serato's play history, stores it in its own library, and shows it on the **History** page and through `overtone-cli history`. The [plan](../plans/play-history.md) records what Serato stores and what was checked before building. This file records what was decided and measured. All counts come from read-only clones of one DJ's Serato folder and Overtone library, so treat the thresholds as fitted to one person until a second history has been looked at.

## The fact everything rests on

Serato records when a track was loaded and when that deck was next loaded. It doesn't record when a track was heard, faded in or faded out, and it doesn't record the pitch fader. So time on deck is never called play length, BPMs are the tracks' own, and nothing on the page claims a mix length or a mix-out point.

## Rules

One place, `crates/core/src/play_history/plays.rs`, decides what counts. The page, the CLI and the exports all send the same `HistoryQuery` (rules, period, set filter) to it, and a test checks that the report, log, CSV, track, set and comparison views agree for every kind of filter.

- **Play:** marked played by Serato, at least 60 seconds on deck, and not the same track again within 30 minutes. Moving 60 to 45 or 90 seconds changes the totals by about 5% and keeps 48 to 50 of the top 50 tracks.
- **Set:** plays in one Serato session with no gap over 30 minutes, and at least 5 of them.
- **Time playing:** the time from each play to the next, counting at most 10 minutes for one track. The last counts its time on deck, up to 4 minutes. It's an estimate and is shown rounded, as "about 120 hours".
- **Period:** a set belongs to the local date it started, so one that passes midnight isn't split.
- **Labels:** gig, practice and ignored are the DJ's own and are never guessed. An ignored set leaves every statistic and stays in the log. A label sits on the set's first entry, so it survives a rule change. The gig, practice and mixed filters leave out plays that aren't in a set.

The three thresholds can only be changed on the Data level, and go back to the defaults at the next start.

## Storage

Migration 29 stores sources, sessions, entries and set labels. Nothing derived is stored: plays, sets, matches and statistics are worked out on every request. The plan had a table of matches. It was dropped because matching the whole history takes milliseconds and a stored match goes stale whenever a file is moved, retagged, added or removed.

History that disappears from Serato stays in Overtone. The tables have no companion triggers, so nothing goes to phones or a home server.

## Reading Serato safely

- `master.sqlite` is copied with its `-wal` into a temporary folder and only the copy is opened, because SQLite can create files beside a database it opens. The size and modification time are compared before and after, and `PRAGMA quick_check` runs on the two history tables of the copy. If either fails it tries again, three times in all, then reports an error and stores nothing from that place.
- The older `.session` files add the UTC offset and the controller name, and are the only source for Serato DJ 3. One damaged file is reported and doesn't lose the others.
- One import is one transaction, and importing again changes nothing.
- The first import needs a click. After that, opening the page looks only at places already imported from, and reads them only if their size or modification time changed.

A test copies a database 8 times while another thread writes to it in WAL mode, and checks that every copy holds whole transactions. Importing while the real Serato is playing is on the [manual checklist](../manual-verification.md#play-history).

## Matching

Tiers, in order: same path, same file name, same name with another extension, artist and title. A tier below the path needs exactly one candidate, and a file name also needs the title, BPM (allowing half and double) or key to agree. Two candidates are left unmatched and reported as such.

Measured on clones of the current Serato history and Overtone library (1,152 tracks):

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

Plays without a match still count everywhere except where an Overtone track is needed (vibes, played and owned, quality flags, not played). Those say how many plays they cover.

## Statistics added after the plan

Each had to hold up on the real history and have an honest minimum. The figures are from the measurement above.

| Statistic | Minimum | On this history | Decision |
|---|---|---|---|
| New tracks per set | 5 sets after the first 10 | 859 of 1,935 (44%) | Kept. The first 10 sets are shown as early and left out of the total, because everything looks new at the start of a record |
| Shared with the set before, and similar sets | 2 sets | 72 of 121 sets share nothing | Kept as a count per set, the most similar sets, and a grid of the latest 40 |
| First, busiest and last month of a track | 5 plays for the busiest | | Kept as a strip of plays by month. No "phase" labels: they would be guesses |
| Gini and effective tracks | 50 plays | 0.42 against 0.29 by chance, and 479 tracks against 810 | Kept beside their baselines |
| Played and owned | Half the plays and half the library have the tag | Record label fails (33% of plays) and shows only its coverage | Kept for BPM, key, decade, artist, label and genre |
| Played together | 3 sets for each track, 3 shared | 22,791 pairs tested, 38 pass, at most about 10 expected by luck | Kept, with both numbers in the sentence above the list |
| Key move grid and BPM moves by direction | 100 and 30 changes | 827 up, 844 down, 308 the same | Kept as distributions. There's no tendency to go up or down, so nothing says there is |
| Calendar | 1 play | | Kept |
| Decks | 1 play | 98% on decks 1 and 2 | Kept as a plain table |
| Compare two years or sets | None | | Kept |
| Artists | 1 play | 637 artists | Kept. The artist is the tag as written, so "A & B" is its own artist. Splitting names would guess |

The [plan](../plans/play-history.md#rejected) lists what was rejected and why, such as best openers, peak-time tracks and seconds played. Three more were rejected while building:

- **A false discovery rate for pairs played together.** At 5% (Benjamini-Hochberg) no pair survives, because with a few dozen sets one pair can't reach that much evidence. A plain list of what passed, beside what luck would pass, says more than an empty one.
- **A trend in new tracks.** The share per block of 12 sets goes 88, 56, 24, 47, 72, 37, 55, 30, 28, 44%. It moves with busy spells, so a line through it would mislead.
- **Weekday or hour as a finding.** The spread is what chance gives. The counts are there, with a sentence saying so.

### Chance baselines

All are exact and use no random numbers, so a report is the same every time.

- **Key, BPM and pairs:** the same sets in a random order. In a set of `n` plays any ordered pair is adjacent with probability `1/n`. Half of key changes go to a near key against 28% by chance, 72% stay within 6% BPM against 55%, and 33 pairs return in 3 or more sets against 2.5.
- **Concentration:** each play picks at random from a crate just big enough that as many tracks get played as really were. Picking from the played tracks alone looked simpler and was wrong: every track in the history has been played at least once, and random picks miss some, so the two curves crossed. The top tenth of tracks gets 37% of plays against 21%.
- **Played together:** the expected number of shared sets given how many sets each track is in and how long the sets are, with a Poisson tail under 1 in 1,000. This doesn't know that tracks played in the same few months end up together. In tests that shuffled plays only among nearby sets, 0 or 1 pair passed.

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
