//! What every visualizer needs to run its shaders.

use encase::{ShaderSize, ShaderType, UniformBuffer, internal::WriteInto};
pub use glam::{Vec2, Vec3, Vec4};

/// Light in a picture before it is graded for the screen.
pub const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const BLOOM_LEVELS: usize = 6;

/// Joins WGSL files into one shader, each path relative to the caller's file.
#[cfg(not(feature = "hot-reload"))]
macro_rules! shader {
    ($($file:literal),+) => {
        concat!($(include_str!($file), "\n"),+)
    };
}

/// With `hot-reload`, each file starts with a comment that says where it came
/// from, so `reload::apply` can read it from disk again. WGSL ignores it.
#[cfg(feature = "hot-reload")]
macro_rules! shader {
    ($($file:literal),+) => {
        concat!($("//@wgsl ", file!(), " ", $file, "\n", include_str!($file), "\n"),+)
    };
}
pub(crate) use shader;

pub const BLOOM: &str = shader!("shaders/bloom.wgsl");

/// A compute shader and the resources it runs on.
#[derive(Debug)]
pub struct Pass {
    pub pipeline: wgpu::ComputePipeline,
    pub bindings: wgpu::BindGroup,
    pub groups: [u32; 3],
}

impl Pass {
    /// A shader that fills a picture of `size`, 8×8 pixels at a time. Its
    /// resources take the slots from 0.
    pub fn flat(
        device: &wgpu::Device,
        pipeline: &wgpu::ComputePipeline,
        size: [u32; 2],
        resources: &[wgpu::BindingResource<'_>],
    ) -> Self {
        Self {
            bindings: bind(device, &pipeline.get_bind_group_layout(0), 0, resources),
            pipeline: pipeline.clone(),
            groups: [size[0].div_ceil(8), size[1].div_ceil(8), 1],
        }
    }

    pub fn run(&self, pass: &mut wgpu::ComputePass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bindings, &[]);
        let [x, y, z] = self.groups;
        pass.dispatch_workgroups(x, y, z);
    }
}

pub type Constants<'a> = &'a [(&'a str, f64)];

pub fn module(device: &wgpu::Device, label: &str, source: &str) -> wgpu::ShaderModule {
    #[cfg(feature = "hot-reload")]
    let source = &*crate::reload::apply(source);
    #[cfg(feature = "hot-reload")]
    crate::reload::explain(label, source);
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    })
}

pub fn kernel(
    device: &wgpu::Device,
    label: &str,
    source: &str,
    entry: &str,
    constants: Constants<'_>,
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: None,
        module: &module(device, label, source),
        entry_point: Some(entry),
        compilation_options: wgpu::PipelineCompilationOptions {
            constants,
            ..Default::default()
        },
        cache: None,
    })
}

/// Binds resources to a shader's slots, counted from `first`.
pub fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    first: u32,
    resources: &[wgpu::BindingResource<'_>],
) -> wgpu::BindGroup {
    let entries: Vec<_> = (first..)
        .zip(resources)
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &entries,
    })
}

/// Binds resources to the slots they name, for a shader that uses only some
/// of the slots it declares.
pub fn bind_at(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resources: &[(u32, wgpu::BindingResource<'_>)],
) -> wgpu::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: *binding,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &entries,
    })
}

pub fn buffer(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        // Read back by the tests.
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

/// A uniform buffer sized for `T` in WGSL's layout.
pub fn uniform_buffer<T: ShaderSize>(device: &wgpu::Device, label: &str) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: T::SHADER_SIZE.get(),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Writes `value` into `buffer` using WGSL's uniform layout.
pub fn write_uniform<T: ShaderType + ShaderSize + WriteInto>(
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
    value: &T,
) {
    let size = usize::try_from(T::SHADER_SIZE.get()).expect("uniform size fits in usize");
    let mut bytes = UniformBuffer::new(Vec::with_capacity(size));
    bytes.write(value).expect("uniform fits in Vec");
    queue.write_buffer(buffer, 0, bytes.as_ref());
}

pub fn texture(device: &wgpu::Device, label: &str, size: [u32; 3]) -> wgpu::TextureView {
    texture_of(device, label, size, HDR)
}

pub fn texture_of(
    device: &wgpu::Device,
    label: &str,
    size: [u32; 3],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    let [width, height, depth_or_array_layers] = size;
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: if depth_or_array_layers > 1 {
                wgpu::TextureDimension::D3
            } else {
                wgpu::TextureDimension::D2
            },
            format,
            // Read back by the tests.
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

pub fn view(texture: &wgpu::TextureView) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::TextureView(texture)
}

/// What an extended range surface is drawn in.
pub const HDR_OUTPUT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// How bright the brightest light gets there at most, against SDR white.
pub const MOST_HEADROOM: f32 = 2.0;

/// Develops the finished picture onto the screen, with a full-screen triangle.
pub fn grade_pipeline(
    device: &wgpu::Device,
    output: wgpu::TextureFormat,
    source: &str,
) -> wgpu::RenderPipeline {
    let module = module(device, "grade", source);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("grade"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("corners"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("develop"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(output.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// The shaders that spread a picture's light into a glow around it.
#[derive(Debug)]
pub struct Bloom {
    down: wgpu::ComputePipeline,
    up: wgpu::ComputePipeline,
}

/// The glow of two pictures that take turns being the newest.
#[derive(Debug)]
pub struct BloomPasses {
    /// Per picture, the halvings and then the widenings.
    pub steps: [Vec<Pass>; 2],
    pub glow: wgpu::TextureView,
}

/// The textures the bloom passes reuse while the full picture stays one size.
#[derive(Debug, Clone)]
pub struct BloomTextures {
    size: [u32; 2],
    levels: Vec<wgpu::TextureView>,
    widened: Vec<wgpu::TextureView>,
}

impl BloomTextures {
    pub fn new(device: &wgpu::Device, size: [u32; 2]) -> Self {
        let level_size = |level: usize| size.map(|side| (side >> (level + 1)).max(1));
        let flat = |label, [w, h]: [u32; 2]| texture(device, label, [w, h, 1]);
        Self {
            size,
            levels: (0..BLOOM_LEVELS)
                .map(|level| flat("bloom", level_size(level)))
                .collect(),
            // The smallest level has nothing wider to add, so it stays as it is.
            widened: (0..BLOOM_LEVELS - 1)
                .map(|level| flat("wide bloom", level_size(level)))
                .collect(),
        }
    }
}

impl Bloom {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            down: kernel(device, "bloom down", BLOOM, "down", &[]),
            up: kernel(device, "bloom up", BLOOM, "up", &[]),
        }
    }

    pub fn passes(
        &self,
        device: &wgpu::Device,
        sampler: &wgpu::Sampler,
        pictures: &[wgpu::TextureView; 2],
        size: [u32; 2],
    ) -> BloomPasses {
        self.passes_with(device, sampler, pictures, &BloomTextures::new(device, size))
    }

    pub fn passes_with(
        &self,
        device: &wgpu::Device,
        sampler: &wgpu::Sampler,
        pictures: &[wgpu::TextureView; 2],
        textures: &BloomTextures,
    ) -> BloomPasses {
        let level_size = |level: usize| textures.size.map(|side| (side >> (level + 1)).max(1));
        let filter = || wgpu::BindingResource::Sampler(sampler);
        let pass = |pipeline: &wgpu::ComputePipeline,
                    size: [u32; 2],
                    resources: &[wgpu::BindingResource<'_>]| {
            Pass::flat(device, pipeline, size, resources)
        };
        let BloomTextures {
            levels, widened, ..
        } = textures;
        let steps = [0, 1].map(|parity| {
            let down = (0..BLOOM_LEVELS).map(|level| {
                let source = level
                    .checked_sub(1)
                    .map_or(&pictures[parity], |i| &levels[i]);
                pass(
                    &self.down,
                    level_size(level),
                    &[view(source), filter(), view(&levels[level])],
                )
            });
            let up = (0..BLOOM_LEVELS - 1).rev().map(|level| {
                let wider = widened.get(level + 1).unwrap_or(&levels[level + 1]);
                pass(
                    &self.up,
                    level_size(level),
                    &[
                        view(&levels[level]),
                        filter(),
                        view(&widened[level]),
                        view(wider),
                    ],
                )
            });
            down.chain(up).collect()
        });
        BloomPasses {
            steps,
            glow: widened[0].clone(),
        }
    }
}

#[cfg(test)]
pub mod testing {
    /// Catches shader mistakes on machines without a GPU, such as CI.
    pub fn check_shader(name: &str, source: &str) {
        use wgpu::naga::{front::wgsl, valid};
        let module = wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
        valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
    }

    /// `None`, with a note, where there is no GPU to run shaders on.
    pub fn test_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        else {
            eprintln!("skipped: no GPU");
            return None;
        };
        let opened = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()));
        if opened.is_err() {
            eprintln!("skipped: the GPU can't run this visualizer");
        }
        opened.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURVE: &str = "
@group(0) @binding(0) var<storage, read_write> cells: array<vec4f>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let cell = cells[id.x];
  cells[id.x] = vec4f(agx(cell.rgb, cell.w), 0.0);
}";

    /// The film curve's answer to each light, given the display's headroom.
    fn developed(lights: &[[f32; 4]]) -> Option<Vec<[f32; 4]>> {
        use wgpu::util::DeviceExt;
        let (device, queue) = testing::test_device()?;
        let source = format!("{}\n{CURVE}", include_str!("shaders/screen.wgsl"));
        let pipeline = kernel(&device, "curve", &source, "main", &[]);
        let cells = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(lights),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        let answer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: cells.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let layout = pipeline.get_bind_group_layout(0);
        let bindings = bind(&device, &layout, 0, &[cells.as_entire_binding()]);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(u32::try_from(lights.len()).unwrap(), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&cells, 0, &answer, 0, None);
        queue.submit([encoder.finish()]);
        answer
            .slice(..)
            .map_async(wgpu::MapMode::Read, Result::unwrap);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = answer.slice(..).get_mapped_range().unwrap().to_vec();
        Some(bytemuck::pod_collect_to_vec(&bytes))
    }

    #[test]
    fn highlights_keep_their_color_within_the_headroom() {
        // An orange core, a dimmer one, and white, all brighter than 1.
        let lights = [[40.0, 8.0, 0.5], [4.0, 1.5, 0.2], [60.0, 60.0, 60.0]];
        let rooms = [1.0, 1.3, 2.0];
        let cells: Vec<_> = lights
            .iter()
            .flat_map(|&[r, g, b]| rooms.map(|room| [r, g, b, room]))
            .collect();
        let Some(shown) = developed(&cells) else {
            return;
        };
        for of_light in shown.chunks(rooms.len()) {
            let standard = of_light[0];
            for (color, room) in of_light.iter().zip(rooms) {
                let peak = color[0].max(color[1]).max(color[2]);
                assert!(peak <= room + 1e-4, "{color:?} is past {room}");
                // Every channel grows alike, so the hue stays.
                let grown = color[0] / standard[0];
                assert!(grown >= 1.0 - 1e-4, "{color:?} is dimmer than {standard:?}");
                for i in 1..3 {
                    let off = (color[i] - standard[i] * grown).abs();
                    assert!(off < 1e-3, "{color:?} isn't {standard:?} made brighter");
                }
            }
        }
    }
}
