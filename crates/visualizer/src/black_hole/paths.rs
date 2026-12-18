//! Light around a black hole, solved once. A port of the page's former
//! `lightPaths.ts`.
//!
//! A ray near a non-spinning hole stays in a plane and follows
//! u'' = 3u² - u, where u is 1 / distance and the derivative is by angle
//! around the hole (distances in units where the horizon is at 2). The
//! camera's distance is fixed, so its closest-approach parameter `b` alone
//! picks the ray, and two small tables answer both questions a renderer has:
//! where does this pixel's ray go, and which pixel shows this particle?

// Table sizes and indices are small, and the tables are stored as f32 and
// half floats on purpose, so these casts cannot lose anything that matters.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use std::f64::consts::PI;

use crate::hits::Random;

/// Camera distance from the hole.
pub const CAMERA_DISTANCE: f64 = 34.0;
/// Rays with a smaller `b` than this fall in.
pub const CRITICAL_B: f64 = 5.196_152_422_706_632;
/// Angle around the hole covered by the tables: one and a half turns.
pub const RAY_ANGLE: f64 = PI * 3.0;
pub const RAY_ROWS: usize = 512;
pub const RAY_STEPS: usize = 512;
pub const IMAGE_ANGLES: usize = 256;
pub const IMAGE_DEPTHS: usize = 256;
/// Share of the ray rows spent on rays that fall in.
pub const CAPTURED_SHARE: f64 = 0.35;
/// Samples along each side of the tiling noise volume.
pub const NOISE_SIZE: usize = 64;

/// Largest `b`: a ray leaving the camera at right angles.
pub fn max_b() -> f64 {
    CAMERA_DISTANCE / (1.0 - 2.0 / CAMERA_DISTANCE).sqrt()
}

/// `b` for a row position from 0 to 1, densest around the critical ray.
fn row_to_b(row: f64) -> f64 {
    if row < CAPTURED_SHARE {
        CRITICAL_B * (1.0 - (1.0 - row / CAPTURED_SHARE).powi(3))
    } else {
        let t = (row - CAPTURED_SHARE) / (1.0 - CAPTURED_SHARE);
        CRITICAL_B + (max_b() - CRITICAL_B) * t.powi(3)
    }
}

/// u along one ray at `RAY_STEPS` even angles from the camera. Below 0 the
/// ray has escaped; from 0.5 up it is inside the hole.
fn trace_ray(b: f64) -> [f32; RAY_STEPS] {
    let mut path = [0.0; RAY_STEPS];
    let bend = |u: f64| 3.0 * u * u - u;
    let mut u = 1.0 / CAMERA_DISTANCE;
    let mut du = (1.0 / b.max(1e-4).powi(2) - u * u * (1.0 - 2.0 * u))
        .max(0.0)
        .sqrt();
    let substeps = 4;
    let h = RAY_ANGLE / (RAY_STEPS - 1) as f64 / f64::from(substeps);
    for slot in &mut path {
        *slot = u.clamp(-1.0, 1.0) as f32;
        for _ in 0..substeps {
            if u >= 1.0 {
                u = 1.0;
            } else if u <= 0.0 {
                // Straight on to infinity, so the table blends across the edge.
                u += h * du.min(0.0);
            } else {
                let (k1, l1) = (du, bend(u));
                let (k2, l2) = (du + h / 2.0 * l1, bend(u + h / 2.0 * k1));
                let (k3, l3) = (du + h / 2.0 * l2, bend(u + h / 2.0 * k2));
                let (k4, l4) = (du + h * l3, bend(u + h * k3));
                u += h / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
                du += h / 6.0 * (l1 + 2.0 * l2 + 2.0 * l3 + l4);
            }
        }
    }
    path
}

/// The `b` at which a straight ray would pass a point.
fn straight_b(r: f64, angle: f64) -> f64 {
    let d = CAMERA_DISTANCE;
    d * r * angle.sin() / (d * d + r * r - 2.0 * d * r * angle.cos()).sqrt()
}

pub struct LightPaths {
    /// u by angle (columns) and `b` (rows, spaced by `row_to_b`).
    pub rays: Vec<f32>,
    /// b / r of the ray from the camera to a point, by its angle from the
    /// camera's direction, 0 to a full turn (columns), and sqrt(2 / r) (rows).
    /// Past half a turn this is the second image, seen around the far side.
    pub images: Vec<f32>,
}

pub fn solve() -> LightPaths {
    let row_b: Vec<f64> = (0..RAY_ROWS)
        .map(|row| row_to_b(row as f64 / (RAY_ROWS - 1) as f64))
        .collect();
    let rays: Vec<f32> = row_b.iter().flat_map(|&b| trace_ray(b)).collect();
    let mut images = vec![0.0; IMAGE_ANGLES * IMAGE_DEPTHS];
    for a in 0..IMAGE_ANGLES {
        let angle = a as f64 / (IMAGE_ANGLES - 1) as f64 * PI * 2.0;
        let at = angle / RAY_ANGLE * (RAY_STEPS - 1) as f64;
        let column = (at.floor() as usize).min(RAY_STEPS - 2);
        let blend = at - column as f64;
        let u = |row: usize| {
            let i = row * RAY_STEPS + column;
            f64::from(rays[i]) * (1.0 - blend) + f64::from(rays[i + 1]) * blend
        };
        for d in 0..IMAGE_DEPTHS {
            let root = (d as f64).max(0.5) / (IMAGE_DEPTHS - 1) as f64;
            let target = root * root / 2.0;
            // At a given angle, wider rays are always farther out.
            let (mut low, mut high) = (0, RAY_ROWS - 1);
            while high - low > 1 {
                let middle = usize::midpoint(low, high);
                if u(middle) > target {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            let (u_low, u_high) = (u(low), u(high));
            let t = if (u_low - u_high).abs() < f64::EPSILON {
                0.0
            } else {
                ((u_low - target) / (u_low - u_high)).clamp(0.0, 1.0)
            };
            let b = if a == 0 {
                straight_b(1.0 / target, 1e-4)
            } else {
                row_b[low] + (row_b[high] - row_b[low]) * t
            };
            images[d * IMAGE_ANGLES + a] = (b * target) as f32;
        }
    }
    LightPaths { rays, images }
}

/// Four octaves of smooth noise in one tiling volume from 0 to 1, so shaders
/// fetch it once.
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

/// A number as a half-precision float, rounded to the nearest one, for
/// textures that the GPU blends between texels.
pub fn half(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let magnitude = value.abs();
    if magnitude.is_nan() {
        return sign | 0x7e00;
    }
    if magnitude >= 65520.0 {
        return sign | 0x7c00;
    }
    if magnitude < 6.103_515_6e-5 {
        // Below the smallest normal half: steps of 2^-24.
        let steps = (magnitude * 16_777_216.0).round() as u16;
        return sign | steps;
    }
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mantissa = bits & 0x7f_ffff;
    // Round to nearest, ties to even, carrying into the exponent if needed.
    let mut half = ((exponent as u32) << 10) | (mantissa >> 13);
    let rest = mantissa & 0x1fff;
    if rest > 0x1000 || (rest == 0x1000 && half & 1 == 1) {
        half += 1;
    }
    sign | half as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rays_inside_the_critical_one_fall_in_and_wider_ones_escape() {
        let paths = solve();
        let row = |b: f64| {
            let t = ((b - CRITICAL_B) / (max_b() - CRITICAL_B)).cbrt();
            ((CAPTURED_SHARE + (1.0 - CAPTURED_SHARE) * t) * (RAY_ROWS - 1) as f64) as usize
        };
        let end = |row: usize| paths.rays[row * RAY_STEPS + RAY_STEPS - 1];
        assert!(end(10) >= 0.99, "a ray aimed at the hole falls in");
        assert!(end(row(8.0)) < 0.0, "a wide ray escapes");
        // A ray far out bends a little: it reaches u = 0 a bit past straight.
        let far = row(30.0);
        let crossing = (0..RAY_STEPS)
            .find(|&i| paths.rays[far * RAY_STEPS + i] < 0.0)
            .unwrap();
        let angle = crossing as f64 / (RAY_STEPS - 1) as f64 * RAY_ANGLE;
        assert!(angle > PI * 0.6 && angle < PI * 1.1, "{angle}");
    }

    #[test]
    fn a_point_in_front_of_the_hole_shows_almost_where_a_straight_line_would() {
        let paths = solve();
        // 10 units from the hole, a quarter turn from the camera's direction.
        let r: f64 = 10.0;
        let a = ((IMAGE_ANGLES - 1) as f64 / 4.0).round() as usize;
        let d = ((2.0 / r).sqrt() * (IMAGE_DEPTHS - 1) as f64).round() as usize;
        let angle = a as f64 / (IMAGE_ANGLES - 1) as f64 * 2.0 * PI;
        let root = d as f64 / (IMAGE_DEPTHS - 1) as f64;
        let r = 2.0 / (root * root);
        let bent = f64::from(paths.images[d * IMAGE_ANGLES + a]) * r;
        let straight = straight_b(r, angle);
        // Gravity bends the light outward, so the image sits a little wider.
        assert!(
            bent > straight && bent < straight * 1.25,
            "{bent} vs {straight}"
        );
    }

    #[test]
    fn noise_fills_its_range() {
        let noise = noise();
        assert_eq!(noise.len(), NOISE_SIZE.pow(3));
        assert_eq!(noise.iter().copied().min(), Some(0));
        assert_eq!(noise.iter().copied().max(), Some(255));
    }

    #[test]
    fn halves_round_to_the_nearest() {
        assert_eq!(half(0.0), 0);
        assert_eq!(half(1.0), 0x3c00);
        assert_eq!(half(-2.0), 0xc000);
        assert_eq!(half(0.5), 0x3800);
        assert_eq!(half(65504.0), 0x7bff);
        assert_eq!(half(1.0 / 3.0), 0x3555);
        assert_eq!(half(1e-7), 0x0002);
    }
}
