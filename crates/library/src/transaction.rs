//! Write and read transactions that can contain each other.
//!
//! Library functions that write more than one row open their own transaction,
//! and SQLite transactions don't nest. Inside [`Library::transaction`] those
//! become savepoints, so a caller can read, decide, and write through several
//! functions as one step that no other process can get in between.
//!
//! [`ReadTx`] and [`Library::read_snapshot`] hold a deferred read transaction
//! (or a savepoint when already inside a transaction) and roll it back on
//! drop, so even an unwind from a panic leaves the connection clean.

use std::ops::Deref;

use rusqlite::Connection;

use crate::{Library, LibraryError};

/// A write transaction, or a savepoint when one is open already. Dropping it
/// without [`Self::commit`] undoes its writes.
pub(crate) struct WriteTx<'a> {
    library: &'a Library,
    nested: bool,
    had_backup: bool,
    open: bool,
}

impl<'a> WriteTx<'a> {
    fn begin(library: &'a Library) -> Result<Self, LibraryError> {
        let nested = !library.conn.is_autocommit();
        // The write lock is taken at the start, so what is read inside can't
        // change before it is acted on.
        library.conn.execute_batch(if nested {
            "SAVEPOINT overtone_write"
        } else {
            "BEGIN IMMEDIATE"
        })?;
        Ok(Self {
            library,
            nested,
            had_backup: library.has_pending_backup(),
            open: true,
        })
    }

    pub(crate) fn commit(mut self) -> Result<(), LibraryError> {
        self.library.conn.execute_batch(if self.nested {
            "RELEASE overtone_write"
        } else {
            "COMMIT"
        })?;
        self.open = false;
        if !self.nested {
            self.library.finish_pending_backup(true);
        }
        Ok(())
    }
}

impl Deref for WriteTx<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.library.conn
    }
}

impl Drop for WriteTx<'_> {
    fn drop(&mut self) {
        if self.open {
            let _ = self.library.conn.execute_batch(if self.nested {
                "ROLLBACK TO overtone_write; RELEASE overtone_write"
            } else {
                "ROLLBACK"
            });
            if !self.had_backup {
                self.library.finish_pending_backup(false);
            }
        }
    }
}

/// A deferred read transaction, or a savepoint when one is open already.
/// Dropping it rolls back the transaction (or releases the savepoint), so
/// callers never leak an open transaction on error or panic.
pub(crate) struct ReadTx<'a> {
    conn: &'a Connection,
    nested: bool,
}

impl<'a> ReadTx<'a> {
    pub(crate) fn begin(conn: &'a Connection) -> Result<Self, LibraryError> {
        let nested = !conn.is_autocommit();
        conn.execute_batch(if nested {
            "SAVEPOINT overtone_read"
        } else {
            "BEGIN DEFERRED"
        })?;
        Ok(Self { conn, nested })
    }
}

impl Deref for ReadTx<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.conn
    }
}

impl Drop for ReadTx<'_> {
    fn drop(&mut self) {
        let _ = self.conn.execute_batch(if self.nested {
            "ROLLBACK TO overtone_read; RELEASE overtone_read"
        } else {
            "ROLLBACK"
        });
    }
}

impl Library {
    pub(crate) fn write_tx(&self) -> Result<WriteTx<'_>, LibraryError> {
        WriteTx::begin(self)
    }

    pub(crate) fn read_tx(&self) -> Result<ReadTx<'_>, LibraryError> {
        ReadTx::begin(&self.conn)
    }

    /// Runs `write` as one step: all of it happens or, if it returns an error,
    /// none of it, and no other process writes in between. Only functions that
    /// take `&self` can be called inside.
    pub fn transaction<T, E: From<LibraryError>>(
        &self,
        write: impl FnOnce(&Self) -> Result<T, E>,
    ) -> Result<T, E> {
        let tx = self.write_tx()?;
        let value = write(self)?;
        tx.commit()?;
        Ok(value)
    }

    /// Runs `read` against one consistent snapshot of the database: a write
    /// that lands meanwhile, from another connection, is not seen partway.
    /// `read` must only read.
    pub fn read_snapshot<T, E: From<LibraryError>>(
        &self,
        read: impl FnOnce(&Self) -> Result<T, E>,
    ) -> Result<T, E> {
        let _tx = self.read_tx()?;
        read(self)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use overtone_model::{
        HostId, IntegrityCheck, MetadataField, NewSuggestion, Provider, QualityReport,
        QualityVerdict, ReviewStatus, Secret,
    };

    use super::*;
    use crate::tracks::tests::scanned;
    use crate::{AnalysisRecord, MirrorConfig};

    #[test]
    fn an_error_undoes_everything_including_finished_inner_transactions() {
        let lib = Library::open_in_memory().expect("open");
        let path = |text: &str| text.parse().expect("path");
        let kept: Result<(), LibraryError> = lib.transaction(|lib| {
            lib.create_vibe(&path("Dubs/Deep"))?;
            // A failed inner transaction undoes only itself.
            let dubs = lib.vibe_by_path(&path("Dubs"))?.expect("made above").id;
            assert!(lib.rename_vibe(dubs, &path("Dubs/Deep/No")).is_err());
            Ok(())
        });
        kept.expect("commit");
        assert_eq!(lib.vibes().expect("vibes").len(), 2);

        let undone: Result<(), LibraryError> = lib.transaction(|lib| {
            lib.create_vibe(&path("Rollers"))?;
            Err(LibraryError::VibeExists("stop".to_owned()))
        });
        assert!(undone.is_err());
        assert_eq!(lib.vibes().expect("vibes").len(), 2);
        // And the connection is usable again.
        lib.create_vibe(&path("Rollers")).expect("create");
    }

    #[test]
    fn write_methods_compose_inside_transaction_and_roll_back_on_error() {
        let lib = Library::open_in_memory().expect("open");
        lib.companion_client()
            .upsert_companion_host(
                &HostId::new("host-1"),
                "Server",
                "http://127.0.0.1:1234",
                &Secret::new("tok"),
            )
            .expect("host");

        let config = MirrorConfig {
            host_id: HostId::new("host-1"),
            root: "/tmp/mirror".to_owned(),
            all_tracks: true,
            vibe_slugs: Vec::new(),
            vibe_ids: BTreeMap::new(),
        };

        let run_writes = |lib: &Library| -> Result<(), LibraryError> {
            lib.set_setting("k1", &"v1")?;
            lib.update_setting::<Vec<String>>("k2", |v| v.push("item".to_owned()))?;
            let batch = lib.upsert_scanned_batch(&[scanned("/m/a.flac"), scanned("/m/b.flac")])?;
            let track_a = batch[0].0;
            lib.save_waveform(track_a, 1, &[1, 2, 3, 4])?;
            lib.save_analysis_batch(&[AnalysisRecord {
                track: track_a,
                report: QualityReport {
                    verdict: QualityVerdict::Pass,
                    cutoff_hz: Some(21_000.0),
                    confidence: Some(0.95),
                    reason: Some("clean".to_owned()),
                    analyzer_version: 1,
                    analyzed_at: 1,
                    review: ReviewStatus::Unreviewed,
                    reviewed_at: None,
                    spectral_verdict: None,
                    spectral_confidence: None,
                    model: None,
                    bit_depth_padded: false,
                },
                waveform: Some(vec![5, 6, 7]),
                loudness: None,
            }])?;
            lib.record_tag_original(track_a, MetadataField::Comment, Some("old"), "raw")?;
            lib.save_integrity_checks(&[IntegrityCheck {
                track_id: track_a,
                clean: true,
                edge_only: false,
                errors: Vec::new(),
                error_count: 0,
                file_modified_at: 1,
                ffmpeg_version: "7.0".to_owned(),
                checked_at: 1,
            }])?;
            lib.add_suggestions(
                track_a,
                &[NewSuggestion {
                    field: MetadataField::Label,
                    value: "Hospital".to_owned(),
                    provider: Provider::Discogs,
                    provider_ref: Some("rel/1".to_owned()),
                    confidence: Some(0.9),
                }],
            )?;
            lib.set_mirror_config(&config)?;
            Ok(())
        };

        // Rollback path: every nested write is undone when the outer transaction fails.
        let aborted: Result<(), LibraryError> = lib.transaction(|lib| {
            run_writes(lib)?;
            Err(LibraryError::VibeExists("abort".to_owned()))
        });
        assert!(aborted.is_err());
        assert_eq!(lib.setting::<String>("k1").expect("k1"), None);
        assert_eq!(lib.setting::<Vec<String>>("k2").expect("k2"), None);
        assert!(lib.tracks().expect("tracks").is_empty());
        assert!(
            lib.mirror_config(&HostId::new("host-1"))
                .expect("mirror")
                .is_none()
        );

        // Commit path: all nested writes succeed together.
        lib.transaction(run_writes).expect("commit");
        assert_eq!(
            lib.setting::<String>("k1").expect("k1").as_deref(),
            Some("v1")
        );
        assert_eq!(
            lib.setting::<Vec<String>>("k2").expect("k2"),
            Some(vec!["item".to_owned()])
        );
        let tracks = lib.tracks().expect("tracks");
        assert_eq!(tracks.len(), 2);
        assert_eq!(
            lib.waveform(tracks[0].id)
                .expect("waveform")
                .expect("saved")
                .data,
            vec![5, 6, 7]
        );
        assert_eq!(
            lib.mirror_config(&HostId::new("host-1")).expect("mirror"),
            Some(config)
        );
    }

    #[test]
    fn read_snapshot_rolls_back_on_panic_and_leaves_library_usable() {
        let lib = Library::open_in_memory().expect("open");
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _: Result<(), LibraryError> = lib.read_snapshot(|lib| {
                let _ = lib.tracks()?;
                panic!("simulated panic during read_snapshot");
            });
        }));
        assert!(panicked.is_err());
        assert!(
            lib.conn.is_autocommit(),
            "connection must return to autocommit after panic"
        );

        // Subsequent transactions and snapshots must work without SQLite errors.
        lib.transaction(|lib| -> Result<(), LibraryError> {
            lib.set_setting("after_panic", &true)?;
            // Nested read_snapshot inside an active write transaction also works.
            let seen: Option<bool> = lib.read_snapshot(|lib| lib.setting("after_panic"))?;
            assert_eq!(seen, Some(true));
            Ok(())
        })
        .expect("transaction after panic");

        let persisted: Option<bool> = lib
            .read_snapshot(|lib| lib.setting("after_panic"))
            .expect("read_snapshot after panic");
        assert_eq!(persisted, Some(true));
    }
}
