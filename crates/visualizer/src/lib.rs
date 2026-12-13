//! Native GPU visualizers.
//!
//! The web visualizers in `app/src/lib/visualizer` draw with WebGL 2, which
//! has no compute shaders. This crate holds the ones that simulate real
//! physics: it runs on Metal, Vulkan, and DirectX 12 through `wgpu`, and
//! draws into whatever texture it is given, so it knows nothing about
//! windows.

mod change;
pub mod clock;
pub mod events;
pub mod flame;
pub mod frame;
mod gpu;
mod hits;
pub mod ink;
pub mod levels;
pub mod pace;
pub mod particles;
pub mod stage;

use frame::{BeatState, Frame};

/// What every visualizer in this crate can do.
pub trait Visualizer: Send {
    /// The number of looks `set_look` accepts.
    fn looks(&self) -> usize;
    /// Morphs to look `index`, or jumps there at once.
    fn set_look(&mut self, index: usize, jump: bool);
    /// Call before the first `render` and whenever the target changes size.
    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32);
    /// Advances the music and the motion by `dt` seconds.
    fn update(&mut self, dt: f32, frame: &Frame, beat: &BeatState);
    /// Draws more or less, so that frames stay on time. `level` glides from
    /// one quality to another over many calls, so there is no need to blend.
    /// `rate` is how many frames a second to expect.
    fn set_level(&mut self, _device: &wgpu::Device, _level: pace::Level, _rate: f32) {}
    /// Simulates one step and draws it to `target`.
    fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    );
}

/// The limits to request from a device that will run these visualizers.
pub fn required_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
    let has = adapter.limits();
    // Large pictures and particle counts need more than the defaults.
    wgpu::Limits {
        max_buffer_size: has.max_buffer_size,
        max_storage_buffer_binding_size: has.max_storage_buffer_binding_size,
        max_texture_dimension_2d: has.max_texture_dimension_2d,
        ..wgpu::Limits::default()
    }
}
