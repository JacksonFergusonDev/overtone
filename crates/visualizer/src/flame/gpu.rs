//! Runs the 3D Flame Fractal shaders: chaos-game IFS iteration and atomic HDR
//! splatting, log-density resolve with temporal settling, multi-level bloom,
//! and filmic grading.

use wgpu::util::{BufferInitDescriptor, DeviceExt};

use super::Quality;
use super::motion::{GLINTS, Motion, SPARKS, WAVES, XFORMS, cross, normalize};
use crate::gpu::{
    Bloom, BloomPasses, BloomTextures, Pass, Vec3, Vec4, bind, buffer, grade_pipeline, kernel,
    shader, texture, view,
};
use crate::pace::Level;

/// Most pixels on the picture's short side. Enlarged with Catmull-Rom in `grade`.
const PICTURE_SIDE: u32 = 1440;
/// The picture's short side spans this many units at distance 1.
const LENS: f32 = 2.65;
const PARAM_ROWS: usize = 15 + XFORMS * 6 + WAVES * 2 + SPARKS + GLINTS;
const POINT_BYTES: u64 = 16;

const ITERATE: &str = shader!("shaders/common.wgsl", "shaders/iterate.wgsl");
const RESOLVE: &str = shader!("shaders/common.wgsl", "shaders/resolve.wgsl");
const GRADE: &str = shader!(
    "shaders/common.wgsl",
    "../shaders/screen.wgsl",
    "shaders/grade.wgsl"
);

/// Buffers and bloom textures sized to the full-quality picture so shrinking
/// resolution under load allocates nothing extra and keeps bloom spread constant.
#[derive(Debug, Clone)]
struct Surroundings {
    size: [u32; 2],
    specks: wgpu::Buffer,
    bloom: BloomTextures,
}

impl Surroundings {
    fn new(device: &wgpu::Device, size: [u32; 2]) -> Self {
        Self {
            size,
            specks: buffer(device, "flame specks", speck_bytes(size)),
            bloom: BloomTextures::new(device, size),
        }
    }
}

#[derive(Debug)]
struct Picture {
    size: [u32; 2],
    around: Surroundings,
    pictures: [wgpu::TextureView; 2],
    before: Option<(wgpu::TextureView, Pass)>,
    iterate: Pass,
    resolve: [Pass; 2],
    bloom: BloomPasses,
    grade: [wgpu::BindGroup; 2],
}

#[derive(Debug)]
pub struct Gpu {
    quality: Quality,
    level: Level,
    target: [u32; 2],
    threads: u32,
    frame: u32,
    params: wgpu::Buffer,
    points: wgpu::Buffer,
    sampler: wgpu::Sampler,
    iterate: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
    bloom: Bloom,
    grade: wgpu::RenderPipeline,
    picture: Option<Picture>,
}

impl Gpu {
    pub fn new(device: &wgpu::Device, output: wgpu::TextureFormat, quality: Quality) -> Self {
        let quality = Quality {
            threads: quality.threads.clamp(4_096, 524_288),
            iterations: quality.iterations.clamp(8, 128),
        };
        let params = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("flame params"),
            contents: &[0; PARAM_ROWS * 16],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let points = buffer(
            device,
            "flame points",
            u64::from(quality.threads) * POINT_BYTES,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("flame sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            iterate: kernel(device, "flame iterate", ITERATE, "main", &[]),
            resolve: kernel(device, "flame resolve", RESOLVE, "main", &[]),
            bloom: Bloom::new(device),
            grade: grade_pipeline(device, output, GRADE),
            quality,
            level: Level::default(),
            target: [1; 2],
            threads: quality.threads,
            frame: 0,
            params,
            points,
            sampler,
            picture: None,
        }
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.target = [width.max(1), height.max(1)];
        self.fit(device);
    }

    pub fn set_level(&mut self, device: &wgpu::Device, level: Level, _rate: f32) {
        self.level = level;
        if self.picture.is_some() {
            self.fit(device);
        }
    }

    fn fit(&mut self, device: &wgpu::Device) {
        let size = self.level.picture(self.target, PICTURE_SIDE);
        let full = Level {
            pixels: 1.0,
            ..self.level
        }
        .picture(self.target, PICTURE_SIDE);
        if self
            .picture
            .as_ref()
            .is_none_or(|p| p.size != size || p.around.size != full)
        {
            let old = self.picture.take();
            self.picture = Some(self.build_picture(device, size, full, old));
        }
    }

    fn build_picture(
        &self,
        device: &wgpu::Device,
        size: [u32; 2],
        full: [u32; 2],
        old: Option<Picture>,
    ) -> Picture {
        let pass = |pipeline: &wgpu::ComputePipeline,
                    size: [u32; 2],
                    resources: &[wgpu::BindingResource<'_>]| {
            Pass::flat(device, pipeline, size, resources)
        };
        let uniform = || self.params.as_entire_binding();
        let filter = || wgpu::BindingResource::Sampler(&self.sampler);
        let flat = |label, [w, h]: [u32; 2]| texture(device, label, [w, h, 1]);

        let around = match &old {
            Some(old) if old.around.size == full => old.around.clone(),
            _ => Surroundings::new(device, full),
        };
        let Surroundings {
            specks,
            bloom: bloom_textures,
            ..
        } = &around;
        let pictures = [flat("flame picture 0", size), flat("flame picture 1", size)];
        let bloom = self
            .bloom
            .passes_with(device, &self.sampler, &pictures, bloom_textures);
        let parity = (self.frame % 2) as usize;
        let resolve = |before: &wgpu::TextureView, picture: &wgpu::TextureView| {
            pass(
                &self.resolve,
                size,
                &[
                    uniform(),
                    specks.as_entire_binding(),
                    view(before),
                    filter(),
                    view(picture),
                ],
            )
        };
        let before = old.map(|old| {
            let [even, odd] = old.pictures;
            let newest = match old.before {
                Some((before, _)) => before,
                None if parity == 0 => odd,
                None => even,
            };
            let blend = resolve(&newest, &pictures[parity]);
            (newest, blend)
        });
        let iterate = Pass {
            bindings: bind(
                device,
                &self.iterate.get_bind_group_layout(0),
                0,
                &[
                    uniform(),
                    self.points.as_entire_binding(),
                    specks.as_entire_binding(),
                ],
            ),
            pipeline: self.iterate.clone(),
            groups: [self.threads.div_ceil(256), 1, 1],
        };
        Picture {
            iterate,
            resolve: [0, 1].map(|p| resolve(&pictures[1 - p], &pictures[p])),
            before,
            grade: [0, 1].map(|p| {
                bind(
                    device,
                    &self.grade.get_bind_group_layout(0),
                    0,
                    &[uniform(), view(&pictures[p]), view(&bloom.glow), filter()],
                )
            }),
            bloom,
            size,
            around,
            pictures,
        }
    }

    pub fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        motion: &Motion,
        dt: f32,
    ) {
        let Some(picture) = &mut self.picture else {
            return;
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let threads = (self.quality.threads as f32 * self.level.detail.clamp(0.2, 1.0)) as u32;
        self.threads = threads.max(1024);

        let rows = params(
            motion,
            picture,
            self.threads,
            self.quality.iterations,
            self.frame,
            dt,
        );
        queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&rows));
        encoder.clear_buffer(&picture.around.specks, 0, Some(speck_bytes(picture.size)));

        picture.iterate.groups = [self.threads.div_ceil(256), 1, 1];
        let before = picture.before.take();
        let parity = (self.frame % 2) as usize;
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("flame"),
                timestamp_writes: None,
            });
            picture.iterate.run(&mut pass);
            before
                .as_ref()
                .map_or(&picture.resolve[parity], |(_, blend)| blend)
                .run(&mut pass);
            for step in &picture.bloom.steps[parity] {
                step.run(&mut pass);
            }
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("flame grade"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.grade);
        pass.set_bind_group(0, &picture.grade[parity], &[]);
        pass.draw(0..3, 0..1);
        self.frame = self.frame.wrapping_add(1);
    }
}

fn speck_bytes(size: [u32; 2]) -> u64 {
    u64::from(size[0]) * u64::from(size[1]) * 12
}

fn params(
    motion: &Motion,
    picture: &Picture,
    threads: u32,
    iterations: u32,
    frame: u32,
    dt: f32,
) -> [Vec4; PARAM_ROWS] {
    let row = |[x, y, z]: Vec3, w: f32| [x, y, z, w];
    let [width, height] = picture.size.map(|side| side as f32);
    let short = width.min(height);
    let forward = normalize(motion.eye.map(|x| -x));
    let right = normalize(cross(forward, [0.0, 1.0, 0.0]));
    let up = cross(right, forward);
    let distance = motion.eye.iter().map(|x| x * x).sum::<f32>().sqrt();

    // Keep brightness invariant to sample count and render resolution.
    let samples = (threads as f32 * iterations as f32).max(1.0);
    let light = (1_800_000.0 / samples) * (short * short / (1000.0 * 1000.0)) * 0.42;

    let head = [
        row(right, LENS * short / width),
        row(up, LENS * short / height),
        // Focus slightly in front of the center so front tendrils are crisp.
        row(forward, distance - 0.30 * motion.scale),
        row(motion.eye, threads as f32),
        [motion.time, dt, frame as f32, light],
        [width, height, iterations as f32, motion.aperture],
        [
            motion.scale,
            motion.shutter_spin,
            motion.bass,
            motion.bass_pitch,
        ],
        [motion.mids, motion.highs, motion.drive, motion.tension],
        [
            motion.drain,
            motion.drop_bloom,
            motion.beat,
            motion.shimmer_phase,
        ],
        motion.sym_a,
        motion.sym_b,
        row(motion.palette.deep, 0.0),
        row(motion.palette.mid, 0.0),
        row(motion.palette.bright, 0.0),
        row(motion.palette.accent, 0.0),
    ];

    let mut rows = [[0.0; 4]; PARAM_ROWS];
    let mut cursor = 0;
    for r in head {
        rows[cursor] = r;
        cursor += 1;
    }
    for xf in &motion.xforms {
        rows[cursor] = xf.m0;
        rows[cursor + 1] = xf.m1;
        rows[cursor + 2] = xf.m2;
        rows[cursor + 3] = xf.v0;
        rows[cursor + 4] = xf.v1;
        rows[cursor + 5] = xf.meta;
        cursor += 6;
    }
    for w in motion.waves {
        rows[cursor] = w;
        cursor += 1;
    }
    for o in motion.wave_origins {
        rows[cursor] = o;
        cursor += 1;
    }
    for s in motion.sparks {
        rows[cursor] = s;
        cursor += 1;
    }
    for g in motion.glints {
        rows[cursor] = g;
        cursor += 1;
    }
    debug_assert_eq!(cursor, PARAM_ROWS);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::MusicEvents;
    use crate::gpu::testing::{check_shader, test_device};
    use crate::levels::Levels;

    #[test]
    fn every_shader_is_valid() {
        for (name, source) in [
            ("iterate", ITERATE),
            ("resolve", RESOLVE),
            ("bloom", crate::gpu::BLOOM),
            ("grade", GRADE),
        ] {
            check_shader(name, source);
        }
    }

    #[test]
    fn draws_a_flame_that_stays_finite_through_a_drop_and_a_change_of_quality() {
        let Some((device, queue)) = test_device() else {
            return;
        };
        let size = 128;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let quality = Quality {
            threads: 8_192,
            iterations: 16,
        };
        let mut gpu = Gpu::new(&device, format, quality);
        gpu.resize(&device, size, size);
        let picture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let target = picture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut motion = Motion::default();
        let mut events = MusicEvents::default();
        for step in 0..120_i16 {
            match step {
                10 => motion.set_look(1, false),
                50 => motion.set_look(2, false),
                85 => motion.set_look(4, false),
                _ => {}
            }
            events.dropped = step == 40;
            events.drop_strength = 1.0;
            events.drop_age = if step < 40 {
                99.0
            } else {
                f32::from(step - 40) / 60.0
            };
            events.tension = if step < 40 { 0.8 } else { 0.0 };
            events.drive = if step < 40 { 0.3 } else { 1.0 };
            events.kick.hit = step % 20 == 0;
            events.kick.strength = 1.0;
            events.snare.hit = step % 40 == 10;
            events.snare.strength = 1.0;
            events.hat.hit = step % 8 == 0;
            events.hat.strength = 0.8;

            let cut = (f32::from(50 - (step - 70_i16).abs()) / 25.0).clamp(0.0, 1.0);
            let level = Level {
                pixels: 1.0 - 0.4 * cut,
                detail: 1.0 - 0.7 * cut,
                sharpness: 1.0,
            };
            gpu.set_level(&device, level, 60.0);
            motion.update(1.0 / 60.0, true, &events, &Levels::default());
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            gpu.render(&queue, &mut encoder, &target, &motion, 1.0 / 60.0);
            queue.submit([encoder.finish()]);
        }

        let pixels = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(size * size * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let pts = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: gpu.points.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(&gpu.points, 0, &pts, 0, None);
        encoder.copy_texture_to_buffer(
            picture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &pixels,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size * 4),
                    rows_per_image: None,
                },
            },
            picture.size(),
        );
        queue.submit([encoder.finish()]);
        for buf in [&pixels, &pts] {
            buf.slice(..).map_async(wgpu::MapMode::Read, Result::unwrap);
        }
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();

        let bytes = pts.slice(..).get_mapped_range().unwrap().to_vec();
        for chunk in bytes.as_chunks::<4>().0 {
            let v = f32::from_le_bytes(*chunk);
            assert!(v.is_finite() && v.abs() < 100.0, "walker flew off: {v}");
        }
        let bytes = pixels.slice(..).get_mapped_range().unwrap().to_vec();
        let lit = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0].max(p[1]).max(p[2]) > 30)
            .count();
        assert!(lit > 400, "only {lit} pixels are lit");
    }
}
