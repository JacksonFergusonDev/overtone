//! Deciding whether a search result is the same track as a file.
//!
//! Ported from OneTagger's `MatchingUtils`
//! (<https://github.com/Marekkon5/onetagger>, `crates/onetagger-tagger/src/lib.rs`,
//! GPL-3.0, by Marekkon5), which is GPL-3.0 like Overtone. The cleaning steps,
//! the attribute list, exact-then-fuzzy title matching, artist matching, and
//! the defaults (strictness 0.7, 30 s duration tolerance) follow it.
//! Differences: step 2 matches a leading article without the leading space
//! OneTagger's pattern requires (which made it a no-op after trimming), and
//! diacritics are folded with Unicode decomposition instead of `unidecode`.
//!
//! Additions beyond OneTagger, from comparing with beets and Picard (see
//! `engineering/decisions/metadata-lookup.md`):
//!
//! - Version qualifiers ("(Skrillex Remix)", "(Instrumental)", "(Live)") must
//!   agree between the file and the candidate, so a remix never describes the
//!   original and the reverse. beets only down-weights bracketed text; here a
//!   conflict rules the candidate out.
//! - Artists are scored, not just accepted: the primary artist must match
//!   closely (a stricter per-name threshold than the title's), and a match on
//!   a secondary artist alone counts for less. This keeps cover versions and
//!   near-miss names from getting full confidence.
//! - Track length lowers confidence beyond a grace period, using beets'
//!   `track_length_grace` (10 s) and `track_length_max` (30 s) and its
//!   weights (track length 2.0 of 8.0 with title 3.0 and artist 3.0), from
//!   `beets/autotag/distance.py` and `config_default.yaml` (MIT, Adrian
//!   Sampson; see `THIRD-PARTY-NOTICES.md`).

use std::sync::LazyLock;

use regex::Regex;
use strsim::normalized_levenshtein;
use unicode_normalization::UnicodeNormalization;

/// OneTagger's default strictness: the lowest title or artist similarity
/// (0 to 1) that still counts as a match.
pub const DEFAULT_STRICTNESS: f64 = 0.7;
/// OneTagger's default duration tolerance.
pub const MAX_DURATION_DIFFERENCE_SECS: u64 = 30;
/// Duration gaps up to this many seconds cost nothing (beets
/// `track_length_grace`: the same song differs by encoder padding or a
/// trimmed intro).
pub const DURATION_GRACE_SECS: u64 = 10;
/// Beets' `track_length_max`: the gap at which the length penalty is full.
const DURATION_PENALTY_MAX_SECS: f64 = 30.0;
/// The share of confidence a full length penalty takes away: beets weights
/// track length 2.0 against 3.0 each for title and artist.
const DURATION_WEIGHT_SHARE: f64 = 2.0 / 8.0;
/// The lowest similarity (0 to 1) of a single artist name that counts as the
/// same artist. Stricter than the title's: names are short, so one letter is
/// a different artist ("Calvin Harris", "Calvin Hart") more often than a typo.
pub const ARTIST_NAME_STRICTNESS: f64 = 0.85;
/// A match on a secondary credit (a featured artist or the second of two
/// names) only, not the primary artist, keeps this share of its similarity.
const SECONDARY_ARTIST_FACTOR: f64 = 0.9;

const ATTRIBUTES_TO_REMOVE: [&str; 23] = [
    "(intro)",
    "(clean)",
    "(intro clean)",
    "(dirty)",
    "(intro dirty)",
    "(clean extended)",
    "(intro outro)",
    "(extended)",
    "(instrumental)",
    "(quick hit)",
    "(club version)",
    "(radio version)",
    "(club)",
    "(radio)",
    "(main)",
    "(radio edit)",
    "(ck cut)",
    "(super cut)",
    "(mega cutz)",
    "(snip hitz)",
    "(jd live cut)",
    "(djcity intro)",
    "(vdj jd edit)",
];

static ARTICLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(a|an|the) ").expect("regex"));
static ORIGINAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"((\(|\[)*)original( (mix|version|edit))*((\)|\])*)$").expect("regex")
});
static FEAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r" (\(|\[)?(feat|ft)\.? .+?(\)|\]|\(|$)").expect("regex"));

/// Step 1: lowercase, dashes to spaces, single spaces.
fn step1(input: &str) -> String {
    let mut out = input.to_lowercase().replace('-', " ");
    while out.contains("  ") {
        out = out.replace("  ", " ");
    }
    out.trim().to_string()
}

/// Step 2: drop a leading a/an/the.
fn step2(input: &str) -> String {
    ARTICLE.replace(input, "").into_owned()
}

/// Step 3: drop a trailing "original mix/version/edit".
fn step3(input: &str) -> String {
    ORIGINAL.replace(input, "").into_owned()
}

/// Step 4: drop DJ-pool attributes such as "(clean)" or "(extended)".
fn step4(input: &str) -> String {
    let mut out = input.to_string();
    for attribute in ATTRIBUTES_TO_REMOVE {
        out = out.replace(attribute, "");
    }
    out
}

/// Step 5: drop "feat." and "ft." credits.
fn step5(input: &str) -> String {
    FEAT.replace(input, "").into_owned()
}

/// Step 6: drop "edit".
fn step6(input: &str) -> String {
    input.replace("edit", "")
}

/// Step 7: drop punctuation and fold accents.
fn step7(input: &str) -> String {
    remove_special(input)
}

const STEPS: [fn(&str) -> String; 7] = [step1, step2, step3, step4, step5, step6, step7];

/// Removes punctuation and folds accented letters to ASCII where possible.
pub fn remove_special(input: &str) -> String {
    const SPECIAL: &str = ".,()[]&_\"'-/\\^";
    let mut out: String = input.chars().filter(|c| !SPECIAL.contains(*c)).collect();
    out = out.replace("  ", " ");
    fold(out.trim())
}

fn fold(input: &str) -> String {
    input
        .nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect()
}

/// A title cleaned for searching.
pub fn clean_title(input: &str) -> String {
    let out = step1(input);
    let out = step2(&out);
    let out = step3(&out);
    let out = step4(&out);
    let out = step1(&out);
    let out = step5(&out);
    step1(&out)
}

/// A title cleaned for comparing.
pub fn clean_title_matching(input: &str) -> String {
    step7(&step6(&clean_title(input)))
}

/// An artist cleaned for searching (no "feat." credits).
pub fn clean_artist_searching(input: &str) -> String {
    step5(&step1(input)).trim().to_string()
}

/// Splits an artist tag into artists on the usual separators.
pub fn split_artists(input: &str) -> Vec<String> {
    static SEP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\s*(,|;|&|/|\bx\b|\bvs\.?|\bfeat\.?|\bft\.?|\band\b)\s*").expect("regex")
    });
    SEP.split(input)
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_string)
        .collect()
}

/// How well the file's artists match a candidate's credits (0 to 1), or
/// `None` when no artist is close enough.
///
/// Every name is compared with every credit, and with the credits split on
/// "&", "feat." and so on (MusicBrainz often credits "Years & Years" as one
/// name), and the whole lists are compared too. The file's first artist is the
/// primary one: a match on it scores its similarity, a match on another
/// artist only scores [`SECONDARY_ARTIST_FACTOR`] of it, so a cover by a
/// featured artist doesn't outrank the original.
pub fn artist_score(file: &[String], candidate: &[String]) -> Option<f64> {
    let file_names = clean_artists_ordered(file);
    let mut candidate_names = clean_artists_ordered(candidate);
    if file_names.is_empty() || candidate_names.is_empty() {
        return None;
    }
    let candidate_whole = candidate_names.join(" ");
    let parts: Vec<String> = candidate
        .iter()
        .flat_map(|credit| split_artists(credit))
        .map(|name| clean_artist(&name))
        .collect();
    candidate_names.extend(parts);
    candidate_names.push(candidate_whole);
    let best = |name: &str| {
        candidate_names
            .iter()
            .map(|c| name_similarity(name, c))
            .fold(0.0, f64::max)
    };
    let primary = best(&file_names[0]);
    let secondary =
        file_names[1..].iter().map(|n| best(n)).fold(0.0, f64::max) * SECONDARY_ARTIST_FACTOR;
    let whole = best(&file_names.join(" "));
    let score = primary.max(secondary).max(whole);
    (score >= ARTIST_NAME_STRICTNESS).then_some(score)
}

fn clean_artist(input: &str) -> String {
    let lower = remove_special(&input.to_lowercase());
    let lower = lower.trim();
    let lower = lower.strip_prefix("the ").unwrap_or(lower);
    lower.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_artists_ordered(input: &[String]) -> Vec<String> {
    input
        .iter()
        .map(|a| clean_artist(a))
        .filter(|a| !a.is_empty())
        .collect()
}

fn name_similarity(a: &str, b: &str) -> f64 {
    if a == b {
        1.0
    } else {
        normalized_levenshtein(a, b)
    }
}

/// Whether two durations are within the tolerance. Unknown durations match.
pub fn match_duration(a_secs: Option<u64>, b_secs: Option<u64>) -> bool {
    match (a_secs, b_secs) {
        (Some(a), Some(b)) if a > 0 && b > 0 => a.abs_diff(b) <= MAX_DURATION_DIFFERENCE_SECS,
        _ => true,
    }
}

/// How much of its confidence a candidate keeps for its length: all of it
/// within [`DURATION_GRACE_SECS`], then falling linearly with the gap to
/// `1 - 2/8` at the 30 s tolerance's end. Unknown lengths keep everything.
pub fn duration_factor(a_secs: Option<u64>, b_secs: Option<u64>) -> f64 {
    match (a_secs, b_secs) {
        (Some(a), Some(b)) if a > 0 && b > 0 => {
            let over = a.abs_diff(b).saturating_sub(DURATION_GRACE_SECS) as f64;
            1.0 - DURATION_WEIGHT_SHARE * (over / DURATION_PENALTY_MAX_SECS).min(1.0)
        }
        _ => 1.0,
    }
}

/// How well a candidate title matches the file's title: 1.0 for an exact
/// match after some number of cleaning steps, otherwise the fuzzy
/// similarity of the fully cleaned titles, or `None` below `strictness`.
pub fn title_score(file_title: &str, candidate_title: &str, strictness: f64) -> Option<f64> {
    let clean = |steps: usize, input: &str| {
        STEPS[..steps]
            .iter()
            .fold(input.to_string(), |acc, step| step(&acc))
    };
    for steps in 0..STEPS.len() {
        if clean(steps, file_title) == clean(steps, candidate_title) {
            return Some(1.0);
        }
    }
    let score = normalized_levenshtein(
        &clean_title_matching(candidate_title),
        &clean_title_matching(file_title),
    );
    (score >= strictness).then_some(score)
}

/// Words that only describe how a track is cut or marked, not which
/// recording it is: "Original Mix", "Extended Mix", "Radio Edit", "Clean",
/// "2011 Remaster". A qualifier made only of these never separates versions.
const NEUTRAL_WORDS: &[&str] = &[
    "original",
    "extended",
    "club",
    "radio",
    "album",
    "single",
    "main",
    "version",
    "mix",
    "edit",
    "clean",
    "dirty",
    "explicit",
    "intro",
    "outro",
    "short",
    "long",
    "full",
    "dj",
    "remaster",
    "remastered",
    "digital",
    "mono",
    "stereo",
    "vocal",
    "cut",
    "quick",
    "hit",
    "super",
    "mega",
    "snip",
    "hitz",
    "ck",
    "jd",
    "djcity",
    "vdj",
    "in",
    "out",
];
/// Words that make a qualifier a different recording, with no name to
/// compare: only the word itself is the key.
const TYPE_WORDS: &[&str] = &[
    "instrumental",
    "acapella",
    "acappella",
    "cappella",
    "live",
    "acoustic",
    "demo",
    "cover",
    "karaoke",
];
/// Words that mark a qualifier as a version when other words name it
/// ("Skrillex Remix", "Bachata Version"); dropped from the key.
const GENERIC_WORDS: &[&str] = &[
    "remix", "rmx", "remixed", "mix", "edit", "version", "rework", "reworked", "refix", "remake",
];
const VERSION_WORDS: &[&str] = &["vip", "dub", "bootleg", "flip", "mashup"];

static BRACKETS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\(\[]([^\)\]]*)[\)\]]").expect("regex"));

fn words(input: &str) -> Vec<String> {
    remove_special(&input.to_lowercase())
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

fn is_neutral_word(word: &str) -> bool {
    NEUTRAL_WORDS.contains(&word) || (word.len() == 4 && word.chars().all(|c| c.is_ascii_digit()))
}

/// Whether a qualifier only describes the cut ("Extended Mix"), so it
/// can be dropped before comparing titles.
fn is_neutral_qualifier(text: &str) -> bool {
    let words = words(text);
    !words.is_empty() && words.iter().all(|w| is_neutral_word(w))
}

/// The version a qualifier names, or `None` when it names none (neutral cuts,
/// featured artists, "Part 2"). The key is the remixer or version name, empty
/// for a bare "Remix".
fn qualifier_key(text: &str) -> Option<String> {
    let words = words(text);
    let first = words.first()?;
    if matches!(
        first.as_str(),
        "feat" | "ft" | "featuring" | "with" | "prod"
    ) {
        return None;
    }
    if words.iter().all(|w| is_neutral_word(w)) {
        return None;
    }
    let types: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|w| TYPE_WORDS.contains(w))
        .collect();
    if !types.is_empty() {
        return Some(types.join(" "));
    }
    let names_a_version = words
        .iter()
        .any(|w| GENERIC_WORDS.contains(&w.as_str()) || VERSION_WORDS.contains(&w.as_str()));
    names_a_version.then(|| {
        words
            .iter()
            .filter(|w| !GENERIC_WORDS.contains(&w.as_str()))
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    })
}

/// The qualifiers of a title: bracketed text and what follows " - ".
fn qualifiers(title: &str) -> Vec<String> {
    let mut out: Vec<String> = BRACKETS
        .captures_iter(title)
        .map(|c| c[1].to_string())
        .collect();
    let rest = BRACKETS.replace_all(title, "");
    out.extend(rest.split(" - ").skip(1).map(str::to_string));
    out
}

/// The versions a title names (remixes, instrumentals, live takes).
pub fn version_keys(title: &str) -> Vec<String> {
    qualifiers(title)
        .iter()
        .filter_map(|q| qualifier_key(q))
        .collect()
}

/// The versions a MusicBrainz disambiguation comment names ("live, 2001",
/// "instrumental"). Only clear markers count, not "part of ... DJ-mix".
pub fn disambiguation_version_keys(disambiguation: &str) -> Vec<String> {
    disambiguation
        .split(',')
        .map(str::trim)
        .filter(|part| !part.to_lowercase().starts_with("part of"))
        .filter(|part| {
            words(part).iter().any(|w| {
                TYPE_WORDS.contains(&w.as_str())
                    || matches!(w.as_str(), "remix" | "rmx" | "vip" | "bootleg" | "rework")
            })
        })
        .filter_map(qualifier_key)
        .collect()
}

/// Whether two sets of version keys name different versions: a version one
/// side has and the other lacks, or two different remixers. A bare "Remix"
/// is compatible with any named remix.
pub fn versions_conflict(a: &[String], b: &[String]) -> bool {
    let covered = |key: &String, other: &[String]| {
        other
            .iter()
            .any(|o| o == key || o.is_empty() || key.is_empty())
    };
    a.iter().any(|k| !covered(k, b)) || b.iter().any(|k| !covered(k, a))
}

fn is_removable_qualifier(text: &str) -> bool {
    is_neutral_qualifier(text) || qualifier_key(text).is_some()
}

/// A title without its version and cut qualifiers ("Hold On (Extended Mix)"
/// and "Hold On - Radio Edit" become "Hold On"), so cuts compare equal and
/// the duration decides between them. Run after the versions were checked to
/// agree, so "(Alesso Remix)" on both sides drops out too.
fn strip_qualifiers(title: &str) -> String {
    let without_brackets = BRACKETS.replace_all(title, |caps: &regex::Captures| {
        if is_removable_qualifier(&caps[1]) {
            String::new()
        } else {
            caps[0].to_string()
        }
    });
    let mut parts = without_brackets.split(" - ");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        if !is_removable_qualifier(part) {
            out.push_str(" - ");
            out.push_str(part);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn numbers(title: &str) -> Vec<String> {
    let mut out: Vec<String> = clean_title_matching(title)
        .split_whitespace()
        .filter(|w| w.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .collect();
    out.sort();
    out
}

/// Scores a candidate title against the file's like [`title_score`], after
/// ruling out candidates that name another version ("Hold On (Skrillex
/// Remix)" for "Hold On", an instrumental for the vocal track) or another
/// number ("Part 2", "Vol. 3"), and ignoring neutral cuts such as
/// "(Extended Mix)". `disambiguation` is the candidate's comment, if any.
pub fn title_match(
    file_title: &str,
    candidate_title: &str,
    disambiguation: Option<&str>,
    strictness: f64,
) -> Option<f64> {
    let mut candidate_versions = version_keys(candidate_title);
    if let Some(comment) = disambiguation {
        candidate_versions.extend(disambiguation_version_keys(comment));
    }
    if versions_conflict(&version_keys(file_title), &candidate_versions) {
        return None;
    }
    let file = strip_qualifiers(file_title);
    let candidate = strip_qualifiers(candidate_title);
    if numbers(&file) != numbers(&candidate) {
        return None;
    }
    title_score(&file, &candidate, strictness)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artists(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn cleans_titles_like_onetagger() {
        assert_eq!(clean_title("Hold On (Original Mix)"), "hold on");
        assert_eq!(clean_title("Rhyme Dust (Extended)"), "rhyme dust");
        assert_eq!(clean_title("Paper Planes (feat. Someone)"), "paper planes");
        assert_eq!(clean_title("The Prayer"), "prayer");
        assert_eq!(
            clean_title_matching("Café-Del Mar (Radio Edit)"),
            "cafe del mar"
        );
    }

    #[test]
    fn exact_after_cleaning_scores_one() {
        assert_eq!(
            title_score("Hold On (Original Mix)", "Hold On", 0.7),
            Some(1.0)
        );
        assert_eq!(title_score("Get Dumb", "get dumb", 0.7), Some(1.0));
        let fuzzy = title_score("Wicked & Dark", "Wicked and Dark", 0.7).expect("fuzzy");
        assert!(fuzzy > 0.7 && fuzzy < 1.0);
        assert_eq!(title_score("Hold On", "Let Go", 0.7), None);
    }

    #[test]
    fn matches_artists_across_separators_and_case() {
        assert_eq!(
            artist_score(
                &artists(&["Sub Focus", "bbyclose"]),
                &artists(&["sub focus"])
            ),
            Some(1.0)
        );
        assert_eq!(
            artist_score(
                &split_artists("Chase & Status"),
                &artists(&["Chase", "Status"])
            ),
            Some(1.0)
        );
        // One credit holding both names.
        assert_eq!(
            artist_score(
                &split_artists("Years & Years"),
                &artists(&["Years & Years"])
            ),
            Some(1.0)
        );
        assert_eq!(
            artist_score(&artists(&["The Prodigy"]), &artists(&["Prodigy"])),
            Some(1.0)
        );
        assert_eq!(
            artist_score(&artists(&["Koven"]), &artists(&["Pendulum"])),
            None
        );
    }

    #[test]
    fn near_miss_artists_do_not_match() {
        // One word apart: a different artist, not a typo.
        assert_eq!(
            artist_score(&artists(&["Calvin Harris"]), &artists(&["Calvin Hart"])),
            None
        );
        // The old containment rule accepted a prefix of another name.
        assert_eq!(
            artist_score(&artists(&["Sub"]), &artists(&["Sub Focus"])),
            None
        );
        assert_eq!(
            artist_score(&artists(&["Eli"]), &artists(&["Elisabeth"])),
            None
        );
        // A one-letter typo or spacing difference still matches, with less
        // than full confidence.
        let typo = artist_score(&artists(&["Daft Punk"]), &artists(&["DaftPunk"])).expect("typo");
        assert!(typo > 0.85 && typo < 1.0);
    }

    #[test]
    fn a_secondary_artist_alone_scores_lower() {
        // A cover credited to the featured artist only.
        let file = split_artists("David Guetta feat. Sia");
        assert_eq!(
            artist_score(&file, &artists(&["David Guetta", "Sia"])),
            Some(1.0)
        );
        let cover = artist_score(&file, &artists(&["Sia"])).expect("secondary match");
        assert!((cover - 0.9).abs() < 1e-9);
    }

    #[test]
    fn long_durations_cost_confidence_after_the_grace_period() {
        assert!((duration_factor(Some(300), Some(310)) - 1.0).abs() < 1e-9);
        assert!(duration_factor(Some(300), Some(320)) < 1.0);
        assert!(
            (duration_factor(Some(300), Some(330)) - (1.0 - 2.0 / 8.0 * 20.0 / 30.0)).abs() < 1e-9
        );
        assert!((duration_factor(None, Some(330)) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn finds_the_versions_a_title_names() {
        assert_eq!(version_keys("Titanium (Alesso Remix)"), ["alesso"]);
        assert_eq!(version_keys("Titanium - Alesso Rmx"), ["alesso"]);
        assert_eq!(version_keys("Track [Instrumental]"), ["instrumental"]);
        assert_eq!(version_keys("Track (Live in Paris)"), ["live"]);
        assert_eq!(version_keys("Track (Bachata version)"), ["bachata"]);
        assert_eq!(version_keys("Track (Remix)"), [""]);
        // Cuts, featured artists, and part numbers name no version.
        assert!(version_keys("Track (Extended Mix)").is_empty());
        assert!(version_keys("Track (Original Mix) (feat. Sia)").is_empty());
        assert!(version_keys("Track - Radio Edit").is_empty());
        assert!(version_keys("Track (2011 Remaster)").is_empty());
        assert!(version_keys("Track (Part 2)").is_empty());
        assert_eq!(disambiguation_version_keys("live, 2001-05-05"), ["live"]);
        assert!(disambiguation_version_keys("part of \u{201c}Mix\u{201d} DJ-mix").is_empty());
        assert!(disambiguation_version_keys("album").is_empty());
    }

    #[test]
    fn a_version_one_side_lacks_is_a_conflict() {
        let keys = |t: &str| version_keys(t);
        assert!(versions_conflict(
            &keys("Hold On (Skrillex Remix)"),
            &keys("Hold On")
        ));
        assert!(versions_conflict(
            &keys("Hold On"),
            &keys("Hold On (Skrillex Remix)")
        ));
        assert!(versions_conflict(
            &keys("Hold On (Alesso Remix)"),
            &keys("Hold On (Skrillex Remix)")
        ));
        assert!(!versions_conflict(
            &keys("Hold On (Alesso Remix)"),
            &keys("Hold On - Alesso Rmx")
        ));
        assert!(!versions_conflict(
            &keys("Hold On (Remix)"),
            &keys("Hold On (Alesso Remix)")
        ));
        assert!(!versions_conflict(
            &keys("Hold On (Extended Mix)"),
            &keys("Hold On")
        ));
    }

    #[test]
    fn title_match_separates_versions_and_ignores_cuts() {
        let score = |file: &str, candidate: &str| title_match(file, candidate, None, 0.7);
        assert_eq!(score("Hold On (Extended Mix)", "Hold On"), Some(1.0));
        assert_eq!(
            score("Hold On - Radio Edit", "Hold On (Original Mix)"),
            Some(1.0)
        );
        assert_eq!(score("Titanium (2011 Remaster)", "Titanium"), Some(1.0));
        assert_eq!(
            score("Titanium (Alesso Remix)", "Titanium (Alesso remix)"),
            Some(1.0)
        );
        assert_eq!(score("Titanium", "Titanium (Alesso remix)"), None);
        assert_eq!(score("Titanium (Alesso Remix)", "Titanium"), None);
        // OneTagger's cleaning dropped "(instrumental)" and matched these.
        assert_eq!(score("Track (Instrumental)", "Track"), None);
        // Fuzzy matching accepted a long title plus "(VIP)" at about 0.77.
        assert_eq!(
            score("Some Long Track Name", "Some Long Track Name (VIP)"),
            None
        );
        assert_eq!(score("Track Part 2", "Track Part 1"), None);
        assert_eq!(score("Vol. 3 Anthem", "Vol. 3 Anthem"), Some(1.0));
        // A live recording's disambiguation separates it from the studio track.
        assert_eq!(title_match("Track", "Track", Some("live"), 0.7), None);
        assert_eq!(
            title_match("Track (Live)", "Track", Some("live"), 0.7),
            Some(1.0)
        );
        assert_eq!(
            title_match("Track", "Track", Some("radio edit"), 0.7),
            Some(1.0)
        );
    }

    #[test]
    fn splits_artist_tags() {
        assert_eq!(
            split_artists("Bou, Irah feat. Kanine & Trigga"),
            ["Bou", "Irah", "Kanine", "Trigga"]
        );
        assert_eq!(split_artists("Sammy Virji"), ["Sammy Virji"]);
    }

    #[test]
    fn duration_tolerance() {
        assert!(match_duration(Some(300), Some(320)));
        assert!(!match_duration(Some(300), Some(400)));
        assert!(match_duration(None, Some(400)));
    }
}
