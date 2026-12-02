//! MusicBrainz: free, open data; one request per second.
//! <https://musicbrainz.org/doc/MusicBrainz_API>

use overtone_model::MetadataField;
use serde::Deserialize;

use crate::{Candidate, Http, LookupError, Match, Query, encode, matching, ranked_matches};

const PROVIDER: &str = "musicbrainz";
const BASE: &str = "https://musicbrainz.org/ws/2";

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    recordings: Vec<Recording>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Recording {
    id: String,
    title: String,
    length: Option<u64>,
    disambiguation: Option<String>,
    #[serde(rename = "first-release-date")]
    first_release_date: Option<String>,
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<ArtistCredit>,
    #[serde(default)]
    isrcs: Vec<String>,
    #[serde(default)]
    releases: Vec<Release>,
}

#[derive(Debug, Deserialize)]
struct ArtistCredit {
    name: String,
}

#[derive(Debug, Deserialize)]
struct Release {
    id: String,
    title: String,
    date: Option<String>,
    status: Option<String>,
    country: Option<String>,
    #[serde(rename = "release-group")]
    group: Option<ReleaseGroup>,
    #[serde(default)]
    media: Vec<Medium>,
}

#[derive(Debug, Deserialize)]
struct ReleaseGroup {
    #[serde(rename = "primary-type")]
    primary_type: Option<String>,
    #[serde(rename = "secondary-types", default)]
    secondary_types: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Medium {
    format: Option<String>,
    #[serde(default, alias = "tracks")]
    track: Vec<MediumTrack>,
}

#[derive(Debug, Deserialize)]
struct MediumTrack {
    number: Option<String>,
    position: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct ReleaseLabels {
    #[serde(rename = "label-info", default)]
    label_info: Vec<LabelInfo>,
}

#[derive(Debug, Deserialize)]
struct LabelInfo {
    #[serde(rename = "catalog-number")]
    catalog_number: Option<String>,
    label: Option<Label>,
}

#[derive(Debug, Deserialize)]
struct Label {
    name: String,
}

pub struct MusicBrainz<'a> {
    http: &'a dyn Http,
}

fn get<T: for<'de> Deserialize<'de>>(http: &dyn Http, url: &str) -> Result<T, LookupError> {
    let response = http.get(url, &[]).map_err(|message| LookupError::Network {
        provider: PROVIDER,
        message,
    })?;
    if response.status != 200 {
        return Err(LookupError::Status {
            provider: PROVIDER,
            status: response.status,
            message: response.body.chars().take(200).collect(),
        });
    }
    serde_json::from_str(&response.body).map_err(|err| LookupError::BadResponse {
        provider: PROVIDER,
        message: err.to_string(),
    })
}

/// Escapes Lucene query syntax inside a quoted phrase.
fn phrase(value: &str) -> String {
    let escaped: String = value
        .chars()
        .flat_map(|c| match c {
            '"' | '\\' => vec!['\\', c],
            _ => vec![c],
        })
        .collect();
    format!("\"{escaped}\"")
}

/// How much a release represents the original, as a tie-breaker between
/// candidates: official singles, EPs, and albums first, compilations last.
fn release_rank(release: &Release) -> u8 {
    let official = release.status.as_deref() == Some("Official");
    let primary = release
        .group
        .as_ref()
        .and_then(|g| g.primary_type.as_deref())
        .is_some_and(|t| matches!(t, "Single" | "EP" | "Album"));
    u8::from(is_compilation(release)) * 2 + u8::from(!official) + u8::from(!primary)
}

/// The order for choosing the release that describes a recording, best
/// first. "The most original release" is the earliest official non-compilation
/// release, as Picard's preferred release types and beets' `original_year`
/// aim for, with ties settled the way a DJ's download most likely arrived:
///
/// 1. not a compilation or DJ mix (those describe the collection),
/// 2. official before promo, bootleg, and pseudo releases,
/// 3. a single, EP, or album before other types,
/// 4. the standard edition before a deluxe, expanded, or "Ultimate" one,
/// 5. the earliest date, a full date before a bare year or month of the same
///    year (a bare year is often a later reissue's imprecise date),
/// 6. worldwide, then Europe, before one country (Picard's preferred
///    countries),
/// 7. digital before CD before vinyl (Picard's preferred formats, ordered
///    for a digital DJ library),
/// 8. the release ID, so the choice never depends on response order.
type ReleaseOrder<'a> = (bool, u8, bool, bool, (u32, u32, u32), u8, u8, &'a str);

fn release_order(release: &Release) -> ReleaseOrder<'_> {
    let status = match release.status.as_deref() {
        Some("Official") => 0,
        Some("Promotion" | "Withdrawn") => 1,
        Some("Bootleg") => 2,
        Some("Pseudo-Release" | "Cancelled") => 4,
        _ => 3,
    };
    let primary = release
        .group
        .as_ref()
        .and_then(|g| g.primary_type.as_deref())
        .is_some_and(|t| matches!(t, "Single" | "EP" | "Album"));
    let country = match release.country.as_deref() {
        Some("XW") => 0,
        Some("XE") => 1,
        _ => 2,
    };
    let format = release
        .media
        .iter()
        .map(|m| match m.format.as_deref() {
            Some("Digital Media") => 0,
            Some("CD" | "CD-R" | "HDCD" | "SACD") => 1,
            Some(f) if f.contains("Vinyl") => 2,
            _ => 3,
        })
        .min()
        .unwrap_or(3);
    (
        is_compilation(release),
        status,
        !primary,
        is_special_edition(&release.title),
        date_key(release.date.as_deref()),
        country,
        format,
        release.id.as_str(),
    )
}

/// Whether a release title marks a deluxe-style edition of an album. These
/// add tracks and often come first as digital releases, but the standard
/// edition is the one a DJ's file most likely came from.
fn is_special_edition(title: &str) -> bool {
    let lower = title.to_lowercase();
    [
        "deluxe",
        "expanded",
        "ultimate",
        "anniversary",
        "special edition",
        "collector",
        "limited edition",
        "bonus",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

/// A release date as (year, month, day), a missing part sorting after a
/// known one and a missing date last.
fn date_key(date: Option<&str>) -> (u32, u32, u32) {
    let mut parts = date.unwrap_or_default().split('-');
    let mut next = |missing: u32| {
        parts
            .next()
            .and_then(|p| p.parse::<u32>().ok())
            .unwrap_or(missing)
    };
    let year = next(9999);
    let month = next(99);
    (year, month, next(99))
}

/// The recording's track number on a release: its position on the first
/// disc that has it. Vinyl numbers such as "B6" are positions too.
fn track_number(release: &Release) -> Option<String> {
    let track = release.media.iter().flat_map(|m| &m.track).next()?;
    track.position.map(|p| p.to_string()).or_else(|| {
        track
            .number
            .clone()
            .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    })
}

impl<'a> MusicBrainz<'a> {
    pub fn new(http: &'a dyn Http) -> Self {
        Self { http }
    }

    /// Recordings matching the title and artist.
    pub fn search(&self, query: &Query) -> Result<Vec<Candidate>, LookupError> {
        let title = matching::clean_title(&query.title);
        let artist = matching::clean_artist_searching(&query.artist);
        let mut lucene = format!("recording:{}", phrase(&title));
        if !artist.is_empty() {
            lucene.push_str(&format!(" AND artist:{}", phrase(&artist)));
        }
        let url = format!(
            "{BASE}/recording?query={}&fmt=json&limit=15",
            encode(&lucene)
        );
        let response: SearchResponse = get(self.http, &url)?;
        Ok(response.recordings.into_iter().map(to_candidate).collect())
    }

    /// One recording by MBID, with its releases and ISRCs.
    pub fn recording(&self, mbid: &str) -> Result<Candidate, LookupError> {
        let url = format!(
            "{BASE}/recording/{}?inc=releases+release-groups+artist-credits+isrcs+media&fmt=json",
            encode(mbid)
        );
        let recording: Recording = get(self.http, &url)?;
        Ok(to_candidate(recording))
    }

    /// Completes the winning match: fetches the full recording (search
    /// results list only some of its releases), picks the original release
    /// from all of them, and adds that release's label and catalog number.
    /// Keeps the match's identity (provider and score).
    pub fn complete(&self, candidate: &mut Candidate) -> Result<(), LookupError> {
        let mbid = candidate
            .provider_ref
            .split('/')
            .next()
            .unwrap_or_default()
            .to_string();
        let full = self.recording(&mbid)?;
        candidate.fields = full.fields;
        candidate.provider_ref = full.provider_ref;
        candidate.preference = full.preference;
        self.add_labels(candidate)
    }

    /// Matches the search results and completes the best match. A recording
    /// the best match names can have no usable release (only compilations
    /// or DJ mixes), so when the best match yields no album, the next
    /// matches that are about as good (up to three in all) are tried, and
    /// the first with an album wins. If none has one, the best match's
    /// completed data is kept. Never overwrites anything: the result is
    /// still only a set of suggestions.
    pub fn best_complete(
        &self,
        query: &Query,
        candidates: Vec<Candidate>,
        strictness: f64,
    ) -> Result<Option<Match>, LookupError> {
        const MAX_TRIES: usize = 3;
        const CONFIDENCE_WINDOW: f64 = 0.1;
        let ranked = ranked_matches(query, candidates, strictness);
        let Some(top) = ranked.first().map(|m| m.confidence) else {
            return Ok(None);
        };
        let mut first: Option<Match> = None;
        for mut found in ranked
            .into_iter()
            .filter(|m| m.confidence >= top - CONFIDENCE_WINDOW)
            .take(MAX_TRIES)
        {
            self.complete(&mut found.candidate)?;
            let has_album = found
                .candidate
                .fields
                .iter()
                .any(|(field, _)| *field == MetadataField::Album);
            if has_album {
                return Ok(Some(found));
            }
            first.get_or_insert(found);
        }
        Ok(first)
    }

    /// Adds the label and catalog number of the candidate's chosen release
    /// (one more request, so only for the match that won).
    pub fn add_labels(&self, candidate: &mut Candidate) -> Result<(), LookupError> {
        let Some(release) = candidate
            .fields
            .iter()
            .find(|(field, _)| *field == MetadataField::Album)
            .and_then(|_| release_id(candidate))
        else {
            return Ok(());
        };
        let url = format!("{BASE}/release/{}?inc=labels&fmt=json", encode(&release));
        let labels: ReleaseLabels = get(self.http, &url)?;
        if let Some(info) = labels.label_info.first() {
            if let Some(label) = &info.label {
                candidate
                    .fields
                    .push((MetadataField::Label, label.name.clone()));
            }
            if let Some(catno) = info
                .catalog_number
                .as_deref()
                .filter(|c| !c.is_empty() && *c != "[none]")
            {
                candidate
                    .fields
                    .push((MetadataField::CatalogNumber, catno.to_string()));
            }
        }
        Ok(())
    }
}

/// The release MBID stored in a candidate's ref (`recording/release`).
fn release_id(candidate: &Candidate) -> Option<String> {
    candidate
        .provider_ref
        .split_once('/')
        .map(|(_, release)| release.to_string())
}

fn to_candidate(recording: Recording) -> Candidate {
    let mut fields = Vec::new();
    if let Some(isrc) = recording.isrcs.first() {
        fields.push((MetadataField::Isrc, isrc.clone()));
    }
    let release = recording.releases.iter().min_by_key(|r| release_order(r));
    let mut provider_ref = recording.id.clone();
    let preference = release.map_or(4, release_rank);
    let mut year = None;
    // A compilation's title, date, and track number describe the
    // compilation, not the track, so only ISRCs are kept from one.
    if let Some(release) = release.filter(|r| !is_compilation(r)) {
        provider_ref = format!("{}/{}", recording.id, release.id);
        fields.push((MetadataField::Album, release.title.clone()));
        if let Some(date) = release.date.as_deref().filter(|d| !d.is_empty()) {
            fields.push((MetadataField::ReleaseDate, date.to_string()));
            year = year_of(date);
        }
        if let Some(number) = track_number(release) {
            fields.push((MetadataField::TrackNumber, number));
        }
    }
    // Without a usable release date, the year the recording first came out
    // anywhere still says when it is from.
    if let Some(year) = year.or_else(|| recording.first_release_date.as_deref().and_then(year_of)) {
        fields.push((MetadataField::Year, year));
    }
    Candidate {
        provider: PROVIDER,
        provider_ref,
        title: recording.title,
        artists: recording
            .artist_credit
            .into_iter()
            .map(|credit| credit.name)
            .collect(),
        duration_secs: recording.length.map(|ms| ms / 1000),
        disambiguation: recording.disambiguation.filter(|d| !d.is_empty()),
        fields,
        provider_score: None,
        max_confidence: 1.0,
        preference,
    }
}

fn year_of(date: &str) -> Option<String> {
    date.get(..4)
        .filter(|y| y.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
}

/// Compilations and DJ mixes: their title, date, and track number describe
/// the collection, not the track.
fn is_compilation(release: &Release) -> bool {
    release.group.as_ref().is_some_and(|g| {
        g.secondary_types
            .iter()
            .any(|t| matches!(t.as_str(), "Compilation" | "DJ-mix" | "Mixtape/Street"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::fake::FakeHttp;
    use crate::{best_match, matching::DEFAULT_STRICTNESS, ranked_matches};

    #[test]
    fn searches_and_matches_by_title_artist_and_duration() {
        let http = FakeHttp::new(vec![
            (
                "/recording?query=",
                200,
                include_str!("../tests/fixtures/mb_search.json").into(),
            ),
            (
                "/recording/",
                200,
                include_str!("../tests/fixtures/mb_recording.json").into(),
            ),
            (
                "/release/",
                200,
                include_str!("../tests/fixtures/mb_release.json").into(),
            ),
        ]);
        let mb = MusicBrainz::new(&http);
        let query = Query {
            title: "One More Time (Original Mix)".into(),
            artist: "Daft Punk".into(),
            duration_secs: Some(321),
        };
        let candidates = mb.search(&query).expect("search");
        assert!(candidates.len() >= 5);
        let mut found = best_match(&query, candidates, DEFAULT_STRICTNESS).expect("match");
        assert_eq!(found.candidate.duration_secs, Some(320));
        mb.complete(&mut found.candidate).expect("complete");
        let fields: Vec<_> = found.candidate.fields.iter().map(|(f, _)| *f).collect();
        assert!(fields.contains(&MetadataField::Album));
        assert!(fields.contains(&MetadataField::Label));
        assert!(
            !fields.contains(&MetadataField::CatalogNumber),
            "[none] is dropped"
        );

        let requests = http.requests.lock().expect("lock");
        assert!(requests[0].contains("recording%3A%22one%20more%20time%22"));
        assert!(requests[0].contains("artist%3A%22daft%20punk%22"));
    }

    #[test]
    fn prefers_the_original_single_over_compilations() {
        let http = FakeHttp::new(vec![(
            "/recording/",
            200,
            include_str!("../tests/fixtures/mb_recording.json").into(),
        )]);
        let candidate = MusicBrainz::new(&http)
            .recording("1611a62a-bc3b-491f-bc56-75565ca42c38")
            .expect("lookup");
        let album = candidate
            .fields
            .iter()
            .find(|(f, _)| *f == MetadataField::Album)
            .map(|(_, v)| v.as_str());
        assert_eq!(album, Some("One More Time"));
        assert!(
            candidate
                .fields
                .contains(&(MetadataField::ReleaseDate, "2001-02-14".into()))
        );
        assert!(
            candidate
                .fields
                .contains(&(MetadataField::TrackNumber, "1".into()))
        );
    }

    // Recorded from the live API with the aliases and artist details
    // stripped (see tests/fixtures/README.md).
    const TITANIUM_SEARCH: &str = include_str!("../tests/fixtures/mb_titanium_search.json");
    const REMIX_SEARCH: &str = include_str!("../tests/fixtures/mb_titanium_remix_search.json");
    const TITANIUM_RECORDING: &str = include_str!("../tests/fixtures/mb_titanium_recording.json");
    const ALESSO_RECORDING: &str = include_str!("../tests/fixtures/mb_alesso_recording.json");
    const TITANIUM: &str = "0069c0f7-9274-4b4b-a10e-110b90a4bcc0";
    const ALESSO_REMIX: &str = "b3cfd5ac-ba56-4228-8d70-45de7cf4d180";

    fn search_candidates(body: &str) -> Vec<Candidate> {
        let http = FakeHttp::new(vec![("/recording?query=", 200, body.into())]);
        MusicBrainz::new(&http)
            .search(&Query {
                title: "x".into(),
                ..Query::default()
            })
            .expect("search")
    }

    fn query(title: &str, artist: &str, secs: u64) -> Query {
        Query {
            title: title.into(),
            artist: artist.into(),
            duration_secs: Some(secs),
        }
    }

    fn field(candidate: &Candidate, wanted: MetadataField) -> Option<&str> {
        candidate
            .fields
            .iter()
            .find(|(f, _)| *f == wanted)
            .map(|(_, v)| v.as_str())
    }

    fn recorded(mbid: &'static str, body: &str) -> Candidate {
        let http = FakeHttp::new(vec![(mbid, 200, body.into())]);
        MusicBrainz::new(&http).recording(mbid).expect("recording")
    }

    #[test]
    fn the_original_mix_is_not_matched_to_a_remix() {
        let candidates = search_candidates(TITANIUM_SEARCH);
        let found = best_match(
            &query("Titanium (Original Mix)", "David Guetta feat. Sia", 245),
            candidates,
            DEFAULT_STRICTNESS,
        )
        .expect("match");
        assert!(found.candidate.provider_ref.starts_with(TITANIUM));
        assert!((found.confidence - 1.0).abs() < 1e-9);

        // The remix search returns only "(Alesso remix)" recordings. The
        // original track must not take any of them, even though they carry
        // the same artists and the title is a prefix.
        let remixes = search_candidates(REMIX_SEARCH);
        assert!(
            ranked_matches(
                &query("Titanium", "David Guetta feat. Sia", 245),
                remixes,
                DEFAULT_STRICTNESS
            )
            .is_empty()
        );
    }

    #[test]
    fn a_remix_is_matched_to_its_own_recording() {
        let remixes = search_candidates(REMIX_SEARCH);
        let ranked = ranked_matches(
            &query("Titanium (Alesso Remix)", "David Guetta, Sia", 403),
            remixes,
            DEFAULT_STRICTNESS,
        );
        // Both Alesso recordings match; the DJ-mix excerpts (about 5 minutes)
        // are outside the length tolerance's best matches and rank lower.
        assert!(ranked.len() >= 2);
        assert!(ranked[0].candidate.title.to_lowercase().contains("alesso"));
        assert!((ranked[0].confidence - 1.0).abs() < 1e-9);
        assert_eq!(ranked[0].candidate.duration_secs, Some(403));
        // The same remix does not match the plain recordings.
        let plain = search_candidates(TITANIUM_SEARCH);
        assert!(
            ranked_matches(
                &query("Titanium (Alesso Remix)", "David Guetta", 245),
                plain,
                DEFAULT_STRICTNESS
            )
            .is_empty()
        );
    }

    #[test]
    fn a_remix_single_is_preferred_over_later_compilations() {
        let candidate = recorded(ALESSO_REMIX, ALESSO_RECORDING);
        // Seven releases: the 2011 French remix single, three more singles,
        // and two Serious Beats 69 compilations (2012) and a US promo.
        assert_eq!(
            field(&candidate, MetadataField::Album),
            Some("Titanium: Remixes")
        );
        assert_eq!(
            field(&candidate, MetadataField::ReleaseDate),
            Some("2011-11-21")
        );
        assert_eq!(field(&candidate, MetadataField::Year), Some("2011"));
        assert_eq!(field(&candidate, MetadataField::TrackNumber), Some("2"));
        assert_eq!(field(&candidate, MetadataField::Isrc), Some("GB28K1100170"));
        assert!(candidate.provider_ref.contains("/6e2c6ae1"));
    }

    #[test]
    fn the_earliest_full_date_wins_over_a_bare_year_and_vinyl_sides() {
        // 25 releases of the album track in 2011 and later compilations. The
        // earliest entry is a vinyl release dated only "2011" whose track is
        // "B6": the old ranking chose it and suggested track number "B6".
        let candidate = recorded(TITANIUM, TITANIUM_RECORDING);
        assert_eq!(
            field(&candidate, MetadataField::ReleaseDate),
            Some("2011-08-24")
        );
        assert_eq!(field(&candidate, MetadataField::Year), Some("2011"));
        let number = field(&candidate, MetadataField::TrackNumber).expect("number");
        assert!(number.chars().all(|c| c.is_ascii_digit()), "{number}");
        let album = field(&candidate, MetadataField::Album).expect("album");
        assert!(
            album.to_lowercase().starts_with("nothing but the beat"),
            "{album}"
        );
        // The "Ultimate" worldwide digital edition has the same date, but the
        // standard album is preferred over it: the Australian CD.
        assert!(
            candidate.provider_ref.contains("/ec59611a"),
            "{}",
            candidate.provider_ref
        );
        assert_eq!(album, "Nothing but the Beat");
        assert_eq!(field(&candidate, MetadataField::TrackNumber), Some("12"));
    }

    #[test]
    fn near_miss_artist_names_are_not_matched() {
        let candidates = search_candidates(TITANIUM_SEARCH);
        // A real name that is close to, but not, the credited artist.
        assert!(
            ranked_matches(
                &query("Titanium", "David Getty", 245),
                candidates.clone(),
                DEFAULT_STRICTNESS
            )
            .is_empty()
        );
        // A typo still matches, with confidence a little under 1.
        let found = best_match(
            &query("Titanium", "David Guettta", 245),
            candidates,
            DEFAULT_STRICTNESS,
        )
        .expect("typo matches");
        assert!(found.candidate.provider_ref.starts_with(TITANIUM));
        assert!(found.confidence < 1.0 && found.confidence > 0.85);
    }

    #[test]
    fn only_compilations_give_the_year_but_no_album() {
        let search = include_str!("../tests/fixtures/mb_search.json");
        let first = search_candidates(search).remove(0);
        assert_eq!(first.title, "One More Time");
        assert_eq!(field(&first, MetadataField::Album), None);
        assert_eq!(field(&first, MetadataField::TrackNumber), None);
        assert_eq!(field(&first, MetadataField::Year), Some("2007"));
    }

    #[test]
    fn tries_the_next_match_when_the_best_has_no_album() {
        let search = r#"{"recordings":[
            {"id":"aaaa","title":"Hold On","length":300000,"artist-credit":[{"name":"MPH"}],
             "first-release-date":"2019","releases":[]},
            {"id":"bbbb","title":"Hold On","length":303000,"artist-credit":[{"name":"MPH"}],
             "releases":[]}]}"#;
        let comp_only = r#"{"id":"aaaa","title":"Hold On","length":300000,
            "artist-credit":[{"name":"MPH"}],"first-release-date":"2019",
            "releases":[{"id":"r1","title":"Club Hits","status":"Official","date":"2019-03-01",
              "release-group":{"primary-type":"Album","secondary-types":["Compilation"]},
              "media":[{"format":"CD","tracks":[{"number":"4","position":4}]}]}]}"#;
        let original = r#"{"id":"bbbb","title":"Hold On","length":303000,
            "artist-credit":[{"name":"MPH"}],"first-release-date":"2018-05-04",
            "releases":[{"id":"r2","title":"Hold On","status":"Official","date":"2018-05-04",
              "country":"XW",
              "release-group":{"primary-type":"Single"},
              "media":[{"format":"Digital Media","tracks":[{"number":"1","position":1}]}]}]}"#;
        let http = FakeHttp::new(vec![
            ("/recording?query=", 200, search.into()),
            ("/recording/aaaa", 200, comp_only.into()),
            ("/recording/bbbb", 200, original.into()),
            ("/release/r2", 200, r#"{"label-info":[]}"#.into()),
        ]);
        let mb = MusicBrainz::new(&http);
        let q = query("Hold On", "MPH", 300);
        let candidates = mb.search(&q).expect("search");
        let found = mb
            .best_complete(&q, candidates, DEFAULT_STRICTNESS)
            .expect("lookup")
            .expect("match");
        assert_eq!(found.candidate.provider_ref, "bbbb/r2");
        assert_eq!(
            field(&found.candidate, MetadataField::Album),
            Some("Hold On")
        );
        assert_eq!(field(&found.candidate, MetadataField::Year), Some("2018"));
    }

    #[test]
    fn reports_server_errors() {
        let http = FakeHttp::new(vec![(
            "/recording?query=",
            503,
            r#"{"error":"busy"}"#.into(),
        )]);
        let err = MusicBrainz::new(&http)
            .search(&Query {
                title: "x".into(),
                ..Query::default()
            })
            .expect_err("503");
        assert!(matches!(err, LookupError::Status { status: 503, .. }));
    }
}
