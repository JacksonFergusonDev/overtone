//! Runs the Fractal's two passes on the shared rig: the rings, drawn as HDR
//! light, and the grade that turns that light and its bloom into the frame.

use encase::ShaderType;
use wgpu::util::{BufferInitDescriptor, DeviceExt};

use super::motion::{HATS, KICKS, Motion, SNARES};
use crate::frame::WAVEFORM_SAMPLES;
use crate::gpu::{Vec2, Vec3, Vec4, bind, shader, uniform_buffer, write_uniform};
use crate::pace::Level;
use crate::rig::{self, Rig};

/// Most pixels on the picture's short side.
const PICTURE_SIDE: u32 = 2160;

/// Matches `Params` in `shaders/common.wgsl`.
#[derive(ShaderType)]
struct Params {
    round: Vec3,
    swell: f32,
    angular: Vec3,
    tension: f32,
    turn: Vec3,
    drain: f32,
    base: Vec3,
    glow: f32,
    accent: Vec3,
    tiling: f32,
    phase: f32,
    rotation: f32,
    scale: f32,
    frequency: f32,
    falloff: f32,
    fold: f32,
    spiral: f32,
    ring: Vec2,
    drop: Vec3,
    ripples: [Vec4; KICKS],
    flares: [Vec4; SNARES],
    glints: [Vec4; HATS],
}

impl Params {
    fn of(motion: &Motion) -> Self {
        let shape = &motion.shape;
        Self {
            round: shape.round,
            swell: motion.swell,
            angular: shape.angular,
            tension: motion.tension,
            turn: shape.turn,
            drain: motion.drain,
            base: shape.base,
            glow: motion.glow,
            accent: shape.accent,
            tiling: shape.tiling,
            phase: motion.phase,
            rotation: motion.angle(),
            scale: motion.scale,
            frequency: shape.frequency,
            falloff: shape.falloff,
            fold: shape.fold,
            spiral: shape.spiral,
            ring: motion.ring,
            drop: motion.drop,
            ripples: motion.ripples,
            flares: motion.flares.map(|f| f.extend(0.0)),
            glints: motion.glints.map(|g| Vec4::new(g.x, g.y, 0.0, 0.0)),
        }
    }
}

/// The pass that draws the rings into the rig's picture.
pub const RINGS: &str = shader!("shaders/common.wgsl", "shaders/rings.wgsl");
/// The pass that turns the picture and its bloom into the frame.
pub const GRADE: &str = shader!("shaders/common.wgsl", "shaders/grade.wgsl");

#[derive(Debug)]
pub struct Gpu {
    rig: Rig,
    queue: wgpu::Queue,
    level: Level,
    target: [u32; 2],
    params: wgpu::Buffer,
    shapes: wgpu::Buffer,
    scene: wgpu::BindGroup,
    light: wgpu::RenderPipeline,
    grade: wgpu::RenderPipeline,
    /// Whether the rig has a picture to draw into yet.
    sized: bool,
}

impl Gpu {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, output: wgpu::TextureFormat) -> Self {
        let rig = Rig::new(device, queue);
        let params = uniform_buffer::<Params>(device, "fractal params");
        let shapes = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("fractal kick shapes"),
            contents: bytemuck::cast_slice(&[0.5_f32; KICKS * WAVEFORM_SAMPLES]),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fractal"),
            entries: &[
                rig::entry(0, rig::uniform_type()),
                rig::entry(
                    1,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let scene = bind(
            device,
            &layout,
            0,
            &[params.as_entire_binding(), shapes.as_entire_binding()],
        );
        Self {
            light: rig.light(device, &layout, None, "fractal rings", RINGS, "rings"),
            grade: rig.grade(device, &layout, None, GRADE, "finish", output),
            rig,
            queue: queue.clone(),
            level: Level::default(),
            target: [1, 1],
            params,
            shapes,
            scene,
            sized: false,
        }
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.target = [width.max(1), height.max(1)];
        self.fit(device);
    }

    /// Draws fewer pixels, or more. The rings are cheap per pixel, so this is
    /// all there is to give.
    pub fn set_level(&mut self, device: &wgpu::Device, level: Level) {
        self.level = level;
        if self.sized {
            self.fit(device);
        }
    }

    /// Makes the picture the size it should be.
    fn fit(&mut self, device: &wgpu::Device) {
        let [width, height] = self.level.picture(self.target, PICTURE_SIDE);
        self.rig.resize(device, &self.queue, width, height);
        self.sized = true;
    }

    pub fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        motion: &Motion,
        step: f32,
    ) {
        assert!(self.sized, "resize the Fractal before drawing");
        write_uniform(queue, &self.params, &Params::of(motion));
        let shapes: Vec<f32> = motion.shapes.iter().flatten().copied().collect();
        queue.write_buffer(&self.shapes, 0, bytemuck::cast_slice(&shapes));
        #[allow(clippy::cast_possible_truncation)]
        self.rig.set_time(queue, motion.time as f32, step);

        {
            let mut pass = self.rig.draw(encoder);
            pass.set_pipeline(&self.light);
            pass.set_bind_group(1, &self.scene, &[]);
            pass.draw(0..3, 0..1);
        }
        self.rig.bloom(encoder);
        let mut pass = rig::begin(encoder, "fractal", target);
        pass.set_pipeline(&self.grade);
        pass.set_bind_group(0, self.rig.shared(), &[]);
        pass.set_bind_group(1, &self.scene, &[]);
        pass.set_bind_group(2, self.rig.developed(), &[]);
        pass.draw(0..3, 0..1);
    }

    /// The picture's size, for the tests.
    #[cfg(test)]
    pub fn picture_size(&self) -> (u32, u32) {
        self.rig.size()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fractal::{Fractal, LOOKS};
    use crate::frame::{BeatState, Frame};
    use crate::gpu::testing::{check_shader, test_device};
    use crate::pace::Level;

    const FILM: &str = shader!("../shaders/film.wgsl");
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
    const SIZE: [u32; 2] = [320, 200];
    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn shaders_are_valid() {
        check_shader("rings", &format!("{}\n{RINGS}", rig::RIG));
        check_shader("grade", &format!("{}\n{FILM}\n{GRADE}", rig::RIG));
    }

    /// A frame of music, playing, with whatever `with` sets.
    fn playing(with: impl FnOnce(&mut Frame)) -> Frame {
        let mut frame = Frame {
            playing: true,
            duration: 100.0,
            momentary_lufs: -12.0,
            sub_bass: 0.5,
            bass: 0.5,
            ..Frame::default()
        };
        with(&mut frame);
        frame
    }

    struct Run {
        device: wgpu::Device,
        queue: wgpu::Queue,
        fractal: Fractal,
        frame: wgpu::Texture,
    }

    impl Run {
        fn new() -> Option<Self> {
            let (device, queue) = test_device()?;
            let mut fractal = Fractal::new(&device, &queue, FORMAT);
            fractal.resize(&device, SIZE[0], SIZE[1]);
            let frame = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: SIZE[0],
                    height: SIZE[1],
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
            Some(Self {
                device,
                queue,
                fractal,
                frame,
            })
        }

        fn update(&mut self, frames: usize, frame: &Frame) {
            for _ in 0..frames {
                self.fractal.update(DT, frame, &BeatState::default());
            }
        }

        /// Draws the latest moment and returns the green channel, top row
        /// first.
        fn green(&mut self) -> Vec<u8> {
            let [width, height] = SIZE;
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let view = self
                .frame
                .create_view(&wgpu::TextureViewDescriptor::default());
            self.fractal.render(&self.queue, &mut encoder, &view);
            let row = (width * 4).next_multiple_of(256);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(row * height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                self.frame.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                self.frame.size(),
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
                .map(|(x, y)| bytes[(y * row + x * 4 + 1) as usize])
                .collect()
        }
    }

    /// The mean of the pixels within `radius` of (`x`, `y`), as shares of the
    /// picture's short side.
    fn mean(green: &[u8], [x, y]: [f32; 2], radius: f32) -> f32 {
        let [width, height] = SIZE.map(|n| n as f32);
        let side = width.min(height);
        let (mut sum, mut count) = (0.0, 0.0);
        for py in 0..SIZE[1] {
            for px in 0..SIZE[0] {
                let dx = (px as f32 + 0.5 - width * x) / side;
                let dy = (py as f32 + 0.5 - height * y) / side;
                if dx.hypot(dy) <= radius {
                    sum += f32::from(green[(py * SIZE[0] + px) as usize]);
                    count += 1.0;
                }
            }
        }
        sum / count
    }

    #[test]
    fn draws_rings_that_glow_in_the_middle_and_fall_away_to_black() {
        let Some(mut run) = Run::new() else { return };
        let frame = playing(|_| {});
        run.update(120, &frame);
        let green = run.green();
        let middle = mean(&green, [0.5, 0.5], 0.3);
        let edge = mean(&green, [0.95, 0.05], 0.1);
        assert!(middle > 8.0, "the middle shows {middle}");
        assert!(
            edge < middle * 0.6,
            "the corner shows {edge}, the middle {middle}"
        );
        assert!(green.iter().any(|&v| v > 120), "nothing is bright");
    }

    #[test]
    fn every_look_draws_something_of_its_own() {
        let Some(mut run) = Run::new() else { return };
        let frame = playing(|_| {});
        let mut seen = Vec::new();
        for look in 0..LOOKS {
            run.fractal.set_look(look, true);
            run.update(30, &frame);
            let green = run.green();
            let middle = mean(&green, [0.5, 0.5], 0.3);
            assert!(middle > 4.0, "look {look} shows {middle} in the middle");
            seen.push(green);
        }
        // No two looks give the same picture.
        for (i, a) in seen.iter().enumerate() {
            for b in &seen[i + 1..] {
                let apart = a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 8).count();
                assert!(apart > a.len() / 50, "two looks are alike: {apart}");
            }
        }
    }

    /// Two identical runs, except that the second hears `hit` once. Returns
    /// their pictures after `later` more frames.
    fn with_and_without(hit: impl Fn(&mut Frame), later: usize) -> Option<[Vec<u8>; 2]> {
        let quiet = playing(|_| {});
        let mut pictures = Vec::new();
        for heard in [false, true] {
            let mut run = Run::new()?;
            run.update(120, &quiet);
            if heard {
                run.update(1, &playing(&hit));
                run.update(later, &quiet);
            } else {
                run.update(1 + later, &quiet);
            }
            pictures.push(run.green());
        }
        pictures.try_into().ok()
    }

    fn lit(picture: &[u8]) -> u32 {
        picture.iter().map(|&v| u32::from(v)).sum()
    }

    fn changed(a: &[u8], b: &[u8]) -> usize {
        a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 6).count()
    }

    #[test]
    fn a_kick_pushes_light_through_the_rings() {
        let Some([without, with]) = with_and_without(|f| f.kick_hit = 1.0, 10) else {
            return;
        };
        let moved = changed(&without, &with);
        assert!(moved > without.len() / 100, "a kick changes {moved} pixels");
        assert!(lit(&with) > lit(&without), "a kick adds light");
        // Strong, but local: the corners don't feel it yet.
        let edge = |p: &[u8]| mean(p, [0.97, 0.03], 0.08);
        assert!((edge(&with) - edge(&without)).abs() < 2.0);
    }

    #[test]
    fn a_clap_flares_along_one_side() {
        let Some([without, with]) = with_and_without(|f| f.snare_hit = 1.0, 20) else {
            return;
        };
        let moved = changed(&without, &with);
        assert!(moved > without.len() / 200, "a clap changes {moved} pixels");
        assert!(lit(&with) > lit(&without), "a clap adds light");
    }

    #[test]
    fn draws_fewer_pixels_when_asked_and_still_fills_the_frame() {
        let Some(mut run) = Run::new() else { return };
        let frame = playing(|_| {});
        run.update(60, &frame);
        let full = run.fractal.gpu_picture();
        run.fractal.set_level(
            &run.device,
            Level {
                pixels: 0.5,
                ..Level::default()
            },
            60.0,
        );
        let half = run.fractal.gpu_picture();
        assert_eq!(half.0 * 2, full.0);
        let green = run.green();
        assert!(mean(&green, [0.5, 0.5], 0.3) > 8.0);
    }
}
