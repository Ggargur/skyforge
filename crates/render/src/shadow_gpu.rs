//! GPU side of the sun's shadows ([`crate::shadow`]): the depth maps, the
//! pipelines that draw into them, and what the shaders look them up with.
//! A child of `gpu`.
//!
//! The maps are bound with the frame uniform, one texture more than the 16
//! a stage may have by default (the landscape binds as many itself). On a
//! device without room for it the shaders are built without the lookup and
//! nothing is drawn into maps ([`Renderer::shadows_supported`]).

use std::borrow::Cow;

use bytemuck::Zeroable;

use super::{Renderer, SHADER, uniform_entry};
use crate::batch::{FramePlan, InstanceRaw, SkinnedInstanceRaw};
use crate::lights::FrameUniform;
use crate::material::{Material, Shading};
use crate::mesh::Vertex;
use crate::shadow::{MAX_CASCADES, ShadowUniform};
use crate::skin::SkinVertex;

/// Textures a stage needs: the landscape's 16 and the maps.
pub(super) const TEXTURES_NEEDED: u32 = 17;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Stands in for the lookup where there are no maps.
const NO_SHADOWS: &str =
    "fn sun_shadow(world: vec3<f32>, n: vec3<f32>) -> f32 {\n    return 1.0;\n}\n";

/// The lookup as `shader.wgsl` has it, with its bindings.
fn lookup() -> &'static str {
    let from = SHADER.find("// The sun's shadow maps");
    let to = SHADER.find("// End of the sun's shadow maps.");
    from.zip(to).map_or("", |(a, b)| &SHADER[a..b])
}

/// The declarations and `sun_shadow` for a pass with its own shader.
pub(super) fn shadow_source(supported: bool) -> &'static str {
    if supported { lookup() } else { NO_SHADOWS }
}

/// The lighting shader with or without the maps.
pub(super) fn lighting_source(supported: bool) -> Cow<'static, str> {
    if supported {
        SHADER.into()
    } else {
        SHADER.replacen(lookup(), NO_SHADOWS, 1).into()
    }
}

/// How a shape is drawn into a map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caster {
    Solid,
    /// With the holes of its alpha test.
    Cut,
}

/// A shape fainter than this throws no shadow (an actor made invisible, or
/// most of the way through fading out). TODO(unverified): what the original
/// does with a faint one's.
const FAINT: f32 = 0.5;

/// How `m` throws a shadow; `None` when it does not: an effect, water, a
/// decal (it lies on what does), a shape without `Cast_Shadows`, and one
/// that is blended without an alpha test to say where it is.
/// TODO(unverified) for blended shapes: what the original does with them.
fn caster(m: &Material) -> Option<Caster> {
    if m.shading != Shading::Lit || !m.casts_shadows || m.decal || m.refraction || m.opacity < FAINT
    {
        return None;
    }
    match (m.alpha.test, m.alpha.blend) {
        (Some(_), _) => Some(Caster::Cut),
        (None, Some(_)) if !m.cover => None,
        (None, _) => Some(Caster::Solid),
    }
}

struct Maps {
    size: u32,
    layers: Vec<wgpu::TextureView>,
    all: wgpu::TextureView,
}

impl Maps {
    fn new(device: &wgpu::Device, size: u32, layers: u32) -> Maps {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sun shadow maps"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let layer = |i| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("sun shadow map"),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: i,
                array_layer_count: Some(1),
                ..wgpu::TextureViewDescriptor::default()
            })
        };
        Maps {
            size,
            layers: (0..layers).map(layer).collect(),
            all: texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("sun shadow maps"),
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..wgpu::TextureViewDescriptor::default()
            }),
        }
    }
}

/// The pipelines of one kind of shape.
struct Pipelines {
    solid: wgpu::RenderPipeline,
    cut: wgpu::RenderPipeline,
}

impl Pipelines {
    fn of(&self, c: Caster) -> &wgpu::RenderPipeline {
        match c {
            Caster::Solid => &self.solid,
            Caster::Cut => &self.cut,
        }
    }
}

pub(super) struct ShadowPass {
    pub(super) supported: bool,
    sampler: wgpu::Sampler,
    maps: Maps,
    /// The lookup of the world's frames, and the one that has none (the
    /// item view: a space and a light of its own).
    uniform: wgpu::Buffer,
    off: wgpu::Buffer,
    /// A frame uniform for each map, of which the casters read the view.
    views: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    statics: Pipelines,
    skinned: Pipelines,
}

impl ShadowPass {
    /// Whether `device` has room for the maps.
    pub(super) fn supported(device: &wgpu::Device) -> bool {
        device.limits().max_sampled_textures_per_shader_stage >= TEXTURES_NEEDED
    }

    /// The frame group's entries for the maps, after the frame uniform's.
    pub(super) fn layout_entries(supported: bool) -> Vec<wgpu::BindGroupLayoutEntry> {
        if !supported {
            return Vec::new();
        }
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        vec![
            uniform_entry(1, wgpu::ShaderStages::FRAGMENT),
            entry(
                2,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
            ),
            entry(
                3,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            ),
        ]
    }

    pub(super) fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        material: &wgpu::BindGroupLayout,
        palette: &wgpu::BindGroupLayout,
    ) -> ShadowPass {
        let buffer = |label, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow map view"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT)],
        });
        let views = (0..MAX_CASCADES)
            .map(|_| {
                let b = buffer("shadow map view", size_of::<FrameUniform>());
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("shadow map view"),
                    layout: &view_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: b.as_entire_binding(),
                    }],
                });
                (b, group)
            })
            .collect();
        let layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("shadow casters"),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let pipelines = |layout: &wgpu::PipelineLayout,
                         entry: &str,
                         buffers: &[Option<wgpu::VertexBufferLayout<'_>>]| {
            let of = |c| caster_pipeline(device, layout, shader, entry, buffers, c);
            Pipelines {
                solid: of(Caster::Solid),
                cut: of(Caster::Cut),
            }
        };
        ShadowPass {
            supported: ShadowPass::supported(device),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("sun shadow maps"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                // Reverse-Z: lit when no nearer the sun than the point is.
                compare: Some(wgpu::CompareFunction::GreaterEqual),
                ..wgpu::SamplerDescriptor::default()
            }),
            // The real ones come with the first frame that has shadows.
            maps: Maps::new(device, 1, 1),
            uniform: buffer("sun shadows", size_of::<ShadowUniform>()),
            off: buffer("no sun shadows", size_of::<ShadowUniform>()),
            views,
            statics: pipelines(
                &layout(&[Some(&view_layout), Some(material)]),
                "vs_cast",
                &[Some(Vertex::layout()), Some(InstanceRaw::layout())],
            ),
            skinned: pipelines(
                &layout(&[Some(&view_layout), Some(material), Some(palette)]),
                "vs_cast_skinned",
                &[
                    Some(Vertex::layout()),
                    Some(SkinnedInstanceRaw::layout()),
                    Some(SkinVertex::layout()),
                ],
            ),
        }
    }

    /// A frame group over `frame`: with the maps, or (`lit` false) without
    /// shadows.
    pub(super) fn frame_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        frame: &wgpu::Buffer,
        lit: bool,
    ) -> wgpu::BindGroup {
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let mut entries = vec![entry(0, frame.as_entire_binding())];
        if self.supported {
            let lookup = if lit { &self.uniform } else { &self.off };
            entries.extend([
                entry(1, lookup.as_entire_binding()),
                entry(2, wgpu::BindingResource::TextureView(&self.maps.all)),
                entry(3, wgpu::BindingResource::Sampler(&self.sampler)),
            ]);
        }
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout,
            entries: &entries,
        })
    }

    /// Uploads what this frame's maps are drawn and looked up with. True
    /// when the maps were made anew, which the frame groups then lack.
    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        plan: &FramePlan,
    ) -> bool {
        if !self.supported {
            return false;
        }
        let shadows = &plan.shadows;
        let layers = shadows.maps.len().min(MAX_CASCADES);
        let size = (shadows.settings.texels()).min(device.limits().max_texture_dimension_2d);
        let anew = layers > 0 && (self.maps.size, self.maps.layers.len()) != (size, layers);
        if anew {
            self.maps = Maps::new(device, size, layers as u32);
        }
        let lookup = ShadowUniform::of(shadows, size);
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&lookup));
        for (m, (buffer, _)) in shadows.maps.iter().zip(&self.views) {
            let frame = FrameUniform {
                view_proj: m.cascade.view_proj.to_cols_array_2d(),
                ..FrameUniform::zeroed()
            };
            queue.write_buffer(buffer, 0, bytemuck::bytes_of(&frame));
        }
        anew
    }
}

/// Draws depth alone, both sides of every face: many of the game's walls
/// and rocks are open at the back.
fn caster_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    entry: &str,
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
    caster: Caster,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("shadow casters"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: (caster == Caster::Cut).then(|| wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_cast"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Renderer {
    /// Whether this device can draw the sun's shadows.
    pub fn shadows_supported(&self) -> bool {
        self.shadows.supported
    }

    /// Whether there is a sky, and with it a sun, over the scene.
    pub fn has_sky(&self) -> bool {
        self.sky_colors().is_some()
    }

    /// Records the frame's shadow maps (their instances are uploaded).
    pub(super) fn draw_shadow_maps(&self, enc: &mut wgpu::CommandEncoder, plan: &FramePlan) {
        let pass_of = &self.shadows;
        if !pass_of.supported {
            return;
        }
        for ((map, (_, view)), target) in plan
            .shadows
            .maps
            .iter()
            .zip(&pass_of.views)
            .zip(&pass_of.maps.layers)
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sun shadow map"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: target,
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
            pass.set_bind_group(0, view, &[]);
            pass.set_vertex_buffer(1, self.instance_buffer.slice(..));
            for b in &map.opaque {
                let (Some(Some(mesh)), Some(mat)) = (
                    self.meshes.get(b.mesh.0 as usize),
                    self.material(b.material),
                ) else {
                    continue;
                };
                let Some(c) = caster(&mat.material) else {
                    continue;
                };
                pass.set_pipeline(pass_of.statics.of(c));
                pass.set_bind_group(1, &mat.bind_group, &[]);
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), mesh.format);
                pass.draw_indexed(0..mesh.index_count, 0, b.instances.clone());
            }
            if map.skinned.is_empty() {
                continue;
            }
            pass.set_bind_group(2, &self.skinned.palette_group, &[]);
            pass.set_vertex_buffer(1, self.skinned.instances.slice(..));
            for b in &map.skinned {
                let (Some(Some(mesh)), Some(mat)) = (
                    self.meshes.get(b.mesh.0 as usize),
                    self.material(b.material),
                ) else {
                    continue;
                };
                let (Some(skin), Some(c)) = (mesh.skin.as_ref(), caster(&mat.material)) else {
                    continue;
                };
                pass.set_pipeline(pass_of.skinned.of(c));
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::{AlphaBlend, AlphaTest, BlendFactor};

    #[test]
    fn the_shaders_hold_together_with_and_without_the_maps() {
        for supported in [true, false] {
            for src in [
                lighting_source(supported).into_owned(),
                super::super::terrain::terrain_source(supported),
                super::super::grass_pass::grass_source(supported),
                super::super::lod_pass::lod_source(supported),
            ] {
                assert_eq!(src.matches("fn sun_shadow(").count(), 1);
                assert_eq!(src.contains("t_sun_depth"), supported);
                let module = naga::front::wgsl::parse_str(&src).expect("parse");
                naga::valid::Validator::new(
                    naga::valid::ValidationFlags::all(),
                    naga::valid::Capabilities::empty(),
                )
                .validate(&module)
                .expect("validate");
            }
        }
    }

    #[test]
    fn the_lookup_uniform_matches_the_shader() {
        let module = naga::front::wgsl::parse_str(SHADER).expect("parse");
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("layout");
        let size = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("SunShadow"))
            .map(|(h, _)| layouter[h].size as usize);
        assert_eq!(size, Some(size_of::<ShadowUniform>()));
        assert!(SHADER.contains(&format!("const MAX_CASCADES: u32 = {MAX_CASCADES}u;")));
        let blend = crate::shadow::BLEND;
        assert!(SHADER.contains(&format!("const CASCADE_BLEND: f32 = {blend:?};")));
        let taps = crate::shadow::TAPS;
        assert!(SHADER.contains(&format!("const TAPS: f32 = {taps:?};")));
    }

    #[test]
    fn what_throws_a_shadow() {
        let solid = Material {
            casts_shadows: true,
            ..Material::default()
        };
        assert_eq!(caster(&solid), Some(Caster::Solid));
        let with = |f: &dyn Fn(&mut Material)| {
            let mut m = solid.clone();
            f(&mut m);
            caster(&m)
        };
        let glass = Some(AlphaBlend {
            src: BlendFactor::SrcAlpha,
            dst: BlendFactor::OneMinusSrcAlpha,
        });
        let test = Some(AlphaTest {
            func: crate::material::AlphaCompare::Greater,
            threshold: 0.5,
        });
        assert_eq!(with(&|m| m.casts_shadows = false), None);
        assert_eq!(with(&|m| m.decal = true), None);
        assert_eq!(with(&|m| m.opacity = 0.0), None, "invisible");
        assert_eq!(with(&|m| m.shading = Shading::Effect), None);
        assert_eq!(with(&|m| m.shading = Shading::Water), None);
        assert_eq!(with(&|m| m.alpha.blend = glass), None);
        assert_eq!(with(&|m| m.alpha.test = test), Some(Caster::Cut), "leaves");
        let hair = with(&|m| (m.alpha.blend, m.alpha.test) = (glass, test));
        assert_eq!(hair, Some(Caster::Cut));
    }
}
