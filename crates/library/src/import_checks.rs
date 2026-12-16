//! Stored structural import checks.

use overtone_model::{ImportCheck, ImportFinding, ImportSeverity, TrackId};
use rusqlite::{OptionalExtension, Row, params};

use crate::{Library, LibraryError};

const COLUMNS: &str = "track_id, findings, file_modified_at, checker_version, checked_at";

fn from_row(row: &Row<'_>) -> rusqlite::Result<(ImportCheck, String)> {
    Ok((
        ImportCheck {
            track_id: TrackId(row.get(0)?),
            findings: Vec::new(),
            file_modified_at: row.get(2)?,
            checker_version: row.get(3)?,
            checked_at: row.get(4)?,
        },
        row.get(1)?,
    ))
}

fn finish((mut check, findings): (ImportCheck, String)) -> Result<ImportCheck, LibraryError> {
    check.findings = serde_json::from_str::<Vec<ImportFinding>>(&findings).map_err(|_| {
        LibraryError::Corrupt {
            column: "findings",
            value: findings,
        }
    })?;
    Ok(check)
}

fn severity_name(severity: ImportSeverity) -> &'static str {
    match severity {
        ImportSeverity::Problem => "problem",
        ImportSeverity::Caution => "caution",
    }
}

impl Library {
    /// Saves checks, replacing earlier ones for the same tracks.
    pub fn save_import_checks(&mut self, checks: &[ImportCheck]) -> Result<(), LibraryError> {
        let tx = self.conn.transaction()?;
        for check in checks {
            tx.execute(
                &format!(
                    "INSERT OR REPLACE INTO import_checks ({COLUMNS}, worst) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)"
                ),
                params![
                    check.track_id.0,
                    serde_json::to_string(&check.findings).expect("findings serialize"),
                    check.file_modified_at,
                    check.checker_version,
                    check.checked_at,
                    check.worst().map(severity_name),
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn import_check(&self, track: TrackId) -> Result<Option<ImportCheck>, LibraryError> {
        self.conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM import_checks WHERE track_id = ?1"),
                [track.0],
                from_row,
            )
            .optional()?
            .map(finish)
            .transpose()
    }

    /// Present tracks never checked, changed on disk since, or checked by
    /// an older version of the checker.
    pub fn tracks_needing_import_check(
        &self,
        checker_version: u32,
    ) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id FROM tracks t LEFT JOIN import_checks i ON i.track_id = t.id \
             WHERE t.missing_since IS NULL \
             AND (i.track_id IS NULL OR i.file_modified_at != t.modified_at \
                  OR i.checker_version < ?1) \
             AND NOT EXISTS (SELECT 1 FROM companion_tracks c WHERE c.track_id = t.id) \
             ORDER BY t.path",
        )?;
        let ids = stmt
            .query_map([checker_version], |row| Ok(TrackId(row.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Every stored check with at least one finding, in path order, for
    /// tracks whose files are present.
    pub fn import_checks_with_findings(&self) -> Result<Vec<ImportCheck>, LibraryError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {} FROM import_checks i JOIN tracks t ON t.id = i.track_id \
             WHERE i.worst IS NOT NULL AND t.missing_since IS NULL ORDER BY t.path",
            COLUMNS
                .split(", ")
                .map(|c| format!("i.{c}"))
                .collect::<Vec<_>>()
                .join(", ")
        ))?;
        let rows = stmt
            .query_map([], from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter().map(finish).collect()
    }

    /// Tracks whose latest check found something likely to stop an import.
    pub fn tracks_with_import_problems(&self) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT i.track_id FROM import_checks i JOIN tracks t ON t.id = i.track_id \
             WHERE i.worst = 'problem' AND t.missing_since IS NULL ORDER BY t.path",
        )?;
        let ids = stmt
            .query_map([], |row| Ok(TrackId(row.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use overtone_model::ImportIssue;

    use super::*;
    use crate::tracks::tests::scanned;

    #[test]
    fn saves_checks_and_finds_tracks_to_recheck() {
        let mut lib = Library::open_in_memory().expect("open");
        let (a, _) = lib.upsert_scanned(&scanned("/m/a.mp3")).expect("a");
        let (b, _) = lib.upsert_scanned(&scanned("/m/b.mp3")).expect("b");
        let (c, _) = lib.upsert_scanned(&scanned("/m/c.mp3")).expect("c");
        assert_eq!(
            lib.tracks_needing_import_check(1).expect("pending"),
            [a, b, c]
        );
        let modified = lib.track(a).expect("a").modified_at;
        let check = |track, issues: &[ImportIssue]| ImportCheck {
            track_id: track,
            findings: issues
                .iter()
                .map(|&issue| ImportFinding {
                    issue,
                    detail: "detail".into(),
                    repairable: false,
                })
                .collect(),
            file_modified_at: modified,
            checker_version: 1,
            checked_at: 1,
        };
        lib.save_import_checks(&[
            check(a, &[]),
            check(b, &[ImportIssue::ApeTag]),
            check(c, &[ImportIssue::Truncated, ImportIssue::ApeTag]),
        ])
        .expect("save");
        assert_eq!(lib.tracks_with_import_problems().expect("problems"), [c]);
        let found = lib.import_checks_with_findings().expect("findings");
        assert_eq!(found.iter().map(|c| c.track_id).collect::<Vec<_>>(), [b, c]);
        assert_eq!(
            lib.import_check(c).expect("c").expect("stored").findings[0].issue,
            ImportIssue::Truncated
        );
        assert!(
            lib.tracks_needing_import_check(1)
                .expect("pending")
                .is_empty()
        );
        assert_eq!(
            lib.tracks_needing_import_check(2).expect("newer"),
            [a, b, c]
        );
    }
}
