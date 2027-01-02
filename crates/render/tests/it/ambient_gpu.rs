//! Headless GPU check of the directional ambient: which of its six colours
//! lights a surface by the way it faces (#379). Needs a GPU (or a software
//! adapter); no game data:
//! `cargo test -p sky-render --test it ambient_gpu:: -- --ignored`

use glam::{Mat4, Vec3};
use sky_render::batch::{Batch, FramePlan, InstanceRaw};
use sky_render::material::Material;
use sky_render::{
    FlyCamera, Gpu, Indices, Lighting, Offscreen, PackedMesh, Renderer, ShadingSpace, Vertex,
};

const SIZE: u32 = 16;

/// A white square under the camera whose vertices all carry `normal`,
/// whatever the way it is laid out; the centre pixel.
fn lit(r: &mut Renderer, gpu: &Gpu, lighting: &Lighting, normal: Vec3) -> [u8; 3] {
    let t = normal.any_orthonormal_vector();
    let v = |x: f32, y: f32| Vertex {
        position: [x, y, 0.0],
        normal: normal.to_array(),
        tangent: [t.x, t.y, t.z, 1.0],
        uv: [0.0, 0.0],
        color: [255; 4],
    };
    let mesh = r.upload_mesh(&PackedMesh {
        vertices: vec![
            v(-500.0, -500.0),
            v(500.0, -500.0),
            v(500.0, 500.0),
            v(-500.0, 500.0),
        ],
        indices: Indices::new([0, 1, 2, 0, 2, 3], 4),
        bounds: None,
        transform: Mat4::IDENTITY,
    });
    let material = r.add_material(&Material {
        vertex_colors: true,
        two_sided: true,
        ..Material::default()
    });
    let plan = FramePlan {
        instances: vec![InstanceRaw::new(Mat4::IDENTITY)],
        opaque: vec![Batch {
            mesh,
            material,
            instances: 0..1,
            water: None,
        }],
        ..FramePlan::default()
    };
    let camera = FlyCamera {
        position: Vec3::new(0.0, 0.0, 100.0),
        pitch: -89f32.to_radians(),
        ..FlyCamera::default()
    };
    let target = Offscreen::new(&gpu.device, SIZE, SIZE, r.color_format());
    r.render(
        &target.view,
        (SIZE, SIZE),
        &camera,
        lighting,
        &plan,
        wgpu::Color::BLACK,
    );
    let px = target
        .read_rgba8(&gpu.device, &gpu.queue)
        .expect("readback");
    let i = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
    [px[i], px[i + 1], px[i + 2]]
}

/// Each colour is named for the way its light travels, so it lights the
/// faces turned the other way: `Z-`, the light from the sky, the floors.
#[test]
#[ignore = "needs a GPU"]
fn a_face_takes_the_ambient_colour_travelling_toward_it() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut r = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    // In the file's order: X+, X-, Y+, Y-, Z+, Z-.
    let cube = [
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(0.0, 1.0, 1.0),
        Vec3::new(1.0, 0.0, 1.0),
    ];
    let lighting = Lighting {
        sun_color: Vec3::ZERO,
        ambient_cube: Some(cube),
        ..Lighting::default()
    };
    for (normal, face) in [
        (Vec3::X, 1),
        (Vec3::NEG_X, 0),
        (Vec3::Y, 3),
        (Vec3::NEG_Y, 2),
        (Vec3::Z, 5),
        (Vec3::NEG_Z, 4),
    ] {
        let px = lit(&mut r, &gpu, &lighting, normal);
        let want = cube[face].to_array().map(|c| c > 0.5);
        assert_eq!(px.map(|c| c > 64), want, "{normal}: {px:?}");
    }
    assert_eq!(lighting.ambient_up(), cube[5]);
}
