//! Beat This! results, cached on disk by audio hash so the Visualizer and the
//! library pass analyze each track once. The cache holds Beat This! alone;
//! the fused grid is rebuilt from it and the track map each time.

use std::fs;
use std::path::{Path, PathBuf};

use overtone_audio::analysis::beats::{analyze_beat_structure, estimate_bpm, is_model_result};
use overtone_model::BeatStructure;

/// Where downloaded beat models and cached results live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeatDirs {
    pub models: PathBuf,
    pub cache: PathBuf,
}

impl BeatDirs {
    /// The folders under `cache_root`, the app's cache folder.
    pub fn in_cache(cache_root: &Path) -> Self {
        Self {
            models: cache_root.join("models"),
            cache: cache_root.join("beats"),
        }
    }

    /// The folders the desktop app uses, shared with the CLI.
    pub fn app_default() -> Option<Self> {
        overtone_fs::paths::app_cache_dir().map(|root| Self::in_cache(&root))
    }
}

/// The beats of the audio at `path`: cached when `audio_hash` was analyzed
/// before, otherwise analyzed now and cached.
///
/// A DSP placeholder grid (models unavailable, for example offline) is never
/// reused or cached, so the track gets real beats once they load; check it
/// with `is_model_result`.
pub fn beats(
    dirs: &BeatDirs,
    path: &Path,
    audio_hash: Option<&str>,
) -> Result<BeatStructure, String> {
    let cache_path = audio_hash.map(|hash| dirs.cache.join(format!("{hash}.json")));
    if let Some(cache_path) = &cache_path
        && let Ok(raw) = fs::read_to_string(cache_path)
        && let Ok(mut cached) = serde_json::from_str::<BeatStructure>(&raw)
        && is_model_result(&cached)
    {
        // Older caches hold a tempo from the median beat interval, which
        // Beat This!'s 20 ms grid skews; the beats themselves are fine.
        cached.bpm = estimate_bpm(&cached.beats);
        return Ok(cached);
    }

    let result = analyze_beat_structure(path, &dirs.models).map_err(|err| err.to_string())?;

    if let Some(cache_path) = &cache_path
        && is_model_result(&result)
        && fs::create_dir_all(&dirs.cache).is_ok()
        && let Ok(json) = serde_json::to_string(&result)
    {
        let tmp = cache_path.with_extension("json.part");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, cache_path);
        }
    }
    Ok(result)
}
