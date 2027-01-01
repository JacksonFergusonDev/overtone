//! Runs the Black Hole shaders: the gas, the particles, and the finished
//! picture.

use encase::ShaderType;
use wgpu::util::{BufferInitDescriptor, DeviceExt, TextureDataOrder};

use super::Quality;
use super::motion::{HATS, KICKS, Motion, RING_CELLS, SNARES};
use super::paths::{self, IMAGE_ANGLES, IMAGE_DEPTHS, NOISE_SIZE, RAY_ROWS, RAY_STEPS};
use crate::frame::{SPECTRUM_BINS, WAVEFORM_SAMPLES};
use crate::gpu::{
    Bloom, BloomPasses, HDR, Pass, Vec4, bind, module, shader, uniform_buffer, view, write_uniform,
};
use crate::pace::Level;

/// Most pixels on the picture's short side.
const PICTURE_SIDE: u32 = 2160;
/// Out of focus, a particle this far from the focus spreads by this share of
/// the short side.
const DEFOCUS: f32 = 0.0042;
/// Bytes of one placed particle, `Dot` in `common.wgsl`.
const DOT_BYTES: u64 = 32;
const SIGNALS: usize = WAVEFORM_SAMPLES * KICKS + RING_CELLS * 2 + SPECTRUM_BINS;

/// Matches `Params` in `shaders/common.wgsl`.
#[derive(ShaderType)]
struct Params {
    size: Vec4,
    time: Vec4,
    looks: Vec4,
    primary: Vec4,
    secondary: Vec4,
    axis: Vec4,
    mood: Vec4,
    glow: Vec4,
    drop: Vec4,
    waves: [Vec4; KICKS],
    flares: [Vec4; SNARES],
    glints: [Vec4; HATS],
    layers: [Vec4; LAYERS.len()],
}

const GAS: &str = shader!("shaders/common.wgsl", "shaders/gas.wgsl");
const DOTS: &str = shader!("shaders/common.wgsl", "shaders/dots.wgsl");
const PICTURE: &str = shader!(
    "shaders/common.wgsl",
    "../shaders/screen.wgsl",
    "shaders/picture.wgsl"
);
const GRADE: &str = shader!(
    "shaders/common.wgsl",
    "../shaders/screen.wgsl",
    "shaders/grade.wgsl"
);

/// Each layer of particles: the shader that places it, and how many it has
/// of the full count, as on the page.
const LAYERS: [(&str, f32); 5] = [
    ("place_motes", 110.0 / 344.0),
    ("place_jets", 60.0 / 344.0),
    ("place_flares", 45.0 / 344.0),
    ("place_shell", 120.0 / 344.0),
    ("place_dust", 9.0 / 344.0),
];
const FLARES: usize = 2;
const SHELL: usize = 3;

/// Everything sized to the picture.
#[derive(Debug)]
struct Picture {
    size: [u32; 2],
    gas_size: [u32; 2],
    gas: Pass,
    light: wgpu::TextureView,
    ring: wgpu::BindGroup,
    bloom: BloomPasses,
    grade: wgpu::BindGroup,
}

#[derive(Debug)]
pub struct Gpu {
    quality: Quality,
    level: Level,
    target: [u32; 2],
    frame: u32,
    params: wgpu::Buffer,
    signals: wgpu::Buffer,
    shared: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    gas_layout: wgpu::BindGroupLayout,
    picture_layout: wgpu::BindGroupLayout,
    grade_layout: wgpu::BindGroupLayout,
    gas: wgpu::ComputePipeline,
    ring: wgpu::RenderPipeline,
    /// Places each layer's particles, once each.
    layers: Vec<wgpu::ComputePipeline>,
    /// Draws the placed particles.
    points: wgpu::RenderPipeline,
    /// The placed particles, for writing and for drawing.
    dots: [wgpu::BindGroup; 2],
    bloom: Bloom,
    grade: wgpu::RenderPipeline,
    picture: Option<Picture>,
}

fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    seen_by(
        wgpu::ShaderStages::COMPUTE | wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
        binding,
        ty,
    )
}

fn seen_by(
    visibility: wgpu::ShaderStages,
    binding: u32,
    ty: wgpu::BindingType,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    }
}

fn sampled(dimension: wgpu::TextureViewDimension) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: dimension,
        multisampled: false,
    }
}

fn layout(
    device: &wgpu::Device,
    label: &str,
    entries: &[wgpu::BindGroupLayoutEntry],
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries,
    })
}

/// A table of values the GPU blends between, as half floats.
fn table(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    size: [usize; 2],
    values: &[f32],
) -> wgpu::TextureView {
    let bytes: Vec<u8> = values
        .iter()
        .flat_map(|&v| paths::half(v).to_le_bytes())
        .collect();
    upload(
        device,
        queue,
        label,
        [size[0], size[1], 1],
        wgpu::TextureFormat::R16Float,
        &bytes,
    )
}

fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    [width, height, depth]: [usize; 3],
    format: wgpu::TextureFormat,
    bytes: &[u8],
) -> wgpu::TextureView {
    let side = |n: usize| u32::try_from(n).unwrap_or(1);
    device
        .create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: side(width),
                    height: side(height),
                    depth_or_array_layers: side(depth),
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: if depth > 1 {
                    wgpu::TextureDimension::D3
                } else {
                    wgpu::TextureDimension::D2
                },
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            TextureDataOrder::LayerMajor,
            bytes,
        )
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn render_pipeline(
    device: &wgpu::Device,
    label: &str,
    layouts: &[Option<&wgpu::BindGroupLayout>],
    shader: &wgpu::ShaderModule,
    [vertex, fragment]: [&str; 2],
    target: wgpu::ColorTargetState,
    topology: wgpu::PrimitiveTopology,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: layouts,
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(target)],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Gpu {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: wgpu::TextureFormat,
        quality: Quality,
    ) -> Self {
        let quality = Quality {
            gas_side: quality.gas_side.clamp(64, 4096),
            particles: quality.particles.clamp(1_000, 4_000_000),
        };
        let params = uniform_buffer::<Params>(device, "black hole params");
        let signals = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("black hole signals"),
            contents: &[0; SIGNALS * 4],
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let linear = |address_mode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("black hole sampler"),
                address_mode_u: address_mode,
                address_mode_v: address_mode,
                address_mode_w: address_mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            })
        };
        let sampler = linear(wgpu::AddressMode::ClampToEdge);
        let wrap = linear(wgpu::AddressMode::Repeat);
        let light = paths::solve();
        let rays = table(device, queue, "rays", [RAY_STEPS, RAY_ROWS], &light.rays);
        let images = table(
            device,
            queue,
            "images",
            [IMAGE_ANGLES, IMAGE_DEPTHS],
            &light.images,
        );
        let noise = upload(
            device,
            queue,
            "noise",
            [NOISE_SIZE; 3],
            wgpu::TextureFormat::R8Unorm,
            &paths::noise(),
        );

        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let shared_layout = layout(
            device,
            "black hole",
            &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(2, sampled(wgpu::TextureViewDimension::D3)),
                entry(3, sampled(wgpu::TextureViewDimension::D2)),
                entry(4, sampled(wgpu::TextureViewDimension::D2)),
                entry(5, filtering),
                entry(6, filtering),
            ],
        );
        let shared = bind(
            device,
            &shared_layout,
            0,
            &[
                params.as_entire_binding(),
                signals.as_entire_binding(),
                view(&noise),
                view(&rays),
                view(&images),
                wgpu::BindingResource::Sampler(&sampler),
                wgpu::BindingResource::Sampler(&wrap),
            ],
        );
        let gas_layout = layout(
            device,
            "black hole gas",
            &[seen_by(
                wgpu::ShaderStages::COMPUTE,
                0,
                wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: HDR,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
            )],
        );
        let flat = sampled(wgpu::TextureViewDimension::D2);
        let picture_layout = layout(device, "black hole picture", &[entry(0, flat)]);
        let grade_layout = layout(
            device,
            "black hole grade",
            &[entry(0, flat), entry(1, flat)],
        );

        let gas = {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("black hole gas"),
                bind_group_layouts: &[Some(&shared_layout), Some(&gas_layout)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("black hole gas"),
                layout: Some(&layout),
                module: &module(device, "black hole gas", GAS),
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        };
        let picture = module(device, "black hole picture", PICTURE);
        let ring = render_pipeline(
            device,
            "black hole ring",
            &[Some(&shared_layout), Some(&picture_layout)],
            &picture,
            ["corners", "ring"],
            HDR.into(),
            wgpu::PrimitiveTopology::TriangleList,
        );
        let dots = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("black hole particles"),
            size: u64::from(quality.particles) * DOT_BYTES,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let storage = |read_only| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let placing_layout = layout(
            device,
            "black hole placing",
            &[seen_by(wgpu::ShaderStages::COMPUTE, 0, storage(false))],
        );
        let drawing_layout = layout(
            device,
            "black hole drawing",
            &[seen_by(wgpu::ShaderStages::VERTEX, 1, storage(true))],
        );
        let placing = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("black hole placing"),
            bind_group_layouts: &[Some(&shared_layout), Some(&placing_layout)],
            immediate_size: 0,
        });
        let placer = module(device, "black hole placing", DOTS);
        let layers = LAYERS
            .iter()
            .map(|(name, _)| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(name),
                    layout: Some(&placing),
                    module: &placer,
                    entry_point: Some(name),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    cache: None,
                })
            })
            .collect();
        let points = render_pipeline(
            device,
            "black hole particles",
            &[Some(&shared_layout), Some(&drawing_layout)],
            &picture,
            ["place", "speck"],
            wgpu::ColorTargetState {
                format: HDR,
                blend: Some(wgpu::BlendState::ADDITIVE),
                write_mask: wgpu::ColorWrites::ALL,
            },
            wgpu::PrimitiveTopology::TriangleStrip,
        );
        let dots = [
            bind(device, &placing_layout, 0, &[dots.as_entire_binding()]),
            bind(device, &drawing_layout, 1, &[dots.as_entire_binding()]),
        ];
        let grade = render_pipeline(
            device,
            "black hole grade",
            &[Some(&shared_layout), Some(&grade_layout)],
            &module(device, "black hole grade", GRADE),
            ["corners", "develop"],
            output.into(),
            wgpu::PrimitiveTopology::TriangleList,
        );
        Self {
            quality,
            level: Level::default(),
            target: [1; 2],
            frame: 0,
            params,
            signals,
            shared,
            sampler,
            gas_layout,
            picture_layout,
            grade_layout,
            gas,
            ring,
            layers,
            points,
            dots,
            bloom: Bloom::new(device),
            grade,
            picture: None,
        }
    }

    /// Lets go of the picture until the next `resize`.
    pub fn rest(&mut self) {
        self.picture = None;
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
        let gas_size = self.level.picture(size, self.gas_side());
        if self
            .picture
            .as_ref()
            .is_none_or(|p| p.size != size || p.gas_size != gas_size)
        {
            self.picture = Some(self.picture(device, size, gas_size));
        }
    }

    /// The most pixels along the gas's short side. It is soft, and the
    /// costliest part, so it shrinks with the detail as well as the picture.
    fn gas_side(&self) -> u32 {
        // A share of a side that fits in 32 bits, and never below 1.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let side = (self.quality.gas_side as f32 * self.level.detail.sqrt()).round() as u32;
        side.max(1)
    }

    fn picture(&self, device: &wgpu::Device, size: [u32; 2], gas_size: [u32; 2]) -> Picture {
        let texture = |label, [width, height]: [u32; 2], usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: HDR,
                    // Read back by the tests.
                    usage: usage
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let gas = texture(
            "black hole gas",
            gas_size,
            wgpu::TextureUsages::STORAGE_BINDING,
        );
        let picture = texture(
            "black hole picture",
            size,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let bloom = self.bloom.passes(
            device,
            &self.sampler,
            &[picture.clone(), picture.clone()],
            size,
        );
        Picture {
            gas: Pass {
                pipeline: self.gas.clone(),
                bindings: bind(device, &self.gas_layout, 0, &[view(&gas)]),
                groups: [gas_size[0].div_ceil(8), gas_size[1].div_ceil(8), 1],
            },
            ring: bind(device, &self.picture_layout, 0, &[view(&gas)]),
            grade: bind(
                device,
                &self.grade_layout,
                0,
                &[view(&picture), view(&bloom.glow)],
            ),
            bloom,
            light: picture,
            size,
            gas_size,
        }
    }

    /// Where each layer's particles start, and how many it draws now. A
    /// layer with nothing to show draws none.
    fn layers(&self, motion: &Motion) -> [[u32; 2]; LAYERS.len()] {
        let mut start = 0;
        let mut layer = 0;
        LAYERS.map(|(_, share)| {
            // At most 4 million, and a share of them.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let most = (self.quality.particles as f32 * share).floor() as u32;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let count = (most as f32 * self.level.detail.min(1.0)).round() as u32;
            let shown = match layer {
                FLARES => motion.flaring(),
                SHELL => motion.shell(),
                _ => true,
            };
            let placed = [start, if shown { count } else { 0 }];
            start += most;
            layer += 1;
            placed
        })
    }

    pub fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        motion: &Motion,
        dt: f32,
    ) {
        let Some(picture) = &self.picture else {
            return;
        };
        let layers = self.layers(motion);
        let mut params = params(motion, picture, self.level.detail, self.frame, dt, layers);
        params.drop.w = self.level.headroom;
        write_uniform(queue, &self.params, &params);
        queue.write_buffer(&self.signals, 0, bytemuck::cast_slice(&signals(motion)));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("black hole gas"),
                timestamp_writes: crate::probe::compute("black hole gas"),
            });
            pass.set_bind_group(0, &self.shared, &[]);
            pass.set_pipeline(&picture.gas.pipeline);
            pass.set_bind_group(1, &picture.gas.bindings, &[]);
            let [x, y, z] = picture.gas.groups;
            pass.dispatch_workgroups(x, y, z);
            pass.set_bind_group(1, &self.dots[0], &[]);
            for (pipeline, [_, count]) in self.layers.iter().zip(layers) {
                if count > 0 {
                    pass.set_pipeline(pipeline);
                    pass.dispatch_workgroups(count.div_ceil(64), 1, 1);
                }
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("black hole picture"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &picture.light,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, &self.shared, &[]);
            pass.set_pipeline(&self.ring);
            pass.set_bind_group(1, &picture.ring, &[]);
            pass.draw(0..3, 0..1);
            pass.set_pipeline(&self.points);
            pass.set_bind_group(1, &self.dots[1], &[]);
            for [start, count] in layers {
                if count > 0 {
                    pass.draw(0..4, start..start + count);
                }
            }
        }
        crate::probe::after(encoder, "black hole picture", &picture.light);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("black hole glow"),
                timestamp_writes: crate::probe::compute("black hole glow"),
            });
            for step in &picture.bloom.steps[0] {
                step.run(&mut pass);
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("black hole grade"),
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
            pass.set_bind_group(0, &self.shared, &[]);
            pass.set_bind_group(1, &picture.grade, &[]);
            pass.draw(0..3, 0..1);
        }
        crate::probe::after(encoder, "black hole grade", target);
        self.frame = self.frame.wrapping_add(1);
    }
}

/// The kicks' waveforms, the bass along the disk, and the spectrum, as
/// `signals` in `common.wgsl` reads them.
fn signals(motion: &Motion) -> Vec<f32> {
    let mut all = Vec::with_capacity(SIGNALS);
    for shape in &motion.shapes {
        all.extend_from_slice(shape);
    }
    all.extend_from_slice(&motion.rings);
    all.extend_from_slice(&motion.spectrum);
    all
}

/// Lays the motion out as `Params` in `common.wgsl`.
fn params(
    motion: &Motion,
    picture: &Picture,
    detail: f32,
    frame: u32,
    dt: f32,
    layers: [[u32; 2]; LAYERS.len()],
) -> Params {
    let [width, height] = picture.size.map(|side| side as f32);
    let [gas_width, gas_height] = picture.gas_size.map(|side| side as f32);
    // Fewer particles each shine brighter, so the picture keeps its light.
    let light = 1.0 / detail.max(0.05);
    Params {
        size: Vec4::new(width, height, gas_width, gas_height),
        time: Vec4::new(motion.time, dt, frame as f32, DEFOCUS),
        looks: motion.blend.weights.extend(motion.mids),
        // Only the page knows the vocals, from the track's stems.
        primary: motion.primary.extend(0.0),
        secondary: motion.secondary.extend(light),
        axis: motion.axis.extend(motion.flow),
        mood: Vec4::new(motion.infall, motion.zoom, motion.drive, motion.tension),
        glow: Vec4::new(motion.drain, motion.swell, motion.jet, motion.jet_age),
        drop: motion.drop.extend(0.0),
        waves: motion.waves,
        flares: motion.flares,
        glints: motion.glints,
        layers: layers.map(|[start, count]| Vec4::new(start as f32, count as f32, 0.0, 0.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::MusicEvents;
    use crate::frame::Frame;
    use crate::gpu::testing::{check_shader, test_device};
    use crate::levels::Levels;

    #[test]
    fn every_shader_is_valid() {
        for (name, source) in [
            ("gas", GAS),
            ("dots", DOTS),
            ("picture", PICTURE),
            ("grade", GRADE),
        ] {
            check_shader(name, source);
        }
    }

    /// Runs the real shaders, where there is a GPU to run them on.
    #[test]
    fn the_hole_stays_dark_and_the_disk_lit_through_hits_drops_and_changes_of_look() {
        let Some((device, queue)) = test_device() else {
            return;
        };
        let [width, height] = [320_u32, 200];
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut gpu = Gpu::new(
            &device,
            &queue,
            format,
            Quality {
                gas_side: 160,
                particles: 40_000,
            },
        );
        gpu.resize(&device, width, height);
        gpu.set_level(
            &device,
            Level {
                detail: 0.5,
                ..Level::default()
            },
        );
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
        let mut events = MusicEvents::default();
        let mut levels = Levels::default();
        levels.bass = 0.6;
        levels.mids = 0.5;
        let mut frame = Frame {
            playing: true,
            ..Frame::default()
        };
        frame.waveform = std::array::from_fn(|i| (i as f32 * 0.3).sin());
        frame.spectrum = [0.5; SPECTRUM_BINS];
        for step in 0..240 {
            match step {
                30 => motion.set_look(1, false),
                120 => motion.set_look(2, false),
                _ => {}
            }
            events.drive = 0.8;
            events.dropped = step == 100;
            events.drop_strength = 1.0;
            events.drop_age = if step < 100 {
                99.0
            } else {
                (step - 100) as f32 / 60.0
            };
            events.kick.hit = step % 20 == 0;
            events.kick.strength = 1.0;
            events.snare.hit = step % 40 == 10;
            events.snare.strength = 1.0;
            events.hat.hit = step % 10 == 5;
            events.hat.strength = 1.0;
            events.downbeat = step % 80 == 0;
            motion.update(1.0 / 60.0, &events, &levels, &frame, None);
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
        let lit = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .filter(|&(x, y)| pixel(x, y) > 90)
            .count();
        assert!(lit > 2_000, "only {lit} of 64,000 pixels are lit");
        // The shadow in the middle stays near black, with the disk in front
        // of it at most crossing it as a thin band.
        let middle = (0..9)
            .map(|i| pixel(width / 2 - 4 + i, height / 2 - 8))
            .min()
            .unwrap_or(0);
        assert!(middle < 60, "the shadow shows {middle}");
    }
}
