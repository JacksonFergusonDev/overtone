//! Native Rust audio playback, real-time visualizer frame, and Beat This!
//! structural analysis commands.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use overtone_audio::analysis::beats::{analyze_beat_structure, estimate_bpm, is_model_result};
use overtone_audio::playback::output_devices;
use overtone_audio::tags::read_cover_art;
use overtone_core::beat_fusion;
use overtone_core::model::{BeatStructure, OutputDevice, OutputDevices, PlaybackState, TrackId};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Manager, Runtime, State};

use super::join_error;
use crate::error::CommandError;
use crate::ipc::MediaCommand;
use crate::media::{NowPlayingTrack, cache_artwork};
use crate::state::AppState;

/// Loads a library track into the native Rust audio engine and optionally starts playback.
#[tauri::command]
pub async fn player_load(
    state: State<'_, AppState>,
    track_id: TrackId,
    autoplay: bool,
) -> Result<PlaybackState, CommandError> {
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
    let player = Arc::clone(state.player());
    let artwork_dir = state.now_playing_dir().to_path_buf();
    let (playback, artwork) = tauri::async_runtime::spawn_blocking(move || {
        let playback = player.load(path.clone(), autoplay, duration_sec);
        // Only the tags are read, after playback has started.
        let artwork =
            read_cover_art(&path).and_then(|bytes| cache_artwork(&artwork_dir, track_id, &bytes));
        (playback, artwork)
    })
    .await
    .map_err(|err| join_error(&err))?;
    now_playing.artwork = artwork;
    state.media().set_track(now_playing, &playback);
    Ok(playback)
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

/// Returns the latest binary NEON-FFT visualizer frame (`1104` bytes of little-endian `f32`s)
/// straight as an `ArrayBuffer` over `ipc://localhost` with zero JSON overhead.
#[tauri::command]
pub fn visualizer_frame(state: State<'_, AppState>) -> Response {
    Response::new(state.player().visualizer_frame())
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

    let model_dir = state.model_dir().to_path_buf();
    let beats_dir = state.beats_dir().to_path_buf();
    let cache_key = audio_hash.unwrap_or_else(|| format!("track_{}", track_id.0));
    let cache_path = beats_dir.join(format!("{cache_key}.json"));

    let beats =
        tauri::async_runtime::spawn_blocking(move || -> Result<BeatStructure, CommandError> {
            // A DSP placeholder grid (models unavailable, e.g. offline) is never
            // reused or cached, so the track gets real beats once they load.
            if let Ok(raw) = fs::read_to_string(&cache_path)
                && let Ok(mut cached) = serde_json::from_str::<BeatStructure>(&raw)
                && is_model_result(&cached)
            {
                // Older caches hold a tempo from the median beat interval, which
                // Beat This!'s 20 ms grid skews; the beats themselves are fine.
                cached.bpm = estimate_bpm(&cached.beats);
                return Ok(cached);
            }

            let result = analyze_beat_structure(&path, &model_dir)
                .map_err(|err| CommandError::internal(err.to_string()))?;

            if is_model_result(&result)
                && fs::create_dir_all(&beats_dir).is_ok()
                && let Ok(json) = serde_json::to_string(&result)
            {
                let tmp = cache_path.with_extension("json.part");
                if fs::write(&tmp, json).is_ok() {
                    let _ = fs::rename(&tmp, &cache_path);
                }
            }
            Ok(result)
        })
        .await
        .map_err(|err| join_error(&err))??;

    let is_model_result_flag = is_model_result(&beats);
    let map = tauri::async_runtime::spawn_blocking(move || {
        super::apple::music_map_for(&app.state::<AppState>(), track_id)
    })
    .await
    .map_err(|err| join_error(&err))??;
    // The cache holds Beat This! alone, so the fused grid is rebuilt from the
    // two each time and a cached grid never mixes the sources.
    let fusion = beat_fusion::combine(beats, is_model_result_flag, map.as_ref());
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
