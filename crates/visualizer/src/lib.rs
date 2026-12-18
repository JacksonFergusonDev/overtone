//! Native GPU visualizers.
//!
//! The web visualizers in `app/src/lib/visualizer` draw with WebGL 2, which
//! has no compute shaders. This crate holds the ones that simulate real
//! physics: it runs on Metal, Vulkan, and DirectX 12 through `wgpu`, and
//! draws into whatever texture it is given, so it knows nothing about
//! windows. The page has no WebGL copy of these.

#[cfg(feature = "gpu")]
pub mod black_hole;
#[cfg(feature = "gpu")]
mod change;
#[cfg(feature = "gpu")]
pub mod clock;
#[cfg(feature = "gpu")]
pub mod events;
#[cfg(feature = "gpu")]
mod fade;
#[cfg(feature = "gpu")]
pub mod fractal;
#[cfg(feature = "gpu")]
pub mod frame;
#[cfg(feature = "gpu")]
mod gpu;
#[cfg(feature = "gpu")]
mod hits;
#[cfg(feature = "gpu")]
pub mod ink;
#[cfg(feature = "gpu")]
pub mod levels;
#[cfg(feature = "gpu")]
pub mod music;
#[cfg(feature = "gpu")]
mod noise;
#[cfg(feature = "gpu")]
pub mod oscilloscope;
pub mod pace;
#[cfg(feature = "gpu")]
pub mod particles;
#[cfg(feature = "gpu")]
pub mod rig;
#[cfg(feature = "gpu")]
pub mod stage;

#[cfg(feature = "gpu")]
use frame::{BeatState, Frame};

/// What every visualizer in this crate can do.
#[cfg(feature = "gpu")]
pub trait Visualizer: Send {
    /// The number of looks `set_look` accepts.
    fn looks(&self) -> usize;
    /// Morphs to look `index`, or jumps there at once.
    fn set_look(&mut self, index: usize, jump: bool);
    /// Called each time this visualizer takes the stage again, after being
    /// built, hidden, or left for another. The page reset its WebGL scenes
    /// on every show; a visualizer that did so starts over here.
    fn show(&mut self) {}
    /// The quality steps the pace may choose from, best first. The default
    /// lowers detail as well as the picture, as Particles does; a visualizer
    /// whose only lever is the picture's size returns `pace::PAGE`.
    fn steps(&self) -> &'static [pace::Step] {
        pace::NATIVE
    }
    /// Call before the first `render` and whenever the target changes size.
    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32);
    /// Advances the music and the motion by `dt` seconds. `beat.music` has
    /// what the track's music map says about the moment.
    fn update(&mut self, dt: f32, frame: &Frame, beat: &BeatState);
    /// Called just before `update`, once per frame, with the music events
    /// that the stage keeps warm across every visualizer it shows. A
    /// visualizer that wants them takes a copy and skips updating its own;
    /// the others needn't override this.
    fn hear(&mut self, _events: &events::MusicEvents) {}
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
#[cfg(feature = "gpu")]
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
