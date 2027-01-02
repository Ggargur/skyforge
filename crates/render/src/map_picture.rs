//! The local map's picture: the placed objects and the land drawn from a
//! camera above into a texture, once for each view, and laid on the screen
//! as a flat sepia drawing.
//!
//! TODO(unverified): the colours, the shading between them and the line
//! round the picture; the original's look has no public source.

use crate::camera::FlyCamera;

/// What to draw and where it goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapShot {
    pub camera: FlyCamera,
    /// Left, top, right and bottom, in shares of the screen.
    pub rect: [f32; 4],
}

impl MapShot {
    /// The rect in pixels of a `w`×`h` screen (left, top, width, height);
    /// none when nothing of it is on the screen.
    pub fn pixels(&self, (w, h): (u32, u32)) -> Option<[u32; 4]> {
        let at = |share: f32, of: u32| (share.clamp(0.0, 1.0) * of as f32).round() as u32;
        let [l, t, r, b] = self.rect;
        let (l, r, t, b) = (at(l, w), at(r, w), at(t, h), at(b, h));
        (r > l && b > t).then(|| [l, t, r - l, b - t])
    }
}

const SHADER: &str = r#"
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var near: sampler;
struct Out { @builtin(position) at: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Out(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let c = textureSample(picture, near, in.uv).rgb;
    let lum = dot(c, vec3<f32>(0.299, 0.587, 0.114));
    // Where nothing was drawn the picture is left dark.
    let ground = vec3<f32>(0.09, 0.07, 0.05);
    let low = vec3<f32>(0.24, 0.18, 0.12);
    let pale = vec3<f32>(0.86, 0.76, 0.58);
    let drawn = mix(low, pale, 1.0 - exp(-7.0 * max(lum, 0.0)));
    // A line round the picture, for the frame that goes with the backdrop.
    let px = fwidth(in.uv);
    let edge = any(in.uv < 2.0 * px) || any(in.uv > vec2<f32>(1.0) - 2.0 * px);
    let color = select(ground, drawn, lum > 0.0005);
    return vec4<f32>(select(color, vec3<f32>(0.6), edge), 1.0);
}
"#;

/// The picture drawn last.
pub(crate) struct MapPicture {
    pub(crate) view: wgpu::TextureView,
    pub(crate) size: (u32, u32),
    pub(crate) camera: FlyCamera,
    bind: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl MapPicture {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        camera: FlyCamera,
    ) -> MapPicture {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("local map"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("local map"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("local map"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("local map"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        MapPicture {
            view,
            size,
            camera,
            bind,
            pipeline,
        }
    }

    /// Lays the picture on `target` at `rect` (left, top, width, height).
    pub(crate) fn blit(
        &self,
        enc: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        [x, y, w, h]: [u32; 4],
    ) {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("local map"),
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
        pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rect_is_kept_on_the_screen() {
        let shot = |rect| MapShot {
            camera: FlyCamera::default(),
            rect,
        };
        let on = shot([0.25, 0.1, 0.75, 0.9]).pixels((1280, 720));
        assert_eq!(on, Some([320, 72, 640, 576]));
        let over = shot([-1.0, -1.0e30, 1.0e30, 2.0]).pixels((100, 50));
        assert_eq!(over, Some([0, 0, 100, 50]));
        assert_eq!(shot([f32::NAN; 4]).pixels((100, 50)), None);
        assert_eq!(shot([0.5, 0.5, 0.2, 0.9]).pixels((100, 50)), None);
    }
}
