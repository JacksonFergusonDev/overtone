# Library backups and recovery

Open **Settings > Library backups** to save a snapshot, compare it with your current library, or export a portable archive. Snapshots include your library database, including Vibes, memberships, quality reviews, metadata overrides, play history, and settings. Keep a separate copy of your audio files.

## Save snapshots

Overtone checks for an automatic snapshot when it opens a library with tracks or Vibes and periodically while the desktop app is open. It saves one if the latest snapshot is at least a day old. It also saves a snapshot before a database upgrade, a collection import, a Vibe rename or deletion, a membership edit involving at least ten tracks, forgetting a track, or a recovery. A failure to save one of these pre-change snapshots stops the edit or upgrade.

Choose **Create snapshot** to save one at any time. **Verify** copies the selected snapshot to a temporary location and checks that this version of Overtone can open it. This leaves your live library alone.

The retention defaults keep up to 20 snapshots and 2 GiB, with the newest snapshot kept even if it exceeds the storage limit. You can change either limit in Settings. Retention applies to the snapshots in the folder next to your library database, for example `library.sqlite.backups/`. Export any snapshot you want to keep independently of retention.

## Find and recover changes

**Change history** lists Vibe edits, memberships, quality reviews, and metadata overrides recorded since this feature was added. Filter by edit type to find a change.

1. Choose a snapshot and select **Compare with current library**.
2. Check the snapshot and current values, then select the rows you want to recover.
3. Choose **Recover selected** and confirm. Overtone saves your current library before applying the selection. If those values have changed since the preview, compare the snapshot again.

Include the relevant parent and child Vibes when restoring a nested branch. Recover memberships only for tracks that still match their saved library records. Vibes created after the snapshot are kept. Recovering a review updates its human decision and leaves the current analysis in place. Recover organization that syncs from another library on the device that shares it. Recovery operates on library records, so audio, embedded tags, and external DJ databases stay as they were.

Backups taken before the first upgrade that adds this feature support verification and archive restore. Selective recovery needs the library identity recorded in later snapshots.

## Move a library to another computer

1. Choose **Export library** to save the current library or **Export snapshot** to save an older state. The archive is a single SQLite file. Keep it private because it contains your library data and absolute file paths. Exported archives clear companion credentials and automatic sharing.
2. Copy the archive and your audio files to the other computer. Use the same absolute paths for your audio and library folders so the restored tracks can find them.
3. In a new, empty copy of Overtone, choose **Import library** and select the archive. For a computer that already has a library, use the CLI to restore to a new database path. The import preserves the source library's organization and history. If you want to share the restored library, enable sharing and pair your devices again.

## CLI

Use `overtone-cli backup --help` for the full command list. All backup commands support `--json`.

```bash
overtone-cli backup create
overtone-cli backup list
overtone-cli backup policy --keep 12 --max-mib 2048
overtone-cli backup verify SNAPSHOT_ID
overtone-cli backup preview SNAPSHOT_ID
overtone-cli backup recover SNAPSHOT_ID --select CHANGE_ID
overtone-cli backup history --kind membership
overtone-cli backup export Library.overtone-backup
overtone-cli backup verify-archive Library.overtone-backup
overtone-cli --library ./restored/library.sqlite backup restore Library.overtone-backup
```

Repeat `--select` to recover several changes from one preview. `backup import` fills an empty library in place. `backup restore` creates a separate database and refuses an existing destination.
