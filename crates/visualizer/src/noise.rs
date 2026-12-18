//! Smooth noise in a tiling volume, shared by every visualizer that samples
//! it, and the same on every launch.

use crate::hits::Random;

/// Samples along each side of the volume.
pub const NOISE_SIZE: usize = 64;

/// Four octaves of smooth noise in one tiling volume from 0 to 1, so shaders
/// fetch it once.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
pub fn noise() -> Vec<u8> {
    let size = NOISE_SIZE;
    let mut random = Random::default();
    let mut sum = vec![0.0_f32; size * size * size];
    let mut cells = 4;
    let mut weight = 1.0;
    while cells <= 32 {
        let lattice: Vec<f32> = (0..cells * cells * cells).map(|_| random.next()).collect();
        let (mut cell, mut next, mut blend) = (vec![0; size], vec![0; size], vec![0.0; size]);
        for i in 0..size {
            let at = (i * cells) as f32 / size as f32;
            cell[i] = at.floor() as usize;
            next[i] = (cell[i] + 1) % cells;
            let t = at - cell[i] as f32;
            blend[i] = t * t * (3.0 - 2.0 * t);
        }
        let corner = |x: usize, y: usize, z: usize| lattice[x + (y + z * cells) * cells];
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let mut i = 0;
        for z in 0..size {
            for y in 0..size {
                for x in 0..size {
                    let row =
                        |yy, zz| lerp(corner(cell[x], yy, zz), corner(next[x], yy, zz), blend[x]);
                    let sheet = |zz| lerp(row(cell[y], zz), row(next[y], zz), blend[y]);
                    sum[i] += weight * lerp(sheet(cell[z]), sheet(next[z]), blend[z]);
                    i += 1;
                }
            }
        }
        cells *= 2;
        weight *= 0.5;
    }
    let low = sum.iter().copied().fold(f32::INFINITY, f32::min);
    let high = sum.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    sum.iter()
        .map(|v| ((v - low) / (high - low) * 255.0) as u8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_its_range() {
        let noise = noise();
        assert_eq!(noise.len(), NOISE_SIZE.pow(3));
        assert_eq!(noise.iter().copied().min(), Some(0));
        assert_eq!(noise.iter().copied().max(), Some(255));
    }

    #[test]
    fn tiles_along_every_axis() {
        let noise = noise();
        let n = NOISE_SIZE;
        let at = |x: usize, y: usize, z: usize| noise[x + (y + z * n) * n];
        // The jump across each wrap is no bigger than between neighbors.
        let mut inside = 0;
        let mut wraps = [0; 3];
        for a in 0..n {
            for b in 0..n {
                inside = inside
                    .max(at(0, a, b).abs_diff(at(1, a, b)))
                    .max(at(a, 0, b).abs_diff(at(a, 1, b)))
                    .max(at(a, b, 0).abs_diff(at(a, b, 1)));
                wraps[0] = wraps[0].max(at(0, a, b).abs_diff(at(n - 1, a, b)));
                wraps[1] = wraps[1].max(at(a, 0, b).abs_diff(at(a, n - 1, b)));
                wraps[2] = wraps[2].max(at(a, b, 0).abs_diff(at(a, b, n - 1)));
            }
        }
        for (axis, wrap) in wraps.into_iter().enumerate() {
            assert!(
                wrap <= inside + 4,
                "axis {axis} jumps {wrap} at the wrap, {inside} inside"
            );
        }
    }
}
