//! Evidence and review history for the library health dashboard.

use std::collections::{HashMap, HashSet};

use overtone_model::{
    ImportCheck, LoudnessReport, MetadataSuggestion, SuggestionStatus, Track, TrackId, UnixMillis,
    Vibe, VibeId,
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use ts_rs::TS;

use crate::{FieldOverrides, Library, LibraryError, LibraryRoot};

const HISTORY_LIMIT: usize = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HealthCategory {
    Audio,
    Metadata,
    Files,
    Compatibility,
    Organization,
    Artwork,
    Analysis,
}

impl HealthCategory {
    pub const ALL: [Self; 7] = [
        Self::Audio,
        Self::Metadata,
        Self::Files,
        Self::Compatibility,
        Self::Organization,
        Self::Artwork,
        Self::Analysis,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Metadata => "metadata",
            Self::Files => "files",
            Self::Compatibility => "compatibility",
            Self::Organization => "organization",
            Self::Artwork => "artwork",
            Self::Analysis => "analysis",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|category| category.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HealthSeverity {
    Notice,
    Warning,
    Error,
}

impl HealthSeverity {
    pub const ALL: [Self; 3] = [Self::Notice, Self::Warning, Self::Error];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Notice => "notice",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|severity| severity.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HealthAction {
    Quality,
    Metadata,
    Files,
    Duplicates,
    Sync,
    Vibes,
    Artwork,
    Analysis,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HealthFinding {
    pub id: String,
    pub category: HealthCategory,
    pub severity: HealthSeverity,
    pub title: String,
    pub subject: String,
    pub detail: String,
    pub path: Option<String>,
    pub track_id: Option<TrackId>,
    pub vibe_id: Option<VibeId>,
    pub action: HealthAction,
    pub dismissed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HealthCount {
    pub category: HealthCategory,
    pub open: u64,
    pub dismissed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HealthSnapshot {
    pub captured_at: UnixMillis,
    pub counts: Vec<HealthCount>,
}

/// Current findings and historical counts, ordered by capture sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LibraryHealthReport {
    pub captured_at: UnixMillis,
    pub findings: Vec<HealthFinding>,
    pub snapshots: Vec<HealthSnapshot>,
}

/// One consistent database view, loaded without waveform or music-map blobs.
pub struct HealthEvidence {
    pub tracks: Vec<Track>,
    pub roots: Vec<LibraryRoot>,
    pub vibes: Vec<Vibe>,
    pub overrides: HashMap<TrackId, FieldOverrides>,
    pub suggestions: Vec<MetadataSuggestion>,
    pub loudness: HashMap<TrackId, LoudnessReport>,
    pub waveforms: HashMap<TrackId, UnixMillis>,
    pub import_findings: Vec<ImportCheck>,
    pub pending_import: HashSet<TrackId>,
    pub integrity: HashMap<TrackId, HealthIntegrity>,
    pub remote_tracks: HashSet<TrackId>,
}

pub struct HealthIntegrity {
    pub file_modified_at: UnixMillis,
    pub clean: bool,
    pub edge_only: bool,
    pub error_count: u32,
    pub diagnostics: String,
    pub ffmpeg_version: String,
}

impl Library {
    pub fn health_evidence(&self, import_version: u32) -> Result<HealthEvidence, LibraryError> {
        self.read_snapshot(|lib| {
            let mut statement = lib.conn.prepare(
                "SELECT track_id, file_modified_at, clean, edge_only, error_count, errors, \
                 ffmpeg_version FROM integrity_checks",
            )?;
            let integrity = statement
                .query_map([], |row| {
                    Ok((
                        TrackId(row.get(0)?),
                        HealthIntegrity {
                            file_modified_at: row.get(1)?,
                            clean: row.get(2)?,
                            edge_only: row.get(3)?,
                            error_count: row.get(4)?,
                            diagnostics: row.get(5)?,
                            ffmpeg_version: row.get(6)?,
                        },
                    ))
                })?
                .collect::<Result<_, _>>()?;
            drop(statement);
            let mut statement = lib.conn.prepare("SELECT track_id FROM companion_tracks")?;
            let remote_tracks = statement
                .query_map([], |row| Ok(TrackId(row.get(0)?)))?
                .collect::<Result<_, _>>()?;
            drop(statement);
            Ok(HealthEvidence {
                tracks: lib.tracks()?,
                roots: lib.roots()?,
                vibes: lib.vibes()?,
                overrides: lib.all_field_overrides()?,
                suggestions: lib.suggestions(None, Some(SuggestionStatus::Pending))?,
                loudness: lib.all_loudness()?,
                waveforms: lib.waveform_times()?,
                import_findings: lib.import_checks_with_findings()?,
                pending_import: lib
                    .tracks_needing_import_check(import_version)?
                    .into_iter()
                    .collect(),
                integrity,
                remote_tracks,
            })
        })
    }

    pub fn saved_health_report(&self) -> Result<Option<LibraryHealthReport>, LibraryError> {
        self.read_snapshot(|lib| read_report(&lib.conn))
    }

    /// Reserve the refresh order before gathering evidence, independently
    /// of the wall clock and how long each refresh takes.
    pub fn begin_health_refresh(&self) -> Result<i64, LibraryError> {
        Ok(self.conn.query_row(
            "UPDATE library_health_current SET refresh_sequence = refresh_sequence + 1 \
             WHERE id = 1 RETURNING refresh_sequence",
            [],
            |row| row.get(0),
        )?)
    }

    /// Replace the latest findings and save a trend point atomically. When
    /// an older concurrent refresh finishes last, use the newer capture.
    pub fn save_health_report(
        &self,
        sequence: i64,
        captured_at: UnixMillis,
        mut findings: Vec<HealthFinding>,
    ) -> Result<LibraryHealthReport, LibraryError> {
        let tx = self.write_tx()?;
        let captured_sequence = tx.query_row(
            "SELECT captured_sequence FROM library_health_current WHERE id = 1",
            [],
            |row| row.get::<_, i64>(0),
        )?;
        if let Some((previous_at, previous_findings)) = read_findings(&tx)? {
            if captured_sequence >= sequence {
                return Ok(LibraryHealthReport {
                    captured_at: previous_at,
                    findings: previous_findings,
                    snapshots: read_snapshots(&tx)?,
                });
            }
            let dismissed: HashSet<_> = previous_findings
                .into_iter()
                .filter(|finding| finding.dismissed)
                .map(|finding| finding.id)
                .collect();
            for finding in &mut findings {
                finding.dismissed = dismissed.contains(&finding.id);
            }
        }

        let counts = category_counts(&findings);
        tx.execute(
            "UPDATE library_health_current SET captured_sequence = ?1, captured_at = ?2, \
             findings = ?3 WHERE id = 1",
            params![sequence, captured_at, encode(&findings)],
        )?;
        tx.execute(
            "INSERT INTO library_health_snapshots (captured_at, counts) VALUES (?1, ?2)",
            params![captured_at, encode(&counts)],
        )?;
        tx.execute(
            "DELETE FROM library_health_snapshots WHERE id IN \
             (SELECT id FROM library_health_snapshots ORDER BY id DESC LIMIT -1 OFFSET ?1)",
            [HISTORY_LIMIT],
        )?;
        let snapshots = read_snapshots(&tx)?;
        tx.commit()?;
        Ok(LibraryHealthReport {
            captured_at,
            findings,
            snapshots,
        })
    }

    /// Update only the matching current evidence. Selection from an older
    /// report cannot dismiss a new finding whose evidence has changed.
    pub fn review_health_findings(
        &self,
        ids: &[String],
        dismissed: bool,
    ) -> Result<usize, LibraryError> {
        let ids: HashSet<_> = ids.iter().collect();
        let tx = self.write_tx()?;
        let Some((_, mut findings)) = read_findings(&tx)? else {
            return Ok(0);
        };
        let mut changed = 0;
        for finding in &mut findings {
            if ids.contains(&finding.id) && finding.dismissed != dismissed {
                finding.dismissed = dismissed;
                changed += 1;
            }
        }
        if changed > 0 {
            tx.execute(
                "UPDATE library_health_current SET findings = ?1 WHERE id = 1",
                [encode(&findings)],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }
}

fn category_counts(findings: &[HealthFinding]) -> Vec<HealthCount> {
    let mut counts = HealthCategory::ALL.map(|category| HealthCount {
        category,
        open: 0,
        dismissed: 0,
    });
    for finding in findings {
        let count = &mut counts[finding.category as usize];
        if finding.dismissed {
            count.dismissed += 1;
        } else {
            count.open += 1;
        }
    }
    counts.into()
}

fn read_report(conn: &rusqlite::Connection) -> Result<Option<LibraryHealthReport>, LibraryError> {
    let Some((captured_at, findings)) = read_findings(conn)? else {
        return Ok(None);
    };
    Ok(Some(LibraryHealthReport {
        captured_at,
        findings,
        snapshots: read_snapshots(conn)?,
    }))
}

fn read_findings(
    conn: &rusqlite::Connection,
) -> Result<Option<(UnixMillis, Vec<HealthFinding>)>, LibraryError> {
    let row = conn
        .query_row(
            "SELECT captured_at, findings FROM library_health_current \
             WHERE id = 1 AND captured_sequence > 0",
            [],
            |row| Ok((row.get::<_, UnixMillis>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    row.map(|(at, findings)| Ok((at, decode("library_health_current.findings", &findings)?)))
        .transpose()
}

fn read_snapshots(conn: &rusqlite::Connection) -> Result<Vec<HealthSnapshot>, LibraryError> {
    let mut statement =
        conn.prepare("SELECT captured_at, counts FROM library_health_snapshots ORDER BY id")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, UnixMillis>(0)?, row.get::<_, String>(1)?))
    })?;
    rows.map(|row| {
        let (captured_at, counts) = row?;
        Ok(HealthSnapshot {
            captured_at,
            counts: decode("library_health_snapshots.counts", &counts)?,
        })
    })
    .collect()
}

fn decode<T: DeserializeOwned>(column: &'static str, value: &str) -> Result<T, LibraryError> {
    serde_json::from_str(value).map_err(|err| LibraryError::Corrupt {
        column,
        value: err.to_string(),
    })
}

fn encode(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("plain health report types serialize")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_order_is_independent_of_wall_clock_and_history_is_bounded() {
        let library = Library::open_in_memory().expect("open");
        let older = library.begin_health_refresh().expect("reserve older");
        let newer = library.begin_health_refresh().expect("reserve newer");
        let report = library
            .save_health_report(newer, 500, Vec::new())
            .expect("save newer");
        let ignored = library
            .save_health_report(older, 501, Vec::new())
            .expect("ignore older");
        assert_eq!(report, ignored);
        let retried = library
            .save_health_report(newer, 502, Vec::new())
            .expect("ignore retry");
        assert_eq!(report, retried);

        for at in 0..i64::try_from(HISTORY_LIMIT).expect("limit fits in i64") {
            let sequence = library.begin_health_refresh().expect("reserve");
            library
                .save_health_report(sequence, at, Vec::new())
                .expect("save");
        }
        let latest = library
            .saved_health_report()
            .expect("read")
            .expect("capture");
        assert_eq!(latest.snapshots.len(), HISTORY_LIMIT);
        assert_eq!(latest.snapshots[0].captured_at, 0);
        assert_eq!(
            latest.snapshots.last().expect("latest").captured_at,
            latest.captured_at
        );
    }
}
