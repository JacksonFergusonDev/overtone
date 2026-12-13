//! Moves the Particles scene: each musical event stirs the fluid in its own way.
//!
//! | Music         | Particles                                                   |
//! | ------------- | ----------------------------------------------------------- |
//! | Kick          | A soft pulse spreads from the core and fades inside the cloud |
//! | Bass          | Whirlpools circle the core: wide for low notes, tight for high ones |
//! | Snare or clap | Hot jets break out of the cloud and roll up into plumes     |
//! | Hats          | Glints, and a shiver of fine turbulence                     |
//! | Downbeat      | Two smoke rings shoot out along the axis                    |
//! | Build         | The cloud is drawn in, spinning up into a tight, hot core   |
//! | Drop          | It all bursts outward, and the fluid keeps churning after   |
//!
//! Nothing shakes: the camera only ever glides.

use super::LOOKS;
use super::change::Change;
use crate::events::MusicEvents;
use crate::levels::{Levels, ease, smoothstep};

pub const WAVES: usize = 6;
pub const JETS: usize = 3;
pub const GLINTS: usize = 4;
/// Streams of every clap still in play, four each.
pub const STREAMS: usize = JETS * 4;

pub type Vec3 = [f32; 3];
pub type Vec4 = [f32; 4];

/// A hit this many seconds old has no effect left.
const SPENT: f32 = 10.0;
/// How fast kick waves cross the cloud, whose radius is about 1.
const WAVE_SPEED: f32 = 3.4;
/// Waves around the sphere, two bars each.
const RIPPLES: [f32; 6] = [7.0, 12.0, 8.5, 14.0, 6.5, 11.5];
/// Kicks closer than this share a wave, so waves never blur together.
const WAVE_GAP: f32 = 0.16;

#[derive(Debug, Clone, Copy)]
struct Hit {
    age: f32,
    strength: f32,
    seed: f32,
}

const NO_HIT: Hit = Hit {
    age: SPENT,
    strength: 0.0,
    seed: 0.0,
};

/// The latest few hits of one drum.
#[derive(Debug, Clone)]
struct Hits<const N: usize> {
    slots: [Hit; N],
    next: usize,
}

impl<const N: usize> Hits<N> {
    const fn new() -> Self {
        Self {
            slots: [NO_HIT; N],
            next: 0,
        }
    }

    fn age(&mut self, dt: f32) {
        for hit in &mut self.slots {
            hit.age = (hit.age + dt).min(SPENT);
        }
    }

    /// Returns the slot the hit went into.
    fn add(&mut self, strength: f32, seed: f32) -> usize {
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
struct Random(u32);

impl Random {
    /// The next number from 0 up to 1.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }

    fn anywhere(&mut self) -> Vec4 {
        let turn = self.next();
        self.direction(turn)
    }

    /// A direction somewhere in the quarter of a turn after `turn`.
    fn direction(&mut self, turn: f32) -> Vec4 {
        let y = self.between(-1.0, 1.0);
        let flat = (1.0 - y * y).sqrt();
        let (sin, cos) = ((turn + self.next() * 0.25) * std::f32::consts::TAU).sin_cos();
        [flat * cos, y, flat * sin, 0.0]
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.next()
    }
}

/// Everything the shaders need to know about this moment.
#[derive(Debug, Clone)]
pub struct Motion {
    pub time: f32,
    /// Weights of cloud, knot, galaxy, sphere, and hypercube, adding up to 1.
    pub looks: [f32; LOOKS],
    pub change: Change,
    /// The axis the cloud turns around.
    pub axis: Vec3,
    pub eye: Vec3,
    /// Two axes that turn with the spin, at right angles to `axis`.
    pub frame: [Vec3; 2],
    turn: f32,
    /// How firmly particles hold their place in a structured look.
    pub grip: f32,
    /// Which version of its shape a structured look takes.
    pub variation: f32,
    /// How many waves ring around the sphere.
    pub ripples: f32,
    /// How far the hypercube has turned through the fourth dimension.
    pub fourth: f32,
    bars: usize,
    /// How fast the cloud turns.
    pub spin: f32,
    /// Size of the cloud, 1 at rest.
    pub radius: f32,
    /// Fluid pushed out of the center (or pulled in, below 0), per second.
    pub source: f32,
    /// Push along the axis that makes the smoke rings.
    pub rings: f32,
    /// 1 right after a downbeat, fading.
    pub beat: f32,
    /// How far the colors have moved on; each bar moves them.
    pub dye: f32,
    pub bass: f32,
    pub bass_pitch: f32,
    /// Where the whirlpools are on their way around the core.
    pub stir: f32,
    /// Strength of fine turbulence.
    pub shiver: f32,
    pub drive: f32,
    pub tension: f32,
    /// 1 when a build has taken the light from all but the core.
    pub drain: f32,
    pub loudness: f32,
    pub mids: f32,
    pub drop_age: f32,
    pub drop: f32,
    /// Per kick: radius, push, light, seed.
    pub waves: [Vec4; WAVES],
    /// Per kick: where the wave starts, and which ways it bulges.
    pub origins: [Vec4; WAVES],
    pub leans: [Vec4; WAVES],
    pub folds: [Vec4; WAVES],
    /// Per clap: seed, age, push, heat.
    pub jets: [Vec4; JETS],
    /// Where each stream of each clap breaks out.
    pub streams: [Vec4; STREAMS],
    /// Per hat: seed, brightness.
    pub glints: [Vec4; GLINTS],
    kicks: Hits<WAVES>,
    snares: Hits<JETS>,
    hats: Hits<GLINTS>,
    since_wave: f32,
    dye_target: f32,
    yaw: f32,
    distance: f32,
    tilt: f32,
    tilt_target: f32,
    random: Random,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            time: 0.0,
            looks: [1.0, 0.0, 0.0, 0.0, 0.0],
            change: Change::default(),
            axis: [0.0, 1.0, 0.0],
            eye: [0.0, 0.0, DISTANCE],
            frame: [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            turn: 0.0,
            grip: 1.0,
            variation: 0.0,
            ripples: RIPPLES[0],
            fourth: 0.0,
            bars: 0,
            spin: 0.4,
            radius: 1.0,
            source: 0.0,
            rings: 0.0,
            beat: 0.0,
            dye: 0.0,
            bass: 0.0,
            bass_pitch: 0.4,
            stir: 0.0,
            shiver: 0.0,
            drive: 0.0,
            tension: 0.0,
            drain: 0.0,
            loudness: 0.0,
            mids: 0.0,
            drop_age: SPENT,
            drop: 0.0,
            waves: [[0.0; 4]; WAVES],
            origins: [[0.0; 4]; WAVES],
            leans: [[0.0; 4]; WAVES],
            folds: [[0.0; 4]; WAVES],
            jets: [[0.0; 4]; JETS],
            streams: [[0.0; 4]; STREAMS],
            glints: [[0.0; 4]; GLINTS],
            kicks: Hits::new(),
            snares: Hits::new(),
            hats: Hits::new(),
            since_wave: SPENT,
            dye_target: 0.0,
            yaw: 0.4,
            distance: DISTANCE,
            tilt: 0.3,
            tilt_target: 0.3,
            random: Random(0x9e37_79b9),
        }
    }
}

/// The camera's distance from the cloud at rest.
const DISTANCE: f32 = 4.5;

impl Motion {
    pub fn set_look(&mut self, look: usize, jump: bool) {
        if jump {
            self.change.jump(look);
        } else {
            let [x, y, z, _] = self.random.anywhere();
            self.change.start(look, [x, y, z]);
        }
        self.looks = self.change.weights();
    }

    pub fn update(&mut self, dt: f32, events: &MusicEvents, levels: &Levels) {
        self.time += dt;
        self.change.update(dt);
        self.looks = self.change.weights();
        self.listen(dt, events, levels);
        self.react(dt, events);
        self.glide(dt, events);
        self.shape(dt, events);
    }

    /// Follows the levels and stores new hits.
    fn listen(&mut self, dt: f32, events: &MusicEvents, levels: &Levels) {
        self.kicks.age(dt);
        self.snares.age(dt);
        self.hats.age(dt);
        self.since_wave += dt;
        if events.kick.hit && self.since_wave >= WAVE_GAP {
            let seed = self.random.next() * 100.0;
            let slot = self.kicks.add(events.kick.strength, seed);
            self.origins[slot] = self.random.anywhere().map(|x| x * 0.16);
            self.leans[slot] = self.random.anywhere();
            self.folds[slot] = self.random.anywhere();
            self.since_wave = 0.0;
        }
        if events.snare.hit {
            let seed = self.random.next() * 100.0;
            let slot = self.snares.add(events.snare.strength, seed);
            // A quarter turn apart, so the streams spread out.
            for (quarter, stream) in (0u8..).zip(self.streams[slot * 4..][..4].iter_mut()) {
                *stream = self.random.direction(f32::from(quarter) / 4.0 + seed);
            }
        }
        if events.hat.hit {
            let seed = self.random.next() * 100.0;
            self.hats.add(events.hat.strength, seed);
        }
        self.drive = events.drive;
        self.tension = events.tension;
        self.loudness = levels.loudness;
        self.mids = ease(self.mids, levels.mids, 0.08, dt);
        let bass = levels.bass * (0.25 + events.drive * 0.75);
        let seconds = if bass > self.bass { 0.03 } else { 0.16 };
        self.bass = ease(self.bass, bass, seconds, dt);
        self.bass_pitch = ease(self.bass_pitch, events.bass_pitch, 0.1, dt);
        self.drop_age = events.drop_age.min(SPENT);
        self.drop = events.drop_strength;
        if events.dropped || events.downbeat {
            self.dye_target += if events.dropped { 1.0 } else { 0.25 };
        }
        if events.downbeat {
            self.bars += 1;
        }
        // A drop breaks a structured look, which comes back as the next one.
        if events.dropped || (events.downbeat && self.bars.is_multiple_of(16)) {
            self.variation = (self.variation + 1.0) % 12.0;
        }
        if events.downbeat {
            self.beat = 0.4 + events.drive * 0.6;
        }
        self.beat *= (-dt / 0.28).exp();
        self.dye = ease(self.dye, self.dye_target, 0.5, dt);
    }

    /// Turns hits and levels into pushes on the fluid.
    fn react(&mut self, dt: f32, events: &MusicEvents) {
        for (wave, kick) in self.waves.iter_mut().zip(&self.kicks.slots) {
            let fade = 1.0 - smoothstep(0.55, 0.95, kick.age);
            *wave = [
                0.1 + kick.age * WAVE_SPEED,
                kick.strength * (-kick.age * 6.5).exp() * fade,
                kick.strength * (-kick.age * 5.0).exp() * fade,
                kick.seed,
            ];
        }
        for (jet, snare) in self.jets.iter_mut().zip(&self.snares.slots) {
            // A short, hard push; the fluid carries it on from there.
            let push =
                snare.strength * smoothstep(0.0, 0.02, snare.age) * (-snare.age / 0.09).exp();
            let heat = snare.strength * (-snare.age / 0.16).exp();
            *jet = [
                snare.seed,
                snare.age,
                if push > 0.004 { push } else { 0.0 },
                if heat > 0.004 { heat } else { 0.0 },
            ];
        }
        for (glint, hat) in self.glints.iter_mut().zip(&self.hats.slots) {
            let level = hat.strength * (-hat.age * 8.5).exp();
            *glint = [
                (hat.seed * 37.0).floor(),
                if level > 0.01 { level } else { 0.0 },
                0.0,
                0.0,
            ];
        }
        let hats: f32 = self.glints.iter().map(|g| g[1]).sum();
        self.shiver = ease(self.shiver, hats.min(1.2), 0.04, dt);
        self.rings = self.beat * self.beat;
        self.stir += dt * (1.1 + events.drive * 0.9 + self.bass * 1.2);

        // Light drains late in a build and floods back when it breaks.
        let drained = smoothstep(0.2, 0.95, events.tension);
        let seconds = if drained > self.drain { 0.35 } else { 0.06 };
        self.drain = ease(self.drain, drained, seconds, dt);

        let burst =
            self.drop * (-self.drop_age / 0.13).exp() * smoothstep(0.0, 0.03, self.drop_age);
        self.source = burst * 34.0 - events.tension * events.tension * 2.2;
        let swollen = self.drop * (-self.drop_age / 1.8).exp();
        let radius = 0.94 + self.loudness * 0.12 - drained * 0.5 + swollen * 0.5;
        let seconds = if self.drop_age < 0.5 { 0.08 } else { 0.4 };
        self.radius = ease(self.radius, radius, seconds, dt);
        let spin =
            0.35 + events.drive * 0.35 + events.tension * events.tension * 2.6 + swollen * 0.7;
        self.spin = ease(self.spin, spin, 0.5, dt);
    }

    /// Moves the structured looks along with the bars.
    fn shape(&mut self, dt: f32, events: &MusicEvents) {
        let loose = self.drop * (-self.drop_age / 0.8).exp() * smoothstep(0.0, 0.03, self.drop_age);
        self.grip = (1.0 - loose * 1.15).max(0.0) * (1.0 + events.tension * 0.8);
        let ripples = RIPPLES[self.bars / 2 % RIPPLES.len()] + events.tension * 6.0;
        self.ripples = ease(self.ripples, ripples, 0.45, dt);
        // An eighth of a turn each bar, faster through a build.
        self.fourth = (self.dye * 4.0).mul_add(
            std::f32::consts::FRAC_PI_4,
            self.stir * 0.06 + self.turn * 0.15,
        );
        self.turn += dt * self.spin * 0.8;
        let side = normalize(cross(self.axis, [1.0, 0.0, 0.0]));
        let other = cross(side, self.axis);
        let (sin, cos) = self.turn.sin_cos();
        let mix = |a: f32, b: f32| [0, 1, 2].map(|i| side[i] * a + other[i] * b);
        self.frame = [mix(cos, sin), mix(-sin, cos)];
    }

    fn glide(&mut self, dt: f32, events: &MusicEvents) {
        if events.dropped {
            self.tilt_target = self.random.between(-0.15, 0.55);
        }
        self.tilt = ease(self.tilt, self.tilt_target, 2.2, dt);
        self.yaw += dt * (0.07 + events.drive * 0.03 + events.tension * 0.06);
        let swollen =
            self.drop * (-self.drop_age / 1.5).exp() * smoothstep(0.0, 0.4, self.drop_age);
        let near = DISTANCE - (1.0 - self.looks[0]) * 0.5;
        let distance = near * (1.0 - events.tension * 0.2 + swollen * 0.22);
        self.distance = ease(self.distance, distance, 0.6, dt);

        // A galaxy seen edge-on is only a line, so look down on that one.
        let disk = self.looks[2];
        let lift = self.tilt * (1.0 - disk * 0.6)
            + (self.time * 0.11).sin() * 0.12
            + disk * 0.8
            + self.looks[1] * 0.6
            + self.looks[4] * 0.2;
        let (sin, cos) = lift.sin_cos();
        self.eye = [
            self.yaw.sin() * cos * self.distance,
            sin * self.distance,
            self.yaw.cos() * cos * self.distance,
        ];
        // The axis wanders, so smoke rings never leave twice the same way.
        let lean = 0.35 * (1.0 - self.looks[2] * 0.5) + 0.15 * (self.time * 0.05).sin();
        let around = self.time * 0.061;
        self.axis = normalize([lean * around.sin(), 1.0, lean * around.cos()]);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// Runs `seconds` of music with the events `set` describes.
    fn run(motion: &mut Motion, seconds: f32, mut set: impl FnMut(&mut MusicEvents, f32)) {
        let levels = Levels::default();
        let mut time = 0.0;
        while time < seconds {
            let mut events = MusicEvents::default();
            set(&mut events, time);
            motion.update(DT, &events, &levels);
            time += DT;
        }
    }

    #[test]
    fn kick_waves_only_travel_outward_and_stay_apart() {
        let mut motion = Motion::default();
        let mut last = motion.waves;
        for step in 0..300 {
            let mut events = MusicEvents::default();
            // Far more kicks than any track has.
            events.kick.hit = step % 4 == 0;
            events.kick.strength = 1.0;
            motion.update(DT, &events, &Levels::default());
            for (old, new) in last.iter().zip(&motion.waves) {
                let restarted = new[3].to_bits() != old[3].to_bits();
                assert!(restarted || new[0] >= old[0], "a wave moved inward");
                // A reused slot must have faded out, or its wave would vanish.
                assert!(!restarted || old[1] < 0.01, "a wave was cut short");
            }
            last = motion.waves;
        }
    }

    #[test]
    fn a_build_draws_the_cloud_in_and_a_drop_bursts_it() {
        let mut motion = Motion::default();
        run(&mut motion, 2.0, |_, _| {});
        let rest = motion.radius;
        run(&mut motion, 6.0, |events, time| events.tension = time / 6.0);
        assert!(motion.radius < rest * 0.7);
        assert!(motion.source < 0.0);
        let mut burst = 0.0_f32;
        let mut widest = 0.0_f32;
        for step in 0..60 {
            let mut events = MusicEvents::default();
            events.dropped = step == 0;
            events.drop_age = step as f32 * DT;
            events.drop_strength = 1.0;
            motion.update(DT, &events, &Levels::default());
            burst = burst.max(motion.source);
            widest = widest.max(motion.radius);
        }
        assert!(burst > 10.0);
        assert!(widest > rest * 1.2);
    }

    #[test]
    fn a_drop_breaks_a_structured_look_and_brings_back_the_next_version() {
        let mut motion = Motion::default();
        motion.set_look(4, true);
        run(&mut motion, 1.0, |_, _| {});
        let version = motion.variation;
        let mut loosest = 1.0_f32;
        for step in 0..300 {
            let mut events = MusicEvents::default();
            events.dropped = step == 0;
            events.drop_age = step as f32 * DT;
            events.drop_strength = 1.0;
            motion.update(DT, &events, &Levels::default());
            loosest = loosest.min(motion.grip);
        }
        assert!(loosest < 0.1);
        assert!(motion.grip > 0.95);
        assert!(motion.variation > version);
    }

    #[test]
    fn the_camera_glides_through_kicks_and_drops() {
        let mut motion = Motion::default();
        run(&mut motion, 0.1, |_, _| {});
        let mut last = motion.eye;
        for step in 0..600 {
            let mut events = MusicEvents::default();
            events.kick.hit = step % 30 == 0;
            events.kick.strength = 1.0;
            events.dropped = step == 300;
            events.drop_strength = 1.0;
            events.drop_age = if step < 300 {
                99.0
            } else {
                (step - 300) as f32 * DT
            };
            motion.update(DT, &events, &Levels::default());
            let moved = last
                .iter()
                .zip(&motion.eye)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>()
                .sqrt();
            assert!(moved < 0.04, "the camera jumped by {moved}");
            last = motion.eye;
        }
    }
}
