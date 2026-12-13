//! The change from one look to the next, for a visualizer with `N` looks.
//!
//! The same particles or ink make up both looks. A front sweeps through the
//! old one, and whatever it reaches feels the old look's pull fade while the
//! new look's pull grows.

use crate::gpu::{Vec3, Vec4};
use crate::levels::smoothstep;

/// How long a change takes, in seconds.
const SECONDS: f32 = 6.5;
/// The share of it the front needs to cross the shape.
const SWEEP: f32 = 0.34;
/// How long the slowest particle takes, in seconds. The last ones to melt
/// must get there before the change ends.
const PARTICLE_SECONDS: f32 = 4.2;
/// How much faster a change runs when another is waiting.
const HURRY: f32 = 2.0;

const _: () = assert!(
    SECONDS * SWEEP + PARTICLE_SECONDS <= SECONDS,
    "every particle must arrive before the change ends"
);

#[derive(Debug, Clone)]
pub struct Change<const N: usize> {
    from: usize,
    to: usize,
    /// 0 at the old look, 1 at the new.
    progress: f32,
    /// How far it had come when it turned around to the old look.
    back: Option<f32>,
    next: Option<usize>,
    direction: Vec3,
}

impl<const N: usize> Default for Change<N> {
    fn default() -> Self {
        Self {
            from: 0,
            to: 0,
            progress: 0.0,
            back: None,
            next: None,
            direction: [0.0, 1.0, 0.0],
        }
    }
}

impl<const N: usize> Change<N> {
    pub fn jump(&mut self, look: usize) {
        *self = Self {
            from: look.min(N - 1),
            to: look.min(N - 1),
            ..Self::default()
        };
    }

    /// Heads for `look`, sweeping along `direction`.
    pub fn start(&mut self, look: usize, direction: Vec3) {
        let look = look.min(N - 1);
        self.next = None;
        if self.from == self.to {
            self.to = look;
            self.progress = 0.0;
            self.back = None;
            self.direction = direction;
        } else if look == self.from {
            self.back = self.back.or(Some(self.progress));
        } else if look != self.to || self.back.is_some() {
            // One change at a time; this one waits for the current to end.
            self.next = Some(look);
            self.direction = direction;
        }
    }

    pub fn update(&mut self, dt: f32) {
        if self.from == self.to {
            // Waits for an update of its own, so the shaders see each change
            // end before the next begins.
            if let Some(next) = self.next.take() {
                self.start(next, self.direction);
            }
            return;
        }
        if let Some(start) = self.back {
            // However far it had come, some particles have all the way to go.
            self.progress -= start.max(1e-3) * dt / PARTICLE_SECONDS * self.pace();
            if self.progress <= 0.0 {
                self.settle(self.from);
            }
        } else {
            self.progress += dt / SECONDS * self.pace();
            if self.progress >= 1.0 {
                self.settle(self.to);
            }
        }
    }

    fn settle(&mut self, look: usize) {
        self.from = look;
        self.to = look;
        self.progress = 0.0;
        self.back = None;
    }

    const fn pace(&self) -> f32 {
        if self.next.is_some() { HURRY } else { 1.0 }
    }

    /// How much of each look there is, adding up to 1.
    pub fn weights(&self) -> [f32; N] {
        let done = smoothstep(0.0, 1.0, self.progress);
        let mut weights = [0.0; N];
        weights[self.from] = 1.0 - done;
        weights[self.to] += done;
        weights
    }

    pub const fn origin(&self) -> usize {
        self.from
    }

    pub const fn target(&self) -> usize {
        self.to
    }

    /// How far the change is, from 0 at the old look to 1 at the new.
    pub const fn progress(&self) -> f32 {
        self.progress
    }

    /// Old look, new look, direction, pace.
    pub fn row(&self) -> Vec4 {
        [
            self.from as f32,
            self.to as f32,
            if self.back.is_some() { -1.0 } else { 1.0 },
            self.pace() / PARTICLE_SECONDS,
        ]
    }

    /// Which way the front moves, and how far it has come.
    pub fn sweep(&self) -> Vec4 {
        let [x, y, z] = self.direction;
        // Starts just short of the shape and ends past it.
        [x, y, z, (self.progress / SWEEP).min(1.0) * 1.05 - 0.01]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const UP: Vec3 = [0.0, 1.0, 0.0];

    fn run(change: &mut Change<5>, seconds: f32) {
        let mut last = change.weights();
        let mut left = seconds;
        while left > 0.0 {
            left -= DT;
            change.update(DT);
            let now = change.weights();
            assert!((now.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            for (a, b) in last.iter().zip(&now) {
                assert!((a - b).abs() < 0.05, "the look jumped");
            }
            last = now;
        }
    }

    #[test]
    fn moves_to_the_new_look() {
        let mut change = Change::<5>::default();
        change.start(3, UP);
        run(&mut change, 2.0);
        assert!(change.weights()[0] > 0.1 && change.weights()[3] > 0.1);
        run(&mut change, 4.7);
        assert_eq!((change.from, change.to), (3, 3));
    }

    #[test]
    fn turning_back_leaves_every_particle_time_to_return() {
        let mut change = Change::<5>::default();
        change.start(3, UP);
        run(&mut change, 2.0);
        change.start(0, UP);
        run(&mut change, PARTICLE_SECONDS - 0.1);
        assert_eq!((change.from, change.to), (0, 3));
        run(&mut change, 0.2);
        assert_eq!((change.from, change.to), (0, 0));
    }

    #[test]
    fn a_third_look_waits_for_the_change_to_finish() {
        let mut change = Change::<5>::default();
        change.start(3, UP);
        run(&mut change, 2.0);
        change.start(2, UP);
        change.start(4, UP);
        run(&mut change, 2.5);
        assert_eq!((change.from, change.to), (3, 4));
        run(&mut change, 7.0);
        assert_eq!((change.from, change.to), (4, 4));
    }
}
