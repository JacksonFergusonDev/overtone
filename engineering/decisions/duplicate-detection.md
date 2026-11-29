# Library duplicate detection

## Decision

Run duplicate review on demand from the desktop or CLI. It reads the library snapshot and opens candidate files read-only. Normal scans keep their incremental behavior. Results are pairs, since a short edit can match two different club mixes without those mixes being equivalent to each other. Overtone does not merge, relocate, or delete files based on a match.

1. Group indexed audio payload hashes. Equal hashes with matching indexed codec, channel count, sample rate, and bit depth are reported as matching encoded audio. Check the indexed size and modification time against the current file before reporting a match.
2. Group the remaining candidates by case- and whitespace-normalized artist and song title. Strip only a short allowlist of trailing version labels such as `(Radio Edit)` and `[Extended Mix]`. Keep remix names as part of the title and skip candidates with conflicting remixer tags. Use duration as a broad filter where known. Metadata alone never creates a result.
3. Decode each eligible file once per search, building a full-track Chromaprint and a signed 6 kHz mono waveform in one pass. Reuse the existing Symphonia and ffmpeg path and Chromaprint configuration. The Chromaprint used for AcoustID still covers only the first 120 seconds. For duplicate review, compare the full fingerprints at possible offsets to find where to look in the waveform.
4. Refine each promising offset at sample resolution, then compare half-second waveform windows throughout the aligned region. At least 96% of the informative windows must have correlation of 0.96 or more, with at most two consecutive mismatches. Silence contributes no positive evidence. Allow two seconds at the edges for trims and fades. A possible extended edit has at least eight seconds of added material and must retain at least 45% of the longer version. For a single internal insertion, independently align and verify the parts on either side of the splice.

## Trade-offs

A file with missing or materially different artist or title tags can still match by payload hash. It won't be selected for acoustic comparison. Acoustic review is intended for individual tracks with at least 20 seconds of audible content and no more than 30 minutes of decoded audio. The matcher can miss edits with multiple internal cuts, tempo changes, or different mastering. Mono downsampling also discards stereo differences and some treble detail. Treat acoustic matches as listening leads.

Candidates are decoded as needed and their waveform data is kept only while comparing their title group. Searches start from current indexed data and leave no acoustic cache or schema changes. The desktop takes a track snapshot before decoding and runs the search off the UI thread, in the background job slot shared with audits so `cancel_audit` stops it before the next pair. Title groups are compared in parallel with `rayon`, since each track belongs to one group. A decode failure or file that changed since indexing is surfaced with its path.

The integration fixtures exercise exact payload matches with differing indexed titles, gain changes across WAV and FLAC, an MP3 transcode with a different sample rate, a treble-heavy recording resampled from 48 to 44.1 kHz and transcoded to MP3, an intro/outro extension, one internal insertion, and a same-title remix with a shared section. The [manual verification checklist](../manual-verification.md#duplicate-detection) covers listening and real DJ releases.

On the 1,151-track cloned library described in [Audio-only content hashing](content-hashing.md#real-world-check), the debug CLI compared three acoustic candidate pairs in 4.62 seconds. It reported two payload matches and one likely same recording, with no read or decode failures. This measures the work after indexing. Extended edits were verified with generated fixtures.
