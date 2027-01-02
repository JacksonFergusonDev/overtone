# Third-party notices

Overtone is licensed GPL-3.0-only. This file records code and format knowledge taken from other projects, with their license notices. Dependencies installed through Cargo and pnpm keep their own licenses in their packages; test fixtures from other projects are credited in `tests/fixtures/README.md` and `crates/audio/tests/fixtures/third_party/README.md`.

## lossprint model

The audio crate depends on [lossprint](https://github.com/maxdjohnson/lossprint) 1.1.0, whose trained model (`model/model.onnx`, the lossprint 1.0 weights) is compiled into Overtone. The [model card](https://huggingface.co/maxdj/lossprint) states the weights are MIT licensed, like the code; the source of the training audio is not stated.

On macOS, Overtone also embeds a Core ML conversion of the same weights (`crates/audio/models/`, made by `scripts/convert-lossprint-coreml.py`, which re-implements the network in PyTorch), and `crates/audio/src/analysis/second_opinion/front_end.rs` is a port of lossprint's private decoding and spectrogram code (`src/audio.rs` and `src/spectrogram.rs` in lossprint 1.1.0). Both are covered by the notice below.

```text
MIT License

Copyright (c) 2026 Max Johnson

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

## FFmpeg, LAME, and soxr

The Mac and Linux apps include `overtone-ffmpeg`, a separate program built by `scripts/build-ffmpeg.sh` from unmodified sources and licensed under the GNU Lesser General Public License, version 2.1 or later. It contains [FFmpeg](https://ffmpeg.org) 9.1, [LAME](https://lame.sourceforge.io) 3.100 (LGPL), and [soxr](https://sourceforge.net/projects/soxr/) 0.1.3 (LGPL 2.1 or later), with PFFFT (FFTPACK license) in the Intel and Linux builds. This software is based in part on the work of the Independent JPEG Group. Their license texts are in `Overtone.app/Contents/Resources/licenses` on a Mac and `/usr/lib/Overtone/licenses` on Linux, and each [release](https://github.com/JacksonFergusonDev/overtone/releases) has their source and the build script in `overtone-ffmpeg-source-<version>.tar`.

## Beat This

The app includes the small [Beat This!](https://github.com/CPJKU/beat_this) beat tracking model (MIT): a Core ML conversion on Apple silicon, and the ONNX file from [beat-this-rs](https://github.com/danigb/beat-this-rs) (MIT) on Intel Macs and Linux.

```text
MIT License

Copyright (c) 2025 danigb (Rust port)
Copyright (c) 2024 Institute of Computational Perception, JKU Linz, Austria ("Beat This!" original work)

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

## mutagen (`mutagen/id3/`, `mutagen/wave.py`)

[mutagen](https://github.com/quodlibet/mutagen) is GPL-2.0-or-later, used here under GPL-3.0. `crates/audio/src/tags/raw/id3v2.rs` ports the unsynchronisation scheme of `unsynch.encode` and `unsynch.decode` in `mutagen/id3/_util.py` (insert a `00` after an `FF` followed by `00`, by `E0` or above, or by the end; refuse an `FF` followed by `E0` or above when decoding), and follows `Frame._fromData` in `mutagen/id3/_frames.py` in decoding every ID3v2.4 frame when the tag-wide flag is set and stripping a data length indicator first, and `mutagen/id3/_tags.py` in decoding an ID3v2.3 tag body as a whole. How `mutagen/wave.py` picks the first `ID3 ` or `id3 ` chunk informed the handling of WAV files with two ID3 chunks; no code was taken from it. The file headers read:

```text
_util.py:   Copyright (C) 2005  Michael Urman
                          2013  Christoph Reiter
                          2014  Ben Ockmore
_frames.py: Copyright (C) 2005  Michael Urman
_tags.py:   Copyright 2005  Michael Urman
            Copyright 2016  Christoph Reiter

This program is free software; you can redistribute it and/or modify
it under the terms of the GNU General Public License as published by
the Free Software Foundation; either version 2 of the License, or
(at your option) any later version.
```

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

## LibKeyFinder

`crates/audio/src/analysis/key/` is a Rust port of [LibKeyFinder](https://github.com/mixxxdj/libkeyfinder) 2.2.8 (commit `941e517`), which Overtone uses to estimate a track's musical key. The port follows the original files one for one (the low-pass filter and decimation, the chroma transform and spectrum analyser, the tone profiles and classifier, and the constants, including the frequency table and profile weights copied as written), with realfft in place of FFTW. LibKeyFinder is GPL-3.0-or-later, which lets Overtone distribute the port under GPL-3.0-only; each ported file keeps the original copyright line and license notice. Its low-pass filter design is based on Tony Fisher's mkfilter.

```text
Copyright 2011-2015 Ibrahim Sha'ath

LibKeyFinder is free software: you can redistribute it and/or modify
it under the terms of the GNU General Public License as published by
the Free Software Foundation, either version 3 of the License, or
(at your option) any later version.

LibKeyFinder is distributed in the hope that it will be useful,
but WITHOUT ANY WARRANTY; without even the implied warranty of
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
GNU General Public License for more details.
```

## DM Sans and JetBrains Mono

`app/src/fonts/` holds the Latin subset of [DM Sans](https://github.com/googlefonts/dm-fonts) from [Fontsource](https://fontsource.org) 5.3.0, which the Instrument theme uses, and a subset of [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) 2.304 built from the upstream release (see `app/src/fonts/README.md`), which every theme uses for monospace text. Both are licensed under the SIL Open Font License 1.1.

```text
Copyright 2014 The DM Sans Project Authors (https://github.com/googlefonts/dm-fonts) DMSans-Italic[opsz,wght].ttf: Copyright 2014 The DM Sans Project Authors (https://github.com/googlefonts/dm-fonts)

This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
http://scripts.sil.org/OFL


-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
```

```text
Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono) JetBrainsMono-Italic[wght].ttf: Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono)

This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
http://scripts.sil.org/OFL


-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
```

## SongRec

`crates/identify/src/shazam/signature.rs` is a Rust port of the audio fingerprint in [SongRec](https://github.com/marin-m/SongRec) by marin-m (`src/fingerprinting/algorithm.rs` and `signature_format.rs`, compared with `songrec-lib` 0.5.4), and the request in `crates/identify/src/shazam/mod.rs` follows its `communication.rs`. SongRec is licensed GPL-3.0 (`songrec-lib` declares GPL-3.0 or later), which Overtone's GPL-3.0-only license is compatible with.
