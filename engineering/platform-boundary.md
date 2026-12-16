# Platform boundary: Linux x86 vs Apple Silicon

Overtone is developed on Apple Silicon Macs and ships for macOS first. Agents often run in Linux x86_64 containers instead. This page says what each kind of machine can verify, so nobody reports a check as done when their machine can't run it, and nobody skips a check their machine can run.

Pick your setup:

- **Apple Silicon Mac:** `just setup` ([scripts/setup-dev.sh](../scripts/setup-dev.sh)). Everything below is available.
- **Linux (Debian or Ubuntu), including agent containers:** `scripts/setup-linux.sh`, or `just setup-linux` once `just` is installed. Then `export PATH="$HOME/.local/bin:$PATH"`. Add `--android` to build the Android APK. See [scripts](scripts.md#linux-setup).

The Linux column was measured on December 16, 2026 in a Linux x86_64 container (Ubuntu 24.04, 4 cores, no GPU, no `/dev/kvm`) after running `scripts/setup-linux.sh --android`. The Apple Silicon column comes from the existing documentation and has not been re-measured for this page; see [the handoff](#handoff-checks-for-the-apple-silicon-agent).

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
| Desktop app in a real window (`just dev`, `just dev-optimized`) | The app uses WKWebView. Linux builds the shell against WebKitGTK, which is a different engine, so playback of FLAC and AIFF, layout in the real window, and keyboard flow need a Mac. Linux is not a supported desktop target. |
| Metal visualizer look and speed | Linux runs a software renderer. Frame pacing and visual parity need real hardware. |
| System media integration (Now Playing, media keys, display sleep) | macOS APIs. See [system media integration](decisions/system-media-integration.md). |
| Performance and speed claims | Every benchmark in `engineering/decisions/` is an Apple Silicon (M3) measurement, so rerun them there. |
| `just build`, bundling, signing, releases | macOS bundles. |
| Protected-path checks against real folders (`~/Music`, `~/Library/...`) and `cp -c` clones of the real library in `local/` | Linux has none of those folders. The unit tests for the check pass on Linux. |
| Android emulator and real-device behavior (`just android-dev`) | A container has no KVM, so an emulator would run in pure software and take many minutes to boot. Use `just android-setup` and `just android-dev` on an Apple Silicon Mac, which runs arm64 images natively. Touch input, the wgpu Vulkan underlay on a real GPU, and Android shared-storage quirks (no `xattr`, restricted hard links, SELinux) need a device. |

## What needs a human

These need a person, whatever machine the agent runs on. They are listed in [manual verification](manual-verification.md):

- Behavior inside Serato DJ, Rekordbox, and Traktor: whether they accept written crates, XML, `master.db` changes, and patched `collection.nml`, and whether cues survive tag writes.
- Listening by ear, judging spectrograms, and other judgment calls.
- Anything that opens a live DJ database. Never do this in automated runs, as AGENTS.md says.

## Known differences on Linux

- **ffmpeg 9 is required for two tests.** Ubuntu 24.04's ffmpeg 6.1 doesn't report errors for the bytes-flipped FLAC that `clean_file_passes_and_corrupt_file_reports_errors` and `finds_a_damaged_file_and_skips_unchanged_ones_next_time` use, so they fail. A static ffmpeg 9.0.2 passes both. `setup-linux.sh` links one at `~/.local/bin/ffmpeg`. Overtone accepts ffmpeg 6 or newer (`MIN_MAJOR_VERSION` in `crates/ffmpeg/src/locate.rs`), so whether its integrity check is reliable on 6.x is an open question.
- **A software Vulkan driver is required for one test.** Without `mesa-vulkan-drivers`, `ink_stays_finite_through_drops_and_changes_of_look` fails with "WriteOnly access to storage textures with format Rg32Float is not supported", because wgpu picks a weaker fallback adapter.
- **Test logs show ALSA errors.** `ALSA lib ... Unknown PCM default` appears because the container has no sound card. The tests still pass.
- **Maven Central rate-limits shared IPs.** `just android-build` copies `scripts/gradle/maven-mirror.init.gradle` into `~/.gradle/init.d/` on Linux, the same workaround the Android workflow uses.
- **The gitleaks and actionlint hooks need Go 1.27.5.** `prek` builds them from source and downloads Go from `go.dev` when the installed one is older. Ubuntu 24.04 ships 1.22, so `setup-linux.sh` installs Go from `dl.google.com`, with a pinned checksum.
- **Network.** A sandbox needs `dl.google.com` for the Android SDK, the NDK, and Go. It needs `archive.org` for `--music`, which most sandboxes block, and the Rust and frontend tests don't use it.

## Handoff checks for the Apple Silicon agent

The Linux path was written and measured from a Linux container. These checks confirm that it agrees from a Mac, and that the Apple Silicon path is still good after the edits to shared files (`scripts/android.sh`, the `justfile`, `scripts/setup-dev.sh`):

1. `just setup --check` passes, and `scripts/setup-linux.sh` stops on macOS with a pointer to `just setup`.
2. `cargo test --locked --workspace` passes, and its counts are close to Linux's (965 passed). Note any test that passes only on one side.
3. `scripts/android.sh check` and `just android-setup` still work without `--build-only` (the SDK package list is now built in an array, so confirm it runs under macOS's bash 3.2), and `just android-build` still builds the APK.
4. `just android-dev` boots the emulator and runs the app.
5. Every row above is right: nothing under "Linux can verify" fails on the Mac, and nothing under "needs Apple Silicon" turns out to work on Linux.
6. The two ffmpeg-dependent tests pass with Homebrew's ffmpeg, and `ffmpeg 6` is understood to be a risk for the integrity check.
