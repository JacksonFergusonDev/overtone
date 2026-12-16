# Android APK port plan

Overtone targets macOS as its primary desktop platform, with portable Rust crates underneath a Tauri v2 shell. This plan covers producing a sideloadable `aarch64` Android APK so you can listen to your local music library, inspect waveforms and spectrograms, run spectral audits, tag vibes, edit tags, and use the WebGL 2 visualizer on an Android phone.

## Scope and decisions

- **Target ABI**: `aarch64-linux-android` only. Modern Android phones are 64-bit ARM, and building one ABI keeps CI fast and APK size small.
- **Storage model**: Request `MANAGE_EXTERNAL_STORAGE` (All files access) for sideloaded APKs so Overtone can scan `/storage/emulated/0/Music` and write audio tags in place using direct POSIX paths without duplicating tracks into app-private storage.
- **APK signing**: Start with Gradle's automatic debug signing in GitHub Actions artifacts for fast iteration. Add free self-signed release keystore signing in the final polish PR so upgrades install in place without uninstalling.
- **Desktop-only features on Android**: DJ software sync (Serato, Rekordbox, Traktor), Serato hot cues in Quick Double, USB CDJ export, ffmpeg-dependent integrity/conversion/repair, and Apple Music / Core ML analysis are inactive or hidden on Android. The standalone **Check** view works on Android using the native file and folder pickers and pure-Rust `.zip` / `.7z` archive readers. Desktop-only Tauri commands return an unavailable error on Android so the IPC surface, `ts-rs` bindings, and capability tests stay identical across platforms.
- **SQLite without OpenSSL**: Only `overtone-sync-rekordbox` uses SQLCipher (`PRAGMA key`). Moving `bundled-sqlcipher-vendored-openssl` out of the workspace `rusqlite` entry and into `crates/sync-rekordbox/Cargo.toml`, combined with a `dj-sync` feature on `overtone-core`, lets Android build plain `bundled` SQLite with no OpenSSL cross-compilation.
- **Audio playback**: `cpal` uses Oboe/AAudio on Android. Signalsmith Stretch (Quick Double) needs the C++ runtime, so `.cargo/config.toml` and `app/src-tauri/build.rs` link it statically and the APK doesn't have to package `libc++_shared.so`. The Android workflow checks this.
- **App data directory**: `dirs::data_dir()` returns `None` on Android. On Android, `app/src-tauri/src/lib.rs` resolves the SQLite database path from `app.path().app_data_dir()` instead of passing `None` to `AppState::open`.
- **Android FUSE filesystem edge cases**: Extended attributes (`xattr`) fail with `EOPNOTSUPP` on Android shared storage, and hard links (`persist_noclobber`) can fail with `EPERM`/`EOPNOTSUPP`. Gate `xattr` off Android in `overtone-audio`. When `persist_noclobber` returns `PermissionDenied` or `Unsupported` on Android, `overtone-fs` reserves the name with an exclusive create and renames over that empty file, so it still never replaces an existing one. Android's SELinux policy also refuses the clone request (`FICLONE`) with `EACCES`, which `reflink-copy` doesn't recover from, so `overtone-fs` copies the file itself there.
- **Visualizers**: Particles, Ink, and Flame draw natively with `wgpu` on Vulkan in a `SurfaceView` behind the WebView (see [GPU visualizers](../decisions/gpu-visualizers.md)). The others keep using Three.js and WebGL 2 in the page. The `gpu` feature of `overtone-visualizer` still lets the Linux and Windows apps, which only use its `pace` module, build without `wgpu`.

## PR stack

1. **PR 1: Engineering plan and Cargo cross-compilation prep** (`feat/android-port-prep`). Document this plan, isolate SQLCipher to `overtone-sync-rekordbox`, add the default-on `dj-sync` feature to `overtone-core`, add the default-on `gpu` feature to `overtone-visualizer`, exclude `xattr` on Android, and add the Android `persist_noclobber` fallback in `overtone-fs`.
2. **PR 2: Tauri v2 mobile shell, Android scaffolding, and CI APK build**. Add `staticlib`/`cdylib` crate types, `#[cfg_attr(mobile, tauri::mobile_entry_point)]`, `app_data_dir()` resolution on Android, desktop gating for `tauri-plugin-updater` and fullscreen capabilities, stubbed sync commands on Android, `tauri android init` Gradle project under `app/src-tauri/gen/android/`, and `.github/workflows/android.yml` producing a downloadable `aarch64` debug APK artifact.
3. **PR 3: Android storage permissions, library folder setup, and playback verification**. Add `MANAGE_EXTERNAL_STORAGE` manifest/runtime flow, an Android-compatible library folder selector in Settings (quick-add `/storage/emulated/0/Music` plus path entry, since `directory: true` dialogs are unsupported on Android), verify Oboe playback and spectrogram `asset:` loading under Android WebView CSP, and add device checks to [manual-verification.md](../manual-verification.md).
4. **PR 4: Responsive mobile UI and touch ergonomics**. Add `viewport-fit=cover`, safe-area-inset padding, and a `@media (max-width: 720px)` layout (bottom navigation bar with vibes drawer, 44px single-tap track rows with a long-press menu and multi-select, compact stacked player bar with touch waveform scrubbing, full-width inspector sheet, and hiding desktop-only tabs and controls on Android) while keeping visited views mounted.
5. **PR 5: Local Android emulator preview via `just`**. Add `scripts/android.sh` and `just` recipes (`android-setup`, `android-emu`, `android-dev` / `android-preview`, `android-build`, `android-push-music`) so an Apple Silicon Mac can bootstrap a native `arm64-v8a` Pixel 7 emulator via Homebrew and `sdkmanager` (no Android Studio GUI required) and preview the Android app with hot reload.
6. **PR 6: Native visualizers**. Draw Particles, Ink, and Flame with `wgpu` on Vulkan behind the WebView, and keep the GPU device while Android takes the surface away and gives it back.
7. **Follow-up (PR 7): Android polish and free self-signed release signing**. Add Android `MediaSession` and foreground playback notification so audio continues with the screen off, `FLAG_KEEP_SCREEN_ON` in Visualizer mode, and signed release APK builds in CI using a free self-signed keystore.

## Local emulator preview on Apple Silicon

Apple Silicon Macs run `arm64-v8a` Android Emulator system images natively through Hypervisor.framework, matching modern Android phones without needing an `x86_64` build:

- Run `just android-setup` once (or `just setup --android` in a fresh checkout, which runs it after the regular setup) to install OpenJDK 21, Android command-line tools, NDK `27.2.12479018`, the `arm64-v8a` system image, the `aarch64-linux-android` Rust target, and the `overtone-phone` AVD.
- Run `just android-preview` (alias for `just android-dev`) to boot the emulator if needed and launch Overtone with hot reload. The first build also downloads the SDK platform that `compileSdk` names.
- With several devices connected, set `ANDROID_SERIAL` to the one to use (`adb devices` lists them).
- Optionally run `just android-push-music` (defaults to `local/music`, or to the free tracks `just setup` downloads when that folder doesn't exist) to copy test tracks into `/sdcard/Music/overtone-test` on the emulator, then add `/storage/emulated/0/Music` in **Settings > Library folders** and scan.

## Hot-reloading on a physical Android phone over Wi-Fi

`just android-dev` automatically reuses any online `adb` device instead of booting the emulator, so you can develop on an Apple Silicon Mac and see frontend and CSS edits hot-reload on a phone (such as a Galaxy S25) in about a second without cables:

- **One-time phone setup**: Enable **Developer options** (**Settings > About phone > Software information**, tap **Build number** 7 times), then turn on **Wireless debugging** under **Developer options**.
- **Pair once on the same Wi-Fi**: On the phone open **Wireless debugging > Pair device with pairing code**, then on your Mac run `adb pair <phone-ip>:<pairing-port>` followed by `adb connect <phone-ip>:<connect-port>` (using the IP and port shown on the main **Wireless debugging** screen).
- **Daily dev loop**: Run `just android-dev` on your Mac. It installs the dev shell on your phone once and connects the phone's WebView to Vite over `adb`. Frontend and CSS changes hot-reload immediately, and Rust changes rebuild and re-push automatically.
- **Standalone APK install without wiping app data**: To push a standalone debug build over USB or Wireless ADB while keeping granted permissions and your library database, run `just android-build && adb install -r app/src-tauri/gen/android/app/build/outputs/apk/arm64/debug/app-arm64-debug.apk`.
