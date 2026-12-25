//! A small copy of a drawn frame (a save's picture), made on the GPU and
//! read back without waiting for it.

/// Makes small copies of frames.
pub struct FrameCopier {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// One triangle over the target; each pixel is the mean of a 4×4 grid of
/// samples over the part of the frame it covers.
const SHADER: &str = "
@group(0) @binding(0) var frame: texture_2d<f32>;
@group(0) @binding(1) var linear: sampler;
struct Out { @builtin(position) at: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Out(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}
@fragment fn fs(v: Out) -> @location(0) vec4<f32> {
    let size = vec2<f32>(dpdx(v.uv.x), dpdy(v.uv.y));
    var sum = vec3<f32>(0.0);
    for (var x = 0; x < 4; x++) {
        for (var y = 0; y < 4; y++) {
            let off = (vec2<f32>(f32(x), f32(y)) + 0.5) / 4.0 - 0.5;
            sum += textureSampleLevel(frame, linear, v.uv + off * size, 0.0).rgb;
        }
    }
    return vec4<f32>(sum / 16.0, 1.0);
}
";

impl FrameCopier {
    pub fn new(device: &wgpu::Device) -> FrameCopier {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("frame copy"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("frame copy"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                targets: &[Some(FORMAT.into())],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        FrameCopier { pipeline, sampler }
    }

    /// Copies `frame` (8-bit RGBA or BGRA, with `COPY_SRC`) squeezed into
    /// `width`×`height` and gives its RGB rows, the bytes as stored, to
    /// `done` once the GPU is through: a later submit or poll of the device
    /// calls it, so nothing waits. `done` is dropped uncalled when the
    /// frame cannot be copied.
    pub fn copy(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &wgpu::Texture,
        (width, height): (u32, u32),
        done: impl FnOnce(Vec<u8>) + Send + 'static,
    ) {
        if !frame.usage().contains(wgpu::TextureUsages::COPY_SRC) || width == 0 || height == 0 {
            return;
        }
        let texture = |label, size, format, usage, view_formats: &[wgpu::TextureFormat]| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats,
            })
        };
        // The frame itself cannot be sampled (a surface's): a copy can.
        let stored = frame.format().remove_srgb_suffix();
        let source = texture(
            "frame copy source",
            frame.size(),
            frame.format(),
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            &[stored],
        );
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let small = texture(
            "frame copy",
            size,
            FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            &[],
        );
        let pitch = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame copy"),
            size: u64::from(pitch) * u64::from(height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let from = source.create_view(&wgpu::TextureViewDescriptor {
            format: Some(stored),
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame copy"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&from),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_texture(
            frame.as_image_copy(),
            source.as_image_copy(),
            frame.size(),
        );
        {
            let view = small.create_view(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame copy"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations::default(),
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        enc.copy_texture_to_buffer(
            small.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(height),
                },
            },
            size,
        );
        queue.submit([enc.finish()]);
        let mapped = buffer.clone();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            if r.is_err() {
                return;
            }
            let Ok(data) = mapped.slice(..).get_mapped_range() else {
                return;
            };
            let mut rgb = Vec::with_capacity((width * height * 3) as usize);
            for row in data.chunks(pitch as usize) {
                for pixel in row.chunks(4).take(width as usize) {
                    rgb.extend_from_slice(&pixel[..3]);
                }
            }
            done(rgb);
        });
    }
}
