//! The deck view: two decks and a mixer, drawn with their controls where the
//! audio engine has them. A teaching picture, not a visualizer: it takes no
//! music data, has no looks, and never joins Shuffle or transitions.

mod layout;

pub use layout::{layout, scale};

use overtone_model::{DeckControl, DeckLayout, DeckPose, DeckSide, LayoutRect};

use crate::gpu;

/// The app's colors, so the picture matches the theme. sRGB, as CSS has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckColors {
    pub background: [u8; 3],
    pub deck_a: [u8; 3],
    pub deck_b: [u8; 3],
}

impl Default for DeckColors {
    /// The default theme's `--bg`, `--accent` and `--deck-b`.
    fn default() -> Self {
        Self {
            background: [0x0b, 0x11, 0x20],
            deck_a: [0xf4, 0x72, 0xb6],
            deck_b: [0x38, 0xbd, 0xf8],
        }
    }
}

/// What the shader draws at one quad. The kinds are in `deck.wgsl`.
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Item {
    /// Center and half size, in picture pixels.
    rect: [f32; 4],
    /// Kind, value, lit, and a per-kind extra.
    params: [f32; 4],
    color: [f32; 4],
}

const PANEL: f32 = 0.0;
const PLATTER: f32 = 1.0;
const KNOB: f32 = 2.0;
const FADER: f32 = 3.0;
const TEMPO: f32 = 4.0;
const LOOP: f32 = 5.0;
const CROSSFADER: f32 = 6.0;

/// Panels and controls; the layout has three of one and 21 of the other.
const MOST_ITEMS: usize = 32;

fn linear(srgb: [u8; 3]) -> [f32; 4] {
    let channel = |value: u8| {
        let c = f32::from(value) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    [channel(srgb[0]), channel(srgb[1]), channel(srgb[2]), 1.0]
}

fn quad(rect: LayoutRect) -> [f32; 4] {
    [
        rect.x + rect.width * 0.5,
        rect.y + rect.height * 0.5,
        rect.width * 0.5,
        rect.height * 0.5,
    ]
}

/// The quads for `pose`, panels first so the controls sit on them.
fn items(layout: &DeckLayout, pose: &DeckPose, colors: DeckColors) -> Vec<Item> {
    let neutral = linear([0x94, 0xa3, 0xb8]);
    let mut items: Vec<Item> = layout
        .panels
        .iter()
        .enumerate()
        .map(|(index, panel)| {
            let color = match index {
                0 => linear(colors.deck_a),
                2 => linear(colors.deck_b),
                _ => neutral,
            };
            // The extra marks the mixer, which has channel lines.
            let mixer = f32::from(u8::from(index == 1));
            Item {
                rect: quad(*panel),
                params: [PANEL, 0.0, 0.0, mixer],
                color,
            }
        })
        .collect();
    for item in &layout.controls {
        let control = item.id.control;
        let (value, lit, color) = match item.id.deck {
            Some(side) => {
                let channel = pose.channel(side);
                let color = match side {
                    DeckSide::A => colors.deck_a,
                    DeckSide::B => colors.deck_b,
                };
                (channel.value(control), channel.lit(control), linear(color))
            }
            None => (pose.a.value(control), 0.0, neutral),
        };
        // The angle a knob's arc starts from: noon, or fully left for a send.
        let home = if matches!(control, DeckControl::Echo | DeckControl::Reverb) {
            -150.0
        } else {
            0.0
        };
        let (kind, extra) = match control {
            DeckControl::Platter => (PLATTER, 0.0),
            DeckControl::Loop => (LOOP, 0.0),
            DeckControl::Tempo => (TEMPO, 0.0),
            DeckControl::Fader => (FADER, 0.0),
            DeckControl::Crossfader => (CROSSFADER, 0.0),
            DeckControl::High
            | DeckControl::Mid
            | DeckControl::Low
            | DeckControl::Filter
            | DeckControl::Echo
            | DeckControl::Reverb => (KNOB, home),
        };
        items.push(Item {
            rect: quad(item.rect),
            params: [kind, value, lit, extra],
            color,
        });
    }
    items
}

/// Draws the deck view.
#[derive(Debug)]
pub struct DeckPainter {
    pipeline: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    uniform: wgpu::Buffer,
    items: wgpu::Buffer,
    bindings: wgpu::BindGroup,
    /// Whether the layout keeps room for captions.
    captions: bool,
}

impl DeckPainter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = gpu::module(device, "deck", gpu::shader!("../shaders/deck.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("deck"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..wgpu::PrimitiveState::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("deck view size"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let items = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("deck items"),
            size: (MOST_ITEMS * size_of::<Item>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bindings = gpu::bind(
            device,
            &pipeline.get_bind_group_layout(0),
            0,
            &[uniform.as_entire_binding(), items.as_entire_binding()],
        );
        Self {
            pipeline,
            format,
            uniform,
            items,
            bindings,
            captions: false,
        }
    }

    /// Keeps room for captions, as the page's layout must then too. Off at
    /// first.
    pub fn set_captions(&mut self, captions: bool) {
        self.captions = captions;
    }

    /// The format of the targets it draws to.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Draws `pose` over the whole of `target`, which is `size` pixels.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        pose: &DeckPose,
        colors: DeckColors,
    ) {
        #[allow(clippy::cast_precision_loss)]
        let (width, height) = (size.0 as f32, size.1 as f32);
        let items = items(&layout(width, height, self.captions), pose, colors);
        queue.write_buffer(&self.items, 0, bytemuck::cast_slice(&items));
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&[width, height, scale(width, height, self.captions), 0.0]),
        );
        let [r, g, b, _] = linear(colors.background).map(f64::from);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("deck"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bindings, &[]);
        #[allow(clippy::cast_possible_truncation)]
        pass.draw(0..4, 0..items.len().min(MOST_ITEMS) as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_colors_are_the_apps() {
        let css = include_str!("../../../../app/src/styles/tokens.css");
        let value = |name: &str| {
            let after = css.split_once(&format!("{name}: #")).expect(name).1;
            let hex = u32::from_str_radix(&after[..6], 16).expect("hex");
            let [_, r, g, b] = hex.to_be_bytes();
            [r, g, b]
        };
        let colors = DeckColors::default();
        assert_eq!(colors.background, value("--bg"));
        assert_eq!(colors.deck_a, value("--accent"));
        assert_eq!(colors.deck_b, value("--deck-b"));
    }

    #[test]
    fn every_control_gets_its_value() {
        let layout = layout(1000.0, 450.0, false);
        let mut pose = DeckPose::default();
        pose.b.value[DeckControl::Low as usize] = -150.0;
        pose.b.lit[DeckControl::Low as usize] = 1.0;
        let items = items(&layout, &pose, DeckColors::default());
        assert_eq!(items.len(), layout.panels.len() + layout.controls.len());
        assert!(items.len() <= MOST_ITEMS);
        let moved: Vec<_> = items.iter().filter(|item| item.params[2] > 0.0).collect();
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].params[..2], [KNOB, -150.0]);
        assert_eq!(moved[0].color, linear(DeckColors::default().deck_b));
    }
}
