//! Pulsar: a neutron star in a haze of its own light, with the music acting
//! on every part of it.
//!
//! A port of the page's former WebGL Pulsar (`pulsarScene.ts`, now only in
//! Git history). Hundreds of thousands of particles are placed from their
//! seeds, in six layers, and drawn as soft dots of light over a low-resolution
//! fog and the star, in the shared [rig](crate::rig).

mod gpu;
mod motion;

use crate::events::MusicEvents;
use crate::music::Moment;
use crate::pace::Level;
use gpu::Gpu;
use motion::Motion;

/// How much of the GPU to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    /// Particles in all layers together.
    pub particles: u32,
    /// Most pixels along the short side of the fog, which is smooth.
    pub fog_side: u32,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            particles: gpu::PAGE_PARTICLES,
            fog_side: 360,
        }
    }
}

/// The number of looks `set_look` accepts: the lighthouse from the side, the
/// disk from above, and a steep magnetar.
pub const LOOKS: usize = 3;

#[derive(Debug)]
pub struct Pulsar {
    motion: Motion,
    gpu: Gpu,
    step: f32,
}

impl Pulsar {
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

    /// Draws fewer particles on fewer pixels, or more. See `Visualizer`.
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
        self.motion.update(self.step, moment);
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
            "{} look {look}->{next} turns {:.2}",
            events.status(self.motion.swell, self.motion.flare),
            self.motion.turns
        )
    }
}

impl crate::Visualizer for Pulsar {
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

#[cfg(test)]
mod tests {
    #![allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    use super::*;
    use crate::frame::{Frame, SPECTRUM_BINS};
    use crate::gpu::testing::test_device;
    use crate::music::Conductor;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
    const SIZE: (u32, u32) = (320, 200);
    const DT: f32 = 1.0 / 60.0;

    /// A loud, steady passage: a low end, a spectrum that falls with pitch,
    /// and a kick on every beat.
    fn playing(second: f32) -> Frame {
        let beat = (second * 2.0).fract() < DT * 2.0;
        let mut frame = Frame {
            playing: true,
            position: second,
            duration: 200.0,
            sub_bass: 0.8,
            bass: 0.6,
            mids: 0.4,
            highs: 0.3,
            momentary_lufs: -9.0,
            kick_hit: if beat { 1.0 } else { 0.0 },
            ..Frame::default()
        };
        for (i, level) in frame.spectrum.iter_mut().enumerate() {
            *level = (1.0 - i as f32 / SPECTRUM_BINS as f32) * 0.8;
        }
        for (i, sample) in frame.waveform.iter_mut().enumerate() {
            *sample = 0.5 * (i as f32 * 0.15).sin();
        }
        frame
    }

    /// A Pulsar on a test device, with a conductor to play it music.
    struct Run {
        device: wgpu::Device,
        queue: wgpu::Queue,
        pulsar: Pulsar,
        conductor: Conductor,
        second: f32,
    }

    impl Run {
        fn new() -> Option<Self> {
            let (device, queue) = test_device()?;
            let mut pulsar = Pulsar::new(&device, &queue, FORMAT, Quality::default());
            pulsar.resize(&device, SIZE.0, SIZE.1);
            Some(Self {
                device,
                queue,
                pulsar,
                conductor: Conductor::default(),
                second: 0.0,
            })
        }

        /// Plays `seconds` of the steady passage.
        fn play(&mut self, seconds: f32) {
            for _ in 0..(seconds / DT).round() as usize {
                let frame = playing(self.second);
                let beat = self.conductor.step(DT, &frame);
                self.pulsar
                    .update(DT, &self.conductor.moment(&frame, &beat));
                self.second += DT;
            }
        }

        /// One more frame, with `change` made to the shared events first.
        fn play_with(&mut self, change: impl FnOnce(&mut MusicEvents)) {
            let frame = playing(self.second);
            let beat = self.conductor.step(DT, &frame);
            let mut events = self.conductor.events().clone();
            change(&mut events);
            let moment = Moment {
                events: &events,
                ..self.conductor.moment(&frame, &beat)
            };
            self.pulsar.update(DT, &moment);
            self.second += DT;
        }

        /// Draws the latest moment. Returns the pixels, top row first.
        fn draw(&mut self) -> Vec<[u8; 4]> {
            let (width, height) = SIZE;
            let frame = self.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            self.pulsar.render(
                &self.queue,
                &mut encoder,
                &frame.create_view(&wgpu::TextureViewDescriptor::default()),
            );
            let row = (width * 4).next_multiple_of(256);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(row * height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                frame.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                frame.size(),
            );
            self.queue.submit([encoder.finish()]);
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, Result::unwrap);
            self.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let bytes = buffer.slice(..).get_mapped_range().unwrap().to_vec();
            (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let at = (y * row + x * 4) as usize;
                    [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]
                })
                .collect()
        }
    }

    fn brightness(pixel: [u8; 4]) -> f32 {
        f32::from(pixel[0]) + f32::from(pixel[1]) + f32::from(pixel[2])
    }

    /// The mean brightness of the pixels in a box, given as shares of the
    /// frame's width and height.
    fn mean(frame: &[[u8; 4]], [x0, y0, x1, y1]: [f32; 4]) -> f32 {
        let (width, height) = SIZE;
        let share = |value: f32, side: u32| (value * side as f32) as u32;
        let mut sum = 0.0;
        let mut count = 0.0;
        for y in share(y0, height)..share(y1, height) {
            for x in share(x0, width)..share(x1, width) {
                sum += brightness(frame[(y * width + x) as usize]);
                count += 1.0;
            }
        }
        sum / count
    }

    /// The mean absolute difference per pixel between two frames.
    fn difference(a: &[[u8; 4]], b: &[[u8; 4]]) -> f32 {
        a.iter()
            .zip(b)
            .map(|(a, b)| (brightness(*a) - brightness(*b)).abs())
            .sum::<f32>()
            / a.len() as f32
    }

    #[test]
    fn draws_a_star_with_light_around_it_and_darkness_at_the_edges() {
        let Some(mut run) = Run::new() else {
            return;
        };
        run.pulsar.set_look(0, true);
        run.play(8.0);
        let first = run.draw();
        let middle = mean(&first, [0.25, 0.2, 0.75, 0.8]);
        let corners = mean(&first, [0.0, 0.0, 0.12, 0.12]);
        assert!(middle > 12.0, "the middle shows {middle}");
        assert!(
            middle > corners * 2.0,
            "{middle} against corners of {corners}"
        );
        assert!(first.iter().all(|p| p[3] == 255));
        let brightest = first.iter().copied().map(brightness).fold(0.0, f32::max);
        assert!(brightest > 200.0 && brightest < 765.0, "{brightest}");
    }

    #[test]
    fn every_look_draws_something_different() {
        let Some(mut run) = Run::new() else {
            return;
        };
        let mut shown = Vec::new();
        for look in 0..LOOKS {
            run.pulsar.set_look(look, true);
            run.play(4.0);
            shown.push(run.draw());
        }
        for pair in [(0, 1), (1, 2), (0, 2)] {
            let apart = difference(&shown[pair.0], &shown[pair.1]);
            assert!(apart > 2.0, "looks {pair:?} differ by {apart}");
        }
        for frame in &shown {
            assert!(mean(frame, [0.2, 0.2, 0.8, 0.8]) > 8.0);
        }
    }

    #[test]
    fn a_snare_and_a_drop_place_their_own_layers() {
        let Some(mut run) = Run::new() else {
            return;
        };
        run.play(6.0);
        let calm = run.draw();
        let calm_middle = mean(&calm, [0.1, 0.1, 0.9, 0.9]);

        // A snare cracks the crust and throws plasma: the quake layer.
        run.play_with(|events| {
            events.snare.hit = true;
            events.snare.strength = 1.0;
        });
        run.play(0.3);
        let snared = run.draw();
        assert!(
            difference(&calm, &snared) > 1.0,
            "the snare changed nothing"
        );

        // A drop throws off a shell: the blast layer, and a flash at the star.
        run.play_with(|events| {
            events.dropped = true;
            events.drop_age = 0.0;
            events.drop_strength = 1.0;
        });
        for _ in 0..30 {
            run.play_with(|events| {
                events.drop_age = 0.5;
                events.drop_strength = 1.0;
            });
        }
        let dropped = run.draw();
        let dropped_middle = mean(&dropped, [0.1, 0.1, 0.9, 0.9]);
        assert!(
            dropped_middle > calm_middle * 1.15,
            "the drop shows {dropped_middle} against {calm_middle}"
        );
        assert!(difference(&snared, &dropped) > 3.0);
    }

    #[test]
    fn thinning_the_particles_keeps_the_picture_about_as_bright() {
        let Some(mut run) = Run::new() else {
            return;
        };
        run.play(4.0);
        let full = mean(&run.draw(), [0.1, 0.1, 0.9, 0.9]);
        run.pulsar.set_level(
            &run.device,
            Level {
                detail: 0.22,
                ..Level::default()
            },
            60.0,
        );
        run.play(0.1);
        let thin = mean(&run.draw(), [0.1, 0.1, 0.9, 0.9]);
        assert!((thin - full).abs() < full * 0.35, "{thin} against {full}");
    }

    #[test]
    fn showing_it_again_starts_over_without_touching_the_shared_events() {
        let Some(mut run) = Run::new() else {
            return;
        };
        run.play(6.0);
        let busy = run.draw();
        let drive = run.conductor.events().drive;
        crate::Visualizer::show(&mut run.pulsar);
        assert_eq!(run.conductor.events().drive, drive);
        assert!(difference(&busy, &run.draw()) > 0.5);
    }
}
