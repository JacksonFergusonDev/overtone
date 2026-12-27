//! Now Playing and remote commands through `playwire`
//! (`MPNowPlayingInfoCenter` and `MPRemoteCommandCenter` on macOS, MPRIS on
//! Linux), and display sleep through `keepawake` (an IOKit
//! `PreventUserIdleDisplaySleep` assertion, as IINA's `SleepPreventer` once
//! took, or `org.freedesktop.ScreenSaver`). Both crates hold the `unsafe` FFI
//! the workspace forbids here.

use std::sync::Arc;
use std::time::Duration;

use playwire::{Capabilities, Event, MediaControls, PlaybackState, PlayerConfig, Repeat, Track};

use super::{NowPlayingTrack, NowPlayingTransport, file_url};
use crate::ipc::MediaCommand;

/// The `.desktop` file Tauri writes is named after the product. GNOME and KDE
/// use it to find the app's name and icon.
const DESKTOP_ENTRY: &str = "Overtone";

type Sender = Arc<dyn Fn(MediaCommand) -> bool + Send + Sync>;

#[derive(Default)]
pub(super) struct Platform {
    send: Option<Sender>,
    controls: Option<MediaControls>,
    #[cfg(target_os = "macos")]
    awake: Option<keepawake::KeepAwake>,
    #[cfg(target_os = "linux")]
    awake: Option<crate::linux_desktop::Inhibitor>,
}

impl Platform {
    /// Sets where remote commands go once Now Playing is registered. Runs
    /// on the main thread on macOS and on the media worker thread on Linux.
    pub(super) fn start(&mut self, send: impl Fn(MediaCommand) -> bool + Send + Sync + 'static) {
        self.send = Some(Arc::new(send));
    }

    /// Publishes Now Playing, registering for remote commands first if
    /// Overtone isn't registered. Runs on the main thread on macOS and on the
    /// media worker thread on Linux.
    pub(super) fn publish(&mut self, track: &NowPlayingTrack, transport: NowPlayingTransport) {
        if self.controls.is_none()
            && let Some(send) = self.send.clone()
        {
            let handler = move |event: Event| {
                if let Some(command) = command(&event) {
                    send(command);
                }
            };
            // Without Now Playing the app still plays; only the media keys
            // and Control Center go quiet.
            self.controls = MediaControls::new(
                PlayerConfig::new("Overtone").desktop_entry(DESKTOP_ENTRY),
                handler,
            )
            .ok();
        }
        let Some(controls) = self.controls.as_mut() else {
            return;
        };
        let _ = controls.set_state(&playback_state(track, transport));
    }

    /// Clears Now Playing and removes every remote command handler, so the
    /// media keys go back to Music or whatever played last. Dropping the
    /// controls detaches both. Runs on the main thread on macOS and on the
    /// media worker thread on Linux.
    pub(super) fn release(&mut self) {
        self.controls = None;
    }

    pub(super) fn keep_display_awake(&mut self, awake: bool) {
        if !awake {
            // Dropping the guard releases the assertion.
            self.awake = None;
        } else if self.awake.is_none() {
            #[cfg(target_os = "linux")]
            {
                self.awake = crate::linux_desktop::Inhibitor::new().ok();
            }
            #[cfg(target_os = "macos")]
            {
                self.awake = keepawake::Builder::default()
                    .display(true)
                    .reason("Playing the Visualizer")
                    .create()
                    .ok();
            }
        }
    }
}

/// The app command for a remote command, or `None` for controls Overtone
/// doesn't offer (stop, shuffle, repeat, volume).
fn command(event: &Event) -> Option<MediaCommand> {
    Some(match event {
        Event::Play => MediaCommand::Play,
        Event::Pause => MediaCommand::Pause,
        Event::PlayPause => MediaCommand::TogglePlayPause,
        Event::Next => MediaCommand::NextTrack,
        Event::Previous => MediaCommand::PreviousTrack,
        Event::SeekTo(position) => MediaCommand::Seek {
            position_sec: position.as_secs_f64(),
        },
        _ => return None,
    })
}

fn playback_state(track: &NowPlayingTrack, transport: NowPlayingTransport) -> PlaybackState {
    PlaybackState {
        track: Some(Track {
            id: track.id.0.to_string(),
            title: track.title.clone(),
            artists: track.artist.iter().cloned().collect(),
            album: track.album.clone().unwrap_or_default(),
            artwork_url: track.artwork.as_deref().map_or_default(file_url),
            url: String::new(),
        }),
        playing: transport.playing,
        position: Duration::from_secs_f64(transport.elapsed_sec),
        duration: (transport.duration_sec > 0.0)
            .then(|| Duration::from_secs_f64(transport.duration_sec)),
        volume: 1.0,
        repeat: Repeat::Off,
        shuffle: false,
        capabilities: Capabilities {
            can_go_next: true,
            can_go_previous: true,
            can_seek: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use overtone_core::model::TrackId;

    use super::*;

    #[test]
    fn remote_commands_map_to_player_commands() {
        assert_eq!(command(&Event::Play), Some(MediaCommand::Play));
        assert_eq!(command(&Event::Pause), Some(MediaCommand::Pause));
        assert_eq!(
            command(&Event::PlayPause),
            Some(MediaCommand::TogglePlayPause)
        );
        assert_eq!(command(&Event::Next), Some(MediaCommand::NextTrack));
        assert_eq!(command(&Event::Previous), Some(MediaCommand::PreviousTrack));
        assert_eq!(
            command(&Event::SeekTo(Duration::from_millis(61_500))),
            Some(MediaCommand::Seek { position_sec: 61.5 })
        );
        assert_eq!(command(&Event::Stop), None);
    }

    #[test]
    fn playback_state_carries_track_and_transport() {
        let track = NowPlayingTrack {
            id: TrackId(7),
            title: "Night Bus".into(),
            artist: Some("Burial".into()),
            album: None,
            artwork: Some(PathBuf::from("/tmp/7.jpg")),
        };
        let paused = NowPlayingTransport {
            elapsed_sec: 12.5,
            duration_sec: 0.0,
            playing: false,
        };
        let state = playback_state(&track, paused);
        let published = state.track.expect("track");
        assert_eq!(published.id, "7");
        assert_eq!(published.artists, ["Burial"]);
        assert_eq!(published.album, "");
        assert_eq!(published.artwork_url, "file:///tmp/7.jpg");
        assert!(!state.playing);
        assert_eq!(state.position, Duration::from_millis(12_500));
        assert_eq!(state.duration, None);
    }

    /// What a desktop's media keys and controls see. Needs a session bus, so
    /// CI runs the tests under `dbus-run-session`.
    #[cfg(target_os = "linux")]
    #[test]
    fn media_keys_reach_the_app_over_mpris() {
        use std::sync::{Mutex, mpsc};
        use std::time::Instant;

        const NAME: &str = "org.mpris.MediaPlayer2.Overtone";
        const STEP_TIMEOUT: Duration = Duration::from_secs(15);

        fn with_deadline<T: Send + 'static>(
            step: &str,
            timeout: Duration,
            f: impl FnOnce() -> T + Send + 'static,
        ) -> T {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)));
            });
            match rx.recv_timeout(timeout) {
                Ok(Ok(value)) => value,
                Ok(Err(payload)) => std::panic::resume_unwind(payload),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    panic!("MPRIS test stalled for more than {timeout:?} during: {step}");
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    panic!("MPRIS test helper exited unexpectedly during: {step}");
                }
            }
        }

        fn run_on_worker<T: Send + 'static>(
            step: &str,
            dispatch: &crate::media::Dispatcher,
            timeout: Duration,
            f: impl FnOnce() -> T + Send + 'static,
        ) -> T {
            let (tx, rx) = mpsc::channel();
            dispatch(Box::new(move || {
                let _ = tx.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)));
            }));
            match rx.recv_timeout(timeout) {
                Ok(Ok(value)) => value,
                Ok(Err(payload)) => std::panic::resume_unwind(payload),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    panic!("MPRIS test stalled for more than {timeout:?} during: {step}");
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    panic!("MPRIS media worker exited unexpectedly during: {step}");
                }
            }
        }

        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
            eprintln!("skipped: no D-Bus session bus");
            return;
        }
        let bus = with_deadline("connect to D-Bus session bus", STEP_TIMEOUT, || {
            zbus::block_on(
                zbus::connection::Builder::session()
                    .method_timeout(STEP_TIMEOUT)
                    .build(),
            )
            .expect("session bus")
        });
        let registered = |step: &str| {
            let bus = bus.clone();
            with_deadline(step, STEP_TIMEOUT, move || {
                zbus::block_on(async {
                    zbus::fdo::DBusProxy::new(&bus)
                        .await
                        .expect("bus proxy")
                        .name_has_owner(NAME.try_into().expect("bus name"))
                        .await
                        .expect("name query")
                })
            })
        };

        let dispatch = crate::media::background_dispatcher();
        let (sent, received) = mpsc::channel();
        let platform = Arc::new(Mutex::new(Platform::default()));
        {
            let platform = Arc::clone(&platform);
            run_on_worker("start platform", &dispatch, STEP_TIMEOUT, move || {
                platform
                    .lock()
                    .expect("platform lock")
                    .start(move |command| sent.send(command).is_ok());
            });
        }
        assert!(
            !registered("check MPRIS name before publish"),
            "nothing is published before the first track"
        );

        let track = NowPlayingTrack {
            id: TrackId(7),
            title: "Night Bus".into(),
            artist: Some("Burial".into()),
            album: None,
            artwork: None,
        };
        let transport = NowPlayingTransport {
            elapsed_sec: 1.0,
            duration_sec: 60.0,
            playing: true,
        };
        {
            let platform = Arc::clone(&platform);
            run_on_worker(
                "publish track over MPRIS",
                &dispatch,
                STEP_TIMEOUT,
                move || {
                    platform
                        .lock()
                        .expect("platform lock")
                        .publish(&track, transport);
                },
            );
        }

        let status: String = with_deadline("query PlaybackStatus property", STEP_TIMEOUT, {
            let bus = bus.clone();
            move || {
                zbus::block_on(async {
                    let player = zbus::Proxy::new(
                        &bus,
                        NAME,
                        "/org/mpris/MediaPlayer2",
                        "org.mpris.MediaPlayer2.Player",
                    )
                    .await
                    .expect("proxy");
                    player.get_property("PlaybackStatus").await.expect("status")
                })
            }
        });
        assert_eq!(status, "Playing");

        with_deadline("call MPRIS PlayPause method", STEP_TIMEOUT, {
            let bus = bus.clone();
            move || {
                zbus::block_on(async {
                    let player = zbus::Proxy::new(
                        &bus,
                        NAME,
                        "/org/mpris/MediaPlayer2",
                        "org.mpris.MediaPlayer2.Player",
                    )
                    .await
                    .expect("proxy");
                    player
                        .call_method("PlayPause", &())
                        .await
                        .expect("PlayPause");
                });
            }
        });
        assert_eq!(
            received
                .recv_timeout(STEP_TIMEOUT)
                .expect("wait for TogglePlayPause command"),
            MediaCommand::TogglePlayPause
        );

        // Dropping the controls gives up the bus name on MPRIS's own thread,
        // a moment later, so wait for it rather than checking at once.
        {
            let platform = Arc::clone(&platform);
            run_on_worker(
                "release MPRIS controls",
                &dispatch,
                STEP_TIMEOUT,
                move || {
                    platform.lock().expect("platform lock").release();
                },
            );
        }
        let deadline = Instant::now() + STEP_TIMEOUT;
        while registered("poll MPRIS bus name release") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !registered("verify MPRIS bus name released"),
            "a finished track gives up the media keys"
        );
    }
}
