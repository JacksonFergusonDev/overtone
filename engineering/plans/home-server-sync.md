# Home server sync plan (Raspberry Pi / mini PC)

**Status: Deferred.** Implement and ship the [desktop-to-mobile companion sync plan](desktop-companion-sync.md) first. This plan reuses the same `overtone-companion` HTTP protocol and mutation outbox so a dedicated always-on host can replace or sit between your Mac and phone without redesigning the mobile client.

## Goal

Run a headless `overtone-server` binary on a Raspberry Pi or mini PC holding the master music library, reachable from both your Mac and Android phone over a private Tailscale tunnel. Your phone streams tracks and pins Vibes offline from anywhere (even when your laptop is asleep), while your Mac can either stream or maintain a synchronized local mirror for DJ software sync (Serato, Rekordbox, Traktor).

## Rough architecture

- **Headless server binary (`crates/server` or `overtone serve` CLI subcommand)**: Wraps the `axum` server from `overtone-companion` against a local SQLite database and music root on Linux `aarch64` (Raspberry Pi 4/5) or `x86_64` (mini PC). Runs under `systemd` and binds to the Tailscale interface (`100.x.y.z`) or loopback behind `tailscale serve` (which also provides automatic HTTPS certificates on the tailnet).
- **Same client protocol for phone and Mac**: Android pairs with the home server using the exact same `POST /v1/pair`, `/v1/catalog`, `/v1/tracks/{id}/audio`, and `/v1/ops` endpoints built in `desktop-companion-sync.md`.
- **Mac local mirror mode (for DJ software)**: Unlike Android, the Mac needs stable local file paths for Serato `.crate`, Rekordbox `master.db`, and Traktor `collection.nml`. Add a desktop mirror mode that pulls new tracks from the home server into a local immutable library folder, runs local-only analysis (Core ML Music Understanding), pushes analysis summaries back, and runs DJ software sync locally.
- **Server-side background jobs**: File watcher / scheduled scan, spectral quality audit (`lossprint` + `overtone-audio`), waveform generation, and AAC transcode caching run unattended on the Pi/mini PC whenever new tracks are dropped into the library folder.
- **Multi-client conflict resolution**: Extend `companion_outbox` / `POST /v1/ops` so both Mac and Android act as peers against the central server revision counter, with per-field last-write-wins timestamps.

## Open questions to resolve when un-deferring

- **Upload / ingest path**: Whether new music is dropped onto the server via SMB/SFTP/rsync or uploaded through an `overtone` CLI/UI ingest endpoint.
- **macOS Core ML analysis sharing**: Whether Music Understanding results computed on the Mac are pushed back to the server so Android can display sections and beat grids without running Core ML.
- **Packaging**: Prebuilt Linux `aarch64` / `x86_64` release binaries + `systemd` unit vs Docker container image.
