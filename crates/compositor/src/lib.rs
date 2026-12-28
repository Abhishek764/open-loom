//! Draws finished video frames on the GPU: background, recording with zoom, cursor and click
//! effects, and the camera with its background replaced. The editor preview and the export use
//! the same shader, so what you see is what you get.

mod scene;
mod style;

pub use scene::{camera_layout, canvas_aspect, canvas_size, layout, Layout};
pub use style::{canvas_rgb, GRADIENTS, RATIOS, SOLIDS};

use std::collections::VecDeque;
use std::sync::mpsc;

use openloom_core::motion::MotionTrack;
use openloom_core::project::Project;
use scene::{Pictures, Uniforms};

/// Frames the GPU may work on at once while exporting.
const MAX_IN_FLIGHT: usize = 3;
const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[derive(Debug)]
pub struct GpuError(pub String);

impl std::fmt::Display for GpuError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GpuError {}

/// A picture on the GPU; `size` is `None` while it holds only a placeholder.
struct Slot {
    texture: wgpu::Texture,
    format: wgpu::TextureFormat,
    size: Option<(u32, u32)>,
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
}

struct Readback {
    buffer: wgpu::Buffer,
    ready: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
    size: (u32, u32),
}

pub struct Compositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bind_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    bind: Option<wgpu::BindGroup>,
    screen: Slot,
    camera: Slot,
    matte: Slot,
    room: Slot,
    backdrop: Slot,
    target: Option<Target>,
    in_flight: VecDeque<Readback>,
    spare: Vec<Readback>,
}

fn new_texture(device: &wgpu::Device, format: wgpu::TextureFormat, (w, h): (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size: extent((w, h)),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn extent((width, height): (u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

impl Slot {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Slot {
        Slot {
            texture: new_texture(device, format, (1, 1)),
            format,
            size: None,
        }
    }
}

/// Bytes per row for reading a texture back: rows must start on 256-byte boundaries.
fn padded_row(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

impl Compositor {
    /// A compositor with its own GPU connection, for exporting on any thread.
    /// Falls back to Windows' software renderer when there is no usable GPU.
    pub fn headless() -> Result<Compositor, GpuError> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..Default::default()
        });
        let ask = |force_fallback_adapter| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter,
                compatible_surface: None,
            }))
        };
        let adapter = ask(false)
            .or_else(|| ask(true))
            .ok_or_else(|| GpuError("no graphics adapter found".into()))?;
        let limits = wgpu::Limits::default().using_resolution(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("compositor"),
                required_limits: limits,
                ..Default::default()
            },
            None,
        ))
        .map_err(|e| GpuError(e.to_string()))?;
        Ok(Compositor::new(device, queue))
    }

    /// A compositor sharing an existing device, so its output can be shown without copying.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Compositor {
        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let mut entries = vec![
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ];
        entries.extend((2..=6).map(texture_entry));
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("compositor"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("compositor"),
            bind_group_layouts: &[&bind_layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("compositor"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(TARGET_FORMAT.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let slot = |format| Slot::new(&device, format);
        Compositor {
            screen: slot(wgpu::TextureFormat::Rgba8Unorm),
            camera: slot(wgpu::TextureFormat::Rgba8Unorm),
            matte: slot(wgpu::TextureFormat::R8Unorm),
            room: slot(wgpu::TextureFormat::Rgba8Unorm),
            backdrop: slot(wgpu::TextureFormat::Rgba8Unorm),
            device,
            queue,
            pipeline,
            bind_layout,
            sampler,
            uniforms,
            bind: None,
            target: None,
            in_flight: VecDeque::new(),
            spare: Vec::new(),
        }
    }

    /// The screen recording's picture (RGBA).
    pub fn set_screen(&mut self, width: u32, height: u32, rgba: &[u8]) {
        self.upload(|c| &mut c.screen, (width, height), rgba);
    }

    /// The webcam's picture (RGBA).
    pub fn set_camera(&mut self, width: u32, height: u32, rgba: &[u8]) {
        self.upload(|c| &mut c.camera, (width, height), rgba);
    }

    /// Where the person is in the webcam picture (one byte per pixel, 255 = person).
    pub fn set_matte(&mut self, width: u32, height: u32, person: &[u8]) {
        self.upload(|c| &mut c.matte, (width, height), person);
    }

    /// A small picture of the room without the person (RGBA), used for the blurred background.
    pub fn set_room(&mut self, width: u32, height: u32, rgba: &[u8]) {
        self.upload(|c| &mut c.room, (width, height), rgba);
    }

    /// The picture shown behind the person (RGBA).
    pub fn set_backdrop(&mut self, width: u32, height: u32, rgba: &[u8]) {
        self.upload(|c| &mut c.backdrop, (width, height), rgba);
    }

    /// Size of the webcam's picture, once one was set.
    pub fn camera_size(&self) -> Option<(u32, u32)> {
        self.camera.size
    }

    /// Largest picture side this GPU can hold.
    pub fn max_side(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }

    fn upload(&mut self, pick: impl Fn(&mut Compositor) -> &mut Slot, size: (u32, u32), data: &[u8]) {
        let device = self.device.clone();
        let slot = pick(self);
        let pixel = if slot.format == wgpu::TextureFormat::R8Unorm {
            1
        } else {
            4
        };
        assert_eq!(
            data.len(),
            size.0 as usize * size.1 as usize * pixel,
            "picture bytes do not match its size"
        );
        let fresh = slot.size != Some(size);
        if fresh {
            slot.texture = new_texture(&device, slot.format, size);
            slot.size = Some(size);
        }
        let texture = slot.texture.clone();
        self.queue.write_texture(
            texture.as_image_copy(),
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * pixel as u32),
                rows_per_image: None,
            },
            extent(size),
        );
        if fresh {
            self.bind = None;
        }
    }

    fn make_target(&self, size: (u32, u32)) -> Target {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("canvas"),
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TARGET_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
        });
        Target {
            view: texture.create_view(&Default::default()),
            texture,
            size,
        }
    }

    fn make_bind(&self) -> wgpu::BindGroup {
        let views = [&self.screen, &self.camera, &self.matte, &self.room, &self.backdrop]
            .map(|s| s.texture.create_view(&Default::default()));
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: self.uniforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&self.sampler),
            },
        ];
        entries.extend(views.iter().enumerate().map(|(i, v)| wgpu::BindGroupEntry {
            binding: i as u32 + 2,
            resource: wgpu::BindingResource::TextureView(v),
        }));
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("compositor"),
            layout: &self.bind_layout,
            entries: &entries,
        })
    }

    /// Record the drawing of one frame. Returns true when the canvas texture was replaced.
    fn encode(
        &mut self,
        p: &Project,
        m: &MotionTrack,
        t: f64,
        size: (u32, u32),
        bgr: bool,
    ) -> (wgpu::CommandEncoder, bool) {
        let fresh = self.target.as_ref().map(|t| t.size) != Some(size);
        if fresh {
            self.target = Some(self.make_target(size));
        }
        if self.bind.is_none() {
            self.bind = Some(self.make_bind());
        }
        let pics = Pictures {
            screen: self.screen.size,
            camera: self.camera.size,
            has_matte: self.matte.size.is_some(),
            backdrop: self.backdrop.size,
        };
        let u = scene::uniforms(p, m, t, size, pics, bgr);
        self.queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
        let mut enc = self.device.create_command_encoder(&Default::default());
        if let (Some(target), Some(bind)) = (&self.target, &self.bind) {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        }
        (enc, fresh)
    }

    /// Draw the frame at time `t` for the screen. Returns a new sRGB view when the canvas
    /// texture was replaced; otherwise the view handed out before now shows the new frame.
    pub fn draw(&mut self, p: &Project, m: &MotionTrack, t: f64, size: (u32, u32)) -> Option<wgpu::TextureView> {
        let (enc, fresh) = self.encode(p, m, t, size, false);
        self.queue.submit([enc.finish()]);
        let target = self.target.as_ref().filter(|_| fresh)?;
        Some(target.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8UnormSrgb),
            ..Default::default()
        }))
    }

    /// Start drawing the frame at time `t` for export. Collect frames in order with
    /// [`Compositor::receive`], which must be called whenever [`Compositor::is_full`].
    pub fn submit(&mut self, p: &Project, m: &MotionTrack, t: f64, size: (u32, u32)) {
        let (mut enc, _) = self.encode(p, m, t, size, true);
        let row = padded_row(size.0);
        let old = self.spare.pop().filter(|r| r.size == size);
        let buffer = old.map(|r| r.buffer).unwrap_or_else(|| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: row as u64 * size.1 as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        if let Some(target) = &self.target {
            enc.copy_texture_to_buffer(
                target.texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                extent(size),
            );
        }
        self.queue.submit([enc.finish()]);
        let (tx, ready) = mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.in_flight.push_back(Readback { buffer, ready, size });
    }

    /// True when the GPU has enough work queued.
    pub fn is_full(&self) -> bool {
        self.in_flight.len() >= MAX_IN_FLIGHT
    }

    /// Wait for the oldest submitted frame and hand its pixels (BGRA, top row first) and bytes
    /// per row to `use_pixels`. `None` when nothing is in flight.
    pub fn receive<T>(&mut self, use_pixels: impl FnOnce(&[u8], usize) -> T) -> Option<Result<T, GpuError>> {
        let r = self.in_flight.pop_front()?;
        let mapped = loop {
            match r.ready.try_recv() {
                Ok(m) => break m.map_err(|e| GpuError(e.to_string())),
                Err(mpsc::TryRecvError::Empty) => {
                    self.device.poll(wgpu::Maintain::Wait);
                }
                Err(mpsc::TryRecvError::Disconnected) => break Err(GpuError("the graphics device was lost".into())),
            }
        };
        if let Err(e) = mapped {
            return Some(Err(e));
        }
        let out = use_pixels(&r.buffer.slice(..).get_mapped_range(), padded_row(r.size.0) as usize);
        r.buffer.unmap();
        self.spare.push(r);
        Some(Ok(out))
    }
}
