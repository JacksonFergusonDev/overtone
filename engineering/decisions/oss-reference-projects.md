# Open source projects to port from or study

This survey lists open source projects that Overtone can port code from or use for ideas, sorted by whether their license is compatible with Overtone's GPL-3.0-only license. Licenses come from GitHub's SPDX field plus each repo's LICENSE file or source headers, read on 2026-11-30. Activity is the repo's last push date on that day. Recheck the license of any file before copying it.

Projects already evaluated elsewhere in `engineering/decisions/` are not repeated here: triseratops (MPL-2.0), rbox (GPL-3.0-only), rekordcrate (MPL-2.0), ReTraktor, Backspn, OneTagger (GPL-3.0, matching already ported), lossless-checker (GPL-3.0), flaccheck (MIT), flac-detective, Spek, serato-connect-rs (MIT), Cueit (MIT), traktor-nml (MIT), traktor-nml-utils (GPL-3.0), pyrekordbox (MIT), Beat This! (MIT), rusty-chromaprint, rubato, lofty, and symphonia.

## Compatibility rules

**Can port code:** GPL-3.0-only, GPL-3.0-or-later, GPL-2.0-or-later and LGPL-2.1-or-later (take the "or later" option), LGPL-3.0, MIT, BSD, ISC, Apache-2.0, Zlib, MPL-2.0, CC0, and the Unlicense.

**Ideas only, no code:** GPL-2.0-only, AGPL (combinable with GPLv3 under section 13, but the network clause then applies to the combined work), EPL without a GPL secondary-license designation, non-commercial licenses such as CC BY-NC, repos with no license file, and proprietary software.

**Attribution when porting:**

- MIT, BSD, and ISC: keep the copyright and permission notice in the ported file or in a third-party notices file. rbxport keeps these texts in `docs/licenses/`, which is a good pattern to copy.
- Apache-2.0: keep the license text, mark changed files, and carry over any NOTICE file.
- MPL-2.0: copyleft applies per file. Ported or modified MPL files stay MPL-2.0 with their headers. MPL section 3.3 permits combining them in a GPL-3.0 binary.
- GPL-2.0-or-later and LGPL-2.1-or-later: relicense under GPLv3 through the "or later" option and keep the original copyright headers. Check each file's header, because a project-level statement is not enough.

## DJ library formats: Rekordbox, Serato, Traktor, and Engine DJ

### rbxport

[chrisle/rbxport](https://github.com/chrisle/rbxport) is the highest-value find. It uses Overtone's stack: Rust crates plus Tauri 2, React, and TypeScript, with TanStack Virtual for track browsing.

- **License:** GPL-2.0-or-later (`LICENSING.md` and `LICENSE`; GitHub shows NOASSERTION). Can port as GPLv3. It vendors Rubber Band v4 (GPL-2.0-or-later), which Overtone has no use for.
- **Activity:** created 2026-09-25, 434 stars, not archived. It is young, so expect API churn.
- **Relevant crates:** `rbl-db` (reads and writes the SQLCipher `master.db`: `write/`, `key_tag.rs`, `my_tag_comment.rs`, `locate.rs`, `cipher.rs`), `rbl-backup` (backup archives, journal, and restore), `rbl-anlz` (ANLZ `.DAT`/`.EXT`/`.2EX` reader plus `write.rs` and `encode.rs`), `rbl-analysis` (`tempo.rs`, `downbeat.rs`, `key.rs`, `wave_creator.rs`, `blue_overview.rs`, `phrase.rs`), `rbl-onelibrary`, `rbl-pdb`, and `rbl-export`.
- **Docs:** `docs/reference/` covers auto-gain, waveform analysis, the USB export pipeline, backups, and library undo.
- **What to take:**
  - The `master.db` write path. It uses `rusqlite` with `bundled-sqlcipher-vendored-openssl`, the same approach as Overtone, so it is a second implementation to compare against `overtone-sync-rekordbox`.
  - The backup and restore journal design in `rbl-backup`.
  - The ANLZ encoder, which unlocks the optional Phase 5 follow-up for embedded cue and beatgrid inspection and any future beatgrid write.
  - UI patterns for virtualized library browsing, and its mock-library browser mode (`pnpm dev:web`), which matches Overtone's `import.meta.env.DEV && !isTauri()` mock.
- **Caveats:** it uses symphonia 0.5 and rubato 0.16, while Overtone pins symphonia 0.6.1 and rubato 3.0, so port the logic rather than the crates. The per-file headers in the `rbl-*` crates were not checked.
- **Overlap:** partial with the rbox-based My Tag work. The ANLZ, `master.db` write, and USB export parts are new to Overtone.

### Mixxx

[mixxxdj/mixxx](https://github.com/mixxxdj/mixxx) is a C++ DJ app with 7.5k stars and active development.

- **License:** GPL-2.0-or-later. The `LICENSE` file says "version 2 ... or (at your option) any later version", while the README says only "GPLv2" and GitHub shows NOASSERTION. Can port, but check each file's header, because the tree bundles third-party code under other licenses.
- **What to take:**
  - `src/track/serato/` (`markers.cpp`, `markers2.cpp`, `beatgrid.cpp`, `tags.cpp`, `cueinfoimporter.cpp`): reference parsing of the Serato `Markers_`, `Markers2`, and `BeatGrid` GEOB tags. It is the best cross-check for the deferred Serato cue and beatgrid work and for triseratops issues #42 to #46 (padding, newline-terminated `Markers2`, and trailing `BeatGrid` footer bytes).
  - The analyzers and beat code under `src/analyzer/` and `src/track/`, and the waveform renderers.
  - The Rekordbox library feature, for how USB exports are read.
- **Maps to:** `overtone-sync-serato` (cues and grids) and `crates/audio` (waveforms).

### Other DJ format projects

| Project | Language | License | Verdict | What to take |
| --- | --- | --- | --- | --- |
| [Holzhaus/serato-tags](https://github.com/Holzhaus/serato-tags) | Python | MIT | Can port | The spec behind triseratops and Mixxx's Serato parsing. Use it for byte-level fixtures. Last push 2023-09-11. |
| [bvandercar-vt/serato-tools](https://github.com/bvandercar-vt/serato-tools) | Python | MIT (GitHub shows NOASSERTION) | Can port | Parses and edits Serato cues, beatgrids, `database V2`, crates, smart crates (`.scrate`), and crate order. Reference for smart crate rule encoding, which Overtone ignores today, and `neworder.pref` edge cases. |
| [uklotzde/endjine](https://github.com/uklotzde/endjine) | Rust | MPL-2.0 (`Cargo.toml`, REUSE `LICENSES/`) | Can port, MPL per-file | Engine DJ library database. The cheapest path if Overtone adds an Engine DJ target. Maturity not verified. |
| [xsco/libdjinterop](https://github.com/xsco/libdjinterop) | C++ | LGPL-3.0 | Can port | Engine DJ database schemas and code. Same use as endjine. |
| [dylanljones/pyrekordbox](https://github.com/dylanljones/pyrekordbox) | Python | MIT | Can port | Already cited. Still the best documentation of the `master.db` schema, SQLCipher key, ANLZ, and XML. |
| [jviall/rekordbox-edit](https://github.com/jviall/rekordbox-edit) | Python | MIT | Can port | Bulk Rekordbox operations (relocate files, edit fields) built on pyrekordbox. Read it for safe-write patterns and real-world `master.db` corner cases. |
| [digital-dj-tools/dj-data-converter](https://github.com/digital-dj-tools/dj-data-converter) | Clojure | MIT | Can port | Mapping tables between Traktor NML, Rekordbox XML, and Serato for cue types, colors, key notation, and path normalization. Port the tables, not the code. Last push 2025-06-18. |
| [Segolene-Albouy/Traktor-NML-to-Rekordbox-XML](https://github.com/Segolene-Albouy/Traktor-NML-to-Rekordbox-XML) | Python | MIT | Can port | Small NML to XML mapping reference. Low priority. |
| [stuchain/CuePoint](https://github.com/stuchain/CuePoint) | Python | Apache-2.0 | Can port | Rekordbox library cleanup: missing or wrong key, BPM, and genre, and duplicates. Ideas for hygiene checks, keeping in mind that Overtone does not automate curation. |
| [evanpurkhiser/prolink-connect](https://github.com/evanpurkhiser/prolink-connect) | TypeScript | MIT | Can port | PRO DJ LINK network only. Outside Overtone's scope. |

## Spectral analysis and fake-lossless detection

Overtone already has a Welch spectrum, wall detection, and verdict thresholds in `crates/audio/src/analysis/verdict.rs`. These projects add detectors beyond a cutoff check.

- **[dasunNimantha/flaccheck](https://github.com/dasunNimantha/flaccheck)** (Rust, MIT, can port). Already surveyed. Take the MDCT quantization-residual detector and the brick-wall fingerprint as second signals when a cutoff is ambiguous, such as genuine low-passed dub material. These would feed the Warning versus Suspect decision.
- **mp3guessenc** (C, LGPL-2.1-or-later, can port). Source headers say "version 2.1 ... or (at your option) any later version". Upstream is on SourceForge; the GitHub copy is a mirror. It appears to read MP3 frame headers and bitstream data to identify the encoder and lowpass without decoding, which would give bitstream evidence for lossy-to-lossy upscales instead of only the bitrate versus cutoff table. Detection coverage was not verified from the source.
- **[Sg4Dylan/FLAD](https://github.com/Sg4Dylan/FLAD)** (Python, Apache-2.0, can port). Fake Lossless Audio Detector with an apparently different approach. Method not reviewed.
- **[alexkay/spek](https://github.com/alexkay/spek)** (C++, GPL-3.0, can port; "or later" not confirmed). Already cited. Its palette, axis and tick-label logic, and spectrogram scaling are useful for the spectrogram inspector, since users compare against Spek.
- **[c4dm/qm-dsp](https://github.com/c4dm/qm-dsp)** (C, GPL-2.0-or-later, can port). Key detection, tempo, and onset algorithms; the library behind Mixxx's key and BPM options. Last push 2022-05-11.
- **jmg049/Spectrograms** and **wavey-ai/mel-spec** (Rust, MIT). Spectrogram helpers. Overtone has its own renderer, so these are only useful for benchmarking.

## Key and BPM detection

Overtone currently reads key and BPM only from tags and DJ app libraries (see [key and BPM](key-and-bpm.md)). These projects would let it analyze untagged tracks.

- **[HLLMR-VENTURES/stratum-dsp](https://github.com/HLLMR-VENTURES/stratum-dsp)** (Rust, MIT OR Apache-2.0, can port or depend on). Version 1.0.0 on crates.io, 22 stars. Claims BPM detection (dual tempogram, Grosche et al.) at 87.7% within 2 BPM on 155 tracks, plus Krumhansl-Kessler key detection with Camelot output, HMM beat tracking, and BS.1770 loudness. On the testing ground it matched Serato's key on 33% of tracks and was within 0.5 BPM on 41%, mostly by halving drum and bass (see [key and BPM](key-and-bpm.md#analyzing-key-and-bpm-ourselves)). It uses symphonia 0.5 and is very new. Maps to `crates/audio` and `crates/model/src/key.rs`.
- **[mixxxdj/libkeyfinder](https://github.com/mixxxdj/libkeyfinder)** (C++, GPL-3.0-or-later, can port). The key detection algorithm used by Mixxx and many DJ tools, so its results are the community baseline to compare any Rust implementation against. A port is small. Last push 2024-11-25.
- **[CPJKU/madmom](https://github.com/CPJKU/madmom)** (Python). The code is BSD, but the model and data files are CC BY-NC-SA 4.0. Use the code ideas and do not use or redistribute the weights.
- **[aubio/aubio](https://github.com/aubio/aubio)** (C, GPL-3.0-or-later, can port). Onset, tempo, and pitch detection.
- **[twitchax/kord](https://github.com/twitchax/kord)** (Rust, MIT). A music theory crate, possibly useful for key naming and notation but not detection.
- **[mir-aidj/all-in-one](https://github.com/mir-aidj/all-in-one)** (Python, MIT code; weights license not verified). Music structure analysis. Overtone already has its own segmenter and Beat This!, so low priority.

## Taggers and library tools

- **[beetbox/beets](https://github.com/beetbox/beets)** (Python, MIT, can port). Study `autotag/distance` (weighted similarity across fields, a fuller version of what Overtone ported from OneTagger), `lastgenre` (genre canonicalization tree and whitelist), `duplicates`, `badfiles` (integrity checking through external decoders), the import session model, and path templates.
- **[metabrainz/picard](https://github.com/metabrainz/picard)** (Python, GPL-2.0-or-later per `pyproject.toml` and source headers, can port). Study release selection (preferred release type, country, and format), the tagging script functions, and the cluster and lookup flows. Maps to `crates/metadata`, where Overtone picks the most original release.
- **[quodlibet/mutagen](https://github.com/quodlibet/mutagen)** (Python, GPL-2.0-or-later, can port). Tag format reference for edge cases lofty misses.
- **[KDE/kid3](https://github.com/KDE/kid3)** (C++, GPL-2.0-or-later, can port). Reference for unusual tag combinations such as ID3v2.3 versus 2.4, APE, and Vorbis comments.
- **[arsenetar/dupeguru](https://github.com/arsenetar/dupeguru)** (Python, GPL-3.0). Duplicate resolution UX reference only; Overtone's duplicate review is already acoustic and pairwise.
- **[complexlogic/rsgain](https://github.com/complexlogic/rsgain)** (C++, BSD-style). ReplayGain 2.0 tagger. Low value because Overtone already uses `ebur128`.
- **[M-Igashi/mp3rgain](https://github.com/M-Igashi/mp3rgain)** (Rust, MIT). Lossless MP3 gain adjustment. Niche.

## Waveforms and UI

- **[katspaugh/wavesurfer.js](https://github.com/katspaugh/wavesurfer.js)** (TypeScript, BSD-3-Clause, can port). The regions, minimap, zoom, and timeline plugins are useful reference for the waveform scrubber. Take ideas, not the dependency.
- **[bbc/peaks.js](https://github.com/bbc/peaks.js)** (JavaScript, LGPL-3.0, can port). Zoomable overview and detail waveform with points and segments, useful if the player gains cue and region editing.
- **[bbc/audiowaveform](https://github.com/bbc/audiowaveform)** (C++, GPL-3.0, can port; "or later" not checked). Its peaks data format and multi-resolution zoom levels are a model for Overtone's cached peak blob.
- **[basharovV/musicat](https://github.com/basharovV/musicat)** (Svelte and Tauri, GPL-3.0, can port). Library table, smart playlists, folder watching, and a mini player. Only the README was reviewed.
- **[larevuegeek/rustmusic-desktop](https://github.com/larevuegeek/rustmusic-desktop)** (Rust, GPL-3.0). Hi-res player. Not reviewed.

rbxport is the stronger UI reference because it matches Overtone's stack.

## Music visualizers built on wgpu

Surveyed December 12, 2026 from their repositories and documentation. Nobody has run them or judged how they look yet. Any of them would need to pass the [visualizer guidelines](../visualizers.md), and Overtone would name and link its author wherever it's shown.

| Project | License | What it offers | Verdict |
| --- | --- | --- | --- |
| [Lactea](https://github.com/M0Rf30/lactea) by Gianluca Boiano | MIT or Apache-2.0 | Draws MilkDrop 2, MilkDrop 3, and projectM presets in pure Rust, into any wgpu texture, from raw audio. On wgpu 31, like Overtone. | **Try first**, as a dependency. Young (two months) and little used (12 stars). |
| [Fosfora](https://github.com/kevinraymond/fosfora) by Kevin Raymond | MIT or Apache-2.0 | 58 effects and 85 audio features. On wgpu 27, so effects have to be ported. | **Port two or three:** Polycephalum (slime mold), Symbiosis or Genesis (particle life), and Chaos (attractors). Its `docs/AUDIO-FEATURES.md` is worth reading for build and drop detection. |
| [Primordia](https://github.com/skulitom/primordia) | MIT | Slime mold, particle life, Lenia, and reaction-diffusion simulations. | Study, or port one simulation. |
| [Velo](https://github.com/g1lg1l/velo) | Libraries MIT or Apache-2.0, app GPL-3.0-or-later | Separates musical events much as Overtone does. | Study. Ask the author before using its visuals. |

- **Presets are licensed separately from Lactea.** Most MilkDrop presets never had a license, so don't bundle one before checking with its author. Lactea also contains BSD-3-Clause code from MilkDrop 2 and BeatDrop, whose notices have to ship with the app.
- **Suggested credits:** "MilkDrop presets drawn by Lactea, by Gianluca Boiano and contributors" and "Adapted from Fosfora by Kevin Raymond", each linking to the project, next to the visualizer's name in the app and in the changelog.
- **Not usable:** Vibe, par-particle-life, and MilkRust are AGPL, and PHANTOMa has no license.

## Top 5 to port or study next

1. **rbxport** (GPL-2.0-or-later): the same stack and the closest functional overlap. Study its ANLZ writer, `master.db` write path, backup journal, and waveform and tempo analysis before building the Phase 5 cue and beatgrid features. Check per-file headers first.
2. **Mixxx `src/track/serato/`** (GPL-2.0-or-later): proven parsing of Serato `Markers_`, `Markers2`, and `BeatGrid` with known quirks handled. Use it for the deferred cue and beatgrid work and to cross-check triseratops issues #42 to #46.
3. **stratum-dsp** (MIT or Apache-2.0) benchmarked against **libkeyfinder** (GPL-3.0-or-later): done. libkeyfinder matched Serato's key on 67% of tracks and stratum-dsp on 33%, so port libkeyfinder. See [analyzing key and BPM ourselves](key-and-bpm.md#analyzing-key-and-bpm-ourselves).
4. **flaccheck** (MIT) and **mp3guessenc** (LGPL-2.1-or-later): add MDCT-residual and MP3 encoder evidence to the spectral verdict, so genuine low-passed files separate more reliably from transcodes.
5. **endjine** (MPL-2.0) and **libdjinterop** (LGPL-3.0): the cheapest path to an Engine DJ sync target, if Overtone adds one.

## Port plan

The projects above are ported in waves, each package a separate worktree with its own owned files, so the work follows the roadmap instead of running ahead of it.

- **Wave 1 (done, December 2026):** rbxport's `master.db` write path against `overtone-sync-rekordbox` (fixed reading rows Rekordbox marks deleted); a read-only Serato cue, loop, and beatgrid reader from Mixxx, serato-tags, and serato-tools; a key and BPM analyzer spike (libkeyfinder, qm-dsp, aubio, stratum-dsp, and Beat This!, see [key and BPM](key-and-bpm.md)); and MP3 and AAC frame grid detection informed by flaccheck and flac-verifier's ideas (see [analyzer version 3](audio-quality-analysis.md#analyzer-version-3-frame-grid-detector)).
- **Wave 2 (done, December 2026):** mutagen (unsynchronisation) and kid3 behaviour for the tag writes that were refused, now all writable; beets length tolerance and Picard country and format preferences in lookup matching; serato-tools field codes for reading Serato smart crates; Spek's palette, level scale, and rulers for spectrograms (FLAD assessed and not ported, see [audio quality analysis](audio-quality-analysis.md)); and a Rust port of libkeyfinder that matches the C++ library on every `local/` track.
- **Wave 3 (with Phase 6 step 8b, relocation):** dj-data-converter and Traktor-NML-to-Rekordbox-XML mapping tables, and rekordbox-edit and pyrekordbox for moving files safely in `master.db`. Research done December 10, 2026 ([paths](../spikes/relocation/paths.md), [Rekordbox](../spikes/relocation/rekordbox.md)); the code lands with step 8b.
- **Wave 4 (with the USB export phase):** the rest of rbxport (ANLZ writer, `export.pdb`, the backup and restore journal), with Deep Symmetry's specs read only.
- **Wave 5 (UI polish):** wavesurfer.js, peaks.js, audiowaveform, Musicat, and rbxport's library browsing patterns.
- **Needs a product decision:** endjine and libdjinterop, only if Engine DJ becomes a sync target.
- **Skipped:** dupeguru, rsgain, mp3rgain, madmom, all-in-one, prolink-connect, kord, Spectrograms, and mel-spec. Overtone already covers what they offer, or they are outside its scope.

## Incompatible, but worth reading for ideas

- **[haivala/dj-usb-tkit](https://github.com/haivala/dj-usb-tkit)** (AGPL-3.0): Rust and Tauri USB export for CDJ/XDJ and Engine, with format conversion and USB repair.
- **[FraysKosher/flac-verifier](https://github.com/FraysKosher/flac-verifier)** (AGPL-3.0-or-later): the broadest detector set found, including per-codec TDAC and MDCT lattice checks, HE-AAC SBR, 16-in-24 padding, STREAMINFO MD5, and AccurateRip.
- **[MTG/essentia](https://github.com/MTG/essentia)** (AGPL-3.0): key profiles and spectral features.
- **madmom models** (CC BY-NC-SA 4.0): the code is BSD, but the models are non-commercial.
- **Deep Symmetry crate-digger, beat-link, and dysentery** (EPL-2.0 and EPL-1.0): no GPL secondary-license designation was found, so they are not GPL-compatible. They contain the Kaitai `.ksy` specs for Rekordbox PDB and ANLZ files.
- **[erikrichardlarson/unbox](https://github.com/erikrichardlarson/unbox)** (no license file): track history logger.
- **Fakin' The Funk, auCDtect, LAC, and Mp3tag**: proprietary.

## Not verified

- The per-file license headers in rbxport's `rbl-*` crates.
- mp3guessenc's detection coverage.
- FLAD's method, Musicat's UI code, and rustmusic-desktop in general.
- The license of the djl-analysis documentation site that rekordcrate links to. Treat it as read-only until checked.
