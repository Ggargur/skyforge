//! GPU side of distant LOD: one pipeline per cull mode, a vertex and index
//! buffer plus texture bind group per shape, and the mask of cells drawn
//! at full detail. A child of `gpu`, so it reaches the renderer's texture
//! table directly.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use super::{Renderer, texture_entry, uniform_entry};
use crate::lod::{Fade, Grid, LodShape};
use crate::lod_trees::{TreeBillboards, TreeInstance};
use crate::mesh::{Aabb, Vertex};
use crate::view_cull::Frustum;

/// Identifies an uploaded LOD shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LodId(pub u32);

/// Identifies the uploaded tree billboards of one block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TreeLodId(pub u32);

/// Alpha-test threshold of tree billboards.
pub const TREE_ALPHA_TEST: f32 = 0.5;

/// WGSL body of the LOD shader (see [`lod_shader_source`]).
pub const LOD_SHADER_BODY: &str = include_str!("lod.wgsl");

/// The LOD shader: the lighting shader's frame declarations, fog and
/// ambient, then the LOD body.
pub fn lod_shader_source() -> String {
    lod_source(true)
}

/// [`lod_shader_source`] with or without the sun's shadow maps.
pub(super) fn lod_source(shadows: bool) -> String {
    format!(
        "{}\n{}\n{}",
        super::terrain::shared_prelude(),
        super::shadow_pass::shadow_source(shadows),
        LOD_SHADER_BODY
    )
}

/// Side of the square window of cells the mask covers.
pub const MASK_SIZE: i32 = 32;

/// Flag bits of [`LodShapeUniform`], mirrored in `lod.wgsl`.
pub mod lod_flags {
    pub const MODEL_SPACE: u32 = 1;
    pub const ALPHA_TEST: u32 = 2;
    pub const CLIP: u32 = 4;
    pub const NORMAL_MAP: u32 = 8;
    pub const TWO_SIDED: u32 = 16;
}

/// Per-shape uniform, mirrored by `LodShape` in `lod.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct LodShapeUniform {
    pub flags: [u32; 4],
    pub params: [f32; 4],
}

impl LodShapeUniform {
    pub fn of(s: &LodShape) -> LodShapeUniform {
        let mut f = 0;
        let mut set = |on: bool, bit: u32| {
            if on {
                f |= bit;
            }
        };
        set(
            s.model_space_normals && s.normal.is_some(),
            lod_flags::MODEL_SPACE,
        );
        set(s.alpha_test.is_some(), lod_flags::ALPHA_TEST);
        set(s.clip_loaded, lod_flags::CLIP);
        set(s.normal.is_some(), lod_flags::NORMAL_MAP);
        set(s.two_sided, lod_flags::TWO_SIDED);
        LodShapeUniform {
            flags: [f, 0, 0, 0],
            params: [s.alpha_test.unwrap_or(0.0), 1.0, 0.0, 0.0],
        }
    }

    /// The uniform of tree billboards.
    pub fn trees() -> LodShapeUniform {
        LodShapeUniform {
            flags: [lod_flags::ALPHA_TEST, 0, 0, 0],
            params: [TREE_ALPHA_TEST, 1.0, 0.0, 0.0],
        }
    }

    /// With `fade` applied.
    pub fn faded(mut self, fade: Fade) -> LodShapeUniform {
        self.params[1] = fade.amount;
        self.params[2] = if fade.invert { 1.0 } else { 0.0 };
        self
    }
}

/// The landscape noise texture terrain LOD is modulated with.
pub const LOD_NOISE_TEXTURE: &str = "textures/terrain/noise.dds";

/// The cell mask uniform, mirrored by `LodMask` in `lod.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct LodMaskUniform {
    /// South-west cell of the window (x, y), 1 when the noise texture is
    /// bound, unused.
    pub origin: [i32; 4],
    /// One bit per cell, row-major from the south-west.
    pub bits: [u32; 32],
    /// The same, for the cells whose models are still loading: their LOD
    /// trees are drawn.
    pub waiting: [u32; 32],
}

impl LodMaskUniform {
    /// The mask for `cells` in the window centred on `centre`; cells
    /// outside the window are dropped (they cannot be loaded that far out).
    pub fn new(centre: Grid, cells: impl IntoIterator<Item = Grid>) -> LodMaskUniform {
        let origin = (centre.0 - MASK_SIZE / 2, centre.1 - MASK_SIZE / 2);
        let origin = [origin.0, origin.1, 0, 0];
        LodMaskUniform {
            origin,
            bits: mask_bits(origin, cells),
            waiting: [0; 32],
        }
    }

    /// Marks `cells` as still waiting for their models.
    pub fn waiting(mut self, cells: impl IntoIterator<Item = Grid>) -> LodMaskUniform {
        self.waiting = mask_bits(self.origin, cells);
        self
    }

    /// Whether the mask hides the LOD trees of `cell` (the shader's
    /// `trees_hidden`).
    pub fn hides_trees(&self, cell: Grid) -> bool {
        let waiting = LodMaskUniform {
            bits: self.waiting,
            ..*self
        };
        self.hides(cell) && !waiting.hides(cell)
    }

    /// Whether the mask hides `cell` (the shader's `cell_loaded`).
    pub fn hides(&self, cell: Grid) -> bool {
        let (dx, dy) = (cell.0 - self.origin[0], cell.1 - self.origin[1]);
        if !(0..MASK_SIZE).contains(&dx) || !(0..MASK_SIZE).contains(&dy) {
            return false;
        }
        let bit = (dy * MASK_SIZE + dx) as usize;
        self.bits[bit / 32] & (1 << (bit % 32)) != 0
    }
}

/// One bit per cell of the window at `origin`.
fn mask_bits(origin: [i32; 4], cells: impl IntoIterator<Item = Grid>) -> [u32; 32] {
    let mut bits = [0u32; 32];
    for (x, y) in cells {
        let (dx, dy) = (x - origin[0], y - origin[1]);
        if (0..MASK_SIZE).contains(&dx) && (0..MASK_SIZE).contains(&dy) {
            let bit = (dy * MASK_SIZE + dx) as usize;
            bits[bit / 32] |= 1 << (bit % 32);
        }
    }
    bits
}

struct GpuLod {
    bounds: Aabb,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    format: wgpu::IndexFormat,
    index_count: u32,
    uniform: wgpu::Buffer,
    /// What `uniform` holds without a fade.
    base: LodShapeUniform,
    diffuse: Option<String>,
    normal: Option<String>,
    two_sided: bool,
    bind_group: wgpu::BindGroup,
    complete: bool,
    /// Index ranges drawn; empty while hidden.
    ranges: Vec<Range<u32>>,
}

struct GpuTrees {
    bounds: Aabb,
    uniform: wgpu::Buffer,
    instances: wgpu::Buffer,
    count: u32,
    atlas: String,
    bind_group: wgpu::BindGroup,
    complete: bool,
    shown: bool,
}

/// What the last frame drew.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LodStats {
    /// Shapes with something to draw, and those in the view.
    pub shapes: u32,
    pub shapes_drawn: u32,
    /// Tree blocks shown, those in the view, and their billboards.
    pub tree_blocks: u32,
    pub tree_blocks_drawn: u32,
    pub trees_drawn: u64,
}

pub(super) struct LodPass {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    /// Back-face culled and two-sided.
    pipelines: Option<[wgpu::RenderPipeline; 2]>,
    tree_pipeline: Option<wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    mask_buffer: wgpu::Buffer,
    mask_layout: wgpu::BindGroupLayout,
    mask_group: wgpu::BindGroup,
    /// The last mask written (its noise flag follows `noise`).
    mask: LodMaskUniform,
    noise_sampler: wgpu::Sampler,
    /// The noise texture, once bound.
    noise: Option<String>,
    shapes: Vec<Option<GpuLod>>,
    free: Vec<u32>,
    trees: Vec<Option<GpuTrees>>,
    free_trees: Vec<u32>,
    /// Shapes and tree blocks in the view this frame (reused buffers).
    visible: Vec<u32>,
    visible_trees: Vec<u32>,
    stats: LodStats,
}

impl LodPass {
    pub(super) fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        no_noise: &wgpu::TextureView,
        shadows: bool,
    ) -> LodPass {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lod"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(3, wgpu::ShaderStages::VERTEX_FRAGMENT),
            ],
        });
        let mask_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lod mask"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lod"),
            bind_group_layouts: &[Some(frame_layout), Some(&layout), Some(&mask_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lod"),
            source: wgpu::ShaderSource::Wgsl(lod_source(shadows).into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lod"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..wgpu::SamplerDescriptor::default()
        });
        let mask = LodMaskUniform::new((0, 0), []);
        let mask_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("lod mask"),
            contents: bytemuck::bytes_of(&mask),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let noise_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lod noise"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..wgpu::SamplerDescriptor::default()
        });
        let mask_group =
            mask_bind_group(device, &mask_layout, &mask_buffer, no_noise, &noise_sampler);
        LodPass {
            layout,
            pipeline_layout,
            shader,
            pipelines: None,
            tree_pipeline: None,
            sampler,
            mask_buffer,
            mask_layout,
            mask_group,
            mask,
            noise_sampler,
            noise: None,
            shapes: Vec::new(),
            free: Vec::new(),
            trees: Vec::new(),
            free_trees: Vec::new(),
            visible: Vec::new(),
            visible_trees: Vec::new(),
            stats: LodStats::default(),
        }
    }

    pub(super) fn live(&self) -> bool {
        self.shapes.iter().flatten().any(|s| !s.ranges.is_empty())
            || self.trees.iter().flatten().any(|t| t.shown)
    }

    /// Picks the shapes and tree blocks in the view of `view_proj`.
    pub(super) fn prepare(&mut self, view_proj: &glam::Mat4) {
        let view = Frustum::sides(*view_proj);
        self.visible.clear();
        self.visible_trees.clear();
        let mut stats = LodStats::default();
        for (i, s) in self.shapes.iter().enumerate() {
            let Some(s) = s else { continue };
            if s.ranges.is_empty() {
                continue;
            }
            stats.shapes += 1;
            if view.sees_box(&s.bounds) {
                self.visible.push(i as u32);
            }
        }
        for (i, t) in self.trees.iter().enumerate() {
            let Some(t) = t else { continue };
            if !t.shown {
                continue;
            }
            stats.tree_blocks += 1;
            if view.sees_box(&t.bounds) {
                self.visible_trees.push(i as u32);
                stats.trees_drawn += u64::from(t.count);
            }
        }
        stats.shapes_drawn = self.visible.len() as u32;
        stats.tree_blocks_drawn = self.visible_trees.len() as u32;
        self.stats = stats;
    }

    pub(super) fn ensure_pipeline(&mut self, device: &wgpu::Device, color: wgpu::TextureFormat) {
        if self.pipelines.is_some() {
            return;
        }
        let make = |cull: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("lod"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_lod"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(Vertex::layout())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: cull,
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
                    entry_point: Some("fs_lod"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        self.pipelines = Some([make(Some(wgpu::Face::Back)), make(None)]);
        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: TreeInstance::STRIDE,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32x2,
                2 => Unorm16x4,
            ],
        };
        self.tree_pipeline = Some(
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("lod trees"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_tree"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(instance_layout)],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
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
                    entry_point: Some("fs_tree"),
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

    /// Records every shape and tree block in the view (see
    /// [`Self::prepare`]) into `pass` (frame group already set).
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(pipes) = &self.pipelines else { return };
        pass.set_bind_group(2, &self.mask_group, &[]);
        for two_sided in [false, true] {
            pass.set_pipeline(&pipes[usize::from(two_sided)]);
            for &i in &self.visible {
                let Some(Some(s)) = self.shapes.get(i as usize) else {
                    continue;
                };
                if s.two_sided != two_sided || s.ranges.is_empty() {
                    continue;
                }
                pass.set_bind_group(1, &s.bind_group, &[]);
                pass.set_vertex_buffer(0, s.vertices.slice(..));
                pass.set_index_buffer(s.indices.slice(..), s.format);
                for r in &s.ranges {
                    let r = r.start.min(s.index_count)..r.end.min(s.index_count);
                    if !r.is_empty() {
                        pass.draw_indexed(r, 0, 0..1);
                    }
                }
            }
        }
        if let Some(pipe) = &self.tree_pipeline
            && !self.visible_trees.is_empty()
        {
            pass.set_pipeline(pipe);
            for &i in &self.visible_trees {
                let Some(Some(t)) = self.trees.get(i as usize) else {
                    continue;
                };
                pass.set_bind_group(1, &t.bind_group, &[]);
                pass.set_vertex_buffer(0, t.instances.slice(..));
                pass.draw(0..6, 0..t.count);
            }
        }
    }
}

fn mask_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
    noise: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("lod mask"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(noise),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

impl Renderer {
    fn lod_bind_group(
        &self,
        diffuse: Option<&String>,
        normal: Option<&String>,
        uniform: &wgpu::Buffer,
    ) -> (wgpu::BindGroup, bool) {
        let mut complete = true;
        let mut pick = |path: Option<&String>, fallback: &wgpu::TextureView, color: bool| match path
        {
            Some(p) => match self.textures.get(p) {
                Some(v) if color => v.color.clone(),
                Some(v) => v.data.clone(),
                None => {
                    complete = false;
                    fallback.clone()
                }
            },
            None => fallback.clone(),
        };
        let d = pick(diffuse, &self.fallbacks.white, true);
        let n = pick(normal, &self.fallbacks.flat_normal, false);
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lod"),
            layout: &self.lod.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&d),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&n),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.lod.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        (group, complete)
    }

    /// Uploads one LOD shape, not drawn until [`Self::set_lod_ranges`]
    /// gives it something to draw.
    pub fn upload_lod(&mut self, shape: &LodShape) -> LodId {
        let vertices = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lod vertices"),
                contents: bytemuck::cast_slice(&shape.mesh.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let indices = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lod indices"),
                contents: &shape.mesh.indices.to_bytes(),
                usage: wgpu::BufferUsages::INDEX,
            });
        let base = LodShapeUniform::of(shape);
        let uniform = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lod shape"),
                contents: bytemuck::bytes_of(&base),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
        let (bind_group, complete) =
            self.lod_bind_group(shape.diffuse.as_ref(), shape.normal.as_ref(), &uniform);
        let gpu = GpuLod {
            bounds: shape.bounds,
            vertices,
            indices,
            format: shape.mesh.indices.format(),
            index_count: shape.mesh.indices.len() as u32,
            uniform,
            base,
            diffuse: shape.diffuse.clone(),
            normal: shape.normal.clone(),
            two_sided: shape.two_sided,
            bind_group,
            complete,
            ranges: Vec::new(),
        };
        match self.lod.free.pop() {
            Some(i) => {
                self.lod.shapes[i as usize] = Some(gpu);
                LodId(i)
            }
            None => {
                self.lod.shapes.push(Some(gpu));
                LodId(self.lod.shapes.len() as u32 - 1)
            }
        }
    }

    /// Frees a LOD shape.
    pub fn remove_lod(&mut self, id: LodId) {
        if let Some(slot) = self.lod.shapes.get_mut(id.0 as usize)
            && slot.take().is_some()
        {
            self.lod.free.push(id.0);
        }
    }

    /// The index ranges of `id` to draw (empty: hidden).
    pub fn set_lod_ranges(&mut self, id: LodId, ranges: Vec<Range<u32>>) {
        if let Some(Some(s)) = self.lod.shapes.get_mut(id.0 as usize) {
            s.ranges = ranges;
        }
    }

    /// Every texture of the shape is bound (no fallback left).
    pub fn lod_complete(&self, id: LodId) -> bool {
        self.lod
            .shapes
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .is_some_and(|s| s.complete)
    }

    /// Rebinds shapes whose textures arrived or were evicted.
    pub fn refresh_lod(&mut self, ids: impl IntoIterator<Item = LodId>) {
        for id in ids {
            let Some(Some(s)) = self.lod.shapes.get(id.0 as usize) else {
                continue;
            };
            let (group, complete) =
                self.lod_bind_group(s.diffuse.as_ref(), s.normal.as_ref(), &s.uniform);
            if let Some(Some(s)) = self.lod.shapes.get_mut(id.0 as usize) {
                s.bind_group = group;
                s.complete = complete;
            }
        }
    }

    /// Sets the cells drawn at full detail, over which terrain LOD is
    /// discarded.
    pub fn set_lod_mask(&mut self, mask: &LodMaskUniform) {
        self.lod.mask = *mask;
        self.write_lod_mask();
    }

    fn write_lod_mask(&mut self) {
        let mut m = self.lod.mask;
        m.origin[2] = i32::from(self.lod.noise.is_some());
        self.queue
            .write_buffer(&self.lod.mask_buffer, 0, bytemuck::bytes_of(&m));
    }

    /// Binds the uploaded texture `path` as the terrain LOD noise (`None`
    /// or a texture not uploaded: no noise). Returns whether it is bound.
    pub fn set_lod_noise(&mut self, path: Option<&str>) -> bool {
        let view = path.and_then(|p| self.textures.get(p).map(|v| (p, v.data.clone())));
        let (noise, view) = match view {
            Some((p, v)) => (Some(p.to_owned()), v),
            None => (None, self.fallbacks.grey.clone()),
        };
        if noise == self.lod.noise {
            return noise.is_some();
        }
        self.lod.mask_group = mask_bind_group(
            &self.device,
            &self.lod.mask_layout,
            &self.lod.mask_buffer,
            &view,
            &self.lod.noise_sampler,
        );
        self.lod.noise = noise;
        self.write_lod_mask();
        self.lod.noise.is_some()
    }

    /// The bound noise texture.
    pub fn lod_noise(&self) -> Option<&str> {
        self.lod.noise.as_deref()
    }

    /// Live LOD shapes and tree blocks (drawn or not).
    pub fn lod_count(&self) -> usize {
        self.lod.shapes.iter().flatten().count() + self.lod.trees.iter().flatten().count()
    }

    /// What the last frame's LOD pass drew.
    pub fn lod_stats(&self) -> LodStats {
        self.lod.stats
    }

    /// Uploads the tree billboards of one block, not drawn until shown.
    pub fn upload_tree_lod(&mut self, trees: &TreeBillboards) -> TreeLodId {
        let instances = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lod tree instances"),
                contents: bytemuck::cast_slice(&trees.instances),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let uniform = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lod trees"),
                contents: bytemuck::bytes_of(&LodShapeUniform::trees()),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
        let (bind_group, complete) = self.lod_bind_group(Some(&trees.atlas), None, &uniform);
        let gpu = GpuTrees {
            bounds: trees.bounds,
            uniform,
            instances,
            count: trees.instances.len() as u32,
            atlas: trees.atlas.clone(),
            bind_group,
            complete,
            shown: false,
        };
        match self.lod.free_trees.pop() {
            Some(i) => {
                self.lod.trees[i as usize] = Some(gpu);
                TreeLodId(i)
            }
            None => {
                self.lod.trees.push(Some(gpu));
                TreeLodId(self.lod.trees.len() as u32 - 1)
            }
        }
    }

    /// Frees the billboards of a block.
    pub fn remove_tree_lod(&mut self, id: TreeLodId) {
        if let Some(slot) = self.lod.trees.get_mut(id.0 as usize)
            && slot.take().is_some()
        {
            self.lod.free_trees.push(id.0);
        }
    }

    /// Draws a LOD shape dithered by `fade` ([`Fade::OPAQUE`]: whole).
    pub fn set_lod_fade(&mut self, id: LodId, fade: Fade) {
        if let Some(Some(s)) = self.lod.shapes.get(id.0 as usize) {
            self.queue
                .write_buffer(&s.uniform, 0, bytemuck::bytes_of(&s.base.faded(fade)));
        }
    }

    /// Draws the billboards of a block dithered by `fade`.
    pub fn set_tree_lod_fade(&mut self, id: TreeLodId, fade: Fade) {
        if let Some(Some(t)) = self.lod.trees.get(id.0 as usize) {
            self.queue.write_buffer(
                &t.uniform,
                0,
                bytemuck::bytes_of(&LodShapeUniform::trees().faded(fade)),
            );
        }
    }

    /// Starts or stops drawing the billboards of a block.
    pub fn show_tree_lod(&mut self, id: TreeLodId, shown: bool) {
        if let Some(Some(t)) = self.lod.trees.get_mut(id.0 as usize) {
            t.shown = shown;
        }
    }

    /// Rebinds tree blocks whose atlas arrived or was evicted.
    pub fn refresh_tree_lod(&mut self, ids: impl IntoIterator<Item = TreeLodId>) {
        for id in ids {
            let Some(Some(t)) = self.lod.trees.get(id.0 as usize) else {
                continue;
            };
            let (group, complete) = self.lod_bind_group(Some(&t.atlas), None, &t.uniform);
            if let Some(Some(t)) = self.lod.trees.get_mut(id.0 as usize) {
                t.bind_group = group;
                t.complete = complete;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lod_shader_parses_and_validates() {
        let src = lod_shader_source();
        let module = naga::front::wgsl::parse_str(&src).expect("parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate");
    }

    fn struct_size(name: &str) -> Option<usize> {
        let module = naga::front::wgsl::parse_str(&lod_shader_source()).expect("parse");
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
        assert_eq!(struct_size("LodShape"), Some(size_of::<LodShapeUniform>()));
        assert_eq!(struct_size("LodMask"), Some(size_of::<LodMaskUniform>()));
        assert_eq!(
            struct_size("Frame"),
            Some(size_of::<crate::lights::FrameUniform>())
        );
    }

    #[test]
    fn a_waiting_cell_keeps_its_trees() {
        let mask = LodMaskUniform::new((0, 0), [(0, 0), (1, 0)]).waiting([(1, 0)]);
        assert!(mask.hides((1, 0)), "its terrain LOD goes");
        assert!(mask.hides_trees((0, 0)));
        assert!(!mask.hides_trees((1, 0)));
        assert!(!mask.hides_trees((2, 0)));
    }

    #[test]
    fn the_mask_marks_cells_around_its_centre() {
        let m = LodMaskUniform::new((5, -3), [(5, -3), (4, -2), (-11, -19), (100, 0)]);
        assert_eq!(m.origin[..2], [-11, -19]);
        assert!(m.hides((5, -3)) && m.hides((4, -2)) && m.hides((-11, -19)));
        assert!(!m.hides((100, 0)), "outside the window");
        assert!(!m.hides((6, -3)));
        assert_eq!(m.bits.iter().map(|b| b.count_ones()).sum::<u32>(), 3);
        // The shader's word/bit split: bit 0 is the south-west cell.
        assert_eq!(m.bits[0] & 1, 1);
    }

    #[test]
    fn shape_flags() {
        let shape = LodShape {
            mesh: crate::mesh::PackedMesh {
                vertices: Vec::new(),
                indices: crate::mesh::Indices::U16(Vec::new()),
                bounds: None,
                transform: glam::Mat4::IDENTITY,
            },
            cells: Vec::new(),
            diffuse: Some("a".into()),
            normal: Some("b".into()),
            model_space_normals: true,
            alpha_test: Some(0.5),
            two_sided: false,
            clip_loaded: true,
            bounds: crate::mesh::Aabb {
                min: glam::Vec3::ZERO,
                max: glam::Vec3::ZERO,
            },
        };
        let u = LodShapeUniform::of(&shape);
        assert_eq!(
            u.flags[0],
            lod_flags::MODEL_SPACE
                | lod_flags::ALPHA_TEST
                | lod_flags::CLIP
                | lod_flags::NORMAL_MAP
        );
        assert_eq!(u.params[0], 0.5);
    }
}
