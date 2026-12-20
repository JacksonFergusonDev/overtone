# Percussive and harmonic split for kick detection spike

Spike of a median-filter HPSS (Fitzgerald) in front of the kick detector. The harness was a throwaway example and is not committed.

## Verdict

**Does not earn its place as a replacement; a narrow follow-up is worth a look.** The numbers show a real gap: against a synthetic sustained 808 bass with sharp note attacks, the shipped detector fires on bass notes. But the HPSS that fixes it needs an 80 ms delay to keep its recall, which is too late for a kick, and with less delay it misses most kicks. On real tracks it cuts triggers by about 30 percent with no ground truth to say whether those were false. Not adopted.

## What was measured

The shipped path is `VisualizerDsp` (kick band 35 to 160 Hz, positive spectral flux, normalized to the voice's own 5 s peak) into `MusicEvents`, whose kick also requires `sub_bass` and loudness and then runs a `HitLatch(0.5, 0.11)` at 60 Hz. The HPSS detector uses the same 2048-point STFT at the same 10 ms hop and replaces only `frame.kick_hit`: it takes the median of each bin over 17 frames (harmonic) and over 31 bins (percussive), builds a Wiener soft mask (power 2), computes the same flux and peak normalization on the masked kick band, then goes through the same `MusicEvents` and latch. The harmonic median is centered `lag` frames behind the newest one, so `lag` is the added latency: 0, 20, 50, or 80 ms. Mono mix, 64 bins.

**Synthetic.** A 60 s click track at 124 BPM (174 for drum and bass): a kick on every beat (pitch drop 130 to 48 Hz, 110 ms decay, a click), 808 notes on the off-beats (3 ms attack, 0.6 beat sustain, 41 to 62 Hz with harmonics), and eighth-note hats. A detection counts if it is 30 ms before to 150 ms after a true kick. The gain is the bass level against the kick, and the mix is normalized to peak 0.9. A scenario with a 12 s kickless bass breakdown is included.

| Bass gain | Detector | Precision | Recall | False hits per minute | Median latency |
| --- | --- | --- | --- | --- | --- |
| 0 | shipped | 1.00 | 1.00 | 0 | 24 ms |
| 0.5 | shipped | 0.98 | 1.00 | 2 | 26 ms |
| 0.5 | HPSS, 80 ms | 1.00 | 0.99 | 0 | 106 ms |
| 1.0 | shipped | 0.55 | 1.00 | 102 | 27 ms |
| 1.0 | HPSS, 0 ms | 0.75 | 0.46 | 19 | 23 ms |
| 1.0 | HPSS, 50 ms | 0.80 | 0.58 | 18 | 74 ms |
| 1.0 | HPSS, 80 ms | 1.00 | 0.79 | 0 | 106 ms |
| 1.0, 174 BPM | shipped | 0.68 | 0.94 | 75 | 28 ms |
| 1.0, 174 BPM | HPSS, 80 ms | 1.00 | 0.76 | 0 | 107 ms |
| 1.5 | shipped | 0.51 | 0.97 | 112 | 28 ms |
| 1.5 | HPSS, 80 ms | 0.96 | 0.63 | 3 | 106 ms |
| 1.0 with breakdown | shipped | 0.46 | 1.00 | 115 | 26 ms |
| 1.0 with breakdown | HPSS, 80 ms | 0.91 | 0.78 | 8 | 106 ms |

The latency column is hit time minus kick time and includes the 60 Hz frame and the latch.

This is a worst case I built: a sharp-attack 808 as loud as the kick. At a bass gain of 0.5 the shipped detector is already fine. It shows the gap exists, not that real tracks hit it as often.

**Real tracks.** Fifteen tracks (5 each of house, garage, and drum and bass from `local/music`), 90 s from 30 s in. There is no ground truth, so the table shows two proxies: triggers per minute (a four-on-the-floor track at 126 BPM should have about 126, more if the kick is syncopated), and how many triggers land within 40 ms of a beat or an eighth-note grid. The grid is fitted to the hits both detectors agree on, with the HPSS delay taken off, so it is a proxy and partly circular.

| Detector | Mean kicks per minute | On the beat | On an eighth |
| --- | --- | --- | --- |
| shipped | 158 | 0.47 | 0.71 |
| HPSS, 0 ms | 111 | 0.58 | 0.83 |
| HPSS, 20 ms | 111 | 0.58 | 0.84 |
| HPSS, 50 ms | 118 | 0.56 | 0.80 |
| HPSS, 80 ms | 115 | 0.56 | 0.80 |

The mean tempo of the fifteen is about 150 BPM. Several house tracks show the shipped detector at 175 to 213 per minute against 126 to 138 BPM, and drum and bass at 215 to 250 against 172 to 175, which is more than a kick per beat. HPSS brings those nearer the tempo. But the synthetic test shows HPSS at low delay also misses kicks, so a lower count here is not proof of better precision. The gap on real tracks is suggested, not demonstrated.

**CPU.** Per 60 Hz frame on the M3, median of eleven runs one at a time on a quiet machine (1-minute load average 1.75 to 2.12): the shipped DSP plus events 258 us (258 to 265); the kick-only HPSS (64 bins) 21.5 to 23.6 us by lag (spread under 1 us); the same HPSS across the whole spectrum 270 to 321 us (spread about 6 us). All are under 2 percent of a 16.7 ms frame, so cost is not the objection.

**Latency.** The harmonic median needs future frames. With none (lag 0) a note's attack is also its first frame, so it looks percussive, which is why recall collapses. Each 10 ms of lookahead adds 10 ms to every hit. The kicks drive flashes and shoves in every visualizer, and 106 ms against 26 ms is a visible lag that the guidelines would not accept.

## Follow-up worth considering, not built

Use HPSS only as a veto: keep the shipped detector's timing, and suppress a kick when the percussive-masked low band, looked at 80 ms later, shows no transient. That keeps the 26 ms latency for most hits but cannot take back a hit already drawn, so it only helps if the visualizers can hold a hit a few frames. A cheaper idea that needs no HPSS: require a broadband click above 1 kHz or a pitch drop near the kick onset, since sustained 808 notes lack both. Both would be measured with this harness first.

## Needs a human

See [manual verification](../manual-verification.md#visualizer-research-spikes): listening and watching on a bass-heavy garage or drum and bass track for kick flashes on bass notes, since the real-track numbers have no ground truth.
