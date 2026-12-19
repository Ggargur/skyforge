//! GPU side of the blood on the screen: one blended pipeline without
//! vertex buffers, drawn over the finished frame. A child of `gpu`.

use super::{Renderer, texture_entry, uniform_entry};
use crate::screen_blood::{ScreenBloodFrame, ScreenBloodUniform};

/// WGSL of the pass.
pub const SCREEN_BLOOD_SHADER: &str = include_str!("screen_blood.wgsl");

pub(super) struct ScreenBloodPass {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pipeline: Option<(wgpu::RenderPipeline, wgpu::TextureFormat)>,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    /// The textures the bind group was made for.
    textures: Option<(String, String)>,
    group: Option<wgpu::BindGroup>,
    /// What to draw this frame; none for nothing.
    frame: Option<ScreenBloodFrame>,
    /// Vertices of this frame's draw.
    vertices: u32,
}

impl ScreenBloodPass {
    pub(super) fn new(device: &wgpu::Device) -> ScreenBloodPass {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen blood"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(3, wgpu::ShaderStages::VERTEX),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("screen blood"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("screen blood"),
            source: wgpu::ShaderSource::Wgsl(SCREEN_BLOOD_SHADER.into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("screen blood"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screen blood"),
            size: std::mem::size_of::<ScreenBloodUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        ScreenBloodPass {
            layout,
            pipeline_layout,
            shader,
            pipeline: None,
            sampler,
            uniform,
            textures: None,
            group: None,
            frame: None,
            vertices: 0,
        }
    }

    fn ensure_pipeline(&mut self, device: &wgpu::Device, color: wgpu::TextureFormat) {
        if self.pipeline.as_ref().is_some_and(|(_, f)| *f == color) {
            return;
        }
        let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("screen blood"),
            layout: Some(&self.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &self.shader,
                entry_point: Some("vs_blood"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.shader,
                entry_point: Some("fs_blood"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendState::ALPHA_BLENDING.color,
                        alpha: super::KEEP_TARGET_ALPHA,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipeline = Some((p, color));
    }

    /// Draws what [`Renderer::prepare_screen_blood`] set up, into
    /// `target` over what is there.
    pub(super) fn draw(&self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let (Some((pipe, _)), Some(group), true) = (&self.pipeline, &self.group, self.vertices > 0)
        else {
            return;
        };
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("screen blood"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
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
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..self.vertices, 0..1);
    }
}

impl Renderer {
    /// The blood drawn on the screen by the next frames (none clears it).
    /// Nothing shows until both textures are uploaded.
    pub fn set_screen_blood(&mut self, frame: Option<ScreenBloodFrame>) {
        self.screen_blood.frame = frame;
    }

    /// Splats the next frame draws.
    pub fn screen_blood_splats(&self) -> usize {
        self.screen_blood.frame.as_ref().map_or(0, |f| {
            if self.textures.contains_key(&f.color) && self.textures.contains_key(&f.alpha) {
                f.splats.len().min(crate::screen_blood::MAX_SCREEN_SPLATS)
            } else {
                0
            }
        })
    }

    pub(super) fn prepare_screen_blood(&mut self, aspect: f32) {
        self.screen_blood.vertices = 0;
        let Some(f) = self.screen_blood.frame.as_ref() else {
            return;
        };
        let views = (
            self.textures.get(&f.color).map(|t| t.color.clone()),
            self.textures.get(&f.alpha).map(|t| t.color.clone()),
        );
        let (Some(color), Some(alpha)) = views else {
            return;
        };
        let n = f.splats.len().min(crate::screen_blood::MAX_SCREEN_SPLATS);
        if n == 0 {
            return;
        }
        self.queue.write_buffer(
            &self.screen_blood.uniform,
            0,
            bytemuck::bytes_of(&ScreenBloodUniform::of(f, aspect)),
        );
        let key = (f.color.clone(), f.alpha.clone());
        if self.screen_blood.textures.as_ref() != Some(&key) {
            self.screen_blood.group =
                Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("screen blood"),
                    layout: &self.screen_blood.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&color),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&alpha),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.screen_blood.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: self.screen_blood.uniform.as_entire_binding(),
                        },
                    ],
                }));
            self.screen_blood.textures = Some(key);
        }
        self.screen_blood.vertices = n as u32 * 6;
        let format = self.color_format;
        self.screen_blood.ensure_pipeline(&self.device, format);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_blood_shader_is_valid_wgsl() {
        let module = naga::front::wgsl::parse_str(SCREEN_BLOOD_SHADER).expect("parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate");
    }
}
