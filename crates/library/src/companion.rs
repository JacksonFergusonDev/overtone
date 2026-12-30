//! Persistence for desktop-to-mobile companion sync: paired hosts, paired
//! devices, remote track mappings + local audio cache state, offline vibe
//! pins, mobile mutation outbox, and desktop op deduplication.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use overtone_model::{TrackId, UnixMillis, VibeId};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{Library, LibraryError, SteadyTime, now_millis};

/// Preferred audio transfer quality for companion downloads and streaming.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CompanionAudioQuality {
    Original,
    Opus160,
    Opus128,
    Aac256,
    Aac192,
}

impl CompanionAudioQuality {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Opus160 => "opus160",
            Self::Opus128 => "opus128",
            Self::Aac256 => "aac256",
            Self::Aac192 => "aac192",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, LibraryError> {
        match raw {
            "original" => Ok(Self::Original),
            "opus160" => Ok(Self::Opus160),
            "opus128" => Ok(Self::Opus128),
            "aac256" => Ok(Self::Aac256),
            "aac192" => Ok(Self::Aac192),
            other => Err(LibraryError::Corrupt {
                column: "companion_hosts.audio_quality",
                value: other.to_string(),
            }),
        }
    }
}

/// A desktop host paired with this mobile device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionHost {
    pub host_id: String,
    pub name: String,
    pub base_url: String,
    #[serde(skip_serializing)]
    #[ts(skip)]
    pub token: String,
    pub last_rev: u64,
    pub last_synced_at: Option<UnixMillis>,
    pub audio_quality: CompanionAudioQuality,
    pub cache_limit_mb: u64,
    pub created_at: UnixMillis,
}

/// A mobile device paired with this desktop host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionDevice {
    pub device_id: String,
    pub name: String,
    pub created_at: UnixMillis,
    pub last_seen_at: Option<UnixMillis>,
    pub revoked_at: Option<UnixMillis>,
}

/// Mapping from a local mobile `TrackId` to its desktop source track and
/// optional local audio cache file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionTrack {
    pub track_id: TrackId,
    pub host_id: String,
    pub remote_track_id: i64,
    pub remote_audio_hash: Option<String>,
    pub cache_path: Option<PathBuf>,
    pub cache_quality: Option<CompanionAudioQuality>,
    pub cache_bytes: u64,
    pub last_played_at: Option<UnixMillis>,
    /// When the desktop computed the waveform last seen in its catalog.
    pub remote_waveform_at: Option<UnixMillis>,
    /// When the desktop made the track map last seen in its catalog.
    pub remote_music_map_at: Option<UnixMillis>,
    /// The `remote_music_map_at` of the map this phone last fetched.
    pub music_map_fetched_at: Option<UnixMillis>,
}

/// A Vibe slug pinned for offline download on mobile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionPinnedVibe {
    pub host_id: String,
    pub vibe_slug: String,
    pub pinned_at: UnixMillis,
}

/// A queued mobile mutation waiting to be pushed to the paired desktop host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionOutboxEntry {
    pub seq: i64,
    pub op_id: String,
    pub host_id: String,
    pub kind: String,
    pub payload: String,
    pub created_at: UnixMillis,
    /// The same moment on the steady clock, if the device has one.
    #[serde(skip)]
    pub queued_at: Option<SteadyTime>,
}

/// An edit this device made that a host turned down, kept for 30 days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompanionRejectedOp {
    pub id: i64,
    pub host_id: String,
    pub kind: String,
    /// The edit, as JSON.
    pub payload: String,
    /// Why the host did not apply it.
    pub reason: String,
    pub created_at: UnixMillis,
    pub rejected_at: UnixMillis,
}

/// Library setting holding the catalog epoch (see
/// [`Library::companion_catalog_epoch`]).
const CATALOG_EPOCH_SETTING: &str = "companion_catalog_epoch";

fn decode_host(row: &rusqlite::Row<'_>) -> rusqlite::Result<CompanionHost> {
    let quality_raw: String = row.get(6)?;
    let audio_quality = CompanionAudioQuality::parse(&quality_raw).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(err))
    })?;
    Ok(CompanionHost {
        host_id: row.get(0)?,
        name: row.get(1)?,
        base_url: row.get(2)?,
        token: row.get(3)?,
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
        host_id: row.get(1)?,
        remote_track_id: row.get(2)?,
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

impl Library {
    // --- Server revision counter (desktop) ---

    /// Returns the companion catalog revision on this desktop host. Database
    /// triggers raise it on every write to a table the catalog is built from
    /// (see `0018_companion_revision.sql`), so nothing bumps it by hand.
    pub fn companion_server_rev(&self) -> Result<u64, LibraryError> {
        Ok(self
            .conn
            .query_row("SELECT rev FROM companion_revision", [], |row| row.get(0))?)
    }

    // --- Paired hosts (mobile) ---

    /// Saves a paired desktop. Pairing again with a known host keeps its
    /// preferences, pins, and queued edits, and asks for a full catalog on the
    /// next sync in case the desktop library was replaced.
    pub fn upsert_companion_host(
        &self,
        host_id: &str,
        name: &str,
        base_url: &str,
        token: &str,
    ) -> Result<CompanionHost, LibraryError> {
        let now = now_millis();
        self.conn.execute(
            "INSERT INTO companion_hosts (host_id, name, base_url, token, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (host_id) DO UPDATE SET \
                name = excluded.name, \
                base_url = excluded.base_url, \
                token = excluded.token, \
                last_rev = 0",
            params![host_id, name, base_url, token, now],
        )?;
        self.companion_host(host_id)?
            .ok_or_else(|| LibraryError::Corrupt {
                column: "companion_hosts.host_id",
                value: host_id.to_string(),
            })
    }

    pub fn companion_host(&self, host_id: &str) -> Result<Option<CompanionHost>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT host_id, name, base_url, token, last_rev, last_synced_at, \
                        audio_quality, cache_limit_mb, created_at \
                 FROM companion_hosts WHERE host_id = ?1",
                [host_id],
                decode_host,
            )
            .optional()?)
    }

    pub fn list_companion_hosts(&self) -> Result<Vec<CompanionHost>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT host_id, name, base_url, token, last_rev, last_synced_at, \
                    audio_quality, cache_limit_mb, created_at \
             FROM companion_hosts ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], decode_host)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn update_companion_host_sync(
        &self,
        host_id: &str,
        last_rev: u64,
    ) -> Result<(), LibraryError> {
        let now = now_millis();
        self.conn.execute(
            "UPDATE companion_hosts SET last_rev = ?2, last_synced_at = ?3 WHERE host_id = ?1",
            params![host_id, last_rev, now],
        )?;
        Ok(())
    }

    /// Makes the next sync with `host_id` take the full catalog, as if it had
    /// not synced before. Leaves `last_synced_at` alone: the data on the phone
    /// is as recent as it was.
    pub fn forget_companion_host_rev(&self, host_id: &str) -> Result<(), LibraryError> {
        self.conn.execute(
            "UPDATE companion_hosts SET last_rev = 0 WHERE host_id = ?1",
            [host_id],
        )?;
        Ok(())
    }

    /// The catalog epoch this device last synced `host_id` with, if any.
    pub fn companion_host_epoch(&self, host_id: &str) -> Result<Option<String>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT catalog_epoch FROM companion_hosts WHERE host_id = ?1",
                [host_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Remembers the catalog epoch of the last sync with `host_id`.
    pub fn set_companion_host_epoch(&self, host_id: &str, epoch: &str) -> Result<(), LibraryError> {
        self.conn.execute(
            "UPDATE companion_hosts SET catalog_epoch = ?2 WHERE host_id = ?1",
            params![host_id, epoch],
        )?;
        Ok(())
    }

    /// Names this database's history of catalog revisions, created on first
    /// use. Revision numbers only compare within one epoch, so a restored
    /// backup or a new database needs a new one (see
    /// [`Self::rotate_companion_catalog_epoch`]).
    pub fn companion_catalog_epoch(&self) -> Result<String, LibraryError> {
        if let Some(epoch) = self.setting::<String>(CATALOG_EPOCH_SETTING)?
            && !epoch.is_empty()
        {
            return Ok(epoch);
        }
        self.rotate_companion_catalog_epoch()
    }

    /// Starts a new catalog epoch, so every client takes a full catalog next.
    pub fn rotate_companion_catalog_epoch(&self) -> Result<String, LibraryError> {
        let epoch = uuid::Uuid::new_v4().simple().to_string();
        self.set_setting(CATALOG_EPOCH_SETTING, &epoch)?;
        Ok(epoch)
    }

    /// Leaves a gap in the IDs of new tracks and Vibes. After a backup is
    /// restored, IDs handed out since the backup would be handed out again, and
    /// a phone's queued edit could reach a different track or Vibe.
    pub fn skip_reused_ids(&self) -> Result<(), LibraryError> {
        const GAP: i64 = 1_000_000;
        let tx = self.write_tx()?;
        for table in ["track_id_high_water", "vibe_id_high_water"] {
            tx.execute(&format!("UPDATE {table} SET high = high + ?1"), [GAP])?;
        }
        tx.commit()
    }

    /// The newest edit queued for `host_id`, as its place in the queue. Cheap
    /// enough to ask between tracks of a catalog import.
    pub fn companion_outbox_head(&self, host_id: &str) -> Result<i64, LibraryError> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM companion_outbox WHERE host_id = ?1",
            [host_id],
            |row| row.get(0),
        )?)
    }

    /// Track IDs on `host_id` (the host's own IDs) that have a queued edit not
    /// yet sent. A catalog import leaves their Vibes, overrides, and review
    /// alone, so it does not undo an edit that is still on its way.
    pub fn companion_pending_track_ids(
        &self,
        host_id: &str,
    ) -> Result<std::collections::HashSet<i64>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT remote_track_id FROM companion_outbox \
             WHERE host_id = ?1 AND remote_track_id IS NOT NULL",
        )?;
        let rows = stmt.query_map([host_id], |row| row.get::<_, i64>(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Keeps an edit the host turned down, with the reason it gave.
    pub fn record_rejected_companion_op(
        &self,
        host_id: &str,
        entry: &CompanionOutboxEntry,
        reason: &str,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO companion_rejected_ops \
             (host_id, op_id, kind, payload, reason, created_at, rejected_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                host_id,
                entry.op_id,
                entry.kind,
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
        let mut stmt = self.conn.prepare(
            "SELECT id, host_id, kind, payload, reason, created_at, rejected_at \
             FROM companion_rejected_ops ORDER BY rejected_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CompanionRejectedOp {
                id: row.get(0)?,
                host_id: row.get(1)?,
                kind: row.get(2)?,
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
        Ok(self.conn.execute(
            "DELETE FROM companion_rejected_ops WHERE rejected_at < ?1",
            [before],
        )?)
    }

    /// Dismisses one rejected edit from the list.
    pub fn delete_rejected_companion_op(&self, id: i64) -> Result<bool, LibraryError> {
        Ok(self
            .conn
            .execute("DELETE FROM companion_rejected_ops WHERE id = ?1", [id])?
            > 0)
    }

    /// Runs `read` against one consistent snapshot of the database: a write
    /// that lands meanwhile, from another connection, is not seen partway.
    /// `read` must only read.
    pub fn read_snapshot<T, E: From<LibraryError>>(
        &self,
        read: impl FnOnce(&Self) -> Result<T, E>,
    ) -> Result<T, E> {
        self.conn
            .execute_batch("BEGIN")
            .map_err(LibraryError::from)?;
        let result = read(self);
        let _ = self.conn.execute_batch("ROLLBACK");
        result
    }

    /// Changes where a paired desktop is reached, such as after its router
    /// gave it a new address. Everything else about the pairing stays.
    pub fn update_companion_host_address(
        &self,
        host_id: &str,
        base_url: &str,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "UPDATE companion_hosts SET base_url = ?2 WHERE host_id = ?1",
            params![host_id, base_url],
        )?;
        Ok(())
    }

    pub fn update_companion_host_prefs(
        &self,
        host_id: &str,
        audio_quality: CompanionAudioQuality,
        cache_limit_mb: u64,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "UPDATE companion_hosts SET audio_quality = ?2, cache_limit_mb = ?3 \
             WHERE host_id = ?1",
            params![host_id, audio_quality.as_str(), cache_limit_mb],
        )?;
        Ok(())
    }

    /// Removes a paired desktop host and all of its companion track rows.
    pub fn delete_companion_host(&self, host_id: &str) -> Result<bool, LibraryError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM tracks WHERE id IN (SELECT track_id FROM companion_tracks WHERE host_id = ?1)",
            [host_id],
        )?;
        let deleted = tx.execute("DELETE FROM companion_hosts WHERE host_id = ?1", [host_id])?;
        tx.commit()?;
        Ok(deleted > 0)
    }

    // --- Paired devices (desktop) ---

    pub fn insert_companion_device(
        &self,
        device_id: &str,
        name: &str,
        token_hash: &str,
    ) -> Result<CompanionDevice, LibraryError> {
        let now = now_millis();
        self.conn.execute(
            "INSERT INTO companion_devices (device_id, name, token_hash, created_at) \
             VALUES (?1, ?2, ?3, ?4)",
            params![device_id, name, token_hash, now],
        )?;
        Ok(CompanionDevice {
            device_id: device_id.to_string(),
            name: name.to_string(),
            created_at: now,
            last_seen_at: None,
            revoked_at: None,
        })
    }

    pub fn find_active_companion_device_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<CompanionDevice>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT device_id, name, created_at, last_seen_at, revoked_at \
                 FROM companion_devices \
                 WHERE token_hash = ?1 AND revoked_at IS NULL",
                [token_hash],
                |row| {
                    Ok(CompanionDevice {
                        device_id: row.get(0)?,
                        name: row.get(1)?,
                        created_at: row.get(2)?,
                        last_seen_at: row.get(3)?,
                        revoked_at: row.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn list_companion_devices(&self) -> Result<Vec<CompanionDevice>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT device_id, name, created_at, last_seen_at, revoked_at \
             FROM companion_devices ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CompanionDevice {
                device_id: row.get(0)?,
                name: row.get(1)?,
                created_at: row.get(2)?,
                last_seen_at: row.get(3)?,
                revoked_at: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Starts a pairing session, replacing any earlier one. `code` is valid
    /// until `expires_at`.
    pub fn start_companion_pairing(
        &self,
        code: &str,
        expires_at: UnixMillis,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO companion_pairing (id, code, expires_at, failed_attempts) \
             VALUES (1, ?1, ?2, 0) \
             ON CONFLICT (id) DO UPDATE SET \
                 code = excluded.code, expires_at = excluded.expires_at, failed_attempts = 0",
            params![code, expires_at],
        )?;
        Ok(())
    }

    /// Ends the pairing session, if any.
    pub fn end_companion_pairing(&self) -> Result<(), LibraryError> {
        self.conn.execute("DELETE FROM companion_pairing", [])?;
        Ok(())
    }

    /// Tries `candidate` against the pairing session. A match uses the code
    /// up. A wrong guess is counted, and the session ends after
    /// `max_attempts` of them, so a 6-digit code cannot be brute-forced. An
    /// expired session is removed. Two processes sharing the database share
    /// the count: the check and the update happen in one write transaction.
    pub fn redeem_companion_pairing(
        &self,
        candidate: &str,
        now: UnixMillis,
        max_attempts: u32,
    ) -> Result<bool, LibraryError> {
        let tx = self.write_tx()?;
        let session: Option<(String, UnixMillis, u32)> = tx
            .query_row(
                "SELECT code, expires_at, failed_attempts FROM companion_pairing WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((code, expires_at, failed)) = session else {
            return Ok(false);
        };
        let matched = now <= expires_at && code == candidate.trim();
        if matched || now > expires_at || failed + 1 >= max_attempts {
            tx.execute("DELETE FROM companion_pairing", [])?;
        } else {
            tx.execute(
                "UPDATE companion_pairing SET failed_attempts = failed_attempts + 1",
                [],
            )?;
        }
        tx.commit()?;
        Ok(matched)
    }

    pub fn touch_companion_device(&self, device_id: &str) -> Result<(), LibraryError> {
        self.conn.execute(
            "UPDATE companion_devices SET last_seen_at = ?2 WHERE device_id = ?1",
            params![device_id, now_millis()],
        )?;
        Ok(())
    }

    pub fn revoke_companion_device(&self, device_id: &str) -> Result<bool, LibraryError> {
        let updated = self.conn.execute(
            "UPDATE companion_devices SET revoked_at = ?2 \
             WHERE device_id = ?1 AND revoked_at IS NULL",
            params![device_id, now_millis()],
        )?;
        Ok(updated > 0)
    }

    // --- Companion track mapping & audio cache (mobile) ---

    pub fn upsert_companion_track(
        &self,
        track_id: TrackId,
        host_id: &str,
        remote_track_id: i64,
        remote_audio_hash: Option<&str>,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO companion_tracks (track_id, host_id, remote_track_id, remote_audio_hash) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (track_id) DO UPDATE SET \
                remote_audio_hash = excluded.remote_audio_hash",
            params![track_id.0, host_id, remote_track_id, remote_audio_hash],
        )?;
        Ok(())
    }

    pub fn companion_track_by_local_id(
        &self,
        track_id: TrackId,
    ) -> Result<Option<CompanionTrack>, LibraryError> {
        Ok(self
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
        host_id: &str,
        remote_track_id: i64,
    ) -> Result<Option<CompanionTrack>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT track_id, host_id, remote_track_id, remote_audio_hash, \
                        cache_path, cache_quality, cache_bytes, last_played_at, remote_waveform_at, \
                        remote_music_map_at, music_map_fetched_at \
                 FROM companion_tracks WHERE host_id = ?1 AND remote_track_id = ?2",
                params![host_id, remote_track_id],
                decode_companion_track,
            )
            .optional()?)
    }

    /// Removes records absent from a complete host catalog, returning only
    /// the cache paths whose records were deleted. The caller handles files
    /// after its outer transaction commits.
    pub fn forget_absent_companion_tracks(
        &self,
        host_id: &str,
        present: &HashSet<i64>,
    ) -> Result<(usize, Vec<PathBuf>), LibraryError> {
        let tx = self.write_tx()?;
        let prefix = format!("companion://{host_id}/");
        let removed = {
            let mut stmt = tx.prepare(
                "SELECT c.track_id, c.remote_track_id, c.cache_path FROM companion_tracks c
                 JOIN tracks t ON t.id = c.track_id
                 WHERE c.host_id = ?1 AND substr(t.path, 1, length(?2)) = ?2",
            )?;
            let rows = stmt.query_map(params![host_id, prefix], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|(_, remote, _)| !present.contains(remote))
                .collect::<Vec<_>>()
        };
        if !removed.is_empty() {
            self.backup_before_bulk_edit()?;
            let mut delete = tx.prepare("DELETE FROM tracks WHERE id = ?1")?;
            for (track, _, _) in &removed {
                delete.execute([track])?;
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
        self.conn.execute(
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
        self.conn.execute(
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
        self.conn.execute(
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
        self.conn.execute(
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
        self.conn.execute(
            "UPDATE companion_tracks \
             SET cache_path = ?2, cache_quality = ?3, cache_bytes = ?4 \
             WHERE track_id = ?1",
            params![track_id.0, path_str, quality_str, cache_bytes],
        )?;
        Ok(())
    }

    pub fn touch_companion_track_played(&self, track_id: TrackId) -> Result<(), LibraryError> {
        self.conn.execute(
            "UPDATE companion_tracks SET last_played_at = ?2 WHERE track_id = ?1",
            params![track_id.0, now_millis()],
        )?;
        Ok(())
    }

    pub fn companion_cache_total_bytes(&self, host_id: &str) -> Result<u64, LibraryError> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(SUM(cache_bytes), 0) FROM companion_tracks \
             WHERE host_id = ?1 AND cache_path IS NOT NULL",
            [host_id],
            |row| row.get::<_, u64>(0),
        )?)
    }

    /// Every track from `host_id` recorded as having cached audio.
    pub fn companion_cached_tracks(
        &self,
        host_id: &str,
    ) -> Result<Vec<CompanionTrack>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT track_id, host_id, remote_track_id, remote_audio_hash, \
                    cache_path, cache_quality, cache_bytes, last_played_at, remote_waveform_at, \
                        remote_music_map_at, music_map_fetched_at \
             FROM companion_tracks WHERE host_id = ?1 AND cache_path IS NOT NULL",
        )?;
        let rows = stmt.query_map([host_id], decode_companion_track)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Cached tracks for `host_id` that do not belong to any pinned Vibe,
    /// ordered least-recently-played first for LRU eviction.
    pub fn companion_cache_eviction_candidates(
        &self,
        host_id: &str,
    ) -> Result<Vec<CompanionTrack>, LibraryError> {
        let mut stmt = self.conn.prepare(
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
        let rows = stmt.query_map([host_id], decode_companion_track)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // --- Vibe mapping (mobile) ---

    /// The local Vibe for each desktop Vibe of `host_id` seen in the last sync.
    pub fn companion_vibe_map(&self, host_id: &str) -> Result<HashMap<i64, VibeId>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT remote_vibe_id, vibe_id FROM companion_vibes WHERE host_id = ?1")?;
        let rows = stmt.query_map([host_id], |row| Ok((row.get(0)?, VibeId(row.get(1)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Whether `vibe` is also a Vibe of a paired host other than `host_id`.
    pub fn vibe_is_on_another_host(
        &self,
        vibe: VibeId,
        host_id: &str,
    ) -> Result<bool, LibraryError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM companion_vibes WHERE vibe_id = ?1 AND host_id <> ?2)",
            params![vibe.0, host_id],
            |row| row.get(0),
        )?)
    }

    /// Replaces the desktop-to-local Vibe mapping of `host_id`.
    pub fn replace_companion_vibe_map(
        &self,
        host_id: &str,
        pairs: &HashMap<i64, VibeId>,
    ) -> Result<(), LibraryError> {
        let tx = self.write_tx()?;
        tx.execute("DELETE FROM companion_vibes WHERE host_id = ?1", [host_id])?;
        for (remote_id, vibe) in pairs {
            tx.execute(
                "INSERT OR REPLACE INTO companion_vibes (vibe_id, host_id, remote_vibe_id) \
                 VALUES (?1, ?2, ?3)",
                params![vibe.0, host_id, remote_id],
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
        host_id: &str,
    ) -> Result<bool, LibraryError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS ( \
                 SELECT 1 FROM vibes root \
                 JOIN vibes v ON v.id = root.id \
                    OR substr(v.slug, 1, length(root.slug) + 1) = root.slug || '/' \
                 JOIN track_vibes tv ON tv.vibe_id = v.id \
                 LEFT JOIN companion_tracks ct \
                    ON ct.track_id = tv.track_id AND ct.host_id = ?2 \
                 WHERE root.id = ?1 AND ct.track_id IS NULL)",
            params![vibe.0, host_id],
            |row| row.get(0),
        )?)
    }

    // --- Offline Vibe pins (mobile) ---

    pub fn pin_companion_vibe(&self, host_id: &str, vibe_slug: &str) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO companion_pinned_vibes (host_id, vibe_slug, pinned_at) \
             VALUES (?1, ?2, ?3) \
             ON CONFLICT (host_id, vibe_slug) DO NOTHING",
            params![host_id, vibe_slug, now_millis()],
        )?;
        Ok(())
    }

    pub fn unpin_companion_vibe(
        &self,
        host_id: &str,
        vibe_slug: &str,
    ) -> Result<bool, LibraryError> {
        let deleted = self.conn.execute(
            "DELETE FROM companion_pinned_vibes WHERE host_id = ?1 AND vibe_slug = ?2",
            params![host_id, vibe_slug],
        )?;
        Ok(deleted > 0)
    }

    pub fn list_pinned_companion_vibes(
        &self,
        host_id: &str,
    ) -> Result<Vec<CompanionPinnedVibe>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT host_id, vibe_slug, pinned_at \
             FROM companion_pinned_vibes \
             WHERE host_id = ?1 ORDER BY vibe_slug ASC",
        )?;
        let rows = stmt.query_map([host_id], |row| {
            Ok(CompanionPinnedVibe {
                host_id: row.get(0)?,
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
        host_id: &str,
        desired_quality: CompanionAudioQuality,
    ) -> Result<Vec<CompanionTrack>, LibraryError> {
        let mut stmt = self.conn.prepare(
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
            params![host_id, desired_quality.as_str()],
            decode_companion_track,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Tracks in a pinned Vibe whose desktop has a track map this phone
    /// hasn't fetched, so they can be fetched for offline use.
    pub fn pinned_tracks_needing_music_map(
        &self,
        host_id: &str,
    ) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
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
        let rows = stmt.query_map([host_id], |row| Ok(TrackId(row.get(0)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // --- Mutation outbox (mobile) & applied ops dedup (desktop) ---

    pub fn enqueue_companion_op(
        &self,
        op_id: &str,
        host_id: &str,
        kind: &str,
        remote_track_id: Option<i64>,
        payload: &str,
    ) -> Result<i64, LibraryError> {
        let steady = SteadyTime::now();
        self.conn.execute(
            "INSERT INTO companion_outbox \
             (op_id, host_id, kind, remote_track_id, payload, created_at, boot_id, since_boot_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                op_id,
                host_id,
                kind,
                remote_track_id,
                payload,
                now_millis(),
                steady.as_ref().map(|time| &time.boot_id),
                steady.as_ref().map(|time| time.since_boot_ms),
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Like [`Self::enqueue_companion_op`], but records an explicit wall-clock
    /// timestamp with no monotonic boot offset so callers (and tests) can place
    /// an edit at a known time.
    pub fn enqueue_companion_op_at(
        &self,
        op_id: &str,
        host_id: &str,
        kind: &str,
        remote_track_id: Option<i64>,
        payload: &str,
        created_at: i64,
    ) -> Result<i64, LibraryError> {
        self.conn.execute(
            "INSERT INTO companion_outbox \
             (op_id, host_id, kind, remote_track_id, payload, created_at, boot_id, since_boot_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL)",
            params![op_id, host_id, kind, remote_track_id, payload, created_at],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_companion_outbox(
        &self,
        host_id: &str,
    ) -> Result<Vec<CompanionOutboxEntry>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, op_id, host_id, kind, payload, created_at, boot_id, since_boot_ms \
             FROM companion_outbox WHERE host_id = ?1 ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map([host_id], |row| {
            Ok(CompanionOutboxEntry {
                seq: row.get(0)?,
                op_id: row.get(1)?,
                host_id: row.get(2)?,
                kind: row.get(3)?,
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

    pub fn delete_companion_outbox_ops(&self, op_ids: &[String]) -> Result<usize, LibraryError> {
        // A savepoint inside [`Self::transaction`], so a caller can settle the
        // queue and record why in one step.
        let tx = self.write_tx()?;
        let mut deleted = 0usize;
        for op_id in op_ids {
            deleted += tx.execute("DELETE FROM companion_outbox WHERE op_id = ?1", [op_id])?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    pub fn companion_outbox_count(&self, host_id: &str) -> Result<u64, LibraryError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM companion_outbox WHERE host_id = ?1",
            [host_id],
            |row| row.get::<_, u64>(0),
        )?)
    }

    pub fn has_applied_companion_op(&self, op_id: &str) -> Result<bool, LibraryError> {
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM companion_applied_ops WHERE op_id = ?1",
                [op_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(exists.is_some())
    }

    pub fn record_applied_companion_op(
        &self,
        op_id: &str,
        device_id: &str,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO companion_applied_ops (op_id, device_id, applied_at) \
             VALUES (?1, ?2, ?3)",
            params![op_id, device_id, now_millis()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ScannedTrack;
    use overtone_model::{AudioFormat, AudioProperties, TrackTags, VibePath};

    fn insert_dummy_track(lib: &mut Library, path: &str) -> TrackId {
        let scanned = ScannedTrack {
            path: path.to_string(),
            file_size: 1024,
            modified_at: 1000,
            audio_hash: Some("blake3-payload-v1:abc".to_string()),
            properties: AudioProperties {
                format: Some(AudioFormat::Flac),
                sample_rate_hz: Some(44_100),
                bit_depth: Some(16),
                channels: Some(2),
                bitrate_kbps: None,
                duration_ms: Some(180_000),
            },
            tags: TrackTags::default(),
            embedded: overtone_model::EmbeddedKeyBpm::default(),
        };
        lib.upsert_scanned(&scanned).expect("upsert").0
    }

    #[test]
    fn host_device_outbox_and_eviction_roundtrip() {
        let mut lib = Library::open_in_memory().expect("open");

        let host = lib
            .upsert_companion_host("host-1", "MacBook Air", "http://192.168.1.10:4242", "tok")
            .expect("upsert host");
        assert_eq!(host.audio_quality, CompanionAudioQuality::Original);
        assert_eq!(host.cache_limit_mb, 4096);

        lib.update_companion_host_prefs("host-1", CompanionAudioQuality::Aac256, 2048)
            .expect("prefs");
        lib.update_companion_host_sync("host-1", 42).expect("sync");
        let updated = lib.companion_host("host-1").expect("get").expect("some");
        assert_eq!(updated.last_rev, 42);
        assert_eq!(updated.audio_quality, CompanionAudioQuality::Aac256);
        assert_eq!(updated.cache_limit_mb, 2048);

        let dev = lib
            .insert_companion_device("dev-1", "Galaxy S25", "sha256:deadbeef")
            .expect("insert dev");
        assert!(dev.revoked_at.is_none());
        assert!(
            lib.find_active_companion_device_by_token_hash("sha256:deadbeef")
                .expect("find")
                .is_some()
        );
        assert!(lib.revoke_companion_device("dev-1").expect("revoke"));
        assert!(
            lib.find_active_companion_device_by_token_hash("sha256:deadbeef")
                .expect("find revoked")
                .is_none()
        );

        let t1 = insert_dummy_track(&mut lib, "companion://host-1/10");
        let t2 = insert_dummy_track(&mut lib, "companion://host-1/20");
        lib.upsert_companion_track(t1, "host-1", 10, Some("hash-10"))
            .expect("map t1");
        lib.upsert_companion_track(t2, "host-1", 20, Some("hash-20"))
            .expect("map t2");
        lib.update_companion_track_cache(
            t1,
            Some(Path::new("/cache/10.m4a")),
            Some(CompanionAudioQuality::Aac256),
            5_000,
        )
        .expect("cache t1");
        lib.update_companion_track_cache(
            t2,
            Some(Path::new("/cache/20.m4a")),
            Some(CompanionAudioQuality::Aac256),
            7_000,
        )
        .expect("cache t2");
        assert_eq!(
            lib.companion_cache_total_bytes("host-1").expect("sum"),
            12_000
        );

        let vibe = lib
            .create_vibe(&VibePath::parse("Peak Time").expect("path"))
            .expect("vibe");
        lib.assign_vibe(&[t1], vibe.id).expect("assign");
        lib.pin_companion_vibe("host-1", &vibe.path.slug())
            .expect("pin");

        // t1 is pinned, so only t2 should appear as an eviction candidate.
        let candidates = lib
            .companion_cache_eviction_candidates("host-1")
            .expect("candidates");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].track_id, t2);

        // Outbox + applied ops dedup.
        lib.enqueue_companion_op("op-1", "host-1", "set_review", Some(10), "{}")
            .expect("enqueue");
        lib.enqueue_companion_op("op-2", "host-1", "vibe_create", None, "{}")
            .expect("enqueue global");
        assert_eq!(lib.companion_outbox_count("host-1").expect("count"), 2);
        assert_eq!(
            lib.companion_pending_track_ids("host-1").expect("pending"),
            HashSet::from([10])
        );
        let ops = lib.list_companion_outbox("host-1").expect("list");
        assert_eq!(ops[0].op_id, "op-1");
        assert_eq!(
            lib.delete_companion_outbox_ops(&["op-1".to_string(), "op-2".to_string()])
                .expect("delete"),
            2
        );
        assert!(!lib.has_applied_companion_op("op-1").expect("not applied"));
        lib.record_applied_companion_op("op-1", "dev-1")
            .expect("record");
        assert!(lib.has_applied_companion_op("op-1").expect("applied"));
    }

    /// Runs `write` and asserts the catalog revision went up.
    fn assert_bumps(lib: &mut Library, what: &str, write: impl FnOnce(&mut Library)) {
        let before = lib.companion_server_rev().expect("rev");
        write(lib);
        assert!(
            lib.companion_server_rev().expect("rev") > before,
            "{what} must raise the catalog revision"
        );
    }

    #[test]
    fn every_kind_of_catalog_change_raises_the_revision() {
        let mut lib = Library::open_in_memory().expect("open");
        let mut track = TrackId(0);
        assert_bumps(&mut lib, "a scanned track", |lib| {
            track = insert_dummy_track(lib, "/m/a.flac");
        });
        assert_bumps(&mut lib, "a missing file", |lib| {
            lib.set_missing(&[track], Some(5)).expect("missing");
        });
        assert_bumps(&mut lib, "an analyzed key", |lib| {
            let analyzer = crate::Analyzer {
                algorithm: "test",
                version: 1,
            };
            let row = crate::Analyzed {
                track_id: track,
                value: Some("Am".to_string()),
                audio_hash: None,
            };
            lib.save_analyzed_keys(analyzer, &[row]).expect("key");
        });
        assert_bumps(&mut lib, "a waveform", |lib| {
            lib.save_waveform(track, 1, &[1, 2, 3]).expect("waveform");
        });
        assert_bumps(&mut lib, "a track map", |lib| {
            let map = crate::StoredMusicMap {
                algorithm: "apple-music-understanding".into(),
                version: 1,
                os_build: String::new(),
                audio_hash: None,
                data: b"{}".to_vec(),
                summary: None,
                analyzed_at: 0,
            };
            lib.save_music_map(track, &map).expect("map");
        });
        assert_bumps(&mut lib, "an accepted suggestion", |lib| {
            let suggestion = overtone_model::NewSuggestion {
                field: overtone_model::MetadataField::Year,
                value: "2015".to_string(),
                provider: "test".to_string(),
                provider_ref: None,
                confidence: None,
            };
            lib.add_suggestions(track, &[suggestion]).expect("add");
            let id = lib.suggestions(Some(track), None).expect("list")[0].id;
            lib.accept_suggestion(id, true).expect("accept");
        });
        assert_bumps(&mut lib, "a Vibe", |lib| {
            let vibe = lib
                .create_vibe(&"Dubs".parse().expect("path"))
                .expect("vibe");
            lib.assign_vibe(&[track], vibe.id).expect("assign");
        });
        assert_bumps(&mut lib, "a forgotten track", |lib| {
            lib.forget_track(track).expect("forget");
        });

        let before = lib.companion_server_rev().expect("rev");
        lib.set_setting("theme", &"dark").expect("setting");
        assert_eq!(lib.companion_server_rev().expect("rev"), before);
    }

    #[test]
    fn pending_work_leaves_out_tracks_whose_files_are_on_the_desktop() {
        let mut lib = Library::open_in_memory().expect("open");
        lib.upsert_companion_host("h", "Mac", "http://mac", "tok")
            .expect("host");
        let local = insert_dummy_track(&mut lib, "/m/a.flac");
        let remote = insert_dummy_track(&mut lib, "companion://h/1/b.flac");
        lib.upsert_companion_track(remote, "h", 1, None)
            .expect("map");
        let analyzer = crate::Analyzer {
            algorithm: "test",
            version: 1,
        };
        let map = crate::MapVersion {
            algorithm: "test",
            version: 1,
        };
        for pending in [
            lib.tracks_needing_analysis(1),
            lib.tracks_needing_key_analysis(analyzer),
            lib.tracks_needing_integrity_check(),
            lib.tracks_needing_import_check(1),
            lib.tracks_needing_music_map(map),
            lib.tracks_needing_lookup("test"),
        ] {
            assert_eq!(pending.expect("query"), [local]);
        }
    }

    #[test]
    fn pins_follow_renames_and_deletes() {
        let lib = Library::open_in_memory().expect("open");
        lib.upsert_companion_host("h", "Mac", "http://mac", "tok")
            .expect("host");
        let dubs = lib.create_vibe(&"Dubs".parse().expect("path")).expect("a");
        lib.create_vibe(&"Dubs/Deep".parse().expect("path"))
            .expect("b");
        lib.pin_companion_vibe("h", "dubs").expect("pin");
        lib.pin_companion_vibe("h", "dubs/deep").expect("pin");

        lib.rename_vibe(dubs.id, &"Rollers".parse().expect("path"))
            .expect("rename");
        let pins = |lib: &Library| -> Vec<String> {
            lib.list_pinned_companion_vibes("h")
                .expect("pins")
                .into_iter()
                .map(|p| p.vibe_slug)
                .collect()
        };
        assert_eq!(pins(&lib), ["rollers", "rollers/deep"]);

        lib.delete_vibe(dubs.id).expect("delete");
        assert!(pins(&lib).is_empty());
    }

    const NOW: UnixMillis = 1_000_000;

    #[test]
    fn a_pairing_code_works_once() {
        let lib = Library::open_in_memory().expect("open");
        assert!(
            !lib.redeem_companion_pairing("123456", NOW, 5)
                .expect("none")
        );
        lib.start_companion_pairing("123456", NOW + 1000)
            .expect("start");
        assert!(
            lib.redeem_companion_pairing(" 123456 ", NOW, 5)
                .expect("ok")
        );
        assert!(
            !lib.redeem_companion_pairing("123456", NOW, 5)
                .expect("used")
        );
    }

    #[test]
    fn five_wrong_guesses_withdraw_the_code() {
        let lib = Library::open_in_memory().expect("open");
        lib.start_companion_pairing("123456", NOW + 1000)
            .expect("start");
        for _ in 0..4 {
            assert!(
                !lib.redeem_companion_pairing("000000", NOW, 5)
                    .expect("wrong")
            );
        }
        assert!(
            lib.redeem_companion_pairing("123456", NOW, 5)
                .expect("4 wrong, then right")
        );

        lib.start_companion_pairing("123456", NOW + 1000)
            .expect("start");
        for _ in 0..5 {
            assert!(
                !lib.redeem_companion_pairing("000000", NOW, 5)
                    .expect("wrong")
            );
        }
        assert!(
            !lib.redeem_companion_pairing("123456", NOW, 5)
                .expect("locked out"),
            "the right code no longer works after five wrong guesses"
        );
    }

    #[test]
    fn an_expired_code_fails_and_a_new_session_starts_fresh() {
        let lib = Library::open_in_memory().expect("open");
        lib.start_companion_pairing("123456", NOW).expect("start");
        assert!(
            !lib.redeem_companion_pairing("123456", NOW + 1, 5)
                .expect("expired")
        );
        assert!(
            !lib.redeem_companion_pairing("123456", NOW, 5)
                .expect("removed")
        );

        lib.start_companion_pairing("111111", NOW + 1000)
            .expect("start");
        for _ in 0..3 {
            lib.redeem_companion_pairing("000000", NOW, 5)
                .expect("wrong");
        }
        // Starting again replaces the code and resets the count.
        lib.start_companion_pairing("222222", NOW + 1000)
            .expect("restart");
        assert!(
            !lib.redeem_companion_pairing("111111", NOW, 5)
                .expect("old code")
        );
        assert!(
            lib.redeem_companion_pairing("222222", NOW, 5)
                .expect("new code")
        );
    }

    #[test]
    fn two_connections_share_one_pairing_session_and_one_guess_count() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("library.sqlite");
        let cli = Library::open(&path).expect("cli");
        let server = Library::open(&path).expect("server");
        cli.start_companion_pairing("123456", NOW + 1000)
            .expect("start");

        // Guesses made through either connection count against the same five.
        for attempt in 0..5 {
            let lib = if attempt % 2 == 0 { &server } else { &cli };
            assert!(
                !lib.redeem_companion_pairing("000000", NOW, 5)
                    .expect("wrong")
            );
        }
        assert!(
            !server
                .redeem_companion_pairing("123456", NOW, 5)
                .expect("locked")
        );

        cli.start_companion_pairing("654321", NOW + 1000)
            .expect("start");
        assert!(
            server
                .redeem_companion_pairing("654321", NOW, 5)
                .expect("seen by the server")
        );
        assert!(
            !cli.redeem_companion_pairing("654321", NOW, 5)
                .expect("single use")
        );
    }
}
