//! Native GPU visualizers.
//!
//! Every visualizer in the app is drawn here, on Metal, Vulkan, and
//! DirectX 12 through `wgpu`. The crate draws into whatever texture it is
//! given, so it knows nothing about windows, and the web page only picks
//! which visualizer shows (`app/src/lib/visualizer`).

pub mod black_hole;
mod change;
pub mod clock;
pub mod events;
pub mod fractal;
pub mod frame;
mod gpu;
mod hits;
pub mod ink;
pub mod levels;
pub mod music;
mod noise;
pub mod oscilloscope;
pub mod pace;
pub mod particles;
pub mod probe;
pub mod pulsar;
#[cfg(feature = "hot-reload")]
pub mod reload;
pub mod rig;
pub mod stage;
pub mod tint;
pub mod transition;

use music::Moment;

/// What every visualizer in this crate can do.
pub trait Visualizer: Send {
    /// The number of looks `set_look` accepts.
    fn looks(&self) -> usize;
    /// Morphs to look `index`, or jumps there at once.
    fn set_look(&mut self, index: usize, jump: bool);
    /// Called each time this visualizer takes the stage again, after being
    /// built, hidden, or left for another. A visualizer whose motion should
    /// start over does that here.
    fn show(&mut self) {}
    /// The quality steps the pace may choose from, best first. The default
    /// lowers detail as well as the picture, as Particles does; a visualizer
    /// whose only lever is the picture's size returns `pace::PIXELS`.
    fn steps(&self) -> &'static [pace::Step] {
        pace::NATIVE
    }
    /// Lets go of everything sized to the picture, while this visualizer is
    /// neither on screen nor being left. What its motion lives in stays. The
    /// next `render` comes after another `resize`.
    fn rest(&mut self) {}
    /// Call before the first `render`, after `rest`, and whenever the target
    /// changes size.
    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32);
    /// Advances the motion by `dt` seconds. `moment` has the audio frame, the
    /// beat state with the music map's state in `beat.music`, and the music
    /// events and levels that the stage keeps warm across every visualizer it
    /// shows. A visualizer reads those and keeps no copies of its own: they
    /// are stepped once per frame by the `Conductor`, not here.
    fn update(&mut self, dt: f32, moment: &Moment);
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
