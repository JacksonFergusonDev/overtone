//! The brick wall the mirrors look at. Every block is a part with its own
//! weight and spring: a hit throws the blocks it lands on, and they swing
//! back on their own. Nothing here knows about music.
//!
//! The mirrors show the same dozen blocks all over the picture. If a block
//! were one part, then a hit on it would move a good share of the picture at
//! once. So the wall has layers, one for each distance from the middle, and
//! each layer's blocks move on their own. The mirrors still repeat what a
//! block does all the way around.

// Block indices are small, so these casts cannot lose anything.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::f32::consts::TAU;

use encase::ShaderType;

use crate::gpu::{Vec2, Vec4};
use crate::hits::Random;
use crate::levels::{ease, smoothstep};

/// Blocks along each side of the wall, which then repeats.
pub const SIDE: usize = 32;
/// Layers of the wall, and how much further out each is than the one before,
/// in half screen heights. A block between two is a blend of both.
pub const LAYERS: usize = 6;
pub const LAYER: f32 = 0.22;
pub const BLOCKS: usize = SIDE * SIDE * LAYERS;

/// The springs under the blocks, in radians a second, and how fast they calm
/// down: 1 would stop without swinging past.
const PISTON: f32 = 15.0;
const PISTON_DAMPING: f32 = 0.5;
const HINGE: f32 = 17.0;
const HINGE_DAMPING: f32 = 0.34;
/// The longest step the springs are worked out in.
const SUBSTEP: f32 = 1.0 / 120.0;
/// Velocity a full hit gives a block, for a throw of about 0.17.
const THROW: f32 = 4.4;
/// And how fast one sets a block tipping.
const TIP: f32 = 13.0;
/// How far across the wall a hit spreads in a second.
const SPREAD: f32 = 3.2;
/// Shapes a kick can strike.
pub const FIGURES: usize = 4;

/// Matches `Part` in `shaders/common.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq, ShaderType)]
pub struct Part {
    /// How far the block is thrown up, how far it floats over its seat, and
    /// the slope of its top.
    pub stand: Vec4,
    /// The warm light a kick squeezes out around it, the accent light of a
    /// clap or hat, the glow of its inlay, and a random number that tells it
    /// from the others.
    pub lit: Vec4,
}

/// What never changes about a block.
#[derive(Debug, Clone, Copy)]
struct Nature {
    /// How high it flies when it comes loose, and how soon it comes back.
    launch: f32,
    hang: f32,
    /// Where in the spectrum its inlay listens, or nothing if it has none.
    band: Option<f32>,
    /// Which way it tumbles while it floats.
    tumble: f32,
}

/// What a block is doing, which the shaders don't need to know.
#[derive(Debug, Clone, Copy, Default)]
struct Drive {
    /// How fast it is rising, and its top tipping.
    rise: f32,
    tip: Vec2,
    /// The warm and the accent light it is heading for, so that neither
    /// switches on in one frame.
    warm: f32,
    flash: f32,
}

#[derive(Debug, Clone, Copy)]
enum Blow {
    /// Throws a figure of blocks up.
    Figure(usize),
    /// Tips every third block like the slats of a shutter.
    Shutter(usize),
}

impl Blow {
    /// How hard it hits block `i`, whose middle is `d` from where it was
    /// aimed on the wall and `off` nearer or further from the middle, 0 to 1.
    fn weight(self, i: usize, d: Vec2, off: f32) -> f32 {
        let off = off.abs();
        match self {
            Self::Figure(figure) => figure_at(figure, d) * (1.0 - smoothstep(0.1, 0.28, off)),
            Self::Shutter(set) if (i % SIDE + 2 * (i / SIDE % SIDE)) % 3 == set => {
                (1.0 - smoothstep(0.12, 0.75, d.length())) * (1.0 - smoothstep(0.1, 0.4, off))
            }
            Self::Shutter(_) => 0.0,
        }
    }

    /// The share of the picture it should move: enough to be seen, and
    /// little enough that the rest holds still.
    const fn share(self) -> f32 {
        match self {
            Self::Figure(_) => 0.1,
            Self::Shutter(_) => 0.14,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Strike {
    blow: Blow,
    at: Spot,
    /// How large it is next to its usual size.
    size: f32,
    strength: f32,
    age: f32,
}

/// A point of the picture: where the mirrors put it on the wall, and how far
/// it is from the middle.
#[derive(Debug, Clone, Copy, Default)]
pub struct Spot {
    pub wall: Vec2,
    pub out: f32,
}

/// What the mirrors show: points spread evenly over the picture, and the
/// places a hit could be aimed at.
#[derive(Debug)]
pub struct Shown<'a> {
    pub picture: &'a [Spot],
    pub spots: &'a [Spot],
}

/// How the blocks are laid: size with seam, and the shift of every other row.
#[derive(Debug, Clone, Copy)]
pub struct Bond {
    pub cell: Vec2,
    pub shift: f32,
}

impl Bond {
    /// Where a block's middle is on the wall.
    fn place(self, i: usize) -> Vec2 {
        // The wall starts half its length below zero.
        let x = ((i % SIDE + SIDE / 2) % SIDE) as f32 - (SIDE / 2) as f32;
        let row = (i / SIDE % SIDE + SIDE / 2) % SIDE;
        let y = row as f32 - (SIDE / 2) as f32;
        let shift = if row.is_multiple_of(2) {
            0.0
        } else {
            self.shift
        };
        Vec2::new(x + 0.5 - shift, y + 0.5) * self.cell
    }

    /// The first layer's block at a point of the wall, as `block_at` in `blocks.wgsl`
    /// works it out.
    pub fn block_at(self, at: Vec2) -> usize {
        let wrap = |n: f32| (n as i32).rem_euclid(SIDE as i32) as usize;
        let row = (at.y / self.cell.y).floor();
        let shift = self.shift * row.rem_euclid(2.0);
        wrap((at.x / self.cell.x + shift).floor()) + SIDE * wrap(row)
    }

    /// From `at` to the middle of block `i`, the short way round, since the
    /// wall repeats.
    fn between(self, at: Vec2, i: usize) -> Vec2 {
        let wide = self.cell * SIDE as f32;
        let d = self.place(i) - at;
        d - wide * (d / wide).round()
    }
}

#[derive(Debug, Clone)]
pub struct Wall {
    pub parts: Box<[Part; BLOCKS]>,
    natures: Box<[Nature; BLOCKS]>,
    drives: Box<[Drive]>,
    strikes: Vec<Strike>,
}

impl Wall {
    pub fn new() -> Self {
        let mut random = Random::default();
        // The first numbers of the generator are alike.
        for _ in 0..16 {
            random.next();
        }
        let natures = Box::new(std::array::from_fn(|_| Nature {
            launch: random.next(),
            hang: random.next(),
            band: (random.next() < 0.42).then(|| random.next()),
            tumble: random.next() * TAU,
        }));
        // A block keeps its number in every layer, as it does its place.
        let numbers: [f32; SIDE * SIDE] = std::array::from_fn(|_| random.next());
        let parts = Box::new(std::array::from_fn(|i| Part {
            stand: Vec4::ZERO,
            lit: Vec4::new(0.0, 0.0, 0.0, numbers[i % numbers.len()]),
        }));
        Self {
            parts,
            natures,
            drives: vec![Drive::default(); BLOCKS].into_boxed_slice(),
            strikes: Vec::with_capacity(16),
        }
    }

    /// Puts every block back in its seat, dark and still.
    pub fn settle(&mut self) {
        for part in &mut *self.parts {
            part.stand = Vec4::ZERO;
            part.lit = Vec4::new(0.0, 0.0, 0.0, part.lit.w);
        }
        self.drives.fill(Drive::default());
        self.strikes.clear();
    }

    /// Throws up one of `FIGURES` shapes.
    pub fn punch(&mut self, bond: Bond, shown: &Shown, figure: usize, strength: f32) {
        self.strike(Blow::Figure(figure % FIGURES), bond, shown, strength);
    }

    /// Tips one of three interleaved sets of blocks, sweeping outward.
    pub fn shutter(&mut self, bond: Bond, shown: &Shown, set: usize, strength: f32) {
        self.strike(Blow::Shutter(set % 3), bond, shown, strength);
    }

    /// Aims a blow. The mirrors sometimes show one patch of the wall all over
    /// the picture, where a hit of the usual size would move everything at
    /// once, so this takes the spot and size that come closest to the blow's
    /// share of the picture.
    fn strike(&mut self, blow: Blow, bond: Bond, shown: &Shown, strength: f32) {
        let under: Vec<(usize, f32)> = (shown.picture.iter())
            .map(|at| (bond.block_at(at.wall), at.out))
            .collect();
        let mut best = (f32::INFINITY, Spot::default(), 1.0);
        for &spot in shown.spots {
            let wall = bond.place(bond.block_at(spot.wall));
            for size in [1.0, 0.75, 0.55, 0.4, 0.28] {
                let hit = under
                    .iter()
                    .filter(|(i, out)| {
                        let d = bond.between(wall, *i) / size;
                        blow.weight(*i, d, out - spot.out) > 0.15
                    })
                    .count();
                let share = hit as f32 / under.len() as f32;
                let off = (share - blow.share()).abs();
                if off < best.0 {
                    best = (off, Spot { wall, ..spot }, size);
                }
            }
        }
        let (_, at, size) = best;
        self.strikes.push(Strike {
            blow,
            at,
            size,
            strength,
            age: 0.0,
        });
    }

    /// Lets single blocks flash.
    pub fn glint(&mut self, count: usize, strength: f32, random: &mut Random) {
        for _ in 0..count {
            let i = (random.next() * BLOCKS as f32) as usize % BLOCKS;
            let flash = &mut self.drives[i].flash;
            *flash = flash.max(strength);
        }
    }

    /// Moves everything on by `dt`. `notes` is how strongly each part of the
    /// spectrum stands out, and `flight` how far along a drop is.
    pub fn update(&mut self, dt: f32, bond: Bond, notes: &[f32], flight: Flight) {
        self.land(dt, bond);
        let steps = (dt / SUBSTEP).ceil().max(1.0);
        let h = dt / steps;
        for ((part, nature), drive) in self
            .parts
            .iter_mut()
            .zip(self.natures.iter())
            .zip(self.drives.iter_mut())
        {
            let mut lift = part.stand.x;
            let mut slope = Vec2::new(part.stand.z, part.stand.w);
            let float = flight.height(nature);
            // A loose block turns a little as it hangs there.
            let rest = Vec2::from_angle(nature.tumble + flight.age * 0.5) * (float * 1.1).min(0.3);
            for _ in 0..steps as usize {
                let slowed = 2.0 * PISTON_DAMPING * PISTON * drive.rise;
                drive.rise -= (PISTON * PISTON * lift + slowed) * h;
                lift += drive.rise * h;
                let slowed = 2.0 * HINGE_DAMPING * HINGE * drive.tip;
                drive.tip -= (HINGE * HINGE * (slope - rest) + slowed) * h;
                slope += drive.tip * h;
            }
            part.stand = Vec4::new(lift, float, slope.x, slope.y);
            drive.warm = ease(drive.warm, 0.0, 0.24, dt);
            drive.flash = ease(drive.flash, 0.0, 0.13, dt);
            part.lit.x = ease(part.lit.x, drive.warm, 0.045, dt);
            part.lit.y = ease(part.lit.y, drive.flash, 0.03, dt);
            let note = nature.band.map_or(0.0, |band| {
                let at = (band * notes.len() as f32) as usize;
                notes.get(at).copied().unwrap_or(0.0)
            });
            let seconds = if note > part.lit.z { 0.05 } else { 0.45 };
            part.lit.z = ease(part.lit.z, note, seconds, dt);
        }
    }

    /// Passes on each strike to the blocks it reaches in this step.
    fn land(&mut self, dt: f32, bond: Bond) {
        for strike in &mut self.strikes {
            let (from, to) = (strike.age, strike.age + dt);
            strike.age = to;
            for (i, drive) in self.drives.iter_mut().enumerate() {
                let d = bond.between(strike.at.wall, i);
                let off = (i / (SIDE * SIDE)) as f32 * LAYER - strike.at.out;
                let due = d.length().max(off.abs()) / SPREAD;
                if due < from || due >= to {
                    continue;
                }
                let hit = strike.blow.weight(i, d / strike.size, off) * strike.strength;
                if hit <= 0.0 {
                    continue;
                }
                match strike.blow {
                    Blow::Figure(_) => {
                        drive.rise = drive.rise.max(hit * THROW);
                        drive.warm = drive.warm.max(hit);
                    }
                    Blow::Shutter(_) => {
                        drive.tip = Vec2::new(0.35, 1.0) * hit * TIP;
                        drive.flash = drive.flash.max(hit);
                    }
                }
            }
        }
        self.strikes.retain(|strike| strike.age < 1.0);
    }

    /// The most any block stands out over its place in the relief.
    pub fn reach(&self, bond: Bond) -> f32 {
        self.parts.iter().fold(0.0, |most, part| {
            let tip = Vec2::new(part.stand.z, part.stand.w).abs().dot(bond.cell) * 0.5;
            most.max(part.stand.x + part.stand.y + tip)
        })
    }
}

/// How strongly a figure throws the block `d` from its middle, 0 to 1.
fn figure_at(figure: usize, d: Vec2) -> f32 {
    let (x, y) = (d.x.abs(), d.y.abs());
    let band = |v: f32, width: f32| 1.0 - smoothstep(width * 0.8, width, v);
    match figure {
        // A cross, a frame, a stepped pyramid, and a diagonal blade.
        0 => {
            band(x.min(y), 0.075)
                * (1.0 - smoothstep(0.1, 0.42, x.max(y)) * 0.8)
                * band(x.max(y), 0.42)
        }
        1 => band((x.max(y) - 0.24).abs(), 0.065),
        2 => ((1.0 - x.max(y) / 0.3) * 1.3).clamp(0.0, 1.0),
        _ => band((d.x - d.y).abs(), 0.1) * (1.0 - smoothstep(0.2, 0.6, x.max(y))),
    }
}

/// Blocks torn from their seats by a drop: how hard, and how long ago.
#[derive(Debug, Clone, Copy)]
pub struct Flight {
    pub strength: f32,
    pub age: f32,
}

impl Flight {
    /// How far over its seat a block floats. Each leaves at its own speed and
    /// sinks back in its own time.
    fn height(self, nature: &Nature) -> f32 {
        // Most of the wall stays down, so the loose blocks stand out.
        let loose = smoothstep(0.35, 1.0, nature.launch);
        if self.strength <= 0.0 || loose <= 0.0 || self.age > 9.0 {
            return 0.0;
        }
        let up = self.age / (0.3 + 0.35 * nature.hang);
        let up = 1.0 - (-up * up * 2.5).exp();
        let down = 1.0 - smoothstep(0.8 + nature.hang, 3.6 + nature.hang * 3.4, self.age);
        self.strength * loose * 0.42 * up * down
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const BOND: Bond = Bond {
        cell: Vec2::new(0.16, 0.08),
        shift: 0.5,
    };
    const GROUNDED: Flight = Flight {
        strength: 0.0,
        age: 9.0,
    };

    /// The wall seen straight on, with one spot to aim at.
    fn aim(wall: &mut Wall, blow: Blow, spot: Vec2) {
        let picture: Vec<Spot> = (0..400_u16)
            .map(|i| Vec2::new(f32::from(i % 20), f32::from(i / 20)) * 0.11 - 1.1)
            .map(|wall| Spot { wall, out: 0.4 })
            .collect();
        let shown = Shown {
            picture: &picture,
            spots: &[Spot {
                wall: spot,
                out: 0.4,
            }],
        };
        wall.strike(blow, BOND, &shown, 1.0);
    }

    fn run(wall: &mut Wall, frames: usize) -> f32 {
        let mut most = 0.0_f32;
        for _ in 0..frames {
            wall.update(DT, BOND, &[], GROUNDED);
            for part in &*wall.parts {
                most = most.max(part.stand.x);
            }
        }
        most
    }

    #[test]
    fn a_punch_throws_a_few_blocks_which_swing_back_to_rest() {
        for figure in 0..FIGURES {
            let mut wall = Wall::new();
            aim(&mut wall, Blow::Figure(figure), Vec2::new(0.3, 0.2));
            wall.update(DT, BOND, &[], GROUNDED);
            let first = wall.reach(BOND);
            assert!(first < 0.08, "jumps {first} in a frame");
            let most = run(&mut wall, 20);
            assert!((0.12..0.25).contains(&most), "figure {figure}: {most}");
            let thrown = wall.parts.iter().filter(|p| p.lit.x > 0.05).count();
            assert!((6..BLOCKS / 20).contains(&thrown), "{thrown} blocks");
            run(&mut wall, 90);
            assert!(wall.reach(BOND) < 0.004, "still moving");
        }
    }

    #[test]
    fn a_shutter_tips_blocks_without_lifting_them() {
        let mut wall = Wall::new();
        aim(&mut wall, Blow::Shutter(1), Vec2::ZERO);
        let mut most = 0.0_f32;
        for _ in 0..30 {
            assert!(run(&mut wall, 1) < 1e-6);
            for part in &*wall.parts {
                most = most.max(part.stand.z.hypot(part.stand.w));
            }
        }
        assert!((0.3..0.7).contains(&most), "tips {most}");
        run(&mut wall, 120);
        assert!(wall.reach(BOND) < 0.004);
    }

    #[test]
    fn a_drop_tears_some_blocks_loose_and_they_all_come_back() {
        let mut wall = Wall::new();
        let mut before = vec![0.0; BLOCKS];
        let mut high = 0;
        for frame in 0..600 {
            let flight = Flight {
                strength: 1.0,
                age: frame as f32 * DT,
            };
            wall.update(DT, BOND, &[], flight);
            for (part, before) in wall.parts.iter().zip(&mut before) {
                assert!((part.stand.y - *before).abs() < 0.045, "a jump");
                *before = part.stand.y;
            }
            high = high.max(wall.parts.iter().filter(|p| p.stand.y > 0.1).count());
        }
        assert!((BLOCKS / 5..BLOCKS / 2).contains(&high), "{high} fly");
        assert!(wall.parts.iter().all(|p| p.stand.y == 0.0));
    }

    #[test]
    fn each_inlay_listens_to_its_own_part_of_the_spectrum() {
        let mut wall = Wall::new();
        for _ in 0..60 {
            wall.update(DT, BOND, &[0.0, 1.0, 0.0, 0.0], GROUNDED);
        }
        let lit = wall.parts.iter().filter(|p| p.lit.z > 0.5).count();
        assert!((BLOCKS / 20..BLOCKS / 6).contains(&lit), "{lit} glow");
    }

    #[test]
    fn finds_the_block_at_a_point() {
        for i in 0..SIDE * SIDE {
            assert_eq!(BOND.block_at(BOND.place(i)), i);
        }
    }

    #[test]
    fn a_hit_lands_around_the_point_it_was_aimed_at() {
        let mut wall = Wall::new();
        let at = Vec2::new(-0.7, 1.1);
        aim(&mut wall, Blow::Figure(2), at);
        run(&mut wall, 6);
        for (i, part) in wall.parts.iter().enumerate() {
            if part.lit.x > 0.1 {
                assert!(BOND.between(at, i).length() < 0.5);
            }
        }
    }
}
