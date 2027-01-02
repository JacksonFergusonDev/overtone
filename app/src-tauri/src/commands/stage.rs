//! Commands that place and steer the natively drawn visualizers.

use std::sync::Arc;

use overtone_audio::tags::read_cover_art;
use overtone_core::model::{BeatStructure, DeckLayout, MusicMap, MusicalKey, TrackId};
use overtone_visualizer::deck::DeckColors;
use overtone_visualizer::levels::LoudnessReference;
use tauri::{AppHandle, Manager, Runtime, State, Webview};

use super::join_error;
use crate::error::CommandError;
use crate::ipc::{DeckStageColors, StageArea};
use crate::stage::Owner;
use crate::state::AppState;

/// The visualizers this system can draw.
#[tauri::command]
pub fn native_visualizers(state: State<'_, AppState>) -> Vec<String> {
    let names = state.stage().visualizers();
    names.iter().map(ToString::to_string).collect()
}

/// Shows `visualizer` behind the page at `area`, returning once it is up.
/// `shuffled` says that Shuffle picked it, so the change waits for a downbeat.
/// `reduced_motion` says the person asked for less motion, so the light
/// stays in place during the change.
#[tauri::command]
pub async fn show_native_visualizer<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    visualizer: String,
    area: StageArea,
    shuffled: Option<bool>,
    reduced_motion: Option<bool>,
    claim: Option<u64>,
) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let player = Arc::clone(state.player());
        state.stage().show(
            &webview,
            &player,
            &visualizer,
            area,
            shuffled.unwrap_or(false),
            reduced_motion.unwrap_or(false),
            claim,
        )
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Turns HDR highlights in the native visualizers on or off.
#[tauri::command]
pub async fn set_native_hdr<R: Runtime>(
    app: AppHandle<R>,
    enabled: bool,
) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().stage().set_hdr(enabled))
        .await
        .map_err(|err| join_error(&err))?
}

/// Turns the artwork tint of the native visualizers on or off.
#[tauri::command]
pub async fn set_native_cover_tint<R: Runtime>(
    app: AppHandle<R>,
    enabled: bool,
) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let playing = app.state::<AppState>().stage().set_cover_tint(enabled)?;
        if let Some(track) = playing {
            look_up_cover(app, track);
        }
        Ok(())
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Builds `visualizer` ahead of time, so that showing it is instant.
#[tauri::command]
pub async fn prepare_native_visualizer<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    visualizer: String,
) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let player = Arc::clone(state.player());
        state.stage().prepare(&webview, &player, &visualizer)
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Follows the page when the visualizer's place in it changes.
#[tauri::command]
pub fn move_native_visualizer(
    state: State<'_, AppState>,
    area: StageArea,
    claim: Option<u64>,
) -> Result<(), CommandError> {
    state.stage().set_area(Owner::Visualizer, area, claim)
}

/// Takes the visualizer down. `claim` orders this against requests to show
/// either native picture (`stage::owner`).
#[tauri::command]
pub async fn hide_native_visualizer<R: Runtime>(
    app: AppHandle<R>,
    claim: Option<u64>,
) -> Result<(), CommandError> {
    hide(app, Owner::Visualizer, claim).await
}

async fn hide<R: Runtime>(
    app: AppHandle<R>,
    owner: Owner,
    claim: Option<u64>,
) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().stage().hide(owner, claim))
        .await
        .map_err(|err| join_error(&err))?
}

/// Where each control of the deck view goes in a picture of this size, for the
/// page to label. The page asks again only when the size changes. `captions`
/// keeps room for text about the controls.
#[tauri::command]
pub fn deck_layout(width: f32, height: f32, captions: Option<bool>) -> DeckLayout {
    overtone_visualizer::deck::layout(width, height, captions.unwrap_or(false))
}

/// Shows the deck view behind the page at `area`, returning once it is up.
#[tauri::command]
pub async fn show_deck<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    area: StageArea,
    colors: DeckStageColors,
    reduced_motion: bool,
    captions: bool,
    claim: Option<u64>,
) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let player = Arc::clone(state.player());
        let colors = DeckColors {
            background: colors.background,
            deck_a: colors.deck_a,
            deck_b: colors.deck_b,
        };
        state.stage().show_deck(
            &webview,
            &player,
            area,
            reduced_motion,
            captions,
            colors,
            claim,
        )
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// Follows the page when the deck view's place in it changes.
#[tauri::command]
pub fn move_deck(
    state: State<'_, AppState>,
    area: StageArea,
    claim: Option<u64>,
) -> Result<(), CommandError> {
    state.stage().set_area(Owner::Deck, area, claim)
}

/// Takes the deck view down.
#[tauri::command]
pub async fn hide_deck<R: Runtime>(
    app: AppHandle<R>,
    claim: Option<u64>,
) -> Result<(), CommandError> {
    hide(app, Owner::Deck, claim).await
}

/// Morphs to the visualizer's next look.
#[tauri::command]
pub fn next_native_look(state: State<'_, AppState>) -> Result<(), CommandError> {
    state.stage().next_look()
}

/// The playing track's beats and sections, or none while they're unknown.
#[tauri::command]
pub fn set_native_beats(
    state: State<'_, AppState>,
    beats: Option<BeatStructure>,
) -> Result<(), CommandError> {
    state.stage().set_beats(beats)
}

/// The playing track, so that the native visualizers can follow its stored
/// music map and start their loudness in its audited range, or none while no
/// track plays. Rust reads both itself, so the page never ships them over;
/// it says so again once an analysis finishes, with `reload` set. Without
/// `reload`, a track the renderer already has is left alone. Never starts an
/// analysis.
#[tauri::command]
pub async fn set_native_track<R: Runtime>(
    app: AppHandle<R>,
    track_id: Option<TrackId>,
    reload: bool,
) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let followed = follow_track(state.stage(), &state, track_id, reload);
        // A track that was left alone has its hue, or is being looked up.
        if let Some(track) = track_id.filter(|_| !matches!(followed, Ok(false))) {
            look_up_cover(app.clone(), track);
        }
        followed.map(drop)
    })
    .await
    .map_err(|err| join_error(&err))?
}

/// What `follow_track` tells the renderer.
pub(crate) trait TrackSink {
    fn holds(&self, track: TrackId) -> bool;
    fn begin(&self, track: Option<TrackId>) -> Result<(), CommandError>;
    fn finish(
        &self,
        track: Option<TrackId>,
        map: Option<MusicMap>,
        reference: Option<LoudnessReference>,
    ) -> Result<(), CommandError>;
}

impl TrackSink for crate::stage::Stage {
    fn holds(&self, track: TrackId) -> bool {
        self.holds_track(track)
    }

    fn begin(&self, track: Option<TrackId>) -> Result<(), CommandError> {
        self.begin_track(track)
    }

    fn finish(
        &self,
        track: Option<TrackId>,
        map: Option<MusicMap>,
        reference: Option<LoudnessReference>,
    ) -> Result<(), CommandError> {
        self.finish_track(track, map, reference)
    }
}

/// Names `track` to the renderer, which forgets any other track's map and
/// loudness at once, then loads and sends this one's. A load error sends
/// none, so the renderer never keeps an old track's data, and then returns
/// the error. Returns whether it loaded anything.
pub(crate) fn follow_track(
    sink: &impl TrackSink,
    state: &AppState,
    track: Option<TrackId>,
    reload: bool,
) -> Result<bool, CommandError> {
    if !reload && track.is_some_and(|track| sink.holds(track)) {
        return Ok(false);
    }
    sink.begin(track)?;
    let Some(id) = track else {
        return Ok(true);
    };
    match stored_track_data(state, id) {
        Ok((map, reference)) => sink.finish(track, map, reference).map(|()| true),
        Err(err) => {
            sink.finish(track, None, None)?;
            Err(err)
        }
    }
}

/// Finds the hue to tint the visualizers with while `track` plays. Nothing
/// waits for it, since reading the artwork from a slow or sleeping drive can
/// take seconds. Reads nothing while the tint is off or once another track
/// plays.
fn look_up_cover<R: Runtime>(app: AppHandle<R>, track: TrackId) {
    drop(tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let stage = state.stage();
        if !stage.wants_cover(track) {
            return;
        }
        let hue = track_hue(&state, track).unwrap_or_else(|err| {
            log::warn!("visualizer: no cover tint: {err:?}");
            None
        });
        if let Err(err) = stage.found_cover(track, hue) {
            log::warn!("visualizer: no cover tint: {err:?}");
        }
    }));
}

/// The hue that the track's artwork and key ask for.
fn track_hue(state: &AppState, track_id: TrackId) -> Result<Option<f32>, CommandError> {
    let (path, key) = state.with_library(|library| {
        let track = library.track(track_id)?;
        // A paired desktop's track has no path here, only the copy that was
        // downloaded to play it.
        let downloaded = library
            .companion_client()
            .companion_track_by_local_id(track_id)?
            .and_then(|track| track.cache_path);
        Ok((
            downloaded.unwrap_or_else(|| std::path::PathBuf::from(&track.path)),
            track.tags.key.clone(),
        ))
    })?;
    // Read outside the library's lock: the file may be on a slow drive.
    let art = read_cover_art(&path)
        .and_then(|bytes| image::load_from_memory(&bytes).ok())
        .and_then(|cover| {
            let small = cover.thumbnail(64, 64).to_rgb8();
            let pixels: Vec<[u8; 3]> = small.pixels().map(|pixel| pixel.0).collect();
            overtone_visualizer::tint::dominant_hue(&pixels)
        });
    let camelot = key
        .as_deref()
        .and_then(MusicalKey::parse)
        .map(MusicalKey::camelot_number);
    Ok(overtone_visualizer::tint::leaning(art, camelot))
}

/// The track's stored music map, from Music Understanding or Overtone's own
/// analysis, and its loudness audit. Never starts an analysis.
// LUFS and LU values are small, so `f32` holds them exactly enough.
#[allow(clippy::cast_possible_truncation)]
fn stored_track_data(
    state: &AppState,
    track_id: TrackId,
) -> Result<(Option<MusicMap>, Option<LoudnessReference>), CommandError> {
    state.with_library(|library| {
        let hash = library.track(track_id)?.audio_hash;
        let map = overtone_core::music_map::load_any(library, track_id, hash.as_deref())?;
        let reference = library.loudness(track_id)?.and_then(|report| {
            // The range is only a guess at how far the level swings, so a
            // track without one gets the typical 6 LU, as on the page.
            report.integrated_lufs.map(|integrated| LoudnessReference {
                integrated_lufs: integrated as f32,
                range_lu: report.loudness_range_lu.map_or(6.0, |range| range as f32),
            })
        });
        Ok((map, reference))
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use overtone_core::model::{Instrument, InstrumentLane, SectionKind, TrackSection};
    use tempfile::TempDir;

    use super::*;
    use crate::commands::library::tests::scanned_state;

    /// What a renderer was told, in order.
    #[derive(Debug, PartialEq)]
    enum Told {
        Begin(Option<TrackId>),
        Finish(Option<TrackId>, bool, Option<LoudnessReference>),
    }

    #[derive(Default)]
    struct Recorder {
        told: RefCell<Vec<Told>>,
        holding: Option<TrackId>,
    }

    impl TrackSink for Recorder {
        fn holds(&self, track: TrackId) -> bool {
            self.holding == Some(track)
        }

        fn begin(&self, track: Option<TrackId>) -> Result<(), CommandError> {
            self.told.borrow_mut().push(Told::Begin(track));
            Ok(())
        }

        fn finish(
            &self,
            track: Option<TrackId>,
            map: Option<MusicMap>,
            reference: Option<LoudnessReference>,
        ) -> Result<(), CommandError> {
            self.told
                .borrow_mut()
                .push(Told::Finish(track, map.is_some(), reference));
            Ok(())
        }
    }

    fn small_map() -> MusicMap {
        MusicMap {
            duration_sec: 10.0,
            bpm: Some(120.0),
            beats: vec![0.0, 0.5],
            bars: vec![0.0],
            sections: vec![TrackSection {
                start_sec: 0.0,
                end_sec: 10.0,
                kind: SectionKind::Drop,
                energy: 1.0,
            }],
            segment_starts: vec![0.0],
            phrase_starts: vec![0.0],
            curve_start_sec: 0.0,
            curve_interval_sec: 0.1,
            instruments: vec![InstrumentLane {
                instrument: Instrument::Vocal,
                spans: vec![],
                activity: vec![255],
            }],
            loudness: vec![],
            integrated_lufs: Some(-9.0),
        }
    }

    fn store_map(state: &AppState, id: TrackId) {
        state
            .with_library(|library| {
                let hash = library.track(id)?.audio_hash;
                overtone_core::music_map::save_with_version(
                    library,
                    id,
                    overtone_core::music_map::MAP_VERSION,
                    Some((&small_map(), "test")),
                    hash.as_deref(),
                )
            })
            .expect("store the map");
    }

    fn first_track(state: &AppState) -> TrackId {
        state
            .with_library(|library| Ok(library.tracks()?[0].id))
            .expect("a track")
    }

    /// A FLAC with nothing in it but a red front cover.
    fn write_red_cover(path: &std::path::Path) {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(8, 8, image::Rgb([220, 20, 20]))
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encode");
        let png = png.into_inner();
        let long = |value: usize| u32::try_from(value).expect("small").to_be_bytes();
        let mut picture = Vec::new();
        picture.extend(long(3)); // Front cover.
        picture.extend(long(9));
        picture.extend(b"image/png");
        picture.extend(long(0));
        for value in [8, 8, 24, 0, png.len()] {
            picture.extend(long(value));
        }
        picture.extend(&png);
        let mut flac = b"fLaC\0\0\0\x22".to_vec();
        flac.extend([
            0x10, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0x0a, 0xc4, 0x42, 0xf0, 0, 0, 0, 0,
        ]);
        flac.extend([0; 16]);
        flac.push(0x86); // The last block, a picture.
        flac.extend(&long(picture.len())[1..]);
        flac.extend(&picture);
        std::fs::write(path, flac).expect("write");
    }

    #[test]
    fn a_paired_desktops_track_is_tinted_by_its_downloaded_copy() {
        use overtone_core::library::{CompanionAudioQuality, ScannedTrack};
        use overtone_core::model::{HostId, RemoteTrackId, Secret};

        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let copy = dir.path().join("1-original.flac");
        write_red_cover(&copy);
        let id = state
            .with_library(|library| {
                let (id, _) = library.upsert_scanned(&ScannedTrack {
                    path: "companion://mac/1/a.flac".into(),
                    ..ScannedTrack::default()
                })?;
                library.companion_client().upsert_companion_host(
                    &HostId::new("mac"),
                    "Mac",
                    "http://127.0.0.1:9",
                    &Secret::new("t"),
                )?;
                library.companion_client().upsert_companion_track(
                    id,
                    &HostId::new("mac"),
                    RemoteTrackId(1),
                    None,
                )?;
                Ok(id)
            })
            .expect("track");
        assert_eq!(track_hue(&state, id).expect("hue"), None);
        state
            .with_library(|library| {
                Ok(library.companion_client().update_companion_track_cache(
                    id,
                    Some(&copy),
                    Some(CompanionAudioQuality::Original),
                    1,
                )?)
            })
            .expect("download");
        assert!(track_hue(&state, id).expect("hue").is_some());
    }

    #[test]
    fn sends_a_stored_map_and_the_loudness_audit() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let id = first_track(&state);
        store_map(&state, id);
        state
            .with_library(|library| {
                library.save_loudness(
                    id,
                    &overtone_core::model::LoudnessReport {
                        integrated_lufs: Some(-8.5),
                        loudness_range_lu: Some(4.0),
                        true_peak_dbtp: None,
                        sample_peak_dbfs: None,
                        clipped_runs: 0,
                        leading_silence_ms: 0,
                    },
                )?;
                Ok(())
            })
            .expect("loudness");
        let sink = Recorder::default();
        follow_track(&sink, &state, Some(id), true).expect("follow");
        let reference = LoudnessReference {
            integrated_lufs: -8.5,
            range_lu: 4.0,
        };
        assert_eq!(
            *sink.told.borrow(),
            [
                Told::Begin(Some(id)),
                Told::Finish(Some(id), true, Some(reference))
            ]
        );
    }

    #[test]
    fn sends_the_loudness_even_without_a_map_and_never_analyzes() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let id = first_track(&state);
        let sink = Recorder::default();
        follow_track(&sink, &state, Some(id), true).expect("follow");
        assert_eq!(
            *sink.told.borrow(),
            [Told::Begin(Some(id)), Told::Finish(Some(id), false, None)]
        );
        // Nothing was stored by looking.
        let stored = state
            .with_library(|library| Ok(library.music_map(id)?.is_some()))
            .expect("read");
        assert!(!stored);
    }

    #[test]
    fn an_unknown_track_clears_the_renderer_then_reports_the_error() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let sink = Recorder::default();
        let unknown = TrackId(9_999);
        assert!(follow_track(&sink, &state, Some(unknown), true).is_err());
        assert_eq!(
            *sink.told.borrow(),
            [
                Told::Begin(Some(unknown)),
                Told::Finish(Some(unknown), false, None)
            ]
        );
    }

    #[test]
    fn no_track_clears_and_a_held_track_is_not_loaded_again() {
        let dir = TempDir::new().expect("tempdir");
        let state = scanned_state(&dir, 1);
        let id = first_track(&state);
        let sink = Recorder::default();
        follow_track(&sink, &state, None, false).expect("none");
        assert_eq!(*sink.told.borrow(), [Told::Begin(None)]);
        let holding = Recorder {
            holding: Some(id),
            ..Recorder::default()
        };
        assert!(!follow_track(&holding, &state, Some(id), false).expect("held"));
        assert!(holding.told.borrow().is_empty());
        // The page asks again after a refresh, and then it loads.
        assert!(follow_track(&holding, &state, Some(id), true).expect("reload"));
        assert_eq!(holding.told.borrow().len(), 2);
    }
}
