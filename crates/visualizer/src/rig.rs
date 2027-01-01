//! The shared kit for visualizers that draw light in HDR: what WebGL's
//! `HdrStage` was to the page's visualizers, so that they port across shader
//! by shader.
//!
//! A scene draws its light into the rig's picture, with full-screen passes
//! and with particles that each add a soft dot of light. The rig then blooms
//! the picture, and the scene's grade turns picture and bloom into the
//! frame. Shaders are joined in this order:
//!
//! - every one starts with `screen.wgsl` and `rig.wgsl` (group 0: seeds,
//!   noise, samplers, the picture's size and the clock; helpers);
//! - then the scene's own WGSL, whose values are group 1;
//! - particles end with `dots_place.wgsl`, which runs the scene's `place`
//!   once per particle and frame;
//! - a grade adds `film.wgsl` before the scene's, for the picture and bloom
//!   in group 2 and the film look.
//!
//! What one pass reads from another, such as a fog drawn at low resolution,
//! goes in group 3, with a layout the scene makes.

use encase::ShaderType;
use wgpu::util::DeviceExt;

use crate::gpu::{self, HDR, Vec2, shader};
use crate::noise::{NOISE_SIZE, noise};

pub const RIG: &str = shader!("shaders/screen.wgsl", "shaders/rig.wgsl");
const PLACE: &str = shader!("shaders/dots_place.wgsl");
const DRAW: &str = shader!(
    "shaders/screen.wgsl",
    "shaders/rig.wgsl",
    "shaders/dots.wgsl"
);
const FILM: &str = shader!("shaders/film.wgsl");
const BLOOM: &str = shader!(
    "shaders/screen.wgsl",
    "shaders/rig.wgsl",
    "shaders/rig_bloom.wgsl"
);

/// The WGSL of a grade pass: the rig, the film look, and the scene's `source`.
pub(crate) fn grade_source(scene: &str) -> String {
    format!("{RIG}\n{FILM}\n{scene}")
}

/// The WGSL of a full-screen light pass: the rig and the scene's `source`.
pub(crate) fn light_source(scene: &str) -> String {
    format!("{RIG}\n{scene}")
}

/// The most particles one layer may draw.
pub const MAX_PARTICLES: u32 = 150_000;
/// How much each bloom level adds, from a tight glow to the widest haze.
const BLOOM_SHARES: [f32; 6] = [0.16, 0.13, 0.10, 0.08, 0.06, 0.05];
const LEVELS: usize = BLOOM_SHARES.len();
/// Bytes the GPU keeps per placed particle.
const PLACED_SIZE: u64 = 32;

#[derive(ShaderType)]
struct Globals {
    resolution: Vec2,
    time: f32,
    dt: f32,
    headroom: f32,
}

#[derive(ShaderType)]
struct BloomStep {
    texel: Vec2,
    first: f32,
    share: f32,
    wider_share: f32,
}

/// What a frame draws into, and the bloom built from it.
#[derive(Debug)]
pub struct Rig {
    shared_layout: wgpu::BindGroupLayout,
    shared: wgpu::BindGroup,
    globals: wgpu::Buffer,
    developed_layout: wgpu::BindGroupLayout,
    step_layout: wgpu::BindGroupLayout,
    placing_layout: wgpu::BindGroupLayout,
    placed_layout: wgpu::BindGroupLayout,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    draw_dots: wgpu::RenderPipeline,
    sized: Option<Sized>,
    headroom: f32,
}

/// Everything that depends on the picture's size.
#[derive(Debug)]
struct Sized {
    size: (u32, u32),
    picture: wgpu::TextureView,
    developed: wgpu::BindGroup,
    /// In the order they run: the levels going down, then going up.
    steps: Vec<(wgpu::TextureView, wgpu::BindGroup)>,
}

/// A layer of particles: where its scene's `place` puts them each frame.
#[derive(Debug)]
pub struct Dots {
    kernel: wgpu::ComputePipeline,
    placing: wgpu::BindGroup,
    placed: wgpu::BindGroup,
    /// How many particles the layer places and draws now.
    count: u32,
    /// How many its memory holds, which is what it was made with.
    capacity: u32,
}

impl Dots {
    /// Places and draws only the first `count` particles, from 1 up to the
    /// layer's capacity as `dots` asserts. A scene draws fewer this way when
    /// the computer is busy, and lights each remaining particle more.
    /// Taking the first ones thins the layer evenly only because every
    /// particle's seed is drawn independently of its index (`seeds` below),
    /// so keep any structure out of how `place` uses `index`.
    pub fn set_shown(&mut self, count: u32) {
        self.count = count.clamp(1, self.capacity);
    }

    /// How many particles it places and draws now.
    pub const fn count(&self) -> u32 {
        self.count
    }

    /// How many particles it can place and draw.
    pub const fn capacity(&self) -> u32 {
        self.capacity
    }
}

impl Rig {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let storage = |read_only| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let shared_layout = layout(
            "rig",
            &[
                entry(0, storage(true)),
                entry(1, texture_type(wgpu::TextureViewDimension::D3)),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    3,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(4, uniform_type()),
            ],
        );
        let developed_layout = layout(
            "developed",
            &[
                entry(0, texture_type(wgpu::TextureViewDimension::D2)),
                entry(1, texture_type(wgpu::TextureViewDimension::D2)),
            ],
        );
        let step_layout = layout(
            "bloom step",
            &[
                entry(0, texture_type(wgpu::TextureViewDimension::D2)),
                entry(1, texture_type(wgpu::TextureViewDimension::D2)),
                entry(2, uniform_type()),
            ],
        );
        // Writable storage can't be seen by vertex shaders, so it gets its
        // own entry.
        let placing_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("placing"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: storage(false),
                count: None,
            }],
        });
        let placed_layout = layout("placed", &[entry(0, storage(true))]);

        let globals = gpu::uniform_buffer::<Globals>(device, "rig globals");
        let seeds = seeds(device);
        let noise = noise_volume(device, queue);
        let sampler = |label, address| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: address,
                address_mode_v: address,
                address_mode_w: address,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            })
        };
        let repeat = sampler("smooth repeat", wgpu::AddressMode::Repeat);
        let clamp = sampler("smooth clamp", wgpu::AddressMode::ClampToEdge);
        let shared = gpu::bind(
            device,
            &shared_layout,
            0,
            &[
                seeds.as_entire_binding(),
                wgpu::BindingResource::TextureView(&noise),
                wgpu::BindingResource::Sampler(&repeat),
                wgpu::BindingResource::Sampler(&clamp),
                globals.as_entire_binding(),
            ],
        );

        let bloom_layout = pipeline_layout(device, &[Some(&shared_layout), Some(&step_layout)]);
        let bloom = gpu::module(device, "bloom", BLOOM);
        let down = screen_pipeline(device, &bloom_layout, "bloom down", &bloom, "down", HDR);
        let up = screen_pipeline(device, &bloom_layout, "bloom up", &bloom, "up", HDR);
        let draw_dots = dots_pipeline(
            device,
            &pipeline_layout(device, &[Some(&shared_layout), Some(&placed_layout)]),
        );
        Self {
            shared_layout,
            shared,
            globals,
            developed_layout,
            step_layout,
            placing_layout,
            placed_layout,
            down,
            up,
            draw_dots,
            sized: None,
            headroom: 1.0,
        }
    }

    /// The groups a pass sees: the rig's, the scene's, the picture and
    /// bloom for a grade (group 2), and what the pass reads from another
    /// (group 3). A pass that reads another's output without being a grade
    /// leaves group 2 unused, and sets no bind group there.
    fn layout(
        &self,
        device: &wgpu::Device,
        scene: &wgpu::BindGroupLayout,
        grade: bool,
        inputs: Option<&wgpu::BindGroupLayout>,
    ) -> wgpu::PipelineLayout {
        let mut groups = vec![Some(&self.shared_layout), Some(scene)];
        if grade || inputs.is_some() {
            groups.push(grade.then_some(&self.developed_layout));
        }
        if inputs.is_some() {
            groups.push(inputs);
        }
        pipeline_layout(device, &groups)
    }

    /// A layer of `count` particles. `source` declares the scene's group 1
    /// and `fn place(seed: vec4f, index: u32) -> Point`.
    pub fn dots(
        &self,
        device: &wgpu::Device,
        scene: &wgpu::BindGroupLayout,
        label: &str,
        source: &str,
        count: u32,
    ) -> Dots {
        assert!(
            (1..=MAX_PARTICLES).contains(&count),
            "{label}: {count} particles, where 1 to {MAX_PARTICLES} fit"
        );
        let module = gpu::module(device, label, &format!("{RIG}\n{source}\n{PLACE}"));
        let kernel = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout(
                device,
                &[
                    Some(&self.shared_layout),
                    Some(scene),
                    Some(&self.placing_layout),
                ],
            )),
            module: &module,
            entry_point: Some("place_dots"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: u64::from(count) * PLACED_SIZE,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        Dots {
            kernel,
            placing: gpu::bind(
                device,
                &self.placing_layout,
                0,
                &[buffer.as_entire_binding()],
            ),
            placed: gpu::bind(
                device,
                &self.placed_layout,
                0,
                &[buffer.as_entire_binding()],
            ),
            count,
            capacity: count,
        }
    }

    /// A full-screen pass with fragment shader `entry`, drawing light into
    /// an HDR target. `source` declares the scene's group 1, and group 3 if
    /// `inputs` is given.
    pub fn light(
        &self,
        device: &wgpu::Device,
        scene: &wgpu::BindGroupLayout,
        inputs: Option<&wgpu::BindGroupLayout>,
        label: &str,
        source: &str,
        entry: &str,
    ) -> wgpu::RenderPipeline {
        let module = gpu::module(device, label, &light_source(source));
        let layout = self.layout(device, scene, false, inputs);
        screen_pipeline(device, &layout, label, &module, entry, HDR)
    }

    /// The scene's grade: fragment shader `entry` reads the picture and its
    /// bloom (`film.wgsl`) and writes the frame in `format`.
    pub fn grade(
        &self,
        device: &wgpu::Device,
        scene: &wgpu::BindGroupLayout,
        inputs: Option<&wgpu::BindGroupLayout>,
        source: &str,
        entry: &str,
        format: wgpu::TextureFormat,
    ) -> wgpu::RenderPipeline {
        let module = gpu::module(device, "grade", &grade_source(source));
        let layout = self.layout(device, scene, true, inputs);
        screen_pipeline(device, &layout, "grade", &module, entry, format)
    }

    /// Lets go of the picture until the next `resize`.
    pub fn rest(&mut self) {
        self.sized = None;
    }

    /// Makes the picture `width` × `height` pixels.
    pub fn resize(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, width: u32, height: u32) {
        let size = (width.max(2), height.max(2));
        if self.sized.as_ref().is_some_and(|sized| sized.size == size) {
            return;
        }
        let picture = target(device, "picture", size.0, size.1);
        // Each level half the one above, rounded, as WebGL sized them.
        let level = |i: i32| {
            let scale = 0.5_f64.powi(i + 1);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let side = |length: u32| ((f64::from(length) * scale).round() as u32).max(2);
            (side(size.0), side(size.1))
        };
        let levels = |count: i32, label| -> Vec<_> {
            (0..count)
                .map(|i| {
                    let (w, h) = level(i);
                    (target(device, label, w, h), (w, h))
                })
                .collect()
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let (down, up) = (
            levels(LEVELS as i32, "bloom down"),
            levels(LEVELS as i32 - 1, "bloom up"),
        );
        let step = |source: &wgpu::TextureView, wider: &wgpu::TextureView, values: &BloomStep| {
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("bloom step"),
                contents: &uniform_bytes(values),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            gpu::bind(
                device,
                &self.step_layout,
                0,
                &[
                    wgpu::BindingResource::TextureView(source),
                    wgpu::BindingResource::TextureView(wider),
                    buffer.as_entire_binding(),
                ],
            )
        };
        #[allow(clippy::cast_precision_loss)]
        let texel = |(w, h): (u32, u32)| Vec2::new(1.0 / w as f32, 1.0 / h as f32);
        let mut steps = Vec::new();
        for (i, (view, _)) in down.iter().enumerate() {
            let (source, source_size) = if i == 0 {
                (&picture, size)
            } else {
                (&down[i - 1].0, down[i - 1].1)
            };
            let values = BloomStep {
                texel: texel(source_size),
                first: if i == 0 { 1.0 } else { 0.0 },
                share: 0.0,
                wider_share: 0.0,
            };
            steps.push((view.clone(), step(source, source, &values)));
        }
        for i in (0..up.len()).rev() {
            let widest = i == up.len() - 1;
            let (wider, wider_size) = if widest { &down[i + 1] } else { &up[i + 1] };
            let values = BloomStep {
                texel: texel(*wider_size),
                first: 0.0,
                share: BLOOM_SHARES[i],
                wider_share: if widest { BLOOM_SHARES[i + 1] } else { 1.0 },
            };
            steps.push((up[i].0.clone(), step(&down[i].0, wider, &values)));
        }
        let developed = gpu::bind(
            device,
            &self.developed_layout,
            0,
            &[
                wgpu::BindingResource::TextureView(&picture),
                wgpu::BindingResource::TextureView(&up[0].0),
            ],
        );
        self.sized = Some(Sized {
            size,
            picture,
            developed,
            steps,
        });
        // The new size reaches the shaders at once, whatever the scene does
        // next.
        self.set_time(queue, 0.0, 0.0);
    }

    /// The picture's size in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.sized.as_ref().map_or((2, 2), |sized| sized.size)
    }

    /// How far past SDR white the grade may go, from the next `set_time` on.
    pub fn set_headroom(&mut self, headroom: f32) {
        self.headroom = headroom;
    }

    /// Sets the clock for this frame, in seconds: the time and the time
    /// since the last frame.
    pub fn set_time(&self, queue: &wgpu::Queue, time: f32, dt: f32) {
        let (width, height) = self.size();
        #[allow(clippy::cast_precision_loss)]
        let resolution = Vec2::new(width as f32, height as f32);
        gpu::write_uniform(
            queue,
            &self.globals,
            &Globals {
                resolution,
                time,
                dt,
                headroom: self.headroom,
            },
        );
    }

    /// The rig's own resources, for group 0 of every pass.
    pub fn shared(&self) -> &wgpu::BindGroup {
        &self.shared
    }

    /// Places `layers` of particles, each with its scene's values. Call it
    /// before drawing them.
    pub fn place(&self, encoder: &mut wgpu::CommandEncoder, layers: &[(&Dots, &wgpu::BindGroup)]) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("place particles"),
            timestamp_writes: crate::probe::compute("place particles"),
        });
        pass.set_bind_group(0, &self.shared, &[]);
        for (dots, scene) in layers {
            pass.set_pipeline(&dots.kernel);
            pass.set_bind_group(1, *scene, &[]);
            pass.set_bind_group(2, &dots.placing, &[]);
            pass.dispatch_workgroups(dots.count.div_ceil(64), 1, 1);
        }
    }

    /// Starts drawing into the picture, cleared to black, with group 0 set.
    pub fn draw<'a>(&self, encoder: &'a mut wgpu::CommandEncoder) -> wgpu::RenderPass<'a> {
        let mut pass = begin(encoder, "picture", &self.sized().picture);
        pass.set_bind_group(0, &self.shared, &[]);
        pass
    }

    /// Adds placed particles to the picture. Set group 1 again afterward.
    pub fn draw_dots(&self, pass: &mut wgpu::RenderPass<'_>, dots: &Dots) {
        pass.set_pipeline(&self.draw_dots);
        pass.set_bind_group(0, &self.shared, &[]);
        pass.set_bind_group(1, &dots.placed, &[]);
        pass.draw(0..4, 0..dots.count);
    }

    /// Spreads the picture's light into its bloom.
    pub fn bloom(&self, encoder: &mut wgpu::CommandEncoder) {
        for (i, (view, bind)) in self.sized().steps.iter().enumerate() {
            let mut pass = begin(encoder, "bloom", view);
            pass.set_pipeline(if i < LEVELS { &self.down } else { &self.up });
            pass.set_bind_group(0, &self.shared, &[]);
            pass.set_bind_group(1, bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// The picture and its bloom, for group 2 of the grade.
    pub fn developed(&self) -> &wgpu::BindGroup {
        &self.sized().developed
    }

    fn sized(&self) -> &Sized {
        self.sized.as_ref().expect("resize the rig before drawing")
    }
}

/// An HDR picture to draw into and read from.
pub fn target(device: &wgpu::Device, label: &str, width: u32, height: u32) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// A render pass into `view`, cleared to black.
pub fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &str,
    view: &wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    encoder
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
        .forget_lifetime()
}

/// A bind group layout entry every shader stage sees.
pub fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    }
}

pub fn storage_type() -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only: true },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

pub fn uniform_type() -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

pub fn texture_type(view_dimension: wgpu::TextureViewDimension) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension,
        multisampled: false,
    }
}

fn pipeline_layout(
    device: &wgpu::Device,
    groups: &[Option<&wgpu::BindGroupLayout>],
) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("rig"),
        bind_group_layouts: groups,
        immediate_size: 0,
    })
}

fn uniform_bytes<T: ShaderType + encase::ShaderSize + encase::internal::WriteInto>(
    value: &T,
) -> Vec<u8> {
    let mut bytes = encase::UniformBuffer::new(Vec::new());
    bytes.write(value).expect("uniform fits in Vec");
    bytes.into_inner()
}

fn screen_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    label: &str,
    module: &wgpu::ShaderModule,
    entry: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("corners"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Draws placed particles of every scene, each adding its light.
fn dots_pipeline(device: &wgpu::Device, layout: &wgpu::PipelineLayout) -> wgpu::RenderPipeline {
    let module = gpu::module(device, "dots", DRAW);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("dots"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("dots"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("speck"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: HDR,
                blend: Some(wgpu::BlendState::ADDITIVE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Four random numbers per particle, the same every time.
fn seeds(device: &wgpu::Device) -> wgpu::Buffer {
    let mut random = crate::hits::Random::default();
    let values: Vec<f32> = (0..MAX_PARTICLES * 4).map(|_| random.next()).collect();
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("particle seeds"),
        contents: bytemuck::cast_slice(&values),
        usage: wgpu::BufferUsages::STORAGE,
    })
}

/// The shared tiling noise volume (`noise.rs`).
fn noise_volume(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    #[allow(clippy::cast_possible_truncation)]
    let side = NOISE_SIZE as u32;
    device
        .create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("noise"),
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
            wgpu::util::TextureDataOrder::LayerMajor,
            &noise(),
        )
        .create_view(&wgpu::TextureViewDescriptor::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::testing::{check_shader, test_device};

    const VALUES: &str = "@group(1) @binding(0) var<uniform> scene: vec4f;";
    /// One particle where the scene puts it, as bright as it asks.
    const PLACE_ONE: &str = "
        fn place(seed: vec4f, index: u32) -> Point {
          if (index > 0u) { return hidden(); }
          return Point(scene.yz, 6.0, vec3f(scene.x), 0.0);
        }
    ";
    const FINISH: &str = "
        @fragment
        fn finish(corner: Corner) -> @location(0) vec4f {
          let at = corner.at;
          return vec4f(develop(picture_at(at) + bloom_at(at), corner.place.xy), 1.0);
        }
    ";

    #[test]
    fn shaders_are_valid() {
        check_shader("place", &format!("{RIG}\n{VALUES}\n{PLACE_ONE}\n{PLACE}"));
        check_shader("dots", DRAW);
        check_shader("bloom", BLOOM);
        check_shader("grade", &format!("{RIG}\n{FILM}\n{VALUES}\n{FINISH}"));
    }

    /// Draws one particle at `at` in clip space through the whole rig, and
    /// returns the frame's red channel, top row first.
    fn draw_one(width: u32, height: u32, at: [f32; 2]) -> Option<Vec<u8>> {
        let (device, queue) = test_device()?;
        let mut rig = Rig::new(&device, &queue);
        rig.resize(&device, &queue, width, height);
        rig.set_time(&queue, 1.0, 1.0 / 60.0);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[entry(0, uniform_type())],
        });
        let values = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&[40.0_f32, at[0], at[1], 0.0]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let values = gpu::bind(&device, &layout, 0, &[values.as_entire_binding()]);
        let dots = rig.dots(
            &device,
            &layout,
            "dot",
            &format!("{VALUES}\n{PLACE_ONE}"),
            4,
        );
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let grade = rig.grade(
            &device,
            &layout,
            None,
            &format!("{VALUES}\n{FINISH}"),
            "finish",
            format,
        );
        let frame = device.create_texture(&wgpu::TextureDescriptor {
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
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        rig.place(&mut encoder, &[(&dots, &values)]);
        {
            let mut pass = rig.draw(&mut encoder);
            rig.draw_dots(&mut pass, &dots);
        }
        rig.bloom(&mut encoder);
        {
            let view = frame.create_view(&wgpu::TextureViewDescriptor::default());
            let mut pass = begin(&mut encoder, "frame", &view);
            pass.set_pipeline(&grade);
            pass.set_bind_group(0, rig.shared(), &[]);
            pass.set_bind_group(1, &values, &[]);
            pass.set_bind_group(2, rig.developed(), &[]);
            pass.draw(0..3, 0..1);
        }
        let row = (width * 4).next_multiple_of(256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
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
        queue.submit([encoder.finish()]);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, Result::unwrap);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = buffer.slice(..).get_mapped_range().unwrap().to_vec();
        Some(
            (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .map(|(x, y)| bytes[(y * row + x * 4) as usize])
                .collect(),
        )
    }

    #[test]
    fn a_particle_glows_through_the_bloom() {
        // An odd size, so the bloom's levels round.
        let (width, height) = (161, 117);
        let Some(red) = draw_one(width, height, [0.0, 0.5]) else {
            return;
        };
        let at = |x: u32, y: u32| red[(y * width + x) as usize];
        // Half way up from the middle: a quarter of the height from the top.
        let (x, y) = (width / 2, height / 4);
        let brightest = (0..height).max_by_key(|&y| at(x, y)).unwrap_or(0);
        assert!(
            brightest.abs_diff(y) <= 1,
            "the particle lands on row {brightest}, not {y}"
        );
        assert!(at(x, y) > 200, "the particle shows {}", at(x, y));
        // Well outside the dot, only bloom can have lit it.
        let haze = at(x + 12, y);
        assert!(haze > 15 && haze < at(x, y), "the bloom shows {haze}");
        let mirrored = at(x + 12, height - 1 - y);
        assert!(
            mirrored < haze,
            "the bloom lands below the middle: {mirrored}"
        );
    }
}
