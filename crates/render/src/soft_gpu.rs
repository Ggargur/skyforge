//! GPU side of the soft particles: a pass over the finished scene with
//! the depth buffer bound read-only, whose particle pipelines fade a
//! soft effect (`Soft_Effect`, [`crate::Material::soft_depth`]) out as it
//! nears the geometry behind it. A child of `gpu`.
//!
//! The pass has no depth writes (particles are blended); a material that
//! is not soft draws as it did in the main pass. The fade itself is
//! `fs_soft` in `shader.wgsl`.

use std::collections::HashMap;

use super::{create_pipeline, uniform_entry};
use crate::batch::InstanceRaw;
use crate::material::PipelineKey;
use crate::mesh::Vertex;

pub(super) struct SoftPass {
    group_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pipelines: HashMap<PipelineKey, wgpu::RenderPipeline>,
    uniform: wgpu::Buffer,
    /// The group over the depth buffer, and the size it was made for.
    group: Option<(wgpu::BindGroup, u32, u32)>,
}

impl SoftPass {
    pub(super) fn new(
        device: &wgpu::Device,
        frame: &wgpu::BindGroupLayout,
        material: &wgpu::BindGroupLayout,
    ) -> SoftPass {
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("soft particles"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("soft particles"),
            bind_group_layouts: &[Some(frame), Some(material), Some(&group_layout)],
            immediate_size: 0,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("soft particles"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        SoftPass {
            group_layout,
            layout,
            pipelines: HashMap::new(),
            uniform,
            group: None,
        }
    }

    /// The pipeline of `key` for the pass: its blend and tests, never
    /// writing depth.
    pub(super) fn ensure_pipeline(
        &mut self,
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        color_format: wgpu::TextureFormat,
        key: PipelineKey,
    ) {
        let key = PipelineKey {
            depth_write: false,
            ..key
        };
        self.pipelines.entry(key).or_insert_with(|| {
            let buffers = [Some(Vertex::layout()), Some(InstanceRaw::layout())];
            create_pipeline(
                device,
                &self.layout,
                shader,
                color_format,
                key,
                "vs_main",
                "fs_soft",
                &buffers,
            )
        });
    }

    pub(super) fn pipeline(&self, key: PipelineKey) -> Option<&wgpu::RenderPipeline> {
        self.pipelines.get(&PipelineKey {
            depth_write: false,
            ..key
        })
    }

    /// Binds the depth buffer `depth` (`w`×`h`) and the camera's `near`
    /// plane for this frame's draws.
    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        depth: &wgpu::TextureView,
        (w, h): (u32, u32),
        near: f32,
    ) {
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&[near, 0.0, 0.0, 0.0]),
        );
        if self
            .group
            .as_ref()
            .is_some_and(|(_, gw, gh)| (*gw, *gh) == (w, h))
        {
            return;
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("soft particles"),
            layout: &self.group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.uniform.as_entire_binding(),
                },
            ],
        });
        self.group = Some((group, w, h));
    }

    pub(super) fn group(&self) -> Option<&wgpu::BindGroup> {
        self.group.as_ref().map(|(g, _, _)| g)
    }
}
