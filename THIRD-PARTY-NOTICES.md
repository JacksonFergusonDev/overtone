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

## beets (`beets/autotag/distance.py`, `config_default.yaml`)

`crates/metadata/src/matching.rs` takes its track length rule from [beets](https://github.com/beetbox/beets): no penalty up to `track_length_grace` (10 s), a full penalty at `track_length_max` (30 s), and the weights of track length (2.0), title (3.0), and artist (3.0), which set how much of a match's confidence a long gap can take away (2 of 8). The Rust code is written for Overtone. beets' other signals (its string distance tweaks, album-level weights) are not used.

```text
The MIT License

Copyright (c) 2010-2016 Adrian Sampson

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## MusicBrainz Picard (`picard/matching.py`, `picard/mbjson.py`)

[Picard](https://github.com/metabrainz/picard) is GPL-2.0-or-later (its source headers say "or (at your option) any later version"), so its ideas can be used in Overtone under GPL-3.0. `crates/metadata/src/musicbrainz.rs` follows its release selection by preferred country (worldwide, then Europe) and format, and Overtone's own order for release type and status. No Picard code is copied. Copyright the Picard authors (Lukáš Lalinský, Philipp Wolfer, Laurent Monin, and others listed in `picard/matching.py`).
