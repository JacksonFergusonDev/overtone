# Third-party notices

Overtone is licensed GPL-3.0-only. This file records code and format knowledge taken from other projects, with their license notices. Dependencies installed through Cargo and pnpm keep their own licenses in their packages; test fixtures from other projects are credited in `tests/fixtures/README.md` and `crates/audio/tests/fixtures/third_party/README.md`.

## Holzhaus/serato-tags

`crates/sync-serato/src/tags/` reads the cue, loop, and beatgrid tags Serato DJ writes into audio files. The byte layouts of `Serato Markers2`, `Serato Markers_` (including the `serato32` encoding), and `Serato BeatGrid`, and the way FLAC and MP4 wrap them in base64, come from the format documents in [Holzhaus/serato-tags](https://github.com/Holzhaus/serato-tags) (`docs/`). The Rust code is written for Overtone and copies none of that project's source, but the format documentation is its work, so its license is kept here.

```text
Copyright 2019 Jan Holthuis

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## Mixxx (`src/track/serato/`)

[Mixxx](https://github.com/mixxxdj/mixxx) is GPL-2.0-or-later, and its Serato parsers carry no separate file headers. Overtone's reader does not copy its code. It follows the same field layouts and took these behaviors from reading it: the FLAC and MP4 base64 values start with `application/octet-stream`, two NULs, and the tag name; the `BeatGrid` base64 text can end in one stray character; the legacy `Markers_` MP4 entries are 19 bytes where ID3 entries are 22; and a `Markers2` cue is at least 13 bytes and a loop at least 21. Copyright the Mixxx authors.

## bvandercar-vt/serato-tools

`crates/sync-serato/src/smart.rs` reads Serato smart crates (`.scrate`). The numeric rule field codes (for example 15 for BPM and 51 for key), the `cond_*` comparison codes, the tag names for rules and settings (`rurt`, `rart`, `rlut`, `brut`, `trft`, `urkt`, `trpt`, `trtt`, `urpt`), and the `≫≫` separator in smart crate names come from [bvandercar-vt/serato-tools](https://github.com/bvandercar-vt/serato-tools) (`src/serato_tools/smart_crate.py`). The Rust code is written for Overtone and copies none of that project's source, but the format knowledge is its work, so its license is kept here.

```text
MIT License

Copyright (c) 2025 bvandrc

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Spek

The spectrogram view is meant to read like [Spek](https://github.com/alexkay/spek), which is GPL-3.0 (copyright Alexander Kojevnikov; the repository ships the GPL-3.0 text and has no per-file headers, so no "or later" grant could be confirmed, which GPL-3.0-only doesn't need). Overtone ports from it:

- `crates/audio/src/analysis/spectrogram.rs` (`sox`) and `app/src/lib/spectrogramAxes.ts` (`soxColour`): the SoX palette function from `src/spek-palette.cc`, Spek's default. Spek credits the palette to Rob Sykes, the author of SoX's spectrogram.
- `app/src/lib/frequency.ts` and `app/src/lib/spectrogramAxes.ts`: the tick-selection rule of `src/spek-ruler.cc` (step lists, spacing in label sizes, both ends labelled, a tick dropped when it would crowd the end), with the step lists and spacings from `src/spek-spectrogram.cc`.
- `spectrogram.rs` (`level_offset_db`): Spek's level scale (2048-point Hann window, `10 log10(|X|^2 / n^2)`, 0 to -120 dB from `src/spek-fft.cc` and `src/spek-spectrogram.cc`), reproduced as a constant offset rather than copied code.
