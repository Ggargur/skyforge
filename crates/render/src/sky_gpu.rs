//! GPU side of the sky: dome parts (atmosphere, clouds, stars) uploaded once,
//! drawn first every frame from the current [`SkyFrame`], plus the sun and
//! glare quads. A child of `gpu`, so it reaches the renderer's private state.

use glam::{Mat4, Vec3};

use super::{DEPTH_FORMAT, Renderer};
use crate::batch::MeshId;
use crate::mesh::Vertex;
use crate::model::{Model, SkyKind};
use crate::sky::{GLARE_HALF_SIZE, SUN_HALF_SIZE, SkyFrame, SkyUniform, code, color4, dome_scale};

/// WGSL body of the sky shader.
pub const SKY_SHADER_BODY: &str = include_str!("sky.wgsl");

/// The sky shader: the lighting shader's `Frame` declaration, then the body.
pub fn sky_shader_source() -> String {
    let start = super::SHADER.find("struct PointLight").unwrap_or(0);
    let frame = super::SHADER[start..]
        .find("struct Frame")
        .map_or(start, |i| start + i);
    let end = super::SHADER[frame..]
        .find("};")
        .map_or(frame, |i| frame + i + 2);
    format!(
        "{}\n\n@group(0) @binding(0) var<uniform> frame: Frame;\n\n{}",
        &super::SHADER[start..end],
        SKY_SHADER_BODY
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pipe {
    Alpha,
    Additive,
    Billboard,
    Disc,
}

struct SkyPart {
    mesh: MeshId,
    kind: SkyKind,
    texture: Option<String>,
    /// Index among the cloud shapes of its model.
    cloud_index: usize,
    scale: f32,
    model: Mat4,
    uniform: wgpu::Buffer,
    /// For the second texture of a cloud layer (weather transitions).
    uniform_alt: wgpu::Buffer,
}

struct SkyDraw {
    pipe: Pipe,
    group: wgpu::BindGroup,
    mesh: Option<MeshId>,
}

pub(super) struct SkyPass {
    layout: wgpu::BindGroupLayout,
    alpha: wgpu::RenderPipeline,
    additive: wgpu::RenderPipeline,
    billboard: wgpu::RenderPipeline,
    disc: wgpu::RenderPipeline,
    repeat: wgpu::Sampler,
    clamp: wgpu::Sampler,
    /// Sun disc and glare uniforms.
    quads: [wgpu::Buffer; 2],
    parts: Vec<SkyPart>,
    frame: Option<SkyFrame>,
    draws: Vec<SkyDraw>,
}

fn uniform_buffer(device: &wgpu::Device, label: &str) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size_of::<SkyUniform>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl SkyPass {
    pub(super) fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        color: wgpu::TextureFormat,
    ) -> SkyPass {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky"),
            entries: &[
                super::uniform_entry(0, wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT),
                super::texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky"),
            bind_group_layouts: &[Some(frame_layout), Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky"),
            source: wgpu::ShaderSource::Wgsl(sky_shader_source().into()),
        });
        let additive_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let make = |label: &str, vs: &str, blend: wgpu::BlendState, dome: bool| {
            let buffers: &[Option<wgpu::VertexBufferLayout<'_>>] =
                if dome { &[Some(Vertex::layout())] } else { &[] };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    // Seen from inside; the NIF winding is not relied upon.
                    cull_mode: None,
                    ..wgpu::PrimitiveState::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = |mode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("sky"),
                address_mode_u: mode,
                address_mode_v: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..wgpu::SamplerDescriptor::default()
            })
        };
        SkyPass {
            alpha: make(
                "sky alpha",
                "vs_dome",
                wgpu::BlendState::ALPHA_BLENDING,
                true,
            ),
            additive: make("sky additive", "vs_dome", additive_blend, true),
            billboard: make("sky billboard", "vs_billboard", additive_blend, false),
            disc: make(
                "sky disc",
                "vs_billboard",
                wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
                false,
            ),
            repeat: sampler(wgpu::AddressMode::Repeat),
            clamp: sampler(wgpu::AddressMode::ClampToEdge),
            quads: [
                uniform_buffer(device, "sun"),
                uniform_buffer(device, "glare"),
            ],
            layout,
            parts: Vec::new(),
            frame: None,
            draws: Vec::new(),
        }
    }

    /// Draws the prepared parts (call inside the main pass, before anything
    /// else; the frame bind group must already be set).
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, renderer: &Renderer) {
        for d in &self.draws {
            let pipe = match d.pipe {
                Pipe::Alpha => &self.alpha,
                Pipe::Additive => &self.additive,
                Pipe::Billboard => &self.billboard,
                Pipe::Disc => &self.disc,
            };
            pass.set_pipeline(pipe);
            pass.set_bind_group(1, &d.group, &[]);
            match d.mesh {
                Some(id) => {
                    let Some(mesh) = renderer.meshes.get(id.0 as usize).and_then(Option::as_ref)
                    else {
                        continue;
                    };
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), mesh.format);
                    pass.draw_indexed(0..mesh.index_count, 0, 0..1);
                }
                None => pass.draw(0..6, 0..1),
            }
        }
    }
}

impl Renderer {
    /// Uploads the sky shapes of `model` (atmosphere, clouds, stars) as dome
    /// parts. The whole model is scaled so its farthest vertex sits at the
    /// dome radius, which brings the unit-sized star mesh out to the same
    /// distance as the atmosphere. Models without sky shapes add nothing.
    pub fn add_sky_model(&mut self, model: &Model) {
        let shapes: Vec<_> = model.shapes.iter().filter(|s| s.sky.is_some()).collect();
        let radius = shapes
            .iter()
            .flat_map(|s| {
                s.mesh.vertices.iter().map(|v| {
                    s.mesh
                        .transform
                        .transform_point3(Vec3::from(v.position))
                        .length()
                })
            })
            .fold(0.0f32, f32::max);
        let scale = dome_scale(radius);
        let mut cloud_index = 0;
        for s in shapes {
            let Some(sky) = &s.sky else { continue };
            let index = if sky.kind == SkyKind::Clouds {
                cloud_index += 1;
                cloud_index - 1
            } else {
                0
            };
            if matches!(sky.kind, SkyKind::Other(_)) {
                continue;
            }
            let mesh = self.upload_mesh(&s.mesh);
            self.sky.parts.push(SkyPart {
                mesh,
                kind: sky.kind,
                texture: sky.texture.clone(),
                cloud_index: index,
                scale,
                model: s.mesh.transform,
                uniform: uniform_buffer(&self.device, "sky part"),
                uniform_alt: uniform_buffer(&self.device, "sky part"),
            });
        }
    }

    /// Removes every uploaded sky model.
    pub fn clear_sky_models(&mut self) {
        for p in std::mem::take(&mut self.sky.parts) {
            self.remove_mesh(p.mesh);
        }
    }

    /// Texture paths the uploaded sky parts bind themselves (stars, galaxy).
    pub fn sky_part_textures(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .sky
            .parts
            .iter()
            .filter_map(|p| p.texture.clone())
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Whether the sky shows no sun (the related waters' night; `false`
    /// without a sky, which is indoors).
    pub(super) fn sky_is_night(&self) -> bool {
        self.sky.frame.as_ref().is_some_and(|f| f.sun.is_none())
    }

    /// The current sky colours (what water reflects); `None` without a sky.
    pub(super) fn sky_colors(&self) -> Option<crate::water::SkyColors> {
        self.sky.frame.as_ref().map(|f| crate::water::SkyColors {
            horizon: f.horizon,
            upper: f.upper,
            lower: f.lower,
            water_multiplier: f.water_multiplier,
        })
    }

    /// Sets the sky parameters drawn by the next frames; `None` hides the sky.
    pub fn set_sky(&mut self, frame: Option<SkyFrame>) {
        self.sky.frame = frame;
    }

    fn sky_group(
        &self,
        buffer: &wgpu::Buffer,
        texture: Option<&str>,
        clamp: bool,
    ) -> Option<wgpu::BindGroup> {
        let view = match texture {
            Some(path) => &self.textures.get(path)?.color,
            None => &self.fallbacks.white,
        };
        Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky"),
            layout: &self.sky.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(if clamp {
                        &self.sky.clamp
                    } else {
                        &self.sky.repeat
                    }),
                },
            ],
        }))
    }

    /// Writes this frame's uniforms and builds the draw list.
    pub(super) fn prepare_sky(&mut self) {
        self.sky.draws.clear();
        let Some(frame) = self.sky.frame.clone() else {
            return;
        };
        let space = self.space;
        let mut draws = Vec::new();
        // Clouds are drawn after the sun so they can cover it.
        let mut cloud_draws = Vec::new();
        for p in &self.sky.parts {
            let mut u = SkyUniform::new(match p.kind {
                SkyKind::Atmosphere => code::ATMOSPHERE,
                SkyKind::Clouds => code::CLOUDS,
                _ => code::STARS,
            });
            u.model = p.model.to_cols_array_2d();
            u.params[2] = p.scale;
            if p.kind == SkyKind::Clouds {
                // During a weather transition a layer shows the outgoing
                // weather's texture and the incoming one's, each by its
                // share of the alpha.
                let layers = frame.clouds.iter().filter(|c| c.layer == p.cloud_index);
                for (c, buffer) in layers.zip([&p.uniform, &p.uniform_alt]) {
                    u.c0 = color4(space, c.color);
                    u.params[1] = c.alpha;
                    u.uv[0] = c.uv_offset[0];
                    u.uv[1] = c.uv_offset[1];
                    if let Some(group) = self.sky_group(buffer, Some(c.texture.as_str()), false) {
                        self.queue.write_buffer(buffer, 0, bytemuck::bytes_of(&u));
                        cloud_draws.push(SkyDraw {
                            pipe: Pipe::Alpha,
                            group,
                            mesh: Some(p.mesh),
                        });
                    }
                }
                continue;
            }
            let (pipe, texture) = match p.kind {
                SkyKind::Atmosphere => {
                    u.c0 = color4(space, frame.upper);
                    u.c1 = color4(space, frame.lower);
                    u.c2 = color4(space, frame.horizon);
                    (Pipe::Alpha, None)
                }
                _ => {
                    u.c0 = color4(space, frame.stars);
                    (Pipe::Additive, p.texture.as_deref())
                }
            };
            if let Some(group) = self.sky_group(&p.uniform, texture, false) {
                self.queue
                    .write_buffer(&p.uniform, 0, bytemuck::bytes_of(&u));
                draws.push(SkyDraw {
                    pipe,
                    group,
                    mesh: Some(p.mesh),
                });
            }
        }
        if let Some(sun) = &frame.sun {
            // The glare first, so the disc is on top.
            let quads = [
                (
                    &sun.glare_texture,
                    sun.glare_color,
                    GLARE_HALF_SIZE,
                    1,
                    false,
                ),
                (&sun.texture, sun.disc_color, SUN_HALF_SIZE, 0, true),
            ];
            for (tex, color, half, slot, disc) in quads {
                let mut u = SkyUniform::new(if disc { code::DISC } else { code::BILLBOARD });
                u.c0 = color4(space, color);
                u.dir = sun.to_sun.extend(half).to_array();
                let buffer = &self.sky.quads[slot];
                if let Some(group) = self.sky_group(buffer, Some(tex), true) {
                    self.queue.write_buffer(buffer, 0, bytemuck::bytes_of(&u));
                    draws.push(SkyDraw {
                        pipe: if disc { Pipe::Disc } else { Pipe::Billboard },
                        group,
                        mesh: None,
                    });
                }
            }
        }
        draws.append(&mut cloud_draws);
        self.sky.draws = draws;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sky_shader_parses_with_the_shared_frame_block() {
        let module = naga::front::wgsl::parse_str(&sky_shader_source()).expect("parse");
        let entries: Vec<_> = module
            .entry_points
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert!(entries.contains(&"vs_dome"));
        assert!(entries.contains(&"vs_billboard"));
        assert!(entries.contains(&"fs_main"));
        // The uniform block matches the Rust struct.
        let (_, sky) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Sky"))
            .expect("Sky");
        let naga::TypeInner::Struct { span, .. } = &sky.inner else {
            panic!("Sky is a struct");
        };
        assert_eq!(*span as usize, size_of::<SkyUniform>());
    }
}
