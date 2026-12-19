//! Fractal: Kishimisu's folding rings, drawn in HDR with bloom and a film
//! grade.
//!
//! A port of the page's former WebGL Fractal (`kishimisuFractal.ts` and
//! `fractalMotion.ts`, now only in Git history), on the shared [`rig`]. One
//! full-screen pass draws the rings as light, the rig blooms it, and the
//! grade turns light and bloom into the frame.
//!
//! Inspired by the shader art of Kishimisu (<https://www.shadertoy.com/user/kishimisu>),
//! whose folding rings the first look follows. The other seven fold different
//! shapes.
//!
//! [`rig`]: crate::rig

mod gpu;
mod motion;

use crate::events::MusicEvents;
use crate::frame::{BeatState, Frame};
use crate::levels::Levels;
use crate::pace::Level;
use gpu::Gpu;
use motion::Motion;

/// The number of looks `set_look` accepts: rings, honeycomb, diamonds, rose
/// mandala, spiral, portal, prisms, and star.
pub const LOOKS: usize = 8;

#[derive(Debug)]
pub struct Fractal {
    events: MusicEvents,
    levels: Levels,
    motion: Motion,
    gpu: Gpu,
    step: f32,
}

impl Fractal {
    /// The limits to request from a device that will run this visualizer.
    pub fn required_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
        crate::required_limits(adapter)
    }

    /// `output` is the format of the texture views passed to `render`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, output: wgpu::TextureFormat) -> Self {
        Self {
            events: MusicEvents::default(),
            levels: Levels::default(),
            motion: Motion::default(),
            gpu: Gpu::new(device, queue, output),
            step: 1.0 / 60.0,
        }
    }

    /// Call before the first `render` and whenever the target changes size.
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.gpu.resize(device, width, height);
    }

    /// Draws fewer pixels, or more. See `Visualizer`.
    pub fn set_level(&mut self, device: &wgpu::Device, level: Level, _rate: f32) {
        self.gpu.set_level(device, level);
    }

    /// Bends into look `index`, or jumps there at once.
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
        self.step = dt.min(0.05);
        self.motion
            .update(self.step, &self.events, &self.levels, &frame.waveform);
    }

    /// Draws the latest moment to `target`.
    pub fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) {
        self.gpu
            .render(queue, encoder, target, &self.motion, self.step);
    }

    /// The size of the picture the rings are drawn at, for the tests.
    #[cfg(test)]
    fn gpu_picture(&self) -> (u32, u32) {
        self.gpu.picture_size()
    }

    /// What the music has done to the motion, for the tests.
    #[cfg(test)]
    fn motion(&self) -> &Motion {
        &self.motion
    }

    /// One line about what the music is doing, for debugging.
    pub fn status(&self) -> String {
        format!(
            "{} drain {:.2}",
            self.events.status(self.motion.swell, self.motion.ring.y),
            self.motion.drain
        )
    }
}

impl crate::Visualizer for Fractal {
    fn looks(&self) -> usize {
        LOOKS
    }

    fn set_look(&mut self, index: usize, jump: bool) {
        self.set_look(index, jump);
    }

    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.resize(device, width, height);
    }

    fn show(&mut self) {
        self.motion.show();
    }

    /// The rings cost the same on every pixel, so the picture's size is the
    /// only lever, as for the page's visualizers.
    fn steps(&self) -> &'static [crate::pace::Step] {
        crate::pace::PAGE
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
