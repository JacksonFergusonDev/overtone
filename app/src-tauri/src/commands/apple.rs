//! Which Apple on-device features this Mac can use (`overtone-apple`).
//!
//! The probe can take a few seconds the first time after an OS or app
//! update, so it runs off the main thread, and its answer is kept for the
//! rest of the session. The webview hides every Apple feature until it
//! answers, and only shows ones that are `ready`.

use overtone_core::apple::{self, AppleFeatures};
use tauri::State;

use crate::state::AppState;

#[tauri::command(async)]
pub fn apple_features(state: State<'_, AppState>, refresh: Option<bool>) -> AppleFeatures {
    features(&state, refresh.unwrap_or(false))
}

/// The cached answer, or a new probe when there is none or `refresh` is
/// set. `refresh` also discards the on-disk cache, for Settings' "Check
/// again" after the DJ fixes something.
pub(crate) fn features(state: &AppState, refresh: bool) -> AppleFeatures {
    if !refresh && let Some(known) = state.apple_features() {
        return known;
    }
    if refresh {
        let _ = std::fs::remove_file(state.apple_cache_file());
    }
    let caps = apple::capabilities(Some(state.apple_cache_file()));
    let features = AppleFeatures::from(&caps);
    log::info!(
        "Apple features: Music Understanding {:?}, Foundation Models {:?} ({})",
        features.music_understanding.state,
        features.foundation_models.state,
        caps.helper.as_deref().unwrap_or("no helper"),
    );
    state.set_apple_features(features.clone());
    features
}
