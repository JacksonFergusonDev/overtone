//! Moves the Ink scene: each musical event moves the ink in its own way.
//!
//! | Music         | Ink                                                          |
//! | ------------- | ------------------------------------------------------------ |
//! | Kick          | A new band of color starts, with a small swell where it pours |
//! | Bass          | Whirlpools, and ripples on the surface: wide for low notes   |
//! | Snare or clap | A stylus cuts through the paint, and a bright line is poured |
//! | Hats          | Hairlines in the ink                                         |
//! | Downbeat      | A gold line, and a puff each way that curls up               |
//! | Build         | The ink darkens and winds up around one spot                 |
//! | Drop          | It splashes out from there in a new palette                  |
//!
//! Nothing shakes or flashes: the picture itself never moves.

use super::LOOKS;
use super::score::Score;
use crate::change::Change;
use crate::events::MusicEvents;
use crate::gpu::{Vec2, Vec4};
use crate::hits::{Hits, Random, SPENT};
use crate::levels::{Levels, ease, smoothstep};

pub const WELLS: usize = 8;
pub const NIBS: usize = 7;
pub const WHIRLS: usize = 5;
pub const CUTS: usize = 4;
pub const POPS: usize = 6;

const TAU: f32 = std::f32::consts::TAU;
const MANDALA: usize = 3;
const BRUSH: usize = 4;

/// Folds of the mandala, and the spacing of combs and cells, per version.
const FOLDS: [f32; 5] = [8.0, 12.0, 6.0, 10.0, 7.0];
const COMBS: [f32; 4] = [0.30, 0.20, 0.42, 0.25];
const CELLS: [f32; 4] = [0.72, 0.56, 0.92, 0.64];

/// Everything the shaders need to know about this moment.
#[derive(Debug, Clone)]
pub struct Motion {
    pub time: f32,
    pub score: Score,
    pub change: Change<LOOKS>,
    pub looks: [f32; LOOKS],
    /// Half the picture's size; the shorter side is 1.
    pub extent: Vec2,
    /// Grows as the flow of each look moves on, faster with more drive.
    pub pace: f32,
    pub wells: [Vec4; WELLS],
    /// Where each brush is now and was a step ago.
    pub nibs: [Vec4; NIBS],
    pub hairs: [Vec4; NIBS],
    pub whirls: [Vec4; WHIRLS],
    pub slashes: [Vec4; CUTS],
    pub cuts: [Vec4; CUTS],
    pub pops: [Vec4; POPS],
    pub marble: Vec4,
    pub comb: Vec4,
    pub mandala: Vec4,
    pub foam: Vec4,
    pub focus: Vec4,
    pub drive: f32,
    pub tension: f32,
    /// 1 when a build has taken the light from all but the raised lines.
    pub drain: f32,
    pub loudness: f32,
    pub bass: f32,
    pub bass_pitch: f32,
    pub ripple: f32,
    pub mids: f32,
    pub kick: f32,
    /// 1 right after a downbeat, fading.
    pub beat: f32,
    pub bars: usize,
    pub kicks_heard: usize,
    pub drop_age: f32,
    pub drop: f32,
    /// How fast a drop throws ink out now.
    pub burst: f32,
    pub splash: f32,
    version: usize,
    stroke: f32,
    press: f32,
    kicks: Hits<POPS>,
    snares: Hits<CUTS>,
    random: Random,
}

impl Default for Motion {
    fn default() -> Self {
        let mut motion = Self {
            time: 0.0,
            score: Score::default(),
            change: Change::default(),
            looks: [1.0, 0.0, 0.0, 0.0, 0.0],
            extent: Vec2::new(1.5, 1.0),
            pace: 1.0,
            wells: [Vec4::ZERO; WELLS],
            nibs: [Vec4::ZERO; NIBS],
            hairs: [Vec4::ZERO; NIBS],
            whirls: [Vec4::new(0.0, 0.0, 0.0, 1.0); WHIRLS],
            slashes: [Vec4::new(0.0, 0.0, 1.0, 0.0); CUTS],
            cuts: [Vec4::new(SPENT, 0.0, 0.0, 1.0); CUTS],
            pops: [Vec4::new(0.0, 0.0, 0.0, 1.0); POPS],
            marble: Vec4::new(0.0, 1.0, 0.1, COMBS[0]),
            comb: Vec4::ZERO,
            mandala: Vec4::new(FOLDS[0], 0.0, 1.0, 0.1),
            foam: Vec4::new(CELLS[0], 0.0, 0.08, 0.0),
            focus: Vec4::new(0.0, 0.0, 1.0, 0.0),
            drive: 0.0,
            tension: 0.0,
            drain: 0.0,
            loudness: 0.0,
            bass: 0.0,
            bass_pitch: 0.4,
            ripple: 0.0,
            mids: 0.0,
            kick: 0.0,
            beat: 0.0,
            bars: 0,
            kicks_heard: 0,
            drop_age: SPENT,
            drop: 0.0,
            burst: 0.0,
            splash: 0.0,
            version: 0,
            stroke: 0.0,
            press: 1.0,
            kicks: Hits::new(),
            snares: Hits::new(),
            random: Random::default(),
        };
        motion.place(0.0);
        motion
    }
}

impl Motion {
    pub fn set_look(&mut self, look: usize, jump: bool) {
        if jump {
            self.change.jump(look);
        } else {
            let dir = self.random.anywhere().truncate();
            self.change.start(look, dir);
        }
        self.looks = self.change.weights();
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        let short = width.min(height).max(1.0);
        self.extent = Vec2::new(width / short, height / short);
    }

    /// How far across the picture the change's front moves, as a direction.
    pub fn sweep(&self) -> Vec2 {
        let sweep = self.change.sweep();
        let dir = Vec2::new(sweep.x, sweep.y);
        dir.try_normalize().unwrap_or(Vec2::X)
    }

    pub fn update(&mut self, dt: f32, events: &MusicEvents, levels: &Levels) {
        self.time += dt;
        self.change.update(dt);
        self.looks = self.change.weights();
        self.score.update(dt, events, levels);
        self.listen(dt, events, levels);
        self.react(dt, events);
        self.place(dt);
    }

    fn anywhere(&mut self, share: f32) -> Vec2 {
        Vec2::new(
            self.extent.x * self.random.between(-share, share),
            self.extent.y * self.random.between(-share, share),
        )
    }

    /// Follows the levels and stores new hits.
    fn listen(&mut self, dt: f32, events: &MusicEvents, levels: &Levels) {
        self.kicks.age(dt);
        self.snares.age(dt);
        self.drive = events.drive;
        self.tension = ease(self.tension, events.tension, 0.15, dt);
        self.loudness = levels.loudness;
        self.mids = ease(self.mids, levels.mids, 0.08, dt);
        let bass = levels.bass * (0.25 + events.drive * 0.75);
        let seconds = if bass > self.bass { 0.04 } else { 0.18 };
        self.bass = ease(self.bass, bass, seconds, dt);
        self.bass_pitch = ease(self.bass_pitch, events.bass_pitch, 0.12, dt);
        self.drop_age = events.drop_age.min(SPENT);
        self.drop = events.drop_strength;
        if events.kick.hit {
            self.kicks_heard += 1;
            let slot = self.kicks.add(events.kick.strength, 0.0);
            let spot = self.kick_spot();
            self.pops[slot] = Vec4::new(spot.x, spot.y, 0.0, 0.15);
        }
        if events.snare.hit {
            let bend = self.random.between(-0.9, 0.9);
            let slot = self.snares.add(events.snare.strength, bend);
            let long = self.random.between(0.55, 0.95);
            let turn = self.random.next() * TAU;
            let spot = self.anywhere(0.7);
            let (sin, cos) = turn.sin_cos();
            self.slashes[slot] = Vec4::new(
                spot.x - cos * long * 0.5,
                spot.y - sin * long * 0.5,
                cos,
                sin,
            );
            self.cuts[slot].w = long;
        }
        if events.downbeat {
            self.bars += 1;
            self.beat = 0.4 + events.drive * 0.6;
            let turn = self.bars as f32 * 2.4;
            let (sin, cos) = turn.sin_cos();
            self.focus[2] = cos;
            self.focus[3] = sin;
        }
        // A drop or 16 bars bring the next version of every look.
        if events.dropped || (events.downbeat && self.bars.is_multiple_of(16)) {
            self.version += 1;
        }
        if events.dropped {
            // Never twice the same splash, nor the same one in two looks.
            self.splash = self.random.next() * 100.0 + self.look() as f32 * 1.9;
        }
        self.beat *= (-dt / 0.2).exp();
    }

    /// The look there is most of now.
    fn look(&self) -> usize {
        if self.looks[self.change.target()] > 0.5 {
            self.change.target()
        } else {
            self.change.origin()
        }
    }

    /// Where this kick swells: one of the places ink comes from.
    fn kick_spot(&mut self) -> Vec2 {
        let turn = self.kicks_heard;
        match self.look() {
            0 => {
                let well = self.wells[turn * 3 % WELLS];
                Vec2::new(well.x, well.y)
            }
            MANDALA => Vec2::ZERO,
            BRUSH => {
                let nib = self.nibs[turn % NIBS];
                Vec2::new(nib.x, nib.y)
            }
            _ => self.anywhere(0.8),
        }
    }

    fn react(&mut self, dt: f32, events: &MusicEvents) {
        for (pop, kick) in self.pops.iter_mut().zip(&self.kicks.slots) {
            let push = kick.strength * smoothstep(0.0, 0.04, kick.age) * (-kick.age / 0.11).exp();
            pop[2] = if push > 0.01 { push * 2.2 } else { 0.0 };
        }
        for (cut, snare) in self.cuts.iter_mut().zip(&self.snares.slots) {
            let push = snare.strength * (1.0 - smoothstep(0.16, 0.24, snare.age));
            cut[0] = snare.age;
            cut[1] = push;
            cut[2] = snare.seed;
        }
        self.kick = events.kick.strength
            * smoothstep(0.0, 0.04, events.kick.age)
            * (-events.kick.age / 0.15).exp();
        self.ripple += dt * (2.0 + 5.0 * self.bass_pitch);

        let drained = smoothstep(0.2, 0.95, events.tension);
        let seconds = if drained > self.drain { 0.35 } else { 0.08 };
        self.drain = ease(self.drain, drained, seconds, dt);
        let burst =
            self.drop * (-self.drop_age / 0.17).exp() * smoothstep(0.0, 0.05, self.drop_age);
        self.burst = if burst > 0.01 { burst * 4.5 } else { 0.0 };
        let pace = 0.55 + self.drive * 0.55 + self.loudness * 0.15;
        self.pace = ease(self.pace, pace, 0.6, dt);
    }

    /// Moves the places each look works from.
    fn place(&mut self, dt: f32) {
        let t = self.time;
        let Vec2 { x: wide, y: tall } = self.extent;
        // Spread by the golden ratio, so any shape of picture fills evenly.
        let across_first = wide >= tall;
        let mut k = 0.0;
        for well in &mut self.wells {
            let long = (k + 0.5) / WELLS as f32 * 2.0 - 1.0;
            let short = (k * 0.618_034 + 0.25) % 1.0 * 2.0 - 1.0;
            let (x, y) = if across_first {
                (long, short)
            } else {
                (short, long)
            };
            let sway = [(t * 0.071 + k * 2.1).sin(), (t * 0.083 + k * 1.3).cos()];
            *well = Vec4::new(
                x * wide * 0.86 + sway[0] * 0.14,
                y * tall * 0.74 + sway[1] * 0.12,
                0.026 + 0.009 * (k * 1.9 + t * 0.05).sin(),
                k % 4.0,
            );
            k += 1.0;
        }

        let version = self.version;
        let lean = 0.35 * (t * 0.023).sin() + if version.is_multiple_of(2) { 0.0 } else { 0.9 };
        self.marble.x = ease(self.marble.x, lean.sin(), 1.5, dt);
        self.marble.y = ease(self.marble.y, lean.cos(), 1.5, dt);
        let length = self.marble.x.hypot(self.marble.y).max(1e-3);
        self.marble.x /= length;
        self.marble.y /= length;
        self.marble.z = 0.16;
        self.marble.w = ease(self.marble.w, COMBS[version % COMBS.len()], 1.5, dt);
        self.comb = Vec4::new(
            1.5 + self.bass * 1.5,
            1.4 + self.bass * 0.8,
            0.12 * (t * 0.31).sin(),
            0.25 + 0.2 * (t * 0.17).sin(),
        );

        self.mandala.x = FOLDS[version % FOLDS.len()];
        self.mandala.y += dt * (0.03 + self.drive * 0.03 + self.tension * 0.3);
        self.mandala.z = 0.35 + self.bass * 0.35;
        self.mandala.w = 0.17;

        self.foam.x = ease(self.foam.x, CELLS[version % CELLS.len()], 1.5, dt);
        self.foam.y = 0.0;
        self.foam.z = 0.17;
        self.foam.w += dt * 0.006;

        let mut k = 0.0;
        for whirl in &mut self.whirls {
            let x = (t * (0.11 + k * 0.023) + k * 2.4).sin() * wide * 0.8;
            let y = (t * (0.13 + k * 0.019) + k * 1.7).cos() * tall * 0.75;
            let way = if k % 2.0 < 0.5 { 1.0 } else { -1.0 };
            let radius = 0.42 - 0.26 * self.bass_pitch;
            *whirl = Vec4::new(x, y, way * self.bass * self.bass * 0.45, radius);
            k += 1.0;
        }
        self.brush(dt);
        // Builds gather a little off the middle, somewhere else each time.
        let turn = version as f32 * 2.4;
        let aside = if self.looks[MANDALA] > 0.5 { 0.0 } else { 0.22 };
        self.focus.x = ease(self.focus.x, turn.cos() * aside * wide, 1.2, dt);
        self.focus.y = ease(self.focus.y, turn.sin() * aside * tall, 1.2, dt);
    }

    fn brush(&mut self, dt: f32) {
        self.stroke += dt * (0.5 + self.drive * 0.5 + self.tension * 0.8);
        let press = 0.75 + 0.35 * self.loudness + 0.35 * self.bass;
        self.press = ease(self.press, press, 0.35, dt);
        let press = self.press;
        // The same few brushes cover a wide picture with broader strokes. They
        // lift while a drop bursts, which would shear the strokes into steps.
        let room = (self.extent[0] * self.extent[1] / 1.5).sqrt().min(1.5);
        let width = if self.looks[BRUSH] > 0.0 {
            0.16 * press * room * (1.0 - smoothstep(0.1, 0.8, self.burst))
        } else {
            0.0
        };
        let mut k = 0.0;
        for (nib, hair) in self.nibs.iter_mut().zip(&mut self.hairs) {
            let now = stroke(self.extent, self.stroke, k);
            let next = stroke(self.extent, self.stroke + 1e-2, k);
            let angle = (next.y - now.y).atan2(next.x - now.x);
            // The short way around from the last angle.
            let turn = angle - hair.w;
            let turn = turn - (turn / TAU).round() * TAU;
            *nib = Vec4::new(now.x, now.y, nib.x, nib.y);
            *hair = Vec4::new(width, k % 4.0, angle - turn, angle);
            k += 1.0;
        }
    }
}

/// Where brush `k` is after `s` seconds of painting: loops along a path that
/// wanders over the whole picture.
fn stroke(Vec2 { x: wide, y: tall }: Vec2, s: f32, k: f32) -> Vec2 {
    let way = if k % 2.0 < 0.5 { 1.0 } else { -1.0 };
    let (sin, cos) = (way * s * (1.5 + k * 0.17) + k).sin_cos();
    let size = (0.40 + 0.10 * (s * 0.4 + k).sin()) * (wide * tall / 1.5).sqrt().min(1.5);
    // The loops stay evenly spaced along one long knot, so that no part of the
    // picture is left bare for long. They drift more slowly than the brush
    // goes around, or it would stop and turn on the spot.
    let place = k / NIBS as f32 * TAU;
    Vec2::new(
        (s * 0.16 + place).sin() * wide * 0.84 + cos * size,
        (s * 0.12 + place * 3.0).sin() * tall * 0.78 + sin * size,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// Runs `seconds` of music with the events `set` describes.
    fn run(
        motion: &mut Motion,
        seconds: f32,
        mut set: impl FnMut(&mut MusicEvents, f32),
        mut check: impl FnMut(&Motion),
    ) {
        let levels = Levels::default();
        let mut time = 0.0;
        while time < seconds {
            let mut events = MusicEvents::default();
            set(&mut events, time);
            motion.update(DT, &events, &levels);
            check(motion);
            time += DT;
        }
    }

    fn kicks(events: &mut MusicEvents, time: f32) {
        let since = time % 0.5;
        events.kick.hit = since < DT;
        events.kick.age = since;
        events.kick.strength = 1.0;
    }

    #[test]
    fn kicks_start_softly_and_fade_before_the_next() {
        for look in 0..LOOKS {
            let mut motion = Motion::default();
            motion.set_look(look, true);
            let mut last = [0.0; POPS];
            let mut strongest = 0.0_f32;
            run(&mut motion, 4.0, kicks, |motion| {
                for (old, pop) in last.iter_mut().zip(&motion.pops) {
                    assert!(pop[2] - *old < 1.4, "a kick jumped");
                    strongest = strongest.max(pop[2]);
                    *old = pop[2];
                }
                assert!(motion.pops.iter().filter(|pop| pop[2] > 0.3).count() <= 1);
            });
            assert!(strongest > 0.8);
        }
    }

    #[test]
    fn a_build_gathers_and_a_drop_bursts_once() {
        let mut motion = Motion::default();
        run(
            &mut motion,
            6.0,
            |events, time| events.tension = time / 6.0,
            |motion| assert!(motion.burst <= 0.0),
        );
        assert!(motion.tension > 0.9 && motion.drain > 0.8);
        let mut burst = Vec::new();
        let drop = |events: &mut MusicEvents, time: f32| {
            events.dropped = time < DT;
            events.drop_age = time;
            events.drop_strength = 1.0;
        };
        run(&mut motion, 2.0, drop, |motion| burst.push(motion.burst));
        let peak = burst.iter().copied().fold(0.0, f32::max);
        assert!(peak > 2.0);
        assert!(burst[0] < peak * 0.2, "the burst started at full strength");
        assert!(burst[burst.len() - 1] <= 0.0);
        assert!(motion.tension < 0.1);
    }

    #[test]
    fn brushes_never_jump_and_stay_near_the_picture() {
        for (width, height) in [(1500.0, 1000.0), (3440.0, 1440.0), (900.0, 1600.0)] {
            let mut motion = Motion::default();
            motion.resize(width, height);
            motion.set_look(BRUSH, true);
            run(&mut motion, 0.1, |_, _| {}, |_| {});
            run(&mut motion, 60.0, kicks, |motion| {
                for (nib, hair) in motion.nibs.iter().zip(&motion.hairs) {
                    let moved = (nib[0] - nib[2]).hypot(nib[1] - nib[3]);
                    assert!(moved < 0.06, "a brush jumped by {moved}");
                    let turned = (hair[2] - hair[3]).abs();
                    assert!(turned < 0.3, "a brush turned on the spot by {turned}");
                    assert!(nib[0].abs() < motion.extent[0] + 0.7);
                    assert!(nib[1].abs() < motion.extent[1] + 0.7);
                }
            });
        }
    }

    #[test]
    fn wells_spread_over_any_shape_of_picture() {
        for (width, height) in [(3440.0, 1440.0), (900.0, 1600.0), (1000.0, 1000.0)] {
            let mut motion = Motion::default();
            motion.resize(width, height);
            motion.update(DT, &MusicEvents::default(), &Levels::default());
            // Each half of the picture gets its share, both ways.
            for side in 0..2 {
                let near = motion.wells.iter().filter(|well| well[side] < 0.0).count();
                assert!((3..=5).contains(&near), "{near} of 8 wells on one side");
            }
        }
    }
}
