//! Native Rust audio playback, real-time visualizer frame, and Beat This!
//! structural analysis commands.

use std::path::PathBuf;
use std::sync::Arc;

use overtone_audio::playback::output_devices;
use overtone_audio::tags::read_cover_art;
use overtone_core::apple::AppleFeatureState;
use overtone_core::model::{BeatStructure, OutputDevice, OutputDevices, PlaybackState, TrackId};
use overtone_core::{beat_fusion, music_map};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, Runtime, State};

use super::join_error;
use crate::error::CommandError;
use crate::ipc::MediaCommand;
use crate::media::{NowPlayingTrack, cache_artwork};
use crate::state::AppState;

/// The artwork belongs to this load, not to subsequent transport updates.
#[derive(serde::Serialize)]
pub struct LoadedTrack {
    #[serde(flatten)]
    pub(super) playback: PlaybackState,
    pub(super) artwork: Option<PathBuf>,
}

/// Loads a library track into the native Rust audio engine and optionally starts playback.
#[tauri::command]
pub async fn player_load(
    state: State<'_, AppState>,
    track_id: TrackId,
    autoplay: bool,
) -> Result<LoadedTrack, CommandError> {
    let (path, duration_sec, mut now_playing) = state.with_library(|library| {
        let track = library.track(track_id)?;
        let duration = track
            .properties
            .duration_ms
            .map_or(0.0, |ms| (ms as f64) / 1000.0);
        let path = PathBuf::from(&track.path);
        let title = track.tags.title.clone().unwrap_or_else(|| {
            path.file_stem()
                .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
        });
        let now_playing = NowPlayingTrack {
            id: track_id,
            title,
            artist: track.tags.artist.clone(),
            album: track.tags.album.clone(),
            artwork: None,
        };
        Ok((path, duration, now_playing))
    })?;
    state.next_double_prepare_gen();
    let player = Arc::clone(state.player());
    let artwork_dir = state.now_playing_dir().to_path_buf();
    let library_path = state.library_path().to_path_buf();
    let companion_cache_dir = state.companion_cache_dir().to_path_buf();
    let (playback, artwork) = tauri::async_runtime::spawn_blocking(move || {
        let playable_path = super::companion::resolve_playable_path(
            &library_path,
            &companion_cache_dir,
            track_id,
            path,
        )?;
        let playback = player.load(playable_path.clone(), autoplay, duration_sec);
        // Only the tags are read, after playback has started.
        let artwork = read_cover_art(&playable_path)
            .and_then(|bytes| cache_artwork(&artwork_dir, track_id, &bytes));
        Ok::<_, CommandError>((playback, artwork))
    })
    .await
    .map_err(|err| join_error(&err))??;
    now_playing.artwork.clone_from(&artwork);
    state.media().set_track(now_playing, &playback);
    Ok(LoadedTrack { playback, artwork })
}

#[tauri::command]
pub async fn player_play(state: State<'_, AppState>) -> Result<PlaybackState, CommandError> {
    let player = Arc::clone(state.player());
    let playback = tauri::async_runtime::spawn_blocking(move || player.play())
        .await
        .map_err(|err| join_error(&err))?;
    state.media().set_transport(&playback);
    Ok(playback)
}

#[tauri::command]
pub async fn player_pause(state: State<'_, AppState>) -> Result<PlaybackState, CommandError> {
    let player = Arc::clone(state.player());
    let playback = tauri::async_runtime::spawn_blocking(move || player.pause())
        .await
        .map_err(|err| join_error(&err))?;
    state.media().set_transport(&playback);
    Ok(playback)
}

#[tauri::command]
pub async fn player_seek(
    state: State<'_, AppState>,
    seconds: f64,
) -> Result<PlaybackState, CommandError> {
    let player = Arc::clone(state.player());
    let playback = tauri::async_runtime::spawn_blocking(move || player.seek(seconds))
        .await
        .map_err(|err| join_error(&err))?;
    state.media().set_transport(&playback);
    Ok(playback)
}

#[tauri::command]
pub fn player_set_volume(state: State<'_, AppState>, volume: f32) -> PlaybackState {
    state.player().set_volume(volume);
    state.player().state()
}

/// Where the chosen output device is stored in the library's settings.
const OUTPUT_DEVICE_SETTING: &str = "player.output_device";

/// The connected output devices and the one playback is set to use.
#[tauri::command(async)]
pub fn audio_output_devices(state: State<'_, AppState>) -> Result<OutputDevices, CommandError> {
    let selected = state.with_library(|library| Ok(library.setting(OUTPUT_DEVICE_SETTING)?))?;
    let (devices, default_id) = output_devices();
    Ok(OutputDevices {
        devices,
        default_id,
        selected,
    })
}

/// Plays through `device` from now on, or the system default with `None`,
/// and remembers the choice.
#[tauri::command(async)]
pub fn set_audio_output_device(
    state: State<'_, AppState>,
    device: Option<OutputDevice>,
) -> Result<OutputDevices, CommandError> {
    state.with_library(|library| Ok(library.set_setting(OUTPUT_DEVICE_SETTING, &device)?))?;
    state
        .player()
        .set_output_device(device.map(|device| device.id));
    audio_output_devices(state)
}

/// Points the engine at the output device chosen in an earlier session.
pub fn restore_output_device(state: &AppState) {
    if let Ok(Some(device)) =
        state.with_library(|library| Ok(library.setting::<OutputDevice>(OUTPUT_DEVICE_SETTING)?))
    {
        state.player().set_output_device(Some(device.id));
    }
}

#[tauri::command]
pub fn player_state(state: State<'_, AppState>) -> PlaybackState {
    let playback = state.player().state();
    // The webview polls this while playing; it republishes only when the
    // track ends or fails.
    state.media().sync_transport(&playback);
    playback
}

/// Sends commands from media keys, Control Center, and AirPods to
/// `on_command` from now on.
#[tauri::command]
pub fn media_subscribe(state: State<'_, AppState>, on_command: Channel<MediaCommand>) {
    state.media().subscribe(on_command);
}

/// Keeps the display awake while the Visualizer plays.
#[tauri::command]
pub fn set_keep_display_awake(state: State<'_, AppState>, awake: bool) {
    state.media().keep_display_awake(awake);
}

/// Runs `Beat This!` beat/downbeat detection + hybrid DSP structural segmentation
/// on `track_id`, caching the result on disk so revisiting a track is instant.
///
/// When Music Understanding is ready, its labeled sections replace the DSP
/// segmentation. Its beat grid is fused with Beat This!'s when the two agree
/// and flagged for review when they don't (`beat_fusion`), and stands in when
/// the Beat This! models can't load.
#[tauri::command]
pub async fn analyze_track_beats<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    track_id: TrackId,
) -> Result<BeatStructure, CommandError> {
    let (path, audio_hash) = state.with_library(|library| {
        let track = library.track(track_id)?;
        Ok((PathBuf::from(track.path), track.audio_hash))
    })?;

    let dirs = state.beat_dirs();
    let library_path = state.library_path().to_path_buf();
    let companion_cache_dir = state.companion_cache_dir().to_path_buf();

    let apple_ready = super::apple::features(&state, false)
        .music_understanding
        .state
        == AppleFeatureState::Ready;
    if !apple_ready {
        // Don't block beat-grid loading on cross-platform stem analysis or
        // fuse Beat This! with its own grid; just apply labeled sections if
        // a map is already stored.
        let beat_hash = audio_hash.clone();
        let mut beats = tauri::async_runtime::spawn_blocking(move || {
            let path = super::companion::resolve_playable_path(
                &library_path,
                &companion_cache_dir,
                track_id,
                path,
            )?;
            beat_fusion::load_or_analyze_beats(&dirs, &path, beat_hash.as_deref(), None)
                .map(|resolved| resolved.fusion.structure)
                .map_err(CommandError::internal)
        })
        .await
        .map_err(|err| join_error(&err))??;
        let stored = state.with_library(|library| {
            music_map::load_any(library, track_id, audio_hash.as_deref())
        })?;
        if let Some(map) = stored {
            music_map::apply_structure(&mut beats, &map);
        }
        return Ok(beats);
    }

    let beat_hash = audio_hash.clone();
    let fusion = tauri::async_runtime::spawn_blocking(move || {
        let path = super::companion::resolve_playable_path(
            &library_path,
            &companion_cache_dir,
            track_id,
            path,
        )?;
        let state = app.state::<AppState>();
        let map = super::apple::music_map_for(&state, track_id, &|_| {})?;
        // Only fuse Beat This! with an Apple Music Understanding map. If Music
        // Understanding failed and `music_map_for` fell back to a local map,
        // avoid fusing Beat This! with its own grid and only apply its sections.
        let apple_map = state
            .with_library(|library| music_map::load(library, track_id, beat_hash.as_deref()))?;
        // The cache holds Beat This! alone, so the fused grid is rebuilt from the
        // two each time and a cached grid never mixes the sources.
        let resolved = beat_fusion::load_or_analyze_beats(
            &dirs,
            &path,
            beat_hash.as_deref(),
            apple_map.as_ref(),
        )
        .map_err(CommandError::internal)?;
        let mut fusion = resolved.fusion;
        if apple_map.is_none()
            && let Some(local_map) = map.as_ref()
        {
            music_map::apply_structure(&mut fusion.structure, local_map);
        }
        Ok::<_, CommandError>(fusion)
    })
    .await
    .map_err(|err| join_error(&err))??;
    if fusion.compared() {
        log::info!("beat grid for track {}: {}", track_id.0, fusion.reason());
        // The flag and fused BPM are conveniences for the library; failing
        // to save them doesn't stop the visualizer.
        if let Err(err) =
            state.with_library(|library| beat_fusion::save(library, track_id, &fusion))
        {
            log::warn!("couldn't save the beat grid review: {}", err.message);
        }
    }
    Ok(fusion.structure)
}
