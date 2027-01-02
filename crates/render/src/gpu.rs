//! GPU side: device setup, pipelines, resource uploads and frame drawing.

use glam::Vec3;
use std::collections::HashMap;
use std::sync::Arc;

use wgpu::util::DeviceExt;

use crate::batch::{
    BloodInstanceRaw, FramePlan, InstanceRaw, MaterialId, MeshId, SkinnedInstanceRaw,
};
use crate::camera::FlyCamera;
use crate::error::{RenderError, Result};
use crate::lights::{FrameUniform, Lighting, ShadingSpace};
use crate::map_picture::{MapPicture, MapShot};
use crate::material::{Material, PipelineKey};
use crate::mesh::{PackedMesh, Vertex};
use crate::skin::SkinVertex;
use crate::texture::TextureUpload;

#[path = "grade_gpu.rs"]
mod grade_pass;
#[path = "grass_gpu.rs"]
mod grass_pass;
#[path = "lod_gpu.rs"]
mod lod_pass;
#[path = "precipitation_gpu.rs"]
mod precipitation_pass;
#[path = "screen_blood_gpu.rs"]
mod screen_blood_pass;
#[path = "sky_gpu.rs"]
mod sky_pass;
#[path = "soft_gpu.rs"]
mod soft_pass;
#[path = "terrain_gpu.rs"]
mod terrain;
#[path = "water_gpu.rs"]
mod water_pass;
pub use grass_pass::{GrassId, GrassStats, grass_shader_source};
pub use lod_pass::{
    LOD_NOISE_TEXTURE, LodId, LodMaskUniform, LodStats, TreeLodId, lod_shader_source,
};
pub use precipitation_pass::{PRECIPITATION_SLOTS, precipitation_shader_source};
pub use sky_pass::sky_shader_source;
pub use terrain::{TerrainId, terrain_shader_source};
pub use water_pass::{WaterId, water_shader_source};

/// Depth format (reverse-Z: cleared to 0, nearer is greater).
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// WGSL source of the lighting shader.
pub const SHADER: &str = include_str!("shader.wgsl");

/// Bound for a face detail map not loaded (yet): the blank map's value,
/// which the shader's detail scaling leaves unchanged.
const DETAIL_FALLBACK: [u8; 4] = {
    let [r, g, b] = crate::material::BLANK_DETAIL;
    [r, g, b, 255]
};

/// Adapter, device and queue.
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    /// Picks an adapter (compatible with `surface` when given) and opens a
    /// device, enabling BC texture compression when available.
    pub async fn new(instance: wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Result<Gpu> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: surface,
                ..wgpu::RequestAdapterOptions::default()
            })
            .await
            .map_err(|e| RenderError::Gpu(format!("no adapter: {e}")))?;
        let required_features = adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("sky-render"),
                required_features,
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..wgpu::DeviceDescriptor::default()
            })
            .await
            .map_err(|e| RenderError::Gpu(format!("device: {e}")))?;
        Ok(Gpu {
            instance,
            adapter,
            device,
            queue,
        })
    }

    /// Headless device (no surface).
    pub async fn headless() -> Result<Gpu> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        Gpu::new(instance, None).await
    }

    /// Human-readable adapter description.
    pub fn adapter_name(&self) -> String {
        let i = self.adapter.get_info();
        format!("{} ({:?}, {})", i.name, i.backend, i.driver)
    }
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    /// Second vertex stream of skinned meshes.
    skin: Option<wgpu::Buffer>,
    indices: wgpu::Buffer,
    index_count: u32,
    format: wgpu::IndexFormat,
}

struct GpuMaterial {
    material: Material,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// Every referenced texture was bound (no fallback left).
    complete: bool,
}

/// Both views of one uploaded texture.
struct GpuTexture {
    /// View for colour slots (diffuse, glow): raw UNORM in gamma shading,
    /// sRGB-decoding in linear shading.
    color: wgpu::TextureView,
    /// Raw view for data slots (normal maps).
    data: wgpu::TextureView,
    /// The texture itself, for one written in place
    /// ([`Renderer::write_rgba_texture`]).
    texture: wgpu::Texture,
    /// A cube map's, as a cube; `color` and `data` are then its first
    /// face, so that one where a flat texture belongs (land, water, the
    /// sky) binds like any other.
    cube: Option<wgpu::TextureView>,
}

struct Fallbacks {
    white: wgpu::TextureView,
    /// Neutral for the overlay blend (a face tint map not loaded yet).
    grey: wgpu::TextureView,
    /// Neutral for the face detail map (one not loaded yet).
    blank_detail: wgpu::TextureView,
    flat_normal: wgpu::TextureView,
    black: wgpu::TextureView,
    /// No reflection (a cube map not loaded yet, or none).
    black_cube: wgpu::TextureView,
}

/// Owns pipelines and uploaded resources; draws [`FramePlan`]s.
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    color_format: wgpu::TextureFormat,
    space: ShadingSpace,
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    material_layout: wgpu::BindGroupLayout,
    frame_buffer: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    /// The view model's frame uniform (its own projection).
    view_model_buffer: wgpu::Buffer,
    view_model_group: wgpu::BindGroup,
    /// The close up's ([`FramePlan::close_up`]).
    close_up_buffer: wgpu::Buffer,
    close_up_group: wgpu::BindGroup,
    /// The item view's ([`FramePlan::item`]).
    item_buffer: wgpu::Buffer,
    item_group: wgpu::BindGroup,
    /// The view model's vertical field of view (radians); `None`: the
    /// camera's.
    view_model_fov: Option<f32>,
    /// A menu's own scene is drawn: the world's sky, landscape, grass,
    /// precipitation and water are left out ([`Renderer::set_world_hidden`]).
    world_hidden: bool,
    /// [`Renderer::set_place_grade_off`].
    place_grade_off: bool,
    /// The world map is drawn ([`Renderer::set_map_view`]).
    map_view: bool,
    /// The local map's picture is being drawn: the land and what is
    /// placed, with no sky, grass, weather or screen effects.
    plain: bool,
    local_map: Option<MapPicture>,
    pipelines: HashMap<PipelineKey, wgpu::RenderPipeline>,
    /// GPU skinning: pipelines, layout, bone palette and instances.
    skinned: SkinnedPass,
    samplers: HashMap<[wgpu::AddressMode; 2], wgpu::Sampler>,
    fallbacks: Fallbacks,
    /// Slots are `None` once removed; ids are never reused.
    meshes: Vec<Option<GpuMesh>>,
    materials: Vec<Option<GpuMaterial>>,
    textures: HashMap<String, Arc<GpuTexture>>,
    instance_buffer: wgpu::Buffer,
    instance_capacity: u64,
    depth: Option<(wgpu::TextureView, u32, u32)>,
    /// Shows whether BC formats can be sampled.
    pub bc_supported: bool,
    /// Landscape pipeline and quadrants, drawn before the meshes.
    terrain: terrain::TerrainPass,
    /// Sky dome and sun, drawn before everything else.
    sky: sky_pass::SkyPass,
    /// Water planes and meshes, drawn after everything opaque.
    water: water_pass::WaterPass,
    /// The colour grade of an image space (under water) and of the running
    /// modifiers.
    grade: grade_pass::GradePass,
    /// [`Renderer::set_grade_change`].
    grade_change: Option<crate::grade::GradeChange>,
    /// Distant LOD shapes, drawn after the landscape.
    lod: lod_pass::LodPass,
    /// Landscape grass, drawn after the opaque meshes.
    grass: grass_pass::GrassPass,
    /// Rain and snow, drawn last in the main pass.
    precipitation: precipitation_pass::PrecipitationPass,
    /// Blood on the screen, drawn over the finished frame.
    screen_blood: screen_blood_pass::ScreenBloodPass,
    /// Particle quads of the frame, rewritten each frame, and the one
    /// identity instance they are drawn with.
    particles: ParticleBuffers,
    /// The pass the world's particles are drawn in, over the scene's
    /// depth (soft particles).
    soft: soft_pass::SoftPass,
}

/// The dynamic buffers of [`crate::batch::ParticleFrame`].
struct ParticleBuffers {
    vertices: wgpu::Buffer,
    vertex_capacity: u64,
    indices: wgpu::Buffer,
    index_capacity: u64,
    identity: wgpu::Buffer,
}

impl ParticleBuffers {
    fn new(device: &wgpu::Device) -> ParticleBuffers {
        let identity = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("particle instance"),
            contents: bytemuck::bytes_of(&InstanceRaw::new(glam::Mat4::IDENTITY)),
            usage: wgpu::BufferUsages::VERTEX,
        });
        ParticleBuffers {
            vertices: Self::buffer(
                device,
                4096 * size_of::<Vertex>() as u64,
                wgpu::BufferUsages::VERTEX,
            ),
            vertex_capacity: 4096,
            indices: Self::buffer(device, 6144 * 4, wgpu::BufferUsages::INDEX),
            index_capacity: 6144,
            identity,
        }
    }

    fn buffer(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particles"),
            size,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Uploads `frame`'s quads, growing the buffers as needed.
    fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &crate::batch::ParticleFrame,
    ) {
        let (nv, ni) = (frame.vertices.len() as u64, frame.indices.len() as u64);
        if nv > self.vertex_capacity {
            self.vertex_capacity = nv.next_power_of_two();
            self.vertices = Self::buffer(
                device,
                self.vertex_capacity * size_of::<Vertex>() as u64,
                wgpu::BufferUsages::VERTEX,
            );
        }
        if ni > self.index_capacity {
            self.index_capacity = ni.next_power_of_two();
            self.indices = Self::buffer(device, self.index_capacity * 4, wgpu::BufferUsages::INDEX);
        }
        if nv > 0 && ni > 0 {
            queue.write_buffer(&self.vertices, 0, bytemuck::cast_slice(&frame.vertices));
            queue.write_buffer(&self.indices, 0, bytemuck::cast_slice(&frame.indices));
        }
    }
}

fn solid_texture(device: &wgpu::Device, queue: &wgpu::Queue, rgba: [u8; 4]) -> wgpu::TextureView {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fallback"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

/// A 1×1 cube map of one colour.
fn solid_cube(device: &wgpu::Device, queue: &wgpu::Queue, rgba: [u8; 4]) -> wgpu::TextureView {
    let size = wgpu::Extent3d {
        width: 1,
        height: 1,
        depth_or_array_layers: 6,
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fallback cube"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        tex.as_image_copy(),
        &rgba.repeat(6),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        size,
    );
    tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..wgpu::TextureViewDescriptor::default()
    })
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// Alpha blend of the blended passes: the colour target's alpha stays what
/// the opaque surfaces wrote (1), so readbacks are opaque images.
pub(crate) const KEEP_TARGET_ALPHA: wgpu::BlendComponent = wgpu::BlendComponent {
    src_factor: wgpu::BlendFactor::Zero,
    dst_factor: wgpu::BlendFactor::One,
    operation: wgpu::BlendOperation::Add,
};

/// A lighting pipeline for `key` with vertex entry `entry` over `buffers`.
#[allow(clippy::too_many_arguments)]
fn create_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    color_format: wgpu::TextureFormat,
    key: PipelineKey,
    entry: &str,
    fragment: &str,
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
) -> wgpu::RenderPipeline {
    let blend = key.blend.map(|b| {
        let c = wgpu::BlendComponent {
            src_factor: b.src.to_wgpu(),
            dst_factor: b.dst.to_wgpu(),
            operation: wgpu::BlendOperation::Add,
        };
        wgpu::BlendState {
            color: c,
            alpha: KEEP_TARGET_ALPHA,
        }
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("lighting"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: if key.two_sided {
                None
            } else {
                Some(wgpu::Face::Back)
            },
            ..wgpu::PrimitiveState::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(key.depth_write),
            // Blood lies exactly on the skin drawn before it: where the
            // skin was cut out (an alpha test) there is no blood either.
            depth_compare: Some(if entry == "vs_blood" {
                wgpu::CompareFunction::Equal
            } else if key.depth_test {
                wgpu::CompareFunction::GreaterEqual
            } else {
                wgpu::CompareFunction::Always
            }),
            stencil: wgpu::StencilState::default(),
            bias: if key.decal && entry != "vs_blood" {
                wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 1.0,
                    clamp: 0.0,
                }
            } else {
                wgpu::DepthBiasState::default()
            },
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// GPU skinning state: the pipeline layout with the bone palette (group
/// 2), its storage buffer and the per-draw instance buffer.
struct SkinnedPass {
    layout: wgpu::PipelineLayout,
    palette_layout: wgpu::BindGroupLayout,
    pipelines: HashMap<PipelineKey, wgpu::RenderPipeline>,
    palette: wgpu::Buffer,
    /// Matrices the palette buffer holds.
    palette_capacity: u64,
    palette_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    instance_capacity: u64,
    /// Blood over the skinned shapes: pipelines and instances.
    blood_pipelines: HashMap<PipelineKey, wgpu::RenderPipeline>,
    blood: wgpu::Buffer,
    blood_capacity: u64,
}

impl SkinnedPass {
    fn new(
        device: &wgpu::Device,
        frame: &wgpu::BindGroupLayout,
        material: &wgpu::BindGroupLayout,
    ) -> SkinnedPass {
        let palette_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bone palette"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("skinned lighting"),
            bind_group_layouts: &[Some(frame), Some(material), Some(&palette_layout)],
            immediate_size: 0,
        });
        let palette_capacity = 256;
        let palette = Self::palette_buffer(device, palette_capacity);
        let palette_group = Self::palette_group(device, &palette_layout, &palette);
        let instance_capacity = 256;
        SkinnedPass {
            layout,
            pipelines: HashMap::new(),
            palette,
            palette_capacity,
            palette_group,
            palette_layout,
            instances: Self::instance_buffer(device, instance_capacity),
            instance_capacity,
            blood_pipelines: HashMap::new(),
            blood: Self::blood_buffer(device, 16),
            blood_capacity: 16,
        }
    }

    fn blood_buffer(device: &wgpu::Device, capacity: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("blood instances"),
            size: capacity * size_of::<BloodInstanceRaw>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn write_blood(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        draws: &[crate::batch::BloodDraw],
    ) {
        let raw: Vec<BloodInstanceRaw> = draws.iter().map(|d| d.instance).collect();
        let need = raw.len() as u64;
        if need > self.blood_capacity {
            self.blood_capacity = need.next_power_of_two();
            self.blood = Self::blood_buffer(device, self.blood_capacity);
        }
        if need > 0 {
            queue.write_buffer(&self.blood, 0, bytemuck::cast_slice(&raw));
        }
    }

    fn palette_buffer(device: &wgpu::Device, capacity: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bone palette"),
            size: capacity * size_of::<glam::Mat4>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn palette_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        buffer: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bone palette"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        })
    }

    fn instance_buffer(device: &wgpu::Device, capacity: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("skinned instances"),
            size: capacity * size_of::<SkinnedInstanceRaw>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn set_palette(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bones: &[glam::Mat4]) {
        let limit =
            device.limits().max_storage_buffer_binding_size / size_of::<glam::Mat4>() as u64;
        let need = bones.len() as u64;
        let capacity = palette_capacity(self.palette_capacity, need, limit);
        if capacity != self.palette_capacity {
            self.palette_capacity = capacity;
            self.palette = Self::palette_buffer(device, self.palette_capacity);
            self.palette_group = Self::palette_group(device, &self.palette_layout, &self.palette);
        }
        // Bones past the binding limit are dropped (their draws read the
        // last bones; robust access keeps it in bounds).
        let n = need.min(self.palette_capacity) as usize;
        if n > 0 {
            queue.write_buffer(&self.palette, 0, bytemuck::cast_slice(&bones[..n]));
        }
    }

    /// Overwrites `bones.len()` entries from `start`; ignored past the
    /// buffer (a full [`Self::set_palette`] sizes it first).
    fn update_palette(&self, queue: &wgpu::Queue, start: usize, bones: &[glam::Mat4]) {
        let end = start as u64 + bones.len() as u64;
        if bones.is_empty() || end > self.palette_capacity {
            return;
        }
        let offset = start as u64 * size_of::<glam::Mat4>() as u64;
        queue.write_buffer(&self.palette, offset, bytemuck::cast_slice(bones));
    }

    fn write_instances(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        raw: &[SkinnedInstanceRaw],
    ) {
        let need = raw.len() as u64;
        if need > self.instance_capacity {
            self.instance_capacity = need.next_power_of_two();
            self.instances = Self::instance_buffer(device, self.instance_capacity);
        }
        if need > 0 {
            queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(raw));
        }
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    texture_entry_of(binding, wgpu::TextureViewDimension::D2)
}

fn texture_entry_of(
    binding: u32,
    view_dimension: wgpu::TextureViewDimension,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension,
            multisampled: false,
        },
        count: None,
    }
}

impl Renderer {
    /// Creates a renderer shading in `space` (default: gamma, as the
    /// original). Targets must use [`color_format`](Self::color_format),
    /// i.e. `base` with or without the sRGB suffix as `space` requires.
    pub fn new(gpu: &Gpu, base: wgpu::TextureFormat, space: ShadingSpace) -> Renderer {
        let color_format = space.target_format(base);
        let device = gpu.device.clone();
        let queue = gpu.queue.clone();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lighting"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[uniform_entry(
                0,
                wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            )],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT),
                texture_entry(1),
                texture_entry(2),
                texture_entry(3),
                texture_entry(5),
                texture_entry(6),
                texture_entry_of(7, wgpu::TextureViewDimension::Cube),
                texture_entry(8),
                texture_entry(9),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lighting"),
            bind_group_layouts: &[Some(&frame_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame"),
            size: size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            }],
        });
        let view_model_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("view model frame"),
            size: size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view_model_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("view model frame"),
            layout: &frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view_model_buffer.as_entire_binding(),
            }],
        });
        let close_up_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("close up frame"),
            size: size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let close_up_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("close up frame"),
            layout: &frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: close_up_buffer.as_entire_binding(),
            }],
        });
        let item_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("item view frame"),
            size: size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let item_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("item view frame"),
            layout: &frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: item_buffer.as_entire_binding(),
            }],
        });
        let fallbacks = Fallbacks {
            white: solid_texture(&device, &queue, [255; 4]),
            grey: solid_texture(&device, &queue, [128, 128, 128, 255]),
            blank_detail: solid_texture(&device, &queue, DETAIL_FALLBACK),
            flat_normal: solid_texture(&device, &queue, [128, 128, 255, 255]),
            black: solid_texture(&device, &queue, [0, 0, 0, 255]),
            black_cube: solid_cube(&device, &queue, [0, 0, 0, 255]),
        };
        let terrain = terrain::TerrainPass::new(&device, &frame_layout);
        let sky = sky_pass::SkyPass::new(&device, &frame_layout, color_format);
        let water = water_pass::WaterPass::new(&device, &frame_layout);
        let grade = grade_pass::GradePass::new(&device);
        let lod = lod_pass::LodPass::new(&device, &frame_layout, &fallbacks.grey);
        let grass = grass_pass::GrassPass::new(&device, &frame_layout);
        let precipitation = precipitation_pass::PrecipitationPass::new(&device, &frame_layout);
        let screen_blood = screen_blood_pass::ScreenBloodPass::new(&device);
        let skinned = SkinnedPass::new(&device, &frame_layout, &material_layout);
        let instance_capacity = 1024;
        let instance_buffer = Self::instance_buffer(&device, instance_capacity);
        let particles = ParticleBuffers::new(&device);
        let soft = soft_pass::SoftPass::new(&device, &frame_layout, &material_layout);
        Renderer {
            bc_supported: device
                .features()
                .contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            device,
            queue,
            color_format,
            space,
            shader,
            layout,
            material_layout,
            frame_buffer,
            frame_group,
            view_model_buffer,
            view_model_group,
            close_up_buffer,
            close_up_group,
            item_buffer,
            item_group,
            view_model_fov: None,
            world_hidden: false,
            place_grade_off: false,
            map_view: false,
            plain: false,
            local_map: None,
            pipelines: HashMap::new(),
            skinned,
            samplers: HashMap::new(),
            fallbacks,
            meshes: Vec::new(),
            materials: Vec::new(),
            textures: HashMap::new(),
            instance_buffer,
            instance_capacity,
            depth: None,
            terrain,
            sky,
            water,
            grade,
            grade_change: None,
            lod,
            grass,
            precipitation,
            screen_blood,
            particles,
            soft,
        }
    }

    fn instance_buffer(device: &wgpu::Device, capacity: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: capacity * size_of::<InstanceRaw>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// The vertical field of view (radians) the view model
    /// ([`FramePlan::view_model`]) is drawn with; `None`: the camera's.
    pub fn set_view_model_fov(&mut self, fov_y: Option<f32>) {
        self.view_model_fov = fov_y;
    }

    /// What the running image space modifiers change on the frame's grade,
    /// for the next frames (none clears it). The world map and a hidden
    /// world (a menu's own scene) are drawn without it.
    pub fn set_grade_change(&mut self, change: Option<crate::grade::GradeChange>) {
        self.grade_change = change;
    }

    /// Draws the world without the image space of its cell or weather
    /// ([`Lighting::image_space`]), to compare.
    pub fn set_place_grade_off(&mut self, off: bool) {
        self.place_grade_off = off;
    }

    /// Leaves the world out of the frames: the sky, the landscape (and its
    /// distant LOD), the grass, the precipitation and the water are not
    /// drawn, and the eye is never under water. A menu with a scene of its
    /// own (the skills menu's constellations) draws that scene's
    /// [`FramePlan`] alone this way.
    pub fn set_world_hidden(&mut self, hidden: bool) {
        self.world_hidden = hidden;
    }

    /// Draws the world as the world map sees it: the distant LOD and its
    /// water, without the sky, the loaded landscape, grass or
    /// precipitation.
    pub fn set_map_view(&mut self, on: bool) {
        self.map_view = on;
    }

    /// Whether [`Renderer::set_world_hidden`] is on.
    pub fn world_hidden(&self) -> bool {
        self.world_hidden
    }

    /// Format render targets must have.
    pub fn color_format(&self) -> wgpu::TextureFormat {
        self.color_format
    }

    pub fn shading_space(&self) -> ShadingSpace {
        self.space
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Uploads geometry and returns its id.
    pub fn upload_mesh(&mut self, mesh: &PackedMesh) -> MeshId {
        let vertices = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("vertices"),
                contents: bytemuck::cast_slice(&mesh.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let indices = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("indices"),
                contents: &mesh.indices.to_bytes(),
                usage: wgpu::BufferUsages::INDEX,
            });
        self.meshes.push(Some(GpuMesh {
            vertices,
            skin: None,
            indices,
            index_count: mesh.indices.len() as u32,
            format: mesh.indices.format(),
        }));
        MeshId(self.meshes.len() as u32 - 1)
    }

    /// Frees a mesh's buffers.
    pub fn remove_mesh(&mut self, id: MeshId) {
        if let Some(slot) = self.meshes.get_mut(id.0 as usize) {
            *slot = None;
        }
    }

    /// Frees a material's uniform and bind group.
    pub fn remove_material(&mut self, id: MaterialId) {
        if let Some(slot) = self.materials.get_mut(id.0 as usize) {
            *slot = None;
        }
    }

    /// Frees a texture; materials still bound to it keep it alive until
    /// they are rebound (see [`invalidate_materials`](Self::invalidate_materials)).
    pub fn remove_texture(&mut self, path: &str) -> bool {
        self.textures.remove(path).is_some()
    }

    /// Uploads every level of a texture under its (normalised) path and
    /// returns the bytes written.
    ///
    /// Block-compressed textures are decoded to RGBA8 first when the
    /// adapter cannot sample BC formats (see [`TextureUpload::decompressed`]).
    pub fn upload_texture(&mut self, path: &str, up: &TextureUpload) -> Result<u64> {
        let decoded;
        let up = if up.format.is_compressed() && !self.bc_supported {
            decoded = up.decompressed()?;
            &decoded
        } else {
            up
        };
        if !matches!(
            up.view_dimension,
            wgpu::TextureViewDimension::D2 | wgpu::TextureViewDimension::Cube
        ) {
            // Arrays and volumes are not bound by any material.
            return Err(RenderError::UnsupportedTexture(format!(
                "{path}: {:?} views are not bound",
                up.view_dimension
            )));
        }
        // What the card cannot hold is refused: creating it panics.
        let limit = self.device.limits().max_texture_dimension_2d;
        let cube = up.view_dimension == wgpu::TextureViewDimension::Cube;
        let size = up.size;
        if size.width > limit
            || size.height > limit
            || (cube && (size.width != size.height || size.depth_or_array_layers != 6))
        {
            return Err(RenderError::UnsupportedTexture(format!(
                "{path}: {size:?} is more than the card takes, or no cube"
            )));
        }
        let tex = self.device.create_texture(&up.descriptor(Some(path)));
        for l in &up.levels {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: l.mip,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: l.layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &l.data,
                l.layout(),
                l.size,
            );
        }
        let view = |format, dimension, layers| {
            tex.create_view(&wgpu::TextureViewDescriptor {
                format: Some(format),
                dimension: Some(dimension),
                array_layer_count: layers,
                ..wgpu::TextureViewDescriptor::default()
            })
        };
        let flat = |format| view(format, wgpu::TextureViewDimension::D2, Some(1));
        let colour = up.color_format(self.space);
        let views = GpuTexture {
            color: flat(colour),
            data: flat(up.linear_format()),
            texture: tex.clone(),
            cube: cube.then(|| view(colour, wgpu::TextureViewDimension::Cube, None)),
        };
        self.textures.insert(path.to_owned(), Arc::new(views));
        Ok(up.byte_len() as u64)
    }

    /// Puts a `width`×`height` sRGB RGBA8 image (one level, rows packed)
    /// under `path`, for a texture the game draws itself (a book's
    /// pages). When one of that size is there already it is written in
    /// place, so the materials bound to it show the change; otherwise a
    /// new one is uploaded. Returns whether it was written in place.
    pub fn write_rgba_texture(
        &mut self,
        path: &str,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<bool> {
        let (width, height) = (width.max(1), height.max(1));
        let row = width as usize * 4;
        if rgba.len() < row * height as usize {
            return Err(RenderError::UnsupportedTexture(format!(
                "{path}: {} bytes for {width}x{height}",
                rgba.len()
            )));
        }
        let padded =
            row.div_ceil(crate::texture::ROW_ALIGN as usize) * crate::texture::ROW_ALIGN as usize;
        let mut data = vec![0; padded * height as usize];
        for (y, src) in rgba.chunks_exact(row).take(height as usize).enumerate() {
            data[y * padded..y * padded + row].copy_from_slice(src);
        }
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let level = crate::texture::UploadLevel {
            mip: 0,
            layer: 0,
            size,
            bytes_per_row: padded as u32,
            rows_per_image: height,
            data,
        };
        if let Some(t) = self.textures.get(path)
            && t.texture.size() == size
            && t.texture.format() == wgpu::TextureFormat::Rgba8UnormSrgb
        {
            self.queue
                .write_texture(t.texture.as_image_copy(), &level.data, level.layout(), size);
            return Ok(true);
        }
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let up = TextureUpload {
            format,
            view_formats: vec![format.remove_srgb_suffix()],
            size,
            dimension: wgpu::TextureDimension::D2,
            view_dimension: wgpu::TextureViewDimension::D2,
            mip_level_count: 1,
            levels: vec![level],
        };
        self.upload_texture(path, &up)?;
        Ok(false)
    }

    pub fn has_texture(&self, path: &str) -> bool {
        self.textures.contains_key(path)
    }

    fn sampler(&mut self, clamp: [wgpu::AddressMode; 2]) -> wgpu::Sampler {
        self.samplers
            .entry(clamp)
            .or_insert_with(|| {
                self.device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("material"),
                    address_mode_u: clamp[0],
                    address_mode_v: clamp[1],
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    mipmap_filter: wgpu::MipmapFilterMode::Linear,
                    anisotropy_clamp: 8,
                    ..wgpu::SamplerDescriptor::default()
                })
            })
            .clone()
    }

    fn material_bind_group(
        &mut self,
        m: &Material,
        uniform: &wgpu::Buffer,
    ) -> (wgpu::BindGroup, bool) {
        let sampler = self.sampler(m.clamp);
        let mut complete = true;
        // A texture of the wrong kind (a 2D map where a cube belongs)
        // binds the fallback for good.
        let mut pick_of =
            |path: &Option<String>, fallback: &wgpu::TextureView, color: bool, cube: bool| {
                match path {
                    Some(p) => match self.textures.get(p) {
                        Some(v) if v.cube.is_some() != cube => fallback.clone(),
                        Some(v) if cube => v.cube.clone().unwrap_or_else(|| fallback.clone()),
                        Some(v) if color => v.color.clone(),
                        Some(v) => v.data.clone(),
                        None => {
                            complete = false;
                            fallback.clone()
                        }
                    },
                    None => fallback.clone(),
                }
            };
        let mut pick = |path: &Option<String>, fallback: &wgpu::TextureView, color: bool| {
            pick_of(path, fallback, color, false)
        };
        let diffuse = pick(&m.textures.diffuse, &self.fallbacks.white, true);
        let normal = pick(&m.textures.normal, &self.fallbacks.flat_normal, false);
        let glow = match m.mask_texture() {
            Some(p) => pick(
                &Some(p.to_owned()),
                &self.fallbacks.black,
                m.glow_map || m.shading == crate::material::Shading::Effect,
            ),
            None => self.fallbacks.black.clone(),
        };
        let tint = pick(
            &m.face_tint_texture().map(str::to_owned),
            &self.fallbacks.grey,
            true,
        );
        // Raw view: the shader divides by the blank map's UNORM value.
        let detail = pick(
            &m.face_detail_texture().map(str::to_owned),
            &self.fallbacks.blank_detail,
            false,
        );
        let env = m.env_map();
        let env_mask = pick(
            &env.and_then(|(_, mask)| mask).map(str::to_owned),
            &self.fallbacks.white,
            false,
        );
        let height = pick(
            &m.height_texture().map(str::to_owned),
            &self.fallbacks.grey,
            false,
        );
        let cube = pick_of(
            &env.map(|(cube, _)| cube.to_owned()),
            &self.fallbacks.black_cube,
            true,
            true,
        );
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material"),
            layout: &self.material_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&diffuse),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&normal),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&glow),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&tint),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&detail),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&cube),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&env_mask),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&height),
                },
            ],
        });
        (group, complete)
    }

    /// The parameters material `id` was last given.
    pub fn material_of(&self, id: MaterialId) -> Option<&Material> {
        self.material(id).map(|m| &m.material)
    }

    /// Creates a material, binding whatever textures are already uploaded
    /// (fallbacks for the rest; see [`refresh_materials`](Self::refresh_materials)).
    pub fn add_material(&mut self, m: &Material) -> MaterialId {
        let material = m.clone();
        let uniform = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("material"),
                contents: bytemuck::bytes_of(&material.uniform(self.space)),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
        let (bind_group, complete) = self.material_bind_group(&material, &uniform);
        self.materials.push(Some(GpuMaterial {
            material,
            uniform,
            bind_group,
            complete,
        }));
        MaterialId(self.materials.len() as u32 - 1)
    }

    /// Changes material `id`'s parameters (an animated effect, a
    /// membrane's fade). Its textures are bound again only when they
    /// changed.
    pub fn update_material(&mut self, id: MaterialId, m: &Material) {
        let space = self.space;
        let Some(Some(gm)) = self.materials.get_mut(id.0 as usize) else {
            return;
        };
        self.queue
            .write_buffer(&gm.uniform, 0, bytemuck::bytes_of(&m.uniform(space)));
        let rebind = gm.material.textures != m.textures
            || gm.material.palette != m.palette
            || gm.material.clamp != m.clamp;
        gm.material = m.clone();
        if rebind {
            self.rebind([id], true);
        }
    }

    /// Rebinds incomplete materials whose textures have arrived; returns
    /// how many changed.
    pub fn refresh_materials(&mut self, ids: impl IntoIterator<Item = MaterialId>) -> usize {
        self.rebind(ids, false)
    }

    /// Rebinds materials unconditionally, e.g. after one of their textures
    /// was removed (they fall back to neutral textures until it returns).
    pub fn invalidate_materials(&mut self, ids: impl IntoIterator<Item = MaterialId>) -> usize {
        self.rebind(ids, true)
    }

    /// Every texture of the material is bound (no fallback left).
    pub fn material_complete(&self, id: MaterialId) -> bool {
        self.material(id).is_some_and(|m| m.complete)
    }

    fn material(&self, id: MaterialId) -> Option<&GpuMaterial> {
        self.materials.get(id.0 as usize).and_then(Option::as_ref)
    }

    fn rebind(&mut self, ids: impl IntoIterator<Item = MaterialId>, force: bool) -> usize {
        let mut n = 0;
        for id in ids {
            let Some(gm) = self.material(id) else {
                continue;
            };
            if gm.complete && !force {
                continue;
            }
            let (m, u) = (gm.material.clone(), gm.uniform.clone());
            let (group, complete) = self.material_bind_group(&m, &u);
            if let Some(Some(gm)) = self.materials.get_mut(id.0 as usize) {
                gm.bind_group = group;
                gm.complete = complete;
                n += 1;
            }
        }
        n
    }

    fn pipeline(&mut self, key: PipelineKey) -> &wgpu::RenderPipeline {
        let (device, layout, shader, color_format) =
            (&self.device, &self.layout, &self.shader, self.color_format);
        self.pipelines.entry(key).or_insert_with(|| {
            let buffers = [Some(Vertex::layout()), Some(InstanceRaw::layout())];
            create_pipeline(
                device,
                layout,
                shader,
                color_format,
                key,
                "vs_main",
                "fs_main",
                &buffers,
            )
        })
    }

    fn skinned_pipeline(&mut self, key: PipelineKey) -> &wgpu::RenderPipeline {
        let (device, layout, shader, color_format) = (
            &self.device,
            &self.skinned.layout,
            &self.shader,
            self.color_format,
        );
        self.skinned.pipelines.entry(key).or_insert_with(|| {
            let buffers = [
                Some(Vertex::layout()),
                Some(SkinnedInstanceRaw::layout()),
                Some(SkinVertex::layout()),
            ];
            create_pipeline(
                device,
                layout,
                shader,
                color_format,
                key,
                "vs_skinned",
                "fs_skinned",
                &buffers,
            )
        })
    }

    fn blood_pipeline(&mut self, key: PipelineKey) {
        let (device, layout, shader, color_format) = (
            &self.device,
            &self.skinned.layout,
            &self.shader,
            self.color_format,
        );
        self.skinned.blood_pipelines.entry(key).or_insert_with(|| {
            // Only what `vs_blood` reads: all the streams together would
            // be past the attribute limit.
            let vertex = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
            let skin = wgpu::vertex_attr_array![9 => Uint8x4, 10 => Float32x4, 11 => Float32x3];
            let buffers = [
                Some(wgpu::VertexBufferLayout {
                    attributes: &vertex,
                    ..Vertex::layout()
                }),
                Some(BloodInstanceRaw::layout()),
                Some(wgpu::VertexBufferLayout {
                    attributes: &skin,
                    ..SkinVertex::layout()
                }),
            ];
            create_pipeline(
                device,
                layout,
                shader,
                color_format,
                key,
                "vs_blood",
                "fs_blood",
                &buffers,
            )
        });
    }

    fn draw_item_view(
        &self,
        enc: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        aspect: f32,
        list: &crate::batch::ViewModelPlan,
    ) {
        let eye = crate::item_view::camera();
        let frame = crate::item_view::lighting().uniform(
            eye.view_projection(aspect),
            eye.position,
            self.space,
        );
        self.queue
            .write_buffer(&self.item_buffer, 0, bytemuck::bytes_of(&frame));
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("item view"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.item_group, &[]);
        pass.set_vertex_buffer(1, self.instance_buffer.slice(..));
        self.draw_batches(&mut pass, &list.opaque);
        pass.set_vertex_buffer(1, self.instance_buffer.slice(..));
        self.draw_batches(&mut pass, &list.blended);
    }

    /// Draws the blood over the skinned shapes.
    fn draw_blood(&self, pass: &mut wgpu::RenderPass<'_>, draws: &[crate::batch::BloodDraw]) {
        if draws.is_empty() {
            return;
        }
        pass.set_bind_group(2, &self.skinned.palette_group, &[]);
        pass.set_vertex_buffer(1, self.skinned.blood.slice(..));
        for (i, d) in (0u32..).zip(draws) {
            let (Some(mesh), Some(mat)) = (
                self.meshes.get(d.mesh.0 as usize).and_then(Option::as_ref),
                self.material(d.material),
            ) else {
                continue;
            };
            let (Some(skin), Some(pipe)) = (
                mesh.skin.as_ref(),
                self.skinned
                    .blood_pipelines
                    .get(&mat.material.pipeline_key()),
            ) else {
                continue;
            };
            pass.set_pipeline(pipe);
            pass.set_bind_group(1, &mat.bind_group, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_vertex_buffer(2, skin.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), mesh.format);
            for r in &d.ranges {
                let r = r.start.min(mesh.index_count)..r.end.min(mesh.index_count);
                pass.draw_indexed(r, 0, i..i + 1);
            }
        }
    }

    /// Uploads a skinned mesh: its vertices plus the skinning stream
    /// (`skin` must have one entry per vertex).
    pub fn upload_skinned_mesh(&mut self, mesh: &PackedMesh, skin: &[SkinVertex]) -> MeshId {
        let id = self.upload_mesh(mesh);
        let buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("skin vertices"),
                contents: bytemuck::cast_slice(skin),
                usage: wgpu::BufferUsages::VERTEX,
            });
        if let Some(Some(m)) = self.meshes.get_mut(id.0 as usize) {
            m.skin = Some(buffer);
        }
        id
    }

    /// A second mesh over the vertices and indices of the skinned mesh
    /// `id` with a skin stream of its own, `skin` (written again by
    /// [`Self::write_skin`]): what a face that moves needs while the
    /// shared mesh stays as it was. `None` when `id` is gone or not
    /// skinned.
    pub fn fork_skinned_mesh(&mut self, id: MeshId, skin: &[SkinVertex]) -> Option<MeshId> {
        let m = self.meshes.get(id.0 as usize)?.as_ref()?;
        m.skin.as_ref()?;
        let (vertices, indices) = (m.vertices.clone(), m.indices.clone());
        let (index_count, format) = (m.index_count, m.format);
        let buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("forked skin vertices"),
                contents: bytemuck::cast_slice(skin),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            });
        self.meshes.push(Some(GpuMesh {
            vertices,
            skin: Some(buffer),
            indices,
            index_count,
            format,
        }));
        Some(MeshId(self.meshes.len() as u32 - 1))
    }

    /// Rewrites the skin stream of a mesh made by
    /// [`Self::fork_skinned_mesh`] (as many vertices as it was made with).
    pub fn write_skin(&mut self, id: MeshId, skin: &[SkinVertex]) {
        if let Some(Some(m)) = self.meshes.get(id.0 as usize)
            && let Some(b) = &m.skin
            && b.size() == std::mem::size_of_val(skin) as u64
        {
            self.queue.write_buffer(b, 0, bytemuck::cast_slice(skin));
        }
    }

    /// Replaces the bone palette skinned draws index into
    /// ([`crate::batch::SkinnedItem::palette`]).
    pub fn set_palette(&mut self, bones: &[glam::Mat4]) {
        self.skinned.set_palette(&self.device, &self.queue, bones);
    }

    /// Rewrites palette entries `start..start + bones.len()` of the
    /// palette last set with [`Self::set_palette`].
    pub fn update_palette(&mut self, start: usize, bones: &[glam::Mat4]) {
        self.skinned.update_palette(&self.queue, start, bones);
    }

    /// Draws instanced batches of the main pipeline (water shapes are the
    /// water pass's).
    fn draw_batches(&self, pass: &mut wgpu::RenderPass<'_>, batches: &[crate::batch::Batch]) {
        for b in batches {
            let (Some(mesh), Some(mat)) = (
                self.meshes.get(b.mesh.0 as usize).and_then(Option::as_ref),
                self.material(b.material),
            ) else {
                continue;
            };
            if mat.material.shading == crate::material::Shading::Water {
                continue;
            }
            let Some(pipe) = self.pipelines.get(&mat.material.pipeline_key()) else {
                continue;
            };
            pass.set_pipeline(pipe);
            pass.set_bind_group(1, &mat.bind_group, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), mesh.format);
            pass.draw_indexed(0..mesh.index_count, 0, b.instances.clone());
        }
    }

    /// Draws skinned batches (the skinned pipelines' instances and
    /// palette are bound here).
    fn draw_skinned(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        batches: &[crate::batch::SkinnedBatch],
    ) {
        if batches.is_empty() {
            return;
        }
        pass.set_bind_group(2, &self.skinned.palette_group, &[]);
        pass.set_vertex_buffer(1, self.skinned.instances.slice(..));
        for b in batches {
            let (Some(mesh), Some(mat)) = (
                self.meshes.get(b.mesh.0 as usize).and_then(Option::as_ref),
                self.material(b.material),
            ) else {
                continue;
            };
            let (Some(skin), Some(pipe)) = (
                mesh.skin.as_ref(),
                self.skinned.pipelines.get(&mat.material.pipeline_key()),
            ) else {
                continue;
            };
            pass.set_pipeline(pipe);
            pass.set_bind_group(1, &mat.bind_group, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_vertex_buffer(2, skin.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), mesh.format);
            for r in &b.ranges {
                let r = r.start.min(mesh.index_count)..r.end.min(mesh.index_count);
                pass.draw_indexed(r, 0, b.instance..b.instance + 1);
            }
        }
    }

    /// Draws the frame's world particle quads (already uploaded) with the
    /// soft pipelines, in the pass over the scene's depth.
    fn draw_soft_particles(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &crate::batch::ParticleFrame,
    ) {
        let Some(group) = self.soft.group() else {
            return;
        };
        pass.set_bind_group(2, group, &[]);
        pass.set_vertex_buffer(0, self.particles.vertices.slice(..));
        pass.set_vertex_buffer(1, self.particles.identity.slice(..));
        pass.set_index_buffer(self.particles.indices.slice(..), wgpu::IndexFormat::Uint32);
        for d in &frame.draws {
            let Some(mat) = self.material(d.material) else {
                continue;
            };
            let Some(pipe) = self.soft.pipeline(mat.material.pipeline_key()) else {
                continue;
            };
            pass.set_pipeline(pipe);
            pass.set_bind_group(1, &mat.bind_group, &[]);
            pass.draw_indexed(d.indices.clone(), 0, 0..1);
        }
    }

    /// Draws `draws` over the frame's quads (already uploaded).
    fn draw_particle_list(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &crate::batch::ParticleFrame,
        draws: &[crate::batch::ParticleDraw],
    ) {
        if draws.is_empty() || frame.indices.is_empty() {
            return;
        }
        pass.set_vertex_buffer(0, self.particles.vertices.slice(..));
        pass.set_vertex_buffer(1, self.particles.identity.slice(..));
        pass.set_index_buffer(self.particles.indices.slice(..), wgpu::IndexFormat::Uint32);
        for d in draws {
            let Some(mat) = self.material(d.material) else {
                continue;
            };
            let Some(pipe) = self.pipelines.get(&mat.material.pipeline_key()) else {
                continue;
            };
            pass.set_pipeline(pipe);
            pass.set_bind_group(1, &mat.bind_group, &[]);
            pass.draw_indexed(d.indices.clone(), 0, 0..1);
        }
    }

    fn depth_view(&mut self, w: u32, h: u32) -> wgpu::TextureView {
        if let Some((v, dw, dh)) = &self.depth
            && (*dw, *dh) == (w, h)
        {
            return v.clone();
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let v = tex.create_view(&wgpu::TextureViewDescriptor::default());
        self.depth = Some((v.clone(), w, h));
        v
    }

    /// Lays the local map's picture on `target` (`screen` pixels), drawing
    /// it anew from `plan` only when the view or its size changed.
    pub fn draw_map_shot(
        &mut self,
        target: &wgpu::TextureView,
        screen: (u32, u32),
        shot: &MapShot,
        plan: impl FnOnce() -> FramePlan,
    ) {
        let Some(at @ [_, _, w, h]) = shot.pixels(screen) else {
            return;
        };
        let drawn = self.local_map.take();
        let fresh = drawn
            .as_ref()
            .is_none_or(|p| p.size != (w, h) || p.camera != shot.camera);
        let picture = match drawn {
            Some(mut p) if p.size == (w, h) => {
                p.camera = shot.camera;
                p
            }
            _ => MapPicture::new(&self.device, self.color_format, (w, h), shot.camera),
        };
        if fresh {
            let map = std::mem::replace(&mut self.map_view, false);
            self.plain = true;
            let day = Lighting::default();
            let clear = wgpu::Color::BLACK;
            self.render(&picture.view, (w, h), &shot.camera, &day, &plan(), clear);
            (self.map_view, self.plain) = (map, false);
        }
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("local map"),
            });
        picture.blit(&mut enc, target, at);
        self.queue.submit([enc.finish()]);
        self.local_map = Some(picture);
    }

    /// Forgets the picture: the next one is drawn anew.
    pub fn drop_map_picture(&mut self) {
        self.local_map = None;
    }

    /// Records and submits one frame into `target` (`w`×`h`).
    pub fn render(
        &mut self,
        target: &wgpu::TextureView,
        (w, h): (u32, u32),
        camera: &FlyCamera,
        lighting: &Lighting,
        plan: &FramePlan,
        clear: wgpu::Color,
    ) {
        let aspect = w as f32 / h.max(1) as f32;
        // The eye under water: the water's under-water fog replaces the
        // frame's, the frame clears to its far colour, the water's image
        // space grades the result, and the related waters follow.
        let night = self.sky_is_night();
        let plain = self.plain;
        let world = !self.world_hidden && !self.map_view && !plain;
        let map = self.map_view;
        let sub = if world {
            self.water_submersion(camera.position, night)
        } else {
            None
        };
        let under = sub.and_then(|s| Some((Arc::clone(self.water_style_at(s.under)?), s.surface)));
        let under_lighting;
        let (lighting, clear, surface) = match &under {
            Some((style, surface)) => {
                // Lit like the water's body seen from above, so the depths
                // are dark at night and not by day (TODO(unverified)).
                let multiplier = self.sky_colors().map_or(Vec3::ONE, |s| s.water_multiplier)
                    * lighting.water_light();
                let fog = style.under_water_fog(multiplier);
                let c = self.space.color(fog.clear_color());
                under_lighting = Lighting {
                    fog: Some(fog),
                    ..lighting.clone()
                };
                let clear = wgpu::Color {
                    r: f64::from(c.x),
                    g: f64::from(c.y),
                    b: f64::from(c.z),
                    a: 1.0,
                };
                (&under_lighting, clear, Some(*surface))
            }
            None => (lighting, clear, None),
        };
        let mut frame =
            lighting.uniform(camera.view_projection(aspect), camera.position, self.space);
        if let Some(z) = surface {
            frame = frame.under_water(z);
        }
        self.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));
        let need = plan.instances.len() as u64;
        if need > self.instance_capacity {
            self.instance_capacity = need.next_power_of_two();
            self.instance_buffer = Self::instance_buffer(&self.device, self.instance_capacity);
        }
        if need > 0 {
            self.queue.write_buffer(
                &self.instance_buffer,
                0,
                bytemuck::cast_slice(&plan.instances),
            );
        }
        // Water meshes (NIF `BSWaterShaderProperty`) are drawn by the water
        // pass; everything else by the main pass.
        let is_water = |r: &Self, b: &crate::batch::Batch| {
            r.material(b.material)
                .is_some_and(|m| m.material.shading == crate::material::Shading::Water)
        };
        // Each with its water type's style, else the mesh style; without
        // either they stay hidden.
        let mesh_style = self.water.has_mesh_style();
        let water_meshes: Vec<(crate::batch::MeshId, std::ops::Range<u32>, Option<u32>)> = plan
            .opaque
            .iter()
            .chain(&plan.blended)
            .filter(|b| (mesh_style || b.water.is_some()) && is_water(self, b))
            .map(|b| (b.mesh, b.instances.clone(), b.water))
            .collect();
        // Make sure every pipeline exists before the pass borrows `self`.
        let vm = &plan.view_model;
        let close_up = plan.close_up.as_ref().map(|(_, c)| c);
        for b in plan
            .opaque
            .iter()
            .chain(&plan.blended)
            .chain(&vm.opaque)
            .chain(&vm.blended)
            .chain(
                close_up
                    .iter()
                    .flat_map(|c| c.opaque.iter().chain(&c.blended)),
            )
            .chain(&plan.item.opaque)
            .chain(&plan.item.blended)
        {
            if let Some(m) = self.material(b.material)
                && m.material.shading != crate::material::Shading::Water
            {
                let key = m.material.pipeline_key();
                self.pipeline(key);
            }
        }
        for b in plan.skinned.iter().chain(&vm.skinned) {
            if let Some(m) = self.material(b.material) {
                let key = m.material.pipeline_key();
                self.skinned_pipeline(key);
            }
        }
        for d in &plan.blood {
            if let Some(m) = self.material(d.material) {
                let key = m.material.pipeline_key();
                self.blood_pipeline(key);
            }
        }
        for d in plan
            .particles
            .draws
            .iter()
            .chain(&plan.particles.view_model_draws)
        {
            if let Some(m) = self.material(d.material) {
                let key = m.material.pipeline_key();
                self.pipeline(key);
            }
        }
        for d in &plan.particles.draws {
            if let Some(m) = self.material(d.material) {
                let key = m.material.pipeline_key();
                self.soft
                    .ensure_pipeline(&self.device, &self.shader, self.color_format, key);
            }
        }
        self.particles
            .write(&self.device, &self.queue, &plan.particles);
        self.skinned
            .write_instances(&self.device, &self.queue, &plan.skinned_instances);
        self.skinned
            .write_blood(&self.device, &self.queue, &plan.blood);
        if self.lod.live() {
            self.lod.ensure_pipeline(&self.device, self.color_format);
        }
        self.lod.prepare(&camera.view_projection(aspect));
        if self.terrain.live() {
            self.terrain
                .ensure_pipeline(&self.device, self.color_format);
        }
        self.grass.prepare(
            &self.device,
            self.color_format,
            &camera.view_projection(aspect),
            camera.position,
        );
        self.prepare_sky();
        self.prepare_precipitation();
        self.prepare_screen_blood(aspect);
        let water_frame = water_pass::WaterFrame {
            view_proj: camera.view_projection(aspect),
            screen: (w, h),
            sky: self.sky_colors(),
            meshes: &water_meshes,
        };
        let water_on = (world || map || plain) && self.prepare_water(&water_frame);
        // With water the opaque scene goes to a texture the water pass
        // samples (refraction, reflections) and copies into the target.
        let scene_view = water_on.then(|| self.water_scene_view()).flatten();
        // A grade: the frame goes to a texture and is copied to `target`
        // graded at the end.
        // Under water the water's own, else the place's (not over a
        // menu's scene or the world map).
        let grade = under.as_ref().and_then(|(style, _)| style.image_space);
        let place = lighting
            .image_space
            .filter(|_| world && !self.place_grade_off);
        let grade = grade.or(place);
        // The running modifiers go on top, over the world only.
        let grade = match self.grade_change.filter(|_| world) {
            Some(change) => Some(grade.unwrap_or_default().changed(&change)),
            None => grade,
        }
        .filter(|g| !g.is_identity());
        let grade_view = grade.map(|_| {
            self.grade
                .frame_view(&self.device, self.color_format, (w, h))
        });
        let final_target = target;
        let target = grade_view.as_ref().unwrap_or(final_target);
        let main_target = scene_view.as_ref().unwrap_or(target);
        let depth = self.depth_view(w, h);
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: main_target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.frame_group, &[]);
            // Under water the sky is not seen (and sky.wgsl has no fog):
            // the frame's clear colour, the fog's far colour, shows where
            // no geometry covers the view.
            if world && under.is_none() {
                self.sky.draw(&mut pass, self);
            }
            if world || plain {
                self.terrain.draw(&mut pass);
            }
            if world || map {
                self.lod.draw(&mut pass);
            }
            pass.set_vertex_buffer(1, self.instance_buffer.slice(..));
            // Opaque and alpha-tested first, then skinned actors, then
            // blended far to near (after the water when it shows).
            self.draw_batches(&mut pass, &plan.opaque);
            self.draw_skinned(&mut pass, &plan.skinned);
            self.draw_blood(&mut pass, &plan.blood);
            if world {
                self.grass.draw(&mut pass);
            }
            if scene_view.is_none() {
                pass.set_vertex_buffer(1, self.instance_buffer.slice(..));
                self.draw_batches(&mut pass, &plan.blended);
                if world {
                    self.precipitation.draw(&mut pass);
                }
            }
        }
        if scene_view.is_some() {
            // A second pass so the depth buffer and the scene can be
            // sampled: depth is bound read-only (no depth writes) while
            // water tests against it.
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("water"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: None,
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.frame_group, &[]);
            self.draw_water(&mut pass, &depth, &water_frame, &self.instance_buffer);
        }
        if scene_view.is_some() {
            // Blended surfaces and precipitation after the water, so the
            // water does not cover those in front of it (#115). The
            // water's depth goes in first: the ones under it stay hidden
            // (the refraction samples the opaque scene only).
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blended"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.frame_group, &[]);
            self.draw_water_depth(&mut pass, &water_frame, &self.instance_buffer);
            pass.set_vertex_buffer(1, self.instance_buffer.slice(..));
            self.draw_batches(&mut pass, &plan.blended);
            if world {
                self.precipitation.draw(&mut pass);
            }
        }
        if !plan.particles.draws.is_empty() && !plan.particles.indices.is_empty() {
            // The world's particles, over the scene's depth buffer (read
            // only): soft effects fade where they meet the geometry. They
            // come after the blended surfaces and the precipitation (they
            // used to be drawn between them), and are the plan's own, so
            // a hidden world leaves them in.
            self.soft
                .prepare(&self.device, &self.queue, &depth, camera.near);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("particles"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: None,
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.frame_group, &[]);
            self.draw_soft_particles(&mut pass, &plan.particles);
        }
        // What is drawn over the world with a projection of its own: the
        // close up, then the view model over it.
        let close_up = plan.close_up.as_ref().map(|(view, list)| {
            let particles: &[_] = &[];
            (view.camera(camera), list, particles, true)
        });
        let held = (!vm.is_empty() || !plan.particles.view_model_draws.is_empty()).then(|| {
            let vm_camera = FlyCamera {
                fov_y: self.view_model_fov.unwrap_or(camera.fov_y),
                ..*camera
            };
            let particles = plan.particles.view_model_draws.as_slice();
            (vm_camera, vm, particles, false)
        });
        for (own, list, particles, is_close_up) in close_up.into_iter().chain(held) {
            // The lights and the fog stay the world's: only the projection
            // differs.
            let mut frame =
                lighting.uniform(own.view_projection(aspect), camera.position, self.space);
            if let Some(z) = surface {
                frame = frame.under_water(z).uncovered();
            }
            let (buffer, group) = if is_close_up {
                (&self.close_up_buffer, &self.close_up_group)
            } else {
                (&self.view_model_buffer, &self.view_model_group)
            };
            self.queue
                .write_buffer(buffer, 0, bytemuck::bytes_of(&frame));
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("own projection"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, group, &[]);
            pass.set_vertex_buffer(1, self.instance_buffer.slice(..));
            self.draw_batches(&mut pass, &list.opaque);
            self.draw_skinned(&mut pass, &list.skinned);
            pass.set_vertex_buffer(1, self.instance_buffer.slice(..));
            self.draw_batches(&mut pass, &list.blended);
            self.draw_particle_list(&mut pass, &plan.particles, particles);
        }
        // The blood is on the player's lens: the map has none of it.
        // TODO(unverified): no source says what the game does with it.
        if !plain && !map {
            self.screen_blood.draw(&mut enc, target);
        }
        if let Some(g) = &grade {
            self.grade.draw(
                &self.device,
                &self.queue,
                &mut enc,
                final_target,
                self.color_format,
                &g.uniform(self.space),
            );
        }
        // The chosen item of the item menus, over the finished frame: the
        // place's light, fog and grade are not the item view's.
        if !plan.item.is_empty() {
            self.draw_item_view(&mut enc, final_target, &depth, aspect, &plan.item);
        }
        self.queue.submit([enc.finish()]);
    }
}

/// An offscreen RGBA8 target with CPU readback (headless rendering).
pub struct Offscreen {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
}

impl Offscreen {
    /// Base format; pass it to [`Renderer::new`] and create the target
    /// with [`Renderer::color_format`].
    pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    /// `format`: [`Renderer::color_format`] (RGBA8, sRGB or not).
    pub fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Offscreen {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Offscreen {
            texture,
            view,
            width,
            height,
        }
    }

    /// Copies the target back to tightly packed RGBA8 rows.
    pub fn read_rgba8(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Vec<u8>> {
        let row = self.width * 4;
        let pitch = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(pitch) * u64::from(self.height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("readback"),
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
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
            .map_err(|e| RenderError::Gpu(format!("poll: {e}")))?;
        rx.recv()
            .map_err(|e| RenderError::Gpu(e.to_string()))?
            .map_err(|e| RenderError::Gpu(format!("map: {e}")))?;
        let mapped = buffer
            .get_mapped_range(..)
            .map_err(|e| RenderError::Gpu(format!("mapped range: {e}")))?;
        let mut out = Vec::with_capacity((row * self.height) as usize);
        for r in mapped.chunks_exact(pitch as usize) {
            out.extend_from_slice(&r[..row as usize]);
        }
        drop(mapped);
        buffer.unmap();
        Ok(out)
    }
}

/// Bone palette size (in matrices) for `need` bones: grows to the next
/// power of two, shrinks once a quarter of it would do (never below the
/// initial 256), and never passes the storage-binding `limit`.
fn palette_capacity(current: u64, need: u64, limit: u64) -> u64 {
    const MIN: u64 = 256;
    let fit = need.next_power_of_two().max(MIN);
    let want = if need > current || (current > MIN && need * 4 <= current) {
        fit
    } else {
        current
    };
    want.min(limit.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_detail_map_binds_the_blank_value_the_shader_divides_by() {
        // A detail map still streaming (or missing) must be neutral: the
        // shader scales by `detail / BLANK_DETAIL`.
        let [r, g, b] = crate::material::BLANK_DETAIL;
        let line = format!("vec3<f32>({r}.0, {g}.0, {b}.0) / 255.0");
        assert!(SHADER.contains(&line), "shader blank detail is {line}");
        assert_eq!(DETAIL_FALLBACK, [r, g, b, 255]);
    }

    #[test]
    fn shader_parses_and_validates() {
        let module = naga::front::wgsl::parse_str(SHADER).expect("parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate");
    }

    #[test]
    fn shader_frame_and_material_sizes_match_rust() {
        let module = naga::front::wgsl::parse_str(SHADER).expect("parse");
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("layout");
        let size_of_type = |name: &str| {
            module
                .types
                .iter()
                .find(|(_, t)| t.name.as_deref() == Some(name))
                .map(|(h, _)| layouter[h].size as usize)
        };
        assert_eq!(size_of_type("Frame"), Some(size_of::<FrameUniform>()));
        assert_eq!(
            size_of_type("Material"),
            Some(size_of::<crate::material::MaterialUniform>())
        );
    }

    #[test]
    fn shader_flag_constants_match_rust() {
        use crate::material::material_flags as f;
        for (name, v) in [
            ("VERTEX_COLORS", f::VERTEX_COLORS),
            ("VERTEX_ALPHA", f::VERTEX_ALPHA),
            ("MODEL_SPACE_NORMALS", f::MODEL_SPACE_NORMALS),
            ("SPECULAR", f::SPECULAR),
            ("GLOW_MAP", f::GLOW_MAP),
            ("OWN_EMIT", f::OWN_EMIT),
            ("UNLIT", f::UNLIT),
            ("NORMAL_MAP", f::NORMAL_MAP),
            ("TWO_SIDED", f::TWO_SIDED),
            ("FOG_TO_BLACK", f::FOG_TO_BLACK),
            ("TINT", f::TINT),
            ("SPEC_MAP", f::SPEC_MAP),
            ("FACE_TINT", f::FACE_TINT),
            ("SKIN_TINT", f::SKIN_TINT),
            ("FACE_DETAIL", f::FACE_DETAIL),
            ("BLENDED", f::BLENDED),
            ("EXTERNAL_EMITTANCE", f::EXTERNAL_EMITTANCE),
            ("ENV_MAP", f::ENV_MAP),
            ("ENV_MASK", f::ENV_MASK),
            ("PARALLAX", f::PARALLAX),
            ("PARALLAX_OCCLUSION", f::PARALLAX_OCCLUSION),
            ("DECAL", f::DECAL),
            ("PALETTE_COLOR", f::PALETTE_COLOR),
            ("PALETTE_ALPHA", f::PALETTE_ALPHA),
            ("FALLOFF", f::FALLOFF),
            ("MEMBRANE", f::MEMBRANE),
            ("EDGE_INVERSE", f::EDGE_INVERSE),
            ("MODULATE", f::MODULATE),
            ("HOLES", f::HOLES),
        ] {
            let decl = format!("const {name}: u32 = {v}u;");
            assert!(SHADER.contains(&decl), "missing `{decl}`");
        }
    }

    #[test]
    fn shader_float_constants_match_rust() {
        use crate::material as m;
        for (name, v) in [
            ("PARALLAX_SCALE", m::PARALLAX_SCALE),
            ("PARALLAX_BIAS", m::PARALLAX_BIAS),
            ("ALPHA_MIP_SCALE", m::ALPHA_MIP_SCALE),
        ] {
            let decl = format!("const {name}: f32 = {v:?};");
            assert!(SHADER.contains(&decl), "missing `{decl}`");
        }
    }
}

#[cfg(test)]
mod palette_tests {
    use super::palette_capacity;

    #[test]
    fn the_palette_grows_shrinks_and_stays_under_the_binding_limit() {
        let big = u64::MAX;
        assert_eq!(palette_capacity(256, 10, big), 256);
        assert_eq!(palette_capacity(256, 300, big), 512);
        assert_eq!(palette_capacity(4096, 2000, big), 4096, "no churn");
        assert_eq!(palette_capacity(4096, 1000, big), 1024, "shrinks");
        assert_eq!(palette_capacity(512, 0, big), 256);
        assert_eq!(palette_capacity(256, 9000, 2048), 2048, "binding limit");
    }
}
