# Desktop-to-mobile companion sync plan

Overtone's desktop app on macOS holds your master music library, runs desktop-only analysis (Core ML Music Understanding, ffmpeg integrity/conversion, DJ software sync), and manages audio files on disk. This plan turns the Android app into a companion to your desktop library: you pair your phone with your Mac via a QR code or pairing code, browse your full library and waveforms on your phone, stream or cache tracks on tap, pin Vibes for offline listening (with optional AAC transcoding to save phone storage), and sync back mobile edits (Vibe tags, audit review verdicts, and metadata overrides) to your Mac's SQLite database.

This is the first of three multi-device sync plans. The HTTP protocol and mutation log live in a shared `overtone-companion` crate so the deferred [home server sync plan](home-server-sync.md) can wrap the same server in a headless Raspberry Pi binary later.

## Scope and decisions

- **Desktop as source of truth for audio files**: All routine edits in Overtone (Vibes, metadata overrides, suggestion decisions, audit review verdicts) already write only to SQLite. Writing to audio files (`apply_tag_mirror`, `write_tags`) and syncing DJ software (Serato, Rekordbox, Traktor) remain explicit desktop actions. Synced audio on Android lives in a read-only app-managed cache (`app_data_dir()/companion-cache/`) while mobile edits live in SQLite and sync back to desktop.

- **Pairing via QR code and short code (LAN and Tailscale)**: Desktop generates a persistent random `host_id` (UUID v4) and a 256-bit bearer token, and advertises its reachable addresses (local LAN IPv4 plus Tailscale `100.x.y.z` IP if detected) and port in a QR code and a copyable `host:port` + 6-digit pairing code. Phone scans the QR code or enters the host and code once, exchanges the one-time pairing code for a long-lived device bearer token, and stores the paired host in `settings`. No mDNS multicast is required, so pairing works identically on home Wi-Fi and over Tailscale. The QR code also names the Mac, so **Reconnect** refuses another Mac's code, and the phone tries each address in it in turn. See [QR codes for pairing a phone](../decisions/pairing-qr-codes.md).

- **Transport in Rust, never from WebView**: The desktop server uses `axum` (MIT, reusing `tokio`, `hyper`, `tower`, and `http` already in `Cargo.lock`). The Android client uses `ureq` (already compiled on both desktop and Android). Keeping all sync and audio-download traffic inside Rust avoids WebView CORS and Android's release-build `usesCleartextTraffic=false` restriction. Every request carries `Authorization: Bearer <token>`, and pairing codes expire after 5 minutes, are single-use, and are withdrawn after 5 wrong guesses. Audio is streamed from disk with `tokio-util`'s `ReaderStream` (MIT, already in `Cargo.lock`), so a long WAV is never held in memory.

- **Audio transfer: stream/cache on tap + offline Vibe pinning + optional AAC transcode**:
  - **Catalog sync**: A single delta sync endpoint transfers track metadata, Vibes, `track_vibes`, `quality_reports`, `loudness_reports`, `track_field_overrides`, `metadata_suggestions`, `waveforms`, and `music_maps` summaries into the phone's SQLite database. The phone can browse, search, filter, inspect waveforms, and review tracks immediately without downloading any audio.
  - **Stream/cache on tap**: Tapping an uncached track fetches `GET /v1/tracks/{id}/audio` into a bounded LRU cache in `companion-cache/` (default cap 4 GB, configurable) and loads it into `PlaybackEngine` as soon as the file arrives. Over LAN Wi-Fi a 35 MB FLAC transfers in roughly 1 second (and a transcoded AAC file in under 0.2 seconds), giving instant seeking, `VisualizerDsp` audio taps, and Quick Double support with no changes to the audio decoder pipeline.
  - **Offline Vibe pinning**: Pinning a Vibe marks all tracks in that Vibe as pinned offline so they download in the background and are exempt from LRU cache eviction.
  - **Optional transcode**: A per-device quality setting lets you choose **Original** (byte-for-byte source file) or **Compact AAC (256 kbps M4A)** (or **192 kbps M4A**). When Compact is selected, desktop transcodes lossless tracks (FLAC, WAV, AIFF, ALAC) on demand via `overtone-ffmpeg` (`aac_at` on macOS, `aac` fallback on Linux) into a desktop transcode cache keyed by `(audio_hash, bitrate)` and serves the M4A. `aac_at` refuses sample rates above 48 kHz, so hi-res sources are resampled to 44.1 or 48 kHz. The cache is trimmed to 4 GiB, least recently served first. Lossy files (MP3, AAC) are served as-is without re-encoding. Android's `symphonia` build already enables `aac` and `isomp4`, so no new mobile decoder crate is needed.

- **Two-way mutation sync via outbox**: Because `vibes`, `track_vibes`, and `track_field_overrides` hard-delete rows without tombstones, mobile records every user mutation into a `companion_outbox` table as an ordered operation with a client `op_id` (UUID v4), `created_at`, and JSON payload:
  - Vibes: `vibe_create`, `vibe_rename`, `vibe_delete`, `vibe_assign`, `vibe_unassign` (keyed by desktop `remote_track_id`, and by the desktop's `vibe_id` for the Vibe with the slug as a fallback, see [Home server: edits from several devices](../decisions/home-server-conflicts.md)).
  - Audit reviews: `set_review` (`unreviewed`, `verified_ok`, `replace_wanted`).
  - Metadata overrides and suggestions: `set_field_override`, `clear_field_override`, `decide_suggestion`.

  On sync, mobile posts pending outbox ops to `POST /v1/ops`. Desktop applies each op idempotently (deduplicated by `op_id` in `companion_applied_ops`) using last-write-wins against the time each thing last changed on the desktop (a Vibe assignment, a field override, or a review, including removals, which leave tombstones), returns acknowledgments, and mobile pulls the updated catalog. Each batch carries the phone's `sent_at`, so the desktop works with an edit's age and a wrong phone clock does no harm. Edits that can never apply are reported as skipped and undone on the phone by a full catalog pull. A temporary failure such as a locked database returns `503`, and the phone keeps its queue. Vibe edits and cleared overrides leave no timestamp on the desktop, so a phone's edit to those always applies.

- **Track identity across devices**: Synced tracks on Android store `companion_host_id` and `remote_track_id` alongside `audio_hash` in a `companion_tracks` mapping table. This preserves exact 1:1 identity even when two library files share an `audio_hash` (duplicates) or have a `NULL` hash, while still allowing local-folder tracks and companion tracks to coexist cleanly. `companion_vibes` does the same for Vibes, so a desktop rename or delete is followed on the phone and offline pins stay with the renamed Vibe.

- **Catalog revision from triggers**: SQLite triggers raise `companion_revision` on every write to a table the catalog is built from. Scans, audits, accepted suggestions, and CLI edits all reach the phone without each call site having to record them.

## HTTP API v1 (`crates/companion`)

All endpoints except `POST /v1/pair` require `Authorization: Bearer <device_token>`.

- `GET /v1/health`: Returns host name, `host_id`, protocol version (`1`), library track count, and whether ffmpeg transcoding is available.
- `POST /v1/pair`: Exchanges a short-lived 6-digit pairing code and `device_name` for `{ device_id, token, host_id, host_name }`.
- `GET /v1/catalog?since_rev=<u64>`: Returns the current server revision and, unless it equals `since_rev`, a full snapshot of tracks, Vibes, assignments, quality and loudness reports, field overrides, key and BPM readings, and waveform and track map times (about 1.2 KB per track).
- `GET /v1/tracks/{id}/waveform`: Returns the encoded `waveforms.data` blob (or `204 No Content` if none).
- `GET /v1/tracks/{id}/music-map`: Returns the track's stored map (algorithm, version, audio hash, summary, and the map itself) as JSON, gzipped when asked, or `204 No Content` if the desktop has none for the track's current audio. The phone fetches a map when a view or Quick Double needs it, and for every pinned track with **Download pinned**, never with the catalog, because maps hold every beat and instrument curve. It keeps the desktop's map unless its own is better: Music Understanding beats Overtone's own analysis, and a map of another version or other audio is never stored (`overtone_companion::maps`). A desktop that can't be reached isn't asked again for a minute.
- `GET /v1/tracks/{id}/cover`: Returns embedded cover art bytes (`image/jpeg` or `image/png`) with `ETag` caching.
- `GET /v1/tracks/{id}/audio?quality=original|aac256|aac192`: Streams the original audio file (with HTTP `Range` support and `ETag`) or the cached AAC M4A transcode for lossless sources.
- `GET /v1/set-sheets`: Returns every planned set as the phone shows it, with its blocks, tracks, sections, and transitions resolved (`overtone_companion::set_sheets`). The phone takes all of them at every sync and keeps them as JSON in `companion_set_sheets`, one row per host. They are not in the catalog, because then changing a note would make every phone take the whole catalog again. A host that predates the route answers 404, and the phone keeps what it has.
- `POST /v1/ops`: Accepts a batch of mobile outbox mutations, applies them idempotently to desktop SQLite, and returns `{ applied: [op_id], skipped: [{ op_id, reason }], server_rev }`.

## SQLite schema additions (`0017_companion_sync.sql`, `0018_companion_revision.sql`)

- `companion_hosts`: Paired desktop host(s) stored on mobile (`host_id` PK, `name`, `base_url`, `token`, `last_rev`, `last_synced_at`, `audio_quality`, `cache_limit_mb`).
- `companion_devices`: Paired mobile device(s) stored on desktop (`device_id` PK, `name`, `token_hash`, `created_at`, `last_seen_at`, `revoked_at`).
- `companion_tracks`: Maps mobile `track_id` to `(host_id, remote_track_id, remote_audio_hash, cache_path, cache_quality, cache_bytes, last_played_at, pinned)`.
- `companion_pinned_vibes`: Vibes pinned for offline download on mobile (`host_id`, `vibe_slug`, `pinned_at`).
- `companion_outbox`: Pending mobile mutations (`seq` AUTOINCREMENT PK, `op_id` UNIQUE, `host_id`, `kind`, `payload` JSON, `created_at`).
- `companion_applied_ops`: Desktop deduplication table (`op_id` PK, `device_id`, `applied_at`).
- `companion_revision`: The desktop catalog revision, one row raised by triggers.
- `companion_vibes`: Maps a phone's Vibe to the desktop Vibe it came from (`vibe_id` PK, `host_id`, `remote_vibe_id`).

## PR breakdown

1. **PR 1: Schema, outbox, and shared `overtone-companion` crate**: Add migration `0017_companion_sync.sql`, library helpers for companion hosts/devices/tracks/outbox/pinned vibes, and `crates/companion` containing protocol types, pairing token management, `axum` server (desktop-gated), `ureq` client, optional `overtone-ffmpeg` AAC transcode cache, and end-to-end localhost integration tests (catalog sync, audio download + transcode, two-way vibe/review/override mutations, conflict/idempotency).
2. **PR 2: Desktop and mobile Tauri commands + stream-to-cache playback**: Wire companion server lifecycle (start/stop, QR payload + pairing code generation, connected device revocation) in desktop `app/src-tauri`, and wire pairing, catalog sync, background pinned-vibe downloader, LRU cache eviction, outbox hooks on mobile mutations, and transparent fetch-to-cache in `player_load` on Android.
3. **PR 3: Companion UI (desktop Settings + mobile pairing, sync status, offline pins)**: Add Desktop **Settings > Companion** card (toggle server, show QR code + pairing code + LAN/Tailscale URL, list/revoke paired phones). Add Mobile **Settings > Desktop Companion** pairing flow (enter code/URL or scan QR), manual + automatic sync status, audio quality selector (Original / AAC 256 / AAC 192), cache size control, and Vibe pin toggles with offline availability badges.
