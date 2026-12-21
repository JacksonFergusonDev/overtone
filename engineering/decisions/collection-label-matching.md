# Case folding and suggestions for collection labels

Use Unicode canonical decomposition, full default case folding, canonical recomposition, and whitespace normalization for comparison keys. Keep source paths as literal path components. Database vibe IDs and existing slug behavior continue to define the destinations used by imports and exports. [Matching plan](../plans/collection-import-matching.md)

## Unicode case folding

Caseless 0.2.2 uses Unicode 16 data with an iterator API. It is MIT-licensed and its only dependency is the project's existing Unicode normalization crate. Its upstream project maintains the generated tables. It does not declare an MSRV, so the spike compiled it using Overtone's pinned Rust 1.100.1. The standard library's full case-fold API is unstable on that toolchain. Rust's stable lowercase mapping misses multi-character folds. [Caseless](https://github.com/unicode-rs/rust-caseless) · [Rust tracking issue](https://github.com/rust-lang/rust/issues/157000)

ICU4X 2.4.0 is maintained by the Unicode Consortium, requires Rust 1.88, and uses Unicode-3.0. Its compiled data is useful when an application needs broader locale support. The single folding task pulled in more runtime and data crates. The older unicode-casefold crate points users to Caseless. [ICU4X manifest](https://docs.rs/crate/icu_casemap/2.4.0/source/Cargo.toml) · [unicode-casefold](https://github.com/lambda-fairy/unicode-casefold)

A release-mode spike on Apple Silicon ran both candidates on the same 30,000 generated labels. The set repeated mixed English labels, Greek sigma, composed and decomposed accents, sharp S, full-width characters, and digits. Canonical normalization and whitespace collapse were included for both candidates. The candidates produced identical keys on the spike inputs. Median time over nine passes was 12.2 ms for Caseless and 14.9 ms for ICU4X. Choose Caseless for this scope and revisit when Rust stabilizes its equivalent.

## Label proposals

The [reviewed genre seeds](../../crates/core/src/collection_import/genre_aliases.json) use pinned CC0 Wikidata revisions and complete labels. Ambiguous shorthand such as `Garage` stays separate from `UK Garage`. A reviewed alias can suggest an existing vibe ID or a shared spelling when comparable folders appear together. Inferred typos use the workspace's MIT-licensed strsim 0.11.1 and are limited to comparable sibling labels or existing children of the mapped parent. Phase one leaves inferred aliases and typos as explicit choices. [Wikidata licensing](https://www.wikidata.org/wiki/Wikidata:Licensing) · [strsim](https://docs.rs/strsim/0.11.1/strsim/)

Require the same token count and numeric characters for typo candidates, a minimum length of five, at most two edits, and a normalized score of at least 0.84. Use existing destinations, a reviewed alias, or a substantially larger sibling as additional evidence. Offer up to three alternatives within 0.06 of the best result. These are conservative starting values for evaluation, rather than an accuracy claim.

An index-only hint can come from two or more numbered disc folders or indexed album tags that agree across at least 80 percent of a folder with at least three tracks. The latter also requires the album title as a complete span of the directory name. Both remain explicit choices in the preview.
