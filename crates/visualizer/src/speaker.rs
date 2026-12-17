//! Speaker: a three-way tower speaker in a dark room, and the sound it sends
//! through the air around it.
//!
//! A port of the page's WebGL Speaker (`speakerScene.ts`), which the page
//! still draws where the GPU fails, with the air added. Each driver moves
//! with its own band of the audio, and its sound leaves it as pressure waves
//! that push the dust in the room back and forth on their way out: broad,
//! slow fronts from the subwoofer and port, tight beams from the tweeter. A
//! thin sheet of light through the middle of the drivers shows the waves in
//! the dust, as acoustics labs show sound in smoke.

mod gpu;
mod motion;

use crate::frame::{BeatState, Frame};
use crate::pace::Level;
use gpu::Gpu;
pub use motion::LOOKS;
use motion::Motion;

/// How much of the GPU to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    /// Specks of dust in the air.
    pub particles: u32,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            particles: 1_200_000,
        }
    }
}

#[derive(Debug)]
pub struct Speaker {
    motion: Motion,
    gpu: Gpu,
    step: f32,
}

impl Speaker {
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

    /// Draws fewer specks and pixels, or more. See `Visualizer`.
    pub fn set_level(&mut self, device: &wgpu::Device, level: Level, _rate: f32) {
        self.gpu.set_level(device, level);
    }

    /// Glides to look `index`, or jumps there at once.
    pub fn set_look(&mut self, index: usize, jump: bool) {
        self.motion.set_look(index, jump);
    }

    /// Advances the music and the motion by `dt` seconds. An instrument shows
    /// only the signal, so the beat grid isn't used.
    pub fn update(&mut self, dt: f32, frame: &Frame, _beat: &BeatState) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.1)
        } else {
            0.0
        };
        // A stall moves things on by a twentieth at most.
        self.step = dt.min(0.05);
        self.motion.update(self.step, frame);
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

    /// One line about what the drivers are doing, for debugging.
    pub fn status(&self) -> String {
        let [look, next] = self.motion.looks();
        let pitch = self.motion.waves.pitch;
        let now = self.motion.waves.now();
        format!(
            "look {look}->{next} sub {:.0} Hz {:+.2} woofer {:.0} Hz {:+.2} tweeter {:.0} Hz {:+.2}",
            pitch[0], now[0].x, pitch[1], now[1].x, pitch[2], now[2].x
        )
    }
}

impl crate::Visualizer for Speaker {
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
