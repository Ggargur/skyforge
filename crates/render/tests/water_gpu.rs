//! Headless GPU checks of the water pass's place in the frame: blended
//! surfaces in front of the water stay in front of it (#115), and ones
//! under it stay under it. Needs a GPU (or a software adapter such as
//! lavapipe); no game data:
//! `cargo test -p sky-render --release --test water_gpu -- --ignored --nocapture`

use std::sync::Arc;

use glam::{Mat4, Vec2};
use sky_render::batch::{Batch, FramePlan, InstanceRaw};
use sky_render::material::{AlphaBlend, AlphaState, BlendFactor, Material};
use sky_render::{
    FlyCamera, Gpu, Indices, Lighting, Offscreen, PackedMesh, Renderer, ShadingSpace, Vertex,
    WaterPlane, WaterStyle,
};

const SIZE: u32 = 64;
const CLEAR: wgpu::Color = wgpu::Color::BLACK;

/// A horizontal square of half side `h` at height `z`, facing up, in
/// vertex colour `color`.
fn floor(z: f32, h: f32, color: [u8; 4]) -> PackedMesh {
    let v = |x: f32, y: f32| Vertex {
        position: [x, y, z],
        normal: [0.0, 0.0, 1.0],
        tangent: [1.0, 0.0, 0.0, 1.0],
        uv: [0.0, 0.0],
        color,
    };
    PackedMesh {
        vertices: vec![v(-h, -h), v(h, -h), v(h, h), v(-h, h)],
        indices: Indices::new([0, 1, 2, 0, 2, 3], 4),
        bounds: None,
        transform: Mat4::IDENTITY,
    }
}

fn plain(color: bool) -> Material {
    Material {
        vertex_colors: color,
        two_sided: true,
        ..Material::default()
    }
}

/// A blended (source alpha over) surface, fully opaque: whatever lies
/// behind it must not show.
fn blended() -> Material {
    Material {
        alpha: AlphaState {
            blend: Some(AlphaBlend {
                src: BlendFactor::SrcAlpha,
                dst: BlendFactor::OneMinusSrcAlpha,
            }),
            ..AlphaState::default()
        },
        z_write: false,
        ..plain(true)
    }
}

/// Renders a grey floor at z -400, optionally a water plane at z 0 and a
/// red blended square at `glass` (height), from straight above; the
/// centre pixel.
fn centre(water: bool, glass: Option<f32>) -> [u8; 4] {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut r = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let ground = r.upload_mesh(&floor(-400.0, 4000.0, [128, 128, 128, 255]));
    let ground_mat = r.add_material(&plain(true));
    let mut plan = FramePlan {
        instances: vec![InstanceRaw::new(Mat4::IDENTITY)],
        opaque: vec![Batch {
            mesh: ground,
            material: ground_mat,
            instances: 0..1,
            water: None,
        }],
        ..FramePlan::default()
    };
    if let Some(z) = glass {
        let mesh = r.upload_mesh(&floor(z, 500.0, [255, 0, 0, 255]));
        let material = r.add_material(&blended());
        plan.blended.push(Batch {
            mesh,
            material,
            instances: 0..1,
            water: None,
        });
    }
    if water {
        r.add_water_plane(&WaterPlane {
            min: Vec2::splat(-4000.0),
            max: Vec2::splat(4000.0),
            height: 0.0,
            style: Arc::new(WaterStyle::default()),
        });
    }
    let camera = FlyCamera {
        position: glam::Vec3::new(0.0, 0.0, 600.0),
        pitch: -89f32.to_radians(),
        ..FlyCamera::default()
    };
    let target = Offscreen::new(&gpu.device, SIZE, SIZE, r.color_format());
    r.render(
        &target.view,
        (SIZE, SIZE),
        &camera,
        &Lighting::default(),
        &plan,
        CLEAR,
    );
    let px = target
        .read_rgba8(&gpu.device, &gpu.queue)
        .expect("readback");
    let i = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    (0..3).all(|i| a[i].abs_diff(b[i]) <= 3)
}

/// #115: an opaque-looking blended surface above the water hides it, as
/// it does without water.
#[test]
#[ignore = "needs a GPU"]
fn a_blended_surface_in_front_of_water_is_not_covered_by_it() {
    let dry = centre(false, Some(200.0));
    let wet = centre(true, Some(200.0));
    let water_only = centre(true, None);
    eprintln!("glass {dry:?}, glass over water {wet:?}, water {water_only:?}");
    assert!(!close(dry, water_only), "the water must show without glass");
    assert!(
        close(wet, dry),
        "water drew over the glass: {wet:?} vs {dry:?}"
    );
}

/// The other side: a blended surface under the water is behind it, not
/// drawn over it.
#[test]
#[ignore = "needs a GPU"]
fn a_blended_surface_under_water_stays_under_it() {
    let wet = centre(true, Some(-200.0));
    let water_only = centre(true, None);
    let dry = centre(false, Some(-200.0));
    eprintln!("glass under water {wet:?}, water {water_only:?}, glass {dry:?}");
    assert!(!close(wet, dry), "the glass drew over the water: {wet:?}");
}
