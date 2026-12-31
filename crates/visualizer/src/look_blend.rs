//! The blend from one look to the next that Black Hole, Pulsar, and
//! Oscilloscope share. A new look starts from whatever shows now, even in the
//! middle of a change. Particles and Ink change with a front instead (see
//! `change.rs`), and Fractal bends its own numbers.

use crate::gpu::Vec3;
use crate::levels::smoothstep;

/// Seconds a change of look takes, as on the page.
const CHANGE_SECONDS: f32 = 1.2;

#[derive(Debug, Clone)]
pub struct LookBlend {
    /// Weights of the three looks, adding up to 1.
    pub weights: Vec3,
    look: usize,
    next_look: usize,
    change: f32,
    /// The weights the change started from.
    from: Vec3,
}

impl Default for LookBlend {
    fn default() -> Self {
        Self {
            weights: Vec3::X,
            look: 0,
            next_look: 0,
            change: 0.0,
            from: Vec3::X,
        }
    }
}

impl LookBlend {
    /// Heads for `look`, from 0 to 2, from whatever shows now, or jumps there
    /// at once. The look it already heads for carries on with the change.
    pub fn set(&mut self, look: usize, jump: bool) {
        if jump {
            self.look = look;
            self.change = 1.0;
        } else if look != self.next_look {
            self.look = self.next_look;
            self.change = 0.0;
            self.from = self.weights;
        }
        self.next_look = look;
        self.update(0.0);
    }

    pub fn update(&mut self, dt: f32) {
        if self.next_look != self.look {
            self.change = (self.change + dt / CHANGE_SECONDS).min(1.0);
            if self.change >= 1.0 {
                self.look = self.next_look;
            }
        }
        let blend = smoothstep(0.0, 1.0, self.change);
        if self.next_look == self.look {
            self.weights = Vec3::ZERO;
            self.weights[self.look] = 1.0;
        } else {
            self.weights = self.from * (1.0 - blend);
            self.weights[self.next_look] += blend;
        }
    }

    /// Which look is showing, and which it is heading for.
    pub const fn looks(&self) -> [usize; 2] {
        [self.look, self.next_look]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eases_to_the_new_look_and_lands_after_1_2_seconds() {
        let mut blend = LookBlend::default();
        blend.set(1, false);
        // A quarter of the way in time is less than that in weight.
        blend.update(0.3);
        assert!(
            blend
                .weights
                .abs_diff_eq(Vec3::new(0.843_75, 0.156_25, 0.0), 1e-5),
            "{}",
            blend.weights
        );
        blend.update(0.89);
        assert_eq!(blend.looks(), [0, 1]);
        blend.update(0.02);
        assert_eq!(blend.looks(), [1, 1]);
        assert_eq!(blend.weights, Vec3::Y);
    }
}
