//! Glass panels that bend the backdrop behind them. The drawing is in `glass.wgsl`.

use eframe::egui_wgpu::{Callback, CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};
use egui::{Color32, Painter, Pos2, Rect, Rgba};
use std::sync::OnceLock;
use wgpu::util::DeviceExt;

/// Room around a panel for its shadow, in points.
const MARGIN: f32 = 34.0;
/// Floats in the shader's `Panel`.
const FLOATS: usize = 20;

struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    to_linear: bool,
}

/// How a panel looks.
#[derive(Clone, Copy)]
pub struct Glass {
    pub radius: f32,
    /// Mixed over what shows through; its alpha is the share.
    pub tint: Color32,
    /// Let the pointer light it up.
    pub reacts: bool,
}

struct Paint {
    /// The shader's `Panel`, apart from the values known only while drawing.
    values: [f32; FLOATS],
    bind: OnceLock<wgpu::BindGroup>,
}

/// Build the shader once, at start.
pub fn install(gpu: &RenderState) {
    let device = &gpu.device;
    let shader = device.create_shader_module(wgpu::include_wgsl!("glass.wgsl"));
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("glass"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("glass"),
        bind_group_layouts: &[&layout],
        push_constant_ranges: &[],
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("glass"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: gpu.target_format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    });
    gpu.renderer.write().callback_resources.insert(Pipeline {
        pipeline,
        layout,
        to_linear: gpu.target_format.is_srgb(),
    });
}

/// Fill the window with the backdrop; `light` 0..1 is its brightness.
pub fn backdrop(ctx: &egui::Context, light: f32) {
    let whole = ctx.screen_rect();
    let clear = Glass {
        radius: 0.0,
        tint: Color32::TRANSPARENT,
        reacts: false,
    };
    add(
        &ctx.layer_painter(egui::LayerId::background()),
        whole,
        clear,
        false,
        light,
    );
}

/// Draw a glass panel over a backdrop of brightness `light`.
pub fn panel(painter: &Painter, rect: Rect, glass: Glass, light: f32) {
    add(painter, rect, glass, true, light);
}

fn add(painter: &Painter, rect: Rect, glass: Glass, is_glass: bool, light: f32) {
    let ctx = painter.ctx();
    let screen = ctx.screen_rect();
    let pointer = ctx.pointer_latest_pos().filter(|p| glass.reacts && rect.contains(*p));
    let at = pointer.unwrap_or(Pos2::ZERO);
    let tint = Rgba::from(glass.tint);
    let [r, g, b, _] = glass.tint.to_srgba_unmultiplied().map(|c| f32::from(c) / 255.0);
    let yes = |b: bool| f32::from(u8::from(b));
    let values = [
        rect.min.x,
        rect.min.y,
        rect.max.x,
        rect.max.y,
        r,
        g,
        b,
        tint.a(),
        screen.width(),
        screen.height(),
        at.x,
        at.y,
        ctx.pixels_per_point(),
        glass.radius,
        yes(pointer.is_some()),
        yes(is_glass),
        light,
        0.0,
        0.0,
        0.0,
    ];
    let bind = OnceLock::new();
    painter.add(Callback::new_paint_callback(
        rect.expand(MARGIN).intersect(screen),
        Paint { values, bind },
    ));
}

impl CallbackTrait for Paint {
    fn prepare(
        &self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(glass) = resources.get::<Pipeline>() else {
            return Vec::new();
        };
        let mut values = self.values;
        values[17] = f32::from(u8::from(glass.to_linear));
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("glass"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        self.bind.get_or_init(|| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glass"),
                layout: &glass.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            })
        });
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        if let (Some(glass), Some(bind)) = (resources.get::<Pipeline>(), self.bind.get()) {
            pass.set_pipeline(&glass.pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
