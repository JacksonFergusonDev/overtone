# Home server sync plan (Raspberry Pi / mini PC)

**Status: in progress, as a stack of six pull requests on top of the [desktop-to-mobile companion sync](desktop-companion-sync.md) stack.** Each PR is safe alone. The binary and its decisions are recorded in [Home server](../decisions/home-server.md) and [Home server: pairing](../decisions/home-server-pairing.md), [Home server: edits from several devices](../decisions/home-server-conflicts.md), and [Home server: mirror mode on a Mac](../decisions/home-server-mirror.md), and [Home server: packaging](../decisions/home-server-packaging.md).

| PR | What | State |
| --- | --- | --- |
| 1 | `playback` feature in `overtone-audio`, so a headless build needs no ALSA | in the stack |
| 2 | `overtone-server` binary: scheduled scan (with settle time) and audit, serving the companion API | in the stack |
| 3 | Pairing from the terminal with a QR code, device list and revoke, safe bind defaults, `--public-url` | in the stack |
| 4 | Correct edits from several clients, gzip, a per-revision catalog cache, `catalog_epoch` | in the stack |
| 5 | Mac mirror mode, with its Settings screen | in the stack |
| 6 | Linux x86_64 and aarch64 archives, a hardened systemd unit, and a user guide | in the stack |

## Goal

Run a headless `overtone-server` on a Raspberry Pi or mini PC that holds the master music library, reachable from a Mac and an Android phone over a private Tailscale tunnel. The phone streams tracks and pins Vibes for offline listening from anywhere, even with the laptop asleep. The Mac either streams or keeps a mirror of the library in real folders, so Serato, Rekordbox, and Traktor sync keeps working.

## Decided design

- **Binary:** a new crate `crates/server` producing `overtone-server`, not an `overtone-cli serve` subcommand. It needs no DJ sync code and no terminal UI crates, it must write logs rather than keep the CLI's `--json` stdout contract, and it needs explicit paths instead of the desktop app's default library. The crate holds only configuration, the scheduler, signal handling, and logging. Scan, audit, and API logic stay in `overtone-core` and `overtone-companion`.
- **Ingest:** a drop folder, filled over SMB, SFTP, or rsync. The server reads that folder and never writes to it. New files wait until they have been unmodified for a settle time (30 seconds by default) before they are read, so a copy in progress is not stored half written.
- **Background work:** one job scans, then audits, on a timer (10 minutes by default) and on `SIGHUP`. The audit runs two threads by default and stops between tracks on shutdown. Waveforms, loudness, and key come from the same decode. Local Music Understanding maps do not run on the server.
- **Transport:** loopback by default, with `tailscale serve` in front for HTTPS (PR 3). The server adds no TLS code.
- **Same protocol for phone and Mac:** the existing `/v1` endpoints. PR 4 makes the edit rules correct when more than one client edits: the host decides by the time each edit was made, removals leave tombstones, ops name Vibes by ID, and the catalog is built once per revision, gzipped, and tagged with an epoch.
- **Mac mirror (PR 5):** a separate mechanism from the Android placeholder tracks. Real files, permanent paths, original quality only, hash-checked, no-clobber, never deleted. You choose Vibes (or everything), see the size first, and the Mac stops hosting for phones while it mirrors.
- **Packaging (PR 6):** prebuilt Linux archives (built natively on `ubuntu-24.04` and `ubuntu-24.04-arm` by the release workflow) and a hardened systemd unit under which the server can write only its own data folder. ffmpeg is a system dependency (6 or newer; Debian 13 and Raspberry Pi OS based on it qualify, Debian 12 does not).

## Deferred, with reasons

- **Sharing Core ML (Music Understanding) results with the server.** Nothing on the phone shows sections or beat grids yet, and the server cannot compute Apple maps. A shared design also needs a fix first: the Apple and cross-platform producers each treat the other's `music_maps` row as stale, so they would overwrite each other in a loop. Build it when a phone screen needs it, as `PUT /v1/tracks/{id}/music-map` (derived data keyed by audio hash, not an edit).
- **Upload endpoint.** It needs a streaming multipart write, size limits, a second authorization surface, and a client screen, and rsync does the job better.
- **Inbox folder with a promotion step.** A better fit for "paths are permanent", but it needs naming, same-filesystem, and ownership decisions. The drop folder works now, and the user guide says never to reorganize it.
- **`notify` file watching.** Network mounts may send no events, big trees can overflow inotify, and a periodic scan costs one directory walk. A watcher could later cut latency, with the timer kept as the safety net.
- **Docker image.** The music lives on host storage, `tailscale serve` runs on the host, and nobody has asked. It would add a Dockerfile and a publish step later.
- **Catalog deltas.** PR 4 ships gzip and a per-revision cache. Deltas need a change log with tombstones for tracks. Measured at 20,000 tracks, a full catalog is 1.8 MB compressed and builds in 0.24 seconds on an M-series Mac, so they are not needed yet (see [the decision record](../decisions/home-server-conflicts.md)).
- **Local Music Understanding maps on the server.** Too slow on a Pi (days for a large library), and they download models on first use.

## Open for the maintainer

- How large the library is in gigabytes. It sets first-scan time and the Mac mirror's disk needs.
- Whether the machine name in `https://<machine>.<tailnet>.ts.net` may appear in public certificate transparency logs, which `tailscale serve` HTTPS causes.
- Whether to support Debian 12 (it would need a static ffmpeg).
