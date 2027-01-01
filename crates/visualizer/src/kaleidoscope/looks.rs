//! What tells the Kaleidoscope's looks apart, and how one becomes another.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, FRAC_PI_6, FRAC_PI_8};

use super::LOOKS;
use crate::gpu::{Vec2, Vec3, Vec4};
use crate::levels::smoothstep;

type Rgb = [f32; 3];

/// The shape and colors of one look.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    /// Angles of the two mirrors that cut the quarter plane into sectors. A
    /// quarter turn leaves the quarter as it is.
    mirrors: [f32; 2],
    /// Turn between one inner fold and the next.
    turn: f32,
    /// How far apart the inner mirrors stand.
    spread: f32,
    /// Size of a block with its share of the seam, in half screen heights.
    pub cell: [f32; 2],
    /// How far every other row is shifted, in blocks.
    bond: f32,
    /// Width of the seams.
    seam: f32,
    /// How round the blocks are: 0 for square corners, 1 for columns.
    round: f32,
    /// How much the heights of neighboring blocks differ.
    jitter: f32,
    /// How far the camera stands from straight above, in radians.
    tilt: f32,
    /// How much of each relief: a dome, a crater's rim, terraces, and towers.
    relief: [f32; 4],
    /// The light under the blocks, the accent, and the metal, in linear light.
    light: Rgb,
    accent: Rgb,
    metal: Rgb,
}

/// Citadel, snowflake, amphitheater, and towers.
pub const KALEIDOSCOPE_LOOKS: [Look; LOOKS] = [
    Look {
        mirrors: [FRAC_PI_4, FRAC_PI_2],
        turn: FRAC_PI_4,
        spread: 1.0,
        cell: [0.16, 0.08],
        bond: 0.5,
        seam: 0.007,
        round: 0.12,
        jitter: 0.14,
        tilt: 0.62,
        relief: [1.0, 0.0, 0.0, 0.0],
        light: [1.0, 0.34, 0.06],
        accent: [0.35, 0.75, 1.0],
        metal: [0.62, 0.5, 0.46],
    },
    Look {
        mirrors: [FRAC_PI_3, FRAC_PI_6],
        turn: FRAC_PI_3,
        spread: 0.8,
        cell: [0.21, 0.055],
        bond: 0.5,
        seam: 0.006,
        round: 0.25,
        jitter: 0.1,
        tilt: 0.4,
        relief: [0.0, 1.0, 0.0, 0.0],
        light: [0.07, 0.42, 1.0],
        accent: [1.0, 0.5, 0.72],
        metal: [0.42, 0.52, 0.68],
    },
    Look {
        mirrors: [FRAC_PI_4, FRAC_PI_8],
        turn: FRAC_PI_4,
        spread: 0.65,
        cell: [0.095, 0.095],
        bond: 0.0,
        seam: 0.006,
        round: 1.0,
        jitter: 0.07,
        tilt: 0.55,
        relief: [0.0, 0.0, 1.0, 0.0],
        light: [0.52, 0.14, 1.0],
        accent: [1.0, 0.72, 0.25],
        metal: [0.52, 0.46, 0.64],
    },
    Look {
        mirrors: [FRAC_PI_4, FRAC_PI_2],
        turn: FRAC_PI_6,
        spread: 1.25,
        cell: [0.135, 0.135],
        bond: 0.0,
        seam: 0.009,
        round: 0.08,
        jitter: 0.3,
        tilt: 0.74,
        relief: [0.0, 0.0, 0.0, 1.0],
        light: [0.04, 0.8, 0.42],
        accent: [1.0, 0.5, 0.3],
        metal: [0.45, 0.58, 0.54],
    },
];

/// A look's numbers, gliding from one look to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub mirrors: Vec2,
    pub turn: f32,
    pub spread: f32,
    pub cell: Vec2,
    pub bond: f32,
    pub seam: f32,
    pub round: f32,
    pub jitter: f32,
    pub tilt: f32,
    pub relief: Vec4,
    pub light: Vec3,
    pub accent: Vec3,
    pub metal: Vec3,
}

impl Shape {
    pub fn of(look: &Look) -> Self {
        Self {
            mirrors: Vec2::from(look.mirrors),
            turn: look.turn,
            spread: look.spread,
            cell: Vec2::from(look.cell),
            bond: look.bond,
            seam: look.seam,
            round: look.round,
            jitter: look.jitter,
            tilt: look.tilt,
            relief: Vec4::from(look.relief),
            light: Vec3::from(look.light),
            accent: Vec3::from(look.accent),
            metal: Vec3::from(look.metal),
        }
    }

    /// `t` of the way from `a` to `b`. The mirrors swing and the blocks
    /// change size, so the same blocks become the next pattern.
    pub fn blend(a: &Self, b: &Self, t: f32) -> Self {
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        Self {
            mirrors: a.mirrors.lerp(b.mirrors, t),
            turn: lerp(a.turn, b.turn),
            spread: lerp(a.spread, b.spread),
            cell: a.cell.lerp(b.cell, t),
            bond: lerp(a.bond, b.bond),
            seam: lerp(a.seam, b.seam),
            round: lerp(a.round, b.round),
            jitter: lerp(a.jitter, b.jitter),
            tilt: lerp(a.tilt, b.tilt),
            relief: a.relief.lerp(b.relief, t),
            light: turn_hue(a.light, b.light, t),
            accent: turn_hue(a.accent, b.accent, t),
            metal: a.metal.lerp(b.metal, t),
        }
    }

    /// The height of the relief `r` from the middle, before the music.
    pub fn height(&self, r: f32) -> f32 {
        let dome = 0.5 * bell(r, 0.0, 0.52);
        let rim = 0.44 * bell(r, 0.6, 0.2) + 0.1 * bell(r, 0.0, 0.14);
        let terraces =
            (0.14 + 0.24 * (0.5 + 0.5 * (r * 15.0).cos())) * (1.0 - smoothstep(0.55, 1.1, r));
        let towers = 0.3 * (1.0 - smoothstep(0.45, 1.05, r));
        self.relief.dot(Vec4::new(dome, rim, terraces, towers))
    }

    #[cfg(test)]
    pub fn numbers(&self) -> Vec<f32> {
        [self.light, self.accent, self.metal]
            .iter()
            .flat_map(Vec3::to_array)
            .chain(self.relief.to_array())
            .chain(self.mirrors.to_array())
            .chain(self.cell.to_array())
            .chain([self.turn, self.spread, self.bond, self.seam])
            .chain([self.round, self.jitter, self.tilt])
            .collect()
    }
}

/// A color's hue as a share of the color wheel, its saturation, and its
/// brightest channel.
fn wheel(color: Vec3) -> Vec3 {
    let (high, low) = (color.max_element(), color.min_element());
    let spread = (high - low).max(1e-6);
    let sixth = if color.x >= high {
        (color.y - color.z) / spread
    } else if color.y >= high {
        2.0 + (color.z - color.x) / spread
    } else {
        4.0 + (color.x - color.y) / spread
    };
    Vec3::new(
        (sixth / 6.0).rem_euclid(1.0),
        (high - low) / high.max(1e-6),
        high,
    )
}

/// `t` of the way from `a` to `b` the short way round the color wheel, at a
/// steady pace. Mixing the colors instead would pass through grey, since some
/// looks' colors are nearly opposite.
fn turn_hue(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    let (from, to) = (wheel(a), wheel(b));
    let turn = (to.x - from.x + 0.5).rem_euclid(1.0) - 0.5;
    let hue = (from.x + turn * t) * 6.0;
    let mixed = from.lerp(to, t);
    let channel = |at: f32| {
        let x = ((hue + at).rem_euclid(6.0) - 3.0).abs() - 1.0;
        mixed.z * (1.0 + (x.clamp(0.0, 1.0) - 1.0) * mixed.y)
    };
    Vec3::new(channel(0.0), channel(4.0), channel(2.0))
}

/// A bell curve around `middle`, 1 at its top.
pub fn bell(r: f32, middle: f32, width: f32) -> f32 {
    let x = (r - middle) / width;
    (-x * x).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_of_palette_never_turns_grey() {
        for (i, from) in KALEIDOSCOPE_LOOKS.iter().enumerate() {
            let (a, b) = (
                Vec3::from(from.light),
                Vec3::from(KALEIDOSCOPE_LOOKS[(i + 1) % LOOKS].light),
            );
            assert!(turn_hue(a, b, 0.0).abs_diff_eq(a, 1e-4));
            assert!(turn_hue(a, b, 1.0).abs_diff_eq(b, 1e-4));
            for step in 0_u8..=20 {
                let color = turn_hue(a, b, f32::from(step) / 20.0);
                assert!(color.max_element() - color.min_element() > 0.6, "{color}");
            }
        }
    }
}
