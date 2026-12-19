//! Oscilloscope: a beam on a CRT face that draws the sound itself.
//!
//! A port of the page's former WebGL Oscilloscope (`oscilloscopeScene.ts`,
//! `oscilloscopeShader.ts`, and `oscilloscope.ts`, deleted with this port and still in Git history).
//! An instrument, not a world: it shows the waveform, its four frequency
//! bands, and the sine partials of its window, and nothing the signal
//! doesn't contain. It draws through the shared [rig](crate::rig).

mod gpu;
mod motion;

use crate::music::Moment;
use crate::pace::Level;
use gpu::Gpu;
use motion::Motion;

/// How much of the GPU to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    /// Most pixels along the picture's short side.
    pub side: u32,
}

impl Default for Quality {
    fn default() -> Self {
        Self { side: 1800 }
    }
}

/// The number of looks `set_look` accepts: the waveform peeled into its
/// bands, the bands as pure sines, and one classic trace.
pub const LOOKS: usize = 3;

#[derive(Debug)]
pub struct Oscilloscope {
    motion: Motion,
    gpu: Gpu,
}

impl Oscilloscope {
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

    /// The glass goes dark and the bands peel apart again, as the page did
    /// on every visit. The look stays.
    pub fn show(&mut self) {
        self.motion.show();
        self.gpu.show();
    }

    /// Turns into look `index`, or jumps there at once.
    pub fn set_look(&mut self, index: usize, jump: bool) {
        self.motion.set_look(index, jump);
    }

    /// Advances the traces by `dt` seconds.
    pub fn update(&mut self, dt: f32, moment: &Moment) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.1)
        } else {
            0.0
        };
        self.motion.update(dt, moment.frame);
    }

    /// One line about what the scope is showing, for debugging.
    pub fn status(&self) -> String {
        let [bands, sines, classic] = self.motion.variants;
        format!(
            "looks {bands:.2} {sines:.2} {classic:.2} spread {:.2}",
            self.motion.trace.spread
        )
    }

    /// Draws the latest moment to `target`.
    pub fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) {
        self.gpu.render(queue, encoder, target, &self.motion);
    }
}

impl crate::Visualizer for Oscilloscope {
    fn looks(&self) -> usize {
        LOOKS
    }

    fn show(&mut self) {
        self.show();
    }

    fn steps(&self) -> &'static [crate::pace::Step] {
        // The picture's size is the only thing it can lower.
        crate::pace::PIXELS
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
