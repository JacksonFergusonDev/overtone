use std::collections::{BTreeSet, HashMap, HashSet};

use overtone_library::HealthEvidence;
use overtone_model::{KeyBpmReading, MetadataField, MetadataSuggestion, Track, TrackId};

use super::{Action, Category, HealthFinding, Severity, effective_field, track_finding};
use crate::genre::comparison_label;

pub(super) fn collect(
    evidence: &HealthEvidence,
    tracks: &[&Track],
    present: &HashMap<TrackId, &Track>,
    findings: &mut Vec<HealthFinding>,
) {
    let mut artist_spellings: HashMap<String, BTreeSet<&str>> = HashMap::new();
    for &track in tracks {
        let artist = effective_field(evidence, track, MetadataField::Artist);
        if let Some(artist) = artist.filter(|value| !value.trim().is_empty()) {
            artist_spellings
                .entry(comparison_label(artist))
                .or_default()
                .insert(artist);
        } else {
            findings.push(track_finding(
                track,
                "missing_artist",
                Category::Metadata,
                Severity::Notice,
                "Missing artist",
                "Add an artist in the track inspector or review a lookup suggestion.",
                Action::Metadata,
            ));
        }
        if effective_field(evidence, track, MetadataField::Title)
            .is_none_or(|title| title.trim().is_empty())
        {
            findings.push(track_finding(
                track,
                "missing_title",
                Category::Metadata,
                Severity::Notice,
                "Missing title",
                "Add a title in the track inspector or review a lookup suggestion.",
                Action::Metadata,
            ));
        }
        key_bpm(track, findings);
    }
    for &track in tracks {
        if let Some(artist) = effective_field(evidence, track, MetadataField::Artist)
            && let Some(spellings) = artist_spellings.get(&comparison_label(artist))
            && spellings.len() > 1
        {
            let spellings: Vec<_> = spellings
                .iter()
                .take(4)
                .map(|spelling| format!("{spelling:?}"))
                .collect();
            findings.push(track_finding(
                track,
                "artist_variants",
                Category::Metadata,
                Severity::Notice,
                "Artist spelling varies",
                format!(
                    "This library uses variants such as {}.",
                    spellings.join(", ")
                ),
                Action::Metadata,
            ));
        }
    }
    conflicting_suggestions(&evidence.suggestions, present, findings);
}

fn key_bpm(track: &Track, findings: &mut Vec<HealthFinding>) {
    if track.key_bpm.key_disagrees {
        findings.push(sources_disagree(track, "Key", |reading| {
            reading.key.clone()
        }));
    }
    if track.key_bpm.bpm_disagrees {
        findings.push(sources_disagree(track, "BPM", |reading| {
            reading.bpm.map(|bpm| format!("{bpm:.2}"))
        }));
    }
}

fn sources_disagree(
    track: &Track,
    label: &str,
    value: impl Fn(&KeyBpmReading) -> Option<String>,
) -> HealthFinding {
    let values: Vec<_> = track
        .key_bpm
        .readings
        .iter()
        .filter_map(|reading| {
            Some(format!(
                "{} ({})",
                value(reading)?,
                reading.source.display_name()
            ))
        })
        .collect();
    track_finding(
        track,
        label,
        Category::Metadata,
        Severity::Warning,
        &format!("{label} sources disagree"),
        values.join(", "),
        Action::Metadata,
    )
}

fn conflicting_suggestions(
    suggestions: &[MetadataSuggestion],
    present: &HashMap<TrackId, &Track>,
    findings: &mut Vec<HealthFinding>,
) {
    let mut groups: HashMap<(TrackId, MetadataField), Vec<&MetadataSuggestion>> = HashMap::new();
    for suggestion in suggestions {
        groups
            .entry((suggestion.track_id, suggestion.field))
            .or_default()
            .push(suggestion);
    }
    for ((id, field), proposals) in groups {
        let Some(track) = present.get(&id) else {
            continue;
        };
        let current = proposals[0]
            .current
            .value
            .as_deref()
            .filter(|value| !value.trim().is_empty());
        let options: BTreeSet<_> = proposals
            .iter()
            .map(|proposal| comparison_label(&proposal.value))
            .collect();
        let providers: HashSet<_> = proposals
            .iter()
            .map(|proposal| &proposal.provider)
            .collect();
        let conflicts = match current {
            Some(current) => options
                .iter()
                .any(|value| *value != comparison_label(current)),
            None => options.len() > 1 && providers.len() > 1,
        };
        if !conflicts {
            continue;
        }
        let proposals: BTreeSet<_> = proposals
            .iter()
            .map(|proposal| format!("{:?} ({})", proposal.value, proposal.provider))
            .collect();
        let proposals = proposals.into_iter().collect::<Vec<_>>().join(", ");
        let detail = current.map_or_else(
            || format!("Suggestions include {proposals}."),
            |current| format!("Current value is {current:?}. Suggestions include {proposals}."),
        );
        findings.push(track_finding(
            track,
            field.as_str(),
            Category::Metadata,
            Severity::Warning,
            &format!("Conflicting {field} suggestions"),
            detail,
            Action::Metadata,
        ));
    }
}
