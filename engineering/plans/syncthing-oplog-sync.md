# Serverless file sync + oplog plan (Syncthing)

**Status: Deferred.** Implement and ship the [desktop-to-mobile companion sync plan](desktop-companion-sync.md) first. This plan covers a decentralized alternative for users who already sync their music folders with Syncthing (or similar file sync tools) and do not want to run an Overtone server process.

## Goal

Keep two or more Overtone instances (Mac, Android, or multiple desktops) in sync purely through a shared folder synced by Syncthing, without any live HTTP server or network pairing. Audio files sync via Syncthing as usual, while Overtone library state (Vibe assignments, audit review verdicts, metadata overrides) syncs through append-only per-device JSONL operation logs stored inside the synced folder.

## Rough architecture

- **Why not sync `library.sqlite` directly**: Syncing a live SQLite database over Syncthing causes corruption and conflict copies (`sync-conflict` files), and `tracks.path` differs across macOS and Android (`/Users/.../Music` vs `/storage/emulated/0/Music`).
- **Per-device append-only JSONL logs**: Each Overtone device writes its own mutations (reusing the same operation enum defined for `companion_outbox` in [desktop-companion-sync.md](desktop-companion-sync.md)) to `.overtone-sync/ops-<device_id>.jsonl` inside a designated sync folder. Because each device only appends to its own file, Syncthing never produces file-level merge conflicts.
- **`audio_hash`-keyed identity**: Operations reference tracks by `audio_hash` (`blake3-payload-v1:...`) rather than local `TrackId` or file path. When a device imports foreign `ops-*.jsonl` files, it resolves `audio_hash` to its local `track_id`(s) and applies each unseen `op_id` idempotently using last-write-wins timestamps.
- **Compaction and snapshots**: Periodically write a compacted state snapshot (`snapshot-<device_id>.json`) so new devices do not have to replay years of raw JSONL lines.

## Trade-offs vs companion sync

- **Pros**: Works fully offline with zero running servers, zero firewall/port setup, and supports multi-desktop sync as easily as desktop-to-phone.
- **Cons**: Requires third-party Syncthing setup, duplicates the full lossless audio library onto phone storage (no on-demand streaming or AAC transcoding), and tracks with `NULL` `audio_hash` or identical-hash duplicates cannot be addressed individually.
