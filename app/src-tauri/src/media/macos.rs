//! Now Playing and remote commands through `playwire`
//! (`MPNowPlayingInfoCenter` and `MPRemoteCommandCenter`), and display
//! sleep through `keepawake` (an IOKit `PreventUserIdleDisplaySleep`
//! assertion, as IINA's `SleepPreventer` once took). Both crates hold the
//! `unsafe` FFI the workspace forbids here.

use std::sync::Arc;
use std::time::Duration;

use playwire::{Capabilities, Event, MediaControls, PlaybackState, PlayerConfig, Repeat, Track};

use super::{NowPlayingTrack, NowPlayingTransport, file_url};
use crate::ipc::MediaCommand;

type Sender = Arc<dyn Fn(MediaCommand) -> bool + Send + Sync>;

#[derive(Default)]
pub(super) struct Platform {
    send: Option<Sender>,
    controls: Option<MediaControls>,
    awake: Option<keepawake::KeepAwake>,
}

impl Platform {
    /// Sets where remote commands go once Now Playing is registered. Runs
    /// on the main thread.
    pub(super) fn start(&mut self, send: impl Fn(MediaCommand) -> bool + Send + Sync + 'static) {
        self.send = Some(Arc::new(send));
    }

    /// Publishes Now Playing, registering for remote commands first if
    /// Overtone isn't registered. Runs on the main thread.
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
            self.controls = MediaControls::new(PlayerConfig::new("Overtone"), handler).ok();
        }
        let Some(controls) = self.controls.as_mut() else {
            return;
        };
        let _ = controls.set_state(&playback_state(track, transport));
    }

    /// Clears Now Playing and removes every remote command handler, so the
    /// media keys go back to Music or whatever played last. Dropping the
    /// controls detaches both. Runs on the main thread.
    pub(super) fn release(&mut self) {
        self.controls = None;
    }

    pub(super) fn keep_display_awake(&mut self, awake: bool) {
        if !awake {
            // Dropping the guard releases the assertion.
            self.awake = None;
        } else if self.awake.is_none() {
            self.awake = keepawake::Builder::default()
                .display(true)
                .reason("Playing the Visualizer")
                .create()
                .ok();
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
}
