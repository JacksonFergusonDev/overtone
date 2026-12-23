# System media integration: Now Playing, media keys, and display sleep

Decided November 29, 2026. Implemented in `app/src-tauri/src/media/` (the session and its macOS backend), `app/src-tauri/src/commands/player.rs` (where Now Playing is published), and `app/src/store/player.ts` (`handleMediaCommand`, `keepDisplayAwake`).

## Why

Native playback (`crates/audio/src/playback.rs`) replaced the webview's `<audio>` element. WKWebView used to publish Now Playing and take media keys for that element, so the move left Overtone with neither: the menu bar and Control Center showed nothing, and the play/pause key went to whatever else had played last. IINA, the mpv-based macOS player, solves the same problem for a non-AVPlayer engine, and this follows its design:

- `NowPlayingInfoManager.swift` publishes `MPNowPlayingInfoCenter` info (title, artist, album, duration, elapsed time, rate, artwork) when the file, pause state, or position changes, not on a timer. macOS extrapolates elapsed time from the rate.
- `MediaPlayerIntegration.swift` registers `MPRemoteCommandCenter` handlers for play, pause, toggle, next, previous, and change playback position, and routes them to the player's own commands.
- `SleepPreventer.swift` keeps the display awake while video plays, and holds nothing while paused.

## Decision

- Use [`playwire`](https://crates.io/crates/playwire) 2.1 for Now Playing and remote commands, and [`keepawake`](https://crates.io/crates/keepawake) 0.6 for the display-sleep assertion. Both are macOS and Linux dependencies of the app crate, and nothing platform-specific is in `crates/audio`. On Linux they speak MPRIS and `org.freedesktop.ScreenSaver` over D-Bus ([Linux desktop app](linux-desktop.md)).
- Remote commands reach the webview over a Tauri `Channel` (`media_subscribe`), and the player store carries them out with the same functions as the player bar. Next and previous therefore follow the [queue and the list you started from](play-queue.md) and skip missing files, and play, pause, and seek go through the existing transport queue and `player_*` commands.
- The `player_load`, `player_play`, `player_pause`, and `player_seek` commands publish Now Playing after the engine answers. `player_state`, which the webview polls every 150 ms while playing, republishes only when playback stopped or started on its own (the track ended or the device failed), so Now Playing is never republished on a timer.
- Cover art is read from the file's tags (`overtone_audio::tags::read_cover_art`, front cover first) after playback starts, cropped to a centered square, scaled to 600 px with the [`image`](https://crates.io/crates/image) crate, and written as a JPEG to `~/Library/Caches/com.jacksonferguson.overtone/now-playing/` (only the current track's), and handed to `playwire` as a `file://` URL. Only the tags are parsed (no audio), and it runs after the engine has started playing, so it never delays the first sound. IINA makes the same thumbnail with `CGImageSourceCreateThumbnailAtIndex` (`NowPlayingInfoManager.swift`) for two reasons: `playwire` hands AppKit the whole file and uses the image's own size as its bounds, so a 3000 px cover is decoded in full and held while it plays, and macOS draws a small cover with grey bars. A cover `image` can't decode is written unchanged.
- Overtone registers with Now Playing on the first published track, not at launch, and gives it up (dropping `MediaControls`, which clears the info and removes every remote-command target) when the track ends or fails. Pausing keeps it, so the play key resumes Overtone. IINA learned this in its issue #4331: a player that stays registered with nothing playing keeps the play key from Music and Spotify, and clearing the info alone isn't enough (`NowPlayingInfoManager.swift`, `AppDelegate.swift`).
- The engine closes its `cpal` output stream 45 seconds after playback pauses or ends (`IDLE_RELEASE` in `crates/audio/src/playback.rs`). A running CoreAudio stream makes coreaudiod hold an idle-sleep assertion, so before this the Mac never idle-slept after the first play. mpv, which IINA plays through, likewise stops its audio output while paused. The grace period keeps resuming instant and avoids clipping the first second on Bluetooth headphones, which take a moment to wake. Play and load reopen the stream at the same position.
- On macOS, `playwire` and `keepawake` calls run on the main thread through `AppHandle::run_on_main_thread`, because AppKit and MediaPlayer objects belong there. On Linux, both run on a dedicated background worker thread (`media::background_dispatcher`), because `playwire`'s MPRIS backend and `keepawake`'s `org.freedesktop.ScreenSaver` calls perform synchronous D-Bus IPC with no timeout and must never freeze the GTK main thread.
- The display stays awake only while the **Visualizer** view is showing and a track is playing. Pausing, a track ending, or leaving the view releases the assertion. Listening in the library views never keeps the display on.

## Candidates

| Crate | Version, updated | Downloads (90 days) | License | macOS bindings | Fits |
|---|---|---|---|---|---|
| `objc2-media-player` | 0.3.2, Oct 2025 | 137k | Zlib, Apache-2.0, or MIT | itself | Every call is `unsafe`, which the workspace forbids (`unsafe_code = "forbid"`) |
| `souvlaki` | 0.9.3, Oct 2026 | 179k | MIT | legacy `objc` 0.2 and `block` 0.1 | Never sets `MPNowPlayingInfoPropertyPlaybackRate`, so Control Center's scrubber doesn't advance; reads the seek position from the private `_positionTime` ivar; a second Objective-C binding stack beside Tauri's `objc2` |
| `playwire` | 2.1.0, Nov 2026 | 8k | MIT or Apache-2.0 | `objc2` 0.6 and `objc2-media-player` 0.3, the versions Tauri already uses | Sets rate and elapsed time, the macOS `playbackState`, artwork from a URL, and the public `positionTime` accessor |
| `keepawake` | 0.6.1, Aug 2026 | 257k | MIT | `objc2-io-kit` | IOKit display assertion with a drop guard, as IINA does |

All four are compatible with GPL-3.0-only. MSRVs (1.69 to 1.87) are below the pinned toolchain.

Writing the bindings ourselves on `objc2-media-player` would take about 250 lines, but needs a carve-out from the workspace's `forbid(unsafe_code)`. A crate keeps that `unsafe` out of this repository, the same reason `blake3` hashing avoids memory mapping (see [content hashing](content-hashing.md)). There is nothing to benchmark: each choice makes the same few Objective-C calls on rare events.

`playwire` is young (first release August 2026, one maintainer). Its macOS backend is 330 lines and was read in full before adopting it. The risks, and what limits them:

- Its handle claims `Send` but touches MediaPlayer objects from whatever thread calls it. Overtone only calls it from the main thread.
- It loads artwork URLs on a background thread. Overtone only passes local `file://` URLs, so the load is a fast disk read.
- It also enables stop, shuffle, and repeat commands. Overtone ignores them (`media::macos::command` maps them to nothing).

If `playwire` stalls, replacing it means either `souvlaki` with the scrubber limitation, or a small audited module on `objc2-media-player` with a reviewed exception to the `unsafe` lint.

`NSProcessInfo.beginActivity(.idleDisplaySleepDisabled)`, which the first plan named, needs `unsafe` to end the activity in `objc2-foundation`. The IOKit assertion `keepawake` takes is what IINA's `SleepPreventer` used before it moved to `ProcessInfo.beginActivity` (IINA issues #3842 and #3478 found macOS power management unreliable either way). It shows up the same way in `pmset -g assertions`, and IOKit at least returns a status code.

## Android background playback

Android publishes the shared Rust playback metadata and transport to a platform `MediaSession` owned by a `mediaPlayback` foreground service. The platform session wraps the existing Oboe engine and uses Android's `MediaStyle` notification. This keeps the existing queue, Check preview, and Quick Double on the same transport and requires no second playback engine or Android player adapter. The Tauri mobile plugin publishes from a worker so it can wait on Android's main thread.

While playing, the service holds audio focus and a partial wake lock. A pause releases the wake lock, keeps the controls available for up to five minutes, and gives up foreground priority after a short grace period. A pause for a phone call or another short interruption keeps foreground priority for those five minutes, because Android 12 and later normally refuse to give it back to an app in the background, and playback could not resume when the call ends. Track transitions use the same grace period so the existing queue can advance while the app is in the background. Home, screen lock, and backing out of the root screen leave the activity available to handle system commands and queue advancement. Removing the task from Recents stops the service.

- [Android background playback](https://developer.android.com/media/media3/session/background-playback)
- [Android media controls](https://developer.android.com/media/implement/surfaces/mobile)
