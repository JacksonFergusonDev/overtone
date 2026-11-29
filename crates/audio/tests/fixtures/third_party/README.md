# Third-party test files

Files from other projects' test suites, kept to check what the import check reports for real-world malformed files. Nothing here is part of Overtone's product, and the tests only read them. Each is small; the whole folder is well under a megabyte.

## mutagen

- Source: <https://github.com/quodlibet/mutagen>, folder `tests/data`, at commit `48b3463d0ed70ba2b797ac9cc83983066ecf076a`.
- License: GPL-2.0-or-later (Mutagen's `pyproject.toml` and `COPYING`), which Overtone's GPL-3.0-only license is compatible with. Copyright the Mutagen authors. The files are unmodified.
- Files: `emptyfile.mp3`, `too-short.mp3`, `lame.mp3`, `lame-peak.mp3`, `lame397v9short.mp3`, `xing.mp3`, `vbri.mp3`, `bad-xing.mp3`, `bad-POPM-frame.mp3`, `97-unknown-23-update.mp3`, `id3v1v2-combined.mp3`, `apev2-lyricsv2.mp3`, `audacious-trailing-id32-apev2.mp3`, `audacious-trailing-id32-id31.mp3`, `silence-44-s-mpeg2.mp3`, `silence-44-s-mpeg25.mp3`, `106-invalid-streaminfo.flac`, `106-short-picture-block-size.flac`, `52-overwritten-metadata.flac`, `ooming-header.flac`, `variable-block.flac`, `flac_application.flac`, `with-id3.aif`, `64bit.mp4`, `truncated-64bit.mp4`.
- Expectations: `crates/audio/src/import_check/third_party.rs`.

## libflac

- Source: <https://github.com/xiph/flac>, folders `test/foreign-metadata-test-files` and `test/flac-to-flac-metadata-test-files`, at commit `59fa3402cb19b6b7c85b916f138cfb03c7b27504`.
- License: BSD-3-Clause (`COPYING.Xiph`, kept beside the files). Copyright (C) 2000-2009 Josh Coalson and 2011-2025 Xiph.Org Foundation. The files are unmodified.
- Files: `24bit-WaveFmtPCM.wav`, `BWF-WaveFmtEx.wav`, `AIFF-ID3.aiff`, `AIFF-C-sowt-tag.aifc`, `AIFF-C-sowt-compression-type-name.aifc`, and the FLAC files `input-SCPAP.flac`, `input-SCVA.flac`, `input-SCVAUP.flac`, `input-SCVPAP.flac`, `input-SVAUP.flac`, `input-VA.flac`. The letters in the FLAC names are the metadata blocks in order: S seek table, C cue sheet, V Vorbis comment, A application, P padding or picture, U unknown.
- Expectations: `crates/audio/src/import_check/third_party.rs`.
- Overtone's picture, cue sheet, and Vorbis comment legality checks (`crates/audio/src/import_check/flac.rs`) reimplement the rules in libFLAC's `src/libFLAC/format.c`.

## lofty

- Source: <https://github.com/Serial-ATA/lofty-rs>, `lofty/tests/files/assets` and `lofty/tests/fuzz/assets` and `lofty/tests/files/assets/hound/fuzz`, at commit `0dad3329f431e8810464df1fd400f4079bf031ae`.
- License: MIT OR Apache-2.0 (`LICENSE-MIT` and `LICENSE-APACHE` kept beside the files). Copyright the Lofty authors. The files are unmodified, and the fuzz files are renamed with their format's extension and a short prefix (`mpeg-`, `flac-`, `aiff-`, `mp4-`, `ape-`, `hound-`).
- Files: `junk.mp3`, `junk_between_id3_and_mp3.mp3`, `flac_with_id3v2.flac`, `issue_87_duplicate_id3v2.mp3`, `lyrics3.mp3`, `lyrics3v2.mp3`, `rev_frame_sync_search.mp3`, `two_vorbis_comments.flac`, `ilst_trailing_padding.m4a`, and the crash and out-of-memory cases in `fuzz/`.
- Expectations: `crates/audio/src/import_check/third_party.rs` and `crates/audio/tests/import_check_fuzz.rs`.

## taglib

- Source: <https://github.com/taglib/taglib>, `tests/data`, at commit `f151d86c1b14fd6cabcd495c0968b9134b782161`.
- License: LGPL-2.1 or MPL-1.1 (`COPYING.LGPL` and `COPYING.MPL` kept beside the files; the repository has no separate license for its test data). Overtone uses them under the LGPL, which allows redistribution under GPL-3.0. Copyright the TagLib authors. The files are unmodified.
- Files: `invalid-frames1.mp3`, `invalid-frames2.mp3`, `invalid-frames3.mp3`, `garbage.mp3`, `w000.mp3`, `excessive_alloc.mp3`, `excessive_alloc.aif`, `mpeg-sync-flac.flac`, `empty-seektable.flac`, `zero-sized-padding.flac`, `mpeg-in-wave.wav`, `extended-header.mp3`, `compressed_id3_frame.mp3`, `compressed_id3_frame_invalid.mp3`, `duplicate_id3v2.mp3`, `rare_frames.mp3`, `bladeenc.mp3`, `64bit.mp4`, `segfault.aif`, `segfault.wav`, `invalid-chunk.wav`, `zero-size-chunk.wav`, `noise_odd.aif`.
- Expectations: `crates/audio/src/import_check/third_party.rs` and `crates/audio/tests/import_check_fuzz.rs`.

## mixxx

- Source: <https://github.com/mixxxdj/mixxx>, `src/test/id3-test-data/free_mode_garbage.mp3`, at commit `1a79b8ff0736a1cfd413129e393c1420a8fc1c8e`.
- License: GPL-2.0-or-later (Mixxx's `LICENSE`, summarised in the `COPYING` kept beside the file). The repository gives no license for this file on its own, so it is used under the project's. Copyright the Mixxx authors.
- Modified: `free_mode_garbage_head.mp3` is the first 13,575 bytes of the original (1,036 bytes of garbage with false MPEG sync patterns, then 12 whole frames), cut to keep the repository small.
- Expectations: `crates/audio/src/import_check/third_party.rs`.
