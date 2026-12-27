# Play history

**History** shows what you've played in Serato: which tracks, in which sets, and how you mixed them. Overtone only reads Serato's files, so Serato can stay open and nothing in it changes. The history stays on the computer that imported it. It isn't sent to your phone or a home server.

## Import your history

Open **History** and choose **Import from Serato**. Overtone reads the history of Serato DJ 4 and the session files that Serato DJ 3 and earlier leave in the `_Serato_` folder.

After that, opening the page picks up new sets by itself. If you clear the history in Serato, Overtone keeps what it has already read.

## Three levels of detail

- **Overview** has your totals, plays by month, your most played tracks, your latest sets, and tracks you used to play often but haven't lately.
- **Explore** has lists. Under **Tracks**, choose a track to see when you played it and what you usually play before and after it. Under **Sets**, choose a set to see its track list, BPMs, and keys. **Transitions** shows the pairs you return to and how often you stay in key. **Vibes** shows how much of each vibe you've played.
- **Data** has everything else: a calendar, how much you lean on favorites, how alike your sets are, your plays beside your library, key and BPM moves, a comparison of two years or sets, and the full log. Most charts have a button that shows them as a table.

The period and set filters at the top apply to the listening statistics. **Data**, **Matches** reviews files from your entire history.

## What counts

- **A play** is a track Serato marked as played that was on deck for at least 60 seconds. If you load the same track again within 30 minutes, with no other play in between, it's still the same play.
- **A set** is at least 5 plays with no more than 30 minutes between loads.

To change these, open **Data**, then **Rules and export**. The same page lists the files your history comes from, anything in them that couldn't be read, what was left out, how plays were matched to your library, and what every number means.

Serato records when you loaded a track and when you next loaded that deck. It doesn't record what the crowd heard, how long you mixed, or where the pitch fader was. So **Time playing** is an estimate, and BPMs are the tracks' own.

When a number could be luck, the page says what luck alone would give. With only a few sets, it shows counts and tells you that more are needed.

## Label your sets

Choose a set under **Explore**, **Sets**, and label it **Gig** or **Practice** to filter by it later. **Ignored** takes a set out of every number, such as a night when someone else used your computer. You can find it again with the **Ignored** button above the list. A label stays with that night when you change the rules. If you label a set while you're still playing it, tracks you play later in the same Serato session aren't part of the label and still count.

## Review matches to your library

Under **Data**, **Rules and export**, look for **Found in your library**. It shows how Overtone found each file and separates streamed plays, several possible matches, weak evidence, rejected matches, and files with no candidate. Plays without a link still count under the name Serato recorded. Features such as **Vibes** use plays linked to library tracks.

Open **Data**, **Matches** and choose a recorded track. Overtone compares paths and folders, file names across formats, and artist and title tags. Suggested library tracks show the matching evidence and any conflicting tags or duration. **Link track** confirms a match. Use **Find another library track** if the file you want is missing from the suggestions. **Reject** records a candidate you know is wrong, and **Undo rejection** restores it for review. Turn on **Include automatic matches** to review a link Overtone made.

A decision applies to repeated loads with the same recorded file details. Loads with different recorded file sizes or durations are reviewed separately, as are loads without a path. You can use **Clear link** to return a manual link to automatic matching. After you scan your library, Overtone checks for new matches and keeps your decisions.

## Show plays elsewhere

The track inspector says how often you've played a track. To add a **Plays** column to the track lists, open **Settings**, then **Appearance**.

## Command line

```text
overtone-cli history import
overtone-cli history summary --since 2025-01-01
overtone-cli history tracks --limit 20
overtone-cli --json history reconcile --search "Track Title"
overtone-cli history associate 42 17
overtone-cli history reject 42 23
overtone-cli history clear-decision 42 23
overtone-cli history export --table plays > plays.csv
```

Use the history entry ID from `history reconcile` and the Overtone track ID shown beside a candidate or in the library. Add `--all` to include automatic matches. Use `--limit` and `--offset` to page through the results.

In CSV exports, text that starts with `=`, `+`, `-`, `@`, a tab, or a carriage return gets an apostrophe in front, so a spreadsheet shows a title like `=1+1` instead of running it as a formula. Numbers are left as they are.

Add `--json` for output a script can read. `overtone-cli history definitions` explains every number.
