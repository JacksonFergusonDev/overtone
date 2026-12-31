//! Mobile and client companion persistence: paired hosts, remote track
//! mappings, local audio cache & LRU eviction, Vibe mappings, offline Vibe
//! pins, mutation outbox, and rejected edits.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use overtone_model::{
    CompanionOpKind, HostId, MaybeKnown, OpId, RemoteTrackId, RemoteVibeId, Secret, TrackId,
    UnixMillis, VibeId,
};
use rusqlite::{OptionalExtension, params};

use super::{
    CompanionAudioQuality, CompanionHost, CompanionOutboxEntry, CompanionPinnedVibe,
    CompanionRejectedOp, CompanionTrack,
};
use crate::{Library, LibraryError, SteadyTime, now_millis};

fn decode_host(row: &rusqlite::Row<'_>) -> rusqlite::Result<CompanionHost> {
    let quality_raw: String = row.get(6)?;
    let audio_quality = CompanionAudioQuality::parse(&quality_raw).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(err))
    })?;
    Ok(CompanionHost {
        host_id: HostId::new(row.get::<_, String>(0)?),
        name: row.get(1)?,
        base_url: row.get(2)?,
        token: Secret::new(row.get::<_, String>(3)?),
        last_rev: row.get::<_, u64>(4)?,
        last_synced_at: row.get(5)?,
        audio_quality,
        cache_limit_mb: row.get::<_, u64>(7)?,
        created_at: row.get(8)?,
    })
}

fn decode_companion_track(row: &rusqlite::Row<'_>) -> rusqlite::Result<CompanionTrack> {
    let cache_path: Option<String> = row.get(4)?;
    let cache_quality_raw: Option<String> = row.get(5)?;
    let cache_quality = cache_quality_raw
        .as_deref()
        .map(CompanionAudioQuality::parse)
        .transpose()
        .map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(err))
        })?;
    Ok(CompanionTrack {
        track_id: TrackId(row.get(0)?),
        host_id: HostId::new(row.get::<_, String>(1)?),
        remote_track_id: RemoteTrackId(row.get(2)?),
        remote_audio_hash: row.get(3)?,
        cache_path: cache_path.map(PathBuf::from),
        cache_quality,
        cache_bytes: row.get::<_, u64>(6)?,
        last_played_at: row.get(7)?,
        remote_waveform_at: row.get(8)?,
        remote_music_map_at: row.get(9)?,
        music_map_fetched_at: row.get(10)?,
    })
}

/// Borrowed repository view for mobile/client companion persistence.
#[derive(Clone, Copy)]
pub struct CompanionClientRepo<'a> {
    library: &'a Library,
}

impl<'a> CompanionClientRepo<'a> {
    pub(crate) fn new(library: &'a Library) -> Self {
        Self { library }
    }

    // --- Paired hosts ---

    /// Saves a paired desktop. Pairing again with a known host keeps its
    /// preferences, pins, and queued edits, and asks for a full catalog on the
    /// next sync in case the desktop library was replaced.
    pub fn upsert_companion_host(
        &self,
        host_id: &HostId,
        name: &str,
        base_url: &str,
        token: &Secret,
    ) -> Result<CompanionHost, LibraryError> {
        let now = now_millis();
        self.library.conn.execute(
            "INSERT INTO companion_hosts (host_id, name, base_url, token, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (host_id) DO UPDATE SET \
                name = excluded.name, \
                base_url = excluded.base_url, \
                token = excluded.token, \
                last_rev = 0",
            params![host_id.as_str(), name, base_url, token.expose(), now],
        )?;
        self.companion_host(host_id)?
            .ok_or_else(|| LibraryError::Corrupt {
                column: "companion_hosts.host_id",
                value: host_id.to_string(),
            })
    }

    pub fn companion_host(&self, host_id: &HostId) -> Result<Option<CompanionHost>, LibraryError> {
        Ok(self
            .library
            .conn
            .query_row(
                "SELECT host_id, name, base_url, token, last_rev, last_synced_at, \
                        audio_quality, cache_limit_mb, created_at \
                 FROM companion_hosts WHERE host_id = ?1",
                [host_id.as_str()],
                decode_host,
            )
            .optional()?)
    }

    pub fn list_companion_hosts(&self) -> Result<Vec<CompanionHost>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT host_id, name, base_url, token, last_rev, last_synced_at, \
                    audio_quality, cache_limit_mb, created_at \
             FROM companion_hosts ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], decode_host)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn update_companion_host_sync(
        &self,
        host_id: &HostId,
        last_rev: u64,
    ) -> Result<(), LibraryError> {
        let now = now_millis();
        self.library.conn.execute(
            "UPDATE companion_hosts SET last_rev = ?2, last_synced_at = ?3 WHERE host_id = ?1",
            params![host_id.as_str(), last_rev, now],
        )?;
        Ok(())
    }

    /// Makes the next sync with `host_id` take the full catalog, as if it had
    /// not synced before. Leaves `last_synced_at` alone: the data on the phone
    /// is as recent as it was.
    pub fn forget_companion_host_rev(&self, host_id: &HostId) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "UPDATE companion_hosts SET last_rev = 0 WHERE host_id = ?1",
            [host_id.as_str()],
        )?;
        Ok(())
    }

    /// The catalog epoch this device last synced `host_id` with, if any.
    pub fn companion_host_epoch(&self, host_id: &HostId) -> Result<Option<String>, LibraryError> {
        Ok(self
            .library
            .conn
            .query_row(
                "SELECT catalog_epoch FROM companion_hosts WHERE host_id = ?1",
                [host_id.as_str()],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Remembers the catalog epoch of the last sync with `host_id`.
    pub fn set_companion_host_epoch(
        &self,
        host_id: &HostId,
        epoch: &str,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "UPDATE companion_hosts SET catalog_epoch = ?2 WHERE host_id = ?1",
            params![host_id.as_str(), epoch],
        )?;
        Ok(())
    }

    /// Changes where a paired desktop is reached, such as after its router
    /// gave it a new address. Everything else about the pairing stays.
    pub fn update_companion_host_address(
        &self,
        host_id: &HostId,
        base_url: &str,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "UPDATE companion_hosts SET base_url = ?2 WHERE host_id = ?1",
            params![host_id.as_str(), base_url],
        )?;
        Ok(())
    }

    pub fn update_companion_host_prefs(
        &self,
        host_id: &HostId,
        audio_quality: CompanionAudioQuality,
        cache_limit_mb: u64,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "UPDATE companion_hosts SET audio_quality = ?2, cache_limit_mb = ?3 \
             WHERE host_id = ?1",
            params![host_id.as_str(), audio_quality.as_str(), cache_limit_mb],
        )?;
        Ok(())
    }

    /// Removes a paired desktop host and all of its companion track rows.
    pub fn delete_companion_host(&self, host_id: &HostId) -> Result<bool, LibraryError> {
        let tx = self.library.write_tx()?;
        tx.execute(
            "DELETE FROM tracks WHERE id IN (SELECT track_id FROM companion_tracks WHERE host_id = ?1)",
            [host_id.as_str()],
        )?;
        let deleted = tx.execute(
            "DELETE FROM companion_hosts WHERE host_id = ?1",
            [host_id.as_str()],
        )?;
        tx.commit()?;
        Ok(deleted > 0)
    }

    // --- Companion track mapping & audio cache ---

    pub fn upsert_companion_track(
        &self,
        track_id: TrackId,
        host_id: &HostId,
        remote_track_id: RemoteTrackId,
        remote_audio_hash: Option<&str>,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "INSERT INTO companion_tracks (track_id, host_id, remote_track_id, remote_audio_hash) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (track_id) DO UPDATE SET \
                remote_audio_hash = excluded.remote_audio_hash",
            params![
                track_id.0,
                host_id.as_str(),
                remote_track_id.0,
                remote_audio_hash
            ],
        )?;
        Ok(())
    }

    pub fn companion_track_by_local_id(
        &self,
        track_id: TrackId,
    ) -> Result<Option<CompanionTrack>, LibraryError> {
        Ok(self
            .library
            .conn
            .query_row(
                "SELECT track_id, host_id, remote_track_id, remote_audio_hash, \
                        cache_path, cache_quality, cache_bytes, last_played_at, remote_waveform_at, \
                        remote_music_map_at, music_map_fetched_at \
                 FROM companion_tracks WHERE track_id = ?1",
                [track_id.0],
                decode_companion_track,
            )
            .optional()?)
    }

    pub fn companion_track_by_remote_id(
        &self,
        host_id: &HostId,
        remote_track_id: RemoteTrackId,
    ) -> Result<Option<CompanionTrack>, LibraryError> {
        Ok(self
            .library
            .conn
            .query_row(
                "SELECT track_id, host_id, remote_track_id, remote_audio_hash, \
                        cache_path, cache_quality, cache_bytes, last_played_at, remote_waveform_at, \
                        remote_music_map_at, music_map_fetched_at \
                 FROM companion_tracks WHERE host_id = ?1 AND remote_track_id = ?2",
                params![host_id.as_str(), remote_track_id.0],
                decode_companion_track,
            )
            .optional()?)
    }

    /// Removes records absent from a complete host catalog, returning only
    /// the cache paths whose records were deleted. The caller handles files
    /// after its outer transaction commits.
    pub fn forget_absent_companion_tracks(
        &self,
        host_id: &HostId,
        present: &HashSet<RemoteTrackId>,
    ) -> Result<(usize, Vec<PathBuf>), LibraryError> {
        let tx = self.library.write_tx()?;
        let prefix = format!("companion://{host_id}/");
        let removed = {
            let mut stmt = tx.prepare(
                "SELECT c.track_id, c.remote_track_id, c.cache_path FROM companion_tracks c
                 JOIN tracks t ON t.id = c.track_id
                 WHERE c.host_id = ?1 AND substr(t.path, 1, length(?2)) = ?2",
            )?;
            let rows = stmt.query_map(params![host_id.as_str(), prefix], |row| {
                Ok((
                    TrackId(row.get(0)?),
                    RemoteTrackId(row.get(1)?),
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|(_, remote, _)| !present.contains(remote))
                .collect::<Vec<_>>()
        };
        if !removed.is_empty() {
            self.library.backup_before_bulk_edit()?;
            let mut delete = tx.prepare("DELETE FROM tracks WHERE id = ?1")?;
            for (track, _, _) in &removed {
                delete.execute([track.0])?;
            }
        }
        tx.commit()?;
        Ok((
            removed.len(),
            removed
                .into_iter()
                .filter_map(|(_, _, path)| path.map(PathBuf::from))
                .collect(),
        ))
    }

    /// Changes the synthetic path of a companion track after the desktop moved
    /// or renamed its file. Nothing on disk moves.
    pub fn set_companion_track_path(
        &self,
        track_id: TrackId,
        path: &str,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "UPDATE tracks SET path = ?2 WHERE id = ?1 \
             AND id IN (SELECT track_id FROM companion_tracks)",
            params![track_id.0, path],
        )?;
        Ok(())
    }

    pub fn set_companion_waveform_time(
        &self,
        track_id: TrackId,
        remote_waveform_at: Option<UnixMillis>,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "UPDATE companion_tracks SET remote_waveform_at = ?2 WHERE track_id = ?1",
            params![track_id.0, remote_waveform_at],
        )?;
        Ok(())
    }

    /// Records when the desktop made the track map its catalog lists, or
    /// `None` if it has none.
    pub fn set_companion_music_map_time(
        &self,
        track_id: TrackId,
        remote_music_map_at: Option<UnixMillis>,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "UPDATE companion_tracks SET remote_music_map_at = ?2 WHERE track_id = ?1",
            params![track_id.0, remote_music_map_at],
        )?;
        Ok(())
    }

    /// Records that the desktop's map made at `fetched_at` was fetched, so it
    /// isn't asked for again until the desktop makes a new one.
    pub fn set_companion_music_map_fetched(
        &self,
        track_id: TrackId,
        fetched_at: Option<UnixMillis>,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "UPDATE companion_tracks SET music_map_fetched_at = ?2 WHERE track_id = ?1",
            params![track_id.0, fetched_at],
        )?;
        Ok(())
    }

    pub fn update_companion_track_cache(
        &self,
        track_id: TrackId,
        cache_path: Option<&Path>,
        cache_quality: Option<CompanionAudioQuality>,
        cache_bytes: u64,
    ) -> Result<(), LibraryError> {
        let path_str = cache_path.map(|p| p.to_string_lossy().into_owned());
        let quality_str = cache_quality.map(CompanionAudioQuality::as_str);
        self.library.conn.execute(
            "UPDATE companion_tracks \
             SET cache_path = ?2, cache_quality = ?3, cache_bytes = ?4 \
             WHERE track_id = ?1",
            params![track_id.0, path_str, quality_str, cache_bytes],
        )?;
        Ok(())
    }

    pub fn touch_companion_track_played(&self, track_id: TrackId) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "UPDATE companion_tracks SET last_played_at = ?2 WHERE track_id = ?1",
            params![track_id.0, now_millis()],
        )?;
        Ok(())
    }

    pub fn companion_cache_total_bytes(&self, host_id: &HostId) -> Result<u64, LibraryError> {
        Ok(self.library.conn.query_row(
            "SELECT COALESCE(SUM(cache_bytes), 0) FROM companion_tracks \
             WHERE host_id = ?1 AND cache_path IS NOT NULL",
            [host_id.as_str()],
            |row| row.get::<_, u64>(0),
        )?)
    }

    /// Every track from `host_id` recorded as having cached audio.
    pub fn companion_cached_tracks(
        &self,
        host_id: &HostId,
    ) -> Result<Vec<CompanionTrack>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT track_id, host_id, remote_track_id, remote_audio_hash, \
                    cache_path, cache_quality, cache_bytes, last_played_at, remote_waveform_at, \
                        remote_music_map_at, music_map_fetched_at \
             FROM companion_tracks WHERE host_id = ?1 AND cache_path IS NOT NULL",
        )?;
        let rows = stmt.query_map([host_id.as_str()], decode_companion_track)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Cached tracks for `host_id` that do not belong to any pinned Vibe,
    /// ordered least-recently-played first for LRU eviction.
    pub fn companion_cache_eviction_candidates(
        &self,
        host_id: &HostId,
    ) -> Result<Vec<CompanionTrack>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT ct.track_id, ct.host_id, ct.remote_track_id, ct.remote_audio_hash, \
                    ct.cache_path, ct.cache_quality, ct.cache_bytes, ct.last_played_at, \
                    ct.remote_waveform_at, ct.remote_music_map_at, ct.music_map_fetched_at \
             FROM companion_tracks ct \
             WHERE ct.host_id = ?1 \
               AND ct.cache_path IS NOT NULL \
               AND NOT EXISTS ( \
                   SELECT 1 FROM track_vibes tv \
                   JOIN vibes v ON v.id = tv.vibe_id \
                   JOIN companion_pinned_vibes pv \
                     ON pv.host_id = ct.host_id AND pv.vibe_slug = v.slug \
                   WHERE tv.track_id = ct.track_id \
               ) \
             ORDER BY COALESCE(ct.last_played_at, 0) ASC, ct.track_id ASC",
        )?;
        let rows = stmt.query_map([host_id.as_str()], decode_companion_track)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // --- Vibe mapping ---

    /// The local Vibe for each desktop Vibe of `host_id` seen in the last sync.
    pub fn companion_vibe_map(
        &self,
        host_id: &HostId,
    ) -> Result<HashMap<RemoteVibeId, VibeId>, LibraryError> {
        let mut stmt = self
            .library
            .conn
            .prepare("SELECT remote_vibe_id, vibe_id FROM companion_vibes WHERE host_id = ?1")?;
        let rows = stmt.query_map([host_id.as_str()], |row| {
            Ok((RemoteVibeId(row.get(0)?), VibeId(row.get(1)?)))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Whether `vibe` is also a Vibe of a paired host other than `host_id`.
    pub fn vibe_is_on_another_host(
        &self,
        vibe: VibeId,
        host_id: &HostId,
    ) -> Result<bool, LibraryError> {
        Ok(self.library.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM companion_vibes WHERE vibe_id = ?1 AND host_id <> ?2)",
            params![vibe.0, host_id.as_str()],
            |row| row.get(0),
        )?)
    }

    /// Replaces the desktop-to-local Vibe mapping of `host_id`.
    pub fn replace_companion_vibe_map(
        &self,
        host_id: &HostId,
        pairs: &HashMap<RemoteVibeId, VibeId>,
    ) -> Result<(), LibraryError> {
        let tx = self.library.write_tx()?;
        tx.execute(
            "DELETE FROM companion_vibes WHERE host_id = ?1",
            [host_id.as_str()],
        )?;
        for (remote_id, vibe) in pairs {
            tx.execute(
                "INSERT OR REPLACE INTO companion_vibes (vibe_id, host_id, remote_vibe_id) \
                 VALUES (?1, ?2, ?3)",
                params![vibe.0, host_id.as_str(), remote_id.0],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Whether `vibe` or a Vibe nested in it holds a track that isn't from
    /// `host_id`, such as one in a folder on the phone.
    pub fn vibe_has_tracks_outside_host(
        &self,
        vibe: VibeId,
        host_id: &HostId,
    ) -> Result<bool, LibraryError> {
        Ok(self.library.conn.query_row(
            "SELECT EXISTS ( \
                 SELECT 1 FROM vibes root \
                 JOIN vibes v ON v.id = root.id \
                    OR substr(v.slug, 1, length(root.slug) + 1) = root.slug || '/' \
                 JOIN track_vibes tv ON tv.vibe_id = v.id \
                 LEFT JOIN companion_tracks ct \
                    ON ct.track_id = tv.track_id AND ct.host_id = ?2 \
                 WHERE root.id = ?1 AND ct.track_id IS NULL)",
            params![vibe.0, host_id.as_str()],
            |row| row.get(0),
        )?)
    }

    // --- Offline Vibe pins ---

    pub fn pin_companion_vibe(
        &self,
        host_id: &HostId,
        vibe_slug: &str,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "INSERT INTO companion_pinned_vibes (host_id, vibe_slug, pinned_at) \
             VALUES (?1, ?2, ?3) \
             ON CONFLICT (host_id, vibe_slug) DO NOTHING",
            params![host_id.as_str(), vibe_slug, now_millis()],
        )?;
        Ok(())
    }

    pub fn unpin_companion_vibe(
        &self,
        host_id: &HostId,
        vibe_slug: &str,
    ) -> Result<bool, LibraryError> {
        let deleted = self.library.conn.execute(
            "DELETE FROM companion_pinned_vibes WHERE host_id = ?1 AND vibe_slug = ?2",
            params![host_id.as_str(), vibe_slug],
        )?;
        Ok(deleted > 0)
    }

    pub fn list_pinned_companion_vibes(
        &self,
        host_id: &HostId,
    ) -> Result<Vec<CompanionPinnedVibe>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT host_id, vibe_slug, pinned_at \
             FROM companion_pinned_vibes \
             WHERE host_id = ?1 ORDER BY vibe_slug ASC",
        )?;
        let rows = stmt.query_map([host_id.as_str()], |row| {
            Ok(CompanionPinnedVibe {
                host_id: HostId::new(row.get::<_, String>(0)?),
                vibe_slug: row.get(1)?,
                pinned_at: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Companion tracks belonging to at least one pinned Vibe that are not yet
    /// cached at `desired_quality`.
    pub fn list_unfetched_pinned_tracks(
        &self,
        host_id: &HostId,
        desired_quality: CompanionAudioQuality,
    ) -> Result<Vec<CompanionTrack>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT DISTINCT ct.track_id, ct.host_id, ct.remote_track_id, ct.remote_audio_hash, \
                    ct.cache_path, ct.cache_quality, ct.cache_bytes, ct.last_played_at, \
                    ct.remote_waveform_at, ct.remote_music_map_at, ct.music_map_fetched_at \
             FROM companion_tracks ct \
             JOIN track_vibes tv ON tv.track_id = ct.track_id \
             JOIN vibes v ON v.id = tv.vibe_id \
             JOIN companion_pinned_vibes pv \
               ON pv.host_id = ct.host_id AND pv.vibe_slug = v.slug \
             WHERE ct.host_id = ?1 \
               AND (ct.cache_path IS NULL OR ct.cache_quality IS DISTINCT FROM ?2) \
             ORDER BY ct.track_id ASC",
        )?;
        let rows = stmt.query_map(
            params![host_id.as_str(), desired_quality.as_str()],
            decode_companion_track,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Tracks in a pinned Vibe whose desktop has a track map this phone
    /// hasn't fetched, so they can be fetched for offline use.
    pub fn pinned_tracks_needing_music_map(
        &self,
        host_id: &HostId,
    ) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT DISTINCT ct.track_id \
             FROM companion_tracks ct \
             JOIN track_vibes tv ON tv.track_id = ct.track_id \
             JOIN vibes v ON v.id = tv.vibe_id \
             JOIN companion_pinned_vibes pv \
               ON pv.host_id = ct.host_id AND pv.vibe_slug = v.slug \
             WHERE ct.host_id = ?1 \
               AND ct.remote_music_map_at IS NOT NULL \
               AND ct.remote_music_map_at IS NOT ct.music_map_fetched_at \
             ORDER BY ct.track_id ASC",
        )?;
        let rows = stmt.query_map([host_id.as_str()], |row| Ok(TrackId(row.get(0)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // --- Mutation outbox & rejected ops ---

    /// The newest edit queued for `host_id`, as its place in the queue. Cheap
    /// enough to ask between tracks of a catalog import.
    pub fn companion_outbox_head(&self, host_id: &HostId) -> Result<i64, LibraryError> {
        Ok(self.library.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM companion_outbox WHERE host_id = ?1",
            [host_id.as_str()],
            |row| row.get(0),
        )?)
    }

    /// Track IDs on `host_id` (the host's own IDs) that have a queued edit not
    /// yet sent. A catalog import leaves their Vibes, overrides, and review
    /// alone, so it does not undo an edit that is still on its way.
    pub fn companion_pending_track_ids(
        &self,
        host_id: &HostId,
    ) -> Result<HashSet<RemoteTrackId>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT DISTINCT remote_track_id FROM companion_outbox \
             WHERE host_id = ?1 AND remote_track_id IS NOT NULL",
        )?;
        let rows = stmt.query_map([host_id.as_str()], |row| Ok(RemoteTrackId(row.get(0)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn enqueue_companion_op(
        &self,
        op_id: &OpId,
        host_id: &HostId,
        kind: CompanionOpKind,
        remote_track_id: Option<RemoteTrackId>,
        payload: &str,
    ) -> Result<i64, LibraryError> {
        let steady = SteadyTime::now();
        self.library.conn.execute(
            "INSERT INTO companion_outbox \
             (op_id, host_id, kind, remote_track_id, payload, created_at, boot_id, since_boot_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                op_id.as_str(),
                host_id.as_str(),
                kind.as_str(),
                remote_track_id.map(|id| id.0),
                payload,
                now_millis(),
                steady.as_ref().map(|time| &time.boot_id),
                steady.as_ref().map(|time| time.since_boot_ms),
            ],
        )?;
        Ok(self.library.conn.last_insert_rowid())
    }

    /// Like [`Self::enqueue_companion_op`], but records an explicit wall-clock
    /// timestamp with no monotonic boot offset so callers (and tests) can place
    /// an edit at a known time.
    pub fn enqueue_companion_op_at(
        &self,
        op_id: &OpId,
        host_id: &HostId,
        kind: CompanionOpKind,
        remote_track_id: Option<RemoteTrackId>,
        payload: &str,
        created_at: i64,
    ) -> Result<i64, LibraryError> {
        self.library.conn.execute(
            "INSERT INTO companion_outbox \
             (op_id, host_id, kind, remote_track_id, payload, created_at, boot_id, since_boot_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL)",
            params![
                op_id.as_str(),
                host_id.as_str(),
                kind.as_str(),
                remote_track_id.map(|id| id.0),
                payload,
                created_at
            ],
        )?;
        Ok(self.library.conn.last_insert_rowid())
    }

    pub fn list_companion_outbox(
        &self,
        host_id: &HostId,
    ) -> Result<Vec<CompanionOutboxEntry>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT seq, op_id, host_id, kind, payload, created_at, boot_id, since_boot_ms \
             FROM companion_outbox WHERE host_id = ?1 ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map([host_id.as_str()], |row| {
            Ok(CompanionOutboxEntry {
                seq: row.get(0)?,
                op_id: OpId::new(row.get::<_, String>(1)?),
                host_id: HostId::new(row.get::<_, String>(2)?),
                kind: MaybeKnown::from_name(row.get(3)?),
                payload: row.get(4)?,
                created_at: row.get(5)?,
                queued_at: row.get::<_, Option<String>>(6)?.zip(row.get(7)?).map(
                    |(boot_id, since_boot_ms)| SteadyTime {
                        boot_id,
                        since_boot_ms,
                    },
                ),
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_companion_outbox_ops(&self, op_ids: &[OpId]) -> Result<usize, LibraryError> {
        // A savepoint inside [`Library::transaction`], so a caller can settle
        // the queue and record why in one step.
        let tx = self.library.write_tx()?;
        let mut deleted = 0usize;
        for op_id in op_ids {
            deleted += tx.execute(
                "DELETE FROM companion_outbox WHERE op_id = ?1",
                [op_id.as_str()],
            )?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    pub fn companion_outbox_count(&self, host_id: &HostId) -> Result<u64, LibraryError> {
        Ok(self.library.conn.query_row(
            "SELECT COUNT(*) FROM companion_outbox WHERE host_id = ?1",
            [host_id.as_str()],
            |row| row.get::<_, u64>(0),
        )?)
    }

    /// Keeps an edit the host turned down, with the reason it gave.
    pub fn record_rejected_companion_op(
        &self,
        host_id: &HostId,
        entry: &CompanionOutboxEntry,
        reason: &str,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "INSERT INTO companion_rejected_ops \
             (host_id, op_id, kind, payload, reason, created_at, rejected_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                host_id.as_str(),
                entry.op_id.as_str(),
                entry.kind.as_str(),
                entry.payload,
                reason,
                entry.created_at,
                now_millis()
            ],
        )?;
        Ok(())
    }

    /// Edits the host turned down, newest first.
    pub fn list_rejected_companion_ops(&self) -> Result<Vec<CompanionRejectedOp>, LibraryError> {
        let mut stmt = self.library.conn.prepare(
            "SELECT id, host_id, kind, payload, reason, created_at, rejected_at \
             FROM companion_rejected_ops ORDER BY rejected_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CompanionRejectedOp {
                id: row.get(0)?,
                host_id: HostId::new(row.get::<_, String>(1)?),
                kind: MaybeKnown::from_name(row.get(2)?),
                payload: row.get(3)?,
                reason: row.get(4)?,
                created_at: row.get(5)?,
                rejected_at: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Forgets rejected edits turned down before `before`, and returns how
    /// many.
    pub fn prune_rejected_companion_ops(&self, before: UnixMillis) -> Result<usize, LibraryError> {
        Ok(self.library.conn.execute(
            "DELETE FROM companion_rejected_ops WHERE rejected_at < ?1",
            [before],
        )?)
    }

    /// Dismisses one rejected edit from the list.
    pub fn delete_rejected_companion_op(&self, id: i64) -> Result<bool, LibraryError> {
        Ok(self
            .library
            .conn
            .execute("DELETE FROM companion_rejected_ops WHERE id = ?1", [id])?
            > 0)
    }
}

impl Library {
    pub fn upsert_companion_host(
        &self,
        host_id: &HostId,
        name: &str,
        base_url: &str,
        token: &Secret,
    ) -> Result<CompanionHost, LibraryError> {
        self.companion_client()
            .upsert_companion_host(host_id, name, base_url, token)
    }

    pub fn companion_host(&self, host_id: &HostId) -> Result<Option<CompanionHost>, LibraryError> {
        self.companion_client().companion_host(host_id)
    }

    pub fn list_companion_hosts(&self) -> Result<Vec<CompanionHost>, LibraryError> {
        self.companion_client().list_companion_hosts()
    }

    pub fn update_companion_host_sync(
        &self,
        host_id: &HostId,
        last_rev: u64,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .update_companion_host_sync(host_id, last_rev)
    }

    pub fn forget_companion_host_rev(&self, host_id: &HostId) -> Result<(), LibraryError> {
        self.companion_client().forget_companion_host_rev(host_id)
    }

    pub fn companion_host_epoch(&self, host_id: &HostId) -> Result<Option<String>, LibraryError> {
        self.companion_client().companion_host_epoch(host_id)
    }

    pub fn set_companion_host_epoch(
        &self,
        host_id: &HostId,
        epoch: &str,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .set_companion_host_epoch(host_id, epoch)
    }

    pub fn update_companion_host_address(
        &self,
        host_id: &HostId,
        base_url: &str,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .update_companion_host_address(host_id, base_url)
    }

    pub fn update_companion_host_prefs(
        &self,
        host_id: &HostId,
        audio_quality: CompanionAudioQuality,
        cache_limit_mb: u64,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .update_companion_host_prefs(host_id, audio_quality, cache_limit_mb)
    }

    pub fn delete_companion_host(&self, host_id: &HostId) -> Result<bool, LibraryError> {
        self.companion_client().delete_companion_host(host_id)
    }

    pub fn upsert_companion_track(
        &self,
        track_id: TrackId,
        host_id: &HostId,
        remote_track_id: RemoteTrackId,
        remote_audio_hash: Option<&str>,
    ) -> Result<(), LibraryError> {
        self.companion_client().upsert_companion_track(
            track_id,
            host_id,
            remote_track_id,
            remote_audio_hash,
        )
    }

    pub fn companion_track_by_local_id(
        &self,
        track_id: TrackId,
    ) -> Result<Option<CompanionTrack>, LibraryError> {
        self.companion_client()
            .companion_track_by_local_id(track_id)
    }

    pub fn companion_track_by_remote_id(
        &self,
        host_id: &HostId,
        remote_track_id: RemoteTrackId,
    ) -> Result<Option<CompanionTrack>, LibraryError> {
        self.companion_client()
            .companion_track_by_remote_id(host_id, remote_track_id)
    }

    pub fn forget_absent_companion_tracks(
        &self,
        host_id: &HostId,
        present: &HashSet<RemoteTrackId>,
    ) -> Result<(usize, Vec<PathBuf>), LibraryError> {
        self.companion_client()
            .forget_absent_companion_tracks(host_id, present)
    }

    pub fn set_companion_track_path(
        &self,
        track_id: TrackId,
        path: &str,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .set_companion_track_path(track_id, path)
    }

    pub fn set_companion_waveform_time(
        &self,
        track_id: TrackId,
        remote_waveform_at: Option<UnixMillis>,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .set_companion_waveform_time(track_id, remote_waveform_at)
    }

    pub fn set_companion_music_map_time(
        &self,
        track_id: TrackId,
        remote_music_map_at: Option<UnixMillis>,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .set_companion_music_map_time(track_id, remote_music_map_at)
    }

    pub fn set_companion_music_map_fetched(
        &self,
        track_id: TrackId,
        fetched_at: Option<UnixMillis>,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .set_companion_music_map_fetched(track_id, fetched_at)
    }

    pub fn update_companion_track_cache(
        &self,
        track_id: TrackId,
        cache_path: Option<&Path>,
        cache_quality: Option<CompanionAudioQuality>,
        cache_bytes: u64,
    ) -> Result<(), LibraryError> {
        self.companion_client().update_companion_track_cache(
            track_id,
            cache_path,
            cache_quality,
            cache_bytes,
        )
    }

    pub fn touch_companion_track_played(&self, track_id: TrackId) -> Result<(), LibraryError> {
        self.companion_client()
            .touch_companion_track_played(track_id)
    }

    pub fn companion_cache_total_bytes(&self, host_id: &HostId) -> Result<u64, LibraryError> {
        self.companion_client().companion_cache_total_bytes(host_id)
    }

    pub fn companion_cached_tracks(
        &self,
        host_id: &HostId,
    ) -> Result<Vec<CompanionTrack>, LibraryError> {
        self.companion_client().companion_cached_tracks(host_id)
    }

    pub fn companion_cache_eviction_candidates(
        &self,
        host_id: &HostId,
    ) -> Result<Vec<CompanionTrack>, LibraryError> {
        self.companion_client()
            .companion_cache_eviction_candidates(host_id)
    }

    pub fn companion_vibe_map(
        &self,
        host_id: &HostId,
    ) -> Result<HashMap<RemoteVibeId, VibeId>, LibraryError> {
        self.companion_client().companion_vibe_map(host_id)
    }

    pub fn vibe_is_on_another_host(
        &self,
        vibe: VibeId,
        host_id: &HostId,
    ) -> Result<bool, LibraryError> {
        self.companion_client()
            .vibe_is_on_another_host(vibe, host_id)
    }

    pub fn replace_companion_vibe_map(
        &self,
        host_id: &HostId,
        pairs: &HashMap<RemoteVibeId, VibeId>,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .replace_companion_vibe_map(host_id, pairs)
    }

    pub fn vibe_has_tracks_outside_host(
        &self,
        vibe: VibeId,
        host_id: &HostId,
    ) -> Result<bool, LibraryError> {
        self.companion_client()
            .vibe_has_tracks_outside_host(vibe, host_id)
    }

    pub fn pin_companion_vibe(
        &self,
        host_id: &HostId,
        vibe_slug: &str,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .pin_companion_vibe(host_id, vibe_slug)
    }

    pub fn unpin_companion_vibe(
        &self,
        host_id: &HostId,
        vibe_slug: &str,
    ) -> Result<bool, LibraryError> {
        self.companion_client()
            .unpin_companion_vibe(host_id, vibe_slug)
    }

    pub fn list_pinned_companion_vibes(
        &self,
        host_id: &HostId,
    ) -> Result<Vec<CompanionPinnedVibe>, LibraryError> {
        self.companion_client().list_pinned_companion_vibes(host_id)
    }

    pub fn list_unfetched_pinned_tracks(
        &self,
        host_id: &HostId,
        desired_quality: CompanionAudioQuality,
    ) -> Result<Vec<CompanionTrack>, LibraryError> {
        self.companion_client()
            .list_unfetched_pinned_tracks(host_id, desired_quality)
    }

    pub fn pinned_tracks_needing_music_map(
        &self,
        host_id: &HostId,
    ) -> Result<Vec<TrackId>, LibraryError> {
        self.companion_client()
            .pinned_tracks_needing_music_map(host_id)
    }

    pub fn companion_outbox_head(&self, host_id: &HostId) -> Result<i64, LibraryError> {
        self.companion_client().companion_outbox_head(host_id)
    }

    pub fn companion_pending_track_ids(
        &self,
        host_id: &HostId,
    ) -> Result<HashSet<RemoteTrackId>, LibraryError> {
        self.companion_client().companion_pending_track_ids(host_id)
    }

    pub fn enqueue_companion_op(
        &self,
        op_id: &OpId,
        host_id: &HostId,
        kind: CompanionOpKind,
        remote_track_id: Option<RemoteTrackId>,
        payload: &str,
    ) -> Result<i64, LibraryError> {
        self.companion_client()
            .enqueue_companion_op(op_id, host_id, kind, remote_track_id, payload)
    }

    pub fn enqueue_companion_op_at(
        &self,
        op_id: &OpId,
        host_id: &HostId,
        kind: CompanionOpKind,
        remote_track_id: Option<RemoteTrackId>,
        payload: &str,
        created_at: i64,
    ) -> Result<i64, LibraryError> {
        self.companion_client().enqueue_companion_op_at(
            op_id,
            host_id,
            kind,
            remote_track_id,
            payload,
            created_at,
        )
    }

    pub fn list_companion_outbox(
        &self,
        host_id: &HostId,
    ) -> Result<Vec<CompanionOutboxEntry>, LibraryError> {
        self.companion_client().list_companion_outbox(host_id)
    }

    pub fn delete_companion_outbox_ops(&self, op_ids: &[OpId]) -> Result<usize, LibraryError> {
        self.companion_client().delete_companion_outbox_ops(op_ids)
    }

    pub fn companion_outbox_count(&self, host_id: &HostId) -> Result<u64, LibraryError> {
        self.companion_client().companion_outbox_count(host_id)
    }

    pub fn record_rejected_companion_op(
        &self,
        host_id: &HostId,
        entry: &CompanionOutboxEntry,
        reason: &str,
    ) -> Result<(), LibraryError> {
        self.companion_client()
            .record_rejected_companion_op(host_id, entry, reason)
    }

    pub fn list_rejected_companion_ops(&self) -> Result<Vec<CompanionRejectedOp>, LibraryError> {
        self.companion_client().list_rejected_companion_ops()
    }

    pub fn prune_rejected_companion_ops(&self, before: UnixMillis) -> Result<usize, LibraryError> {
        self.companion_client().prune_rejected_companion_ops(before)
    }

    pub fn delete_rejected_companion_op(&self, id: i64) -> Result<bool, LibraryError> {
        self.companion_client().delete_rejected_companion_op(id)
    }
}
