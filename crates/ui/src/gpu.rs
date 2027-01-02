//! Drawing menus on the game's GPU device.
//!
//! Each menu's player draws into its own texture (Ruffle's wgpu backend,
//! cleared to transparent), and [`UiCompositor`] blends the textures over
//! the game's frame. Ruffle draws premultiplied alpha, so the blend is
//! `src + dst * (1 - src.a)`.

use std::sync::{Arc, Mutex};

use ruffle_render::backend::RenderBackend;
use ruffle_render_wgpu::backend::WgpuRenderBackend;
use ruffle_render_wgpu::descriptors::Descriptors;
use ruffle_render_wgpu::target::{RenderTarget, RenderTargetFrame};

use crate::UiError;

/// The menus' texture format; sampled through an sRGB view when the
/// game's frame is sRGB.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Ruffle's shared GPU state (pipelines, samplers) on the game's device.
#[derive(Clone)]
pub struct UiGpu {
    descriptors: Arc<Descriptors>,
}

/// The texture a menu last drew into (replaced on resize).
pub type UiTexture = Arc<Mutex<wgpu::Texture>>;

impl UiGpu {
    pub fn new(
        instance: &wgpu::Instance,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> UiGpu {
        UiGpu {
            descriptors: Arc::new(Descriptors::new(
                instance.clone(),
                adapter.clone(),
                device.clone(),
                queue.clone(),
            )),
        }
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.descriptors.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.descriptors.queue
    }

    /// A renderer for one menu drawing into a `size` texture.
    pub fn renderer(
        &self,
        size: (u32, u32),
    ) -> Result<(Box<dyn RenderBackend>, UiTexture), UiError> {
        let texture = Arc::new(Mutex::new(create_texture(
            &self.descriptors.device,
            size.0,
            size.1,
        )));
        let target = OverlayTarget {
            size: (size.0.max(1), size.1.max(1)),
            texture: Arc::clone(&texture),
        };
        let backend = WgpuRenderBackend::new(Arc::clone(&self.descriptors), target)
            .map_err(|e| UiError::Gpu(e.to_string()))?;
        Ok((Box::new(backend), texture))
    }
}

fn create_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ui menu"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[FORMAT.add_srgb_suffix()],
    })
}

/// Ruffle render target: a texture we keep, with no read-back copy.
#[derive(Debug)]
struct OverlayTarget {
    size: (u32, u32),
    texture: UiTexture,
}

#[derive(Debug)]
struct OverlayFrame(wgpu::TextureView);

impl RenderTargetFrame for OverlayFrame {
    fn into_view(self) -> wgpu::TextureView {
        self.0
    }

    fn view(&self) -> &wgpu::TextureView {
        &self.0
    }
}

impl RenderTarget for OverlayTarget {
    type Frame = OverlayFrame;

    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.size = (width.max(1), height.max(1));
        *self.texture.lock().unwrap_or_else(|e| e.into_inner()) =
            create_texture(device, width, height);
    }

    fn format(&self) -> wgpu::TextureFormat {
        FORMAT
    }

    fn width(&self) -> u32 {
        self.size.0
    }

    fn height(&self) -> u32 {
        self.size.1
    }

    fn get_next_texture(&mut self) -> Option<OverlayFrame> {
        let t = self.texture.lock().unwrap_or_else(|e| e.into_inner());
        Some(OverlayFrame(
            t.create_view(&wgpu::TextureViewDescriptor::default()),
        ))
    }

    fn submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        command_buffers: I,
        _frame: OverlayFrame,
    ) -> wgpu::SubmissionIndex {
        queue.submit(command_buffers)
    }
}

const SHADER: &str = r"
@group(0) @binding(0) var menu: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    // One triangle covering the screen.
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Out;
    o.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}

@fragment
fn fs(o: Out) -> @location(0) vec4<f32> {
    return textureSample(menu, samp, o.uv);
}
";

/// Blends menu textures over a frame.
pub struct UiCompositor {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    srgb: bool,
}

impl UiCompositor {
    /// For frames drawn in `target` (the view format the game renders to).
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> UiCompositor {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ui composite"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui composite"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui composite"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ui composite"),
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
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui composite"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        UiCompositor {
            pipeline,
            layout,
            sampler,
            srgb: target.is_srgb(),
        }
    }

    /// Draws `menus` (bottom first) over `view`, keeping what is there.
    pub fn draw(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        menus: &[&UiTexture],
    ) {
        let groups: Vec<wgpu::BindGroup> = menus
            .iter()
            .map(|t| {
                let t = t.lock().unwrap_or_else(|e| e.into_inner());
                let format = if self.srgb {
                    FORMAT.add_srgb_suffix()
                } else {
                    FORMAT
                };
                let tv = t.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(format),
                    ..Default::default()
                });
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ui composite"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&tv),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                })
            })
            .collect();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        for g in &groups {
            pass.set_bind_group(0, g, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// Reads an RGBA8 texture back (tests, screenshots). Blocks.
pub fn read_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
) -> Result<Vec<u8>, UiError> {
    let (w, h) = (texture.width(), texture.height());
    let row = (w * 4).div_ceil(256) * 256;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ui read-back"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| UiError::Gpu(format!("poll: {e}")))?;
    rx.recv()
        .map_err(|e| UiError::Gpu(e.to_string()))?
        .map_err(|e| UiError::Gpu(format!("map: {e}")))?;
    let data = buffer
        .get_mapped_range(..)
        .map_err(|e| UiError::Gpu(format!("mapped range: {e}")))?;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for r in data.chunks_exact(row as usize) {
        out.extend_from_slice(&r[..(w * 4) as usize]);
    }
    drop(data);
    buffer.unmap();
    Ok(out)
}
