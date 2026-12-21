//! Headless GPU check of the soft particle pass: a soft particle fades
//! against the depth of the frame it is drawn in, whatever sizes the
//! frames before had. Needs a GPU (or a software adapter such as
//! lavapipe); no game data:
//! `cargo test -p sky-render --release --test soft_gpu -- --ignored --nocapture`

use glam::Mat4;
use sky_render::batch::{Batch, FramePlan, InstanceRaw, ParticleDraw, ParticleFrame};
use sky_render::material::{AlphaBlend, AlphaState, BlendFactor, Material};
use sky_render::texture::{ROW_ALIGN, UploadLevel};
use sky_render::{
    FlyCamera, Gpu, Indices, Lighting, Offscreen, PackedMesh, Renderer, ShadingSpace,
    TextureUpload, Vertex,
};

const SIZE: u32 = 128;
const CLEAR: wgpu::Color = wgpu::Color::BLACK;

fn white() -> TextureUpload {
    let (w, h) = (4u32, 4u32);
    let row = w * 4;
    let pitch = row.next_multiple_of(ROW_ALIGN);
    let mut data = Vec::new();
    for _ in 0..h {
        data.extend(std::iter::repeat_n(255u8, row as usize));
        data.resize(data.len() + (pitch - row) as usize, 0);
    }
    TextureUpload {
        format: wgpu::TextureFormat::Rgba8Unorm,
        view_formats: vec![wgpu::TextureFormat::Rgba8UnormSrgb],
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        dimension: wgpu::TextureDimension::D2,
        view_dimension: wgpu::TextureViewDimension::D2,
        mip_level_count: 1,
        levels: vec![UploadLevel {
            mip: 0,
            layer: 0,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            bytes_per_row: pitch,
            rows_per_image: h,
            data,
        }],
    }
}

/// A square of `side` at distance `x` along +X facing the camera.
fn quad_vertices(x: f32, side: f32) -> [Vertex; 4] {
    let h = side / 2.0;
    let v = |y: f32, z: f32, u: f32, vv: f32| Vertex {
        position: [x, y, z],
        normal: [-1.0, 0.0, 0.0],
        tangent: [0.0, -1.0, 0.0, -1.0],
        uv: [u, vv],
        color: [255; 4],
    };
    [
        v(h, h, 0.0, 0.0),
        v(-h, h, 1.0, 0.0),
        v(-h, -h, 1.0, 1.0),
        v(h, -h, 0.0, 1.0),
    ]
}

struct Rig {
    gpu: Gpu,
    renderer: Renderer,
}

impl Rig {
    fn new() -> Rig {
        let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
        let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
        renderer
            .upload_texture("test/white.dds", &white())
            .expect("white");
        Rig { gpu, renderer }
    }

    /// One frame at `size`: a wall 100 units away when `wall`, and a soft
    /// particle (fading over 50 units) a hair in front of where it would
    /// be when `particle`. RGBA8 pixels.
    fn frame(&mut self, size: u32, wall: bool, particle: bool) -> Vec<u8> {
        let mut plan = FramePlan {
            instances: vec![InstanceRaw::new(Mat4::IDENTITY)],
            ..FramePlan::default()
        };
        if wall {
            let v = quad_vertices(100.0, 200.0);
            let mesh = self.renderer.upload_mesh(&PackedMesh {
                vertices: v.to_vec(),
                indices: Indices::new([0, 1, 2, 0, 2, 3], 4),
                bounds: None,
                transform: Mat4::IDENTITY,
            });
            let mut m = Material::default();
            m.textures.diffuse = Some("test/white.dds".into());
            m.two_sided = true;
            let material = self.renderer.add_material(&m);
            plan.opaque.push(Batch {
                mesh,
                material,
                instances: 0..1,
                water: None,
            });
        }
        if particle {
            let mut m = Material::default();
            m.textures.diffuse = Some("test/white.dds".into());
            m.two_sided = true;
            m.soft_depth = 50.0;
            m.alpha = AlphaState {
                blend: Some(AlphaBlend {
                    src: BlendFactor::SrcAlpha,
                    dst: BlendFactor::OneMinusSrcAlpha,
                }),
                ..AlphaState::default()
            };
            let material = self.renderer.add_material(&m);
            plan.particles = ParticleFrame {
                vertices: quad_vertices(99.9, 40.0).to_vec(),
                indices: vec![0, 1, 2, 0, 2, 3],
                draws: vec![ParticleDraw {
                    material,
                    indices: 0..6,
                    center: glam::Vec3::new(99.9, 0.0, 0.0),
                }],
                view_model_draws: Vec::new(),
            };
        }
        let target = Offscreen::new(&self.gpu.device, size, size, self.renderer.color_format());
        self.renderer.render(
            &target.view,
            (size, size),
            &FlyCamera::default(),
            &Lighting::default(),
            &plan,
            CLEAR,
        );
        target
            .read_rgba8(&self.gpu.device, &self.gpu.queue)
            .expect("readback")
    }
}

/// The colour of the middle pixel.
fn centre(px: &[u8], size: u32) -> [u8; 3] {
    let i = ((size / 2 * size + size / 2) * 4) as usize;
    [px[i], px[i + 1], px[i + 2]]
}

#[test]
#[ignore = "needs a GPU"]
fn a_soft_particle_fades_against_the_depth_of_its_own_frame() {
    let mut rig = Rig::new();
    let wall_only = centre(&rig.frame(SIZE, true, false), SIZE);
    let fresh = centre(&Rig::new().frame(SIZE, false, true), SIZE);
    assert!(
        fresh.iter().all(|&c| c > 100),
        "a particle over nothing shows whole: {fresh:?}"
    );

    // The particle just in front of the wall fades into it.
    let against_wall = centre(&rig.frame(SIZE, true, true), SIZE);
    assert!(
        against_wall
            .iter()
            .zip(wall_only)
            .all(|(a, b)| a.abs_diff(b) < 12),
        "against the wall it fades: {against_wall:?} over {wall_only:?}"
    );

    // A frame of another size with no particles, then back to the first
    // size with the wall gone: the depth buffer there is a new one.
    rig.frame(SIZE / 2, true, false);
    let moved = centre(&rig.frame(SIZE, false, true), SIZE);
    assert!(
        moved.iter().zip(fresh).all(|(a, b)| a.abs_diff(b) < 12),
        "it fades against this frame's depth, not an older one: {moved:?} (want {fresh:?})"
    );
}
