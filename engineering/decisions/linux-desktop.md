# Linux desktop app

Decided December 16, 2026. Overtone supports macOS and Linux. Windows is not supported.

## Decisions

- **Packages.** One `.deb` and one AppImage for each of x86_64 and arm64, built by Tauri (`app/src-tauri/tauri.linux-bundle.conf.json`, `just build`). The `.deb` suits Debian and Ubuntu, and the AppImage runs on other distributions without installing. No `.rpm` or Flatpak yet: add one when someone asks.
- **Supported systems.** 64-bit Linux with glibc 2.39 or newer and WebKitGTK 4.1: Ubuntu 24.04 or newer, Debian 13, and distributions of the same age. The release builds on Ubuntu 24.04 runners because the binaries need the glibc they were built with or newer, the same reason as the [home server](home-server-packaging.md).
- **ffmpeg.** The same pinned, audio-only build as the Mac app ([the bundled build](ffmpeg.md#the-bundled-build)), built natively on each chip by `scripts/build-ffmpeg.sh`, without `aac_at`. It is named `overtone-ffmpeg` on every platform, so the `.deb` can put it in `/usr/bin` without replacing the system's. Release builds never use another ffmpeg.
- **Beat This!** The ONNX model is bundled at `/usr/lib/Overtone/models`, as on Intel Macs, so the beat grid works offline.
- **Media keys and screen sleep.** The macOS code runs unchanged on Linux: `playwire` publishes MPRIS over D-Bus (pure Rust, through `zbus`), and `keepawake` calls `org.freedesktop.ScreenSaver.Inhibit`. MPRIS uses the `.desktop` file's name, `Overtone`, so GNOME and KDE show the app's icon.
- **Visualizer.** Every visualizer draws with wgpu on Vulkan into a GTK drawing area under the transparent web view, which works on X11 and Wayland ([GPU visualizers](gpu-visualizers.md#in-the-app)). Without a Vulkan GPU they fall back to lavapipe, and without that the page says why they can't start.
- **Labels.** Keyboard shortcuts show Ctrl and Alt instead of ⌘ and ⌥ off a Mac (`keyLabel` in `app/src/lib/platform.ts`), and Check says "the file manager" instead of Finder. The shortcuts themselves already used `mod`, which is Ctrl off a Mac.
- **Updates.** `latest.json` lists `linux-<arch>-deb` and `linux-<arch>-appimage`, so the updater replaces the kind of package that is installed. Like the Mac app, nothing calls the updater yet.

## How it is checked

- CI runs clippy and the whole Rust test suite on both Linux chips for every pull request, against the bundled ffmpeg and under `dbus-run-session`, so a test drives MPRIS the way a desktop's media keys do (`media_keys_reach_the_app_over_mpris`).
- A release builds both packages on each chip, installs the `.deb` with apt, checks what it carries, and starts both packages under `xvfb` for 20 seconds (`scripts/check-linux-app.sh`). It fails if the app exits, logs a panic, misses a library, or never opens its library.
- What only a person can check is in [manual verification](../manual-verification.md#linux-desktop-app): sound, media controls on a real desktop, GPU drivers, and how the window looks.

## Measurements

In an Ubuntu 24.04 arm64 container under OrbStack on a MacBook Air M2 (December 17, 2026):

| | Result |
|---|---|
| `.deb` | 40.3 MB, installs about 86 MB. Depends on `libasound2t64 \| libasound2`, `zlib1g`, `libwebkit2gtk-4.1-0`, and `libgtk-3-0`, and recommends the GStreamer base and good plugins. |
| AppImage | 110 MB, because it carries WebKitGTK and GTK. |
| `scripts/check-linux-app.sh` | Both packages start, open their library, and log no panic. |
| `media_keys_reach_the_app_over_mpris` | Passes under `dbus-run-session`. |

The container has 3.9 GB of memory, which isn't enough to link the app with the release profile's whole-program optimization (`lto = true`, one codegen unit): the linker is killed. The numbers above come from a build with `CARGO_PROFILE_RELEASE_LTO=thin` and 16 codegen units. GitHub's Linux runners have 16 GB, so the release workflow builds with the normal profile. To build a release-profile Linux app locally, give the container 8 GB or more.

The app plays audio natively, not through WebKit, so GStreamer is only recommended: WebKitGTK uses it for the QR scanner's camera preview and warns at startup when `appsink` is missing.

## Check D-Bus dependencies per platform

Linux uses the same zbus 6.9 or later as playwire for display inhibition, revealing files and the MPRIS test. The previous Linux backends of keepawake 0.6.1 and tauri-plugin-opener 2.7.3 require zbus 5, which has no release fixing [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724). Keep those backends off Linux. For Linux web links and the folder fallback, use the same open crate as the opener plugin. The existing web link command validates the scheme and credentials before launch.

Cargo keeps dependencies for other platforms in the lockfile. Checking several targets in a single cargo-deny graph joins mutually exclusive edges, such as the Mac dependency on keepawake and keepawake's Linux dependency on zbus 5. Run the full policy independently for every target listed in deny.toml. Use `cargo tree --locked --target aarch64-unknown-linux-gnu -i zbus@5.19.0` to check that the old client has no Linux consumers.
