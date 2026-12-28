# Review library health

Open **Library health** in the desktop sidebar. Use search and the category, severity, and status filters to find the issues you want to review. Open a finding to inspect its track or vibe or go to the related workflow.

| Category | What you can review |
| --- | --- |
| Audio | Spectral quality flags and tracks you marked for replacement, clipped runs, leading silence, and decoder errors from **Check files**. |
| Metadata | Missing artists or titles, artist spellings that differ in case or spacing, conflicting lookup suggestions, and existing key and BPM disagreements. |
| Files | Missing or inaccessible paths, duplicate audio payloads, and extensions that don't match. Use the **Duplicates** tool if you also want to compare possible edits and encodes. |
| Compatibility | The structural warnings in [DJ import checks](import-check.md), including damaged embedded Serato data and formats with limited DJ support. |
| Organization | Tracks without a vibe, empty vibe branches, and tracks outside your indexed folders. A manually imported track can intentionally live outside those folders. |
| Artwork | Missing covers, images that could not be read, covers over 4 MiB, unusually large image dimensions, and decodable covers below 300 pixels on either side. |
| Analysis | Files changed since scan, stale or failed quality audits, missing results, and pending integrity or import checks. |

Choose **Refresh health** to read current file paths and embedded covers, use the latest stored checks, and record a trend point. Run **Scan**, **Quality audit**, or **Check files** in **Settings** to update the underlying evidence, then refresh health again. Use **Re-audit all** if a failed or out-of-date result persists after auditing pending tracks. If a drive is disconnected, reconnect it before refreshing so health can check its files.

Select findings and choose **Dismiss selected** after review. Switch **Status** to **Dismissed** to select findings and restore them. A dismissal carries forward while the same finding is present with the same evidence. Dismissing a quality finding in health leaves the track's listening verdict available in the quality review. Health updates its own records and reads your audio files and stored analysis.

The trend history retains the last 90 refreshes, including the first time you open health. Each point records how many findings were open and dismissed in each category at that time. Refresh after review or cleanup to see the difference in history.

## Use the CLI

```bash
overtone-cli health --refresh
overtone-cli --json health --category compatibility --severity error
overtone-cli --json health --status dismissed --search "track name"
overtone-cli health dismiss <finding-id> <another-finding-id>
overtone-cli health restore <finding-id>
```

Copy IDs from the listing or the JSON `findings` array. By default you see open findings. Use `--status all` for both states. The JSON report includes the capture time and trend points in Unix milliseconds, and the review commands return the number of findings updated. The desktop app and CLI share findings and review state when pointed at the same library database.
