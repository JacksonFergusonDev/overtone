//! What visualizers need from the system: a native view behind the web page
//! for those drawn in Rust, and the display's limits for all of them.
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
mod renderer;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use overtone_core::model::{BeatStructure, MusicMap, TrackId};
use overtone_visualizer::levels::LoudnessReference;
use overtone_visualizer::pace::{Display, PAGE, Pace};

use crate::error::CommandError;
use crate::ipc::{PagePace, StageArea};

/// The fastest the page is asked to draw. WebKit gives pages 60 animation
/// frames a second even on faster displays, so aiming higher would look like
/// every frame was late.
const PAGE_HZ: f32 = 60.0;

/// The one native stage of the main window.
#[derive(Default)]
pub struct Stage {
    #[cfg(any(
        target_os = "macos",
        target_os = "android",
        target_os = "windows",
        target_os = "linux"
    ))]
    renderer: Mutex<Option<renderer::Renderer>>,
    /// The pace of each visualizer the page draws.
    page: Mutex<HashMap<String, Pace>>,
    /// The display the window is on, as far as anyone has looked.
    display: Arc<Mutex<Display>>,
}

impl Stage {
    /// Takes in the seconds between the page's latest frames of `visualizer`
    /// and says how much of it to draw from now on.
    pub fn pace_page<R: tauri::Runtime>(
        &self,
        webview: &tauri::Webview<R>,
        visualizer: String,
        frames: &[f32],
        disturbed: bool,
    ) -> Result<PagePace, CommandError> {
        let known = Arc::clone(&self.display);
        // Commands like this one run on the main thread, so the answer is
        // here at once. Elsewhere it would be in time for the next call.
        look_up_display(webview, move |display| {
            if let Ok(mut known) = known.lock() {
                *known = display;
            }
        });
        let poisoned = |_| CommandError::internal("visualizer lock poisoned");
        let display = *self
            .display
            .lock()
            .map_err(|_| CommandError::internal("visualizer lock poisoned"))?;
        let display = Display {
            hz: display.hz.min(PAGE_HZ),
            ..display
        };
        let mut paces = self.page.lock().map_err(poisoned)?;
        let pace = paces
            .entry(visualizer)
            .or_insert_with(|| Pace::new(PAGE, display));
        pace.set_display(display);
        if disturbed {
            pace.disturb();
        }
        for &frame in frames {
            pace.frame(frame, None);
        }
        let goal = pace.goal();
        Ok(PagePace {
            pixels: goal.pixels * goal.sharpness,
            every: pace.every(),
        })
    }
}

/// Finds the limits of the display that shows `webview` and passes them on,
/// from the main thread.
#[cfg(target_os = "macos")]
fn look_up_display<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    found: impl FnOnce(Display) + Send + 'static,
) {
    // Fails only while the app is shutting down.
    let _ = webview.with_webview(move |page| {
        if let Some(display) = overtone_underlay::Display::showing(&page) {
            found(Display {
                hz: display.hz,
                sharpness: display.sharpness,
            });
        }
    });
}

#[cfg(target_os = "android")]
fn look_up_display<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    found: impl FnOnce(Display) + Send + 'static,
) {
    let _ = webview.with_webview(move |page| {
        overtone_underlay::Display::showing_async(&page, move |display| {
            found(Display {
                hz: display.hz,
                sharpness: display.sharpness,
            });
        });
    });
}

#[cfg(target_os = "windows")]
fn look_up_display<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    found: impl FnOnce(Display) + Send + 'static,
) {
    let found_one = overtone_underlay::window_of(&webview.window())
        .and_then(overtone_underlay::Display::showing);
    if let Some(display) = found_one {
        found(Display {
            hz: display.hz,
            sharpness: display.sharpness,
        });
    }
}

#[cfg(target_os = "linux")]
fn look_up_display<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    found: impl FnOnce(Display) + Send + 'static,
) {
    // GTK needs its own thread. Fails only while the app is shutting down.
    let _ = webview.with_webview(move |page| {
        if let Some(display) = overtone_underlay::Display::showing(&page) {
            found(Display {
                hz: display.hz,
                sharpness: display.sharpness,
            });
        }
    });
}

/// Nothing to look up elsewhere, so the defaults stand.
#[cfg(not(any(
    target_os = "macos",
    target_os = "android",
    target_os = "windows",
    target_os = "linux"
)))]
fn look_up_display<R: tauri::Runtime>(
    _webview: &tauri::Webview<R>,
    _found: impl FnOnce(Display) + Send + 'static,
) {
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

    /// Shows `visualizer` at `area` and waits until its first frame is up.
    /// Blocks, so call it off the main thread.
    pub fn show<R: tauri::Runtime>(
        &self,
        webview: &tauri::Webview<R>,
        player: &std::sync::Arc<overtone_audio::PlaybackEngine>,
        visualizer: &str,
        area: StageArea,
    ) -> Result<(), CommandError> {
        self.renderer(webview, player)?.show(visualizer, area)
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
        let mut slot = self.lock()?;
        match slot.as_ref() {
            Some(running) if !running.stopped() => Ok(running.clone()),
            _ => {
                let started = renderer::Renderer::start(webview, player)?;
                *slot = Some(started.clone());
                Ok(started)
            }
        }
    }

    pub fn set_area(&self, area: StageArea) -> Result<(), CommandError> {
        self.with(|renderer| renderer.set_area(area))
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
        self.renderer
            .lock()
            .map_err(|_| CommandError::internal("visualizer lock poisoned"))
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
