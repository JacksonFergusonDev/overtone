use std::path::{Path, PathBuf};
use std::sync::Arc;

use overtone_audio::tags::{read_cover_art, read_metadata};
use overtone_core::dj_sets::{self, SetCatalog};
use overtone_core::library::Library;
use overtone_core::model::{SetAnalysis, TrackId};
use tauri::{AppHandle, Runtime, State, Url};
#[cfg(not(target_os = "linux"))]
use tauri_plugin_opener::OpenerExt;

use super::{join_error, player::LoadedTrack};
use crate::error::CommandError;
use crate::media::{NowPlayingTrack, cache_artwork};
use crate::state::AppState;

#[tauri::command]
pub async fn set_catalog(state: State<'_, AppState>) -> Result<SetCatalog, CommandError> {
    let database = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || Ok(dj_sets::catalog(&Library::open(&database)?)?))
        .await
        .map_err(|err| join_error(&err))?
}

#[tauri::command(async)]
pub fn set_add_folder(state: State<'_, AppState>, path: String) -> Result<(), CommandError> {
    state.with_library(|library| dj_sets::add_folder(library, Path::new(&path)))
}

#[tauri::command(async)]
pub fn set_remove_folder(state: State<'_, AppState>, path: String) -> Result<(), CommandError> {
    state.with_library(|library| dj_sets::remove_folder(library, &path))
}

#[tauri::command]
pub async fn set_analysis(
    state: State<'_, AppState>,
    path: String,
    prepare_only: Option<bool>,
) -> Result<Option<SetAnalysis>, CommandError> {
    let database = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let analysis = dj_sets::analysis(&Library::open(&database)?, &path)?;
        Ok((!prepare_only.unwrap_or(false)).then_some(analysis))
    })
    .await
    .map_err(|err| join_error(&err))?
}

#[tauri::command]
pub async fn set_waveform_preview(
    state: State<'_, AppState>,
    path: String,
) -> Result<Option<Vec<[f32; 2]>>, CommandError> {
    let database = state.library_path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        Ok(dj_sets::waveform_preview(
            &Library::open(&database)?,
            &path,
        )?)
    })
    .await
    .map_err(|err| join_error(&err))?
}

fn source(state: &AppState, path: &str) -> Result<PathBuf, CommandError> {
    state.with_library(|library| dj_sets::set_path(&library.set_folders()?, path))
}

/// Keep set covers separate from the transient now-playing track thumbnail.
pub(super) fn cover(cache: &Path, path: &Path) -> Option<PathBuf> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    dj_sets::revision_key(path).ok()?.hash(&mut hash);
    let dir = cache.join("sets").join(format!("{:016x}", hash.finish()));
    if let Ok(mut entries) = dir.read_dir()
        && let Some(entry) = entries.find_map(|entry| {
            entry
                .ok()
                .filter(|e| e.path().extension().is_some_and(|ext| ext != "part"))
        })
    {
        return Some(entry.path());
    }
    read_cover_art(path).and_then(|bytes| cache_artwork(&dir, TrackId(0), &bytes))
}

#[tauri::command(async)]
pub fn set_artwork(
    state: State<'_, AppState>,
    path: String,
) -> Result<Option<PathBuf>, CommandError> {
    let source = source(&state, &path)?;
    Ok(cover(state.now_playing_dir(), &source))
}

#[tauri::command]
pub async fn set_play(
    state: State<'_, AppState>,
    path: String,
    start_sec: f64,
) -> Result<LoadedTrack, CommandError> {
    let source = source(&state, &path)?;
    state.next_double_prepare_gen();
    let player = Arc::clone(state.player());
    let cache = state.now_playing_dir().to_path_buf();
    let (playback, track) = tauri::async_runtime::spawn_blocking(move || {
        let metadata = read_metadata(&source).unwrap_or_default();
        let duration = metadata
            .properties
            .duration_ms
            .map_or(0.0, |ms| ms as f64 / 1000.0);
        let target = if start_sec.is_finite()
            && start_sec > 0.0
            && (duration <= 0.0 || start_sec < duration)
        {
            start_sec
        } else {
            0.0
        };
        let playback = player.load_at(source.clone(), true, duration, target);
        let track = NowPlayingTrack {
            id: TrackId(0),
            title: metadata.tags.title.unwrap_or_else(|| {
                source
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            }),
            artist: metadata.tags.artist,
            album: metadata.tags.album,
            artwork: cover(&cache, &source),
        };
        (playback, track)
    })
    .await
    .map_err(|err| join_error(&err))?;
    let artwork = track.artwork.clone();
    state.media().set_track(track, &playback);
    Ok(LoadedTrack { playback, artwork })
}

fn web_url(url: &str) -> Option<Url> {
    Url::parse(url).ok().filter(|url| {
        matches!(url.scheme(), "https" | "http")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn native_search_url(url: &Url) -> Option<String> {
    if url.scheme() != "https" || url.port().is_some() || url.fragment().is_some() {
        return None;
    }
    match url.host_str()? {
        "open.spotify.com" if url.query().is_none() => {
            let term = url.path().strip_prefix("/search/")?;
            if term.is_empty() || term.contains('/') {
                return None;
            }
            // Launch Services decodes one layer before Spotify receives the URI.
            if cfg!(target_os = "macos") {
                return Some(format!("spotify:search:{}", term.replace('%', "%25")));
            }
            Some(format!("spotify:search:{term}"))
        }
        _ => None,
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct Credit {
    url: String,
}

#[tauri::command]
pub fn open_credit<R: Runtime>(
    app: AppHandle<R>,
    url: String,
    scope: tauri::ipc::CommandScope<Credit>,
) -> Result<(), CommandError> {
    if !scope.allows().iter().any(|entry| entry.url == url)
        || scope.denies().iter().any(|entry| entry.url == url)
    {
        return Err(CommandError::io("This credit address isn't allowed."));
    }
    set_open_link(app, url, Some(false))
}

#[tauri::command]
pub fn set_open_link<R: Runtime>(
    app: AppHandle<R>,
    url: String,
    prefer_app: Option<bool>,
) -> Result<(), CommandError> {
    let url = web_url(&url).ok_or_else(|| CommandError::io("Only web links can be opened."))?;
    #[cfg(target_os = "linux")]
    let launch = |target: &str, _mode: Option<&str>| {
        let _ = &app;
        open::that_detached(target)
    };
    #[cfg(not(target_os = "linux"))]
    let launch = |target: &str, mode: Option<&str>| app.opener().open_url(target, mode);
    if prefer_app.unwrap_or(false)
        && let Some(native) = native_search_url(&url)
        && launch(&native, None).is_ok()
    {
        return Ok(());
    }
    // Keep web searches in the browser even if Android has associated
    // the domain with a native app that would drop the search query.
    if cfg!(target_os = "android")
        && matches!(
            (url.host_str(), url.path()),
            (Some("music.apple.com"), "/search") | (Some("soundcloud.com"), "/search/sounds")
        )
        && launch(url.as_str(), Some("inAppBrowser")).is_ok()
    {
        return Ok(());
    }
    launch(url.as_str(), None)
        .map_err(|error| CommandError::io(format!("Couldn't open the link: {error}")))
}

#[cfg(test)]
mod tests {
    use super::{native_search_url, web_url};

    #[test]
    fn sets_links_accept_web_urls_only() {
        assert!(web_url("https://soundcloud.com/search?q=A%20track").is_some());
        assert!(web_url("http://example.com").is_some());
        assert!(web_url("https://user:secret@example.com").is_none());
        assert!(web_url("file:///etc/hosts").is_none());
        assert!(web_url("spotify:search:track").is_none());
        assert!(web_url("javascript:alert(0)").is_none());
    }

    #[test]
    fn rewrites_only_recognized_search_links() {
        let native = |url: &str| native_search_url(&web_url(url).unwrap());
        assert_eq!(
            native("https://open.spotify.com/search/Artist%20%26%20Track").as_deref(),
            Some(if cfg!(target_os = "macos") {
                "spotify:search:Artist%2520%2526%2520Track"
            } else {
                "spotify:search:Artist%20%26%20Track"
            })
        );
        let apple = "https://music.apple.com/search?term=Artist%20%26%20Track";
        assert!(native(apple).is_none());
        assert!(native("https://open.spotify.com/track/id").is_none());
        assert!(native("https://open.spotify.com/search/artist/song").is_none());
        assert!(native("https://example.com/search?term=artist").is_none());
    }
}
