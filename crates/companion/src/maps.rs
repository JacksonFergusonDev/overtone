//! Track maps from the desktop (phone side). A Mac on macOS 27 maps tracks
//! with Apple's Music Understanding, which finds sections, drops, and
//! instruments far better than the phone's own analysis, so the phone uses
//! the desktop's map when it has one.
//!
//! Maps are fetched one track at a time when something needs one, and for
//! every track in a pinned Vibe with its downloads, not with the catalog: a
//! map holds every beat and instrument curve, so a whole library of them
//! would make each sync slow.

use overtone_library::{Library, MapVersion, StoredMusicMap};
use overtone_model::TrackId;

use crate::{CompanionClient, CompanionError};

/// What [`fetch_music_map`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapFetch {
    /// Not a desktop's track, the desktop has no map, or this phone already
    /// fetched the one it has.
    NotNeeded,
    /// The desktop's map replaced what the phone had.
    Stored,
    /// The desktop's map was no better than the phone's, or this version of
    /// Overtone can't read it. It isn't asked for again until it changes.
    Kept,
}

/// Fetches the desktop's map for `track` if the catalog lists one this phone
/// hasn't fetched, and keeps it if it's at least as good as the phone's.
///
/// `accepted` lists the map versions this build reads, best first. A map of
/// another version, or of other audio, is never stored. A network error is
/// returned and nothing is recorded, so the next call tries again.
pub fn fetch_music_map(
    lib: &Library,
    track: TrackId,
    accepted: &[MapVersion<'_>],
) -> Result<MapFetch, CompanionError> {
    let Some(companion) = lib.companion_client().companion_track_by_local_id(track)? else {
        return Ok(MapFetch::NotNeeded);
    };
    let Some(listed) = companion.remote_music_map_at else {
        return Ok(MapFetch::NotNeeded);
    };
    if companion.music_map_fetched_at == Some(listed) {
        return Ok(MapFetch::NotNeeded);
    }
    let Some(host) = lib.companion_client().companion_host(&companion.host_id)? else {
        return Ok(MapFetch::NotNeeded);
    };
    let client = CompanionClient::new(&host.base_url, &host.token);
    let fetched = client.fetch_music_map(companion.remote_track_id)?;

    let audio_hash = lib.track(track)?.audio_hash;
    let rank = |algorithm: &str, version: u32, map_audio: Option<&str>| {
        let same_audio = map_audio.is_none() || map_audio == audio_hash.as_deref();
        accepted
            .iter()
            .position(|v| v.algorithm == algorithm && v.version == version)
            .filter(|_| same_audio)
    };
    let theirs = fetched
        .as_ref()
        .and_then(|m| rank(&m.algorithm, m.version, m.audio_hash.as_deref()));
    let ours = lib.music_map(track)?.and_then(|m| {
        (!m.data.is_empty())
            .then(|| rank(&m.algorithm, m.version, m.audio_hash.as_deref()))
            .flatten()
    });

    let outcome = match (fetched, theirs) {
        (Some(map), Some(theirs)) if ours.is_none_or(|ours| theirs <= ours) => {
            lib.save_music_map(
                track,
                &StoredMusicMap {
                    algorithm: map.algorithm,
                    version: map.version,
                    os_build: map.os_build,
                    audio_hash: map.audio_hash,
                    data: serde_json::to_vec(&map.map)?,
                    summary: map.summary,
                    analyzed_at: map.analyzed_at,
                },
            )?;
            MapFetch::Stored
        }
        _ => MapFetch::Kept,
    };
    lib.companion_client()
        .set_companion_music_map_fetched(track, Some(listed))?;
    Ok(outcome)
}
