# Interrupted writes and restoring backups

Every write to DJ software goes through a journal (`crates/fs/src/journal.rs`), so a crash or power loss ends in either the state before the sync or the state after it. Restoring a backup uses the same path.

## What a crash could leave before

Each row is a crash after the named step, in the order the steps ran.

| Write | Steps on disk | What a crash left | Lost? |
| --- | --- | --- | --- |
| Rekordbox `master.db` | 1. copy and edit; 2. back up; 3. rename `-wal` to `-wal.overtone-stale`; 4. delete `-shm`; 5. rename the new file over `master.db`; 6. delete the parked WAL | After 1 or 2: the old database. **After 3 or 4: the old database without its WAL, so Rekordbox opens it without its newest changes.** After 5: the new database and a leftover file | Hidden from Rekordbox after 3 or 4; the parked file and the backup still held them |
| `masterPlaylists6.xml` | Only copied into the backup | Unchanged | No |
| Serato crates and `neworder.pref` | 1. back up; 2. replace each new or changed crate; 3. replace `neworder.pref`; 4. delete old crates | From 2 on, a half-applied set: some crates new, some old, or new crates missing from the order. Each crate is whole | No. Another sync completes it |
| Traktor `collection.nml` | 1. back up; 2. rename the new file over it | The old or the new file | No |
| Rekordbox XML export | 1. back up; 2. rename the new file over it | The old or the new file | No |

So Rekordbox had a real gap, Serato could be left incomplete but lost nothing (the test `syncing_again_repairs_a_sync_that_stopped_partway_without_a_journal` checks that another sync repairs it), and Traktor and the XML had no gap in the swap. Four weaknesses were common:

- Backups were never flushed to disk. After a power loss the live file could be new and its backup empty or missing. This was the only way any of the writes could lose data for good.
- Deleting crates wasn't followed by a folder flush, so a deleted crate could come back.
- The history kept showing the sync as running.
- A killed write could leave an `.overtone-*.tmp` file.

## The journal

1. Take a lock, so two Overtone processes don't write at once.
2. Check that each file still holds what the plan read, by size and BLAKE3.
3. Copy the files into the backup folder with a `manifest.json`, and flush them.
4. Write the new contents and then `journal.json` into `journal/` in Overtone's data folder, and flush them. From here the write is decided.
5. Replace the files one at a time through a temporary file and a rename, flushing each folder. Once the temporary file is ready, check right before the rename (or deletion) that the DJ app is closed and that no file of the write changed, appeared, or disappeared.
6. Make that check once more, then note in the journal that the write is done.
7. Record the result in the history, then delete the journal entry.

A crash before step 4 ends leaves the files alone. After it, recovery finishes the write. If a replacement fails without a crash, such as on a full disk, the write is undone, and the journal records that first so that a crash while undoing keeps undoing.

After step 6 the files are the DJ app's again. A crash between 6 and 7 leaves only bookkeeping, so changes the app makes then don't block anything.

In the crash tests, a small Serato sync passes 11 points where it can be stopped before the decision and 20 after it. `master.db` has 11 and 18, and Traktor and the XML have 5 and 10.

The journal is a file, not a table in Overtone's library, because the DJ data can outlive the library and the CLI may recover without a schema change.

### Swapping `master.db`

SQLite can't be asked to replace a database and its WAL together, so the order now makes every state between two steps a whole database:

1. Replace `master.db` with a copy that has its own WAL folded in. The old WAL still beside it holds pages the database already has.
2. Delete `-shm`, then `-wal`.
3. Replace `master.db` with the edited copy.

A write is refused when a `-journal` file exists, because that means Rekordbox itself stopped partway.

### When the DJ app opens partway

Opening a database can take a WAL out from under Overtone or put one beside a file it doesn't belong to. So the checks in steps 5 and 6 look at two independent signs: the app's process, and the files. A `-wal` or `-shm` that appears or changes means the database is open, even if the process check missed it. The process check took about 5 ms on an M3.

If the app opens before anything was replaced, the write is dropped and nothing has changed. After that, Overtone stops where it is, keeps the journal and the backup, and doesn't try to put files back under an open app. The error tells you to quit the app without making changes. Recovery finishes the write if the app left the files alone, and asks you if it didn't.

**What remains:** the app can open the files in the moment between the last check and the rename, which are one system call apart. Nothing can lock Rekordbox, Serato, or Traktor out, so that can't be closed. Overtone sees it at the next check and never reports a success, but changes the app makes in such a session can be lost. If Rekordbox writes enough and quits, its WAL can also end up beside a `master.db` it doesn't belong to, which leaves the database damaged. When an interrupted write to `master.db` needs a decision, recovery runs `integrity_check` on a copy. If that fails, the app and the CLI say that the database is damaged and that keeping it won't repair it, and offer to restore the backup, which holds everything from before the write. A passing check doesn't prove that nothing was lost: a small leftover WAL can fit the new database well enough to pass, so recovery still asks and still names the backup.

An app that opens, writes, and quits between the last check and the rename would go unnoticed: the new database is intact, but what the app wrote is lost and isn't in the backup.

**Possible later step, not built:** hard-link the old file before the rename, then test the bytes SQLite uses for shared locks on that link. If they are held, the app has the old file open, and Overtone can swap it back before the app writes.

## Recovery

Recovery runs when the desktop app starts, when its **Sync** view opens or refreshes, and before any sync or restore writes. On the command line it runs before a write, or with `sync recover --write`. Previews only mention what is waiting.

It compares each file with every version the interrupted write could have left. Finishing or undoing twice, or being interrupted, ends in the same place.

| Situation | What Overtone does |
| --- | --- |
| Every file holds a version from the write | Finishes it, or undoes it if it was being undone |
| A file holds anything else, so the DJ app has written since | Changes nothing and asks you |
| The write was noted as done | Records it in the history if needed. Doesn't look at the files |
| The DJ app is running | Waits |
| The drive isn't connected, or another drive has its name | Waits. The folder's creation time tells drives apart |
| The journal or a staged copy is damaged | Changes nothing and asks you |

While a write to a folder or file is unsettled, Overtone refuses another write to it, but still syncs to other places. "Keep the current files" drops the journal entry and leaves the backup, which you can still restore from the history.

Only one Overtone writes or recovers at a time. While another one does, recovery fails with `sync_busy` instead of claiming there's nothing to do, because a running write looks just like an interrupted one.

**Databases left by earlier versions.** A `master.db-wal.overtone-stale` file is matched with the backup made before that swap. If `master.db` still equals the backup, the WAL goes back. If it equals the backup plus Overtone's own rows, the leftover file is deleted. Anything else is left for you to decide, because Rekordbox may have written to the old database since.

## Restoring

`sync restore` and the **History** list show a preview first. It names what comes back, changes or goes, and counts changes made in the DJ app since the backup that you would lose. The preview has a token for the state it describes, and restoring refuses when that state has changed.

Before anything is written, the backup is checked: size and BLAKE3 from its manifest, then `integrity_check` for `master.db`, or a parse for crates, `collection.nml`, and the XML. The current files are backed up, so a restore has its own line in the history and can be undone. File locations come from the kind of backup and its target, never from paths in the manifest.

For Serato, restoring means:

| Crate | Result |
| --- | --- |
| Created by the sync, under `Overtone` | Removed |
| Changed by the sync or since, under `Overtone` | Back to the backup |
| Removed by the sync, under `Overtone` | Comes back |
| Outside `Overtone` | Never read from the backup or written |
| Order in `neworder.pref` | `Overtone`'s lines go back; lines for your own crates stay as they are now |

Backups made by earlier versions have no manifest. They are matched with their sync through the history. Those for Serato hold only the crates a sync replaced or deleted, so restoring one undoes what it holds. For these and for the XML, the preview says that Overtone can't tell whether the files changed since that sync.

Old backups aren't pruned. The history shows their size.

## Checks

- Fault injection stops each app's sync after every disk step, and stops recovery and restore after every step too. The result is always exactly the before or the after state. Another test kills a child process in the middle of a write (`crates/core/tests/dj_restore.rs`).
- In the same file, a stand-in for Rekordbox opens the live database at every step of a sync, a restore, and a recovery, with and without writing 400 rows, and with and without the process check noticing. No step ends with a damaged database or a missing row. Opening it in the remaining window is tested too, and never ends as a success.
- On December 24, 2026, on an M3 with debug builds, a clone of a real `master.db` (about 2 MB, closed cleanly, so with no WAL) was synced and restored. Every row matched afterwards. The sync took 0.45 s, the preview 0.47 s, and the restore 0.55 s.
- On a clone of a Serato library with 140 crates and 10,228 tracks, sync then restore gave byte-identical files, and undoing the restore gave the synced ones back.

A real power loss, an unplugged drive, and opening restored data in the DJ apps are on the [manual checklist](../manual-verification.md#interrupted-syncs-and-restoring).

## Alternatives

- **[rbl-backup](https://github.com/chrisle/rbxport)** journals its renames in the same spirit but covers only Rekordbox and is GPL-2.0-or-later code tied to its own ZIP archives. Nothing was ported.
- **Undoing an interrupted sync instead of finishing it** needs the same journal. Finishing gives you what you asked for.
- **Swapping a whole folder at once** would replace files Serato or Rekordbox owns that Overtone never changed.
