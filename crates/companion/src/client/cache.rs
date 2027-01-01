//! Local companion audio cache management, download deduplication, and LRU eviction.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::Duration;

use overtone_library::{CompanionAudioQuality, CompanionHost, Library};
use overtone_model::TrackId;

use super::http::{CompanionClient, PARTIAL_PREFIX};
use crate::catalog::drop_cached_audio;
use crate::{CompanionError, is_plain_host_id};

/// A partial download untouched for this long was left by an app that was
/// killed, not one still running (a day).
const ABANDONED_AFTER: Duration = Duration::from_hours(24);

/// Ensures a companion track's audio file is cached locally at `host.audio_quality`,
/// downloading it on demand if missing, and enforces the host's LRU cache limit.
///
/// Callers asking for the same track at once, such as the player and the beat
/// analysis, share one download.
pub fn ensure_track_cached(
    lib: &Library,
    host: &CompanionHost,
    track_id: TrackId,
    cache_dir: &Path,
) -> Result<PathBuf, CompanionError> {
    if !is_plain_host_id(&host.host_id) {
        return Err(CompanionError::BadHostId);
    }
    let lock = download_lock(cache_dir, track_id);
    let _downloading = lock.lock().unwrap_or_else(PoisonError::into_inner);
    // A sync can learn of new audio while the old audio downloads. Once more is
    // enough: a desktop file doesn't change every few minutes.
    if let Some(path) = download_track(lib, host, track_id, cache_dir)? {
        return Ok(path);
    }
    download_track(lib, host, track_id, cache_dir)?.ok_or_else(|| {
        CompanionError::Http("the track kept changing on the desktop while it downloaded".into())
    })
}

/// Downloads the track unless it is cached. `None` if a sync brought in other
/// audio for it meanwhile, in which case nothing is kept.
fn download_track(
    lib: &Library,
    host: &CompanionHost,
    track_id: TrackId,
    cache_dir: &Path,
) -> Result<Option<PathBuf>, CompanionError> {
    let ct = lib
        .companion_client()
        .companion_track_by_local_id(track_id)?
        .ok_or(CompanionError::NotACompanionTrack(track_id))?;

    if let Some(existing) = &ct.cache_path
        && existing.is_file()
        && ct.cache_quality == Some(host.audio_quality)
    {
        lib.companion_client()
            .touch_companion_track_played(track_id)?;
        return Ok(Some(existing.clone()));
    }

    let client = CompanionClient::new(&host.base_url, &host.token);
    let folder = cache_dir.join(host.host_id.as_str());
    remove_abandoned_downloads(&folder);
    let download = |quality: CompanionAudioQuality, ext: &str| {
        let dest = folder.join(format!("{}-{}.{ext}", ct.remote_track_id, quality.as_str()));
        client
            .download_audio(ct.remote_track_id, quality, &dest)
            .map(|bytes| (dest, bytes))
    };
    let ext = match host.audio_quality {
        CompanionAudioQuality::Original => {
            let track = lib.track(track_id)?;
            Path::new(&track.path)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("audio")
                .to_string()
        }
        CompanionAudioQuality::Opus160 | CompanionAudioQuality::Opus128 => "opus".to_string(),
        CompanionAudioQuality::Aac256 | CompanionAudioQuality::Aac192 => "m4a".to_string(),
    };

    let (dest_path, bytes) = match download(host.audio_quality, &ext) {
        // A desktop from before Opus refuses the quality by name. Its best
        // compact copy stands in, stored as the quality that was asked for so
        // that it isn't downloaded again on every play.
        Err(CompanionError::HttpStatus { status: 400, .. })
            if matches!(
                host.audio_quality,
                CompanionAudioQuality::Opus160 | CompanionAudioQuality::Opus128
            ) =>
        {
            download(CompanionAudioQuality::Aac256, "m4a")?
        }
        other => other?,
    };

    // One step, so that a sync either sees this file and drops it, or has
    // already stored the new hash.
    let kept = lib.transaction(|lib| {
        let client = lib.companion_client();
        let now = client.companion_track_by_local_id(track_id)?;
        if now.is_none_or(|now| now.remote_audio_hash != ct.remote_audio_hash) {
            return Ok::<_, CompanionError>(false);
        }
        client.update_companion_track_cache(
            track_id,
            Some(&dest_path),
            Some(host.audio_quality),
            bytes,
        )?;
        Ok(true)
    })?;
    if !kept {
        let _ = std::fs::remove_file(&dest_path);
        return Ok(None);
    }
    if let Some(old) = ct.cache_path
        && old != dest_path
    {
        let _ = std::fs::remove_file(old);
    }
    lib.companion_client()
        .touch_companion_track_played(track_id)?;
    let _ = evict_cache_if_needed(lib, host, Some(track_id));

    Ok(Some(dest_path))
}

/// Deletes what downloads left in `folder` when the app was killed. The cache
/// limit only counts finished files, so nothing else would.
fn remove_abandoned_downloads(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let partial = path
            .extension()
            .is_some_and(|ext| ext.to_string_lossy().starts_with(PARTIAL_PREFIX));
        let abandoned = || {
            entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > ABANDONED_AFTER))
        };
        if partial && abandoned() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The lock held while one track downloads into `cache_dir`.
fn download_lock(cache_dir: &Path, track_id: TrackId) -> Arc<Mutex<()>> {
    type Locks = HashMap<(PathBuf, TrackId), Weak<Mutex<()>>>;
    static LOCKS: LazyLock<Mutex<Locks>> = LazyLock::new(Mutex::default);
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    locks.retain(|_, lock| lock.strong_count() > 0);
    let key = (cache_dir.to_path_buf(), track_id);
    if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::default();
    locks.insert(key, Arc::downgrade(&lock));
    lock
}

/// Tracks in pinned Vibes that still need downloading at the host's quality.
/// Cached files that are gone from disk are forgotten first, so they count.
pub fn pinned_tracks_to_download(
    lib: &Library,
    host: &CompanionHost,
) -> Result<Vec<TrackId>, CompanionError> {
    let client = lib.companion_client();
    for track in client.companion_cached_tracks(&host.host_id)? {
        if !track.cache_path.as_deref().is_some_and(Path::is_file) {
            drop_cached_audio(lib, &track)?;
        }
    }
    Ok(client
        .list_unfetched_pinned_tracks(&host.host_id, host.audio_quality)?
        .into_iter()
        .map(|track| track.track_id)
        .collect())
}

/// Evicts least-recently-played unpinned cached tracks when total cache bytes
/// exceed `host.cache_limit_mb`. `keep` is the track about to be played: it
/// stays even when pinned Vibes alone fill the limit.
pub fn evict_cache_if_needed(
    lib: &Library,
    host: &CompanionHost,
    keep: Option<TrackId>,
) -> Result<usize, CompanionError> {
    let limit_bytes = cache_limit_bytes(host.cache_limit_mb);
    let client = lib.companion_client();
    let mut total = client.companion_cache_total_bytes(&host.host_id)?;
    if total <= limit_bytes {
        return Ok(0);
    }

    let mut evicted = 0usize;
    for candidate in client.companion_cache_eviction_candidates(&host.host_id)? {
        if total <= limit_bytes {
            break;
        }
        if Some(candidate.track_id) == keep {
            continue;
        }
        drop_cached_audio(lib, &candidate)?;
        total = total.saturating_sub(candidate.cache_bytes);
        evicted += 1;
    }
    Ok(evicted)
}

/// The stored cache limit in bytes. Limits are stored as 1024 to a gigabyte,
/// so 4096 is the 4 GB the settings offer.
fn cache_limit_bytes(stored: u64) -> u64 {
    stored.saturating_mul(1_000_000_000) / 1024
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_limit_is_in_decimal_gigabytes() {
        assert_eq!(cache_limit_bytes(4096), 4_000_000_000);
    }
}
