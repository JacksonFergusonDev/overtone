# Metadata lookup

Decided November 27, 2026. Phase 6 step 5 ([plan](../plans/metadata-and-conversion.md#step-5-metadata-lookup)). Implemented in `crates/metadata` (`overtone-metadata`), `overtone_audio::analysis::fingerprint`, and `overtone_core::lookup`.

## Decision

- Lookups only add pending suggestions through the provenance model ([step 2](../plans/metadata-and-conversion.md#step-2-per-field-metadata-provenance)). They fill factual fields (album, release date, year, label, catalog number, ISRC, track number, and the store's genre as `store_genre`) and never Comment, Grouping, or Genre.
- Providers, in lookup order: **AcoustID** (when an application key is set) identifies the recording from a Chromaprint fingerprint, then **MusicBrainz** (always available, no key) supplies the data; when AcoustID found the recording, the MusicBrainz text search is skipped. **Discogs** (when a personal token is set) adds labels, catalog numbers, and styles, which it covers best for electronic music.
- Matching is ported from OneTagger's `MatchingUtils` (GPL-3.0, attributed in `matching.rs`): titles are cleaned step by step (lowercase, articles, "original mix", DJ-pool attributes, "feat."), an exact match after any step scores 1.0, otherwise normalized Levenshtein at strictness 0.7 or better; an artist must match; durations must be within 30 s. Two additions: equal scores go to the closest duration (gaps within 3 s count as equal, so the DJ's exact version wins over a radio edit) and then to the most original release, and Discogs results are capped at confidence 0.8 because Discogs returns releases, not tracks.
- Matching goes beyond OneTagger in four ways, found by comparing with beets and Picard (see [Comparison](#comparison-with-beets-and-picard)). A candidate that names another version is ruled out: "Hold On (Skrillex Remix)" never describes "Hold On" and the reverse, an instrumental never describes the vocal track, and a MusicBrainz disambiguation such as "live" counts. Neutral cuts ("Extended Mix", "Radio Edit", "2011 Remaster") are ignored when comparing titles, so an extended file matches the plain MusicBrainz title, and the duration picks between cuts. Different numbers ("Part 1", "Part 2") rule a candidate out. Artists are scored instead of accepted: the first artist must match at 0.85 similarity or better, and a match on a featured or secondary artist alone keeps 0.9 of its score, which stops covers and near-miss names ("Calvin Harris", "Calvin Hart") from matching at full confidence. Confidence is title score times artist score times a length factor that is 1.0 up to a 10 s gap and falls to 0.75 at 30 s.
- MusicBrainz picks the release to describe a match from the full recording (search results list only some releases). The order is: not a compilation or DJ mix, then official before promo, bootleg, and pseudo releases, then single, EP, or album, then a standard edition before a deluxe, expanded, "Ultimate", or anniversary one, then the earliest date (a full date before a bare year of the same year), then worldwide, then Europe, then one country, then digital before CD before vinyl, then the release ID. Compilations and DJ mixes never supply album, date, or track number, because those describe the collection. The track number is the position on the disc, never a vinyl side such as "B6". When no release is usable, the recording's first release year still gives a Year suggestion.
- When the best MusicBrainz match yields no album (every release is a compilation), the next matches within 0.1 confidence are tried, up to three, and the first with an album wins.
- Each lookup is recorded per track and provider (`lookup_runs`), so a run without arguments only searches tracks a chosen provider hasn't searched. Failed requests aren't recorded, so they are retried next time. A provider that refuses its credentials (401, 403, or AcoustID's "invalid API key") is turned off for the rest of the run.

## Crates

| Need | Chosen | Why | Rejected |
|---|---|---|---|
| HTTP | `ureq` 3.5 (rustls, gzip, json) | Blocking, small, no async runtime; lookups are sequential because every provider rate limits | `reqwest` (pulls in tokio for no gain), OneTagger's `onetagger-platforms` (unpublished, scrapers, tokio, rspotify) |
| Fingerprint | `rusty-chromaprint` 0.3.0 (MIT) | Pure Rust Chromaprint; `preset_test2` is algorithm 2, fpcalc's default (checked: `id() == 1`) | Shelling out to `fpcalc` (another binary to bundle) |
| String similarity | `strsim` 0.11 (MIT) | What OneTagger's matching uses | |
| Title cleaning | `regex` 1.12 | OneTagger's patterns | |

Accent folding uses Unicode decomposition (`unicode-normalization`, already in the workspace) instead of OneTagger's `unidecode`. AcoustID's URL-safe base64 is a 20-line encoder in `acoustid.rs`.

## Rate limits and the User-Agent

`UreqHttp` keeps at least 1.1 s between requests to MusicBrainz and Discogs and 0.35 s to AcoustID, and backs off (2, 4, 8 s) on 429 and 503 answers. A MusicBrainz lookup costs three requests (search, full recording, release labels), so about 3.5 s per track.

The User-Agent is `Overtone/<version> ( <contact> )`, as MusicBrainz asks. The contact defaults to the maintainer's address, compiled in from `OVERTONE_DEFAULT_LOOKUP_CONTACT` (set in the committed `.cargo/config.toml` `[env]`, so every build, including release builds from this repository, carries the maintainer's public address; a release environment can override it), and `overtone-cli meta config --contact` replaces it. During development MusicBrainz answered about half of all requests with 503 "busy" whether or not the User-Agent carried a contact (six requests 5 s apart: three 200s and three 503s, split evenly between the two forms), so overload, not the missing contact, is the cause. The backoff gets lookups through.

## Verification

Unit tests run every provider against recorded responses: MusicBrainz search, recording, and release responses captured live for a well-known track (`tests/fixtures/`), and Discogs and AcoustID bodies written from their documented formats, because both need credentials. A live run on a synthetic file tagged "Daft Punk - One More Time" (320 s) matched through MusicBrainz. Live Discogs and AcoustID runs need a token and a key and are on the [manual verification checklist](../manual-verification.md). Fingerprints are tested to match across FLAC, 24-bit WAV, and Opus (through ffmpeg) of the same audio and to differ for different audio.

## Comparison with beets and Picard

Both are album taggers; Overtone matches single tracks, so only their track-level and release-selection parts apply. Neither is ported as code; the length rule and weights come from beets (MIT) and are noted in `THIRD-PARTY-NOTICES.md`, and Picard (GPL-2.0-or-later) supplies the country and format preferences as ideas.

| What | beets (`autotag/distance.py`) | Picard (`matching.py`, `mbjson.py`) | Overtone before | Overtone now |
|---|---|---|---|---|
| Score shape | Weighted distance over fields (title 3, artist 3, length 2) | Tiers: identifiers (ISRC, recording ID), similarity, preferences | Title score only; artist and duration pass or fail | Title x artist x length factor |
| Length | Free to 10 s, full penalty at 30 s | Saturates at 30 s; large gaps lower confidence further | Pass or fail at 30 s | beets' grace and maximum, as a confidence factor |
| Bracketed text | Down-weighted by pattern (0.3), never a veto | Compared as part of the title | Kept in the fuzzy score; a long title plus "(VIP)" scored 0.77; "(instrumental)" was deleted | Named versions must agree, cuts are ignored |
| Artist | String distance, weight 3 | Similarity of artist credits; penalty when the artist clearly differs | Any name equal, contained, or 0.7 fuzzy | Primary artist at 0.85, secondary at 0.9 of that |
| Release choice | Preferred countries and media; optional original year | Preferred release types, countries, formats; discouraged types skip a release | Official single/EP/album, then the lexically oldest date | Same plus status, date precision, country, format, vinyl track numbers |
| Identifiers | MusicBrainz track ID gives distance 5 | ISRC confirms a track (1.0 match, 0.5 unknown) | None | None: the query carries no ISRC or MBID yet |

Not taken: beets' `lastgenre` (Overtone never suggests Genre, and `store_genre` comes from Discogs styles as the store lists them), beets' album-level assignment, and Picard's configurable preference lists (Overtone's order is fixed for a DJ library, not a setting).

## Measurement

On 2026-12-01, 40 random tracks from the `local/music` clones (House, Garage, DnB; mostly remixes and bootlegs) were looked up in MusicBrainz with the previous matching and the new matching against the same recorded live responses (about 1.5 s between requests, a generic User-Agent). Both matched the same 24 tracks; the new matching changed the suggestions for 8 of 40 (32 identical), and none got worse in the spot check:

- Three tracks' vinyl-side track numbers became plain positions ("A4" to "4", "C2" to "2"), one of them a Fred again.. track.
- Four tracks (two remixes, a bootleg, and an extended original) that only appear on compilations in MusicBrainz now get a Year suggestion from the recording's first release instead of nothing.
- Calibre "Fire & Water" (409 s) got album, label, catalog number, and date from the next candidate, after the closest-length one had only compilation releases. That candidate has no length in MusicBrainz, so confirm the single by ear before accepting (it is on the manual checklist).
- Knock2 "fast n slow" gained a catalog number from a different, equally old release.

The sample has few tracks that the old matching got wrong, because the old matching already rejected most remix mismatches by title length. The version, near-miss artist, and edition rules are covered by the recorded-response tests rather than this sample.

## Known limits

- MusicBrainz data quality varies. When the three closest candidates all have only compilation releases, the match yields only ISRC and Year.
- The edition rule is a title heuristic: a standard album whose own title contains "Bonus" or "Anniversary" is treated as special, and a deluxe edition is chosen when it is the only official release.
- A file whose artist tag names only the remixer (not the credited artists) doesn't match; matching an artist from the title is not attempted.
- Discogs search has no durations, so its matches rest on artist and title alone.
