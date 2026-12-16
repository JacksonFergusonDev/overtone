# Home server: packaging

Decided December 16, 2026. This records how `overtone-server` is built, shipped, and run as a service. The plan is [Home server sync](../plans/home-server-sync.md).

## Decision

- **Prebuilt archives, built natively.** `release.yml` has a `server` job that builds `overtone-server` with the same shared action as the CLI (`build-rust-binary`), on `ubuntu-24.04` (x86_64) and `ubuntu-24.04-arm` (aarch64), and attaches `overtone-server-<version>-<target>.tar.gz` and its `.sha256` to the release. Native runners avoid a cross C toolchain for `aws-lc-sys` and the bundled SQLite, and are free for a public repository. Alternative: cross-compiling on one runner. Rejected for that C toolchain.
- **The archive is flat:** the binary, `LICENSE`, `overtone-server.service`, and `overtone-server.env.example` (the shared action's format).
- **glibc.** A binary needs a glibc at least as new as the one it was built against. `ubuntu-24.04` has 2.39, older than Debian 13's 2.41, so the archive runs on Debian 13, Raspberry Pi OS based on it, and Ubuntu 24.04 or newer. It does not run on Debian 12 (glibc 2.36), which also has ffmpeg 5.1, below Overtone's minimum. CI prints the highest glibc symbol version the debug build needs, so a change that raises it shows up. The first run (pull request 116) printed `GLIBC_2.39` for both architectures, so the binary needs glibc 2.39 or newer. Debian 13's glibc version (2.41) and Debian 12's (2.36) are from memory, not checked.
- **Build needs clang.** `signalsmith-stretch`'s build script needs libclang (see [Home server](home-server.md#checked-in-a-linux-container)), so both jobs install `clang`, `libclang-dev`, and `cmake`. They do not install `libasound2-dev`.
- **A CI job checks the Linux build on every pull request** (`server` in `ci.yml`, on both architectures): the build, `ldd` (no `libasound`, `libssl`, or `libcrypto`), a run that scans a folder, refuses a state folder inside the music folder, prints a pairing code, and stops on `SIGTERM`, and `systemd-analyze verify` of the unit. It builds the debug profile, because the release profile's full LTO takes far longer. The release archives are built only by `release.yml`, which this PR did not run: a dry run is for the coordinator.
- **The unit** (`packaging/overtone-server.service`) runs as its own user with `StateDirectory=overtone-server`, `ProtectSystem=strict`, `ProtectHome=read-only`, no capabilities, `NoNewPrivileges`, a private `/tmp` and `/dev`, only the inet and unix address families, `Nice=10`, `CPUWeight=50`, and idle I/O. So the service can write only its own folder and cannot change your music, whichever folder it is in. `Type=simple`, not `notify` (it would need `sd-notify`, a new crate). `systemctl reload` sends `SIGHUP`, which starts a scan. `TimeoutStopSec=120` because a scan in progress finishes before the server stops.
- **A copy of the old library before an upgrade.** If the database on disk is at an older schema version than the binary's, the server copies it into `backups/` (one copy per version, with SQLite's online backup) before opening it, because the migration cannot be undone and a binary cannot go back. Not in the research's packaging section as a requirement; it asked for it in "Updates".
- **Not shipped:** a Docker image (the plan's reasons stand), Debian or Ubuntu packages, a Homebrew formula (the server is for Linux), and a bundled ffmpeg.

## What was checked

- The `server` CI job passed on both runners in its first run: `ldd` listed only `libstdc++`, `libc`, and the loader (and `libm` and `libgcc_s` on the Debian container), no `libasound`, `libssl`, or `libcrypto`. It built in 4 minutes (aarch64) and 6 minutes (x86_64) including dependencies, with the debug profile.
- `systemd-analyze verify` on Debian 13 (systemd 257) accepts the unit, with and without the `overtone` user existing.
- The server ran in a Debian 13 container with a read-only root file system, a private `/tmp` (tmpfs), a non-root user, all capabilities dropped, `no-new-privileges`, and the music mounted read-only: it scanned, audited, paired, served, and made an AAC transcode, writing only to its state folder. Writing to the music folder or to `/etc` failed with "Read-only file system". That is what the unit asks of systemd, but a container is not systemd.
- A test makes the database look older and checks the copy is made before it is opened and keeps the old version number.

## Not checked

- The unit has not run under systemd on a real machine (`SystemCallFilter` and `MemoryDenyWriteExecute` are left out for that reason: ffmpeg and the analysis may need what they forbid, and I could not test).
- The release job has not run (no dry run), so the archive names, the version check, and the `extra-files` layout are from reading the shared action, not from a run.
- No Raspberry Pi.
