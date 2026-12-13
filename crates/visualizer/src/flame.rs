//! Flame: a 3D luminous flame fractal (IFS attractor) suspended in deep space,
//! built from millions of chaos-game samples with log-density tone mapping,
//! depth of field, and filmic color.

mod gpu;
mod motion;

use crate::events::MusicEvents;
use crate::frame::{BeatState, Frame};
use crate::levels::Levels;
use crate::pace::Level;
use gpu::Gpu;
use motion::Motion;

/// How much of the GPU to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    /// Persistent chaos-game walkers run in parallel each frame.
    pub threads: u32,
    /// Chaos-game iterations each walker plots per frame.
    pub iterations: u32,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            // 65,536 * 28 = ~1.83 million 3D samples per frame.
            threads: 65_536,
            iterations: 28,
        }
    }
}

/// The number of looks `set_look` accepts.
pub const LOOKS: usize = 5;

/// Longest step the motion takes at once, so a stall doesn't jump the scene.
const LONGEST_STEP: f32 = 1.0 / 30.0;

#[derive(Debug)]
pub struct Flame {
    events: MusicEvents,
    levels: Levels,
    motion: Motion,
    gpu: Gpu,
    step: f32,
}

impl Flame {
    /// The limits to request from a device that will run this visualizer.
    pub fn required_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
        crate::required_limits(adapter)
    }

    /// `output` is the format of the texture views passed to `render`.
    pub fn new(
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        output: wgpu::TextureFormat,
        quality: Quality,
    ) -> Self {
        Self {
            events: MusicEvents::default(),
            levels: Levels::default(),
            motion: Motion::default(),
            gpu: Gpu::new(device, output, quality),
            step: 1.0 / 60.0,
        }
    }

    /// Call before the first `render` and whenever the target changes size.
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.gpu.resize(device, width, height);
    }

    /// Draws fewer samples on fewer pixels, or more. See `Visualizer`.
    pub fn set_level(&mut self, device: &wgpu::Device, level: Level, rate: f32) {
        self.gpu.set_level(device, level, rate);
    }

    /// Morphs to look `index`, or jumps there at once.
    pub fn set_look(&mut self, index: usize, jump: bool) {
        self.motion.set_look(index, jump);
    }

    /// Advances the music and the motion by `dt` seconds.
    pub fn update(&mut self, dt: f32, frame: &Frame, beat: &BeatState) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.1)
        } else {
            0.0
        };
        self.events.update(dt, frame, beat);
        self.levels.update(dt, frame);
        self.step = dt.min(LONGEST_STEP);
        self.motion
            .update(self.step, frame.playing, &self.events, &self.levels);
    }

    /// Runs the chaos game and draws the flame to `target`.
    pub fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) {
        self.gpu
            .render(queue, encoder, target, &self.motion, self.step);
    }

    /// One line about what the music is doing, for debugging.
    pub fn status(&self) -> String {
        self.events.status(self.motion.bass, self.motion.beat)
    }
}

impl crate::Visualizer for Flame {
    fn looks(&self) -> usize {
        LOOKS
    }

    fn set_look(&mut self, index: usize, jump: bool) {
        self.set_look(index, jump);
    }

    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.resize(device, width, height);
    }

    fn update(&mut self, dt: f32, frame: &Frame, beat: &BeatState) {
        self.update(dt, frame, beat);
    }

    fn set_level(&mut self, device: &wgpu::Device, level: Level, rate: f32) {
        self.set_level(device, level, rate);
    }

    fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) {
        self.render(queue, encoder, target);
    }
}
