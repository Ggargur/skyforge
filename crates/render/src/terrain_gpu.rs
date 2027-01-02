//! GPU side of the landscape: one pipeline, a shared 17×17 index buffer and
//! a vertex buffer plus texture bind group per quadrant. A child of `gpu`,
//! so it reaches the renderer's texture table directly.

use wgpu::util::DeviceExt;

use super::{Renderer, texture_entry};
use crate::terrain::{MAX_TEXTURES, TerrainQuad, TerrainTexture, TerrainVertex, quad_indices};

/// Identifies an uploaded landscape quadrant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TerrainId(pub u32);

/// WGSL body of the landscape shader (see [`terrain_shader_source`]).
pub const TERRAIN_SHADER_BODY: &str = include_str!("terrain.wgsl");

/// The landscape shader: the `PointLight` and `Frame` declarations of the
/// lighting shader, then the landscape body. Sharing the declarations keeps
/// one frame uniform for both pipelines.
pub fn terrain_shader_source() -> String {
    terrain_source(true)
}

/// [`terrain_shader_source`] with or without the sun's shadow maps.
pub(super) fn terrain_source(shadows: bool) -> String {
    format!(
        "{}\n{}\n{}",
        shared_prelude(),
        super::shadow_pass::shadow_source(shadows),
        TERRAIN_SHADER_BODY
    )
}

/// The frame uniform declaration, distance fog and ambient cube lookup of
/// the lighting shader, for the passes with their own shaders.
pub(super) fn shared_prelude() -> String {
    let start = super::SHADER.find("struct PointLight").unwrap_or(0);
    let frame = super::SHADER[start..]
        .find("struct Frame")
        .map_or(start, |i| start + i);
    let end = super::SHADER[frame..]
        .find("};")
        .map_or(frame, |i| frame + i + 2);
    // Distance fog: the lighting shader's `apply_fog`, without the
    // per-material fade-to-black (landscape is never additive).
    let fog = super::SHADER
        .find("fn apply_fog")
        .and_then(|f| {
            let body = &super::SHADER[f..];
            body.find("\n}\n").map(|e| &body[..e + 3])
        })
        .map(|f| f.replace("has(FOG_TO_BLACK)", "false"))
        .unwrap_or_else(|| {
            "fn apply_fog(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {\n    return color;\n}\n"
                .to_owned()
        });
    // The directional ambient cube lookup, shared as well.
    let ambient = super::SHADER
        .find("fn ambient_light")
        .and_then(|f| {
            let body = &super::SHADER[f..];
            body.find("\n}\n").map(|e| &body[..e + 3])
        })
        .unwrap_or(
            "fn ambient_light(n: vec3<f32>) -> vec3<f32> {\n    return frame.ambient.rgb;\n}\n",
        );
    // The water surface seen from below, shared by water and precipitation.
    let surface = super::SHADER
        .find("// `WATER_INDEX`")
        .zip(super::SHADER.find("// Ambient light for normal"))
        .map_or("", |(a, b)| &super::SHADER[a..b]);
    format!(
        "{}\n\n@group(0) @binding(0) var<uniform> frame: Frame;\n\n{}\n{}\n{}",
        &super::SHADER[start..end],
        fog,
        ambient,
        surface
    )
}

struct GpuQuad {
    vertices: wgpu::Buffer,
    textures: Vec<TerrainTexture>,
    bind_group: wgpu::BindGroup,
    complete: bool,
}

pub(super) struct TerrainPass {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pipeline: Option<wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    indices: wgpu::Buffer,
    index_count: u32,
    quads: Vec<Option<GpuQuad>>,
}

impl TerrainPass {
    pub(super) fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        shadows: bool,
    ) -> TerrainPass {
        let mut entries: Vec<wgpu::BindGroupLayoutEntry> =
            (0..2 * MAX_TEXTURES as u32).map(texture_entry).collect();
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 2 * MAX_TEXTURES as u32,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("terrain"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain"),
            bind_group_layouts: &[Some(frame_layout), Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("terrain"),
            source: wgpu::ShaderSource::Wgsl(terrain_source(shadows).into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("terrain"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..wgpu::SamplerDescriptor::default()
        });
        let idx = quad_indices();
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("terrain indices"),
            contents: bytemuck::cast_slice(&idx),
            usage: wgpu::BufferUsages::INDEX,
        });
        TerrainPass {
            layout,
            pipeline_layout,
            shader,
            pipeline: None,
            sampler,
            indices,
            index_count: idx.len() as u32,
            quads: Vec::new(),
        }
    }

    pub(super) fn live(&self) -> bool {
        self.quads.iter().any(Option::is_some)
    }

    pub(super) fn ensure_pipeline(&mut self, device: &wgpu::Device, color: wgpu::TextureFormat) {
        if self.pipeline.is_some() {
            return;
        }
        self.pipeline = Some(
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("terrain"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_terrain"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(TerrainVertex::layout())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: Some(wgpu::Face::Back),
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
                    entry_point: Some("fs_terrain"),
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

    /// Records every live quadrant into `pass` (frame group already set).
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(pipe) = &self.pipeline else { return };
        pass.set_pipeline(pipe);
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
        for q in self.quads.iter().flatten() {
            pass.set_bind_group(1, &q.bind_group, &[]);
            pass.set_vertex_buffer(0, q.vertices.slice(..));
            pass.draw_indexed(0..self.index_count, 0, 0..1);
        }
    }
}

impl Renderer {
    fn terrain_bind_group(&self, textures: &[TerrainTexture]) -> (wgpu::BindGroup, bool) {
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
        let mut views = Vec::with_capacity(2 * MAX_TEXTURES);
        for i in 0..MAX_TEXTURES {
            views.push(pick(
                textures.get(i).map(|t| &t.diffuse),
                &self.fallbacks.white,
                true,
            ));
        }
        for i in 0..MAX_TEXTURES {
            views.push(pick(
                textures.get(i).and_then(|t| t.normal.as_ref()),
                &self.fallbacks.flat_normal,
                false,
            ));
        }
        let mut entries: Vec<wgpu::BindGroupEntry> = views
            .iter()
            .zip(0u32..)
            .map(|(v, binding)| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(v),
            })
            .collect();
        entries.push(wgpu::BindGroupEntry {
            binding: 2 * MAX_TEXTURES as u32,
            resource: wgpu::BindingResource::Sampler(&self.terrain.sampler),
        });
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain"),
            layout: &self.terrain.layout,
            entries: &entries,
        });
        (group, complete)
    }

    /// Uploads one landscape quadrant, binding whatever of its textures are
    /// already on the GPU (neutral fallbacks for the rest; see
    /// [`refresh_terrain`](Self::refresh_terrain)).
    pub fn upload_terrain(&mut self, quad: &TerrainQuad) -> TerrainId {
        let vertices = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain vertices"),
                contents: bytemuck::cast_slice(&quad.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let textures: Vec<TerrainTexture> =
            quad.textures.iter().take(MAX_TEXTURES).cloned().collect();
        let (bind_group, complete) = self.terrain_bind_group(&textures);
        self.terrain.quads.push(Some(GpuQuad {
            vertices,
            textures,
            bind_group,
            complete,
        }));
        TerrainId(self.terrain.quads.len() as u32 - 1)
    }

    /// Frees a quadrant.
    pub fn remove_terrain(&mut self, id: TerrainId) {
        if let Some(slot) = self.terrain.quads.get_mut(id.0 as usize) {
            *slot = None;
        }
    }

    /// Every texture of the quadrant is bound (no fallback left).
    pub fn terrain_complete(&self, id: TerrainId) -> bool {
        self.terrain
            .quads
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .is_some_and(|q| q.complete)
    }

    /// Rebinds quadrants (e.g. after textures arrived or were evicted);
    /// returns how many changed.
    pub fn refresh_terrain(&mut self, ids: impl IntoIterator<Item = TerrainId>) -> usize {
        let mut n = 0;
        for id in ids {
            let Some(Some(q)) = self.terrain.quads.get(id.0 as usize) else {
                continue;
            };
            let textures = q.textures.clone();
            let (group, complete) = self.terrain_bind_group(&textures);
            if let Some(Some(q)) = self.terrain.quads.get_mut(id.0 as usize) {
                q.bind_group = group;
                q.complete = complete;
                n += 1;
            }
        }
        n
    }

    /// Live landscape quadrants.
    pub fn terrain_count(&self) -> usize {
        self.terrain.quads.iter().flatten().count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_shader_parses_and_validates() {
        let src = terrain_shader_source();
        assert!(src.contains("struct Frame"));
        assert!(src.contains("fn apply_fog") && !src.contains("has("));
        let module = naga::front::wgsl::parse_str(&src).expect("parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate");
    }

    #[test]
    fn terrain_frame_matches_the_rust_uniform() {
        let module = naga::front::wgsl::parse_str(&terrain_shader_source()).expect("parse");
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("layout");
        let size = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Frame"))
            .map(|(h, _)| layouter[h].size as usize);
        assert_eq!(size, Some(size_of::<crate::lights::FrameUniform>()));
    }
}
