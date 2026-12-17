//! Particles: a cloud of dust carried by a real fluid that the music stirs.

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
    pub particles: u32,
    /// Fluid cells along each side of the simulated cube.
    pub grid: u32,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            particles: 1_500_000,
            grid: 96,
        }
    }
}

/// The number of looks `set_look` accepts.
pub const LOOKS: usize = 5;

/// The order `set_look` counts looks in, as the shaders number them (cloud,
/// knot, galaxy, sphere, hypercube): the hypercube first.
const ORDER: [usize; LOOKS] = [4, 0, 1, 2, 3];

/// Longest step the fluid takes at once, so a stall doesn't blow it up.
const LONGEST_STEP: f32 = 1.0 / 30.0;

#[derive(Debug)]
pub struct Particles {
    events: MusicEvents,
    levels: Levels,
    motion: Motion,
    gpu: Gpu,
    step: f32,
}

impl Particles {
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

    /// Draws fewer particles on fewer pixels, or more. See `Visualizer`.
    pub fn set_level(&mut self, device: &wgpu::Device, level: Level, rate: f32) {
        self.gpu.set_level(device, level, rate);
    }

    /// Glides to look `index`, or jumps there at once.
    pub fn set_look(&mut self, index: usize, jump: bool) {
        self.motion.set_look(ORDER[index % LOOKS], jump);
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
        self.motion.update(self.step, &self.events, &self.levels);
    }

    /// Simulates one step and draws it to `target`.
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

impl crate::Visualizer for Particles {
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
