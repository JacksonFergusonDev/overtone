# Similar tracks plan

Status: proposed on January 1, 2027. Nothing is built.

Pick a track and ask "what sounds like this?". Overtone answers with two lists: tracks in your library, found by a model on your computer, and tracks you don't have, found by online services you turn on.

The starting point was a [survey of models and services](../spikes/track-similarity/research.md), which was written without seeing this codebase. [Changes from the survey](#changes-from-the-survey) lists where this plan departs from it and why.

## Pull requests

| PR | Scope | Depends on |
|---|---|---|
| [1: Choose the model](#pr-1-choose-the-model) | Benchmark of candidate models on real DJ tracks, and a decision document. No app changes | |
| [2: Library engine and CLI](#pr-2-library-engine-and-cli) | Model download, one stored vector per track, a background pass, `overtone-cli similar` | 1 |
| [3: Similar tracks in the app](#pr-3-similar-tracks-in-the-app) | The **Similar tracks** panel, and a sound match in Quick Double and Blocks | 2 |
| [4: Tracks you don't have](#pr-4-tracks-you-dont-have) | FreqBlog and ListenBrainz behind one interface, in the CLI and the panel | 3 for the panel only |

The provider code in PR 4 doesn't need the model, so it can be built alongside 1 to 3.

## Rules for the whole feature

- **Similar and mixable are different questions.** Lists are ordered by sound. Tempo and key are shown on each row and can be used as filters, both off by default. Quick Double keeps its own score for how well two tracks mix. Don't blend the two into one number.
- **Suggest, never file.** Results never assign a vibe, crate, or tag, as [AGENTS.md](../../AGENTS.md) requires.
- **Local means local.** Library matches need no network after the model download. Online services are off until the DJ turns each one on, and are asked only when the DJ opens the list for a track.
- **Say why.** A row shows what supports it, such as the sound match, the service that suggested it, or "played together in 4 sets" from [play history](../decisions/play-history.md).

## What Overtone already has

- **Beats, tempo, and key:** Beat This! and the libkeyfinder port, plus values from files and DJ apps, in `KeyBpm`. Nothing new is needed.
- **Running models:** `rten` 0.24 through `beat_this::RtenRuntime`, Core ML on Apple silicon (`crates/coreml`), pinned and verified downloads (`crates/audio/src/analysis/model_store.rs`), and a workflow that exports and publishes models (`.github/workflows/models.yml`).
- **Library passes:** `crates/core/src/music_pass.rs` has the pattern to copy: pending tracks, progress, cancel, and results marked stale by `audio_hash`.
- **Tempo and key matching:** `rankDeckBCandidates` in `app/src/lib/quickDouble.ts` scores tempo, key, and vocals. Quick Double and the Blocks track picker both use it.
- **Online lookups:** `crates/metadata` has MusicBrainz and Discogs clients, title matching that keeps remixes apart, rate limits, and an `Http` trait for recorded tests. `overtone_identify::Pace` stores request limits across restarts.

## PR 1: Choose the model

Nobody has measured these models on "which tracks would a DJ call similar", so measure before building. Write the harness in `engineering/spikes/track-similarity/` and the result in `engineering/decisions/track-similarity.md`.

### Candidates

| Candidate | Why | License |
|---|---|---|
| No model: tempo, key, genre, label | The baseline a model has to beat | |
| YAMNet embeddings | Track maps already download YAMNet on some computers. Check first whether the ONNX file exposes its embedding | Apache-2.0 |
| CLAP2-XS (320 values) | Cheapest CLAP2 that may be good enough | Apache-2.0 |
| CLAP2-S (512 values) | The survey's pick | Apache-2.0 |
| Discogs-EffNet | Quality reference only. It can't ship, see [license](#changes-from-the-survey) | CC BY-NC-SA 4.0 |

### Work

1. **Export.** Write `scripts/export_clap2_onnx.py` for the audio tower only, following `export_umxhq_onnx.py`: pinned versions, fixed input shape, printed hashes. There is no published ONNX for XS or S, only for Medium and Large.
2. **Check that it runs on `rten` 0.24.** This is the main technical risk. 0.24 has no `RMSNormalization`, `RotaryEmbedding`, or `Attention` operator (all three came in 0.25), so export with basic operators only. Compare with PyTorch: cosine similarity of at least 0.999 on 20 tracks. If it doesn't load, add `rten` 0.28 as a direct dependency beside the one `beat-this` 1.1.0 pins, and measure what the second copy costs in build time and app size.
3. **Choose what to listen to.** Compare one 30 s window, three 10 s windows, and six 10 s windows, placed evenly or on the drop sections Overtone already detects. Attention cost grows with the square of the window length, so short windows are also cheaper.
4. **Score against labels that exist.** Use pairs from play history (163 pairs played together more often than chance, 33 pairs mixed back to back in three or more sets) and tracks that share a vibe. Report how often a known partner is in the top 10 and top 25, by genre, with confidence intervals. Report same-artist results separately, because models tend to match an artist's mastering. History also reflects popularity and habit, so treat it as evidence and not truth.
5. **Blind listening.** For 20 seed tracks, mix the top 5 of each finalist in random order. The maintainer marks each as similar or not without seeing which model chose it.
6. **Measure cost on the M3:** seconds per track including decoding, peak memory, and download size.

### Done when

- A candidate beats the no-model baseline on both the labels and the listening test, with the confidence interval of the label difference above zero.
- It takes at most 1 s per track on the M3 and at most 500 MB of memory. If only speed fails, try Core ML before dropping a model.
- If nothing beats the baseline, stop here, record that, and go straight to PR 4.

Commit only totals. Track names and history from the maintainer's library stay in `local/`.

## PR 2: Library engine and CLI

- **Model file.** Publish the export to a `models-*` prerelease through `models.yml`. Pin its BLAKE3 hash, download it on first use with `download_verified`, and add it to `THIRD-PARTY-NOTICES.md`. From its configuration, the CLAP2-S audio tower has about 40 million parameters, so expect roughly 160 MB at full precision, close to the 158 MB of Track map models.
- **Analysis.** `crates/audio/src/analysis/embedding.rs` decodes the chosen windows, runs the model, and returns one normalized vector per track.
- **Storage.** A new migration adds `track_embeddings`, one row per track: model name, version, `audio_hash`, and the vector as bytes. A new model version or changed audio makes a row stale. Leave the vectors out of companion sync.
- **Search.** `crates/core/src/similar.rs` loads the vectors into one matrix and scans all of it. At 50,000 tracks and 512 values that is about 100 MB, so consider half precision or 8-bit storage only if a benchmark says it matters. Record the scan time at 10,000 and 50,000 tracks.
- **Results.** Leave out the track itself, missing files, and duplicates found by content hash. Attach tempo, key, shared vibes, and play history evidence.
- **Background pass.** Follow `music_pass.rs`: resumable, cancellable, and paused while audio is playing.
- **CLI.** `overtone-cli similar analyze` and `overtone-cli similar <track>`, with `--limit`, `--harmonic`, `--within-bpm`, and `--json`.
- **Tests.** Ranking, staleness, and filters run on made-up vectors with no model. One opt-in test checks the real model against stored reference output.
- **Docs.** `docs/similar-tracks.md` and a changelog note.

## PR 3: Similar tracks in the app

- **Where it opens.** **Find similar** in the track context menu and track details. It opens a panel that stays beside the library, so the DJ can preview a result and then search from that result.
- **Each row.** Title, artist, tempo, key, and a sound match in words (**Very close**, **Close**, **Related**), with cutoffs taken from PR 1. A raw percentage would suggest more precision than the model has.
- **Filters.** **Mixes in key**, **Within 6%**, a vibe scope, and **Hide same artist**. The first three reuse the Quick Double filters.
- **Actions.** Play, queue, open in Quick Double, and add to a block.
- **Quick Double and Blocks.** Add a **Sound** sort to both candidate lists, next to the existing score. This covers part of "suggestions for what can follow a block" in [PROGRESS.md](../../PROGRESS.md).
- **Not analyzed yet.** Opening the panel for a track without a vector analyzes that track first. Settings gets a card with the library pass, its progress, and the download size.
- **Checks.** Mock backend data, tests at the default and minimum window sizes, and entries in [manual verification](../manual-verification.md) for listening and layout.

## PR 4: Tracks you don't have

### Services

| Service | What it adds | Setup | Limits that matter |
|---|---|---|---|
| FreqBlog | Closest matches by sound, with tempo and key | The DJ's own key | 1,000 requests a month free. Free keys are for non-commercial use, one per person, and can't be shared |
| ListenBrainz Labs | What people play in the same listening session | None | Experimental, and thin for club music |

Measured on January 1, 2027, with 15 well-known club tracks: ListenBrainz found 9 by name, and only 3 of those had more than one similar recording, using its all-time data set. That is a small, informal check, but enough to rule it out as the only source.

### Work

1. **Coverage check first.** With a free FreqBlog key, look up 50 tracks across house, garage, and drum and bass, and record how many are found and how many of the top 5 sound right. Most claims about FreqBlog come from its own site. If fewer than half are found, build ListenBrainz and the label links below first, and reconsider.
2. **Interface.** A `SimilarProvider` trait in `crates/metadata`, built on the existing `Http` and matching code. FreqBlog is asked by ISRC, then by artist and title. ListenBrainz needs a MusicBrainz recording ID. The MusicBrainz client already returns one, but the library doesn't keep it as a field of its own, so store it.
3. **Merging.** Combine the lists by rank (reciprocal rank fusion), because the services' scores aren't comparable. Use the matching rules to merge duplicates and keep different remixes apart. Tracks already in the library are marked **In your library**.
4. **Links.** Each row opens a search for the artist and title on Beatport, Bandcamp, SoundCloud, or YouTube. These are ordinary web links and need no API.
5. **More on this label.** When a Discogs token is set, link to the release's label. This uses the existing client and works without either service.
6. **Storing answers.** Keep FreqBlog results with their source and date, show "Audio analysis by FreqBlog", and delete them when the DJ removes the key, as its [terms](https://freqblog.com/terms) require. Retry tracks it didn't know after a few weeks.
7. **Limits.** Use `Pace`, back off when refused, and show the DJ when to try again.
8. **Privacy.** Send only the ISRC, artist, title, and MusicBrainz ID. Never upload audio. Say so beside each switch in Settings.

### Needed from the maintainer

- A FreqBlog key for the coverage check, and approval to send those 50 titles.
- A written answer from FreqBlog on whether a DJ who is paid to play can use a free key in Overtone. Its terms call paid work commercial, so the Settings text depends on the answer.
- A MetaBrainz sign-up. Its [free non-profit tier](https://metabrainz.org/supporters/account-type) covers authors of open source software, so the survey's $100 a month doesn't apply while Overtone is free and open source.

## Changes from the survey

Checked against this repository, package registries, and the services' own pages on January 1, 2027.

| The survey says | This plan | Why |
|---|---|---|
| Add `beat-this`, and `stratum-dsp` or MusicalKeyCNN | Neither | Beat This! ships already. stratum-dsp 1.1.0 was [measured here and rejected](../decisions/key-and-bpm.md#analyzing-key-and-bpm-ourselves): 32.6% of keys matched Serato, and it halved most drum and bass tempos. The survey describes 2.2.0, which hasn't been tested here. Similarity doesn't need a new key model, so trying MusicalKeyCNN is a separate question |
| Follow a `rten` 0.28 checklist | Target 0.24 | `beat-this` 1.1.0, the latest, pins 0.24, which lacks three operators CLAP2 would normally use |
| CLAP2-Small is the top pick | Top candidate, to be measured | Its card shows no DJ or track-to-track results, and only about 22% of its training data is music |
| Use Discogs-EffNet or MAEST if non-commercial | Reference only | Their [license](https://essentia.upf.edu/models.html) bars commercial use. Overtone is GPL-3.0, which lets anyone use it commercially, including DJs paid to play |
| Store vectors in `sqlite-vec` | A plain table and a scan in Rust | The library fits in memory. Registering the extension also needs `unsafe`, which the workspace forbids |
| Run an edge proxy with shared paid keys | The DJ's own keys | Overtone has no servers or revenue to pay for one, and FreqBlog's terms forbid sharing a key |
| Offer Last.fm with the user's key | Skip | Its [terms](https://www.last.fm/api/tos) now also require an active Pro account, and allow only small, personal, non-commercial projects |
| Add Sonovault for store links | Plain search links | Free, and no account |
| Add SoundCloud's related tracks | Later | The survey says it needs a $99 a year subscription and doesn't allow storing results (not checked). Revisit if coverage of underground tracks is poor |

## Later

- **Search by description**, such as "hypnotic acid groove". CLAP2 has a text half that searches the same vectors. It is a second download, English only, and needs its own quality check.
- **Similar to a whole vibe or block**, by averaging its tracks' vectors. FreqBlog accepts up to 10 seed tracks.
- **Phones.** Show results from a paired computer before running the model on a phone.
