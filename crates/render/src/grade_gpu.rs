//! GPU side of the colour grade: while a grade shows, the frame is drawn
//! into a texture of the pass's own and copied to the target with the
//! grade applied (a full-screen triangle). A child of `gpu`.

use wgpu::util::DeviceExt;

use crate::grade::{ColorGrade, GradeUniform};
use crate::lights::ShadingSpace;

/// WGSL of the grade pass.
pub const GRADE_SHADER: &str = include_str!("grade.wgsl");

pub(super) struct GradePass {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pipeline: Option<(wgpu::RenderPipeline, wgpu::TextureFormat)>,
    uniform: wgpu::Buffer,
    frame: Option<(wgpu::TextureView, (u32, u32), wgpu::TextureFormat)>,
}

impl GradePass {
    pub(super) fn new(device: &wgpu::Device) -> GradePass {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("grade"),
            entries: &[
                super::uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                // Also read by the vertex stage, for the frame's mean.
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ..super::texture_entry(1)
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("grade"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("grade"),
            source: wgpu::ShaderSource::Wgsl(GRADE_SHADER.into()),
        });
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("grade"),
            contents: bytemuck::bytes_of(&ColorGrade::default().uniform(ShadingSpace::Gamma)),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        GradePass {
            layout,
            pipeline_layout,
            shader,
            pipeline: None,
            uniform,
            frame: None,
        }
    }

    /// The texture the frame is drawn into (`size`, `format`); made again
    /// when either changes.
    pub(super) fn frame_view(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> wgpu::TextureView {
        if let Some((v, s, f)) = &self.frame
            && *s == size
            && *f == format
        {
            return v.clone();
        }
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("grade frame"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        self.frame = Some((view.clone(), size, format));
        view
    }

    /// Records the copy of the frame texture into `target` with `grade`.
    pub(super) fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        uniform: &GradeUniform,
    ) {
        let Some((frame, _, _)) = &self.frame else {
            return;
        };
        if self.pipeline.as_ref().is_none_or(|(_, f)| *f != format) {
            let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("grade"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_grade"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_grade"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
            self.pipeline = Some((p, format));
        }
        let Some((pipeline, _)) = &self.pipeline else {
            return;
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(uniform));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("grade"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(frame),
                },
            ],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("grade"),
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
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grade_shader_parses_and_its_uniform_matches_the_rust_block() {
        let module = naga::front::wgsl::parse_str(GRADE_SHADER).expect("parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate");
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("layout");
        let size = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Grade"))
            .map(|(h, _)| layouter[h].size as usize);
        assert_eq!(size, Some(size_of::<GradeUniform>()));
    }
}
