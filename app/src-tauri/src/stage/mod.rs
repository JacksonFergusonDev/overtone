//! Visualizers drawn natively, in a view behind the web page.
//!
//! The page picks the visualizer and tells this module where it goes; a
//! thread of its own draws it at the display's pace. Only macOS has the
//! native view so far. Elsewhere [`Stage::visualizers`] is empty and the page
//! keeps drawing with WebGL.

#[cfg(target_os = "macos")]
mod renderer;

use overtone_core::model::BeatStructure;

use crate::error::CommandError;
use crate::ipc::StageArea;

/// The one native stage of the main window.
#[derive(Default)]
pub struct Stage {
    #[cfg(target_os = "macos")]
    renderer: std::sync::Mutex<Option<renderer::Renderer>>,
}

#[cfg(target_os = "macos")]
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

#[cfg(not(target_os = "macos"))]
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
            "this system has no native visualizers yet",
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
}
