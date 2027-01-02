//! GPU side of precipitation: one blended pipeline without vertex buffers
//! and up to two precipitations a frame (the outgoing and the incoming
//! weather's during a transition). A child of `gpu`.

use super::{Renderer, texture_entry, uniform_entry};
use crate::precipitation::{PrecipitationFrame, PrecipitationUniform};

/// WGSL body of the precipitation shader.
pub const PRECIPITATION_SHADER_BODY: &str = include_str!("precipitation.wgsl");

/// The precipitation shader: the lighting shader's frame declarations,
/// fog and ambient, then the body.
pub fn precipitation_shader_source() -> String {
    format!(
        "{}\n{}",
        super::terrain::shared_prelude(),
        PRECIPITATION_SHADER_BODY
    )
}

/// Precipitations drawn at once.
pub const PRECIPITATION_SLOTS: usize = 2;

struct Slot {
    uniform: wgpu::Buffer,
    /// The texture the bind group was made for.
    texture: Option<String>,
    group: Option<wgpu::BindGroup>,
    /// Vertices to draw this frame; 0 for none.
    vertices: u32,
}

pub(super) struct PrecipitationPass {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pipeline: Option<wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    slots: Vec<Slot>,
    frames: Vec<PrecipitationFrame>,
}

impl PrecipitationPass {
    pub(super) fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
    ) -> PrecipitationPass {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("precipitation"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(2, wgpu::ShaderStages::VERTEX_FRAGMENT),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("precipitation"),
            bind_group_layouts: &[Some(frame_layout), Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("precipitation"),
            source: wgpu::ShaderSource::Wgsl(precipitation_shader_source().into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("precipitation"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let slots = (0..PRECIPITATION_SLOTS)
            .map(|_| Slot {
                uniform: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("precipitation"),
                    size: std::mem::size_of::<PrecipitationUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                texture: None,
                group: None,
                vertices: 0,
            })
            .collect();
        PrecipitationPass {
            layout,
            pipeline_layout,
            shader,
            pipeline: None,
            sampler,
            slots,
            frames: Vec::new(),
        }
    }

    fn ensure_pipeline(&mut self, device: &wgpu::Device, color: wgpu::TextureFormat) {
        if self.pipeline.is_some() {
            return;
        }
        self.pipeline = Some(
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("precipitation"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_precip"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..wgpu::PrimitiveState::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: super::DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_precip"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            }),
        );
    }

    /// Draws what [`Renderer::prepare_precipitation`] set up. Leaves bind
    /// group 1 changed.
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(pipe) = &self.pipeline else { return };
        let mut bound = false;
        for s in &self.slots {
            let (Some(group), true) = (&s.group, s.vertices > 0) else {
                continue;
            };
            if !bound {
                pass.set_pipeline(pipe);
                bound = true;
            }
            pass.set_bind_group(1, group, &[]);
            pass.draw(0..s.vertices, 0..1);
        }
    }
}

impl Renderer {
    /// The precipitations drawn by the next frames (at most
    /// [`PRECIPITATION_SLOTS`]; none hides them). One whose texture is not
    /// uploaded is not drawn.
    pub fn set_precipitation(&mut self, frames: Vec<PrecipitationFrame>) {
        self.precipitation.frames = frames;
        self.precipitation.frames.truncate(PRECIPITATION_SLOTS);
    }

    /// Particles the next frame draws.
    pub fn precipitation_particles(&self) -> u32 {
        self.precipitation
            .frames
            .iter()
            .filter(|f| f.opacity > 0.0 && self.textures.contains_key(&f.texture))
            .map(|f| f.particles)
            .sum()
    }

    pub(super) fn prepare_precipitation(&mut self) {
        for i in 0..PRECIPITATION_SLOTS {
            let frame = self.precipitation.frames.get(i);
            let view = frame
                .filter(|f| f.opacity > 0.0 && f.particles > 0)
                .and_then(|f| self.textures.get(&f.texture).map(|t| t.color.clone()));
            let (Some(f), Some(view)) = (frame, view) else {
                self.precipitation.slots[i].vertices = 0;
                continue;
            };
            let slot = &mut self.precipitation.slots[i];
            self.queue.write_buffer(
                &slot.uniform,
                0,
                bytemuck::bytes_of(&PrecipitationUniform::of(f)),
            );
            if slot.group.is_none() || slot.texture.as_deref() != Some(f.texture.as_str()) {
                slot.group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("precipitation"),
                    layout: &self.precipitation.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.precipitation.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: slot.uniform.as_entire_binding(),
                        },
                    ],
                }));
                slot.texture = Some(f.texture.clone());
            }
            slot.vertices = f.particles * 6;
        }
        if self.precipitation.slots.iter().any(|s| s.vertices > 0) {
            let color = self.color_format;
            self.precipitation.ensure_pipeline(&self.device, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_precipitation_shader_is_valid_wgsl() {
        let src = precipitation_shader_source();
        let module = naga::front::wgsl::parse_str(&src).expect("parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate");
    }
}
