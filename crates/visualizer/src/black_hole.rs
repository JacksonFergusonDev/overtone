//! Black Hole: gas and particles around a hole that bends all of their light.
//!
//! A port of the page's former WebGL Black Hole (`blackHoleScene.ts`, now only
//! in Git history). The gas is worked out per pixel from
//! tables of bent light paths, the particles are soft dots drawn where their
//! light arrives, and both are graded in HDR.

mod gpu;
mod motion;
pub(crate) mod paths;

use crate::events::MusicEvents;
use crate::music::Moment;
use crate::pace::Level;
use gpu::Gpu;
use motion::Motion;

/// How much of the GPU to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    /// Most pixels along the short side of the gas, which is soft.
    pub gas_side: u32,
    /// Particles in all layers together.
    pub particles: u32,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            gas_side: 1080,
            particles: 344_000,
        }
    }
}

/// The number of looks `set_look` accepts: just over the disk, the quasar
/// almost edge-on, and the spiral from above.
pub const LOOKS: usize = 3;

#[derive(Debug)]
pub struct BlackHole {
    motion: Motion,
    gpu: Gpu,
    step: f32,
}

impl BlackHole {
    /// The limits to request from a device that will run this visualizer.
    pub fn required_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
        crate::required_limits(adapter)
    }

    /// `output` is the format of the texture views passed to `render`.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: wgpu::TextureFormat,
        quality: Quality,
    ) -> Self {
        Self {
            motion: Motion::default(),
            gpu: Gpu::new(device, queue, output, quality),
            step: 1.0 / 60.0,
        }
    }

    /// Call before the first `render` and whenever the target changes size.
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.gpu.resize(device, width, height);
    }

    /// Draws fewer particles and pixels, or more. See `Visualizer`.
    pub fn set_level(&mut self, device: &wgpu::Device, level: Level, _rate: f32) {
        self.gpu.set_level(device, level);
    }

    /// Glides to look `index`, or jumps there at once.
    pub fn set_look(&mut self, index: usize, jump: bool) {
        self.motion.set_look(index, jump);
    }

    /// Advances the motion by `dt` seconds.
    pub fn update(&mut self, dt: f32, moment: &Moment) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.1)
        } else {
            0.0
        };
        // As on the page, a stall moves things on by a twentieth at most.
        self.step = dt.min(0.05);
        let section = moment.beat.section.map(|(_, kind, _)| kind);
        self.motion.update(
            self.step,
            moment.events,
            moment.levels,
            moment.frame,
            section,
        );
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

    /// One line about what the music is doing, for debugging.
    pub fn status(&self, events: &MusicEvents) -> String {
        let [look, next] = self.motion.looks();
        format!(
            "{} look {look}->{next} drain {:.2}",
            events.status(self.motion.swell, self.motion.jet),
            self.motion.drain
        )
    }
}

impl crate::Visualizer for BlackHole {
    fn looks(&self) -> usize {
        LOOKS
    }

    fn set_look(&mut self, index: usize, jump: bool) {
        self.set_look(index, jump);
    }

    fn rest(&mut self) {
        self.gpu.rest();
    }

    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.resize(device, width, height);
    }

    fn update(&mut self, dt: f32, moment: &Moment) {
        self.update(dt, moment);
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
