//! The music written down as ink: for each moment, the color, thickness, and
//! shine of the ink poured then.
//!
//! Ink in the picture remembers only when it was poured, so its lines are a
//! record of the last half minute of the track: a band for every kick, a
//! bright line for every clap, and a hairline for every hat.

use std::collections::VecDeque;

use crate::events::MusicEvents;
use crate::gpu::{Vec3, Vec4};
use crate::hits::Random;
use crate::levels::{Levels, ease, smoothstep};

/// Versions of the score with the same rhythm in other colors.
pub const VOICES: usize = 4;
/// Entries a second. Matches RATE in `develop.wgsl`.
const RATE: f32 = 60.0;
/// Entries kept, for 34 seconds. Matches ROW in `develop.wgsl`.
const LENGTH: usize = 2048;
/// Rows of running totals the shader reads.
pub const TOTALS: usize = VOICES * LENGTH;

/// Shade, a deep pigment, two bright ones, an accent, and a metal.
type Palette = [u32; 6];

const PALETTES: [Palette; 6] = [
    // Cobalt and ember
    [
        0x04_060f, 0x0a_1c70, 0x14_48ff, 0x00_b4c6, 0xff_561c, 0xff_c46b,
    ],
    // Emerald and rose
    [
        0x02_0e0e, 0x04_483f, 0x00_a880, 0x18_7cf0, 0xff_2c72, 0xff_d28a,
    ],
    // Plum and tangerine
    [
        0x0b_0413, 0x3f_0b6a, 0x8c_1fe4, 0xe4_1a68, 0xff_8618, 0xff_d9a0,
    ],
    // Lagoon and coral
    [
        0x02_0b16, 0x06_3c6a, 0x0e_88dc, 0x18_d2c0, 0xff_5658, 0xff_e2b0,
    ],
    // Magenta and indigo
    [
        0x09_0414, 0x2a_1084, 0xd6_1460, 0x68_34ff, 0x20_c6ee, 0xff_c9a8,
    ],
    // Crimson and gold
    [
        0x0d_0406, 0x60_0a1a, 0xdc_1a2a, 0xff_5a1e, 0xf2_b632, 0xff_f0cf,
    ],
];

fn linear(hex: u32) -> Vec3 {
    [16, 8, 0].map(|shift| {
        let x = ((hex >> shift) & 0xff) as f32 / 255.0;
        if x <= 0.040_45 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn mix(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    colors: [Vec3; VOICES],
    height: f32,
    glow: f32,
}

#[derive(Debug, Clone)]
pub struct Score {
    /// Newest first.
    entries: VecDeque<Entry>,
    /// Share of an entry that has passed since the newest.
    since: f32,
    palette: usize,
    /// Each voice's pigment now and the one before.
    pigments: [usize; VOICES],
    colors: [Vec3; VOICES],
    washes: [Vec4; VOICES],
    /// Time since the pigment last changed without a kick.
    held: f32,
    bars: usize,
    /// How thick the ink runs.
    height: f32,
    /// Bright lines still being written, in entries.
    line: f32,
    hair: f32,
    /// 1 as a pigment starts, fading while it runs.
    shine: f32,
    edge: f32,
    random: Random,
}

impl Default for Score {
    fn default() -> Self {
        let mut score = Self {
            entries: VecDeque::with_capacity(LENGTH),
            since: 0.0,
            palette: 0,
            pigments: [0, 1, 2, 3],
            colors: [[0.0; 3]; VOICES],
            washes: [[0.0; 4]; VOICES],
            held: 0.0,
            bars: 0,
            height: 0.3,
            line: 0.0,
            hair: 0.0,
            shine: 1.0,
            edge: 0.0,
            random: Random::default(),
        };
        score.colors = score.targets();
        // Ink poured before the music started, so the picture opens filled.
        for step in 0..LENGTH {
            let beat = step % 30;
            if beat == 0 {
                score.next_pigments(step % 120 == 0);
                score.colors = score.targets();
            }
            let fade = (-(beat as f32) / 18.0).exp();
            score.entries.push_front(Entry {
                colors: score.colors.map(|c| c.map(|x| x * (0.22 + 0.78 * fade))),
                height: 0.3 + 0.6 * fade,
                glow: 0.0,
            });
        }
        score.entries.truncate(LENGTH - 1);
        score
    }
}

impl Score {
    /// Share of an entry that has passed since the newest one was written.
    pub const fn since(&self) -> f32 {
        self.since
    }

    fn targets(&self) -> [Vec3; VOICES] {
        self.pigments.map(|p| linear(PALETTES[self.palette][p]))
    }

    /// The pigment each voice settles into once its lines are too fine to see.
    pub const fn washes(&self) -> &[Vec4; VOICES] {
        &self.washes
    }

    /// Takes up the next pigment in every voice. Most are dark, so that the
    /// bright ones glow, and none comes twice in a row.
    fn next_pigments(&mut self, accent: bool) {
        for voice in 0..VOICES {
            let now = self.pigments[voice];
            let roll = self.random.next();
            let dark = now < 2;
            // One pigment leads each passage, so the picture keeps a color.
            let (lead, second) = if (self.bars / 8).is_multiple_of(2) {
                (2, 3)
            } else {
                (3, 2)
            };
            let next = match roll {
                _ if accent && voice == self.bars % VOICES => 4,
                r if dark && r < 0.62 => lead,
                r if dark && r < 0.76 => second,
                r if dark && r < 0.80 => 4,
                r if r < 0.45 => 0,
                _ => 1,
            };
            self.pigments[voice] = if next == now { 1 - now.min(1) } else { next };
        }
    }

    pub fn update(&mut self, dt: f32, events: &MusicEvents, levels: &Levels) {
        if events.downbeat {
            self.bars += 1;
        }
        if events.dropped || (events.downbeat && self.bars.is_multiple_of(8)) {
            self.palette = (self.palette + 1) % PALETTES.len();
        }
        self.held += dt;
        let building = events.tension > 0.4;
        // A drop throws its first half second across the whole picture, so it
        // takes many more colors to fill it.
        let bursting = events.drop_age < 0.55;
        // Drums cut hard edges. Without them colors run into each other.
        let cut = (bursting && self.held > 0.045)
            || events.kick.hit
            || events.dropped
            || (building && events.snare.hit);
        // Every kick lights the ink again, and most change its pigment.
        let keep = events.kick.hit
            && !events.downbeat
            && !bursting
            && self.held < 0.9
            && self.random.next() < 0.45;
        if cut && keep {
            self.shine = self.shine.max(0.7);
        } else if cut || self.held > 1.6 {
            self.next_pigments(events.downbeat);
            self.held = 0.0;
            if cut {
                self.shine = 1.0;
            }
        }
        let quiet = 1.0 - smoothstep(0.1, 0.5, events.drive);
        self.shine = ease(self.shine, 0.5 * quiet, 0.35 + 0.8 * quiet, dt);
        if events.downbeat && !bursting {
            self.edge = 1.0;
        }
        if events.snare.hit {
            self.line = if bursting {
                0.5
            } else {
                1.0 + events.snare.strength
            };
        }
        if events.hat.hit {
            self.hair = 5.0;
        }
        let palette = PALETTES[self.palette];
        for (wash, pigment) in self.washes.iter_mut().zip([1, 1, 2, 1]) {
            let [r, g, b] = linear(palette[pigment]).map(|x| x * 0.6);
            for (from, to) in wash.iter_mut().zip([r, g, b, 1.0]) {
                *from = ease(*from, to, 2.0, dt);
            }
        }
        let targets = self.targets();
        let hard = cut || events.kick.age < 0.2;
        for (color, target) in self.colors.iter_mut().zip(targets) {
            *color = if hard {
                target
            } else {
                let t = 1.0 - (-dt / 0.45).exp();
                mix(*color, target, t)
            };
        }
        let kick = events.kick.strength
            * smoothstep(0.0, 0.05, events.kick.age)
            * (-events.kick.age / 0.16).exp();
        let height = 0.25 + levels.bass * 0.35 * (0.3 + events.drive * 0.7) + kick * 0.75;
        let height = if bursting {
            0.25 + (1.0 - self.held / 0.06).max(0.0)
        } else {
            height
        };
        self.height = ease(self.height, height, 0.02, dt);

        self.since += dt * RATE;
        while self.since >= 1.0 {
            self.since -= 1.0;
            self.write(events, levels, kick);
        }
    }

    fn write(&mut self, events: &MusicEvents, levels: &Levels, kick: f32) {
        let palette = PALETTES[self.palette];
        let mut entry = Entry {
            colors: self.colors,
            height: self.height,
            glow: kick * 0.25 + (-events.drop_age / 0.25).exp() * 0.5,
        };
        let dim = 1.0 - 0.6 * events.tension * events.tension;
        for color in &mut entry.colors {
            *color =
                color.map(|x| x * dim * (0.22 + 0.78 * self.shine) * (0.75 + 0.5 * levels.mids));
        }
        if self.hair > 0.0 {
            self.hair -= 1.0;
            // Rises and falls over five entries: a single one would glitter.
            entry.height += 0.14 * (1.0 - ((self.hair - 2.0) / 3.0).powi(2));
        }
        if self.line > 0.0 {
            self.line -= 1.0;
            // Lines glow in the ink's own color; a full set of contrasting
            // ones would turn every busy bar into a barcode.
            let hot = linear(palette[4]);
            for color in &mut entry.colors {
                *color = mix(color.map(|x| x * 2.2 + 0.02), hot, 0.45);
            }
            entry.height += 0.5;
            entry.glow += 0.6 * events.snare.strength;
        }
        if self.edge > 0.0 {
            self.edge -= 0.25;
            entry.colors = [linear(palette[5]); VOICES];
            entry.height += 0.3;
        }
        self.entries.push_front(entry);
        self.entries.truncate(LENGTH - 1);
    }

    /// Running totals from the newest entry back, a row for each voice, so
    /// the shader can average any stretch of the score with two reads.
    pub fn totals(&self) -> Vec<Vec4> {
        let mut totals = vec![[0.0; 4]; TOTALS];
        for (voice, row) in totals.as_chunks_mut::<LENGTH>().0.iter_mut().enumerate() {
            let mut sum = [0.0; 4];
            let oldest = self.entries.back();
            for (i, slot) in row.iter_mut().enumerate() {
                *slot = sum;
                if let Some(entry) = self.entries.get(i).or(oldest) {
                    let [r, g, b] = entry.colors[voice];
                    let extra = [entry.height, entry.glow][voice % 2];
                    for (sum, x) in sum.iter_mut().zip([r, g, b, extra]) {
                        *sum += x;
                    }
                }
            }
        }
        totals
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn step(score: &mut Score, time: f32, kicks: bool) {
        let mut events = MusicEvents::default();
        events.drive = if kicks { 1.0 } else { 0.0 };
        if kicks {
            events.kick.hit = time % 0.5 < DT;
            events.kick.age = time % 0.5;
            events.kick.strength = 1.0;
        }
        score.update(DT, &events, &Levels::default());
    }

    /// The sharpest change in color between neighbors in the last second.
    fn sharpest(score: &Score) -> f32 {
        (1..60)
            .map(|i| {
                let (a, b) = (score.entries[i].colors[0], score.entries[i - 1].colors[0]);
                [0, 1, 2].map(|k| (a[k] - b[k]).abs()).into_iter().sum()
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn kicks_cut_hard_edges_and_quiet_passages_run_together() {
        let mut score = Score::default();
        let mut hardest = 0.0_f32;
        for i in 0..600 {
            step(&mut score, i as f32 * DT, true);
            hardest = hardest.max(sharpest(&score));
        }
        assert!(hardest > 0.2, "{hardest}");
        for i in 0..600 {
            step(&mut score, i as f32 * DT, false);
            if i > 60 {
                assert!(sharpest(&score) < 0.1, "a hard edge without a drum");
            }
        }
    }

    #[test]
    fn totals_average_back_to_the_entries() {
        let mut score = Score::default();
        for i in 0..200 {
            step(&mut score, i as f32 * DT, true);
        }
        let totals = score.totals();
        assert_eq!(totals.len(), TOTALS);
        for (voice, i) in [(0, 0), (1, 40), (3, 150)] {
            let row = voice * LENGTH + i;
            let red = totals[row + 1][0] - totals[row][0];
            assert!((red - score.entries[i].colors[voice][0]).abs() < 1e-3);
        }
        assert!(totals.iter().flatten().all(|x| x.is_finite()));
    }

    #[test]
    fn keeps_time_at_any_frame_rate() {
        for rate in [30_u8, 60, 144] {
            let mut score = Score::default();
            let mut entries = 0;
            let mut last = score.since();
            for _ in 0..u32::from(rate) * 2 {
                let before = score.entries.len();
                score.entries.pop_back();
                score.update(
                    1.0 / f32::from(rate),
                    &MusicEvents::default(),
                    &Levels::default(),
                );
                entries += usize::from(score.entries.len() == before);
                last = score.since();
            }
            assert!((0.0..1.0).contains(&last));
            assert!(entries > 0);
        }
    }
}
