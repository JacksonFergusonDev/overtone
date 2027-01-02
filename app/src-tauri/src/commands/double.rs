//! Quick Double Tauri commands: deck analysis/window caching, two-deck session
//! preparation off the main thread, and real-time mixer transport/EQ controls.

use std::path::PathBuf;
use std::sync::Arc;

use overtone_core::apple::AppleFeatureState;
use overtone_core::model::{
    DeckMove, DoubleLiveControls, DoublePlaybackState, DoublePrepareRequest, DoubleSessionSnapshot,
    ErrorCode, MusicMap, PlaybackState, TrackId,
};
use overtone_core::quick_double::{
    self, CachedDeckWindow, DeckInput, effective_deck_bpm, resolve_anchors,
};
use overtone_core::{beat_fusion, music_map};
use tauri::{AppHandle, Manager, Runtime, State};

use super::join_error;
use crate::error::CommandError;
use crate::media::NowPlayingTrack;
use crate::state::AppState;

/// The double's transport in the shape Now Playing takes.
fn now_playing_transport(double: &DoublePlaybackState) -> PlaybackState {
    PlaybackState {
        playing: double.active && double.playing,
        position_sec: double.position_sec,
        duration_sec: double.duration_sec,
        volume: 0.0,
        ended: double.ended,
        error: double.error.clone(),
    }
}

/// What Now Playing shows for a double: both titles, so media keys and
/// Control Center never claim a library track is loaded while the double is.
fn double_now_playing(state: &AppState, a: TrackId, b: TrackId) -> NowPlayingTrack {
    let title_of = |id: TrackId| {
        state
            .with_library(|library| {
                let track = library.track(id)?;
                Ok(track.tags.title.unwrap_or_else(|| {
                    PathBuf::from(&track.path)
                        .file_stem()
                        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
                }))
            })
            .unwrap_or_default()
    };
    NowPlayingTrack {
        id: a,
        title: format!("{} × {}", title_of(a), title_of(b)),
        artist: Some("Quick Double".into()),
        album: None,
        artwork: None,
    }
}

/// In-memory cache of recently analyzed Quick Double decks and Deck A's decoded
/// 48 kHz window so cycling candidate Track Bs skips re-analyzing and re-decoding Deck A.
#[derive(Debug, Default)]
pub struct DoubleCache {
    pub input_a: Option<DeckInput>,
    pub input_b: Option<DeckInput>,
    pub window_a: Option<CachedDeckWindow>,
}

fn resolve_deck_input(state: &AppState, track_id: TrackId) -> Result<DeckInput, CommandError> {
    resolve_deck_input_with(state, track_id, |state, track_id| {
        super::apple::music_map_for(state, track_id, &|_| {})
    })
}

fn resolve_deck_input_with(
    state: &AppState,
    track_id: TrackId,
    ensure_apple_map: impl FnOnce(&AppState, TrackId) -> Result<Option<MusicMap>, CommandError>,
) -> Result<DeckInput, CommandError> {
    if super::apple::features(state, false)
        .music_understanding
        .state
        == AppleFeatureState::Ready
    {
        ensure_apple_map(state, track_id)?;
    } else {
        super::companion::fetch_desktop_music_map(state, track_id);
    }
    let (path, audio_hash, duration_sec, key_bpm, stored_map, integrated_lufs) = state
        .with_library(|library| {
            let track = library.track(track_id)?;
            #[allow(clippy::cast_precision_loss)]
            let duration_sec = track
                .properties
                .duration_ms
                .map_or(0.0_f32, |ms| ms as f32 / 1000.0);
            let stored_map = music_map::load(library, track_id, track.audio_hash.as_deref())?;
            #[allow(clippy::cast_possible_truncation)]
            let integrated_lufs = library
                .loudness(track_id)?
                .and_then(|rep| rep.integrated_lufs)
                .map(|lufs| lufs as f32);
            Ok((
                PathBuf::from(track.path),
                track.audio_hash,
                duration_sec,
                track.key_bpm,
                stored_map,
                integrated_lufs,
            ))
        })?;

    let path = super::companion::resolve_playable_path(
        state.library_path(),
        state.companion_cache_dir(),
        track_id,
        path,
    )?;

    // Reuse cached deck input if the same track and file path were already analyzed in this session,
    // unless its MusicMap changed since (a new analysis, or a paired desktop's map replacing the
    // phone's), which needs beat_fusion + anchor re-resolution.
    if let Ok(cache) = state.double_cache().lock() {
        for existing in [&cache.input_a, &cache.input_b].into_iter().flatten() {
            if existing.track_id == track_id
                && existing.path == path
                && existing.music_map == stored_map
            {
                let mut reused = existing.clone();
                let prev_bpm = effective_deck_bpm(&reused.key_bpm, &reused.structure);
                reused.key_bpm = key_bpm;
                reused.integrated_lufs = integrated_lufs;
                let next_bpm = effective_deck_bpm(&reused.key_bpm, &reused.structure);
                if (next_bpm - prev_bpm).abs() > 1e-3 {
                    reused.anchors = resolve_anchors(&path, &reused.structure, next_bpm);
                }
                return Ok(reused);
            }
        }
    }

    let dirs = state.beat_dirs();
    let resolved = beat_fusion::load_or_analyze_beats(
        &dirs,
        &path,
        audio_hash.as_deref(),
        stored_map.as_ref(),
    )
    .map_err(CommandError::internal)?;
    let beats_estimated = resolved.estimated;
    let fusion = resolved.fusion;
    if fusion.compared()
        && let Err(err) =
            state.with_library(|library| beat_fusion::save(library, track_id, &fusion))
    {
        log::warn!(
            "couldn't save beat grid review for track {}: {}",
            track_id.0,
            err.message
        );
    }

    let structure = fusion.structure;
    let effective_duration = if duration_sec > 0.0 {
        duration_sec
    } else {
        structure.duration_sec
    };
    let bpm = effective_deck_bpm(&key_bpm, &structure);
    let anchors = resolve_anchors(&path, &structure, bpm);

    Ok(DeckInput {
        track_id,
        path,
        duration_sec: effective_duration,
        key_bpm,
        structure,
        music_map: stored_map,
        beats_estimated,
        integrated_lufs,
        anchors,
    })
}

#[cfg(test)]
pub fn prepare_sync(
    state: &AppState,
    request: &DoublePrepareRequest,
) -> Result<DoubleSessionSnapshot, CommandError> {
    prepare_sync_with_gen(state, request, None)
}

fn prepare_sync_with_gen(
    state: &AppState,
    request: &DoublePrepareRequest,
    expected_gen: Option<u64>,
) -> Result<DoubleSessionSnapshot, CommandError> {
    if request.track_a == request.track_b {
        return Err(CommandError {
            code: ErrorCode::InvalidPair,
            message: "Choose two different tracks for Deck A and Deck B.".into(),
        });
    }

    let check_gen = || -> Result<(), CommandError> {
        if let Some(expected) = expected_gen
            && state.double_prepare_gen() != expected
        {
            return Err(CommandError {
                code: ErrorCode::Superseded,
                message: "Superseded by a newer playback request.".into(),
            });
        }
        Ok(())
    };

    let input_a = resolve_deck_input(state, request.track_a)?;
    check_gen()?;
    let input_b = resolve_deck_input(state, request.track_b)?;
    check_gen()?;

    let cached_win = state
        .double_cache()
        .lock()
        .ok()
        .and_then(|c| c.window_a.clone());

    let (plan, session, next_win_a) =
        quick_double::build_double_session(&input_a, &input_b, request, cached_win.as_ref())?;

    check_gen()?;

    if let Ok(mut cache) = state.double_cache().lock() {
        cache.input_a = Some(input_a);
        cache.input_b = Some(input_b);
        cache.window_a = Some(next_win_a);
    }

    // Start 8 bars before the drop (where Deck B's buildup blend enters), while keeping all
    // `pre_roll_bars` (default 16) decoded on the timeline for scrubbing back.
    let entry_pre_bars = plan.pre_roll_bars.min(8);
    #[allow(clippy::cast_precision_loss)]
    let start_sec = f64::from(
        (plan.drop_timeline_sec - entry_pre_bars as f32 * plan.bar_duration_sec).max(0.0),
    );
    let mut playback = state
        .player()
        .load_double(session, start_sec, request.autoplay);
    if playback.active {
        state.media().set_track(
            double_now_playing(state, request.track_a, request.track_b),
            &now_playing_transport(&playback),
        );
    } else {
        // A playing library track kept the engine, so Now Playing stays on
        // it. Report where the double will start.
        playback.position_sec = start_sec;
        playback.duration_sec = f64::from(plan.timeline_duration_sec);
        playback.drop_sec = f64::from(plan.drop_timeline_sec);
    }

    Ok(DoubleSessionSnapshot {
        plan,
        state: playback,
    })
}

/// Decodes, time-stretches, aligns, and loads a Quick Double pair into `PlaybackEngine`.
#[tauri::command]
pub async fn double_prepare<R: Runtime>(
    app: AppHandle<R>,
    request: DoublePrepareRequest,
) -> Result<DoubleSessionSnapshot, CommandError> {
    let prepare_gen = app.state::<AppState>().next_double_prepare_gen();
    tauri::async_runtime::spawn_blocking(move || {
        prepare_sync_with_gen(&app.state::<AppState>(), &request, Some(prepare_gen))
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Updates live Quick Double mixer parameters (`transition`, `bass_owner`, `solo`,
/// `nudge_ms`, `bar_offset_b`) in real time with zero re-decode or re-stretch.
#[tauri::command]
pub async fn double_set_controls(
    state: State<'_, AppState>,
    controls: DoubleLiveControls,
) -> Result<DoublePlaybackState, CommandError> {
    let player = Arc::clone(state.player());
    tauri::async_runtime::spawn_blocking(move || player.set_double_controls(controls))
        .await
        .map_err(|err| join_error(&err))
}

/// The moves `controls` make on a loaded pair's timeline, for the deck view's
/// captions. The page asks again when the pair or the controls change.
#[tauri::command]
pub async fn deck_moves(
    controls: DoubleLiveControls,
    pre_roll_bars: u32,
    post_drop_bars: u32,
) -> Result<Vec<DeckMove>, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        overtone_audio::double::deck_moves(controls, pre_roll_bars, post_drop_bars)
    })
    .await
    .map_err(|err| join_error(&err))
}

#[tauri::command]
pub async fn double_play(state: State<'_, AppState>) -> Result<DoublePlaybackState, CommandError> {
    let player = Arc::clone(state.player());
    let playback = tauri::async_runtime::spawn_blocking(move || player.double_play())
        .await
        .map_err(|err| join_error(&err))?;
    if playback.active {
        state
            .media()
            .set_transport(&now_playing_transport(&playback));
    }
    Ok(playback)
}

#[tauri::command]
pub async fn double_pause(state: State<'_, AppState>) -> Result<DoublePlaybackState, CommandError> {
    let player = Arc::clone(state.player());
    let playback = tauri::async_runtime::spawn_blocking(move || player.double_pause())
        .await
        .map_err(|err| join_error(&err))?;
    if playback.active {
        state
            .media()
            .set_transport(&now_playing_transport(&playback));
    }
    Ok(playback)
}

#[tauri::command]
pub async fn double_seek(
    state: State<'_, AppState>,
    seconds: f64,
) -> Result<DoublePlaybackState, CommandError> {
    let player = Arc::clone(state.player());
    let playback = tauri::async_runtime::spawn_blocking(move || player.double_seek(seconds))
        .await
        .map_err(|err| join_error(&err))?;
    if playback.active {
        state
            .media()
            .set_transport(&now_playing_transport(&playback));
    }
    Ok(playback)
}

#[tauri::command]
pub async fn double_stop(state: State<'_, AppState>) -> Result<DoublePlaybackState, CommandError> {
    state.next_double_prepare_gen();
    let player = Arc::clone(state.player());
    tauri::async_runtime::spawn_blocking(move || player.double_stop())
        .await
        .map_err(|err| join_error(&err))
}

#[tauri::command]
pub fn double_state(state: State<'_, AppState>) -> DoublePlaybackState {
    let playback = state.player().double_state();
    // The webview polls this while the double plays; it republishes only
    // when the window ends.
    if playback.active {
        state
            .media()
            .sync_transport(&now_playing_transport(&playback));
    }
    playback
}

#[cfg(test)]
mod tests {
    use overtone_core::apple::{AppleFeature, AppleFeatures};
    use overtone_core::library::ScannedTrack;
    use overtone_core::model::{DeckSide, DoubleStretchMode, DoubleTransitionConfig};
    use overtone_testkit::{Fixture, Signal, write_fixture};
    use tempfile::TempDir;

    use super::*;
    use crate::state::tests::state_in;

    #[test]
    fn now_playing_follows_the_double_only_while_it_holds_the_engine() {
        let double = DoublePlaybackState {
            active: true,
            playing: true,
            position_sec: 12.5,
            duration_sec: 66.0,
            drop_sec: 22.0,
            ended: false,
            transition: DoubleTransitionConfig::default(),
            bass_owner: DeckSide::A,
            solo: None,
            nudge_ms: 0.0,
            bar_offset_b: 0,
            without: None,
            error: None,
        };
        let transport = now_playing_transport(&double);
        assert!(transport.playing);
        assert!((transport.position_sec - 12.5).abs() < f64::EPSILON);
        assert!((transport.duration_sec - 66.0).abs() < f64::EPSILON);

        let gone = DoublePlaybackState {
            active: false,
            ..double
        };
        assert!(!now_playing_transport(&gone).playing);
    }

    #[test]
    fn prepare_sync_rejects_identical_tracks_and_loads_valid_pair() {
        let dir = TempDir::new().expect("tempdir");
        let state = state_in(&dir);
        state.set_apple_features(AppleFeatures::unsupported());
        let wav_a = dir.path().join("a.wav");
        let wav_b = dir.path().join("b.wav");
        write_fixture(&wav_a, &Signal::cd(12_000.0), Fixture::Wav { bits: 16 }).expect("wav a");
        write_fixture(&wav_b, &Signal::cd(10_000.0), Fixture::Wav { bits: 16 }).expect("wav b");

        let (id_a, id_b) = state
            .with_library(|library| {
                let (a, _) = library.upsert_scanned(&ScannedTrack {
                    path: wav_a.display().to_string(),
                    audio_hash: Some("hash-a".into()),
                    ..ScannedTrack::default()
                })?;
                let (b, _) = library.upsert_scanned(&ScannedTrack {
                    path: wav_b.display().to_string(),
                    audio_hash: Some("hash-b".into()),
                    ..ScannedTrack::default()
                })?;
                Ok((a, b))
            })
            .expect("seed");

        let same_err = prepare_sync(
            &state,
            &DoublePrepareRequest {
                track_a: id_a,
                track_b: id_a,
                anchor_a_id: None,
                anchor_b_id: None,
                pre_roll_bars: 4,
                post_drop_bars: 8,
                transition: DoubleTransitionConfig::default(),
                bass_owner: DeckSide::A,
                stretch_mode: DoubleStretchMode::MasterTempo,
                bar_offset_b: 0,
                nudge_ms: None,
                autoplay: false,
            },
        )
        .expect_err("same track must fail");
        assert_eq!(same_err.code, ErrorCode::InvalidPair);

        let snap = prepare_sync(
            &state,
            &DoublePrepareRequest {
                track_a: id_a,
                track_b: id_b,
                anchor_a_id: None,
                anchor_b_id: None,
                pre_roll_bars: 4,
                post_drop_bars: 8,
                transition: DoubleTransitionConfig::default(),
                bass_owner: DeckSide::A,
                stretch_mode: DoubleStretchMode::MasterTempo,
                bar_offset_b: 0,
                nudge_ms: None,
                autoplay: false,
            },
        )
        .expect("prepare pair");
        assert_eq!(snap.plan.deck_a.track_id, id_a);
        assert_eq!(snap.plan.deck_b.track_id, id_b);
        assert!(snap.state.active);
    }

    #[test]
    fn a_cached_deck_is_rebuilt_when_its_map_changes() {
        let dir = TempDir::new().expect("tempdir");
        let state = state_in(&dir);
        state.set_apple_features(AppleFeatures::unsupported());
        let wav = dir.path().join("a.wav");
        write_fixture(&wav, &Signal::cd(12_000.0), Fixture::Wav { bits: 16 }).expect("wav");
        let id = state
            .with_library(|library| {
                let (id, _) = library.upsert_scanned(&ScannedTrack {
                    path: wav.display().to_string(),
                    audio_hash: Some("hash-a".into()),
                    ..ScannedTrack::default()
                })?;
                Ok(id)
            })
            .expect("seed");
        let save = |bpm: f32| {
            let map = overtone_core::model::MusicMap {
                duration_sec: 12.0,
                bpm: Some(bpm),
                beats: (0..24).map(|i| i as f32 * 0.5).collect(),
                bars: (0..6).map(|i| i as f32 * 2.0).collect(),
                sections: Vec::new(),
                segment_starts: Vec::new(),
                phrase_starts: Vec::new(),
                curve_start_sec: 0.0,
                curve_interval_sec: 0.05,
                instruments: Vec::new(),
                loudness: Vec::new(),
                integrated_lufs: None,
            };
            state
                .with_library(|library| {
                    music_map::save_with_version(
                        library,
                        id,
                        music_map::MAP_VERSION,
                        Some((&map, "27A1")),
                        Some("hash-a"),
                    )
                })
                .expect("save map");
        };
        let cache = |input: DeckInput| {
            state.double_cache().lock().expect("cache").input_a = Some(input);
        };

        save(120.0);
        cache(resolve_deck_input(&state, id).expect("first"));
        // A paired desktop's newer map replaces the one the deck was built from.
        save(124.0);
        let rebuilt = resolve_deck_input(&state, id).expect("rebuilt");
        // The deck's beats come from the map, not the estimator, even
        // where Beat This! can't run.
        assert!(!rebuilt.beats_estimated);
        assert_eq!(rebuilt.music_map.and_then(|m| m.bpm), Some(124.0));
    }

    #[test]
    fn quick_double_reanalyzes_track_without_music_understanding_when_ready() {
        let dir = TempDir::new().expect("tempdir");
        let state = state_in(&dir);
        state.set_apple_features(AppleFeatures {
            music_understanding: AppleFeature {
                state: AppleFeatureState::Ready,
                message: None,
            },
            ..AppleFeatures::unsupported()
        });
        let wav = dir.path().join("a.wav");
        write_fixture(&wav, &Signal::cd(12_000.0), Fixture::Wav { bits: 16 }).expect("wav");
        let id = state
            .with_library(|library| {
                let (id, _) = library.upsert_scanned(&ScannedTrack {
                    path: wav.display().to_string(),
                    audio_hash: Some("hash-a".into()),
                    ..ScannedTrack::default()
                })?;
                // Previously only had a local (non-Music Understanding) map.
                let local_map = MusicMap {
                    duration_sec: 12.0,
                    bpm: Some(87.0),
                    beats: (0..24).map(|i| i as f32 * 0.5).collect(),
                    bars: (0..6).map(|i| i as f32 * 2.0).collect(),
                    sections: Vec::new(),
                    segment_starts: Vec::new(),
                    phrase_starts: Vec::new(),
                    curve_start_sec: 0.0,
                    curve_interval_sec: 0.1,
                    instruments: Vec::new(),
                    loudness: Vec::new(),
                    integrated_lufs: None,
                };
                music_map::save_with_version(
                    library,
                    id,
                    music_map::LOCAL_MAP_VERSION,
                    Some((&local_map, "local")),
                    Some("hash-a"),
                )?;
                Ok(id)
            })
            .expect("seed");

        let deck = resolve_deck_input_with(&state, id, |state, track_id| {
            super::super::apple::music_map_for_with(state, track_id, &|_| {}, |_, _| {
                Ok(Some((
                    MusicMap {
                        duration_sec: 12.0,
                        bpm: Some(174.0),
                        beats: (0..24).map(|i| i as f32 * 0.5).collect(),
                        bars: (0..6).map(|i| i as f32 * 2.0).collect(),
                        sections: Vec::new(),
                        segment_starts: Vec::new(),
                        phrase_starts: Vec::new(),
                        curve_start_sec: 0.0,
                        curve_interval_sec: 0.1,
                        instruments: Vec::new(),
                        loudness: Vec::new(),
                        integrated_lufs: None,
                    },
                    "27A1".into(),
                )))
            })
        })
        .expect("resolve deck");

        assert_eq!(deck.music_map.as_ref().and_then(|m| m.bpm), Some(174.0));
        assert!(!deck.beats_estimated);
        assert_eq!(state.take_changed_music_maps(), vec![id]);
        let stored = state
            .with_library(|library| Ok(library.music_map(id)?))
            .expect("stored")
            .expect("row");
        assert_eq!(stored.algorithm, music_map::ALGORITHM);
    }
}
