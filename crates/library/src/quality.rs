use std::collections::HashMap;

use overtone_model::{
    MaybeKnown, ModelOpinion, QualityReport, QualityVerdict, ReviewStatus, TrackId, UnixMillis,
};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{Library, LibraryError, now_millis};

const REPORT_COLUMNS: &str = "track_id, verdict, cutoff_hz, confidence, reason, analyzer_version, \
    analyzed_at, review, reviewed_at, spectral_verdict, spectral_confidence, model_name, \
    model_probability, model_encoder, model_bitrate_kbps, bit_depth_padded";

impl Library {
    /// Stores a fresh analysis result. An existing human review is kept,
    /// because re-running analysis must never erase the DJ's decision.
    pub fn save_quality_report(
        &self,
        track: TrackId,
        report: &QualityReport,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO quality_reports (track_id, verdict, cutoff_hz, confidence, reason, \
             analyzer_version, analyzed_at, spectral_verdict, spectral_confidence, model_name, \
             model_probability, model_encoder, model_bitrate_kbps, bit_depth_padded) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
             ON CONFLICT (track_id) DO UPDATE SET verdict = excluded.verdict, \
             cutoff_hz = excluded.cutoff_hz, confidence = excluded.confidence, \
             reason = excluded.reason, analyzer_version = excluded.analyzer_version, \
             analyzed_at = excluded.analyzed_at, spectral_verdict = excluded.spectral_verdict, \
             spectral_confidence = excluded.spectral_confidence, \
             model_name = excluded.model_name, model_probability = excluded.model_probability, \
             model_encoder = excluded.model_encoder, \
             model_bitrate_kbps = excluded.model_bitrate_kbps, \
             bit_depth_padded = excluded.bit_depth_padded",
            params![
                track.0,
                report.verdict.as_str(),
                report.cutoff_hz,
                report.confidence,
                report.reason,
                report.analyzer_version,
                report.analyzed_at,
                report.spectral_verdict.map(QualityVerdict::as_str),
                report.spectral_confidence,
                report.model.as_ref().map(|m| &m.model),
                report.model.as_ref().map(|m| m.transcode_probability),
                report
                    .model
                    .as_ref()
                    .and_then(|m| m.encoder.as_ref())
                    .map(MaybeKnown::as_str),
                report.model.as_ref().and_then(|m| m.bitrate_kbps),
                report.bit_depth_padded,
            ],
        )?;
        Ok(())
    }

    /// Records the DJ's review of a track's quality report.
    pub fn set_review(&self, track: TrackId, review: ReviewStatus) -> Result<(), LibraryError> {
        self.set_review_at(track, review, now_millis())
    }

    /// [`Self::set_review`] for a review made at `at`, such as one made on a
    /// paired phone before it synced.
    pub fn set_review_at(
        &self,
        track: TrackId,
        review: ReviewStatus,
        at: UnixMillis,
    ) -> Result<(), LibraryError> {
        let reviewed_at = (review != ReviewStatus::Unreviewed).then_some(at);
        // A trigger stamps a changed review with the current time. The review
        // belongs to the time it was made, so that is written over it.
        let tx = self.write_tx()?;
        let updated = tx.execute(
            "UPDATE quality_reports SET review = ?2, reviewed_at = ?3 WHERE track_id = ?1",
            params![track.0, review.as_str(), reviewed_at],
        )?;
        tx.execute(
            "UPDATE quality_reports SET review_changed_at = ?2 WHERE track_id = ?1",
            params![track.0, at],
        )?;
        tx.commit()?;
        if updated == 0 {
            return Err(LibraryError::NotFound {
                kind: "quality report for track",
                id: track.0,
            });
        }
        Ok(())
    }

    /// Tracks flagged Warning or Suspect that haven't been reviewed, worst first.
    pub fn tracks_needing_review(&self) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT q.track_id FROM quality_reports q JOIN tracks t ON t.id = q.track_id \
             WHERE q.verdict IN ('warning', 'suspect') AND q.review = 'unreviewed' \
             ORDER BY q.verdict = 'suspect' DESC, t.path",
        )?;
        let ids = stmt
            .query_map([], |row| Ok(TrackId(row.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Tracks with no report, or a report from an analyzer older than `version`.
    /// Tracks from a paired desktop are left to that desktop, here and in the
    /// other `tracks_needing_*` queries: their files aren't on this device.
    pub fn tracks_needing_analysis(&self, version: u32) -> Result<Vec<TrackId>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id FROM tracks t LEFT JOIN quality_reports q ON q.track_id = t.id \
             WHERE t.missing_since IS NULL AND (q.track_id IS NULL OR q.analyzer_version < ?1) \
             AND NOT EXISTS (SELECT 1 FROM companion_tracks c WHERE c.track_id = t.id) \
             ORDER BY t.path",
        )?;
        let ids = stmt
            .query_map([version], |row| Ok(TrackId(row.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }
}

pub(crate) fn report_for(
    conn: &Connection,
    track: TrackId,
) -> Result<Option<QualityReport>, LibraryError> {
    let sql = format!("SELECT {REPORT_COLUMNS} FROM quality_reports WHERE track_id = ?1");
    conn.query_row(&sql, [track.0], report_from_row)
        .optional()?
        .map(|(_, report)| report)
        .transpose()
}

pub(crate) fn all_reports(
    conn: &Connection,
) -> Result<HashMap<TrackId, QualityReport>, LibraryError> {
    let sql = format!("SELECT {REPORT_COLUMNS} FROM quality_reports");
    let mut stmt = conn.prepare(&sql)?;
    let mut reports = HashMap::new();
    for row in stmt.query_map([], report_from_row)? {
        let (id, report) = row?;
        reports.insert(id, report?);
    }
    Ok(reports)
}

type ReportRow = (TrackId, Result<QualityReport, LibraryError>);

fn report_from_row(row: &Row<'_>) -> rusqlite::Result<ReportRow> {
    let id = TrackId(row.get(0)?);
    let verdict: String = row.get(1)?;
    let review: String = row.get(7)?;
    let Some(verdict) = QualityVerdict::parse(&verdict) else {
        return Ok((
            id,
            Err(LibraryError::Corrupt {
                column: "quality_reports.verdict",
                value: verdict,
            }),
        ));
    };
    let spectral: Option<String> = row.get(9)?;
    let spectral_verdict = match spectral {
        None => None,
        Some(value) => match QualityVerdict::parse(&value) {
            Some(verdict) => Some(verdict),
            None => {
                return Ok((
                    id,
                    Err(LibraryError::Corrupt {
                        column: "quality_reports.spectral_verdict",
                        value,
                    }),
                ));
            }
        },
    };
    let model_name: Option<String> = row.get(11)?;
    let model_probability: Option<f32> = row.get(12)?;
    let model = match (model_name, model_probability) {
        (Some(model), Some(transcode_probability)) => Some(ModelOpinion {
            model,
            transcode_probability,
            encoder: row.get::<_, Option<String>>(13)?.map(MaybeKnown::from_name),
            bitrate_kbps: row.get(14)?,
        }),
        _ => None,
    };
    let Some(review) = ReviewStatus::parse(&review) else {
        return Ok((
            id,
            Err(LibraryError::Corrupt {
                column: "quality_reports.review",
                value: review,
            }),
        ));
    };
    Ok((
        id,
        Ok(QualityReport {
            verdict,
            cutoff_hz: row.get(2)?,
            confidence: row.get(3)?,
            reason: row.get(4)?,
            analyzer_version: row.get(5)?,
            analyzed_at: row.get(6)?,
            review,
            reviewed_at: row.get(8)?,
            spectral_verdict,
            spectral_confidence: row.get(10)?,
            model,
            bit_depth_padded: row.get(15)?,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use overtone_model::SourceCodec;

    use super::*;
    use crate::tracks::tests::scanned;

    fn report(verdict: QualityVerdict, version: u32) -> QualityReport {
        QualityReport {
            verdict,
            cutoff_hz: Some(16_000.0),
            confidence: Some(0.9),
            reason: Some("16 kHz shelf".into()),
            analyzer_version: version,
            analyzed_at: 1,
            review: ReviewStatus::Unreviewed,
            reviewed_at: None,
            spectral_verdict: None,
            spectral_confidence: None,
            model: None,
            bit_depth_padded: false,
        }
    }

    #[test]
    fn bit_depth_padded_roundtrips_and_clears_on_reanalysis() {
        let lib = Library::open_in_memory().expect("open");
        let (id, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        let mut padded = report(QualityVerdict::Pass, 8);
        padded.bit_depth_padded = true;
        lib.save_quality_report(id, &padded).expect("save");
        assert_eq!(lib.track(id).expect("track").quality, Some(padded));

        let clean = report(QualityVerdict::Pass, 8);
        lib.save_quality_report(id, &clean).expect("save");
        assert_eq!(lib.track(id).expect("track").quality, Some(clean));
    }

    #[test]
    fn spectral_verdict_and_model_opinion_roundtrip() {
        let lib = Library::open_in_memory().expect("open");
        let (id, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        let mut saved = report(QualityVerdict::Warning, 6);
        saved.spectral_verdict = Some(QualityVerdict::Pass);
        saved.spectral_confidence = Some(0.85);
        saved.model = Some(ModelOpinion {
            model: "lossprint 1.0".into(),
            transcode_probability: 0.75,
            encoder: Some(SourceCodec::Aac.into()),
            bitrate_kbps: Some(232.0),
        });
        lib.save_quality_report(id, &saved).expect("save");
        assert_eq!(lib.track(id).expect("track").quality, Some(saved.clone()));

        // A report without a model opinion clears the old one.
        let plain = report(QualityVerdict::Pass, 6);
        lib.save_quality_report(id, &plain).expect("save");
        assert_eq!(lib.track(id).expect("track").quality, Some(plain));
    }

    /// A newer version's model may name a codec this one doesn't know. The
    /// report still loads and saves with it.
    #[test]
    fn an_unknown_encoder_is_kept() {
        let lib = Library::open_in_memory().expect("open");
        let (id, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        let mut saved = report(QualityVerdict::Warning, 6);
        saved.model = Some(ModelOpinion {
            model: "lossprint 2.0".into(),
            transcode_probability: 0.75,
            encoder: None,
            bitrate_kbps: None,
        });
        lib.save_quality_report(id, &saved).expect("save");
        lib.conn
            .execute("UPDATE quality_reports SET model_encoder = 'atrac'", [])
            .expect("newer version");
        let stored = lib.track(id).expect("track").quality.expect("report");
        assert_eq!(
            stored.model.as_ref().and_then(|m| m.encoder.clone()),
            Some(MaybeKnown::Unknown("atrac".into()))
        );
        lib.save_quality_report(id, &stored).expect("save again");
        let column: String = lib
            .conn
            .query_row("SELECT model_encoder FROM quality_reports", [], |row| {
                row.get(0)
            })
            .expect("column");
        assert_eq!(column, "atrac");
    }

    #[test]
    fn reanalysis_keeps_human_review() {
        let lib = Library::open_in_memory().expect("open");
        let (id, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        lib.save_quality_report(id, &report(QualityVerdict::Suspect, 1))
            .expect("save");
        assert_eq!(lib.tracks_needing_review().expect("review"), vec![id]);
        assert_eq!(lib.summary().expect("summary").needs_review_count, 1);

        lib.set_review(id, ReviewStatus::VerifiedOk)
            .expect("review");
        lib.save_quality_report(id, &report(QualityVerdict::Warning, 2))
            .expect("reanalyze");
        let stored = lib.track(id).expect("load").quality.expect("report");
        assert_eq!(stored.verdict, QualityVerdict::Warning);
        assert_eq!(stored.review, ReviewStatus::VerifiedOk);
        assert!(stored.reviewed_at.is_some());
        assert!(lib.tracks_needing_review().expect("review").is_empty());
    }

    #[test]
    fn finds_tracks_needing_analysis() {
        let lib = Library::open_in_memory().expect("open");
        let (a, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("a");
        let (b, _) = lib.upsert_scanned(&scanned("/m/b.flac")).expect("b");
        lib.save_quality_report(a, &report(QualityVerdict::Pass, 1))
            .expect("save");
        assert_eq!(lib.tracks_needing_analysis(1).expect("query"), vec![b]);
        assert_eq!(lib.tracks_needing_analysis(2).expect("query"), vec![a, b]);
    }

    #[test]
    fn reviewing_an_unanalyzed_track_fails() {
        let lib = Library::open_in_memory().expect("open");
        let (id, _) = lib.upsert_scanned(&scanned("/m/a.flac")).expect("track");
        assert!(matches!(
            lib.set_review(id, ReviewStatus::VerifiedOk),
            Err(LibraryError::NotFound { .. })
        ));
    }
}
