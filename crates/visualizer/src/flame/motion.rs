//! Moves the 3D Flame Fractal scene: each musical element shapes a distinct
//! part of the IFS attractor, its filaments, and its light.
//!
//! | Music         | Flame Fractal                                                      |
//! | ------------- | ------------------------------------------------------------------ |
//! | Kick          | Localized radial shockwave & primary-arm scale pulse that decays   |
//! | Bass / Sub    | Sustained core swelling, pitch-mapped bending, and warm breathing  |
//! | Snare / Clap  | Crisp, localized accent-branch crystalline flash and quick fold    |
//! | Hats / Highs  | Delicate outer-tendril specular sparkle and fine filament shimmer  |
//! | Mids          | Harmonic modulation of secondary IFS rotations and internal twist  |
//! | Downbeat      | Subtle central-axis luminous cadence accent                        |
//! | Build         | Draws the attractor tighter, denser, and higher-tension            |
//! | Drop          | Releases and blooms the attractor into expansive, open filigree    |
//! | Breakdown     | Calms and thins the filaments into delicate slow-drifting strands  |
//!
//! Nothing shakes: the camera only ever glides, and every phase is integrated
//! monotonically so level changes never jump or run backwards.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use super::LOOKS;
use crate::change::Change;
use crate::events::MusicEvents;
use crate::gpu::{Vec3, Vec4};
use crate::hits::{Hits, Random, SPENT};
use crate::levels::{Levels, ease, smoothstep};

/// Number of 3D IFS transforms active in every look.
pub const XFORMS: usize = 6;
/// Concurrent kick shockwaves.
pub const WAVES: usize = 6;
/// Concurrent snare/clap crystalline sparks.
pub const SPARKS: usize = 3;
/// Concurrent hi-hat outer-tendril glints.
pub const GLINTS: usize = 4;

/// How fast kick shockwaves cross the attractor (radius ~1.5).
const WAVE_SPEED: f32 = 3.2;
/// Kicks closer than this share a wave so pulses stay distinct.
const WAVE_GAP: f32 = 0.15;
/// Base camera distance from the origin.
const BASE_DISTANCE: f32 = 4.6;

/// One 3D IFS transform packed for GPU uniform upload.
#[derive(Debug, Clone, Copy, Default)]
pub struct Xform {
    /// Affine row 0 (a00, a01, a02) and translation x.
    pub m0: Vec4,
    /// Affine row 1 (a10, a11, a12) and translation y.
    pub m1: Vec4,
    /// Affine row 2 (a20, a21, a22) and translation z.
    pub m2: Vec4,
    /// Variation weights: linear, spherical, swirl3d, sinusoidal.
    pub v0: Vec4,
    /// Variation weights: julia3d, bubble, spiral3d, fold3d.
    pub v1: Vec4,
    /// Cumulative probability, color coordinate (0..1), julia power, branch role (0..3).
    pub meta: Vec4,
}

/// Cohesive 3-stop palette plus one contrasting accent, in linear HDR RGB.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub deep: Vec3,
    pub mid: Vec3,
    pub bright: Vec3,
    pub accent: Vec3,
}

/// Blueprint for one of the 5 structurally distinct 3D flame looks.
#[derive(Debug, Clone, Copy)]
struct LookSpec {
    /// Rotational symmetry fold count (e.g. 2, 5, 3, 4, 2).
    folds: f32,
    /// Bilateral X-mirror weight (0 or 1).
    mirror_x: f32,
    /// Vertical Y-mirror weight (0..1).
    mirror_y: f32,
    /// Helical vertical twist per symmetry sector.
    twist_y: f32,
    /// Base camera elevation angle in radians.
    elevation: f32,
    /// Base camera distance multiplier.
    distance: f32,
    /// Base global attractor scale.
    scale: f32,
    palette: Palette,
    /// Relative selection weights for the 6 transforms.
    weights: [f32; XFORMS],
    /// Color coordinates (0..1) for the 6 transforms.
    colors: [f32; XFORMS],
    /// Julia3D power sign/value for each transform.
    julia: [f32; XFORMS],
    /// Role: 0 = core, 1 = primary arm (kicks), 2 = secondary filigree (mids), 3 = accent (snares).
    roles: [f32; XFORMS],
    /// Base Euler rotations (rx, ry, rz) for each transform.
    rotations: [Vec3; XFORMS],
    /// Base per-axis scales (sx, sy, sz) for each transform.
    scales: [Vec3; XFORMS],
    /// Base translations (tx, ty, tz) for each transform.
    translations: [Vec3; XFORMS],
    /// Variation weights [linear, spherical, swirl, sinusoidal].
    v0: [Vec4; XFORMS],
    /// Variation weights [julia3d, bubble, spiral, fold].
    v1: [Vec4; XFORMS],
}

const SPECS: [LookSpec; LOOKS] = [
    // Look 0: Phoenix — wide bilateral sweeping wings of thin luminous filaments.
    LookSpec {
        folds: 2.0,
        mirror_x: 1.0,
        mirror_y: 0.0,
        twist_y: 0.0,
        elevation: 0.16,
        distance: 1.04,
        scale: 1.18,
        palette: Palette {
            deep: [0.32, 0.04, 0.008],
            mid: [0.95, 0.28, 0.03],
            bright: [1.0, 0.74, 0.22],
            accent: [0.28, 0.78, 1.0],
        },
        weights: [0.42, 0.26, 0.14, 0.08, 0.06, 0.04],
        colors: [0.18, 0.45, 0.68, 0.84, 0.56, 0.96],
        julia: [2.0, 2.0, -2.0, 2.0, 2.0, -2.0],
        roles: [0.0, 1.0, 1.0, 2.0, 2.0, 3.0],
        rotations: [
            [0.18, 0.12, 0.42],
            [-0.22, 0.25, -0.35],
            [0.35, -0.40, 0.55],
            [-0.45, 0.65, -0.25],
            [0.52, -0.28, 0.72],
            [-0.30, 0.85, 0.48],
        ],
        scales: [
            [0.84, 0.22, 0.58],
            [0.78, 0.34, 0.48],
            [0.64, 0.52, 0.22],
            [0.54, 0.26, 0.62],
            [0.48, 0.58, 0.20],
            [0.44, 0.28, 0.44],
        ],
        translations: [
            [0.82, 0.28, 0.08],
            [0.46, -0.34, 0.22],
            [0.95, 0.58, -0.18],
            [0.24, 0.48, -0.34],
            [-0.32, -0.24, 0.38],
            [0.88, 0.38, 0.26],
        ],
        v0: [
            [0.68, 0.32, 0.00, 0.00],
            [0.15, 0.65, 0.20, 0.00],
            [0.00, 0.25, 0.75, 0.00],
            [0.20, 0.00, 0.35, 0.45],
            [0.00, 0.45, 0.00, 0.20],
            [0.00, 0.20, 0.00, 0.00],
        ],
        v1: [
            [0.00, 0.00, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.00],
            [0.35, 0.00, 0.00, 0.00],
            [0.80, 0.00, 0.00, 0.00],
        ],
    },
    // Look 1: Lotus — crisp 5-fold open crystalline star-flower with hollow dark eye.
    LookSpec {
        folds: 5.0,
        mirror_x: 0.0,
        mirror_y: 0.0,
        twist_y: 0.0,
        elevation: 0.78,
        distance: 1.06,
        scale: 1.15,
        palette: Palette {
            deep: [0.02, 0.06, 0.36],
            mid: [0.05, 0.44, 0.82],
            bright: [0.36, 0.90, 0.98],
            accent: [1.0, 0.38, 0.28],
        },
        weights: [0.46, 0.26, 0.12, 0.07, 0.05, 0.04],
        colors: [0.14, 0.42, 0.68, 0.84, 0.52, 0.96],
        julia: [2.0, -2.0, 2.0, 2.0, -2.0, 2.0],
        roles: [0.0, 1.0, 1.0, 2.0, 2.0, 3.0],
        rotations: [
            [0.14, 0.52, 0.10],
            [0.32, 0.18, 0.24],
            [-0.24, 0.72, -0.18],
            [0.42, -0.35, 0.28],
            [-0.18, -0.68, 0.36],
            [0.26, 0.88, -0.32],
        ],
        scales: [
            [0.82, 0.14, 0.82],
            [0.72, 0.24, 0.54],
            [0.64, 0.18, 0.68],
            [0.52, 0.32, 0.52],
            [0.46, 0.22, 0.58],
            [0.42, 0.36, 0.42],
        ],
        translations: [
            [0.68, 0.08, 0.0],
            [0.86, 0.26, 0.18],
            [0.44, -0.22, 0.52],
            [0.32, 0.36, -0.44],
            [-0.48, 0.18, 0.34],
            [0.72, 0.42, 0.14],
        ],
        v0: [
            [0.00, 0.00, 0.00, 0.00],
            [0.75, 0.25, 0.00, 0.00],
            [0.00, 0.55, 0.00, 0.00],
            [0.25, 0.00, 0.45, 0.00],
            [0.00, 0.00, 0.00, 0.35],
            [0.00, 0.00, 0.00, 0.00],
        ],
        v1: [
            [0.88, 0.12, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.00],
            [0.00, 0.45, 0.00, 0.00],
            [0.00, 0.00, 0.30, 0.00],
            [0.65, 0.00, 0.00, 0.00],
            [0.85, 0.00, 0.15, 0.00],
        ],
    },
    // Look 2: Helix — tall 3D braided vortex ribbons spiraling around a hollow vertical eye.
    LookSpec {
        folds: 2.0,
        mirror_x: 0.0,
        mirror_y: 0.0,
        twist_y: 1.55,
        elevation: 0.18,
        distance: 1.24,
        scale: 1.06,
        palette: Palette {
            deep: [0.01, 0.18, 0.12],
            mid: [0.04, 0.68, 0.42],
            bright: [0.46, 0.98, 0.72],
            accent: [1.0, 0.62, 0.12],
        },
        weights: [0.44, 0.26, 0.14, 0.07, 0.05, 0.04],
        colors: [0.16, 0.44, 0.70, 0.85, 0.52, 0.96],
        julia: [2.0, 2.0, -2.0, 2.0, -2.0, 2.0],
        roles: [0.0, 1.0, 1.0, 2.0, 2.0, 3.0],
        rotations: [
            [0.24, 0.62, 0.14],
            [-0.18, 0.84, -0.22],
            [0.36, -0.52, 0.28],
            [-0.42, 0.32, 0.45],
            [0.28, -0.78, -0.34],
            [0.62, 0.38, -0.48],
        ],
        scales: [
            [0.44, 0.86, 0.16],
            [0.52, 0.80, 0.22],
            [0.38, 0.74, 0.46],
            [0.48, 0.64, 0.18],
            [0.36, 0.70, 0.24],
            [0.34, 0.58, 0.34],
        ],
        translations: [
            [0.78, 0.36, 0.0],
            [0.54, -0.48, 0.28],
            [-0.46, 0.52, 0.36],
            [0.38, -0.32, -0.44],
            [-0.58, -0.24, -0.18],
            [0.68, 0.44, -0.26],
        ],
        v0: [
            [0.72, 0.00, 0.28, 0.00],
            [0.20, 0.00, 0.00, 0.00],
            [0.00, 0.45, 0.55, 0.00],
            [0.15, 0.00, 0.50, 0.35],
            [0.00, 0.35, 0.00, 0.00],
            [0.00, 0.00, 0.30, 0.00],
        ],
        v1: [
            [0.00, 0.00, 0.00, 0.00],
            [0.00, 0.00, 0.80, 0.00],
            [0.00, 0.00, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.00],
            [0.65, 0.00, 0.00, 0.00],
            [0.70, 0.00, 0.00, 0.00],
        ],
    },
    // Look 3: Crown — 4-fold architectural crystal lattice with sharp faceted negative space.
    LookSpec {
        folds: 4.0,
        mirror_x: 1.0,
        mirror_y: 0.85,
        twist_y: 0.0,
        elevation: 0.20,
        distance: 1.22,
        scale: 1.04,
        palette: Palette {
            deep: [0.14, 0.03, 0.32],
            mid: [0.46, 0.14, 0.84],
            bright: [0.80, 0.62, 1.0],
            accent: [1.0, 0.80, 0.36],
        },
        weights: [0.42, 0.26, 0.14, 0.08, 0.06, 0.04],
        colors: [0.14, 0.40, 0.64, 0.82, 0.52, 0.96],
        julia: [2.0, -2.0, 2.0, -2.0, 2.0, -2.0],
        roles: [0.0, 1.0, 1.0, 2.0, 2.0, 3.0],
        rotations: [
            [0.35, 0.785, 0.35],
            [-0.42, 0.35, 0.785],
            [0.785, -0.35, -0.28],
            [0.24, 1.08, -0.52],
            [-0.58, -0.785, 0.24],
            [0.44, 0.48, 0.88],
        ],
        scales: [
            [0.54, 0.54, 0.54],
            [0.62, 0.22, 0.62],
            [0.24, 0.66, 0.58],
            [0.48, 0.52, 0.22],
            [0.52, 0.26, 0.52],
            [0.42, 0.44, 0.42],
        ],
        translations: [
            [0.64, 0.64, 0.24],
            [0.78, -0.32, 0.18],
            [-0.24, 0.72, 0.42],
            [0.48, 0.28, -0.54],
            [-0.52, -0.36, -0.22],
            [0.72, 0.58, 0.34],
        ],
        v0: [
            [0.62, 0.00, 0.00, 0.00],
            [0.00, 0.30, 0.00, 0.00],
            [0.45, 0.00, 0.00, 0.00],
            [0.00, 0.35, 0.00, 0.00],
            [0.30, 0.00, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.00],
        ],
        v1: [
            [0.00, 0.00, 0.00, 0.38],
            [0.70, 0.00, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.55],
            [0.65, 0.00, 0.00, 0.00],
            [0.45, 0.00, 0.00, 0.25],
            [0.70, 0.00, 0.00, 0.30],
        ],
    },
    // Look 4: Nebula — sweeping asymmetric "Grand Julian" silk ribbons curving around a dark void.
    LookSpec {
        folds: 2.0,
        mirror_x: 0.0,
        mirror_y: 0.0,
        twist_y: 0.22,
        elevation: 0.26,
        distance: 1.16,
        scale: 1.10,
        palette: Palette {
            deep: [0.30, 0.02, 0.10],
            mid: [0.86, 0.14, 0.30],
            bright: [1.0, 0.56, 0.40],
            accent: [0.28, 0.52, 1.0],
        },
        weights: [0.48, 0.26, 0.12, 0.06, 0.05, 0.03],
        colors: [0.14, 0.42, 0.68, 0.85, 0.54, 0.96],
        julia: [-2.0, 2.0, -2.0, 2.0, 2.0, -2.0],
        roles: [0.0, 1.0, 1.0, 2.0, 2.0, 3.0],
        rotations: [
            [0.14, 0.28, 0.48],
            [-0.22, 0.62, -0.34],
            [0.48, -0.32, 0.22],
            [-0.38, -0.56, 0.48],
            [0.32, 0.78, -0.44],
            [-0.52, 0.22, 0.66],
        ],
        scales: [
            [0.86, 0.16, 0.78],
            [0.84, 0.22, 0.62],
            [0.68, 0.44, 0.18],
            [0.58, 0.24, 0.66],
            [0.52, 0.54, 0.20],
            [0.44, 0.28, 0.48],
        ],
        translations: [
            [0.72, 0.12, -0.18],
            [0.64, 0.34, 0.28],
            [-0.68, -0.26, 0.34],
            [0.24, 0.58, -0.38],
            [-0.44, -0.42, -0.28],
            [0.78, -0.32, 0.38],
        ],
        v0: [
            [0.00, 0.00, 0.00, 0.00],
            [0.78, 0.00, 0.00, 0.22],
            [0.00, 0.55, 0.00, 0.45],
            [0.25, 0.00, 0.35, 0.40],
            [0.00, 0.40, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.20],
        ],
        v1: [
            [1.00, 0.00, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.00],
            [0.00, 0.00, 0.00, 0.00],
            [0.60, 0.00, 0.00, 0.00],
            [0.80, 0.00, 0.00, 0.00],
        ],
    },
];

/// Everything the Flame shaders need to know about this moment.
#[derive(Debug, Clone)]
pub struct Motion {
    pub time: f32,
    pub looks: [f32; LOOKS],
    pub change: Change<LOOKS>,
    /// Interpolated camera position in world space.
    pub eye: Vec3,
    /// Camera yaw, elevation, distance.
    yaw: f32,
    elevation: f32,
    distance: f32,
    tilt_offset: f32,
    tilt_target: f32,
    /// Monotonically integrated phases (never `time * level`).
    pub twist_phase: f32,
    pub breathe_phase: f32,
    pub shimmer_phase: f32,
    pub orbit_phase: f32,
    /// Variation index that advances on drops and every 16 bars.
    pub variation: f32,
    variation_smooth: f32,
    bars: usize,
    /// Current global scale of the attractor.
    pub scale: f32,
    /// Rotational shutter velocity for motion blur.
    pub shutter_spin: f32,
    /// Depth-of-field aperture strength.
    pub aperture: f32,
    /// Musical levels & envelopes.
    pub playing: bool,
    pub bass: f32,
    pub bass_pitch: f32,
    pub mids: f32,
    pub highs: f32,
    pub loudness: f32,
    pub drive: f32,
    pub tension: f32,
    /// 1 when a build has pulled outer light into the dense core.
    pub drain: f32,
    pub drop_age: f32,
    pub drop_strength: f32,
    /// Smoothly expanding bloom envelope after a drop.
    pub drop_bloom: f32,
    /// Downbeat pulse (1 on bar start, decaying).
    pub beat: f32,
    /// Symmetry parameters: [from_folds, to_folds, morph, mirror_x].
    pub sym_a: Vec4,
    /// Symmetry parameters: [mirror_y, twist_y, melt_glow, activity].
    pub sym_b: Vec4,
    /// Active interpolated palette.
    pub palette: Palette,
    /// The 6 interpolated + music-modulated 3D IFS transforms.
    pub xforms: [Xform; XFORMS],
    /// Per kick wave: [radius, push_strength, light_strength, seed].
    pub waves: [Vec4; WAVES],
    /// Per kick wave: [origin.x, origin.y, origin.z, branch_mask].
    pub wave_origins: [Vec4; WAVES],
    /// Per snare/clap spark: [branch_idx, heat, fold_pulse, seed].
    pub sparks: [Vec4; SPARKS],
    /// Per hat glint: [seed, brightness, outer_threshold, 0.0].
    pub glints: [Vec4; GLINTS],
    kicks: Hits<WAVES>,
    snares: Hits<SPARKS>,
    hats: Hits<GLINTS>,
    since_wave: f32,
    random: Random,
}

impl Default for Motion {
    fn default() -> Self {
        let mut motion = Self {
            time: 0.0,
            looks: [1.0, 0.0, 0.0, 0.0, 0.0],
            change: Change::default(),
            eye: [0.0, 0.0, BASE_DISTANCE],
            yaw: 0.35,
            elevation: SPECS[0].elevation,
            distance: BASE_DISTANCE * SPECS[0].distance,
            tilt_offset: 0.0,
            tilt_target: 0.0,
            twist_phase: 0.0,
            breathe_phase: 0.0,
            shimmer_phase: 0.0,
            orbit_phase: 0.35,
            variation: 0.0,
            variation_smooth: 0.0,
            bars: 0,
            scale: SPECS[0].scale,
            shutter_spin: 0.12,
            aperture: 0.015,
            playing: false,
            bass: 0.0,
            bass_pitch: 0.4,
            mids: 0.0,
            highs: 0.0,
            loudness: 0.0,
            drive: 0.0,
            tension: 0.0,
            drain: 0.0,
            drop_age: SPENT,
            drop_strength: 0.0,
            drop_bloom: 0.0,
            beat: 0.0,
            sym_a: [2.0, 2.0, 0.0, 1.0],
            sym_b: [0.0, 0.0, 0.0, 0.0],
            palette: SPECS[0].palette,
            xforms: [Xform::default(); XFORMS],
            waves: [[0.0; 4]; WAVES],
            wave_origins: [[0.0; 4]; WAVES],
            sparks: [[0.0; 4]; SPARKS],
            glints: [[0.0; 4]; GLINTS],
            kicks: Hits::new(),
            snares: Hits::new(),
            hats: Hits::new(),
            since_wave: SPENT,
            random: Random::default(),
        };
        motion.build_scene();
        motion
    }
}

impl Motion {
    pub fn set_look(&mut self, look: usize, jump: bool) {
        if jump {
            self.change.jump(look);
        } else {
            let [x, y, z, _] = self.random.anywhere();
            self.change.start(look, [x, y, z]);
        }
        self.looks = self.change.weights();
        self.build_scene();
    }

    pub fn update(&mut self, dt: f32, playing: bool, events: &MusicEvents, levels: &Levels) {
        self.time += dt;
        self.playing = playing;
        self.change.update(dt);
        self.looks = self.change.weights();
        self.listen(dt, playing, events, levels);
        self.react(dt, playing, events);
        self.glide(dt, events);
        self.build_scene();
    }

    fn listen(&mut self, dt: f32, playing: bool, events: &MusicEvents, levels: &Levels) {
        self.kicks.age(dt);
        self.snares.age(dt);
        self.hats.age(dt);
        self.since_wave += dt;

        if playing && events.kick.hit && self.since_wave >= WAVE_GAP {
            let seed = self.random.next() * 100.0;
            let slot = self.kicks.add(events.kick.strength, seed);
            let dir = self.random.anywhere();
            self.wave_origins[slot] = [dir[0] * 0.22, dir[1] * 0.18, dir[2] * 0.22, seed];
            self.since_wave = 0.0;
        }
        if playing && events.snare.hit {
            let seed = self.random.next() * 100.0;
            self.snares.add(events.snare.strength, seed);
        }
        if playing && events.hat.hit {
            let seed = self.random.next() * 100.0;
            self.hats.add(events.hat.strength, seed);
        }

        let target_drive = if playing { events.drive } else { 0.0 };
        let target_tension = if playing { events.tension } else { 0.0 };
        let target_loudness = if playing { levels.loudness } else { 0.0 };
        let target_mids = if playing { levels.mids } else { 0.0 };
        let target_highs = if playing { levels.highs } else { 0.0 };
        let target_bass = if playing {
            levels.bass * (0.28 + events.drive * 0.72)
        } else {
            0.0
        };

        self.drive = ease(self.drive, target_drive, 0.35, dt);
        self.tension = ease(self.tension, target_tension, 0.18, dt);
        self.loudness = ease(self.loudness, target_loudness, 0.20, dt);
        self.mids = ease(self.mids, target_mids, 0.07, dt);
        self.highs = ease(self.highs, target_highs, 0.06, dt);

        // Bass rises quickly on note onset and holds smoothly as long as the note lasts.
        let bass_tc = if target_bass > self.bass { 0.035 } else { 0.18 };
        self.bass = ease(self.bass, target_bass, bass_tc, dt);
        self.bass_pitch = ease(self.bass_pitch, events.bass_pitch, 0.10, dt);

        self.drop_age = events.drop_age.min(SPENT);
        self.drop_strength = if playing {
            events.drop_strength
        } else {
            ease(self.drop_strength, 0.0, 0.25, dt)
        };

        if playing && events.downbeat {
            self.bars += 1;
            self.beat = 0.45 + events.drive * 0.55;
        }
        self.beat *= (-dt / 0.26).exp();

        if playing && (events.dropped || (events.downbeat && self.bars.is_multiple_of(16))) {
            self.variation = (self.variation + 1.0) % 12.0;
        }
        self.variation_smooth = ease(self.variation_smooth, self.variation, 1.4, dt);
    }

    fn react(&mut self, dt: f32, playing: bool, events: &MusicEvents) {
        // Kick radial shockwaves: expand outward and fade before reaching the outer edge.
        for (wave, kick) in self.waves.iter_mut().zip(&self.kicks.slots) {
            let fade = 1.0 - smoothstep(0.45, 0.85, kick.age);
            let push = kick.strength * (-kick.age * 7.0).exp() * fade;
            let light = kick.strength * (-kick.age * 5.2).exp() * fade;
            *wave = [0.08 + kick.age * WAVE_SPEED, push, light, kick.seed];
        }

        // Snare/clap crystalline accent sparks: fast attack, crisp decay.
        for (spark, snare) in self.sparks.iter_mut().zip(&self.snares.slots) {
            let heat = snare.strength * (-snare.age / 0.14).exp();
            let fold =
                snare.strength * smoothstep(0.0, 0.015, snare.age) * (-snare.age / 0.09).exp();
            let branch = 3.0 + snare.seed.floor().rem_euclid(3.0); // targets branches 3, 4, or 5
            *spark = [
                branch,
                if heat > 0.005 { heat } else { 0.0 },
                if fold > 0.005 { fold } else { 0.0 },
                snare.seed,
            ];
        }

        // Hi-hat glints: very crisp outer-tendril specular sparkles.
        for (glint, hat) in self.glints.iter_mut().zip(&self.hats.slots) {
            let level = hat.strength * (-hat.age * 9.5).exp();
            *glint = [
                (hat.seed * 41.0).floor(),
                if level > 0.01 { level } else { 0.0 },
                0.62,
                0.0,
            ];
        }

        // Build drain: pulls outer glow inward into a tight, hot core.
        let drained = smoothstep(0.18, 0.95, self.tension);
        let drain_tc = if drained > self.drain { 0.35 } else { 0.07 };
        self.drain = ease(self.drain, drained, drain_tc, dt);

        // Drop bloom: expansive luminous release that settles gracefully.
        let bloom_target = if playing {
            self.drop_strength
                * (-self.drop_age / 1.65).exp()
                * smoothstep(0.0, 0.04, self.drop_age)
        } else {
            0.0
        };
        let bloom_tc = if bloom_target > self.drop_bloom {
            0.06
        } else {
            0.30
        };
        self.drop_bloom = ease(self.drop_bloom, bloom_target, bloom_tc, dt);

        // Monotonic phase integration (never `time * level`).
        let calm = if playing { 1.0 } else { 0.25 };
        let orbit_rate = (0.065
            + self.drive * 0.045
            + self.tension * self.tension * 0.14
            + self.drop_bloom * 0.05)
            * calm;
        self.orbit_phase += dt * orbit_rate;
        self.yaw = self.orbit_phase;

        let twist_rate = (0.14
            + self.mids * 0.55
            + self.bass * 0.22
            + self.tension * self.tension * 0.85
            + self.drop_bloom * 0.25)
            * calm;
        self.twist_phase += dt * twist_rate;

        let breathe_rate = (0.28 + self.bass * 0.65 + self.drive * 0.20) * calm;
        self.breathe_phase += dt * breathe_rate;

        let shimmer_rate = (0.6 + self.highs * 2.2) * calm;
        self.shimmer_phase += dt * shimmer_rate;

        // Subtle shutter spin for motion blur (scales gently with rotation speed).
        self.shutter_spin = ease(
            self.shutter_spin,
            0.08 + orbit_rate * 0.9 + self.tension * 0.12 + self.drop_bloom * 0.10,
            0.25,
            dt,
        );

        // Global attractor scale: contracts during build, blooms on drop, swells gently with bass.
        let from_spec = &SPECS[self.change.origin()];
        let to_spec = &SPECS[self.change.target()];
        let morph = smoothstep(0.0, 1.0, self.change.progress());
        let base_scale = lerp(from_spec.scale, to_spec.scale, morph);
        let breakdown_thin = 1.0 - (1.0 - self.drive) * 0.08 * f32::from(u8::from(playing));
        let target_scale = base_scale
            * breakdown_thin
            * (1.0 + self.bass * 0.14 - self.drain * 0.24 + self.drop_bloom * 0.26);
        let scale_tc = if self.drop_age < 0.4 { 0.08 } else { 0.28 };
        self.scale = ease(self.scale, target_scale, scale_tc, dt);

        // Subtle DoF aperture: razor-sharp focal plane with soft foreground/background bokeh.
        let target_aperture = 0.0095 - self.drive * 0.0012 + self.drop_bloom * 0.0022;
        self.aperture = ease(self.aperture, target_aperture, 0.4, dt);

        if playing && events.dropped {
            self.tilt_target = self.random.between(-0.14, 0.16);
        }
    }

    fn glide(&mut self, dt: f32, _events: &MusicEvents) {
        let from_spec = &SPECS[self.change.origin()];
        let to_spec = &SPECS[self.change.target()];
        let morph = smoothstep(0.0, 1.0, self.change.progress());

        self.tilt_offset = ease(self.tilt_offset, self.tilt_target, 2.5, dt);
        let target_elev = lerp(from_spec.elevation, to_spec.elevation, morph)
            + self.tilt_offset
            + (self.breathe_phase * 0.27).sin() * 0.08;
        self.elevation = ease(self.elevation, target_elev, 0.9, dt);

        // Camera glides gently closer during build tension and opens back on drop.
        let base_dist = BASE_DISTANCE * lerp(from_spec.distance, to_spec.distance, morph);
        let target_dist = base_dist * (1.0 - self.tension * 0.14 + self.drop_bloom * 0.12);
        self.distance = ease(self.distance, target_dist, 0.65, dt);

        let (sin_e, cos_e) = self.elevation.sin_cos();
        let (sin_y, cos_y) = self.yaw.sin_cos();
        self.eye = [
            sin_y * cos_e * self.distance,
            sin_e * self.distance,
            cos_y * cos_e * self.distance,
        ];
    }

    /// Interpolates the two active looks directly in IFS transform space and
    /// applies each musical element to its dedicated branch role.
    fn build_scene(&mut self) {
        let from = &SPECS[self.change.origin()];
        let to = &SPECS[self.change.target()];
        let morph = smoothstep(0.0, 1.0, self.change.progress());
        let melt = 4.0 * morph * (1.0 - morph);

        self.sym_a = [
            from.folds,
            to.folds,
            morph,
            lerp(from.mirror_x, to.mirror_x, morph),
        ];
        let activity = (self.loudness * 0.55 + self.drive * 0.45).clamp(0.0, 1.0);
        self.sym_b = [
            lerp(from.mirror_y, to.mirror_y, morph),
            lerp(from.twist_y, to.twist_y, morph) + self.tension * 0.22,
            melt,
            activity,
        ];

        // Palette interpolation + subtle variation accent shift on return.
        let var_angle = self.variation_smooth * 0.42;
        let tint_shift = (var_angle.sin()) * 0.08;
        self.palette = Palette {
            deep: lerp3(from.palette.deep, to.palette.deep, morph),
            mid: lerp3(from.palette.mid, to.palette.mid, morph),
            bright: lerp3(from.palette.bright, to.palette.bright, morph),
            accent: shift_warmth(
                lerp3(from.palette.accent, to.palette.accent, morph),
                tint_shift,
            ),
        };

        // Kick primary-arm impulse (sum of active kick pushes, clamped).
        let kick_arm_push: f32 = self.waves.iter().map(|w| w[1]).sum::<f32>().min(1.2);
        // Snare accent-branch fold impulse.
        let snare_fold: f32 = self.sparks.iter().map(|s| s[2]).sum::<f32>().min(1.0);

        // Compute normalized cumulative probabilities for the 6 transforms.
        let mut weights = [0.0_f32; XFORMS];
        let mut total_w = 0.0_f32;
        for i in 0..XFORMS {
            let mut w = lerp(from.weights[i], to.weights[i], morph);
            // Boost accent branch slightly during snares so sparks have rich density.
            if i == 5 {
                w += snare_fold * 0.05;
            }
            weights[i] = w.max(0.02);
            total_w += weights[i];
        }

        let mut cdf = 0.0_f32;
        for i in 0..XFORMS {
            cdf += weights[i] / total_w;
            let fi = i as f32;
            let role = if morph < 0.5 {
                from.roles[i]
            } else {
                to.roles[i]
            };

            // Interpolate Euler rotations, scales, and translations directly.
            let mut rot = lerp3(from.rotations[i], to.rotations[i], morph);
            let mut scl = lerp3(from.scales[i], to.scales[i], morph);
            let mut trn = lerp3(from.translations[i], to.translations[i], morph);
            let mut v0 = lerp4(from.v0[i], to.v0[i], morph);
            let mut v1 = lerp4(from.v1[i], to.v1[i], morph);

            // Subtle per-variation evolution so returning to a look feels fresh.
            let var_rot = (self.variation_smooth * (0.7 + fi * 0.31)).sin() * 0.24;
            let var_rot2 = (self.variation_smooth * (0.5 + fi * 0.23)).cos() * 0.18;
            rot[0] += var_rot;
            rot[1] += var_rot2;

            // Organic slow drift (monotonic phases).
            let phase = self.twist_phase + fi * 1.047;
            let breathe = self.breathe_phase + fi * 0.785;
            rot[0] += phase.sin() * (0.07 + self.mids * 0.14);
            rot[1] += (phase * 0.73).cos() * (0.09 + self.mids * 0.16);
            rot[2] += (breathe * 0.61).sin() * (0.06 + self.bass * 0.12);

            // Role-specific musical sculpting:
            // Role 0 (Core): sustained bass swelling and pitch-mapped vertical bending.
            if role < 0.5 {
                let bass_swell = 1.0 + self.bass * 0.16;
                scl[0] *= bass_swell;
                scl[2] *= bass_swell;
                scl[1] *= 1.0 + self.bass * (0.08 + (self.bass_pitch - 0.4) * 0.22);
                trn[1] += (self.bass_pitch - 0.45) * self.bass * 0.16;
                // Downbeat gentle vertical cadence breath.
                scl[1] *= 1.0 + self.beat * 0.06;
            }
            // Role 1 (Primary arms): localized kick pulse and drop expansion.
            else if role < 1.5 {
                let arm_expand = 1.0 + kick_arm_push * 0.11 + self.drop_bloom * 0.14;
                scl[0] *= arm_expand;
                scl[1] *= arm_expand;
                scl[2] *= arm_expand;
                // Build tightens arms inward toward core.
                let tighten = 1.0 - self.drain * 0.22;
                trn[0] *= tighten;
                trn[1] *= tighten;
                trn[2] *= tighten;
            }
            // Role 2 (Secondary filigree): mids melodically fold and swirl internal geometry.
            else if role < 2.5 {
                rot[1] += self.mids * 0.28 * (breathe * 0.5).sin();
                v0[2] = (v0[2] + self.mids * 0.22).max(0.0); // swirl
                v0[3] = (v0[3] + self.mids * 0.16).max(0.0); // sinusoidal
                // Highs add delicate outer filigree detail.
                v1[2] = (v1[2] + self.highs * 0.12).max(0.0); // spiral
            }
            // Role 3 (Accent crystal): snare crisp geometric fold & pop.
            else {
                rot[2] += snare_fold * 0.45;
                let pop = 1.0 + snare_fold * 0.18;
                scl[0] *= pop;
                scl[1] *= pop;
                scl[2] *= pop;
                v1[3] = (v1[3] + snare_fold * 0.25).max(0.0); // fold3d
            }

            // During build tension, coil slightly tighter. Keep thin anisotropic scales intact.
            let build_coil = 1.0 - self.drain * 0.10;
            scl = scl.map(|s| (s * build_coil).clamp(0.10, 0.92));

            // Normalize variation weights so the attractor remains balanced and bounded.
            let v_sum = (v0[0] + v0[1] + v0[2] + v0[3] + v1[0] + v1[1] + v1[2] + v1[3]).max(1e-4);
            v0 = v0.map(|v| v / v_sum);
            v1 = v1.map(|v| v / v_sum);

            let mat = euler_scale_matrix(rot, scl);
            let color_idx = lerp(from.colors[i], to.colors[i], morph);
            let julia = lerp(from.julia[i], to.julia[i], morph);

            self.xforms[i] = Xform {
                m0: [mat[0][0], mat[0][1], mat[0][2], trn[0]],
                m1: [mat[1][0], mat[1][1], mat[1][2], trn[1]],
                m2: [mat[2][0], mat[2][1], mat[2][2], trn[2]],
                v0,
                v1,
                meta: [
                    if i == XFORMS - 1 { 1.0 } else { cdf },
                    color_idx,
                    julia,
                    role,
                ],
            };
        }
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp3(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

fn lerp4(a: Vec4, b: Vec4, t: f32) -> Vec4 {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
        lerp(a[3], b[3], t),
    ]
}

fn shift_warmth(c: Vec3, amount: f32) -> Vec3 {
    [
        (c[0] + amount).clamp(0.02, 1.2),
        (c[1] + amount * 0.25).clamp(0.02, 1.2),
        (c[2] - amount).clamp(0.02, 1.2),
    ]
}

/// Builds a 3x3 rotation-then-scale matrix from Euler angles (rx, ry, rz) and scale.
fn euler_scale_matrix(rot: Vec3, scl: Vec3) -> [Vec3; 3] {
    let (sx, cx) = rot[0].sin_cos();
    let (sy, cy) = rot[1].sin_cos();
    let (sz, cz) = rot[2].sin_cos();
    // R = Rz * Ry * Rx
    let r00 = cz * cy;
    let r01 = cz * sy * sx - sz * cx;
    let r02 = cz * sy * cx + sz * sx;
    let r10 = sz * cy;
    let r11 = sz * sy * sx + cz * cx;
    let r12 = sz * sy * cx - cz * sx;
    let r20 = -sy;
    let r21 = cy * sx;
    let r22 = cy * cx;
    [
        [r00 * scl[0], r01 * scl[1], r02 * scl[2]],
        [r10 * scl[0], r11 * scl[1], r12 * scl[2]],
        [r20 * scl[0], r21 * scl[1], r22 * scl[2]],
    ]
}

pub fn normalize(v: Vec3) -> Vec3 {
    let length = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    v.map(|x| x / length)
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

// Keep unused angle constants referenced for potential future tuning without warnings.
const _: f32 = FRAC_PI_2 + PI + TAU;

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn run(
        motion: &mut Motion,
        seconds: f32,
        playing: bool,
        mut set: impl FnMut(&mut MusicEvents, &mut Levels, f32),
    ) {
        let mut time = 0.0;
        while time < seconds {
            let mut events = MusicEvents::default();
            let mut levels = Levels::default();
            set(&mut events, &mut levels, time);
            motion.update(DT, playing, &events, &levels);
            time += DT;
        }
    }

    #[test]
    fn kick_waves_travel_outward_and_fade_cleanly() {
        let mut motion = Motion::default();
        let mut last = motion.waves;
        for step in 0..240 {
            let mut events = MusicEvents::default();
            events.kick.hit = step % 15 == 0;
            events.kick.strength = 1.0;
            motion.update(DT, true, &events, &Levels::default());
            for (old, new) in last.iter().zip(&motion.waves) {
                let restarted = new[3].to_bits() != old[3].to_bits();
                assert!(restarted || new[0] >= old[0], "kick wave moved inward");
                assert!(!restarted || old[1] < 0.02, "kick wave cut short");
            }
            last = motion.waves;
        }
    }

    #[test]
    fn bass_swells_core_and_holds_while_note_lasts() {
        let mut motion = Motion::default();
        run(&mut motion, 1.0, true, |_, _, _| {});
        let rest_scale = motion.scale;
        let rest_bass = motion.bass;

        run(&mut motion, 1.0, true, |events, levels, _| {
            events.drive = 1.0;
            levels.bass = 0.9;
        });
        assert!(motion.bass > rest_bass + 0.6);
        assert!(motion.scale > rest_scale * 1.08);
    }

    #[test]
    fn snare_triggers_crisp_accent_spark_and_decays_fast() {
        let mut motion = Motion::default();
        let mut events = MusicEvents::default();
        events.snare.hit = true;
        events.snare.strength = 1.0;
        motion.update(DT, true, &events, &Levels::default());
        let peak_heat: f32 = motion.sparks.iter().map(|s| s[1]).sum();
        assert!(peak_heat > 0.7, "snare spark should fire immediately");

        run(&mut motion, 0.8, true, |_, _, _| {});
        let settled_heat: f32 = motion.sparks.iter().map(|s| s[1]).sum();
        assert!(settled_heat < 0.05, "snare spark should decay quickly");
    }

    #[test]
    fn hats_trigger_glints_that_decay_cleanly() {
        let mut motion = Motion::default();
        let mut events = MusicEvents::default();
        events.hat.hit = true;
        events.hat.strength = 1.0;
        motion.update(DT, true, &events, &Levels::default());
        let peak: f32 = motion.glints.iter().map(|g| g[1]).sum();
        assert!(peak > 0.7);

        run(&mut motion, 0.7, true, |_, _, _| {});
        let after: f32 = motion.glints.iter().map(|g| g[1]).sum();
        assert!(after < 0.02);
    }

    #[test]
    fn build_tightens_and_drop_blooms_without_camera_shake() {
        let mut motion = Motion::default();
        run(&mut motion, 1.5, true, |events, _, _| {
            events.drive = 0.5;
        });
        let rest_scale = motion.scale;

        run(&mut motion, 5.0, true, |events, _, t| {
            events.tension = (t / 5.0).clamp(0.0, 1.0);
        });
        assert!(
            motion.scale < rest_scale * 0.85,
            "build should tighten flame"
        );
        assert!(
            motion.drain > 0.7,
            "build should drain outer light into core"
        );

        let mut max_scale = motion.scale;
        let mut max_bloom = 0.0_f32;
        let mut last_eye = motion.eye;
        for step in 0..90 {
            let mut events = MusicEvents::default();
            events.dropped = step == 0;
            events.drop_age = step as f32 * DT;
            events.drop_strength = 1.0;
            events.drive = 1.0;
            motion.update(DT, true, &events, &Levels::default());
            max_scale = max_scale.max(motion.scale);
            max_bloom = max_bloom.max(motion.drop_bloom);

            let moved = last_eye
                .iter()
                .zip(&motion.eye)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>()
                .sqrt();
            assert!(moved < 0.04, "camera jumped by {moved}");
            last_eye = motion.eye;
        }
        assert!(max_bloom > 0.65, "drop should trigger luminous bloom");
        assert!(max_scale > rest_scale * 1.12, "drop should expand flame");
    }

    #[test]
    fn pause_settles_gracefully_and_phases_never_reverse() {
        let mut motion = Motion::default();
        run(&mut motion, 2.0, true, |events, levels, _| {
            events.drive = 1.0;
            events.tension = 0.8;
            levels.bass = 0.9;
            levels.mids = 0.8;
            levels.highs = 0.9;
            levels.loudness = 0.9;
        });

        let mut prev_orbit = motion.orbit_phase;
        let mut prev_twist = motion.twist_phase;
        let mut prev_breathe = motion.breathe_phase;
        for _ in 0..240 {
            motion.update(DT, false, &MusicEvents::default(), &Levels::default());
            assert!(motion.orbit_phase >= prev_orbit);
            assert!(motion.twist_phase >= prev_twist);
            assert!(motion.breathe_phase >= prev_breathe);
            prev_orbit = motion.orbit_phase;
            prev_twist = motion.twist_phase;
            prev_breathe = motion.breathe_phase;
        }
        assert!(motion.bass < 0.02);
        assert!(motion.tension < 0.02);
        assert!(motion.mids < 0.02);
        assert!(motion.highs < 0.02);
    }

    #[test]
    fn look_morph_interpolates_smoothly_and_returns_with_variation() {
        let mut motion = Motion::default();
        motion.set_look(0, true);
        let initial_xform = motion.xforms[1].m0;

        motion.set_look(1, false);
        run(&mut motion, 3.0, true, |_, _, _| {});
        assert!(motion.sym_a[2] > 0.1 && motion.sym_a[2] < 0.9);
        run(&mut motion, 4.0, true, |_, _, _| {});
        assert_eq!(motion.change.origin(), 1);
        assert_eq!(motion.change.target(), 1);

        // Trigger a drop so variation advances, then return to look 0.
        let mut events = MusicEvents::default();
        events.dropped = true;
        events.drop_age = 0.0;
        events.drop_strength = 1.0;
        motion.update(DT, true, &events, &Levels::default());
        assert!(motion.variation >= 1.0);

        motion.set_look(0, true);
        run(&mut motion, 3.0, true, |_, _, _| {});
        let diff: f32 = initial_xform
            .iter()
            .zip(&motion.xforms[1].m0)
            .map(|(a, b)| (a - b).abs())
            .sum();
        assert!(
            diff > 0.05,
            "returning to a look should bring a subtle variation"
        );
    }
}
