//! The latest drum hits, and the random numbers that place them.

use crate::gpu::Vec4;

/// A hit this many seconds old has no effect left.
pub const SPENT: f32 = 10.0;

#[derive(Debug, Clone, Copy)]
pub struct Hit {
    pub age: f32,
    pub strength: f32,
    pub seed: f32,
}

const NO_HIT: Hit = Hit {
    age: SPENT,
    strength: 0.0,
    seed: 0.0,
};

/// The latest few hits of one drum.
#[derive(Debug, Clone)]
pub struct Hits<const N: usize> {
    pub slots: [Hit; N],
    next: usize,
}

impl<const N: usize> Hits<N> {
    pub const fn new() -> Self {
        Self {
            slots: [NO_HIT; N],
            next: 0,
        }
    }

    pub fn age(&mut self, dt: f32) {
        for hit in &mut self.slots {
            hit.age = (hit.age + dt).min(SPENT);
        }
    }

    /// Returns the slot the hit went into.
    pub fn add(&mut self, strength: f32, seed: f32) -> usize {
        let slot = self.next;
        self.slots[slot] = Hit {
            age: 0.0,
            strength,
            seed,
        };
        self.next = (slot + 1) % N;
        slot
    }
}

/// A small generator, so a replay of the same track looks the same twice.
#[derive(Debug, Clone)]
pub struct Random(u32);

impl Default for Random {
    fn default() -> Self {
        Self(0x9e37_79b9)
    }
}

impl Random {
    /// The next number from 0 up to 1.
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }

    pub fn anywhere(&mut self) -> Vec4 {
        let turn = self.next();
        self.direction(turn)
    }

    /// A direction somewhere in the quarter of a turn after `turn`.
    pub fn direction(&mut self, turn: f32) -> Vec4 {
        let y = self.between(-1.0, 1.0);
        let flat = (1.0 - y * y).sqrt();
        let (sin, cos) = ((turn + self.next() * 0.25) * std::f32::consts::TAU).sin_cos();
        Vec4::new(flat * cos, y, flat * sin, 0.0)
    }

    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.next()
    }
}
