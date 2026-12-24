# Collection import evaluation

Test whether the importer reduces the work of carrying a DJ's existing organization into Overtone. Measure the [matching proposals](collection-import-matching.md) and the full [import and re-import workflow](collection-import.md) separately so improvements can be traced to a specific change.

## Library corpus

Commit synthetic manifests using opaque track IDs, relative source segments, and only the metadata necessary for a test. The [collection snapshot exporter](../scripts.md#collection-snapshot) produces structure-only JSON for local evaluation. The synthetic folder fixtures include labeled decisions for the matcher. Generate tiny audio fixtures and separate working directories for scanner integration. Use real layouts as inspiration and have each consenting DJ define acceptable outcomes for their own collection.

| Fixture | What it should exercise |
| --- | --- |
| Genre with selection tiers and mixed branches | Repeated `My Favourite` / `Everything Else` pairs, one-sided exceptions, direct tracks in tiers, selective indexing, and unrelated album and disc folders at the same root. |
| Deep filesystem-first library | Direct tracks alongside subfolders, mixed depths, a song deliberately present in separate physical copies, and weak genre tags. [Pedro Estrela's workflow](https://pestrela.github.io/dj_kb/os_folders/) |
| Genre, era, and overlap | Years under only some genres, cross-cutting energy and timing labels, and event or theme crates. [Serato DJ interviews](https://the-drop.serato.com/culture/how-serato-djs-organize-their-crates/) |
| Flat storage with playlist-based curation | Indexing flat tracks, skipping samples, and abstaining when folder structure gives no evidence of the playlists. Reuse the layout to evaluate a future playlist adapter. [Harrison Ripps's workflow](https://harrisonripps.com/2025/03/30/dj-music-management-best-practices.html) |
| Set history and smart playlists | Overlapping membership by gig, genre and BPM. Phase one recognizes only available folder evidence. Playlist ordering and dynamic rules are benchmarks for future adapters. [Crossfader workflows](https://wearecrossfader.co.uk/blog/organise-dj-music-collection/) |
| Purchase batches and mixed archives | Store and year folders treated as source organization by one DJ and browsing structure by another. Include multidisc sets, artwork folders, compilations, and genre-looking album names. Based on Radley Marx's iTunes workflow, whose page is no longer online. |

Include `DnB` aliases, transposed letters, Unicode normalization, same-label leaves under different parents, `Garage` versus `UK Garage`, `Bass` versus `Bass House`, `Liquid DnB` versus `DnB`, `CD1` versus `CD2`, and fuzzy tie cases. Cover empty and unreadable branches, symlinks according to scanner policy, nested or overlapping roots, duplicates and edits, and disconnected volumes. Include a larger generated tree with repeated conventions and noisy branches for latency and memory measurements.

For pilot libraries, collect a structure snapshot with consent. Use real folder labels in a private snapshot to evaluate spellings, aliases, and normalization. Keep such snapshots local or in an agreed private location. Omit absolute paths, audio, track names, and unrelated tags. For a shareable snapshot, use structural pseudonyms that preserve repeated labels and parent relationships. Ask for approval before retaining specific aliases or use equivalent synthetic examples. Split development and holdout data by whole library before tuning, including variants and repeat imports of each library in the same partition. Keep a flat or playlist-based, a folder-first, and a mixed case represented in the pilot. A public audio corpus can supply metadata distributions for scale tests. The owner of a library is the source of truth for how it should map.

## Label the expected outcomes

Record source folder roles, acceptable mappings or abstentions, indexed and skipped track IDs, direct assignments, branch membership, and expected re-import diffs. Allow multiple acceptable outcomes where the DJ wants them. Include expected Double candidate IDs. For the evaluation of a future adapter, record playlist-level expectations such as order and rule semantics separately.

## Compare proposals and effort

- Compare exact tree mirroring, manual mapping, and the detector with progressively enabled normalization, aliases, recurring patterns, and fuzzy suggestions. Show where each signal improves the result and where it introduces review work.
- For label suggestions, report top-1 and top-3 candidate recall. For surfaced batch proposals, report precision and coverage, including abstentions. At the import level, count wrong merges and splits, unexpected inclusions and omissions, and actions needed to reach an acceptable plan. Report per-library averages and archetype breakdowns with denominators so the largest library cannot hide failures elsewhere.
- In pilot sessions, record corrections, previews revisited, and time to acceptable plan. Record preview latency separately on the generated large fixture and opted-in local libraries, with median and p95 where the sample size supports them. Calibrate quality targets on the labeled data before promising an accuracy or speed threshold.

## Correctness gates

- Preview and cancel leave the catalog and source files intact. Apply commits the approved change together. A stale or failed apply leaves no partial approved mapping. Verify this with a temporary library and a fault before commit.
- Unchanged re-import is a no-op. Re-import follows moved destination IDs, preserves manual changes, detects deleted destinations, and asks before applying new branch decisions. One unavailable or incomplete branch cannot erase existing membership. Fuzzy matches and collisions require review.
- Branch aggregate counts and Double candidate sets equal the expected unique track-ID sets. Test a multi-vibe track, a direct parent track, siblings, an untagged Deck A, and a moved or deleted selected scope.
- During implementation, record human checks in the [manual verification checklist](../manual-verification.md) in the feature commit. Check preview explanations, bulk override workflow, keyboard tree moves, layout at default and minimum sizes, and Double behavior while playing. If an export projection changes, verify it with a throwaway library in the affected DJ app.

## Run a private snapshot

Use the exact-label mode of the [snapshot exporter](../scripts.md#collection-snapshot) to check the planner against real folder conventions. The test constructs discovery records from the JSON in memory, uses a scratch database, and prints aggregate counts. Run it from the repository root.

```bash
OVERTONE_COLLECTION_SNAPSHOT="$PWD/local/collection-snapshot-real-labels.json" \
  cargo nextest run --locked --workspace -E 'test(evaluates_local_snapshot_without_opening_audio)' --run-ignored ignored-only --no-capture
```

Use the actual app preview to label which proposals you would accept, change, or skip. The count-only test checks execution and scale. It needs owner-supplied acceptance decisions to measure match quality.

## Results so far

| Date | Library | Setup | Result |
| --- | --- | --- | --- |
| December 23, 2026 | One DJ's local clone: 1,151 files in 77 folders, and 78 Serato crates with at least one of those files | Default rules, with crate paths pointed at the clone | 22 crates matched a vibe by name and tracks, 8 by tracks only, and 48 had no match. Matching against folders in the import or against the same vibes in the catalog gave the same result. |

Before the last level of a name counted as evidence, 3 of those 30 matches could be approved in bulk. The other 27 needed individual decisions, although 19 had the same name and mostly the same tracks as their vibe. The 8 that remain have different names, including a genre crate that holds exactly one album's tracks. Reading both sources again took 81 ms with a warm disk cache in a debug build, and planning from the snapshot took 27 ms.

These counts show how much the matcher offers, not whether the DJ agrees. Record accepted, corrected and rejected suggestions for this library, and repeat the import with at least one flat or playlist-based library and one mixed library, before tuning the 60% minimum or keeping mirroring as the default for new folders.
