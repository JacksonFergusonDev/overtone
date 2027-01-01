//! Beat This! results, cached on disk by audio hash so the Visualizer and the
//! library pass analyze each track once. The cache holds Beat This! alone;
//! the fused grid is rebuilt from it and the track map each time.

use std::fs;
use std::path::{Path, PathBuf};

use overtone_audio::analysis::beats::{
    analyze_beat_structure_with_search_dirs, estimate_bpm, is_model_result,
};
use overtone_audio::tags::read_metadata;
use overtone_model::BeatStructure;

/// Where downloaded beat models, pre-bundled app models, and cached results live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeatDirs {
    pub models: PathBuf,
    pub cache: PathBuf,
    /// Additional read-only directories to check for pre-bundled models before
    /// falling back to `models` or downloading.
    pub search_dirs: Vec<PathBuf>,
}

impl BeatDirs {
    /// The folders under `cache_root`, the app's cache folder.
    pub fn in_cache(cache_root: &Path) -> Self {
        Self {
            models: cache_root.join("models"),
            cache: cache_root.join("beats"),
            search_dirs: Self::bundled_model_dirs(),
        }
    }

    /// The folders the desktop app uses, shared with the CLI.
    pub fn app_default() -> Option<Self> {
        overtone_fs::paths::app_cache_dir().map(|root| Self::in_cache(&root))
    }

    /// Candidate directories where a packaged or dev Tauri build ships
    /// pre-bundled models beside the current executable.
    pub fn bundled_model_dirs() -> Vec<PathBuf> {
        let Ok(exe) = std::env::current_exe() else {
            return Vec::new();
        };
        model_dirs_beside(&exe)
    }
}

/// Where a build of the app keeps its bundled models, relative to its executable.
fn model_dirs_beside(exe: &Path) -> Vec<PathBuf> {
    let Some(dir) = exe.parent() else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    // A packaged app: `Contents/Resources/models` on macOS, and
    // `usr/lib/Overtone/models` in a Linux package or AppImage.
    if let Some(root) = dir.parent() {
        let resources = if cfg!(target_os = "macos") {
            "Resources/models"
        } else {
            "lib/Overtone/models"
        };
        dirs.push(root.join(resources));
    }
    // An unpackaged build (`just dev-optimized`): tauri-build copies the
    // resources beside the binary in `target/release`.
    dirs.push(dir.join("models"));
    dirs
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
        && !covers_half_the_track(&cached, path)
    {
        // Older caches hold a tempo from the median beat interval, which
        // Beat This!'s 20 ms grid skews; the beats themselves are fine.
        cached.bpm = estimate_bpm(&cached.beats);
        return Ok(cached);
    }

    let result = analyze_beat_structure_with_search_dirs(path, &dirs.models, &dirs.search_dirs)
        .map_err(|err| err.to_string())?;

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

/// Whether `cached` came from the half-rate core of an HE-AAC file, which
/// older versions decoded as if it were the whole signal: half the length,
/// with every beat at half its time.
fn covers_half_the_track(cached: &BeatStructure, path: &Path) -> bool {
    let may_be_aac = path.extension().is_some_and(|extension| {
        ["m4a", "mp4", "m4b", "aac"]
            .iter()
            .any(|aac| extension.eq_ignore_ascii_case(aac))
    });
    if !may_be_aac {
        return false;
    }
    let Some(duration_ms) = read_metadata(path)
        .ok()
        .and_then(|metadata| metadata.properties.duration_ms)
        .filter(|&ms| ms > 0)
    else {
        return false;
    };
    let ratio = f64::from(cached.duration_sec) * 1000.0 / duration_ms as f64;
    (0.4..0.6).contains(&ratio)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn structure(duration_sec: f32) -> BeatStructure {
        BeatStructure {
            bpm: 128.0,
            beats: Vec::new(),
            downbeats: Vec::new(),
            phrase_boundaries: Vec::new(),
            sections: Vec::new(),
            duration_sec,
            model_used: String::new(),
            grid_review: None,
        }
    }

    #[test]
    fn only_half_length_aac_results_are_stale() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"));
        let he_aac = fixtures.join("../ffmpeg/tests/fixtures/he-aac.m4a");
        assert!(covers_half_the_track(&structure(0.26), &he_aac));
        assert!(!covers_half_the_track(&structure(0.52), &he_aac));

        let mp3 = fixtures.join("../audio/tests/fixtures/noise-128k.mp3");
        assert!(!covers_half_the_track(&structure(1.3), &mp3));
    }

    #[test]
    fn bundled_model_dirs_match_packaged_and_dev_layouts() {
        let (exe, expected) = if cfg!(target_os = "macos") {
            (
                "/Applications/Overtone.app/Contents/MacOS/Overtone",
                "/Applications/Overtone.app/Contents/Resources/models",
            )
        } else {
            ("/usr/bin/Overtone", "/usr/lib/Overtone/models")
        };
        assert_eq!(
            model_dirs_beside(Path::new(exe)).first(),
            Some(&PathBuf::from(expected))
        );
        assert!(
            model_dirs_beside(Path::new("/repo/target/release/Overtone"))
                .contains(&PathBuf::from("/repo/target/release/models"))
        );
    }
}
