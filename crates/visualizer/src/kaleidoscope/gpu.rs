//! Runs the Kaleidoscope's passes on the shared rig: the blocks drawn as HDR
//! light, the sparks over them, and the grade that turns that light and its
//! bloom into the frame.

use encase::{ShaderType, StorageBuffer};

use super::motion::{Camera, FOCUS, FOLDS, HATS, Motion, REACH, RINGS, STRIDE};
use super::wall::{BLOCKS as PARTS, Part};
use crate::gpu::{Vec2, Vec3, Vec4, bind, shader, uniform_buffer, write_uniform};
use crate::pace::Level;
use crate::rig::{self, Dots, Rig};

/// Most pixels on the picture's short side.
const PICTURE_SIDE: u32 = 2160;
/// Embers and sparks, most of which are between two hits and hidden.
const SPARKS: u32 = 6_000;

/// Matches `Params` in `shaders/common.wgsl`.
#[derive(ShaderType)]
struct Params {
    mirrors: Vec4,
    turn: Vec2,
    ceiling: f32,
    round: f32,
    cell: Vec4,
    light: Vec3,
    glow: f32,
    accent: Vec3,
    highs: f32,
    metal: Vec3,
    drain: f32,
    eye: Vec3,
    lens: f32,
    right: Vec3,
    focus: f32,
    up: Vec3,
    fire: f32,
    ahead: Vec3,
    embers: f32,
    lamp: Vec2,
    beam: Vec2,
    reach: f32,
    stride: f32,
    drop_strength: f32,
    drop_age: f32,
    folds: [Vec4; FOLDS],
    sparks: [Vec4; HATS],
    rings: [Vec4; RINGS],
    tops: [Vec4; RINGS / 4],
}

impl Params {
    fn of(motion: &Motion) -> Self {
        let shape = &motion.shape;
        // The mirror at angle `a` keeps the side below it.
        let normal = |a: f32| Vec2::new(-a.sin(), a.cos());
        let [first, second] = shape.mirrors.to_array().map(normal);
        let camera = &motion.camera;
        Self {
            mirrors: Vec4::new(first.x, first.y, second.x, second.y),
            turn: Vec2::from_angle(shape.turn),
            ceiling: motion.ceiling(),
            round: shape.round,
            cell: shape.cell.extend(shape.bond).extend(shape.seam),
            light: shape.light,
            glow: motion.glow,
            accent: shape.accent,
            highs: motion.highs,
            metal: shape.metal,
            drain: motion.drain,
            eye: camera.eye,
            lens: Camera::LENS,
            right: camera.right,
            focus: FOCUS,
            up: camera.up,
            fire: motion.fire,
            ahead: camera.ahead,
            embers: motion.embers,
            lamp: Vec2::from_angle(motion.lamp),
            beam: motion.beam,
            reach: REACH,
            stride: STRIDE,
            drop_strength: motion.flight.strength,
            drop_age: motion.flight.age,
            folds: motion.folds.map(|f| Vec4::new(f.x, f.y, 0.0, 0.0)),
            sparks: motion.sparks,
            rings: motion.rings,
            tops: std::array::from_fn(|i| {
                Vec4::from_array(std::array::from_fn(|j| motion.tops[i * 4 + j]))
            }),
        }
    }
}

/// The pass that draws the blocks into the rig's picture.
pub const BLOCKS: &str = shader!("shaders/common.wgsl", "shaders/blocks.wgsl");
/// Places the embers and sparks.
pub const SPARKS_PLACE: &str = shader!("shaders/common.wgsl", "shaders/sparks.wgsl");
/// The pass that turns the picture and its bloom into the frame.
pub const GRADE: &str = shader!("shaders/common.wgsl", "shaders/grade.wgsl");

#[derive(Debug)]
pub struct Gpu {
    rig: Rig,
    queue: wgpu::Queue,
    level: Level,
    target: [u32; 2],
    params: wgpu::Buffer,
    parts: wgpu::Buffer,
    /// The parts as the GPU reads them, kept to save allocating each frame.
    packed: Vec<u8>,
    scene: wgpu::BindGroup,
    light: wgpu::RenderPipeline,
    sparks: Dots,
    grade: wgpu::RenderPipeline,
    /// Whether the rig has a picture to draw into yet.
    sized: bool,
}

impl Gpu {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, output: wgpu::TextureFormat) -> Self {
        let rig = Rig::new(device, queue);
        let params = uniform_buffer::<Params>(device, "kaleidoscope params");
        let parts = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kaleidoscope wall"),
            size: <[Part; PARTS] as encase::ShaderSize>::SHADER_SIZE.get(),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kaleidoscope"),
            entries: &[
                rig::entry(0, rig::uniform_type()),
                rig::entry(1, rig::storage_type()),
            ],
        });
        let scene = bind(
            device,
            &layout,
            0,
            &[params.as_entire_binding(), parts.as_entire_binding()],
        );
        Self {
            light: rig.light(
                device,
                &layout,
                None,
                "kaleidoscope blocks",
                BLOCKS,
                "blocks",
            ),
            sparks: rig.dots(device, &layout, "kaleidoscope sparks", SPARKS_PLACE, SPARKS),
            grade: rig.grade(device, &layout, None, GRADE, "finish", output),
            rig,
            queue: queue.clone(),
            level: Level::default(),
            target: [1, 1],
            params,
            parts,
            packed: Vec::new(),
            scene,
            sized: false,
        }
    }

    /// Lets go of the picture until the next `resize`.
    pub fn rest(&mut self) {
        self.rig.rest();
        self.sized = false;
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.target = [width.max(1), height.max(1)];
        self.fit(device);
    }

    /// Draws fewer pixels, or more. Every pixel costs about the same, so
    /// this is all there is to give.
    pub fn set_level(&mut self, device: &wgpu::Device, level: Level) {
        self.level = level;
        self.rig.set_headroom(level.headroom);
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
        assert!(self.sized, "resize the Kaleidoscope before drawing");
        write_uniform(queue, &self.params, &Params::of(motion));
        StorageBuffer::new(&mut self.packed)
            .write(motion.wall.parts.as_ref())
            .expect("the wall has a fixed size");
        queue.write_buffer(&self.parts, 0, &self.packed);
        #[allow(clippy::cast_possible_truncation)]
        self.rig.set_time(queue, motion.time as f32, step);

        self.rig.place(encoder, &[(&self.sparks, &self.scene)]);
        {
            let mut pass = self.rig.draw(encoder);
            pass.set_pipeline(&self.light);
            pass.set_bind_group(1, &self.scene, &[]);
            pass.draw(0..3, 0..1);
            self.rig.draw_dots(&mut pass, &self.sparks);
        }
        self.rig.bloom(encoder);
        let mut pass = rig::begin(encoder, "kaleidoscope", target);
        pass.set_pipeline(&self.grade);
        pass.set_bind_group(0, self.rig.shared(), &[]);
        pass.set_bind_group(1, &self.scene, &[]);
        pass.set_bind_group(2, self.rig.developed(), &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Frame;
    use crate::gpu::testing::{check_shader, test_device};
    use crate::kaleidoscope::{Kaleidoscope, LOOKS};
    use crate::music::Conductor;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
    const PLACE: &str = shader!("../shaders/dots_place.wgsl");
    /// A multiple of 64 wide, so rows need no padding.
    const SIZE: [u32; 2] = [640, 400];
    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn shaders_are_valid() {
        check_shader("blocks", &rig::light_source(BLOCKS));
        check_shader("grade", &rig::grade_source(GRADE));
        check_shader(
            "sparks",
            &format!("{}\n{PLACE}", rig::light_source(SPARKS_PLACE)),
        );
    }

    /// Plays a second and a half of a steady groove, too short for a kick
    /// to turn the mirrors without a beat grid, in `look`, then `hit` for one
    /// frame and `later` more frames of groove. Returns the luma of
    /// every pixel, top row first, or `None` without a GPU.
    fn picture(look: usize, hit: impl Fn(&mut Frame), later: usize) -> Option<Vec<u8>> {
        let (device, queue) = test_device()?;
        let mut scene = Kaleidoscope::new(&device, &queue, FORMAT);
        scene.resize(&device, SIZE[0], SIZE[1]);
        scene.set_look(look, true);
        let groove = Frame {
            playing: true,
            duration: 100.0,
            momentary_lufs: -12.0,
            sub_bass: 0.5,
            bass: 0.5,
            ..Frame::default()
        };
        let mut struck = groove.clone();
        hit(&mut struck);
        let mut conductor = Conductor::default();
        for step in 0..=90 + later {
            let frame = if step == 90 { &struck } else { &groove };
            let beat = conductor.step(DT, frame);
            scene.update(DT, &conductor.moment(frame, &beat));
        }

        let target = device.create_texture(&wgpu::TextureDescriptor {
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
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIZE[0] * SIZE[1] * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        scene.render(&queue, &mut encoder, &view);
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SIZE[0] * 4),
                    rows_per_image: None,
                },
            },
            target.size(),
        );
        queue.submit([encoder.finish()]);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, Result::unwrap);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = buffer.slice(..).get_mapped_range().unwrap().to_vec();
        Some(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| {
                    let [r, g, b] = [p[0], p[1], p[2]].map(u32::from);
                    u8::try_from((r * 54 + g * 183 + b * 19) / 256).unwrap()
                })
                .collect(),
        )
    }

    /// The mean brightness of the pixels between two distances from the
    /// middle, in half screen heights.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    fn ring(picture: &[u8], from: f32, to: f32) -> f32 {
        let half = SIZE.map(|n| n as f32 / 2.0);
        let (sum, count) = picture
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                let x = (*i as u32 % SIZE[0]) as f32 + 0.5 - half[0];
                let y = (*i as u32 / SIZE[0]) as f32 + 0.5 - half[1];
                (from..to).contains(&(x.hypot(y) / half[1]))
            })
            .fold((0.0, 0.0), |(sum, count), (_, v)| {
                (sum + f32::from(*v), count + 1.0)
            });
        sum / count
    }

    #[test]
    fn every_look_burns_in_the_middle_of_the_dark_in_a_shape_of_its_own() {
        let mut seen = Vec::new();
        for look in 0..LOOKS {
            let Some(shown) = picture(look, |_| {}, 0) else {
                return;
            };
            let (heart, far) = (ring(&shown, 0.0, 0.25), ring(&shown, 1.5, 2.0));
            assert!(heart > 30.0, "look {look} shows {heart} in the middle");
            assert!(far < 12.0, "look {look} shows {far} at the edge");
            seen.push(shown);
        }
        for (i, a) in seen.iter().enumerate() {
            for b in &seen[i + 1..] {
                let apart = a
                    .iter()
                    .zip(b)
                    .filter(|(a, b)| a.abs_diff(**b) > 12)
                    .count();
                assert!(apart > a.len() / 10, "two looks are alike: {apart}");
            }
        }
    }

    #[test]
    fn a_kick_changes_its_own_blocks_and_not_the_rest() {
        let strike = |f: &mut Frame| f.kick_hit = 1.0;
        let (Some(without), Some(with)) = (picture(0, |_| {}, 8), picture(0, strike, 8)) else {
            return;
        };
        let changed = without
            .iter()
            .zip(&with)
            .filter(|(a, b)| a.abs_diff(**b) > 16)
            .count();
        assert!(changed > with.len() / 100, "only {changed} pixels change");
        assert!(changed < with.len() / 3, "{changed} pixels change");
        let gain = ring(&with, 1.4, 2.0) - ring(&without, 1.4, 2.0);
        assert!(gain.abs() < 2.0, "the edge feels {gain}");
    }
}
