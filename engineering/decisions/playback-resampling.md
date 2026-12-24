# Playback output: resampling, downmixing, and device choice

Decided November 29, 2026. Implemented in `crates/audio/src/resample.rs` and used by the decode thread in `crates/audio/src/playback.rs`.

## Why

The output stream runs at the device's rate, so a 44.1 kHz file on a 48 kHz Mac speaker, or a 96 kHz file on 44.1 kHz headphones, has to be resampled. Playback used linear interpolation, which leaves images of high frequencies in the output. Overtone users listen to flagged tracks to judge whether a "lossless" file was really an MP3, which means listening above about 15 kHz, where linear interpolation does the most damage. mpv, which IINA plays through, resamples with libswresample or libsoxr for the same reason.

Files with more than two channels lost everything past the first two.

## Decision

- Resample with [`rubato`](https://crates.io/crates/rubato) 3.0, which is already in the tree through `beat-this`. Its synchronous FFT resampler handles every common rate pair; its asynchronous sinc resampler (256 taps, Blackman-Harris, cubic interpolation of a 256x oversampled table) takes over when the FFT block would be longer than 2,048 input frames, as for an odd rate like 44,101 Hz.
- Trim the filter's delay at the start of every decode session and flush its tail at the end of the track, so the output starts where the input does and has exactly `round(frames × dst / src)` frames. Positions and seeks stay accurate; what's left is a sub-frame offset (about 17 µs at 48 kHz) from the sinc filter's fractional delay.
- Mix more than two channels down to stereo with ITU-R BS.775 weights (center and surrounds at -3 dB, LFE dropped, as ffmpeg's default downmix does), assuming the channel order WAV, FLAC, Symphonia, and ffmpeg use for each count. Each side is scaled by the sum of its weights so the mix can't clip.
- Matching rates skip the resampler entirely, so the samples reach the output unchanged.

## Measurements

On the M3, release build, a 15 kHz tone in stereo. Distortion is the power left after fitting a sine of any phase, relative to the tone (`resample::tests::high_frequencies_come_through_clean`).

| Resampler | 44.1 to 48 kHz | 48 to 44.1 kHz | 60 s of 44.1 to 48 kHz |
|---|---|---|---|
| Linear interpolation (before) | -11.1 dB | -13.2 dB | |
| `rubato` FFT | -136.8 dB | -137.5 dB | 64 ms |
| `rubato` sinc | -134.7 dB | -137.1 dB | 363 ms |

Both `rubato` resamplers are far below audibility. The FFT one costs about 0.1% of one core in real time, the sinc one about 0.6%.

## Candidates

- `rubato` 3.0 (MIT): pure Rust, uses `realfft`, already a dependency through `beat-this`. The engine and both resamplers are chosen above.
- `soxr` bindings to libsoxr (LGPL-2.1): the reference for quality, but a C library to build and bundle for no measurable gain over `rubato` here.
- ffmpeg's `aresample` through the existing child process: playback would depend on ffmpeg being installed, and every seek would restart a process.
- Playing at the file's rate by switching the device's nominal rate (cpal does this when asked for a rate the device supports): bit-perfect, but it changes the rate for every other app on that device. It could be an opt-in later.

## Output device

Decided November 29, 2026. Implemented in `crates/audio/src/playback.rs` (`output_devices`, `PlaybackEngine::set_output_device`), the `audio_output_devices` and `set_audio_output_device` commands, and the **Playback** card in Settings.

- Playback follows the system default output unless you choose a device in **Settings**. DJs preview through a controller's or interface's headphone output without moving every other app there, which IINA supports the same way.
- A choice is stored as the device's cpal id (`coreaudio:<CoreAudio device UID>`) and name in the library's settings (`player.output_device`). The UID survives reconnecting and restarting, unlike the name or the numeric `AudioDeviceID`.
- While the chosen device is disconnected, Settings still shows it, marked "(disconnected)", and playback uses the system default, as IINA lists a missing device and falls back to auto (`PlayerCore.swift`). It moves back to the chosen device the next time the output reopens: on play after an unplug, after the 45-second idle release, or when you choose it again.
- Choosing a device while a track plays moves it there at once, at the same position. On a Mac, so does another app changing the chosen device's sample rate: cpal reports that as `StreamInvalidated`, and playback reopens the device at its new rate.
