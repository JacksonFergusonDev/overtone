# Collection import matching

The matcher proposes explanations and destinations for organization that already exists. The DJ approves the mapping. [Import workflow](collection-import.md) · [Evaluation](collection-import-evaluation.md)

## Compare labels without changing identity

Keep three values separate. The literal source path identifies a folder on disk. A comparison key helps find similarly named labels. A destination vibe ID is the durable target of an approved decision. Preserve source path components and original display labels. A match never changes the uniqueness and hashtag behavior of the existing [VibePath slug](../../crates/model/src/vibe.rs).

For exact comparison, use Unicode canonical normalization, default case folding, and trimmed, collapsed whitespace. Normalize again after folding. Compare complete path segments in context. Keep punctuation, accents, digits, and modifiers meaningful for equality. Punctuation and accent variants can enter the review as weaker evidence or as explicit dictionary aliases. Disclose distinct source labels when they produce the same comparison key. [Unicode normalization](https://unicode.org/faq/normalization.html)

Reuse `unicode-normalization` for canonical normalization. Verify full case folding with test vectors, including composed/decomposed accents, Greek sigma, and German sharp S. During implementation, check whether an existing workspace dependency exposes the necessary folding API. If another dependency is needed, evaluate candidates such as `caseless` and ICU4X against the repo's dependency criteria and measure viable alternatives on Apple Silicon before adoption. [caseless](https://docs.rs/caseless/latest/caseless/) · [ICU4X case mapping](https://docs.rs/icu_casemap/latest/icu_casemap/)

## Recognize conventions across branches

- Collect branch features from eligible audio counts, direct tracks versus descendant tracks, relative depths, sibling labels, and subtree shapes. Album, artist, and disc tags and disc-like names can support a proposal to index a branch without making vibes. Use missing or inconsistent tags as a reason to show less certainty.
- Identify recurring sibling sets in comparable parents, such as `My Favourite` alongside `Everything Else` under several genre branches. Start with a deterministic comparison of sibling sets and level. Use shape or metadata to support a close match and expose one-sided cases separately. Show the branches, matched labels, and examples supporting the proposal. Repetition can establish a shared folder role while every branch retains its own destination.
- Match labels within the current source role and plausible destination parent. Cross-branch equality of labels such as `Rollers` contributes little evidence of shared membership. If overlapping rules or credible interpretations disagree, expose choices in the preview. An explicit folder mapping remains available for sparse or flat layouts.

## Resolve candidate destinations

Evaluate these rules in order. A saved rule that targets a missing vibe returns an unresolved destination for review.

1. **Explicit branch decision.** Honor the most specific approved mapping or exception, including a decision to keep two labels distinct.
2. **Scoped approved alias.** Use per-collection aliases, limited to the parent or folder role where they were approved. Store target IDs and a rule revision. Show the source of the decision in a repeat preview.
3. **Exact comparison match.** Within the plausible destination parent, surface existing labels with the same comparison key. Show a collision if several distinct sources converge.
4. **Known genre alias.** In a genre context, a complete normalized name can resolve to a reviewed genre entry. Use its canonical key for comparison. Overtone can keep a display name such as `DnB`. Show the matched alias and ask before combining distinct branches or existing memberships.
5. **Fuzzy suggestion.** Surface possible typo corrections for review. Leave fuzzy-only choices unchecked. Show competing candidates or abstain if the best match is weak or close to the runner-up.

Maintain a small versioned dictionary as data, with an ID, canonical term, aliases, scope, and source for each entry. Seed `drum and bass` with variants including `DnB`, `Drum n Bass`, `Drum & Bass`, and `D&B` from Wikidata's English structured aliases. Check for ambiguous keys and let a collection's deliberate choices take precedence. Ship the reviewed data locally and record the source revision when adding entries. [Wikidata entry](https://www.wikidata.org/wiki/Q188994#labels) · [Wikidata licensing](https://www.wikidata.org/wiki/Wikidata:Licensing)

MusicBrainz provides genre names, aliases, and relationships. If the reviewed dictionary needs broader coverage, consider a pinned extract of verified core tables, including `genre` and `genre_alias`. Core data is CC0. User genre associations are supplementary and carry different terms. Use genre relationships as context, and preserve qualifiers such as `Liquid DnB`. [MusicBrainz drum and bass](https://musicbrainz.org/genre/462f9321-6103-49c9-b6db-96219bce6f62) · [Core tables](https://github.com/metabrainz/musicbrainz-server/blob/master/lib/MusicBrainz/Server/Constants.pm#L613-L654) · [Data license](https://musicbrainz.org/doc/About/Data_License)

Use the existing workspace `strsim` crate for typo suggestions. Damerau–Levenshtein handles omitted characters and adjacent transpositions such as `Drmu and Bass`. Bound work by collecting distinct labels and plausible candidates first. Gate suggestions on a small raw edit distance, normalized score, token and length compatibility, and separation from the runner-up. Protect short acronyms, numeric components such as `CD1` versus `CD2`, and meaning-bearing qualifiers. Use deterministic sorting. Partial or token-set matching can make `Bass` and `Bass House` look equivalent, so reserve it for search interfaces. Tune thresholds on labeled development libraries and measure the result on held-out libraries. [Workspace dependencies](../../Cargo.toml) · [Existing metadata matcher](../../crates/metadata/src/matching.rs) · [strsim](https://docs.rs/strsim/latest/strsim/)

beets uses both absolute distance and a margin over the next candidate in its import recommendations. RapidFuzz is a benchmark candidate if similarity scoring is measured to dominate import time. Nucleo's subsequence ranking is relevant to a searchable picker. [beets matching options](https://beets.readthedocs.io/en/latest/reference/config.html#autotagger-matching-options) · [RapidFuzz](https://docs.rs/rapidfuzz/latest/rapidfuzz/) · [Nucleo](https://docs.rs/nucleo-matcher/latest/nucleo_matcher/)

## Match crates and playlists to vibes

A crate or playlist is matched to a vibe, never to a folder. The candidates are the vibes this import can reach: every vibe already in the catalog, each vibe a folder would create, and each vibe another crate or playlist in the same import was given. Candidates with the same slug are one candidate, and its tracks are the union of what feeds it. This way a crate can match without any folder in the import, a repeat import matches against the catalog as it is now, and linked DJ sync can use the same candidates later. The code is in [vibe_matching.rs](../../crates/core/src/collection_import/vibe_matching.rs).

Use the same Unicode comparison keys and reviewed genre IDs for folders, Serato crates and Rekordbox playlists. A candidate's names are its vibe path, the paths of the folders that feed it, and the labels of the groups already mapped to it. Compare complete paths, and let a single-level crate name match a nested level. A flattened folder contributes evidence for its parent. Skip and index-only rules stop branch evidence. Each track counts once per candidate, and a branch includes its nested vibes.

A match by complete name needs at least 60% of the group's unique references in the branch. Unavailable references count toward the denominator. This lets a single-track selection match a large branch when the names agree. Require a ten percentage point lead over the next candidate. A tie calls for individual review.

With no qualifying name match, compare direct membership using intersection over union, with the same 60% minimum and lead. If the last levels also have the same name, treat the result as a name match, because DJs often file one group under different parents on disk and in DJ software. Otherwise show it as overlap evidence for an individual decision, and require two shared tracks. A differently named gig crate can share every track with a vibe and still deserve its own.

When no vibe matches, pair undecided groups from different apps that have the same name and at least 60% of their tracks in common. Both are offered the same new vibe. Leave them for review if an app has two candidates.

Bulk approval of matches requires name evidence. Bulk creation of separate vibes checks for valid, distinct destinations and excludes matched groups. Both exclude groups containing skipped or unavailable tracks and preserve explicit rules. Applying the import still requires the DJ's approval.

Overtone's own exports carry no new evidence, because it wrote them from your vibes. Leave every group under the top-level `Overtone` crate or playlist folder out of suggestions, pairing and bulk actions unless the DJ maps it.
