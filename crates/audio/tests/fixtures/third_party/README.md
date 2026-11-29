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
