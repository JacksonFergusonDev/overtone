//! Android's foreground playback service and system media session.

use tauri::ipc::Channel;
use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{Manager, Wry};

use super::{NowPlayingTrack, NowPlayingTransport};
use crate::ipc::MediaCommand;

pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new("android-media")
        .setup(|app, api| {
            let handle =
                api.register_android_plugin("com.jacksonferguson.overtone", "PlaybackPlugin")?;
            app.manage(Platform(handle));
            Ok(())
        })
        .build()
}

#[derive(Clone)]
pub struct Platform(PluginHandle<Wry>);

impl Platform {
    pub fn start(&self, on_command: impl Fn(MediaCommand) + Send + Sync + 'static) {
        let channel = Channel::<MediaCommand>::new(move |body| {
            on_command(body.deserialize()?);
            Ok(())
        });
        self.call("subscribe", serde_json::json!({ "channel": channel }));
    }

    pub fn publish(&self, track: &NowPlayingTrack, transport: NowPlayingTransport) {
        self.call(
            "publish",
            serde_json::json!({
                "title": track.title,
                "artist": track.artist,
                "album": track.album,
                "artwork": track.artwork,
                "elapsedSec": transport.elapsed_sec,
                "durationSec": transport.duration_sec,
                "playing": transport.playing,
                "canSkip": track.id.0 != 0,
            }),
        );
    }

    pub fn release(&self) {
        self.call("release", ());
    }

    fn call(&self, command: &str, payload: impl serde::Serialize) {
        if let Err(err) = self.0.run_mobile_plugin::<()>(command, payload) {
            log::warn!("Android media {command} failed: {err}");
        }
    }
}
