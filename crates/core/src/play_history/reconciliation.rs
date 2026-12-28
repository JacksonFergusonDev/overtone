//! Review the evidence for a match and apply explicit library associations.

use std::collections::HashMap;

use overtone_library::Library;
use overtone_model::{Track, TrackId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::matching::{Candidate, MatchConfidence, MatchEvidence, Matcher, fold};
use super::{History, MatchMethod};
use crate::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HistoryDecision {
    Associate,
    Reject,
    Clear,
}

#[derive(Debug, Clone, Default, Deserialize, TS)]
#[ts(export)]
#[serde(default)]
pub struct ReconciliationQuery {
    pub search: String,
    pub include_matched: bool,
    pub offset: usize,
    /// 0 uses the default page size.
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ReconciliationPage {
    pub total: usize,
    pub rows: Vec<ReconciliationRow>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ReconciliationRow {
    pub entry_id: i64,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub file_name: Option<String>,
    pub path: Option<String>,
    pub file_size: Option<i64>,
    pub duration_ms: Option<i64>,
    pub loads: usize,
    pub method: MatchMethod,
    pub track_id: Option<TrackId>,
    pub candidates: Vec<HistoryCandidate>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct HistoryCandidate {
    pub track_id: TrackId,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub path: String,
    pub missing: bool,
    pub method: Option<MatchMethod>,
    pub confidence: Option<MatchConfidence>,
    pub evidence: Vec<MatchEvidence>,
    pub decision: Option<HistoryDecision>,
}

impl HistoryCandidate {
    fn from(track: &Track, candidate: Option<&Candidate>, accepted: Option<bool>) -> Self {
        Self {
            track_id: track.id,
            artist: track.tags.artist.clone(),
            title: track.tags.title.clone(),
            path: track.path.clone(),
            missing: track.missing_since.is_some(),
            method: candidate.map(|candidate| candidate.method),
            confidence: candidate.map(Candidate::confidence),
            evidence: candidate.map_or_else(Vec::new, |candidate| candidate.evidence.clone()),
            decision: accepted.map(|yes| {
                if yes {
                    HistoryDecision::Associate
                } else {
                    HistoryDecision::Reject
                }
            }),
        }
    }
}

impl History {
    /// A page of imported sources to review. Repeated loads of the same
    /// source share their decisions. The newest load with an open match
    /// represents the group when an older load had different evidence.
    pub fn reconciliation(&self, query: &ReconciliationQuery) -> ReconciliationPage {
        let decisions = &self.decisions;
        let search = fold(&query.search);
        let mut groups = HashMap::<String, (usize, usize)>::new();
        for (at, stored) in self.entries.iter().enumerate().rev() {
            if stored.entry.stream_uri.is_some() {
                continue;
            }
            let group = groups.entry(stored.decision_key()).or_insert((at, 0));
            group.1 += 1;
            if self.matches[group.0].1.matched() && !self.matches[at].1.matched() {
                group.0 = at;
            }
        }
        let mut groups: Vec<_> = groups
            .into_iter()
            .filter(|(key, (at, _))| {
                let entry = &self.entries[*at].entry;
                (query.include_matched
                    || !self.matches[*at].1.matched()
                    || decisions.contains_key(key))
                    && (search.is_empty()
                        || [
                            entry.artist.as_deref(),
                            entry.title.as_deref(),
                            entry.file_name.as_deref(),
                            entry.path.as_deref(),
                        ]
                        .into_iter()
                        .flatten()
                        .any(|text| fold(text).contains(&search)))
            })
            .collect();
        groups.sort_unstable_by_key(|(_, (at, _))| std::cmp::Reverse(*at));
        let total = groups.len();
        let size = if query.limit == 0 { 25 } else { query.limit };
        let matcher = Matcher::new(&self.tracks);
        let mut rows = Vec::new();
        for (key, (at, loads)) in groups.into_iter().skip(query.offset).take(size) {
            let stored = &self.entries[at];
            let entry = &stored.entry;
            let (song, method) = self.matches[at];
            let track_id = self.songs[song].track.map(|at| self.tracks[at].id);
            let decisions = decisions.get(&key);
            let candidates = matcher.candidates(entry);
            let mut candidates: Vec<_> = candidates
                .iter()
                .map(|candidate| {
                    let track = &self.tracks[candidate.at];
                    HistoryCandidate::from(
                        track,
                        Some(candidate),
                        decisions.and_then(|d| d.get(&track.id).copied()),
                    )
                })
                .collect();
            if let Some(decisions) = decisions {
                candidates.extend(
                    self.tracks
                        .iter()
                        .filter(|track| {
                            decisions.contains_key(&track.id)
                                && !candidates.iter().any(|row| row.track_id == track.id)
                        })
                        .map(|track| {
                            HistoryCandidate::from(track, None, decisions.get(&track.id).copied())
                        })
                        .collect::<Vec<_>>(),
                );
            }
            // Surface the current association first, and rejected suggestions
            // after the active ones. Keep the rank order within those groups.
            candidates.sort_by_key(|candidate| {
                (
                    Some(candidate.track_id) != track_id,
                    candidate.decision == Some(HistoryDecision::Reject),
                )
            });
            rows.push(ReconciliationRow {
                entry_id: stored.id,
                artist: entry.artist.clone(),
                title: entry.title.clone(),
                file_name: entry.file_name.clone(),
                path: entry.path.clone(),
                file_size: entry.file_size.filter(|size| *size > 0),
                duration_ms: entry.duration_ms.filter(|duration| *duration > 0),
                loads,
                method,
                track_id,
                candidates,
            });
        }
        ReconciliationPage { total, rows }
    }

    pub fn set_reconciliation_decision(
        &self,
        library: &Library,
        entry_id: i64,
        track: TrackId,
        decision: HistoryDecision,
    ) -> Result<(), CoreError> {
        let stored = self
            .entries
            .iter()
            .find(|stored| stored.id == entry_id)
            .ok_or_else(|| {
                CoreError::PlayHistory(format!("There is no history entry {entry_id}."))
            })?;
        if stored.entry.stream_uri.is_some() {
            return Err(CoreError::PlayHistory(
                "This entry was streamed.".to_owned(),
            ));
        }
        library.track(track)?;
        let accepted = match decision {
            HistoryDecision::Associate => Some(true),
            HistoryDecision::Reject => Some(false),
            HistoryDecision::Clear => None,
        };
        let key = stored.decision_key();
        let entries: Vec<_> = self
            .entries
            .iter()
            .filter(|stored| stored.entry.stream_uri.is_none() && stored.decision_key() == key)
            .map(|stored| stored.id)
            .collect();
        library.set_play_history_decision(&key, &entries, track, accepted)?;
        Ok(())
    }
}
