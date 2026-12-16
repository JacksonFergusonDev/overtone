# Home server: edits from several devices

Decided December 16, 2026. This records how a host decides between edits made on different devices (a phone and a Mac, or two phones), and what else changed so a busy server stays cheap to sync with. The plan is [Home server sync](../plans/home-server-sync.md).

## The problem

With one phone, last write wins was good enough. With two clients it was wrong in four ways, all found by reading the code:

1. **A cleared override left no time.** Deleting the row also deleted `set_at`, so an older `set` from an offline device passed the check and brought the value back. A review reset to Unreviewed had the same problem, because `reviewed_at` is empty for Unreviewed.
2. **Vibe assign and unassign had no time check.** Whichever arrived last won.
3. **Vibe ops named the Vibe by slug.** A rename by one device made another device's queued ops fail with "not found", and the phone then dropped them for good.
4. **A catalog import rewrote Vibes, overrides, and reviews for every track,** including edits made after the sync's push step.

## Decision

- **The host decides by the time each edit was made, on the host's clock.** An op's time is the existing conversion (arrival time minus the op's age by the sender's clock), so a wrong phone clock does no harm. The host applies an op only if nothing about the same thing changed after that time: for a Vibe assignment the later of `track_vibes.added_at` and its tombstone, for an override the later of `set_at` and its tombstone, for a review `review_changed_at`.
- **Applying an op stores the op's time, not the arrival time.** Otherwise an edit made at T=100 that arrives at T=300 would beat another device's edit made at T=200 that arrives at T=310. The `*_at` library functions (`assign_vibe_at`, `unassign_vibe_at`, `clear_field_override_at`, `set_review_at`, and the existing `set_user_field_at`) write the change and then stamp the time, in one transaction, so a change from the desktop UI or the CLI is stamped with the current time by a trigger and an edit from a device keeps its own. Alternative: a global "edit clock" the triggers read. Rejected because the library's own writes use transactions that cannot nest, so the clock would have to be set outside one, and a desktop edit landing in that gap would be stamped with the device's older time.
- **Removals leave tombstones** (`track_vibe_tombstones`, `field_override_tombstones`), written by `AFTER DELETE` triggers so every writer is covered. Re-adding removes the tombstone. They are pruned after 90 days by the server's scheduled pass. A device offline longer does a full sync, and its edits are older than anything that survives. An unassign or clear for something already absent still records its time, so a stale assign or set that shows up later is refused.
- **`track_vibes.added_at` is the assignment's time.** The research proposed a new `changed_at` column. `added_at` already holds that, so there is no new column. An assignment made at T=100 is stored as 100.
- **Reviews get `review_changed_at`,** set by a trigger when `review` changes, and by `set_review_at` for an edit from a device (which writes it after the change, in one transaction). It is filled in for existing rows from `reviewed_at`.
- **What cascade deletes do: nothing.** Deleting a track or a Vibe removes its `track_vibes` and `track_field_overrides` rows by cascade, which fires the tombstone trigger too. No tombstone is wanted there, because an edit for a deleted track or Vibe is refused anyway. Deletes of the parent clean up with `AFTER DELETE` triggers on `vibes` and `tracks`. Checking in the tombstone trigger that the parent still exists did not work: SQLite runs the cascade while the parent row is still visible (found by removing the cleanup triggers, which made two tests fail, and by removing the existence check, which changed nothing).
- **Vibe ops carry the host's `vibe_id`** (optional, `#[serde(default)]`, so `PROTOCOL_VERSION` stays 1). The slug is the fallback for an older sender, and an older host ignores the ID. With an ID that no longer exists the Vibe was deleted: assign and rename are skipped with "deleted", and an unassign has nothing to do. **Delete wins over assign**, whenever the assign was made, with no tombstone for Vibes.
- **Vibe IDs are never reused.** Not in the research, and needed for the above: an SQLite rowid is one more than the largest id, so deleting the newest Vibe and creating another would give the new Vibe the old id, and an offline device's op for the old Vibe would land in it. Migration 0020 keeps a high-water mark (`vibe_id_high_water`, raised by a trigger) and new Vibes get one more than it. Track IDs have the same property and are not changed here: a track is not deleted when its file goes (it is flagged missing), only when someone removes it, and the same stale-op risk exists then.
- **A catalog import leaves a track alone while an edit for it is queued.** Its Vibes, overrides, and review stay as the user left them. The sync after the edit is acknowledged settles it. Without this, an edit made between a sync's push and its import was reverted on screen and then sent.
- **Edits the host turns down are kept for 30 days** in `companion_rejected_ops` with the host's reason, listed in **Settings > Desktop companion** with a **Dismiss** button. Before, a rejected edit vanished from the queue with only a count in a toast.
- **No merge of free text.** Last write wins per field, per (track, Vibe) pair, and per review.

## Catalog changes in the same PR

- **gzip, and a build per revision.** The catalog is read in one SQLite snapshot, serialized once per revision, and kept (JSON, and gzip once someone asks). Phones that ask at the same revision share one build (a counter on the server handle shows it). The phone's HTTP client already sends `Accept-Encoding: gzip`. gzip uses `flate2`, already compiled for `ureq`, instead of `tower-http`'s compression layer, which would add `async-compression`. Nothing was measured at 20,000 tracks: the 1.2 KB a track and the cost of building are still estimates, so deltas stay deferred.
- **`catalog_epoch`.** A random value in a library setting, sent with the catalog. A phone that sees a different one than it last synced with takes a full catalog, because revision numbers only compare within one database history. `overtone-server` also keeps the epoch in a file beside the database, and starts a new epoch if the database says something else, which is what happens when an older backup is restored over it. A restore into a state folder that has no such file is not detected.

## Consequences

- A phone from before this change works with a host after it (ops without `vibe_id` use the slug), and a host from before it ignores `vibe_id`. A phone that sends an old op after a rename still fails by slug, as before.
- An edit made on a phone at 10:00, synced at 10:30, loses to an edit made on the Mac at 10:10 even though it was synced later. That is the intent. The phone shows it in the list of edits the Mac didn't take.
- The tombstone and time rules were tested in two ways: ops with controlled ages against the host (`crates/companion/tests/conflicts.rs`), and the triggers and cascades on the library (`crates/library/src/edit_times.rs`). Each of the rules was checked to fail when its change is taken out.

## Not done

- A delta protocol, and tombstones for deleted tracks (see the plan).
- A time check for Vibe rename, create, and delete. They are structural and rare; the ID keeps them from hitting the wrong Vibe.
