//! GPU side of water: one pipeline drawn after the opaque pass with the
//! depth buffer bound read-only, a unit quad instanced per plane, and one
//! uniform buffer per water style. When water shows, the opaque pass draws
//! into a scene texture of the pass's own; the water pass copies it into
//! the target (a full-screen triangle) and draws the water over it,
//! sampling the copy to refract and reflect. A child of `gpu`.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use wgpu::util::DeviceExt;

use super::{DEPTH_FORMAT, Renderer};
use crate::batch::InstanceRaw;
use crate::mesh::Vertex;
use crate::water::{SkyColors, WaterPlane, WaterStyle, WaterUniform, pick_related};

/// WGSL body of the water shader (see [`water_shader_source`]).
pub const WATER_SHADER_BODY: &str = include_str!("water.wgsl");

/// The water shader: the lighting shader's frame uniform, fog and ambient
/// declarations, then the water body.
pub fn water_shader_source() -> String {
    format!(
        "{}\n{}",
        super::terrain::shared_prelude(),
        WATER_SHADER_BODY
    )
}

/// Depth bias of the water pipeline: pulls water toward the camera
/// (reverse-Z: larger is nearer) so a plane at the land height does not
/// z-fight with the terrain.
pub(super) fn water_depth_bias() -> wgpu::DepthBiasState {
    wgpu::DepthBiasState {
        constant: 4,
        slope_scale: 1.5,
        clamp: 0.0,
    }
}

/// Blend of the water pass: premultiplied colour. The shader writes the
/// final colour times the vertex alpha of water meshes (1 on planes) and
/// that alpha, so a mesh fades into the scene at its edges; the target's
/// alpha is left as it was.
pub(super) fn water_blend() -> wgpu::BlendState {
    wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: super::KEEP_TARGET_ALPHA,
    }
}

/// Identifies an uploaded water plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WaterId(pub u32);

struct GpuStyle {
    style: Arc<WaterStyle>,
    uniform: wgpu::Buffer,
    /// Slots of the related waters (daytime, nighttime, underwater).
    related: [Option<usize>; 3],
}

/// The copy of the opaque scene the water samples, at the frame's size.
struct SceneCopy {
    view: wgpu::TextureView,
    size: (u32, u32),
}

struct GpuPlane {
    style: usize,
    model: InstanceRaw,
    min: Vec2,
    max: Vec2,
    height: f32,
}

/// What decides which style a water is drawn with this frame: the hour
/// and the plane the eye is under.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct WaterView {
    pub night: bool,
    /// Style slot of the plane the eye is under, if any.
    pub submerged: Option<usize>,
}

/// The eye under a plane: the surface height and the style slot the
/// under-water view takes its fog and image space from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Submersion {
    pub surface: f32,
    pub view: WaterView,
    pub under: usize,
}

pub(super) struct WaterPass {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pipeline: Option<wgpu::RenderPipeline>,
    /// Writes the water's depth (no colour) for the blended pass after it.
    depth_layout: wgpu::PipelineLayout,
    depth_pipeline: Option<wgpu::RenderPipeline>,
    /// Copies the scene texture into the target.
    blit: Option<wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    /// Clamped sampler of the scene copy.
    scene_sampler: wgpu::Sampler,
    scene: Option<SceneCopy>,
    quad_vertices: wgpu::Buffer,
    quad_indices: wgpu::Buffer,
    instances: wgpu::Buffer,
    instance_capacity: u64,
    styles: Vec<GpuStyle>,
    style_ids: HashMap<String, usize>,
    planes: Vec<Option<GpuPlane>>,
    /// Style of water meshes placed from NIFs (`BSWaterShaderProperty`).
    mesh_style: Option<usize>,
    /// Seconds, drives the normal-map scroll.
    time: f32,
    /// Hour and depth of the frame being drawn.
    view: WaterView,
}

fn quad_vertex(x: f32, y: f32) -> Vertex {
    Vertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
        tangent: [1.0, 0.0, 0.0, 1.0],
        uv: [x, y],
        color: [255; 4],
    }
}

impl WaterPass {
    pub(super) fn new(device: &wgpu::Device, frame_layout: &wgpu::BindGroupLayout) -> WaterPass {
        let vis = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water"),
            entries: &[
                super::uniform_entry(0, vis),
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
                super::texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                super::texture_entry(4),
                super::texture_entry(5),
                super::texture_entry(6),
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water"),
            bind_group_layouts: &[Some(frame_layout), Some(&layout)],
            immediate_size: 0,
        });
        let depth_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water depth"),
            bind_group_layouts: &[Some(frame_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water"),
            source: wgpu::ShaderSource::Wgsl(water_shader_source().into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("water"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..wgpu::SamplerDescriptor::default()
        });
        let scene_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("water scene"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let verts = [
            quad_vertex(0.0, 0.0),
            quad_vertex(1.0, 0.0),
            quad_vertex(1.0, 1.0),
            quad_vertex(0.0, 1.0),
        ];
        let quad_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("water quad"),
            contents: bytemuck::cast_slice(&verts),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let quad_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("water quad indices"),
            contents: bytemuck::cast_slice(&[0u16, 1, 2, 0, 2, 3]),
            usage: wgpu::BufferUsages::INDEX,
        });
        WaterPass {
            layout,
            pipeline_layout,
            shader,
            pipeline: None,
            depth_layout,
            depth_pipeline: None,
            blit: None,
            sampler,
            scene_sampler,
            scene: None,
            quad_vertices,
            quad_indices,
            instances: Renderer::instance_buffer(device, 64),
            instance_capacity: 64,
            styles: Vec::new(),
            style_ids: HashMap::new(),
            planes: Vec::new(),
            mesh_style: None,
            time: 0.0,
            view: WaterView::default(),
        }
    }

    /// The plane the eye at `eye` is under (see [`plane_over`]) and what
    /// follows from it.
    fn submersion(&self, eye: Vec3, night: bool) -> Option<Submersion> {
        let plane = plane_over(
            self.planes
                .iter()
                .flatten()
                .map(|p| (p.min, p.max, p.height, p)),
            eye,
        )?;
        let view = WaterView {
            night,
            submerged: Some(plane.style),
        };
        Some(Submersion {
            surface: plane.height,
            view,
            under: self.effective_style(plane.style, view),
        })
    }

    /// The planes with the style slot each is drawn with this frame,
    /// grouped by it.
    fn sorted_planes(&self) -> Vec<(usize, &GpuPlane)> {
        let mut planes: Vec<(usize, &GpuPlane)> = self
            .planes
            .iter()
            .flatten()
            .map(|p| (self.effective_style(p.style, self.view), p))
            .collect();
        planes.sort_by_key(|(s, _)| *s);
        planes
    }

    /// The style slot to draw style `slot` with this `view` (see
    /// [`effective_slot`]).
    fn effective_style(&self, slot: usize, view: WaterView) -> usize {
        let related = self.styles.get(slot).map(|g| &g.related);
        effective_slot(related, slot, view)
    }

    pub(super) fn live(&self) -> bool {
        self.planes.iter().any(Option::is_some)
    }

    pub(super) fn has_mesh_style(&self) -> bool {
        self.mesh_style.is_some()
    }

    /// The scene texture the opaque pass draws into when water shows:
    /// `color` format, `size`; made again when the size changes.
    fn scene_view(
        &mut self,
        device: &wgpu::Device,
        color: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> wgpu::TextureView {
        if let Some(s) = &self.scene
            && s.size == size
        {
            return s.view.clone();
        }
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("water scene"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: color,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        self.scene = Some(SceneCopy {
            view: view.clone(),
            size,
        });
        view
    }

    fn ensure_pipeline(&mut self, device: &wgpu::Device, color: wgpu::TextureFormat) {
        if self.pipeline.is_some() {
            return;
        }
        self.blit = Some(
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("water scene copy"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_blit"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_blit"),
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
        self.pipeline = Some(
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("water"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_water"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(Vertex::layout()), Some(InstanceRaw::layout())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    ..wgpu::PrimitiveState::default()
                },
                depth_stencil: Some(water_depth_state(false)),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_water"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color,
                        blend: Some(water_blend()),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            }),
        );
        self.depth_pipeline = Some(device.create_render_pipeline(
            &wgpu::RenderPipelineDescriptor {
                label: Some("water depth"),
                layout: Some(&self.depth_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_water"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(Vertex::layout()), Some(InstanceRaw::layout())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    ..wgpu::PrimitiveState::default()
                },
                depth_stencil: Some(water_depth_state(true)),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_water_depth"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color,
                        blend: None,
                        write_mask: wgpu::ColorWrites::empty(),
                    })],
                }),
                multiview_mask: None,
                cache: None,
            },
        ));
    }
}

/// Of the planes `(min, max, height, payload)` the one the eye is under:
/// inside its rectangle and below its surface; with several, the
/// lowest surface (the nearest above the eye).
fn plane_over<T>(planes: impl Iterator<Item = (Vec2, Vec2, f32, T)>, eye: Vec3) -> Option<T> {
    planes
        .filter(|(min, max, height, _)| {
            eye.z < *height
                && (min.x..=max.x).contains(&eye.x)
                && (min.y..=max.y).contains(&eye.y)
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|p| p.3)
}

/// The style slot to draw style `slot` with: its underwater water when
/// the eye is under it, else its daytime or nighttime one by the hour,
/// else itself (the related waters of `GNAM`, one step only).
fn effective_slot(related: Option<&[Option<usize>; 3]>, slot: usize, view: WaterView) -> usize {
    related
        .and_then(|r| pick_related(r, view.night, view.submerged == Some(slot)))
        .unwrap_or(slot)
}

/// The style slot a water mesh is drawn with: its water type's (`slot`,
/// when registered among `styles` slots), else the mesh style; `None`
/// leaves it undrawn.
fn mesh_style_of(slot: Option<u32>, mesh_style: Option<usize>, styles: usize) -> Option<usize> {
    slot.map(|s| s as usize)
        .filter(|&s| s < styles)
        .or(mesh_style)
}

/// Depth state of the water: tested against the opaque scene (reverse-Z,
/// biased toward the camera); `write` for the depth-only draw that hides
/// the blended surfaces under the water (#115).
pub(super) fn water_depth_state(write: bool) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(write),
        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
        stencil: wgpu::StencilState::default(),
        bias: water_depth_bias(),
    }
}

/// What the main pass hands the water pass.
pub(super) struct WaterFrame<'a> {
    pub view_proj: Mat4,
    pub screen: (u32, u32),
    pub sky: Option<SkyColors>,
    /// Water meshes from the frame plan: mesh, instance range, and the
    /// style slot of their water type (`None`: the mesh style).
    pub meshes: &'a [(crate::batch::MeshId, std::ops::Range<u32>, Option<u32>)],
}

impl Renderer {
    /// Registers a water style (deduplicated by name: registering one of
    /// the same name again replaces it) and returns its slot, for
    /// [`crate::batch::DrawItem::water`].
    pub fn register_water_style(&mut self, style: &Arc<WaterStyle>) -> u32 {
        self.water_style_slot(style) as u32
    }

    fn water_style_slot(&mut self, style: &Arc<WaterStyle>) -> usize {
        // The related waters first (they name no related waters of their
        // own that would be followed: one step only).
        let related = [
            &style.related.daytime,
            &style.related.nighttime,
            &style.related.underwater,
        ]
        .map(|r| r.as_ref().map(|r| self.related_slot(r)));
        if let Some(&i) = self.water.style_ids.get(&style.name) {
            self.water.styles[i].style = style.clone();
            self.water.styles[i].related = related;
            return i;
        }
        let uniform = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water style"),
            size: size_of::<WaterUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.water.styles.push(GpuStyle {
            style: style.clone(),
            uniform,
            related,
        });
        let i = self.water.styles.len() - 1;
        self.water.style_ids.insert(style.name.clone(), i);
        i
    }

    /// The slot of a related water: registered without following its own
    /// related waters.
    fn related_slot(&mut self, style: &Arc<WaterStyle>) -> usize {
        let mut plain = (**style).clone();
        plain.related = Default::default();
        let plain = Arc::new(plain);
        if let Some(&i) = self.water.style_ids.get(&plain.name) {
            // Registered already, maybe as a water of its own with
            // related waters: keep those.
            return i;
        }
        self.water_style_slot(&plain)
    }

    /// Uploads a water plane; its noise texture must be uploaded with
    /// [`upload_texture`](Self::upload_texture) to show ripples (flat water
    /// until then).
    pub fn add_water_plane(&mut self, plane: &WaterPlane) -> WaterId {
        let style = self.water_style_slot(&plane.style);
        self.water.planes.push(Some(GpuPlane {
            style,
            model: InstanceRaw::new(plane.model()),
            min: plane.min,
            max: plane.max,
            height: plane.height,
        }));
        WaterId(self.water.planes.len() as u32 - 1)
    }

    pub fn remove_water_plane(&mut self, id: WaterId) {
        if let Some(slot) = self.water.planes.get_mut(id.0 as usize) {
            *slot = None;
        }
    }

    /// Live water planes.
    pub fn water_plane_count(&self) -> usize {
        self.water.planes.iter().flatten().count()
    }

    /// The style water meshes of NIFs (`BSWaterShaderProperty`) use.
    pub fn set_mesh_water_style(&mut self, style: &Arc<WaterStyle>) {
        let slot = self.water_style_slot(style);
        self.water.mesh_style = Some(slot);
    }

    /// Where the eye is relative to the water this frame: the plane it is
    /// under, if any, and the related waters that follow from it and the
    /// hour (night when the sky has no sun up). Sets what the frame's
    /// water is drawn with.
    pub(super) fn water_submersion(&mut self, eye: Vec3, night: bool) -> Option<Submersion> {
        let sub = self.water.submersion(eye, night);
        self.water.view = sub.map_or(
            WaterView {
                night,
                submerged: None,
            },
            |s| s.view,
        );
        sub
    }

    /// The style (with its under-water fog and image space) the style
    /// slot `slot` stands for.
    pub(super) fn water_style_at(&self, slot: usize) -> Option<&Arc<WaterStyle>> {
        self.water.styles.get(slot).map(|g| &g.style)
    }

    /// Water animation clock, in seconds.
    pub fn set_water_time(&mut self, seconds: f32) {
        self.water.time = seconds;
    }

    /// Whether the noise texture of a style is on the GPU.
    pub fn water_style_ready(&self, style: &WaterStyle) -> bool {
        style
            .noise_textures
            .iter()
            .flatten()
            .all(|p| self.textures.contains_key(p))
    }

    /// Prepares the pipeline and instance data; call before the pass.
    pub(super) fn prepare_water(&mut self, frame: &WaterFrame<'_>) -> bool {
        if !self.water.live() && frame.meshes.is_empty() {
            return false;
        }
        self.water.ensure_pipeline(&self.device, self.color_format);
        self.water
            .scene_view(&self.device, self.color_format, frame.screen);
        let planes = self.water.sorted_planes();
        let raw: Vec<InstanceRaw> = planes.iter().map(|(_, p)| p.model).collect();
        let need = raw.len() as u64;
        if need > self.water.instance_capacity {
            self.water.instance_capacity = need.next_power_of_two();
            self.water.instances =
                Self::instance_buffer(&self.device, self.water.instance_capacity);
        }
        if need > 0 {
            self.queue
                .write_buffer(&self.water.instances, 0, bytemuck::cast_slice(&raw));
        }
        let inv = frame.view_proj.inverse();
        for gs in &self.water.styles {
            let u = gs
                .style
                .uniform(self.space, inv, frame.sky, self.water.time, frame.screen);
            self.queue
                .write_buffer(&gs.uniform, 0, bytemuck::bytes_of(&u));
        }
        true
    }

    /// The texture the opaque pass draws into when water shows (made by
    /// [`prepare_water`](Self::prepare_water)).
    pub(super) fn water_scene_view(&self) -> Option<wgpu::TextureView> {
        self.water.scene.as_ref().map(|s| s.view.clone())
    }

    fn water_bind_group(&self, style: usize, depth: &wgpu::TextureView) -> wgpu::BindGroup {
        let gs = &self.water.styles[style];
        let noise = |i: usize| {
            gs.style.noise_textures[i]
                .as_deref()
                .and_then(|p| self.textures.get(p))
                .map_or(&self.fallbacks.flat_normal, |t| &t.data)
        };
        let scene = self
            .water
            .scene
            .as_ref()
            .map_or(&self.fallbacks.white, |s| &s.view);
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water"),
            layout: &self.water.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: gs.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(noise(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.water.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(noise(1)),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(noise(2)),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(scene),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Sampler(&self.water.scene_sampler),
                },
            ],
        })
    }

    /// Records the water into `pass` (frame group set, instance slot 1 is
    /// switched here).
    pub(super) fn draw_water(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        depth: &wgpu::TextureView,
        frame: &WaterFrame<'_>,
        plan_instances: &wgpu::Buffer,
    ) {
        let (Some(pipe), Some(blit)) = (&self.water.pipeline, &self.water.blit) else {
            return;
        };
        // The opaque scene first: any style's group carries the copy.
        let Some(first) = self
            .water
            .planes
            .iter()
            .flatten()
            .map(|p| self.water.effective_style(p.style, self.water.view))
            .next()
            .or_else(|| {
                frame.meshes.iter().find_map(|m| {
                    mesh_style_of(m.2, self.water.mesh_style, self.water.styles.len())
                })
            })
            .map(|s| self.water.effective_style(s, self.water.view))
        else {
            return;
        };
        pass.set_pipeline(blit);
        pass.set_bind_group(1, &self.water_bind_group(first, depth), &[]);
        pass.draw(0..3, 0..1);
        pass.set_pipeline(pipe);
        self.draw_water_geometry(pass, frame, plan_instances, |pass, style| {
            pass.set_bind_group(1, &self.water_bind_group(style, depth), &[]);
        });
    }

    /// Records the water's depth into `pass` (frame group set; a pass
    /// whose depth is writable), so the blended surfaces drawn after it
    /// are hidden under the water.
    pub(super) fn draw_water_depth(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &WaterFrame<'_>,
        plan_instances: &wgpu::Buffer,
    ) {
        let Some(pipe) = &self.water.depth_pipeline else {
            return;
        };
        pass.set_pipeline(pipe);
        self.draw_water_geometry(pass, frame, plan_instances, |_, _| {});
    }

    /// Draws the planes (grouped by style) and the water meshes,
    /// `bind`ing each style before its draws.
    fn draw_water_geometry(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &WaterFrame<'_>,
        plan_instances: &wgpu::Buffer,
        mut bind: impl FnMut(&mut wgpu::RenderPass<'_>, usize),
    ) {
        // Planes, grouped by style (instances were sorted the same way).
        let planes = self.water.sorted_planes();
        if !planes.is_empty() {
            pass.set_vertex_buffer(0, self.water.quad_vertices.slice(..));
            pass.set_vertex_buffer(1, self.water.instances.slice(..));
            pass.set_index_buffer(self.water.quad_indices.slice(..), wgpu::IndexFormat::Uint16);
            let mut i = 0usize;
            while i < planes.len() {
                let style = planes[i].0;
                let mut j = i;
                while j < planes.len() && planes[j].0 == style {
                    j += 1;
                }
                bind(pass, style);
                pass.draw_indexed(0..6, 0, i as u32..j as u32);
                i = j;
            }
        }
        // Water meshes from NIFs, each with its water type's style, else
        // the mesh style.
        if !frame.meshes.is_empty() {
            pass.set_vertex_buffer(1, plan_instances.slice(..));
        }
        let mut bound = None;
        for (mesh, range, slot) in frame.meshes {
            let Some(style) = mesh_style_of(*slot, self.water.mesh_style, self.water.styles.len())
            else {
                continue;
            };
            let style = self.water.effective_style(style, self.water.view);
            let Some(m) = self.meshes.get(mesh.0 as usize).and_then(Option::as_ref) else {
                continue;
            };
            if bound != Some(style) {
                bind(pass, style);
                bound = Some(style);
            }
            pass.set_vertex_buffer(0, m.vertices.slice(..));
            pass.set_index_buffer(m.indices.slice(..), m.format);
            pass.draw_indexed(0..m.index_count, 0, range.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #110: a water mesh takes its water type's style; without one, or
    /// with an unknown slot, the mesh style; with neither it is not drawn.
    #[test]
    fn water_meshes_take_their_types_style_else_the_mesh_style() {
        assert_eq!(mesh_style_of(Some(2), Some(0), 3), Some(2));
        assert_eq!(mesh_style_of(None, Some(0), 3), Some(0));
        assert_eq!(mesh_style_of(Some(7), Some(0), 3), Some(0));
        assert_eq!(mesh_style_of(Some(1), None, 3), Some(1));
        assert_eq!(mesh_style_of(None, None, 3), None);
    }

    #[test]
    fn related_waters_take_over_by_the_hour_and_when_submerged() {
        let r = [Some(3), Some(4), Some(5)];
        let day = WaterView::default();
        let night = WaterView {
            night: true,
            submerged: None,
        };
        let under = WaterView {
            night: false,
            submerged: Some(0),
        };
        assert_eq!(effective_slot(Some(&r), 0, day), 3);
        assert_eq!(effective_slot(Some(&r), 0, night), 4);
        assert_eq!(effective_slot(Some(&r), 0, under), 5);
        // Submerged in another water: this one follows the hour only.
        assert_eq!(effective_slot(Some(&r), 1, under), 3);
        // No related waters, or none for the case: itself.
        assert_eq!(effective_slot(None, 7, night), 7);
        assert_eq!(effective_slot(Some(&[None, None, None]), 7, under), 7);
        assert_eq!(effective_slot(Some(&[Some(2), None, None]), 7, night), 7);
    }

    #[test]
    fn the_eye_is_under_the_lowest_plane_over_it() {
        let v = Vec2::new;
        let planes = vec![
            (v(0.0, 0.0), v(100.0, 100.0), 50.0, "high"),
            (v(0.0, 0.0), v(100.0, 100.0), 20.0, "low"),
            (v(200.0, 0.0), v(300.0, 100.0), 90.0, "beside"),
        ];
        let at = |x, y, z| plane_over(planes.iter().cloned(), Vec3::new(x, y, z));
        assert_eq!(at(10.0, 10.0, 0.0), Some("low"));
        // Over the low plane, under the high one.
        assert_eq!(at(10.0, 10.0, 30.0), Some("high"));
        assert_eq!(at(10.0, 10.0, 60.0), None);
        assert_eq!(at(250.0, 50.0, 0.0), Some("beside"));
        assert_eq!(at(150.0, 50.0, 0.0), None);
    }

    #[test]
    fn water_pipeline_biases_toward_the_camera() {
        let b = water_depth_bias();
        assert!(b.constant > 0 && b.slope_scale > 0.0);
    }

    #[test]
    fn water_blends_premultiplied_and_keeps_the_target_alpha() {
        let b = water_blend();
        assert_eq!(b.color.src_factor, wgpu::BlendFactor::One);
        assert_eq!(b.color.dst_factor, wgpu::BlendFactor::OneMinusSrcAlpha);
        assert_eq!(
            (b.alpha.src_factor, b.alpha.dst_factor),
            (wgpu::BlendFactor::Zero, wgpu::BlendFactor::One)
        );
    }

    #[test]
    fn shader_constants_match_the_cpu_model() {
        let src = water_shader_source();
        assert!(src.contains(&format!(
            "const SHORE_FADE: f32 = {:?};",
            crate::water::SHORE_FADE
        )));
        assert!(src.contains("const NO_SCENE_PATH: f32 = 1.0e5;"));
        assert_eq!(crate::water::NO_SCENE_PATH, 1.0e5);
    }

    /// #116: from below is decided by the surface normal, not by the eye
    /// height against the fragment's.
    #[test]
    fn from_below_uses_the_surface_normal() {
        let src = water_shader_source();
        assert!(src.contains(
            "fn seen_from_below(normal: vec3<f32>, at: vec3<f32>, eye: vec3<f32>) -> bool"
        ));
        assert!(src.contains("seen_from_below(in.normal, in.world, frame.eye.xyz)"));
        assert!(!src.contains("frame.eye.z < in.world.z"));
    }

    /// The shader's optics constants are the CPU model's.
    #[test]
    fn under_water_optics_constants_match_the_cpu_model() {
        let src = water_shader_source();
        assert!(src.contains(&format!(
            "const WATER_INDEX: f32 = {:?};",
            crate::water::WATER_INDEX
        )));
        assert!(src.contains("const AIR_WATER_F0: f32 = 0.02;"));
        assert!(src.contains("fn from_below(cos_water: f32) -> f32"));
        assert!(src.contains("frame.counts.w != 0u"));
    }

    /// #209: stream meshes flow along their UVs; the shader reads the
    /// mark the loader sets.
    #[test]
    fn stream_meshes_flow_along_their_uvs() {
        let src = water_shader_source();
        assert!(src.contains("@location(3) uv: vec2<f32>"));
        assert!(src.contains("o.flowing = select(0.0, 1.0, v.color.r < 0.5);"));
        assert_eq!(crate::model::WATER_FLOW_RED, 0);
        assert!(src.contains("select(planar, along, flowing > 0.5)"));
    }

    /// Nit of #210: under the surface the water hides no blended surface.
    #[test]
    fn the_depth_write_skips_the_surface_seen_from_below() {
        let src = water_shader_source();
        let depth = &src[src.find("fn fs_water_depth").unwrap()..];
        let depth = &depth[..depth.find("\n}\n").unwrap()];
        assert!(depth.contains("seen_from_below(in.normal, in.world, frame.eye.xyz)"));
    }

    #[test]
    fn water_shader_parses_and_validates() {
        let src = water_shader_source();
        assert!(src.contains("struct Frame") && src.contains("fn apply_fog"));
        let module = naga::front::wgsl::parse_str(&src).expect("parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate");
    }

    #[test]
    fn water_uniform_matches_the_rust_block() {
        let module = naga::front::wgsl::parse_str(&water_shader_source()).expect("parse");
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("layout");
        let size = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Water"))
            .map(|(h, _)| layouter[h].size as usize);
        assert_eq!(size, Some(size_of::<WaterUniform>()));
    }
}
