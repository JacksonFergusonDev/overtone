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
pub mod kaleidoscope;
pub mod levels;
mod look_blend;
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

/// The seconds a frame moves things on by, given the `dt` measured: never
/// backwards, and by a tenth at most however long the app stalled. Most
/// visualizers then cap it further.
pub(crate) const fn frame_step(dt: f32) -> f32 {
    if dt.is_finite() {
        dt.clamp(0.0, 0.1)
    } else {
        0.0
    }
}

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

/// Every native visualizer in the app, and its metadata and factory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VisualizerKind {
    Particles,
    BlackHole,
    Ink,
    Oscilloscope,
    Fractal,
    Pulsar,
    Kaleidoscope,
}

impl VisualizerKind {
    /// All visualizers in display order.
    pub const ALL: [Self; 7] = [
        Self::Particles,
        Self::BlackHole,
        Self::Ink,
        Self::Oscilloscope,
        Self::Fractal,
        Self::Pulsar,
        Self::Kaleidoscope,
    ];

    /// The frontend identifier used by the desktop page.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Particles => "particles",
            Self::BlackHole => "blackHole",
            Self::Ink => "ink",
            Self::Oscilloscope => "oscilloscope",
            Self::Fractal => "fractal",
            Self::Pulsar => "pulsar",
            Self::Kaleidoscope => "kaleidoscope",
        }
    }

    /// The snake_case identifier used by golden files and CLI scripts.
    pub const fn snake_id(self) -> &'static str {
        match self {
            Self::Particles => "particles",
            Self::BlackHole => "black_hole",
            Self::Ink => "ink",
            Self::Oscilloscope => "oscilloscope",
            Self::Fractal => "fractal",
            Self::Pulsar => "pulsar",
            Self::Kaleidoscope => "kaleidoscope",
        }
    }

    /// Looks up a visualizer by frontend ID, snake_case ID, or kebab-case alias.
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "particles" => Some(Self::Particles),
            "blackHole" | "black_hole" | "black-hole" => Some(Self::BlackHole),
            "ink" => Some(Self::Ink),
            "oscilloscope" => Some(Self::Oscilloscope),
            "fractal" => Some(Self::Fractal),
            "pulsar" => Some(Self::Pulsar),
            "kaleidoscope" => Some(Self::Kaleidoscope),
            _ => None,
        }
    }

    /// Window title for standalone examples.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Particles => "Overtone Particles",
            Self::BlackHole => "Overtone Black Hole",
            Self::Ink => "Overtone Ink",
            Self::Oscilloscope => "Overtone Oscilloscope",
            Self::Fractal => "Overtone Fractal",
            Self::Pulsar => "Overtone Pulsar",
            Self::Kaleidoscope => "Overtone Kaleidoscope",
        }
    }

    /// Names of each look supported by this visualizer.
    pub const fn looks(self) -> &'static [&'static str] {
        match self {
            Self::Particles => &["hypercube", "cloud", "knot", "galaxy", "sphere"],
            Self::BlackHole => &["disk", "quasar", "spiral"],
            Self::Ink => &["drops", "marble", "cells", "mandala", "brush"],
            Self::Oscilloscope => &["bands", "sines", "classic"],
            Self::Fractal => &[
                "rings",
                "honeycomb",
                "diamonds",
                "rose",
                "spiral",
                "portal",
                "prisms",
                "star",
            ],
            Self::Pulsar => &["lighthouse", "disk", "magnetar"],
            Self::Kaleidoscope => &["citadel", "snowflake", "amphitheater", "towers"],
        }
    }

    /// Builds this visualizer with its default quality settings.
    pub fn build(
        self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Box<dyn Visualizer> {
        match self {
            Self::Particles => Box::new(particles::Particles::new(
                device,
                queue,
                format,
                particles::Quality::default(),
            )),
            Self::BlackHole => Box::new(black_hole::BlackHole::new(
                device,
                queue,
                format,
                black_hole::Quality::default(),
            )),
            Self::Ink => Box::new(ink::Ink::new(
                device,
                queue,
                format,
                ink::Quality::default(),
            )),
            Self::Oscilloscope => Box::new(oscilloscope::Oscilloscope::new(
                device,
                queue,
                format,
                oscilloscope::Quality::default(),
            )),
            Self::Fractal => Box::new(fractal::Fractal::new(device, queue, format)),
            Self::Pulsar => Box::new(pulsar::Pulsar::new(
                device,
                queue,
                format,
                pulsar::Quality::default(),
            )),
            Self::Kaleidoscope => Box::new(kaleidoscope::Kaleidoscope::new(device, queue, format)),
        }
    }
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

#[cfg(test)]
mod tests {
    use super::VisualizerKind;

    #[test]
    fn visualizer_kind_ids_round_trip_and_accept_aliases() {
        for kind in VisualizerKind::ALL {
            assert_eq!(VisualizerKind::from_id(kind.id()), Some(kind));
            assert_eq!(VisualizerKind::from_id(kind.snake_id()), Some(kind));
        }
        for alias in ["blackHole", "black_hole", "black-hole"] {
            assert_eq!(
                VisualizerKind::from_id(alias),
                Some(VisualizerKind::BlackHole)
            );
        }
        assert_eq!(VisualizerKind::from_id("unknown"), None);
    }
}
