//! The shared kit for visualizers that draw light in HDR: what WebGL's
//! `HdrStage` was to the page's visualizers, so that they port across shader
//! by shader.
//!
//! A scene draws its light into the rig's picture, with full-screen passes
//! and with particles that each add a soft dot of light. The rig then blooms
//! the picture, and the scene's grade turns picture and bloom into the
//! frame. Shaders join these files in order:
//!
//! - every one starts with `rig.wgsl` (group 0: seeds, noise, samplers, the
//!   picture's size and the clock; helpers; the `screen` vertex shader);
//! - then the scene's own WGSL (group 1);
//! - particles end with `dots.wgsl`, which calls the scene's `place`;
//! - a grade adds `film.wgsl` before the scene's, for the picture and bloom
//!   in group 2 and the film look.

use encase::ShaderType;
use wgpu::util::DeviceExt;

use crate::gpu::{self, HDR, Vec2, shader};

pub const RIG: &str = shader!("shaders/rig.wgsl");
pub const DOTS: &str = shader!("shaders/dots.wgsl");
pub const FILM: &str = shader!("shaders/film.wgsl");
const BLOOM: &str = shader!("shaders/rig.wgsl", "shaders/rig_bloom.wgsl");

/// The most particles any one layer may draw.
pub const MAX_PARTICLES: u32 = 150_000;
/// Samples per side of the tiling noise volume.
const NOISE_SIZE: u32 = 64;
/// How much each bloom level adds, from a tight glow to the widest haze.
const BLOOM_SHARES: [f32; 6] = [0.16, 0.13, 0.10, 0.08, 0.06, 0.05];

#[derive(ShaderType)]
struct Globals {
    resolution: Vec2,
    time: f32,
    frame: f32,
}

#[derive(ShaderType)]
struct Step {
    texel: Vec2,
    first: f32,
    share: f32,
    wider_share: f32,
}

/// What a frame drew into, and the bloom built from it.
#[derive(Debug)]
pub struct Rig {
    shared_layout: wgpu::BindGroupLayout,
    shared: wgpu::BindGroup,
    globals: wgpu::Buffer,
    developed_layout: wgpu::BindGroupLayout,
    step_layout: wgpu::BindGroupLayout,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    sized: Option<Sized>,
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

impl Rig {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let shared_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rig"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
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
        });
        let globals = gpu::uniform_buffer::<Globals>(device, "rig globals");
        let seeds = seeds(device, queue);
        let noise = noise(device, queue);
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
        let developed_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("developed"),
            entries: &[
                entry(0, texture_type(wgpu::TextureViewDimension::D2)),
                entry(1, texture_type(wgpu::TextureViewDimension::D2)),
            ],
        });
        let step_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom step"),
            entries: &[
                entry(0, texture_type(wgpu::TextureViewDimension::D2)),
                entry(1, texture_type(wgpu::TextureViewDimension::D2)),
                entry(2, uniform_type()),
            ],
        });
        let mut rig = Self {
            shared_layout,
            shared,
            globals,
            developed_layout,
            step_layout,
            // Replaced just below, once the layouts exist.
            down: placeholder(device),
            up: placeholder(device),
            sized: None,
        };
        let layout = rig.layout(device, Some(&rig.step_layout), false);
        rig.down = screen_pipeline(device, &layout, "bloom down", BLOOM, "down", HDR, None);
        rig.up = screen_pipeline(device, &layout, "bloom up", BLOOM, "up", HDR, None);
        rig
    }

    /// A pipeline layout: the rig's group, the scene's own if it has one,
    /// and for a grade, the picture and bloom.
    pub fn layout(
        &self,
        device: &wgpu::Device,
        scene: Option<&wgpu::BindGroupLayout>,
        grade: bool,
    ) -> wgpu::PipelineLayout {
        let empty = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("no scene values"),
            entries: &[],
        });
        let mut groups = vec![&self.shared_layout, scene.unwrap_or(&empty)];
        if grade {
            groups.push(&self.developed_layout);
        }
        let groups: Vec<_> = groups.into_iter().map(Some).collect();
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rig"),
            bind_group_layouts: &groups,
            immediate_size: 0,
        })
    }

    /// A layer of particles. `source` defines the scene's group 1 and
    /// `fn place(seed: vec4f, index: u32) -> Point`.
    pub fn dots(
        &self,
        device: &wgpu::Device,
        scene: &wgpu::BindGroupLayout,
        label: &str,
        source: &str,
    ) -> wgpu::RenderPipeline {
        let source = format!("{RIG}\n{source}\n{DOTS}");
        let module = gpu::module(device, label, &source);
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&self.layout(device, Some(scene), false)),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("dots"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("glow"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR,
                    blend: Some(ADD),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    /// A full-screen pass with fragment shader `entry`, drawing light into
    /// an HDR target. `source` defines the scene's group 1.
    pub fn light(
        &self,
        device: &wgpu::Device,
        scene: &wgpu::BindGroupLayout,
        label: &str,
        source: &str,
        entry: &str,
    ) -> wgpu::RenderPipeline {
        let source = format!("{RIG}\n{source}");
        let layout = self.layout(device, Some(scene), false);
        screen_pipeline(device, &layout, label, &source, entry, HDR, None)
    }

    /// The scene's grade: fragment shader `entry` reads the picture and its
    /// bloom (`film.wgsl`) and writes the frame in `format`.
    pub fn grade(
        &self,
        device: &wgpu::Device,
        scene: &wgpu::BindGroupLayout,
        source: &str,
        entry: &str,
        format: wgpu::TextureFormat,
    ) -> wgpu::RenderPipeline {
        let source = format!("{RIG}\n{FILM}\n{source}");
        let layout = self.layout(device, Some(scene), true);
        screen_pipeline(device, &layout, "grade", &source, entry, format, None)
    }

    /// Makes the picture `width` × `height` pixels.
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let size = (width.max(2), height.max(2));
        if self.sized.as_ref().is_some_and(|sized| sized.size == size) {
            return;
        }
        let picture = target(device, "picture", size.0, size.1);
        let level = |i: i32| {
            let scale = 0.5_f32.powi(i + 1);
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let side = |length: u32| ((length as f32 * scale).round() as u32).max(2);
            (side(size.0), side(size.1))
        };
        let down: Vec<_> = (0..6)
            .map(|i| {
                let (w, h) = level(i);
                (target(device, "bloom down", w, h), (w, h))
            })
            .collect();
        let up: Vec<_> = (0..5)
            .map(|i| {
                let (w, h) = level(i);
                (target(device, "bloom up", w, h), (w, h))
            })
            .collect();
        let step = |source: &wgpu::TextureView, wider: &wgpu::TextureView, values: &Step| {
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
        let texel = |(w, h): (u32, u32)| {
            #[allow(clippy::cast_precision_loss)]
            let texel = Vec2::new(1.0 / w as f32, 1.0 / h as f32);
            texel
        };
        let mut steps = Vec::new();
        for (i, (view, _)) in down.iter().enumerate() {
            let (source, source_size) = if i == 0 {
                (&picture, size)
            } else {
                (&down[i - 1].0, down[i - 1].1)
            };
            let values = Step {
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
            let values = Step {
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
    }

    /// The picture's size in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.sized.as_ref().map_or((2, 2), |sized| sized.size)
    }

    /// Sets the clock for this frame. `time` is in seconds.
    pub fn set_time(&self, queue: &wgpu::Queue, time: f32, frame: f32) {
        let (width, height) = self.size();
        #[allow(clippy::cast_precision_loss)]
        let resolution = Vec2::new(width as f32, height as f32);
        gpu::write_uniform(
            queue,
            &self.globals,
            &Globals {
                resolution,
                time,
                frame,
            },
        );
    }

    /// The rig's own resources, for group 0 of every pass.
    pub fn shared(&self) -> &wgpu::BindGroup {
        &self.shared
    }

    /// Starts drawing into the picture, cleared to black, with group 0 set.
    /// Call `resize` first.
    pub fn draw<'a>(&self, encoder: &'a mut wgpu::CommandEncoder) -> wgpu::RenderPass<'a> {
        let picture = &self
            .sized
            .as_ref()
            .expect("resize the rig before drawing")
            .picture;
        let mut pass = begin(encoder, "picture", picture);
        pass.set_bind_group(0, &self.shared, &[]);
        pass
    }

    /// Spreads the picture's light into its bloom.
    pub fn bloom(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(sized) = &self.sized else {
            return;
        };
        for (i, (view, bind)) in sized.steps.iter().enumerate() {
            let mut pass = begin(encoder, "bloom", view);
            pass.set_pipeline(if i < 6 { &self.down } else { &self.up });
            pass.set_bind_group(0, &self.shared, &[]);
            pass.set_bind_group(1, bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// The picture and its bloom, for group 2 of the grade.
    pub fn developed(&self) -> &wgpu::BindGroup {
        &self
            .sized
            .as_ref()
            .expect("resize the rig before grading")
            .developed
    }
}

/// Adds light to what is there.
pub const ADD: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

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
            // Copied out by the tests.
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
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

/// A bind group layout entry seen by both vertex and fragment shaders.
pub fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty,
        count: None,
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
    source: &str,
    entry: &str,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let module = gpu::module(device, label, source);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("screen"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// A do-nothing pipeline to fill a field until the real one can be built.
fn placeholder(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("placeholder"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    screen_pipeline(
        device,
        &layout,
        "placeholder",
        "@vertex fn screen() -> @builtin(position) vec4f { return vec4f(0.0); }\n\
         @fragment fn nothing() -> @location(0) vec4f { return vec4f(0.0); }",
        "nothing",
        HDR,
        None,
    )
}

/// Four random numbers per particle, the same every time.
fn seeds(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::Buffer {
    let mut random = Random(0x2545_f491);
    let values: Vec<f32> = (0..MAX_PARTICLES * 4).map(|_| random.next()).collect();
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("particle seeds"),
        size: (values.len() * 4) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&buffer, 0, bytemuck::cast_slice(&values));
    buffer
}

/// Four octaves of smooth value noise in one tiling volume, so shaders
/// fetch it once. The same every time.
fn noise(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let bytes = noise_bytes(&mut Random(0x9e37_79b9));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("noise"),
        size: wgpu::Extent3d {
            width: NOISE_SIZE,
            height: NOISE_SIZE,
            depth_or_array_layers: NOISE_SIZE,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(NOISE_SIZE),
            rows_per_image: Some(NOISE_SIZE),
        },
        texture.size(),
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn noise_bytes(random: &mut Random) -> Vec<u8> {
    let size = NOISE_SIZE as usize;
    let mut sum = vec![0.0_f32; size * size * size];
    let mut cells = 4;
    let mut weight = 1.0;
    while cells <= 32 {
        let lattice: Vec<f32> = (0..cells * cells * cells).map(|_| random.next()).collect();
        let corner = |x: usize, y: usize, z: usize| lattice[x + (y + z * cells) * cells];
        let axis: Vec<(usize, usize, f32)> = (0..size)
            .map(|i| {
                #[allow(clippy::cast_precision_loss)]
                let at = (i * cells) as f32 / size as f32;
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let cell = at.floor() as usize;
                #[allow(clippy::cast_precision_loss)]
                let t = at - cell as f32;
                (cell, (cell + 1) % cells, t * t * (3.0 - 2.0 * t))
            })
            .collect();
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let mut i = 0;
        for &(z0, z1, tz) in &axis {
            for &(y0, y1, ty) in &axis {
                for &(x0, x1, tx) in &axis {
                    let row = |y, z| lerp(corner(x0, y, z), corner(x1, y, z), tx);
                    let sheet = |z| lerp(row(y0, z), row(y1, z), ty);
                    sum[i] += weight * lerp(sheet(z0), sheet(z1), tz);
                    i += 1;
                }
            }
        }
        cells *= 2;
        weight *= 0.5;
    }
    let low = sum.iter().copied().fold(f32::INFINITY, f32::min);
    let high = sum.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    sum.iter()
        .map(|value| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let byte = ((value - low) / (high - low) * 255.0) as u8;
            byte
        })
        .collect()
}

/// xorshift: plenty for seeds and noise, and the same on every machine.
struct Random(u32);

impl Random {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        #[allow(clippy::cast_precision_loss)]
        let unit = (self.0 >> 8) as f32 / 16_777_216.0;
        unit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::testing::{check_shader, test_device};

    const VALUES: &str = "@group(1) @binding(0) var<uniform> brightness: vec4f;";
    /// One particle at the center, as bright as the scene asks.
    const PLACE: &str = "
        fn place(seed: vec4f, index: u32) -> Point {
          if (index > 0u) { return hidden(); }
          return Point(vec2f(0.0), 6.0, vec3f(brightness.x), 0.0);
        }
    ";
    const FINISH: &str = "
        @fragment
        fn finish(at: Screen) -> @location(0) vec4f {
          return vec4f(develop(picture_at(at.uv) + bloom_at(at.uv), at.place.xy), 1.0);
        }
    ";

    #[test]
    fn shaders_are_valid() {
        check_shader("dots", &format!("{RIG}\n{VALUES}\n{PLACE}\n{DOTS}"));
        check_shader("bloom", BLOOM);
        check_shader("grade", &format!("{RIG}\n{FILM}\n{VALUES}\n{FINISH}"));
    }

    #[test]
    fn noise_tiles_and_fills_its_range() {
        let bytes = noise_bytes(&mut Random(0x9e37_79b9));
        let size = NOISE_SIZE as usize;
        assert_eq!(bytes.len(), size * size * size);
        assert_eq!(bytes.iter().min(), Some(&0));
        assert_eq!(bytes.iter().max(), Some(&255));
        // Smooth across the wrap: the last column is close to the first.
        let jump = (0..size)
            .map(|row| bytes[row * size].abs_diff(bytes[row * size + size - 1]))
            .max()
            .unwrap_or(0);
        assert!(jump < 40, "noise jumps by {jump} where it wraps");
    }

    #[test]
    fn a_particle_glows_through_the_bloom() {
        let Some((device, queue)) = test_device() else {
            return;
        };
        let (width, height) = (160, 120);
        let mut rig = Rig::new(&device, &queue);
        rig.resize(&device, width, height);
        rig.set_time(&queue, 1.0, 1.0 / 60.0);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[entry(0, uniform_type())],
        });
        let brightness = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&[40.0_f32, 0.0, 0.0, 0.0]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let values = gpu::bind(&device, &layout, 0, &[brightness.as_entire_binding()]);
        let dots = rig.dots(&device, &layout, "dot", &format!("{VALUES}\n{PLACE}"));
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let grade = rig.grade(
            &device,
            &layout,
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
        {
            let mut pass = rig.draw(&mut encoder);
            pass.set_pipeline(&dots);
            pass.set_bind_group(1, &values, &[]);
            pass.draw(0..6, 0..4);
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
        let red = |x: u32, y: u32| bytes[(y * row + x * 4) as usize];
        let (cx, cy) = (width / 2, height / 2);
        assert!(red(cx, cy) > 200, "the particle shows {}", red(cx, cy));
        // Well outside the dot, only bloom can have lit it.
        let haze = red(cx + 20, cy);
        assert!(haze > 4 && haze < red(cx, cy), "the bloom shows {haze}");
        assert!(red(2, 2) < haze, "the corner shows {}", red(2, 2));
    }
}
