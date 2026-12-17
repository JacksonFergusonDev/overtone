//! Runs the Speaker shaders: the speaker, the air around it, and the
//! finished picture.

use encase::ShaderType;
use wgpu::util::{DeviceExt, TextureDataOrder};

use super::Quality;
use super::motion::{
    DRIVERS, FLOOR_ECHO, Field, HISTORY, HISTORY_RATE, Motion, SOUND_SPEED, SOURCES,
};
use crate::black_hole::paths::{NOISE_SIZE, noise};
use crate::gpu::{
    Bloom, BloomPasses, Pass, Vec4, bind, buffer, grade_pipeline, kernel, shader, texture,
    uniform_buffer, view, write_uniform,
};
use crate::pace::Level;

/// Most pixels on the picture's short side.
const PICTURE_SIDE: u32 = 2160;
/// The air's light, for a million specks on a picture 1720 pixels high.
const AIR_LIGHT: f32 = 0.4;

/// Matches `Params` in `shaders/common.wgsl`.
#[derive(ShaderType)]
struct Params {
    size: Vec4,
    time: Vec4,
    eye: Vec4,
    right: Vec4,
    up: Vec4,
    forward: Vec4,
    key: Vec4,
    key_color: Vec4,
    rim: Vec4,
    rim_color: Vec4,
    sound: Vec4,
    blend: Vec4,
    travel: [Vec4; DRIVERS],
    dwell: [Vec4; DRIVERS],
    sources: [Vec4; SOURCES],
    shapes: [Vec4; SOURCES],
}

const SCENE: &str = shader!("shaders/common.wgsl", "shaders/scene.wgsl");
const BLUR: &str = shader!("shaders/common.wgsl", "shaders/blur.wgsl");
const AIR: &str = shader!("shaders/common.wgsl", "shaders/air.wgsl");
const RESOLVE: &str = shader!("shaders/common.wgsl", "shaders/resolve.wgsl");
const GRADE: &str = shader!(
    "shaders/common.wgsl",
    "../shaders/screen.wgsl",
    "shaders/grade.wgsl"
);

/// Everything sized to the picture.
#[derive(Debug)]
struct Picture {
    size: [u32; 2],
    scene: Pass,
    blur: Pass,
    air: Pass,
    specks: wgpu::Buffer,
    /// Per parity: puts the picture together from the other parity's air.
    resolve: [Pass; 2],
    bloom: BloomPasses,
    grade: wgpu::BindGroup,
    /// Whether the air drawn before is gone, so there is nothing to blend.
    fresh: bool,
}

#[derive(Debug)]
pub struct Gpu {
    quality: Quality,
    level: Level,
    target: [u32; 2],
    frame: u32,
    params: wgpu::Buffer,
    history: wgpu::Buffer,
    noise: wgpu::TextureView,
    clamp: wgpu::Sampler,
    wrap: wgpu::Sampler,
    scene: wgpu::ComputePipeline,
    blur: wgpu::ComputePipeline,
    air: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
    bloom: Bloom,
    grade: wgpu::RenderPipeline,
    picture: Option<Picture>,
}

impl Gpu {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: wgpu::TextureFormat,
        quality: Quality,
    ) -> Self {
        let quality = Quality {
            particles: quality.particles.clamp(1_000, 8_000_000),
        };
        let sampler = |address_mode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("speaker sampler"),
                address_mode_u: address_mode,
                address_mode_v: address_mode,
                address_mode_w: address_mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            })
        };
        let side = u32::try_from(NOISE_SIZE).unwrap_or(1);
        let noise = device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("speaker noise"),
                    size: wgpu::Extent3d {
                        width: side,
                        height: side,
                        depth_or_array_layers: side,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D3,
                    format: wgpu::TextureFormat::R8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
                TextureDataOrder::LayerMajor,
                &noise(),
            )
            .create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            quality,
            level: Level::default(),
            target: [1; 2],
            frame: 0,
            params: uniform_buffer::<Params>(device, "speaker params"),
            history: buffer(device, "speaker history", (DRIVERS * HISTORY * 8) as u64),
            noise,
            clamp: sampler(wgpu::AddressMode::ClampToEdge),
            wrap: sampler(wgpu::AddressMode::Repeat),
            scene: kernel(device, "speaker scene", SCENE, "main", &[]),
            blur: kernel(device, "speaker blur", BLUR, "main", &[]),
            air: kernel(device, "speaker air", AIR, "main", &[]),
            resolve: kernel(device, "speaker resolve", RESOLVE, "main", &[]),
            bloom: Bloom::new(device),
            grade: grade_pipeline(device, output, GRADE),
            picture: None,
        }
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.target = [width.max(1), height.max(1)];
        self.fit(device);
    }

    pub fn set_level(&mut self, device: &wgpu::Device, level: Level) {
        self.level = level;
        if self.picture.is_some() {
            self.fit(device);
        }
    }

    /// Makes the picture the size it should be.
    fn fit(&mut self, device: &wgpu::Device) {
        let size = self.level.picture(self.target, PICTURE_SIDE);
        if self.picture.as_ref().is_none_or(|p| p.size != size) {
            self.picture = Some(self.picture(device, size));
        }
    }

    fn picture(&self, device: &wgpu::Device, size: [u32; 2]) -> Picture {
        let [width, height] = size;
        let half = size.map(|side| side.div_ceil(2).max(1));
        let flat = |label, [w, h]: [u32; 2]| texture(device, label, [w, h, 1]);
        let pixels = u64::from(width) * u64::from(height);
        let scene = flat("speaker scene", size);
        let depth = buffer(device, "speaker depth", pixels * 4);
        let blurred = flat("speaker blur", half);
        let specks = buffer(device, "speaker specks", pixels * 12);
        let airs = [flat("speaker air 0", size), flat("speaker air 1", size)];
        let picture = flat("speaker picture", size);
        let uniform = || self.params.as_entire_binding();
        let filter = || wgpu::BindingResource::Sampler(&self.clamp);
        let bloom = self.bloom.passes(
            device,
            &self.clamp,
            &[picture.clone(), picture.clone()],
            size,
        );
        Picture {
            scene: Pass::flat(
                device,
                &self.scene,
                size,
                &[
                    uniform(),
                    view(&self.noise),
                    wgpu::BindingResource::Sampler(&self.wrap),
                    view(&scene),
                    depth.as_entire_binding(),
                ],
            ),
            blur: Pass::flat(
                device,
                &self.blur,
                half,
                &[uniform(), view(&scene), filter(), view(&blurred)],
            ),
            air: Pass {
                pipeline: self.air.clone(),
                bindings: bind(
                    device,
                    &self.air.get_bind_group_layout(0),
                    0,
                    &[
                        uniform(),
                        self.history.as_entire_binding(),
                        depth.as_entire_binding(),
                        specks.as_entire_binding(),
                    ],
                ),
                groups: [1, 1, 1],
            },
            resolve: [0, 1].map(|parity| {
                Pass::flat(
                    device,
                    &self.resolve,
                    size,
                    &[
                        uniform(),
                        view(&scene),
                        view(&blurred),
                        specks.as_entire_binding(),
                        view(&airs[1 - parity]),
                        filter(),
                        view(&airs[parity]),
                        view(&picture),
                    ],
                )
            }),
            grade: bind(
                device,
                &self.grade.get_bind_group_layout(0),
                0,
                &[uniform(), view(&picture), view(&bloom.glow), filter()],
            ),
            bloom,
            specks,
            size,
            fresh: true,
        }
    }

    /// How many specks of air to draw now.
    fn count(&self) -> u32 {
        // At most 8 million, and a share of them.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let count = (self.quality.particles as f32 * self.level.detail.min(1.0)).round() as u32;
        count.max(1_000)
    }

    pub fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        motion: &Motion,
        dt: f32,
    ) {
        let count = self.count();
        let frame = self.frame;
        let Some(picture) = &mut self.picture else {
            return;
        };
        // Sixtieths of a second, so faster displays blend the same amount.
        let keep = if picture.fresh {
            0.0
        } else {
            0.55_f32.powf(dt * 60.0)
        };
        picture.fresh = false;
        let params = params(motion, picture.size, count, frame, dt, keep);
        write_uniform(queue, &self.params, &params);
        queue.write_buffer(
            &self.history,
            0,
            bytemuck::cast_slice(&motion.waves.unrolled()),
        );
        encoder.clear_buffer(&picture.specks, 0, None);
        picture.air.groups = [count.div_ceil(256), 1, 1];
        let parity = (frame % 2) as usize;
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("speaker"),
                timestamp_writes: None,
            });
            for step in [
                &picture.scene,
                &picture.blur,
                &picture.air,
                &picture.resolve[parity],
            ] {
                step.run(&mut pass);
            }
            for step in &picture.bloom.steps[0] {
                step.run(&mut pass);
            }
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("speaker grade"),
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
        pass.set_bind_group(0, &picture.grade, &[]);
        pass.draw(0..3, 0..1);
        self.frame = self.frame.wrapping_add(1);
    }
}

/// Lays the motion out as `Params` in `common.wgsl`.
fn params(motion: &Motion, size: [u32; 2], count: u32, frame: u32, dt: f32, keep: f32) -> Params {
    let [width, height] = size.map(|side| side as f32);
    let camera = &motion.camera;
    // Keeps the air as bright with any number of specks or pixels.
    let light = AIR_LIGHT * 1_000_000.0 / count as f32 * (height * height) / (1720.0 * 1720.0);
    let travel = motion.drawn_travel();
    let dwell = &motion.cones.dwell;
    Params {
        size: Vec4::new(
            width,
            height,
            (width / 2.0).ceil().max(1.0),
            (height / 2.0).ceil().max(1.0),
        ),
        time: Vec4::new(motion.time, dt, frame as f32, light),
        eye: camera.position.extend(count as f32),
        right: camera.right.extend(camera.lens.x),
        up: camera.up.extend(camera.lens.y),
        forward: camera.forward.extend(camera.lens.z),
        key: camera.key.extend(1.0),
        key_color: camera.key_color.extend(1.0),
        rim: camera.rim.extend(1.0),
        rim_color: camera.rim_color.extend(1.0),
        sound: Vec4::new(SOUND_SPEED, HISTORY_RATE, motion.waves.since, FLOOR_ECHO),
        blend: Vec4::new(keep, 0.0, 0.0, 0.0),
        travel: std::array::from_fn(|d| Vec4::new(travel[d].x, travel[d].y, 0.0, 0.0)),
        dwell: std::array::from_fn(|d| Vec4::new(dwell[d][0], dwell[d][1], dwell[d][2], 0.0)),
        sources: Field::sources(),
        shapes: Field::shapes(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{DECON_BANDS, Frame, WAVEFORM_SAMPLES};
    use crate::gpu::testing::{check_shader, test_device};

    #[test]
    fn every_shader_is_valid() {
        for (name, source) in [
            ("scene", SCENE),
            ("blur", BLUR),
            ("air", AIR),
            ("resolve", RESOLVE),
            ("grade", GRADE),
        ] {
            check_shader(name, source);
        }
    }

    /// Runs the real shaders, where there is a GPU to run them on.
    #[test]
    fn draws_the_speaker_lit_and_the_room_dark_while_it_plays() {
        let Some((device, queue)) = test_device() else {
            return;
        };
        let [width, height] = [320_u32, 200];
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut gpu = Gpu::new(&device, &queue, format, Quality { particles: 60_000 });
        gpu.resize(&device, width, height);
        let picture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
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
        for step in 0..120 {
            if step == 60 {
                motion.set_look(1, false);
            }
            let mut frame = Frame {
                playing: true,
                ..Frame::default()
            };
            for band in 0..DECON_BANDS {
                for i in 0..WAVEFORM_SAMPLES {
                    let kick = if step % 30 < 6 { 0.5 } else { 0.05 };
                    frame.band_waves[band][i] = kick * (i as f32 * 0.07 * (band + 1) as f32).sin();
                    frame.waveform[i] += frame.band_waves[band][i];
                }
            }
            motion.update(1.0 / 60.0, &frame);
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            gpu.render(&queue, &mut encoder, &target, &motion, 1.0 / 60.0);
            queue.submit([encoder.finish()]);
        }

        let row = (width * 4).next_multiple_of(256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            picture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            picture.size(),
        );
        queue.submit([encoder.finish()]);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, Result::unwrap);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = buffer.slice(..).get_mapped_range().unwrap().to_vec();
        let pixel = |x: u32, y: u32| {
            let i = (y * row + x * 4) as usize;
            u32::from(bytes[i]) + u32::from(bytes[i + 1]) + u32::from(bytes[i + 2])
        };
        let all = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        let lit = all.clone().filter(|&(x, y)| pixel(x, y) > 60).count();
        let dark = all.filter(|&(x, y)| pixel(x, y) < 30).count();
        let total = (width * height) as usize;
        assert!(lit > total / 50, "only {lit} of {total} pixels are lit");
        assert!(dark > total / 4, "only {dark} of {total} pixels are dark");
    }
}
