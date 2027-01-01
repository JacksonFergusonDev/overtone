# Platform boundary: Linux vs Apple Silicon

Overtone is developed on Apple Silicon Macs and ships for macOS and Linux. Agents often run in Linux x86_64 containers instead. This page says what each kind of machine can verify, so nobody reports a check as done when their machine can't run it, and nobody skips a check their machine can run.

Pick your setup:

- **Apple Silicon Mac:** `just setup` ([scripts/setup-dev.sh](../scripts/setup-dev.sh)). Everything below is available.
- **Linux (Debian or Ubuntu), including agent containers:** `scripts/setup-linux.sh`, or `just setup-linux` once `just` is installed. Then `export PATH="$HOME/.local/bin:$PATH"`. Add `--android` to build the Android APK. See [scripts](scripts.md#linux-setup).

The Linux column was measured in December 2026 in a Linux x86_64 container (Ubuntu 24.04, 4 cores, no GPU, no `/dev/kvm`) after running `scripts/setup-linux.sh --android`. For what was confirmed from a Mac, see [checked on Apple Silicon](#checked-on-apple-silicon).

## The rule

A Linux machine can verify anything that is portable code run against fixtures: logic, file formats, the frontend, the Android build. It can't verify anything that depends on Apple's frameworks, the Metal GPU, WKWebView, a real DJ app, real hardware speed, or a running Android device. When your work touches the second group, say what you could not check and add it to [manual verification](manual-verification.md), as AGENTS.md requires.

## What Linux x86_64 can verify

| Check | Command | Result on Linux |
| --- | --- | --- |
| Rust build, all crates | `cargo build --locked --workspace` | Builds. The Apple-only crates compile as stubs. |
| Rust tests | `cargo test --locked --workspace` | 965 passed, 0 failed, 7 ignored, with ffmpeg 9 and a software Vulkan driver (see [known differences](#known-differences-on-linux)). |
| Lints and formatting | `cargo clippy`, `cargo fmt`, `pnpm --dir app lint`, `ruff`, `mypy` | Run by the Git hooks, the same as on a Mac. |
| Frontend | `pnpm --dir app typecheck`, `pnpm --dir app test`, `pnpm --dir app build` | Typecheck and lint clean, 264 vitest tests pass. |
| Python scripts | `uv run --directory scripts --locked pytest -q` | 45 passed. |
| UI in a browser | `pnpm --dir app dev`, then Chromium through Playwright | Renders against the seeded mock backend at 840x560 and 412x915 with no page errors. The narrow layout is the mobile one. |
| Android APK | `just android-build` | Cross-compiles for `aarch64-linux-android` and assembles a 146 MiB debug APK. The native library needs only `libaaudio`, `libandroid`, `libc`, `libdl`, `liblog`, and `libm`, which the `libc++_shared` check in `android.yml` requires. |
| wgpu visualizer logic | `cargo test -p overtone-visualizer` | Passes on lavapipe, a software Vulkan driver. This checks that the shaders run and stay finite, not how they look or how fast they are on Metal. |
| CLI on fixtures | `cargo run -p overtone-cli -- ...` | Works on synthetic fixtures and on downloaded free music (`--music`, needs archive.org). |
| Git hooks | `git commit`, `git push` | `prek` runs the same hooks. The Swift test hook skips itself off macOS. |

You can use `just ci` for a full local run, as in AGENTS.md.

## What needs an Apple Silicon Mac

| Check | Why Linux can't do it |
| --- | --- |
| Swift helper and Music Understanding (`just apple-helper`, `just apple-helper-test`) | Needs Xcode 27 and macOS frameworks. The Rust side compiles as stubs on Linux, so the helper's behavior is untested there. |
| Core ML models, the Neural Engine, `ane-watch.c`, `powermetrics` power numbers | Apple hardware and frameworks. |
| The Mac app in a real window (`just dev`, `just dev-optimized`) | The Mac app uses WKWebView. Linux builds the shell against WebKitGTK, a different engine, so layout in the Mac window needs a Mac. The Linux app itself is supported: CI builds both packages and starts them under `xvfb` (`scripts/check-linux-app.sh`), but how it looks and sounds on a real desktop needs a person ([manual verification](manual-verification.md#linux-desktop-app)). |
| Metal visualizer look and speed | Linux runs a software renderer. Frame pacing and visual parity need real hardware. |
| System media integration on macOS (Now Playing, media keys, display sleep) | macOS APIs. On Linux the same code uses MPRIS and `org.freedesktop.ScreenSaver`, and a test drives MPRIS over a private session bus (`dbus-run-session`). See [system media integration](decisions/system-media-integration.md). |
| Performance and speed claims | Every benchmark in `engineering/decisions/` is an Apple Silicon (M3) measurement, so rerun them there. |
| `just build` for the Mac, signing, notarization | macOS bundles. On Linux `just build` makes the `.deb` and AppImage. |
| Protected-path checks against real folders (`~/Music`, `~/Library/...`) and `cp -c` clones of the real library in `local/` | Linux has none of those folders. The unit tests for the check pass on Linux. |
| Android emulator and real-device behavior (`just android-emu`, `just android-dev`) | A container has no KVM, so an emulator would run in pure software and take many minutes to boot. Use `just android-setup` and `just android-emu` on an Apple Silicon Mac, which runs arm64 images natively. Touch input, the wgpu Vulkan underlay on a real GPU, and Android shared-storage quirks (no `xattr`, restricted hard links, SELinux) need a device (`just android-dev`). |

## What needs a human

These need a person, whatever machine the agent runs on. They are listed in [manual verification](manual-verification.md):

- Behavior inside Serato DJ, Rekordbox, and Traktor: whether they accept written crates, XML, `master.db` changes, and patched `collection.nml`, and whether cues survive tag writes.
- Listening by ear, judging spectrograms, and other judgment calls.
- Anything that opens a live DJ database. Never do this in automated runs, as AGENTS.md says.

## Known differences on Linux

- **ffmpeg 9 is required.** Ubuntu 24.04's ffmpeg 6.1 doesn't report errors for the bytes-flipped FLAC that `clean_file_passes_and_corrupt_file_reports_errors` and `finds_a_damaged_file_and_skips_unchanged_ones_next_time` use, so they fail. A static ffmpeg 9.0.2 passes both. `setup-linux.sh` links one at `~/.local/bin/ffmpeg`. Overtone requires ffmpeg 9 or newer (`MIN_MAJOR_VERSION` in `crates/ffmpeg/src/locate.rs`) so integrity checks and other ffmpeg commands match the bundled build and reject older system binaries with a message telling you to install a newer version on `PATH` (or set `OVERTONE_FFMPEG`).
- **A software Vulkan driver is required for one test.** Without `mesa-vulkan-drivers`, `ink_stays_finite_through_drops_and_changes_of_look` fails with "WriteOnly access to storage textures with format Rg32Float is not supported", because wgpu picks a weaker fallback adapter.
- **Test logs show ALSA errors.** `ALSA lib ... Unknown PCM default` appears because the container has no sound card. The tests still pass.
- **Maven Central rate-limits shared IPs.** `just android-build` copies `scripts/gradle/maven-mirror.init.gradle` into `~/.gradle/init.d/` on Linux, the same workaround the Android workflow uses.
- **The gitleaks and actionlint hooks need Go 1.27.5.** `prek` builds them from source and downloads Go from `go.dev` when the installed one is older. Ubuntu 24.04 ships 1.22, so `setup-linux.sh` installs Go from `dl.google.com`, with a pinned checksum.
- **Network.** A sandbox needs `dl.google.com` for the Android SDK, the NDK, and Go. It needs `archive.org` for `--music`, which most sandboxes block, and the Rust and frontend tests don't use it.

## Checked on Apple Silicon

Run on an M3 MacBook Air on December 15, 2026, with these scripts on top of `main`:

- `just setup --check` passes, and `scripts/setup-linux.sh` stops on macOS with a pointer to `just setup`.
- `cargo test --locked --workspace`: 993 passed, 0 failed, 7 ignored, with Homebrew's ffmpeg 9.1. That includes both ffmpeg-dependent integrity tests. The Linux count above was taken on an older `main`, so the two totals don't compare directly.
- 264 vitest tests and 45 Python tests pass.
- `scripts/android.sh check`, `just android-setup`, `just android-build`, and `just android-dev` work under macOS's bash 3.2. `android-dev` booted the emulator and showed the app's library screen.

The Apple Silicon table lists what Linux lacks the hardware or frameworks for. Nobody has tried each of those rows on Linux to confirm that it fails.
