use overtone_model::{DjApp, UnixMillis};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{Library, LibraryError, now_millis};

/// One recorded sync attempt to a DJ app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SyncRun {
    pub id: i64,
    pub app: DjApp,
    /// What was synced to, such as a `_Serato_` folder.
    pub target: String,
    pub dry_run: bool,
    pub status: SyncStatus,
    pub started_at: UnixMillis,
    pub finished_at: Option<UnixMillis>,
    pub backup_path: Option<String>,
    /// JSON summary of what changed.
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SyncStatus {
    Running,
    Succeeded,
    Failed,
}

impl SyncStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            _ => return None,
        })
    }
}

fn app_str(app: DjApp) -> &'static str {
    match app {
        DjApp::Serato => "serato",
        DjApp::Rekordbox => "rekordbox",
        DjApp::Traktor => "traktor",
    }
}

fn parse_app(value: &str) -> Option<DjApp> {
    Some(match value {
        "serato" => DjApp::Serato,
        "rekordbox" => DjApp::Rekordbox,
        "traktor" => DjApp::Traktor,
        _ => return None,
    })
}

impl Library {
    /// Records the start of a sync and returns its id.
    pub fn start_sync_run(
        &self,
        app: DjApp,
        target: &str,
        dry_run: bool,
    ) -> Result<i64, LibraryError> {
        self.conn.execute(
            "INSERT INTO sync_runs (app, target, dry_run, status, started_at) \
             VALUES (?1, ?2, ?3, 'running', ?4)",
            params![app_str(app), target, dry_run, now_millis()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Records how a sync ended.
    pub fn finish_sync_run(
        &self,
        id: i64,
        status: SyncStatus,
        backup_path: Option<&str>,
        summary: Option<&str>,
    ) -> Result<(), LibraryError> {
        let updated = self.conn.execute(
            "UPDATE sync_runs SET status = ?2, finished_at = ?3, backup_path = ?4, summary = ?5 \
             WHERE id = ?1",
            params![id, status.as_str(), now_millis(), backup_path, summary],
        )?;
        if updated == 0 {
            return Err(LibraryError::NotFound {
                kind: "sync run",
                id,
            });
        }
        Ok(())
    }

    /// Records how an interrupted sync ended, once it was finished or undone.
    /// Only a run to `target` that is still marked as running changes.
    /// Returns whether one did.
    pub fn settle_sync_run(
        &self,
        id: i64,
        target: &str,
        status: SyncStatus,
        backup_path: Option<&str>,
        summary: Option<&str>,
    ) -> Result<bool, LibraryError> {
        let updated = self.conn.execute(
            "UPDATE sync_runs SET status = ?3, finished_at = ?4, backup_path = ?5, summary = ?6 \
             WHERE id = ?1 AND target = ?2 AND status = 'running'",
            params![
                id,
                target,
                status.as_str(),
                now_millis(),
                backup_path,
                summary
            ],
        )?;
        Ok(updated > 0)
    }

    /// Marks runs that never ended as failed, except those in `open`. Call it
    /// only when nothing is syncing.
    pub fn fail_unfinished_sync_runs(
        &self,
        open: &[i64],
        reason: &str,
    ) -> Result<usize, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM sync_runs WHERE status = 'running'")?;
        let running = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<i64>, _>>()?;
        let mut failed = 0;
        for id in running.into_iter().filter(|id| !open.contains(id)) {
            self.finish_sync_run(id, SyncStatus::Failed, None, Some(reason))?;
            failed += 1;
        }
        Ok(failed)
    }

    /// The run with this id, if there is one.
    pub fn sync_run(&self, id: i64) -> Result<Option<SyncRun>, LibraryError> {
        Ok(self
            .query_sync_runs("WHERE id = ?1 LIMIT 1", [id])?
            .into_iter()
            .next())
    }

    /// Every target ever written to for `app`, whether or not it worked.
    pub fn sync_run_targets(&self, app: DjApp) -> Result<Vec<String>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT target FROM sync_runs WHERE app = ?1 ORDER BY target")?;
        let targets = stmt
            .query_map([app_str(app)], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(targets)
    }

    /// Successful runs to `target` that started after the run `id`.
    pub fn count_later_sync_runs(
        &self,
        app: DjApp,
        target: &str,
        id: i64,
    ) -> Result<usize, LibraryError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM sync_runs WHERE app = ?1 AND target = ?2 AND id > ?3 \
             AND status = 'succeeded' AND dry_run = 0 AND backup_path IS NOT NULL",
            params![app_str(app), target, id],
            |row| row.get(0),
        )?)
    }

    /// The run whose backup is at `path`, if any.
    pub fn sync_run_with_backup(&self, path: &str) -> Result<Option<SyncRun>, LibraryError> {
        Ok(self
            .query_sync_runs("WHERE backup_path = ?1 ORDER BY id DESC LIMIT 1", [path])?
            .into_iter()
            .next())
    }

    /// The most recent sync runs, newest first.
    pub fn sync_runs(&self, limit: u32) -> Result<Vec<SyncRun>, LibraryError> {
        self.query_sync_runs("ORDER BY started_at DESC, id DESC LIMIT ?1", [limit])
    }

    fn query_sync_runs(
        &self,
        filter: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<SyncRun>, LibraryError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id, app, target, dry_run, status, started_at, finished_at, backup_path, \
             summary FROM sync_runs {filter}"
        ))?;
        let rows = stmt
            .query_map(params, |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, bool>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(
                |(
                    id,
                    app,
                    target,
                    dry_run,
                    status,
                    started_at,
                    finished_at,
                    backup_path,
                    summary,
                )| {
                    Ok(SyncRun {
                        id,
                        app: parse_app(&app).ok_or(LibraryError::Corrupt {
                            column: "sync_runs.app",
                            value: app.clone(),
                        })?,
                        target,
                        dry_run,
                        status: SyncStatus::parse(&status).ok_or(LibraryError::Corrupt {
                            column: "sync_runs.status",
                            value: status.clone(),
                        })?,
                        started_at,
                        finished_at,
                        backup_path,
                        summary,
                    })
                },
            )
            .collect()
    }

    /// Everything ever synced successfully to `app`, in name order.
    pub fn synced_targets(&self, app: DjApp) -> Result<Vec<String>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT target FROM sync_runs \
             WHERE app = ?1 AND status = 'succeeded' AND dry_run = 0 ORDER BY target",
        )?;
        let targets = stmt
            .query_map([app_str(app)], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(targets)
    }

    /// The last successful, non-dry-run sync to `app`, if any.
    pub fn last_successful_sync(&self, app: DjApp) -> Result<Option<UnixMillis>, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT MAX(finished_at) FROM sync_runs \
                 WHERE app = ?1 AND status = 'succeeded' AND dry_run = 0",
                [app_str(app)],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()?
            .flatten())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_lists_sync_runs() {
        let lib = Library::open_in_memory().expect("open");
        let first = lib
            .start_sync_run(DjApp::Serato, "/tmp/_Serato_", true)
            .expect("start");
        lib.finish_sync_run(first, SyncStatus::Succeeded, None, Some("{}"))
            .expect("finish");
        assert_eq!(lib.last_successful_sync(DjApp::Serato).expect("last"), None);
        assert!(
            lib.synced_targets(DjApp::Serato)
                .expect("targets")
                .is_empty()
        );

        let second = lib
            .start_sync_run(DjApp::Serato, "/tmp/_Serato_", false)
            .expect("start");
        lib.finish_sync_run(second, SyncStatus::Succeeded, Some("/b"), None)
            .expect("finish");
        assert!(
            lib.last_successful_sync(DjApp::Serato)
                .expect("last")
                .is_some()
        );

        assert_eq!(
            lib.synced_targets(DjApp::Serato).expect("targets"),
            ["/tmp/_Serato_"]
        );
        assert!(
            lib.synced_targets(DjApp::Traktor)
                .expect("targets")
                .is_empty()
        );

        let runs = lib.sync_runs(10).expect("list");
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].id, second);
        assert_eq!(runs[0].backup_path.as_deref(), Some("/b"));
        assert!(matches!(
            lib.finish_sync_run(999, SyncStatus::Failed, None, None),
            Err(LibraryError::NotFound { .. })
        ));
    }

    #[test]
    fn interrupted_runs_are_settled_once() {
        let lib = Library::open_in_memory().expect("open");
        let start = |target| {
            lib.start_sync_run(DjApp::Traktor, target, false)
                .expect("start")
        };
        let (first, second, third) = (start("/a"), start("/a"), start("/b"));
        let settle = |id, target| {
            lib.settle_sync_run(id, target, SyncStatus::Succeeded, Some("/backup"), None)
                .expect("settle")
        };
        assert!(!settle(first, "/b"), "another library's run");
        assert!(settle(first, "/a"));
        assert!(!settle(first, "/a"), "already settled");
        assert_eq!(
            lib.fail_unfinished_sync_runs(&[third], "stopped")
                .expect("fail"),
            1
        );
        let run = |id| lib.sync_run(id).expect("run").expect("exists");
        assert_eq!(run(first).status, SyncStatus::Succeeded);
        assert_eq!(run(second).status, SyncStatus::Failed);
        assert_eq!(run(second).summary.as_deref(), Some("stopped"));
        assert_eq!(run(third).status, SyncStatus::Running);
        assert_eq!(lib.sync_run(99).expect("run"), None);
        assert_eq!(
            lib.sync_run_with_backup("/backup")
                .expect("run")
                .map(|r| r.id),
            Some(first)
        );
        assert_eq!(
            lib.sync_run_targets(DjApp::Traktor).expect("targets"),
            ["/a", "/b"]
        );
        settle(third, "/b");
        let later = |target, id| {
            lib.count_later_sync_runs(DjApp::Traktor, target, id)
                .expect("count")
        };
        assert_eq!((later("/a", first), later("/b", first)), (0, 1));
    }
}
