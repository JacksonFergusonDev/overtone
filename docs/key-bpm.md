# Key and BPM

Overtone shows each track's key and BPM in the library, taken from the first place that has them:

1. **The file's tags:** the standard key and BPM tags (`TKEY` and `TBPM` in MP3, AIFF, and WAV, `INITIALKEY` and `BPM` in FLAC, and their M4A equivalents). Serato, Mixed In Key, and most taggers write these.
2. **Other data in the file:** Mixed In Key's own key data, Serato's analysis data, and key or BPM tags that some taggers write under a nonstandard name.
3. **Serato's library**, then **Traktor's collection**, then **Rekordbox's library**, for tracks those apps have analyzed but whose files don't carry the values. Rekordbox never writes key or BPM into files, so for tracks analyzed only in Rekordbox this is the only source.

Keys show in Camelot notation (`8A`) whatever notation the source used (`Am`, `A minor`, `1m`). Hover over a key to see its musical name, its Open Key notation, and where it came from. A key Overtone can't read shows as written.

## When sources disagree

DJ apps and Mixed In Key often detect different keys for the same track, and sometimes half or double the BPM. Overtone shows the first source's value, underlines it with a dotted line when another source differs, and lists what the others say when you hover. The track's inspector (press `i`) lists every source under **Key and BPM by source**.

BPMs within 1 of each other count as the same, because apps round differently and M4A files store whole numbers.

## Where the DJ apps' values come from

The desktop app reads the DJ apps' libraries when it starts and after each scan. You don't need to close the apps: their files are only read, and databases are copied before Overtone opens them.

- **Serato DJ 4:** `~/Library/Application Support/Serato/Library/master.sqlite`. Older versions: `database V2` in `~/Music/_Serato_` and in `_Serato_` on each connected drive.
- **Traktor:** the newest `collection.nml` under `~/Documents/Native Instruments`.
- **Rekordbox 6 and 7:** `~/Library/Pioneer/rekordbox/master.db`.

Tracks are matched by file path, so a track shows the DJ app's value only if the app knows it at the same location. If an app's library can't be found (for example, a drive is unplugged), Overtone keeps the values it read last time.

To read the libraries from the command line, or from other locations:

```bash
overtone-cli key-bpm
```

```bash
overtone-cli key-bpm --rekordbox /path/to/copy/master.db --skip traktor
```

`overtone-cli ls` and `overtone-cli show <track>` show the same key and BPM as the app, and `show` names the source.

Overtone never writes key or BPM into DJ app libraries, and reading them never changes your files.
