//! Smoothed spectrum grid and DSP feature extraction for quality verdicts.

use overtone_model::AudioFormat;

use super::super::spectrum::{FLOOR_DB, Summary};
use super::thresholds::{
    CONTENT_MIN_DB, FLAT_FLOOR_MAX_SPREAD_DB, FLAT_FLOOR_MIN_DROP_DB, FLAT_FLOOR_MIN_SPAN_HZ,
    FLOOR_MAX_SPREAD_DB, GRID_HZ, HARD_STEEPNESS_DB_PER_OCT, HIRES_EMPTY_HOLD_P95_DB,
    HIRES_EMPTY_MEAN_DB, HIRES_FLAT_MAX_PEAK_OVER_MEAN_DB, HIRES_FLAT_MAX_SPREAD_DB,
    HIRES_FLAT_MAX_TILT_DB, HIRES_ULTRA_LO_HZ, HIRES_ULTRA_MIN_SPAN_HZ,
    HIRES_UPSAMPLE_WARNING_DROP_DB, HOLD_GAP_MIN_DB, OPUS_EDGE_HZ, OPUS_EDGE_TOLERANCE_HZ,
    OPUS_FLOOR_MAX_SPREAD_DB, OPUS_FLOOR_MAX_TILT_DB, OPUS_LOSSY_AAC_FLOOR_HI_HZ,
    OPUS_LOSSY_DEEP_MAX_SPREAD_DB, OPUS_LOSSY_DEEP_STEP_DB, OPUS_LOSSY_MIN_STEP_DB,
    OPUS_LOSSY_MP3_FLOOR_HI_HZ, OPUS_LOSSY_SHARPNESS, OPUS_LOSSY_TOLERANCE_HZ, OPUS_MAX_STEP_DB,
    OPUS_MIN_STEP_DB, OPUS_SHARPNESS, REENCODE_SHELF_BELOW_DB, REENCODE_SHELF_MAX_HZ,
    REENCODE_SHELF_MAX_SPREAD_DB, REENCODE_SHELF_MIN_HZ, REENCODE_SHELF_OVER_FLOOR_DB,
    REENCODE_SHELF_PEAK_BELOW_DB, REENCODE_STEP_MAX_HZ, RETURN_MAX_DB, ROLLOFF_BELOW_MAX_DB,
    ROLLOFF_DEEP_BELOW_MAX_DB, ROLLOFF_DEEP_MID_DROP_DB, ROLLOFF_DEEP_REF_DROP_DB,
    ROLLOFF_DEEP_SLOPE_MIN_DB_PER_OCT, ROLLOFF_MID_DROP_DB, ROLLOFF_REF_DROP_DB,
    ROLLOFF_SLOPE_MIN_DB_PER_OCT, SCAN_MIN_HZ, SHELF_BELOW_DB, SHELF_MAX_HZ, SHELF_MIN_HZ,
    SHELF_OVER_FLOOR_DB, SHELF_PEAK_BELOW_DB, SHELF_STEP_MAX_HZ, SMOOTH_HZ,
    SOFT_STEEPNESS_DB_PER_OCT, SPORADIC_OVER_FLOOR_DB, STEP_MIN_DB, STEP_SHARPNESS, TOP_GUARD_HZ,
    WALL_MIN_DROP_DB,
};
use super::{OpusEdge, Wall, WallKind};

/// The smoothed spectrum and peak-hold on a common [`GRID_HZ`] grid.
pub(super) struct Grid {
    pub(super) smooth: Vec<f32>,
    hold: Vec<f32>,
    pub(super) top_hz: f32,
}

/// Summary of the ultrasonic band (> 25.5 kHz) in a hi-res file.
#[derive(Debug, Clone, Copy)]
pub(super) struct HiresUltrasonic {
    pub(super) empty: bool,
    pub(super) flat_splatter: bool,
    pub(super) ultra_hold_p95: f32,
    pub(super) nyquist_drop_db: f32,
    pub(super) nyquist_edge_hz: f32,
}

/// Parameters governing a two-step shelf search below an outer wall.
#[derive(Clone, Copy)]
struct ShelfSpec {
    min_width_hz: f32,
    max_width_hz: f32,
    step_max_hz: f32,
    below_db: f32,
    peak_below_db: f32,
    over_floor_db: f32,
    max_spread_db: Option<f32>,
}

struct ShelfStep {
    cutoff_hz: f32,
    upper_db: f32,
    lower_db: f32,
    drop_db: f32,
}

impl Grid {
    pub(super) fn new(summary: &Summary) -> Self {
        let bins = summary.mean_db.len();
        let nyquist = summary.sample_rate as f32 / 2.0;
        let points = (nyquist / GRID_HZ) as usize + 1;
        let half = SMOOTH_HZ / 2.0;
        let mut window = Vec::new();
        let smooth = (0..points)
            .map(|g| {
                let f = g as f32 * GRID_HZ;
                let lo = (((f - half) / summary.bin_hz).round().max(0.0) as usize).min(bins - 1);
                let hi = (((f + half) / summary.bin_hz).round() as usize).min(bins - 1);
                window.clear();
                window.extend_from_slice(&summary.mean_db[lo..=hi]);
                median(&mut window)
            })
            .collect();
        let hold = (0..points)
            .map(|g| {
                let band = (g as f32 * GRID_HZ / summary.band_hz) as usize;
                summary.hold_db[band.min(summary.hold_db.len() - 1)]
            })
            .collect();
        Self {
            smooth,
            hold,
            top_hz: nyquist - TOP_GUARD_HZ,
        }
    }

    pub(super) fn range(&self, lo_hz: f32, hi_hz: f32) -> std::ops::RangeInclusive<usize> {
        let lo = (lo_hz.max(0.0) / GRID_HZ).ceil() as usize;
        let hi = ((hi_hz.min(self.top_hz) / GRID_HZ).floor() as usize).min(self.smooth.len() - 1);
        lo..=hi
    }

    pub(super) fn mean(&self, lo_hz: f32, hi_hz: f32) -> Option<f32> {
        let values = self.smooth.get(self.range(lo_hz, hi_hz))?;
        (!values.is_empty()).then(|| values.iter().sum::<f32>() / values.len() as f32)
    }

    fn max(values: Option<&[f32]>) -> Option<f32> {
        values
            .filter(|v| !v.is_empty())
            .map(|v| v.iter().copied().fold(f32::NEG_INFINITY, f32::max))
    }

    pub(super) fn median_of(values: Option<&[f32]>) -> Option<f32> {
        let values = values.filter(|v| !v.is_empty())?;
        Some(median(&mut values.to_vec()))
    }

    fn at(&self, hz: f32) -> f32 {
        let index = ((hz / GRID_HZ).round().max(0.0) as usize).min(self.smooth.len() - 1);
        self.smooth[index]
    }

    /// Walks from `peak` within `[min_hz, max_hz]` to place a cutoff where the
    /// smoothed curve crosses halfway down a step (`mid`).
    fn refine_crossing(&self, peak: f32, mid: f32, min_hz: f32, max_hz: f32) -> f32 {
        let mut cutoff = peak;
        if self.at(cutoff) >= mid {
            while cutoff + GRID_HZ <= max_hz && self.at(cutoff + GRID_HZ) >= mid {
                cutoff += GRID_HZ;
            }
        } else {
            while cutoff - GRID_HZ >= min_hz && self.at(cutoff) < mid {
                cutoff -= GRID_HZ;
            }
        }
        cutoff
    }

    /// Scans for the lowest wall at or above `scan_lo_hz` that passes the
    /// "nothing comes back" tests.
    pub(super) fn find_wall(&self, scan_lo_hz: f32) -> Option<Wall> {
        let last = self.top_hz - 550.0;
        let mut g = (scan_lo_hz / GRID_HZ).ceil() as usize;
        while (g as f32) * GRID_HZ <= last {
            let drop = self.drop_at(g as f32 * GRID_HZ);
            if drop.is_none_or(|d| d < FLAT_FLOOR_MIN_DROP_DB) {
                g += 1;
                continue;
            }
            // Walk the cluster of candidates and take its strongest point.
            let mut best = (g, drop.unwrap_or(0.0));
            let mut next = g + 1;
            while (next as f32) * GRID_HZ <= last {
                match self.drop_at(next as f32 * GRID_HZ) {
                    Some(d) if d >= FLAT_FLOOR_MIN_DROP_DB => {
                        if d > best.1 {
                            best = (next, d);
                        }
                        next += 1;
                    }
                    _ => break,
                }
            }
            if let Some(wall) = self.measure_wall(best.0 as f32 * GRID_HZ) {
                return Some(wall);
            }
            g = next;
        }
        None
    }

    fn drop_at(&self, f: f32) -> Option<f32> {
        let below = self.mean(f - 1000.0, f - 250.0)?;
        let above = self.mean(f + 250.0, (f + 1000.0).min(self.top_hz))?;
        Some(below - above)
    }

    fn measure_wall(&self, peak_hz: f32) -> Option<Wall> {
        let below = self.mean(peak_hz - 1000.0, peak_hz - 250.0)?;
        let above = self.mean(peak_hz + 250.0, (peak_hz + 1000.0).min(self.top_hz))?;
        let drop = below - above;
        // A perfectly flat floor all the way to Nyquist is white noise, not
        // music: clipping splatter from decoding a loud MP3 to 16-bit, or
        // dither. A smaller step onto such a floor still counts as a wall.
        let wide_floor = self.smooth.get(self.range(peak_hz + 500.0, self.top_hz))?;
        let flat_floor = wide_floor.len() as f32 * GRID_HZ >= FLAT_FLOOR_MIN_SPAN_HZ
            && std_dev(wide_floor) <= FLAT_FLOOR_MAX_SPREAD_DB;
        if drop < WALL_MIN_DROP_DB && !flat_floor {
            return None;
        }

        // Nothing comes back in the mean (past the transition band, so a
        // LAME-style two-step edge, a 16 kHz step and then a sparse sfb21
        // shelf to 17 kHz, still counts as one wall)...
        let rise = Self::max(self.smooth.get(self.range(peak_hz + 500.0, self.top_hz)))? - above;
        if rise > RETURN_MAX_DB {
            return None;
        }
        // ...or in the peak-hold.
        let hold_below =
            Self::median_of(self.hold.get(self.range(peak_hz - 1500.0, peak_hz - 250.0)))?;
        let hold_above =
            Self::max(self.hold.get(self.range(peak_hz + 500.0, self.top_hz))).unwrap_or(FLOOR_DB);
        let hold_gap = hold_below - hold_above;
        let min_gap = if flat_floor {
            FLAT_FLOOR_MIN_DROP_DB - 2.0
        } else {
            HOLD_GAP_MIN_DB
        };
        if hold_gap < min_gap {
            return None;
        }

        // Place the cutoff where the curve crosses halfway down the step.
        let mid = f32::midpoint(below, above);
        let cutoff = self.refine_crossing(peak_hz, mid, peak_hz - 1000.0, peak_hz + 1000.0);

        let upper = self.mean(cutoff - 350.0, cutoff - 150.0)?;
        let lower = self.mean(cutoff + 150.0, cutoff + 350.0)?;
        let octaves = ((cutoff + 250.0) / (cutoff - 250.0)).log2();
        let steepness = (upper - lower) / octaves;

        let floor = self
            .smooth
            .get(self.range(cutoff + 500.0, cutoff + 1500.0))?;
        let floor_spread = std_dev(floor);

        let kind = if steepness >= HARD_STEEPNESS_DB_PER_OCT && floor_spread <= FLOOR_MAX_SPREAD_DB
        {
            WallKind::Hard
        } else if steepness >= SOFT_STEEPNESS_DB_PER_OCT {
            WallKind::Soft
        } else {
            return None;
        };
        Some(Wall {
            kind,
            cutoff_hz: self.step_above_shelf(cutoff, above).unwrap_or(cutoff),
            shelf_end_hz: cutoff,
            drop_db: drop,
            steepness_db_per_oct: steepness,
            floor_spread_db: floor_spread,
            hold_gap_db: hold_gap,
            sporadic_content_to_hz: None,
        })
    }

    /// Searches below `end` (a wall whose floor sits at `floor`) for the
    /// lowest sharp step onto a faint shelf matching `spec`.
    fn find_shelf_step(&self, end: f32, floor: f32, spec: ShelfSpec) -> Option<ShelfStep> {
        let lo = (end - spec.max_width_hz).max(SCAN_MIN_HZ);
        let hi = (end - spec.min_width_hz).min(spec.step_max_hz);
        if lo > hi {
            return None;
        }
        // Take the lowest step, where the music ends: the shelf can have a
        // sharper drop of its own further up. Neighboring grid points see the
        // same step, so keep the steepest point of the first run of them.
        let mut best: Option<(f32, f32, f32, f32, f32)> = None;
        let mut s = (lo / GRID_HZ).ceil() * GRID_HZ;
        while s <= hi {
            match self.shelf_step_at(s, end, floor, spec) {
                Some((fall, upper, lower, drop_db)) => {
                    if best.is_none_or(|(_, best_fall, _, _, _)| fall > best_fall) {
                        best = Some((s, fall, upper, lower, drop_db));
                    }
                }
                None if best.is_some() => break,
                None => {}
            }
            s += GRID_HZ;
        }
        let (peak, _, upper_db, lower_db, drop_db) = best?;
        let mid = f32::midpoint(upper_db, lower_db);
        let cutoff_hz =
            self.refine_crossing(peak, mid, (peak - 250.0).max(lo), (peak + 250.0).min(hi));
        Some(ShelfStep {
            cutoff_hz,
            upper_db,
            lower_db,
            drop_db,
        })
    }

    /// Whether `s` is a sharp step from music onto a faint shelf that ends at
    /// `end`: the fall across 200 Hz, the levels just below and above, and the
    /// drop from music to shelf.
    fn shelf_step_at(
        &self,
        s: f32,
        end: f32,
        floor: f32,
        spec: ShelfSpec,
    ) -> Option<(f32, f32, f32, f32)> {
        let upper = self.mean(s - 350.0, s - 150.0)?;
        let lower = self.mean(s + 150.0, (s + 350.0).min(end - 150.0))?;
        let fall = self.at(s - 100.0) - self.at(s + 100.0);
        if upper - lower < STEP_MIN_DB || fall < STEP_SHARPNESS * (upper - lower) {
            return None;
        }
        let music = self.mean(s - 900.0, s - 200.0)?;
        let shelf = self.mean(s + 150.0, end - 150.0)?;
        let shelf_max = Self::max(self.smooth.get(self.range(s + 200.0, end - 150.0)))?;
        if let Some(max_spread) = spec.max_spread_db {
            let shelf_vals = self.smooth.get(self.range(s + 250.0, end - 250.0))?;
            if std_dev(shelf_vals) > max_spread {
                return None;
            }
        }
        let drop_db = music - shelf;
        (drop_db >= spec.below_db
            && music - shelf_max >= spec.peak_below_db
            && shelf - floor >= spec.over_floor_db)
            .then_some((fall, upper, lower, drop_db))
    }

    /// The sharp step above a faint shelf that ends at `end`, the halfway
    /// point of a wall whose floor sits at `floor`. With a LAME-style
    /// two-step edge, `find_wall` can merge both steps and land halfway down
    /// the shelf-to-floor drop, overstating the low-pass by up to two
    /// kilohertz. The wall's shape (steepness, floor) is still measured at
    /// `end`, so only the reported frequency moves.
    fn step_above_shelf(&self, end: f32, floor: f32) -> Option<f32> {
        let spec = ShelfSpec {
            min_width_hz: SHELF_MIN_HZ,
            max_width_hz: SHELF_MAX_HZ,
            step_max_hz: SHELF_STEP_MAX_HZ,
            below_db: SHELF_BELOW_DB,
            peak_below_db: SHELF_PEAK_BELOW_DB,
            over_floor_db: SHELF_OVER_FLOOR_DB,
            max_spread_db: None,
        };
        self.find_shelf_step(end, floor, spec)
            .map(|step| step.cutoff_hz)
    }

    /// The Opus fingerprint: a sharp step at 20 kHz onto a floor that stays
    /// flat to the top of the band. Needs at least 1.5 kHz above the edge,
    /// so 44.1 kHz and up.
    pub(super) fn opus_edge(&self) -> Option<OpusEdge> {
        let floor_lo = OPUS_EDGE_HZ + 250.0;
        if self.top_hz < floor_lo + 1500.0 {
            return None;
        }
        let below = self.mean(OPUS_EDGE_HZ - 700.0, OPUS_EDGE_HZ - 150.0)?;
        let floor = self.smooth.get(self.range(floor_lo, self.top_hz))?;
        let above = floor.iter().sum::<f32>() / floor.len() as f32;
        let step_db = below - above;
        let half = floor.len() / 2;
        let tilt_db = floor[..half].iter().sum::<f32>() / half as f32
            - floor[half..].iter().sum::<f32>() / (floor.len() - half) as f32;
        if !(OPUS_MIN_STEP_DB..=OPUS_MAX_STEP_DB).contains(&step_db) {
            return None;
        }
        let floor_spread_db = std_dev(floor);
        if floor_spread_db > OPUS_FLOOR_MAX_SPREAD_DB || tilt_db.abs() > OPUS_FLOOR_MAX_TILT_DB {
            return None;
        }
        // Sharp: most of the fall happens right at the edge.
        if self.at(OPUS_EDGE_HZ - 200.0) - self.at(OPUS_EDGE_HZ + 300.0) < OPUS_SHARPNESS * step_db
        {
            return None;
        }
        let mid = f32::midpoint(below, above);
        let mut edge_hz = OPUS_EDGE_HZ - 500.0;
        while edge_hz < OPUS_EDGE_HZ + 500.0 && self.at(edge_hz) >= mid {
            edge_hz += GRID_HZ;
        }
        ((edge_hz - OPUS_EDGE_HZ).abs() <= OPUS_EDGE_TOLERANCE_HZ).then_some(OpusEdge {
            edge_hz,
            step_db,
            floor_spread_db,
        })
    }

    /// Detects an Opus 20 kHz band-edge step preserved inside a high-bitrate
    /// 48 kHz MP3 or AAC file. Uses a narrower floor window for AAC
    /// (20.35 to 20.95 kHz, below FFmpeg AAC's 21 kHz cutoff) and a wider
    /// window for MP3 (20.35 to 22.5 kHz, ruling out LAME 320's 20.5 kHz
    /// lowpass).
    pub(super) fn opus_edge_lossy(&self, format: AudioFormat) -> Option<OpusEdge> {
        let floor_lo = OPUS_EDGE_HZ + 350.0;
        let floor_hi = match format {
            AudioFormat::Aac => OPUS_LOSSY_AAC_FLOOR_HI_HZ,
            AudioFormat::Mp3 => OPUS_LOSSY_MP3_FLOOR_HI_HZ,
            _ => return None,
        };
        if self.top_hz < floor_hi {
            return None;
        }
        let below = self.mean(OPUS_EDGE_HZ - 700.0, OPUS_EDGE_HZ - 150.0)?;
        let floor = self.smooth.get(self.range(floor_lo, floor_hi))?;
        if floor.len() < 6 {
            return None;
        }
        let above = floor.iter().sum::<f32>() / floor.len() as f32;
        let step_db = below - above;
        if !(OPUS_LOSSY_MIN_STEP_DB..=OPUS_MAX_STEP_DB).contains(&step_db) {
            return None;
        }
        // Reject tracks already rolling off steeply before 20 kHz.
        if let Some(pre) = self.mean(18_500.0, 19_200.0)
            && pre - below > 0.5 * step_db
        {
            return None;
        }
        let sharp = self.at(OPUS_EDGE_HZ - 200.0) - self.at(OPUS_EDGE_HZ + 350.0);
        if sharp < OPUS_LOSSY_SHARPNESS * step_db {
            return None;
        }
        let mid = f32::midpoint(below, above);
        let mut edge_hz = OPUS_EDGE_HZ - 500.0;
        while edge_hz < OPUS_EDGE_HZ + 500.0 && self.at(edge_hz) >= mid {
            edge_hz += GRID_HZ;
        }
        if (edge_hz - OPUS_EDGE_HZ).abs() > OPUS_LOSSY_TOLERANCE_HZ {
            return None;
        }
        let floor_spread_db = std_dev(floor);
        if step_db < OPUS_LOSSY_DEEP_STEP_DB {
            let half = floor.len() / 2;
            let tilt_db = floor[..half].iter().sum::<f32>() / half as f32
                - floor[half..].iter().sum::<f32>() / (floor.len() - half) as f32;
            if floor_spread_db > OPUS_FLOOR_MAX_SPREAD_DB || tilt_db.abs() > OPUS_FLOOR_MAX_TILT_DB
            {
                return None;
            }
        } else {
            let post = self
                .smooth
                .get(self.range(OPUS_EDGE_HZ + 500.0, floor_hi))?;
            if post.len() < 4 || std_dev(post) > OPUS_LOSSY_DEEP_MAX_SPREAD_DB {
                return None;
            }
        }
        Some(OpusEdge {
            edge_hz,
            step_db,
            floor_spread_db,
        })
    }

    /// Scans below a high-bitrate lossy file's outer lowpass wall (`end >= 19 kHz`)
    /// for an inner encoder's cliff onto a flat shelf (such as a 192 kbps MP3
    /// at 18.6 kHz re-encoded to 320 kbps MP3 at 20.1 kHz). Returns
    /// `(cutoff_hz, step_drop_db, step_steepness_db_per_oct)`.
    pub(super) fn reencode_step_above_shelf(&self, end: f32) -> Option<(f32, f32, f32)> {
        let floor = self.mean(end + 250.0, (end + 1000.0).min(self.top_hz))?;
        let spec = ShelfSpec {
            min_width_hz: REENCODE_SHELF_MIN_HZ,
            max_width_hz: REENCODE_SHELF_MAX_HZ,
            step_max_hz: REENCODE_STEP_MAX_HZ,
            below_db: REENCODE_SHELF_BELOW_DB,
            peak_below_db: REENCODE_SHELF_PEAK_BELOW_DB,
            over_floor_db: REENCODE_SHELF_OVER_FLOOR_DB,
            max_spread_db: Some(REENCODE_SHELF_MAX_SPREAD_DB),
        };
        let step = self.find_shelf_step(end, floor, spec)?;
        let octaves = ((step.cutoff_hz + 250.0) / (step.cutoff_hz - 250.0)).log2();
        let steepness = (step.upper_db - step.lower_db) / octaves;
        Some((step.cutoff_hz, step.drop_db, steepness))
    }

    /// True when the spectrum has already rolled off steeply before `cutoff_hz`,
    /// leaving a very quiet tail that an honest high-bitrate encoder drops near
    /// 16 to 19 kHz (such as a track low-passed at 12 kHz).
    pub(super) fn is_pre_rolled_off(&self, cutoff_hz: f32) -> bool {
        let Some(reference) = self.mean(1000.0, 8000.0) else {
            return false;
        };
        let Some(below) = self.mean(cutoff_hz - 1500.0, cutoff_hz - 400.0) else {
            return false;
        };
        let Some(mid_high) = self.mean(8000.0, 11_000.0) else {
            return false;
        };
        let dref = reference - below;
        let d8 = mid_high - below;
        let slope = if cutoff_hz >= 14_500.0
            && let Some(m11_12) = self.mean(11_000.0, 12_500.0)
        {
            let octaves = ((cutoff_hz - 950.0) / 11_750.0).log2();
            if octaves > 0.1 {
                (m11_12 - below) / octaves
            } else {
                0.0
            }
        } else {
            0.0
        };
        (below <= ROLLOFF_BELOW_MAX_DB
            && dref >= ROLLOFF_REF_DROP_DB
            && d8 >= ROLLOFF_MID_DROP_DB
            && slope >= ROLLOFF_SLOPE_MIN_DB_PER_OCT)
            || (below <= ROLLOFF_DEEP_BELOW_MAX_DB
                && dref >= ROLLOFF_DEEP_REF_DROP_DB
                && d8 >= ROLLOFF_DEEP_MID_DROP_DB
                && slope >= ROLLOFF_DEEP_SLOPE_MIN_DB_PER_OCT)
    }

    /// Measures the ultrasonic band above 25.5 kHz in a hi-res container to
    /// distinguish genuine ultrasonic content from an empty band or flat
    /// white clipping splatter left by upsampling loud CD/48 kHz audio.
    pub(super) fn hires_ultrasonic(&self) -> Option<HiresUltrasonic> {
        if self.top_hz < HIRES_ULTRA_LO_HZ + HIRES_ULTRA_MIN_SPAN_HZ {
            return None;
        }
        let ultra_range = self.range(HIRES_ULTRA_LO_HZ, self.top_hz);
        let ultra_smooth = self.smooth.get(ultra_range.clone())?;
        let ultra_hold = self.hold.get(ultra_range)?;
        if ultra_smooth.len() < 16 || ultra_hold.is_empty() {
            return None;
        }
        let ultra_mean = ultra_smooth.iter().sum::<f32>() / ultra_smooth.len() as f32;
        let ultra_sd = std_dev(ultra_smooth);
        let mid_u = f32::midpoint(HIRES_ULTRA_LO_HZ, self.top_hz);
        let ultra_tilt = self.mean(HIRES_ULTRA_LO_HZ, mid_u)? - self.mean(mid_u, self.top_hz)?;
        let mut sorted_hold = ultra_hold.to_vec();
        sorted_hold.sort_by(f32::total_cmp);
        let p95_idx = ((sorted_hold.len() - 1) * 95) / 100;
        let ultra_hold_p95 = sorted_hold[p95_idx];

        let pass_44 = self.mean(19_000.0, 21_200.0)?;
        let stop_44 = self.mean(25_000.0, 29_000.0)?;
        let pass_48 = self.mean(20_500.0, 23_200.0)?;
        let stop_48 = self.mean(25_500.0, 29_500.0)?;
        let drop_44 = pass_44 - stop_44;
        let drop_48 = pass_48 - stop_48;
        // Also check a 20 kHz MP3/lossy cutoff upsampled to hi-res (where
        // 19..21.2 kHz straddles the 20 kHz cliff). Requiring a localized
        // drop across 20 kHz (17.5..19.6 -> 20.5..22.5) distinguishes a
        // 20 kHz encoder wall from a smooth analog roll-off.
        let drop_20 = (|| {
            let pass_20 = self.mean(17_500.0, 19_600.0)?;
            let post_20 = self.mean(20_500.0, 22_500.0)?;
            let local_20 = pass_20 - post_20;
            let ultra_20 = pass_20 - stop_44;
            (local_20 >= HIRES_UPSAMPLE_WARNING_DROP_DB).then_some(local_20.min(ultra_20))
        })()
        .unwrap_or(0.0);
        let (nyquist_drop_db, nyquist_edge_hz) = if drop_20 >= drop_44 && drop_20 >= drop_48 {
            (drop_20, 20_000.0)
        } else if drop_44 >= drop_48 {
            (drop_44, 22_050.0)
        } else {
            (drop_48, 24_000.0)
        };
        let empty = ultra_mean < HIRES_EMPTY_MEAN_DB && ultra_hold_p95 < HIRES_EMPTY_HOLD_P95_DB;
        let flat_splatter = ultra_sd <= HIRES_FLAT_MAX_SPREAD_DB
            && ultra_tilt.abs() <= HIRES_FLAT_MAX_TILT_DB
            && (ultra_hold_p95 - ultra_mean) <= HIRES_FLAT_MAX_PEAK_OVER_MEAN_DB;
        Some(HiresUltrasonic {
            empty,
            flat_splatter,
            ultra_hold_p95,
            nyquist_drop_db,
            nyquist_edge_hz,
        })
    }

    pub(super) fn content_edge(&self) -> Option<f32> {
        let top = self.range(0.0, self.top_hz);
        let top_index = *top.end();
        (0..=top_index)
            .rev()
            .find(|&g| self.hold[g] >= CONTENT_MIN_DB)
            .map(|g| g as f32 * GRID_HZ)
    }

    /// Highest frequency above a wall at `cutoff` where the peak-hold rises
    /// clearly over the floor's own level. A stationary floor, such as the
    /// noise-shaped dither a 16-bit conversion adds (often -80 dB per bin
    /// near 20 kHz), has a peak-hold barely above its mean; passages of
    /// real treble stand [`SPORADIC_OVER_FLOOR_DB`] or more above it.
    pub(super) fn sporadic_edge(&self, cutoff: f32) -> Option<f32> {
        let floor = self.mean(cutoff + 500.0, self.top_hz)?;
        let threshold = CONTENT_MIN_DB.max(floor + SPORADIC_OVER_FLOOR_DB);
        let range = self.range(cutoff + 500.0, self.top_hz);
        range
            .rev()
            .find(|&g| self.hold[g] >= threshold)
            .map(|g| g as f32 * GRID_HZ)
    }

    pub(super) fn has_content_above(&self, hz: f32) -> bool {
        Self::max(self.hold.get(self.range(hz, self.top_hz))).is_some_and(|v| v >= CONTENT_MIN_DB)
    }
}

fn median(values: &mut [f32]) -> f32 {
    if values.is_empty() {
        return FLOOR_DB;
    }
    let mid = values.len() / 2;
    *values.select_nth_unstable_by(mid, f32::total_cmp).1
}

pub(super) fn std_dev(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let n = values.len() as f32;
    let mean = values.iter().sum::<f32>() / n;
    (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt()
}
