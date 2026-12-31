//! Desktop and home-server companion persistence: catalog revisions, epochs,
//! pairing sessions, paired devices, and applied-op deduplication.

use overtone_model::{DeviceId, OpId, UnixMillis};
use rusqlite::{OptionalExtension, params};

use super::CompanionDevice;
use crate::{Library, LibraryError, now_millis};

/// Library setting holding the catalog epoch (see
/// [`CompanionServerRepo::companion_catalog_epoch`]).
const CATALOG_EPOCH_SETTING: &str = "companion_catalog_epoch";

/// Borrowed repository view for desktop/home-server companion persistence.
#[derive(Clone, Copy)]
pub struct CompanionServerRepo<'a> {
    library: &'a Library,
}

impl<'a> CompanionServerRepo<'a> {
    pub(crate) fn new(library: &'a Library) -> Self {
        Self { library }
    }

    // --- Server revision counter & catalog epoch ---

    /// Returns the companion catalog revision on this desktop host. Database
    /// triggers raise it on every write to a table the catalog is built from
    /// (see `0018_companion_revision.sql`), so nothing bumps it by hand.
    pub fn companion_server_rev(&self) -> Result<u64, LibraryError> {
        Ok(self
            .library
            .conn
            .query_row("SELECT rev FROM companion_revision", [], |row| row.get(0))?)
    }

    /// Names this database's history of catalog revisions, created on first
    /// use. Revision numbers only compare within one epoch, so a restored
    /// backup or a new database needs a new one (see
    /// [`Self::rotate_companion_catalog_epoch`]).
    pub fn companion_catalog_epoch(&self) -> Result<String, LibraryError> {
        if let Some(epoch) = self.library.setting::<String>(CATALOG_EPOCH_SETTING)?
            && !epoch.is_empty()
        {
            return Ok(epoch);
        }
        self.rotate_companion_catalog_epoch()
    }

    /// Starts a new catalog epoch, so every client takes a full catalog next.
    pub fn rotate_companion_catalog_epoch(&self) -> Result<String, LibraryError> {
        let epoch = uuid::Uuid::new_v4().simple().to_string();
        self.library.set_setting(CATALOG_EPOCH_SETTING, &epoch)?;
        Ok(epoch)
    }

    /// Leaves a gap in the IDs of new tracks and Vibes. After a backup is
    /// restored, IDs handed out since the backup would be handed out again, and
    /// a phone's queued edit could reach a different track or Vibe.
    pub fn skip_reused_ids(&self) -> Result<(), LibraryError> {
        const GAP: i64 = 1_000_000;
        let tx = self.library.write_tx()?;
        for table in ["track_id_high_water", "vibe_id_high_water"] {
            tx.execute(&format!("UPDATE {table} SET high = high + ?1"), [GAP])?;
        }
        tx.commit()
    }

    // --- Paired devices & pairing sessions ---

    pub fn insert_companion_device(
        &self,
        device_id: &DeviceId,
        name: &str,
        token_hash: &str,
    ) -> Result<CompanionDevice, LibraryError> {
        let now = now_millis();
        self.library.conn.execute(
            "INSERT INTO companion_devices (device_id, name, token_hash, created_at) \
             VALUES (?1, ?2, ?3, ?4)",
            params![device_id.as_str(), name, token_hash, now],
        )?;
        Ok(CompanionDevice {
            device_id: device_id.clone(),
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
            .library
            .conn
            .query_row(
                "SELECT device_id, name, created_at, last_seen_at, revoked_at \
                 FROM companion_devices \
                 WHERE token_hash = ?1 AND revoked_at IS NULL",
                [token_hash],
                |row| {
                    Ok(CompanionDevice {
                        device_id: DeviceId::new(row.get::<_, String>(0)?),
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
        let mut stmt = self.library.conn.prepare(
            "SELECT device_id, name, created_at, last_seen_at, revoked_at \
             FROM companion_devices ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CompanionDevice {
                device_id: DeviceId::new(row.get::<_, String>(0)?),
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
        self.library.conn.execute(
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
        self.library
            .conn
            .execute("DELETE FROM companion_pairing", [])?;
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
        let tx = self.library.write_tx()?;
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

    pub fn touch_companion_device(&self, device_id: &DeviceId) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "UPDATE companion_devices SET last_seen_at = ?2 WHERE device_id = ?1",
            params![device_id.as_str(), now_millis()],
        )?;
        Ok(())
    }

    pub fn revoke_companion_device(&self, device_id: &DeviceId) -> Result<bool, LibraryError> {
        let updated = self.library.conn.execute(
            "UPDATE companion_devices SET revoked_at = ?2 \
             WHERE device_id = ?1 AND revoked_at IS NULL",
            params![device_id.as_str(), now_millis()],
        )?;
        Ok(updated > 0)
    }

    // --- Applied ops deduplication ---

    pub fn has_applied_companion_op(&self, op_id: &OpId) -> Result<bool, LibraryError> {
        let exists: Option<i64> = self
            .library
            .conn
            .query_row(
                "SELECT 1 FROM companion_applied_ops WHERE op_id = ?1",
                [op_id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(exists.is_some())
    }

    pub fn record_applied_companion_op(
        &self,
        op_id: &OpId,
        device_id: &DeviceId,
    ) -> Result<(), LibraryError> {
        self.library.conn.execute(
            "INSERT OR IGNORE INTO companion_applied_ops (op_id, device_id, applied_at) \
             VALUES (?1, ?2, ?3)",
            params![op_id.as_str(), device_id.as_str(), now_millis()],
        )?;
        Ok(())
    }
}

impl Library {
    pub fn companion_server_rev(&self) -> Result<u64, LibraryError> {
        self.companion_server().companion_server_rev()
    }

    pub fn companion_catalog_epoch(&self) -> Result<String, LibraryError> {
        self.companion_server().companion_catalog_epoch()
    }

    pub fn rotate_companion_catalog_epoch(&self) -> Result<String, LibraryError> {
        self.companion_server().rotate_companion_catalog_epoch()
    }

    pub fn skip_reused_ids(&self) -> Result<(), LibraryError> {
        self.companion_server().skip_reused_ids()
    }

    pub fn insert_companion_device(
        &self,
        device_id: &DeviceId,
        name: &str,
        token_hash: &str,
    ) -> Result<CompanionDevice, LibraryError> {
        self.companion_server()
            .insert_companion_device(device_id, name, token_hash)
    }

    pub fn find_active_companion_device_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<CompanionDevice>, LibraryError> {
        self.companion_server()
            .find_active_companion_device_by_token_hash(token_hash)
    }

    pub fn list_companion_devices(&self) -> Result<Vec<CompanionDevice>, LibraryError> {
        self.companion_server().list_companion_devices()
    }

    pub fn start_companion_pairing(
        &self,
        code: &str,
        expires_at: UnixMillis,
    ) -> Result<(), LibraryError> {
        self.companion_server()
            .start_companion_pairing(code, expires_at)
    }

    pub fn end_companion_pairing(&self) -> Result<(), LibraryError> {
        self.companion_server().end_companion_pairing()
    }

    pub fn redeem_companion_pairing(
        &self,
        candidate: &str,
        now: UnixMillis,
        max_attempts: u32,
    ) -> Result<bool, LibraryError> {
        self.companion_server()
            .redeem_companion_pairing(candidate, now, max_attempts)
    }

    pub fn touch_companion_device(&self, device_id: &DeviceId) -> Result<(), LibraryError> {
        self.companion_server().touch_companion_device(device_id)
    }

    pub fn revoke_companion_device(&self, device_id: &DeviceId) -> Result<bool, LibraryError> {
        self.companion_server().revoke_companion_device(device_id)
    }

    pub fn has_applied_companion_op(&self, op_id: &OpId) -> Result<bool, LibraryError> {
        self.companion_server().has_applied_companion_op(op_id)
    }

    pub fn record_applied_companion_op(
        &self,
        op_id: &OpId,
        device_id: &DeviceId,
    ) -> Result<(), LibraryError> {
        self.companion_server()
            .record_applied_companion_op(op_id, device_id)
    }
}
