//! What visualizers need from the system: a native view behind the web page,
//! and the display's limits.
//!
//! The page picks the visualizer and tells this module where it goes; a
//! thread of its own draws it at the display's pace. macOS, Android, Windows,
//! and Linux have the native view. Elsewhere [`Stage::visualizers`] is empty
//! and the page says that this system can't draw them.

#[cfg(any(
    target_os = "macos",
    target_os = "android",
    target_os = "windows",
    target_os = "linux"
))]
mod cover;
#[cfg(any(
    target_os = "macos",
    target_os = "android",
    target_os = "windows",
    target_os = "linux"
))]
mod renderer;
#[cfg(any(
    target_os = "macos",
    target_os = "android",
    target_os = "windows",
    target_os = "linux"
))]
mod shelf;
#[cfg(any(
    target_os = "macos",
    target_os = "android",
    target_os = "windows",
    target_os = "linux"
))]
mod slot;

use std::sync::Mutex;

use overtone_core::model::{BeatStructure, MusicMap, TrackId};
use overtone_visualizer::levels::LoudnessReference;
#[cfg(any(
    target_os = "macos",
    target_os = "android",
    target_os = "windows",
    target_os = "linux"
))]
use overtone_visualizer::pace::Display;

use crate::error::CommandError;
use crate::ipc::StageArea;

/// The one native stage of the main window.
#[derive(Default)]
pub struct Stage {
    #[cfg(any(
        target_os = "macos",
        target_os = "android",
        target_os = "windows",
        target_os = "linux"
    ))]
    renderer: slot::Slot<renderer::Renderer>,
    /// The last place the page asked for, which a renderer that was still
    /// starting hasn't heard.
    #[cfg(any(
        target_os = "macos",
        target_os = "android",
        target_os = "windows",
        target_os = "linux"
    ))]
    moved: Mutex<Option<StageArea>>,
    /// Whether the person asked for HDR highlights, kept for a renderer that
    /// starts later.
    hdr: std::sync::atomic::AtomicBool,
    /// The artwork tint. Locked after `renderer` where both are.
    #[cfg(any(
        target_os = "macos",
        target_os = "android",
        target_os = "windows",
        target_os = "linux"
    ))]
    cover: Mutex<cover::Cover>,
}

/// How many times brighter than SDR white the display can go, 1 being no more.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Headroom {
    /// The most it can ever do, which decides whether HDR is worth drawing.
    pub potential: f32,
    /// What it can do right now, which the picture stays within.
    pub current: f32,
}

impl Default for Headroom {
    fn default() -> Self {
        Self {
            potential: 1.0,
            current: 1.0,
        }
    }
}

/// Finds the limits of the display that shows `webview` and passes them on,
/// from the main thread.
#[cfg(target_os = "macos")]
fn look_up_display<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    found: impl FnOnce(Display, Headroom) + Send + 'static,
) {
    // Fails only while the app is shutting down.
    let _ = webview.with_webview(move |page| {
        let headroom = overtone_underlay::edr_headroom(&page);
        if let Some(display) = overtone_underlay::Display::showing(&page) {
            found(
                Display {
                    hz: display.hz,
                    sharpness: display.sharpness,
                },
                Headroom {
                    potential: headroom.potential,
                    current: headroom.current,
                },
            );
        }
    });
}

#[cfg(target_os = "android")]
fn look_up_display<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    found: impl FnOnce(Display, Headroom) + Send + 'static,
) {
    let _ = webview.with_webview(move |page| {
        overtone_underlay::Display::showing_async(&page, move |display| {
            found(
                Display {
                    hz: display.hz,
                    sharpness: display.sharpness,
                },
                Headroom::default(),
            );
        });
    });
}

#[cfg(target_os = "windows")]
fn look_up_display<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    found: impl FnOnce(Display, Headroom) + Send + 'static,
) {
    let found_one = overtone_underlay::window_of(&webview.window())
        .and_then(overtone_underlay::Display::showing);
    if let Some(display) = found_one {
        found(
            Display {
                hz: display.hz,
                sharpness: display.sharpness,
            },
            Headroom::default(),
        );
    }
}

#[cfg(target_os = "linux")]
fn look_up_display<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    found: impl FnOnce(Display, Headroom) + Send + 'static,
) {
    // GTK needs its own thread. Fails only while the app is shutting down.
    let _ = webview.with_webview(move |page| {
        if let Some(display) = overtone_underlay::Display::showing(&page) {
            found(
                Display {
                    hz: display.hz,
                    sharpness: display.sharpness,
                },
                Headroom::default(),
            );
        }
    });
}

#[cfg(any(
    target_os = "macos",
    target_os = "android",
    target_os = "windows",
    target_os = "linux"
))]
impl Stage {
    /// The visualizers this stage can draw, by their names in the page.
    #[allow(clippy::unused_self)]
    pub fn visualizers(&self) -> &'static [&'static str] {
        renderer::VISUALIZERS
    }

    /// Shows `visualizer` at `area` and waits until its first frame is up. A
    /// switch that `shuffled` made waits for a downbeat first. With
    /// `reduced_motion`, the light stays in place during the switch. Blocks,
    /// so call it off the main thread.
    pub fn show<R: tauri::Runtime>(
        &self,
        webview: &tauri::Webview<R>,
        player: &std::sync::Arc<overtone_audio::PlaybackEngine>,
        visualizer: &str,
        area: StageArea,
        shuffled: bool,
        reduced_motion: bool,
    ) -> Result<(), CommandError> {
        self.move_to(None)?;
        let renderer = self.renderer(webview, player)?;
        let area = self.move_to(None)?.unwrap_or(area);
        renderer.show(visualizer, area, shuffled, reduced_motion)
    }

    /// Gets `visualizer` ready, so that showing it later is instant.
    pub fn prepare<R: tauri::Runtime>(
        &self,
        webview: &tauri::Webview<R>,
        player: &std::sync::Arc<overtone_audio::PlaybackEngine>,
        visualizer: &str,
    ) -> Result<(), CommandError> {
        self.renderer(webview, player)?.prepare(visualizer);
        Ok(())
    }

    /// The running renderer, or a new one. Returns a copy, so a slow first
    /// frame doesn't hold up `hide`.
    fn renderer<R: tauri::Runtime>(
        &self,
        webview: &tauri::Webview<R>,
        player: &std::sync::Arc<overtone_audio::PlaybackEngine>,
    ) -> Result<renderer::Renderer, CommandError> {
        self.renderer.get_or_start(
            |running| !running.stopped(),
            || renderer::Renderer::start(webview, player),
            |started| {
                started.set_hdr(self.hdr.load(std::sync::atomic::Ordering::Relaxed));
                started.set_hue(self.lock_cover()?.hue());
                Ok(())
            },
        )
    }

    /// Lets the brightest light go past white on displays that can show it.
    pub fn set_hdr(&self, hdr: bool) -> Result<(), CommandError> {
        self.hdr.store(hdr, std::sync::atomic::Ordering::Relaxed);
        self.with(|renderer| renderer.set_hdr(hdr))
    }

    /// Lets the artwork and key tint the visualizers. Returns the playing
    /// track if its hue is now needed, for [`Self::found_cover`].
    pub fn set_cover_tint(&self, on: bool) -> Result<Option<TrackId>, CommandError> {
        self.change_cover(|cover| cover.switch(on))
    }

    /// Whether `track` is playing and the tint is on.
    pub fn wants_cover(&self, track: TrackId) -> bool {
        self.lock_cover().is_ok_and(|cover| cover.wants(track))
    }

    /// Takes the hue that `track`'s artwork and key ask for.
    pub fn found_cover(&self, track: TrackId, hue: Option<f32>) -> Result<(), CommandError> {
        self.change_cover(|cover| cover.found(track, hue))
    }

    /// Changes the tint and shows the result, in one step, so that changes
    /// reach the renderer in order.
    fn change_cover<T>(&self, f: impl FnOnce(&mut cover::Cover) -> T) -> Result<T, CommandError> {
        let renderer = self.lock()?;
        let mut cover = self.lock_cover()?;
        let answer = f(&mut cover);
        if let Some(renderer) = renderer.as_ref() {
            renderer.set_hue(cover.hue());
        }
        Ok(answer)
    }

    fn lock_cover(&self) -> Result<std::sync::MutexGuard<'_, cover::Cover>, CommandError> {
        self.cover
            .lock()
            .map_err(|_| CommandError::internal("cover tint lock poisoned"))
    }

    pub fn set_area(&self, area: StageArea) -> Result<(), CommandError> {
        self.move_to(Some(area))?;
        self.with(|renderer| renderer.set_area(area))
    }

    /// Notes the last place asked for, and returns the one before.
    fn move_to(&self, area: Option<StageArea>) -> Result<Option<StageArea>, CommandError> {
        let mut moved = self
            .moved
            .lock()
            .map_err(|_| CommandError::internal("visualizer area lock poisoned"))?;
        Ok(std::mem::replace(&mut *moved, area))
    }

    pub fn hide(&self) -> Result<(), CommandError> {
        self.with(renderer::Renderer::hide)
    }

    pub fn next_look(&self) -> Result<(), CommandError> {
        self.with(renderer::Renderer::next_look)
    }

    pub fn set_beats(&self, beats: Option<BeatStructure>) -> Result<(), CommandError> {
        self.with(|renderer| renderer.set_beats(beats))
    }

    /// Whether the renderer already has `track`'s music map and loudness.
    pub fn holds_track(&self, track: TrackId) -> bool {
        self.lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|renderer| renderer.holds_track(track)))
            .unwrap_or(false)
    }

    /// Names the playing track, which makes the renderer forget another
    /// track's music map and loudness until `finish_track` brings the new
    /// ones.
    pub fn begin_track(&self, track: Option<TrackId>) -> Result<(), CommandError> {
        self.change_cover(|cover| cover.begin(track))?;
        self.with(|renderer| renderer.begin_track(track))
    }

    /// The music map and loudness audit found for `track`, either of which
    /// may be missing.
    pub fn finish_track(
        &self,
        track: Option<TrackId>,
        map: Option<MusicMap>,
        reference: Option<LoudnessReference>,
    ) -> Result<(), CommandError> {
        self.with(|renderer| renderer.finish_track(track, map, reference))
    }

    fn with(&self, f: impl FnOnce(&renderer::Renderer)) -> Result<(), CommandError> {
        if let Some(renderer) = self.lock()?.as_ref() {
            f(renderer);
        }
        Ok(())
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Option<renderer::Renderer>>, CommandError> {
        self.renderer.lock()
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "android",
    target_os = "windows",
    target_os = "linux"
)))]
#[allow(clippy::unused_self, clippy::unnecessary_wraps)]
impl Stage {
    pub fn visualizers(&self) -> &'static [&'static str] {
        &[]
    }

    pub fn show<R: tauri::Runtime>(
        &self,
        _webview: &tauri::Webview<R>,
        _player: &std::sync::Arc<overtone_audio::PlaybackEngine>,
        _visualizer: &str,
        _area: StageArea,
        _shuffled: bool,
        _reduced_motion: bool,
    ) -> Result<(), CommandError> {
        Err(CommandError::internal(
            "this system has no native visualizers",
        ))
    }

    pub fn prepare<R: tauri::Runtime>(
        &self,
        _webview: &tauri::Webview<R>,
        _player: &std::sync::Arc<overtone_audio::PlaybackEngine>,
        _visualizer: &str,
    ) -> Result<(), CommandError> {
        Ok(())
    }

    pub fn set_area(&self, _area: StageArea) -> Result<(), CommandError> {
        Ok(())
    }

    pub fn hide(&self) -> Result<(), CommandError> {
        Ok(())
    }

    pub fn next_look(&self) -> Result<(), CommandError> {
        Ok(())
    }

    pub fn set_hdr(&self, _hdr: bool) -> Result<(), CommandError> {
        Ok(())
    }

    pub fn set_cover_tint(&self, _on: bool) -> Result<Option<TrackId>, CommandError> {
        Ok(None)
    }

    pub fn wants_cover(&self, _track: TrackId) -> bool {
        false
    }

    pub fn found_cover(&self, _track: TrackId, _hue: Option<f32>) -> Result<(), CommandError> {
        Ok(())
    }

    pub fn set_beats(&self, _beats: Option<BeatStructure>) -> Result<(), CommandError> {
        Ok(())
    }

    pub fn holds_track(&self, _track: TrackId) -> bool {
        false
    }

    pub fn begin_track(&self, _track: Option<TrackId>) -> Result<(), CommandError> {
        Ok(())
    }

    pub fn finish_track(
        &self,
        _track: Option<TrackId>,
        _map: Option<MusicMap>,
        _reference: Option<LoudnessReference>,
    ) -> Result<(), CommandError> {
        Ok(())
    }
}
