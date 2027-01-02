//! GPU side of landscape grass: one pipeline, the shapes of each grass
//! model, and an instance buffer per (cell, model). A child of `gpu`, so
//! it reaches the renderer's texture table directly.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use super::{Renderer, texture_entry, uniform_entry};
use crate::grass::{GrassBatch, GrassFrame, GrassInstance, grass_visible};
use crate::mesh::{Aabb, Vertex};
use crate::model::Model;
use crate::view_cull::Frustum;

/// Identifies the uploaded instances of one grass model in one cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GrassId(pub u32);

/// WGSL body of the grass shader (see [`grass_shader_source`]).
pub const GRASS_SHADER_BODY: &str = include_str!("grass.wgsl");

/// The grass shader: the lighting shader's frame declarations, fog and
/// ambient, then the grass body.
pub fn grass_shader_source() -> String {
    grass_source(true)
}

/// [`grass_shader_source`] with or without the sun's shadow maps.
pub(super) fn grass_source(shadows: bool) -> String {
    format!(
        "{}\n{}\n{}",
        super::terrain::shared_prelude(),
        super::shadow_pass::shadow_source(shadows),
        GRASS_SHADER_BODY
    )
}

/// Alpha-test threshold of grass shapes without an alpha property.
pub const DEFAULT_GRASS_ALPHA_TEST: f32 = 0.5;

/// Per-shape uniform, mirrored by `GrassShape` in `grass.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct GrassShapeUniform {
    /// Alpha-test threshold, model height, 1 with vertex colours, unused.
    pub params: [f32; 4],
}

/// Per-frame uniform, mirrored by `GrassFrame` in `grass.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct GrassFrameUniform {
    /// Time, fade start, fade range, wind.
    pub params: [f32; 4],
}

impl GrassFrameUniform {
    pub fn of(f: &GrassFrame) -> GrassFrameUniform {
        GrassFrameUniform {
            params: [f.time, f.fade_start, f.fade_range, f.wind],
        }
    }
}

struct GpuGrassShape {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    format: wgpu::IndexFormat,
    index_count: u32,
    uniform: wgpu::Buffer,
    diffuse: Option<String>,
    bind_group: wgpu::BindGroup,
    complete: bool,
}

struct GpuBatch {
    /// Index into [`GrassPass::models`].
    model: usize,
    instances: wgpu::Buffer,
    count: u32,
    bounds: Aabb,
}

/// What the last frame drew.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GrassStats {
    /// Instances uploaded.
    pub instances: u64,
    /// Instances in the batches drawn (before the per-instance fade).
    pub drawn: u64,
    /// Batches (cell and model pairs) uploaded and drawn.
    pub batches: u32,
    pub batches_drawn: u32,
}

pub(super) struct GrassPass {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pipeline: Option<wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    frame_buffer: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    frame: GrassFrame,
    /// Model path to its index in `models`.
    names: HashMap<String, usize>,
    /// The shapes of each model; empty until the model is uploaded.
    models: Vec<Vec<GpuGrassShape>>,
    batches: Vec<Option<GpuBatch>>,
    free: Vec<u32>,
    /// Batches to draw this frame, sorted by model.
    visible: Vec<u32>,
    enabled: bool,
    stats: GrassStats,
}

impl GrassPass {
    pub(super) fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        shadows: bool,
    ) -> GrassPass {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("grass"),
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
        let grass_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("grass frame"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("grass"),
            bind_group_layouts: &[Some(frame_layout), Some(&layout), Some(&grass_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("grass"),
            source: wgpu::ShaderSource::Wgsl(grass_source(shadows).into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("grass"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let frame = GrassFrame::default();
        let frame_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("grass frame"),
            contents: bytemuck::bytes_of(&GrassFrameUniform::of(&frame)),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("grass frame"),
            layout: &grass_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            }],
        });
        GrassPass {
            layout,
            pipeline_layout,
            shader,
            pipeline: None,
            sampler,
            frame_buffer,
            frame_group,
            frame,
            names: HashMap::new(),
            models: Vec::new(),
            batches: Vec::new(),
            free: Vec::new(),
            visible: Vec::new(),
            enabled: true,
            stats: GrassStats::default(),
        }
    }

    fn model_index(&mut self, model: &str) -> usize {
        if let Some(&i) = self.names.get(model) {
            return i;
        }
        self.models.push(Vec::new());
        self.names.insert(model.to_owned(), self.models.len() - 1);
        self.models.len() - 1
    }

    /// Picks the batches to draw for a camera at `eye` and creates the
    /// pipeline when there is something to draw.
    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        color: wgpu::TextureFormat,
        view_proj: &Mat4,
        eye: Vec3,
    ) {
        self.visible.clear();
        self.stats.drawn = 0;
        self.stats.batches_drawn = 0;
        if !self.enabled {
            return;
        }
        let view = Frustum::sides(*view_proj);
        for (i, b) in self.batches.iter().enumerate() {
            let Some(b) = b else { continue };
            if self.models[b.model].is_empty() || !grass_visible(&b.bounds, eye, &view, &self.frame)
            {
                continue;
            }
            self.visible.push(i as u32);
            self.stats.drawn += u64::from(b.count);
        }
        self.stats.batches_drawn = self.visible.len() as u32;
        let batches = &self.batches;
        self.visible
            .sort_unstable_by_key(|&i| batches[i as usize].as_ref().map(|b| b.model));
        if self.visible.is_empty() || self.pipeline.is_some() {
            return;
        }
        self.pipeline = Some(
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("grass"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_grass"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(Vertex::layout()), Some(GrassInstance::layout())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    ..wgpu::PrimitiveState::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: super::DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_grass"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            }),
        );
    }

    /// Records the batches [`prepare`](Self::prepare) picked into `pass`
    /// (frame group already set). Leaves vertex buffer slot 1 and bind
    /// group 2 changed.
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(pipe) = &self.pipeline else { return };
        if self.visible.is_empty() {
            return;
        }
        pass.set_pipeline(pipe);
        pass.set_bind_group(2, &self.frame_group, &[]);
        let mut at = 0;
        while at < self.visible.len() {
            let Some(first) = &self.batches[self.visible[at] as usize] else {
                at += 1;
                continue;
            };
            let model = first.model;
            let end = self.visible[at..]
                .iter()
                .position(|&i| self.batches[i as usize].as_ref().map(|b| b.model) != Some(model))
                .map_or(self.visible.len(), |n| at + n);
            for s in self.models[model].iter().filter(|s| s.complete) {
                pass.set_bind_group(1, &s.bind_group, &[]);
                pass.set_vertex_buffer(0, s.vertices.slice(..));
                pass.set_index_buffer(s.indices.slice(..), s.format);
                for &i in &self.visible[at..end] {
                    if let Some(b) = &self.batches[i as usize] {
                        pass.set_vertex_buffer(1, b.instances.slice(..));
                        pass.draw_indexed(0..s.index_count, 0, 0..b.count);
                    }
                }
            }
            at = end;
        }
    }
}

impl Renderer {
    fn grass_bind_group(
        &self,
        diffuse: Option<&String>,
        uniform: &wgpu::Buffer,
    ) -> (wgpu::BindGroup, bool) {
        let (view, complete) = match diffuse.map(|p| self.textures.get(p)) {
            Some(Some(t)) => (t.color.clone(), true),
            Some(None) => (self.fallbacks.white.clone(), false),
            None => (self.fallbacks.white.clone(), true),
        };
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("grass"),
            layout: &self.grass.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.grass.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        (group, complete)
    }

    /// Uploads the shapes of grass model `path` (replacing them if known)
    /// and returns the textures they bind. Batches of a model draw once it
    /// is uploaded; until its texture is on the GPU (see
    /// [`refresh_grass_model`](Self::refresh_grass_model)) a shape is not
    /// drawn, so grass never shows as white cards.
    pub fn add_grass_model(&mut self, path: &str, model: &Model) -> Vec<String> {
        let height = model.bounds.map_or(1.0, |b| b.max.z.max(1.0));
        let mut shapes = Vec::new();
        let mut textures = Vec::new();
        for s in &model.shapes {
            // Model-root space, so one instance transform places every shape.
            let vertices: Vec<Vertex> = s
                .mesh
                .vertices
                .iter()
                .map(|v| Vertex {
                    position: s
                        .mesh
                        .transform
                        .transform_point3(Vec3::from_array(v.position))
                        .to_array(),
                    ..*v
                })
                .collect();
            let vertices = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("grass vertices"),
                    contents: bytemuck::cast_slice(&vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                });
            let indices = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("grass indices"),
                    contents: &s.mesh.indices.to_bytes(),
                    usage: wgpu::BufferUsages::INDEX,
                });
            let threshold = s
                .material
                .alpha
                .test
                .map_or(DEFAULT_GRASS_ALPHA_TEST, |t| t.threshold);
            let uniform = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("grass shape"),
                    contents: bytemuck::bytes_of(&GrassShapeUniform {
                        params: [
                            threshold,
                            height,
                            f32::from(u8::from(s.material.vertex_colors)),
                            0.0,
                        ],
                    }),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            let diffuse = s.material.textures.diffuse.clone();
            textures.extend(diffuse.clone());
            let (bind_group, complete) = self.grass_bind_group(diffuse.as_ref(), &uniform);
            shapes.push(GpuGrassShape {
                vertices,
                indices,
                format: s.mesh.indices.format(),
                index_count: s.mesh.indices.len() as u32,
                uniform,
                diffuse,
                bind_group,
                complete,
            });
        }
        let i = self.grass.model_index(path);
        self.grass.models[i] = shapes;
        textures.sort_unstable();
        textures.dedup();
        textures
    }

    /// Whether [`add_grass_model`](Self::add_grass_model) uploaded `path`.
    pub fn has_grass_model(&self, path: &str) -> bool {
        self.grass
            .names
            .get(path)
            .is_some_and(|&i| !self.grass.models[i].is_empty())
    }

    /// Rebinds the shapes of grass model `path` (after its textures
    /// arrived or were evicted).
    pub fn refresh_grass_model(&mut self, path: &str) {
        let Some(&i) = self.grass.names.get(path) else {
            return;
        };
        for k in 0..self.grass.models[i].len() {
            let s = &self.grass.models[i][k];
            let (group, complete) = self.grass_bind_group(s.diffuse.as_ref(), &s.uniform);
            let s = &mut self.grass.models[i][k];
            s.bind_group = group;
            s.complete = complete;
        }
    }

    /// Every texture of grass model `path` is bound.
    pub fn grass_model_complete(&self, path: &str) -> bool {
        self.grass
            .names
            .get(path)
            .is_some_and(|&i| self.grass.models[i].iter().all(|s| s.complete))
    }

    /// Uploads the instances of one grass model in one cell; `bounds`
    /// encloses them (see [`crate::grass::GrassMesh`]).
    pub fn upload_grass(&mut self, batch: &GrassBatch, bounds: Aabb) -> GrassId {
        let instances = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("grass instances"),
                contents: bytemuck::cast_slice(&batch.instances),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let gpu = GpuBatch {
            model: self.grass.model_index(&batch.model),
            instances,
            count: batch.instances.len() as u32,
            bounds,
        };
        self.grass.stats.instances += u64::from(gpu.count);
        self.grass.stats.batches += 1;
        match self.grass.free.pop() {
            Some(i) => {
                self.grass.batches[i as usize] = Some(gpu);
                GrassId(i)
            }
            None => {
                self.grass.batches.push(Some(gpu));
                GrassId(self.grass.batches.len() as u32 - 1)
            }
        }
    }

    /// Frees a batch.
    pub fn remove_grass(&mut self, id: GrassId) {
        if let Some(slot) = self.grass.batches.get_mut(id.0 as usize)
            && let Some(b) = slot.take()
        {
            self.grass.stats.instances -= u64::from(b.count);
            self.grass.stats.batches -= 1;
            self.grass.free.push(id.0);
        }
    }

    /// Time, fade distances and wind for the frames from now on.
    pub fn set_grass_frame(&mut self, frame: GrassFrame) {
        self.grass.frame = frame;
        self.queue.write_buffer(
            &self.grass.frame_buffer,
            0,
            bytemuck::bytes_of(&GrassFrameUniform::of(&frame)),
        );
    }

    pub fn grass_frame(&self) -> GrassFrame {
        self.grass.frame
    }

    /// Turns the grass pass on or off (uploaded grass is kept).
    pub fn set_grass_enabled(&mut self, on: bool) {
        self.grass.enabled = on;
    }

    /// Uploaded grass and what the last frame drew of it.
    pub fn grass_stats(&self) -> GrassStats {
        self.grass.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grass_shader_parses_and_validates() {
        let src = grass_shader_source();
        let module = naga::front::wgsl::parse_str(&src).expect("parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate");
    }

    fn struct_size(name: &str) -> Option<usize> {
        let module = naga::front::wgsl::parse_str(&grass_shader_source()).expect("parse");
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("layout");
        module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some(name))
            .map(|(h, _)| layouter[h].size as usize)
    }

    #[test]
    fn uniforms_match_the_shader() {
        assert_eq!(
            struct_size("GrassShape"),
            Some(size_of::<GrassShapeUniform>())
        );
        assert_eq!(
            struct_size("GrassFrame"),
            Some(size_of::<GrassFrameUniform>())
        );
        assert_eq!(
            struct_size("Frame"),
            Some(size_of::<crate::lights::FrameUniform>())
        );
    }

    #[test]
    fn the_frame_uniform_carries_time_fade_and_wind() {
        let u = GrassFrameUniform::of(&GrassFrame {
            time: 3.0,
            fade_start: 100.0,
            fade_range: 50.0,
            wind: 2.0,
        });
        assert_eq!(u.params, [3.0, 100.0, 50.0, 2.0]);
    }
}
