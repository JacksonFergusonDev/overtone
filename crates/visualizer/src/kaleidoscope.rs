//! Kaleidoscope: a relief of metal blocks laid out by folding mirrors, with
//! light burning underneath, drawn in HDR with bloom and a film grade.
//!
//! One full-screen pass on the shared [`rig`] walks a ray per pixel down
//! through the relief, the rig blooms the light, and the grade turns both
//! into the frame.
//!
//! The idea of folding a brick wall with mirrors that move in steps comes
//! from a Shadertoy sketch the maintainer shared, whose author isn't known.
//! The code here, and everything beyond that idea, was written for Overtone.
//!
//! [`rig`]: crate::rig

mod gpu;
mod motion;

use crate::events::MusicEvents;
use crate::music::Moment;
use crate::pace::Level;
use gpu::Gpu;
use motion::Motion;

/// The number of looks `set_look` accepts: citadel, snowflake, amphitheater,
/// and towers.
pub const LOOKS: usize = 4;

#[derive(Debug)]
pub struct Kaleidoscope {
    motion: Motion,
    gpu: Gpu,
    step: f32,
}

impl Kaleidoscope {
    /// The limits to request from a device that will run this visualizer.
    pub fn required_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
        crate::required_limits(adapter)
    }

    /// `output` is the format of the texture views passed to `render`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, output: wgpu::TextureFormat) -> Self {
        Self {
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

    /// Folds into look `index`, or jumps there at once.
    pub fn set_look(&mut self, index: usize, jump: bool) {
        self.motion.set_look(index, jump);
    }

    /// Advances the motion by `dt` seconds.
    pub fn update(&mut self, dt: f32, moment: &Moment) {
        let dt = crate::frame_step(dt);
        self.step = dt.min(0.05);
        self.motion.update(
            self.step,
            moment.events,
            moment.levels,
            moment.beat.music.vocal,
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
        format!(
            "{} drain {:.2}",
            events.status(self.motion.swell, 0.0),
            self.motion.drain
        )
    }
}

impl crate::Visualizer for Kaleidoscope {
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

    fn show(&mut self) {
        self.motion.show();
    }

    /// Every pixel costs about the same, so the picture's size is the
    /// only lever.
    fn steps(&self) -> &'static [crate::pace::Step] {
        crate::pace::PIXELS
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
