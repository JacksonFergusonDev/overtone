# Home server: binary, ingest, and safety

Decided December 16, 2026. This records how `overtone-server` is built and run, and what it promises about your audio files. The plan is [Home server sync](../plans/home-server-sync.md).

## Decision

- **A separate crate and binary.** `crates/server` builds `overtone-server`, with subcommands `run` and `scan` (pairing and device commands come in a later PR). Alternative: an `overtone-cli serve` subcommand. Rejected because the CLI depends on the DJ sync crates and terminal UI crates, promises JSON-only stdout under `--json`, defaults to the desktop app's library path, and has no async runtime. A daemon that logs and never returns fits none of that.
- **No audio output code in the server.** `overtone-audio` has a default-on `playback` feature that gates `cpal` and the visualizer tap. The server turns it off, so it needs neither `libasound2-dev` to build nor `libasound.so.2` to run.
- **Drop folder, periodic scan, settle time.** `ScanOptions::min_age` (zero by default, so the desktop app is unchanged) leaves a new or changed file alone while it was modified less than the settle time ago. Such files are counted as `deferred`, are never marked missing, and are read by the first scan after they settle. The server sets 30 seconds, and shortens its next wait to the settle time when something was deferred. A modification time more than an hour in the future counts as settled, so a wrong date cannot hold a file back for ever. Alternatives: a watcher (see the plan, deferred), or "size unchanged across two walks", which needs state between scans and was not needed.
- **Scan, then audit, in one job.** They run one after the other so the audit's saves do not compete with the scan's. The job opens its own database connection, as each HTTP request does, and SQLite's 5 second busy timeout covers the short overlaps (a busy `POST /v1/ops` already answers 503 and the phone retries).
- **Audit threads default to 2.** The audit peaked at 1.7 GB with 4 threads on an M3. A Raspberry Pi has far less memory, and the audit is background work. Nothing here was measured on a Pi: see the manual checks.
- **Bind to loopback by default** (`127.0.0.1:4242`). Binding any other address logs a warning that the token and the music cross the network unencrypted.
- **Compact AAC uses ffmpeg's native `aac` encoder** at 192 and 256 kbps, as the code already does off macOS. `libfdk_aac` is non-free and distribution ffmpeg builds omit it; `engineering/decisions/ffmpeg.md` already requires an LGPL build. Whether 256 kbps native AAC sounds good enough is a listening check.
- **One encode at a time by default.** A semaphore in the companion server limits how many ffmpeg encodes run together (`--transcodes`, default 1; the desktop app uses 2). Requests for original files, or for a transcode that already exists, never wait. A request that waited behind an encode of the same track finds the finished file.

## What the server promises about your files

- It never modifies, overwrites, moves, or deletes an audio file. The scan and audit open audio read-only. The companion server streams files. If a file changes or disappears, the library record is updated (re-read, or flagged missing with its Vibes and reviews kept), and the file is left as it is.
- Everything the server writes lives in its state folder: the library database and the transcode cache. The cache trims itself by deleting old files, so `overtone-server` refuses to start when the state folder is, contains, or sits inside a music folder, and it decides this before creating the folder. In debug builds, and for any folder in `OVERTONE_PROTECTED_ROOTS`, it also refuses to use protected folders such as `~/Music`.
- Tests cover each of these with temporary directories: bytes and modification times of every file under the music folder are the same after a run that scans, audits, serves, and transcodes; a replaced file is re-read and left as written; a deleted file is flagged missing and not recreated, and the API answers 404 for it.

## Consequences

- Moving or renaming files in the drop folder after they are scanned makes a new track and flags the old one missing, because a track's identity is its path. The user guide says so.
- `SIGTERM` stops a scan or an audit between files: what was read is saved, nothing is marked missing, and the next pass does the rest. Requests waiting for a transcode get a 503, so the server waits only for encodes that already started. Before that, stopping with six queued encodes of 3 seconds each took 14.5 seconds. A second SIGTERM or SIGINT exits at once.
- A file the server can't open (wrong permissions, or its disk went away) is named in the log and tried again at the next pass (`ScanOptions::skip_unreadable`, `AuditOptions::skip_unreadable`). The desktop app saves such a track with no tags and an Unchecked verdict, and leaves the retry to you. On a server nobody is there to ask, and fixing permissions changes no file's date: in a container, 40 tracks stayed without a title, hash, or verdict after the permissions were right.
- If every file in a music folder is gone, the server treats the folder as unmounted and leaves its tracks alone (`ScanOptions::empty_root_is_unavailable`), because Linux keeps the empty mount point of an unplugged disk. The price is that emptying the folder on purpose does not flag its tracks missing. A disk mounted on a subfolder is not covered: its tracks are flagged missing until it is back. The desktop app keeps the old behavior.
- A health field for scan and audit progress was left out: adding to `HealthResponse` changes the phone's bindings, and the log carries the same information.

## Checked in a Linux container

Built with `cargo build --release -p overtone-server` on Debian 13 (arm64) in Docker, with no `libasound2-dev`. LTO was off and codegen units were 16 because the Docker VM has 4 GB of memory, so this is not the release profile. What it showed:

- **Build needs clang.** `signalsmith-stretch` (Quick Double's time stretcher, reached through `overtone-audio`) runs bindgen in its build script, so the build needs `libclang-dev` and a C++ compiler on top of `build-essential`, `pkg-config`, and `cmake`. The research expected ALSA to be the only system library. It is the only one the server avoids; this one stays.
- **Run needs only libstdc++.** `ldd` lists `libstdc++.so.6`, `libgcc_s.so.1`, `libm`, and `libc`. No `libasound`, `libssl`, or `libcrypto`. OpenSSL enters the whole-workspace dependency graph only through `overtone-sync-rekordbox` (SQLCipher) by feature unification, so build with `-p overtone-server`, which also keeps `overtone-core` on `default-features = false`.
- **Serving.** With the 40 FLAC files of `local/free-music` mounted read-only: the first scan added 40 tracks, the audit analyzed all 40 in 98.8 s with 2 threads (on a Mac's Docker VM, not a Pi), the catalog and health answered during the audit, and a downloaded file matched the source byte for byte (SHA-256). A `Range` request returned 206.
- **One encode at a time.** Six simultaneous `aac256` requests for first-time transcodes finished in turn (4 s to 38 s), and sampling `pgrep ffmpeg` every second never saw more than one process.
- **Stopping and restarting.** `SIGTERM` during an audit stopped it between tracks, logged "4 analyzed, 30 skipped (stopped early)", and exited 0 within a few seconds. The next start kept the host ID and the device token, saw 40 tracks unchanged, and audited the 34 that were missing reports. `PRAGMA integrity_check` returned `ok`.
- The container's device was added with `sqlite3`, because terminal pairing arrives in the next PR.
