//! Headless GPU checks of the lighting shader's material techniques on
//! synthetic quads: environment maps, parallax, and alpha-tested coverage
//! at distance. Needs a GPU (or a software adapter such as lavapipe); no
//! game data:
//! `cargo test -p sky-render --test it materials_gpu:: -- --ignored --nocapture`

use glam::{Mat4, Vec3};
use sky_render::batch::{Batch, FramePlan, InstanceRaw, MaterialId};
use sky_render::material::{
    AlphaBlend, AlphaCompare, AlphaState, AlphaTest, BlendFactor, Material,
};
use sky_render::texture::{ROW_ALIGN, UploadLevel};
use sky_render::{
    FlyCamera, Gpu, Indices, Lighting, Offscreen, PackedMesh, Renderer, ShadingSpace,
    TextureUpload, Vertex,
};

const SIZE: u32 = 128;
const CLEAR: wgpu::Color = wgpu::Color::BLACK;

/// An RGBA8 texture from its levels (each `w`×`h` texels, tightly packed),
/// `layers` faces per level stacked in `levels[mip][layer]`.
fn rgba(levels: &[Vec<Vec<u8>>], w: u32, h: u32, cube: bool) -> TextureUpload {
    let mut out = Vec::new();
    for (mip, faces) in levels.iter().enumerate() {
        let (lw, lh) = ((w >> mip).max(1), (h >> mip).max(1));
        let row = lw * 4;
        let pitch = row.next_multiple_of(ROW_ALIGN);
        for (layer, px) in faces.iter().enumerate() {
            let mut data = Vec::new();
            for r in px.chunks_exact(row as usize) {
                data.extend_from_slice(r);
                data.resize(data.len() + (pitch - row) as usize, 0);
            }
            out.push(UploadLevel {
                mip: mip as u32,
                layer: layer as u32,
                size: wgpu::Extent3d {
                    width: lw,
                    height: lh,
                    depth_or_array_layers: 1,
                },
                bytes_per_row: pitch,
                rows_per_image: lh,
                data,
            });
        }
    }
    TextureUpload {
        format: wgpu::TextureFormat::Rgba8Unorm,
        view_formats: vec![wgpu::TextureFormat::Rgba8UnormSrgb],
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: levels[0].len() as u32,
        },
        dimension: wgpu::TextureDimension::D2,
        view_dimension: if cube {
            wgpu::TextureViewDimension::Cube
        } else {
            wgpu::TextureViewDimension::D2
        },
        mip_level_count: levels.len() as u32,
        levels: out,
    }
}

/// A one-level 2D texture whose texel at (x, y) is `f(x, y)`.
fn image(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> TextureUpload {
    let f = &f;
    let px: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).flat_map(move |x| f(x, y)))
        .collect();
    rgba(&[vec![px]], w, h, false)
}

/// A square of side `side` at distance `x` along +X facing the camera
/// (normal −X), UVs 0..`tiles` across, tangent along +u.
fn quad(x: f32, side: f32, tiles: f32) -> PackedMesh {
    let h = side / 2.0;
    let v = |y: f32, z: f32, u: f32, vv: f32| Vertex {
        position: [x, y, z],
        normal: [-1.0, 0.0, 0.0],
        // u grows toward −Y (screen right); v toward −Z (down): the
        // bitangent is (0, 0, −1) = cross(n, t) * −1.
        tangent: [0.0, -1.0, 0.0, -1.0],
        uv: [u, vv],
        color: [255; 4],
    };
    PackedMesh {
        vertices: vec![
            v(h, h, 0.0, 0.0),
            v(-h, h, tiles, 0.0),
            v(-h, -h, tiles, tiles),
            v(h, -h, 0.0, tiles),
        ],
        indices: Indices::new([0, 1, 2, 0, 2, 3], 4),
        bounds: None,
        transform: Mat4::IDENTITY,
    }
}

struct Rig {
    gpu: Gpu,
    renderer: Renderer,
}

impl Rig {
    fn new() -> Rig {
        let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
        let renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
        Rig { gpu, renderer }
    }

    /// Draws `mesh` with `material` from `camera`; RGBA8 pixels.
    fn draw(&mut self, mesh: &PackedMesh, material: &Material, camera: &FlyCamera) -> Vec<u8> {
        let mesh = self.renderer.upload_mesh(mesh);
        let material: MaterialId = self.renderer.add_material(material);
        let blended = self
            .renderer
            .material_of(material)
            .is_some_and(Material::is_blended);
        let batch = Batch {
            mesh,
            material,
            instances: 0..1,
            water: None,
        };
        let mut plan = FramePlan {
            instances: vec![InstanceRaw::new(Mat4::IDENTITY)],
            ..FramePlan::default()
        };
        let list = if blended {
            &mut plan.blended
        } else {
            &mut plan.opaque
        };
        list.push(batch);
        let target = Offscreen::new(&self.gpu.device, SIZE, SIZE, self.renderer.color_format());
        self.renderer.render(
            &target.view,
            (SIZE, SIZE),
            camera,
            &Lighting::default(),
            &plan,
            CLEAR,
        );
        target
            .read_rgba8(&self.gpu.device, &self.gpu.queue)
            .expect("readback")
    }
}

fn mean(px: &[u8]) -> f64 {
    let rgb: Vec<f64> = px
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| p[..3].iter().map(|&c| f64::from(c)))
        .collect();
    rgb.iter().sum::<f64>() / rgb.len() as f64
}

fn covered(px: &[u8]) -> usize {
    px.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[..3] != [0, 0, 0])
        .count()
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
        .count()
}

fn lit(shader_type: u32) -> Material {
    let mut m = Material {
        shader_type,
        two_sided: true,
        ..Material::default()
    };
    m.textures.diffuse = Some("test/diffuse.dds".into());
    m
}

#[test]
#[ignore = "needs a GPU"]
fn an_environment_map_reflects_its_cube_where_the_mask_allows() {
    let mut rig = Rig::new();
    let r = &mut rig.renderer;
    r.upload_texture("test/diffuse.dds", &image(4, 4, |_, _| [64, 64, 64, 255]))
        .expect("diffuse");
    let face = vec![200u8, 180, 120, 255];
    r.upload_texture("test/cube.dds", &rgba(&[vec![face; 6]], 1, 1, true))
        .expect("cube");
    r.upload_texture("test/black.dds", &image(4, 4, |_, _| [0, 0, 0, 255]))
        .expect("mask");
    let camera = FlyCamera::default();
    let mesh = quad(100.0, 200.0, 1.0);

    let plain = rig.draw(&mesh, &lit(0), &camera);
    let mut env = lit(1);
    env.textures.envmap = Some("test/cube.dds".into());
    env.envmap_scale = 1.0;
    let shiny = rig.draw(&mesh, &env, &camera);
    let mut masked = env.clone();
    masked.textures.env_mask = Some("test/black.dds".into());
    let masked = rig.draw(&mesh, &masked, &camera);
    let mut eye = env.clone();
    eye.shader_type = 16;
    eye.envmap_scale = 0.5;
    let eye = rig.draw(&mesh, &eye, &camera);
    let (p, s, m, e) = (mean(&plain), mean(&shiny), mean(&masked), mean(&eye));
    println!("plain {p:.1}, envmap {s:.1}, masked {m:.1}, eye envmap at half {e:.1}");
    assert!(
        covered(&plain) > (SIZE * SIZE / 2) as usize,
        "the quad fills the view"
    );
    assert!(s > p + 60.0, "the reflection brightens the surface");
    assert!((m - p).abs() < 1.0, "a black mask hides it");
    assert!(
        e > p + 30.0 && e < s - 30.0,
        "the eye type reflects by its scale"
    );
}

#[test]
#[ignore = "needs a GPU"]
fn a_height_map_moves_the_texture_seen_at_an_angle() {
    let mut rig = Rig::new();
    let r = &mut rig.renderer;
    // Thin vertical stripes, so any shift along u shows.
    r.upload_texture(
        "test/diffuse.dds",
        &image(64, 64, |x, _| {
            if x % 8 < 4 {
                [230, 230, 230, 255]
            } else {
                [20, 20, 20, 255]
            }
        }),
    )
    .expect("diffuse");
    // Bumps: high in the middle of every stripe pair.
    r.upload_texture(
        "test/height.dds",
        &image(64, 64, |x, y| {
            let h = if (x / 16 + y / 16) % 2 == 0 { 255 } else { 0 };
            [h, h, h, 255]
        }),
    )
    .expect("height");
    // Looking at the quad from the side, about 50 degrees off its normal.
    let camera = FlyCamera {
        position: Vec3::new(0.0, 120.0, 0.0),
        yaw: (-120.0f32).atan2(100.0),
        ..FlyCamera::default()
    };
    let mesh = quad(100.0, 400.0, 2.0);
    let mut flat = lit(0);
    flat.textures.height = Some("test/height.dds".into());
    let flat = rig.draw(&mesh, &flat, &camera);
    let mut offset = lit(3);
    offset.textures.height = Some("test/height.dds".into());
    let offset_px = rig.draw(&mesh, &offset, &camera);
    let mut occlusion = lit(7);
    occlusion.textures.height = Some("test/height.dds".into());
    occlusion.parallax_occlusion = Some([16.0, 1.0]);
    let occlusion_px = rig.draw(&mesh, &occlusion, &camera);
    let n = covered(&flat);
    let (d_offset, d_occlusion) = (
        differing(&flat, &offset_px),
        differing(&flat, &occlusion_px),
    );
    println!("{n} pixels; parallax moves {d_offset}, parallax occlusion {d_occlusion}");
    assert!(n > (SIZE * SIZE / 3) as usize);
    assert!(d_offset > n / 20, "parallax changes what is seen");
    assert!(
        d_occlusion > n / 20,
        "parallax occlusion changes what is seen"
    );
    assert!(differing(&offset_px, &occlusion_px) > 0);
}

/// A foliage-like texture: alpha 1 on one texel in two, so every mip
/// below the top averages to 0.45, under a 0.5 test.
fn foliage() -> TextureUpload {
    let (w, h) = (64u32, 64u32);
    let mut levels = Vec::new();
    for mip in 0..7 {
        let (lw, lh) = ((w >> mip).max(1), (h >> mip).max(1));
        let px: Vec<u8> = (0..lh)
            .flat_map(|y| {
                (0..lw).flat_map(move |x| {
                    let a = if mip == 0 {
                        if (x + y) % 2 == 0 { 230 } else { 0 }
                    } else {
                        115
                    };
                    [40, 160, 40, a]
                })
            })
            .collect();
        levels.push(vec![px]);
    }
    rgba(&levels, w, h, false)
}

#[test]
#[ignore = "needs a GPU"]
fn alpha_tested_foliage_keeps_its_coverage_far_away() {
    let mut rig = Rig::new();
    rig.renderer
        .upload_texture("test/diffuse.dds", &foliage())
        .expect("foliage");
    let mut leaves = lit(0);
    leaves.alpha = AlphaState {
        test: Some(AlphaTest {
            func: AlphaCompare::Greater,
            threshold: 0.5,
        }),
        ..AlphaState::default()
    };
    let camera = FlyCamera::default();
    // Close: the top level, half the texels pass.
    let near = rig.draw(&quad(100.0, 200.0, 1.0), &leaves, &camera);
    // Far: the quad covers ~8 pixels across, sampling mip 3 or so, whose
    // alpha (0.45) fails the test unless raised for the distance.
    let far = rig.draw(&quad(1600.0, 200.0, 1.0), &leaves, &camera);
    let footprint = 200.0 / 1600.0 / (2.0 * (65f64.to_radians() / 2.0).tan()) * f64::from(SIZE);
    let (n, f) = (covered(&near), covered(&far));
    println!(
        "near {n} pixels; far {f} of about {:.0}",
        footprint * footprint
    );
    assert!(n > 1000);
    assert!(
        f as f64 > 0.5 * footprint * footprint,
        "the distant foliage vanished: {f} pixels"
    );
}

/// The draws of an actor faded to `0.4` (`Actor.SetAlpha`): the material
/// blended, its opacity scaled and the test's threshold with it.
#[test]
#[ignore = "needs a GPU"]
fn a_faded_cut_out_keeps_its_shape_and_shows_through() {
    let mut rig = Rig::new();
    // Alpha 200 and 50 in stripes: the first passes a threshold of 0.5.
    let stripes = image(64, 64, |x, _| {
        [255, 255, 255, if x % 16 < 8 { 200 } else { 50 }]
    });
    rig.renderer
        .upload_texture("test/diffuse.dds", &stripes)
        .expect("stripes");
    let mut solid = lit(0);
    solid.alpha.test = Some(AlphaTest {
        func: AlphaCompare::Greater,
        threshold: 0.5,
    });
    let mut faded = solid.clone();
    faded.opacity = 0.4;
    faded.cover = true;
    faded.alpha.test = Some(AlphaTest {
        func: AlphaCompare::Greater,
        threshold: 0.2,
    });
    faded.alpha.blend = Some(AlphaBlend {
        src: BlendFactor::SrcAlpha,
        dst: BlendFactor::OneMinusSrcAlpha,
    });
    let camera = FlyCamera::default();
    let mesh = quad(100.0, 200.0, 1.0);
    let whole = rig.draw(&mesh, &solid, &camera);
    let half = rig.draw(&mesh, &faded, &camera);
    assert_eq!(covered(&half), covered(&whole), "the same texels are cut");
    let ratio = mean(&half) / mean(&whole);
    assert!((ratio - 0.4).abs() < 0.03, "{ratio}");
}

/// A DX10 DDS of BC1 (`dxgi` 71) blocks, `w`×`h` with `mips` levels.
fn bc1_dds(w: u32, h: u32, mips: u32, blocks: &[[u8; 8]]) -> Vec<u8> {
    let mut v = Vec::new();
    let mut u = |x: u32| v.extend_from_slice(&x.to_le_bytes());
    u(u32::from_le_bytes(*b"DDS "));
    u(124);
    u(0x1 | 0x2 | 0x4 | 0x1000 | 0x20000); // caps|height|width|pixelformat|mipmapcount
    u(h);
    u(w);
    u(0);
    u(0);
    u(mips);
    for _ in 0..11 {
        u(0);
    }
    u(32);
    u(0x4); // FOURCC
    u(u32::from_le_bytes(*b"DX10"));
    for _ in 0..5 {
        u(0);
    }
    u(0x1000);
    for _ in 0..4 {
        u(0);
    }
    // DX10 header: format, 2D, no flags, one element, no misc.
    for x in [71, 3, 0, 1, 0] {
        u(x);
    }
    v.extend(blocks.iter().flatten());
    v
}

#[test]
#[ignore = "needs a GPU"]
fn a_mipmapped_bc_texture_uploads_decoded_without_bc_support() {
    let mut rig = Rig::new();
    // As on an adapter that cannot sample BC: the 2x2 and 1x1 mips are
    // decoded into RGBA8 levels of their own size, not 4x4 blocks.
    rig.renderer.bc_supported = false;
    let solid = |c: u16| {
        let [lo, hi] = c.to_le_bytes();
        [lo, hi, lo, hi, 0, 0, 0, 0]
    };
    let blocks = [0xF800u16; 7].map(solid);
    let bytes = bc1_dds(8, 8, 4, &blocks);
    let dds = sky_dds::Dds::parse(&bytes).expect("dds");
    let up = TextureUpload::from_dds(&dds).expect("upload");
    assert_eq!(up.mip_level_count, 4);
    let scope = rig
        .gpu
        .device
        .push_error_scope(wgpu::ErrorFilter::Validation);
    rig.renderer
        .upload_texture("test/diffuse.dds", &up)
        .expect("upload");
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "{error:?}");
    let camera = FlyCamera::default();
    let px = rig.draw(&quad(100.0, 200.0, 1.0), &lit(0), &camera);
    let centre = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
    let c = &px[centre..centre + 4];
    assert!(c[0] > 2 * c[1].max(c[2]), "the quad is not red: {c:?}");
}

/// A mod's cube map where a flat texture belongs, and one that is no cube.
#[test]
#[ignore = "needs a GPU"]
fn a_texture_of_the_wrong_kind_does_not_end_the_game() {
    let mut rig = Rig::new();
    let cube = |width: u32| {
        let size = wgpu::Extent3d {
            width,
            height: 4,
            depth_or_array_layers: 6,
        };
        TextureUpload {
            format: wgpu::TextureFormat::Rgba8Unorm,
            view_formats: Vec::new(),
            size,
            dimension: wgpu::TextureDimension::D2,
            view_dimension: wgpu::TextureViewDimension::Cube,
            mip_level_count: 1,
            levels: (0..6)
                .map(|layer| UploadLevel {
                    mip: 0,
                    layer,
                    size: wgpu::Extent3d {
                        depth_or_array_layers: 1,
                        ..size
                    },
                    bytes_per_row: ROW_ALIGN,
                    rows_per_image: 4,
                    data: vec![255; (ROW_ALIGN * 4) as usize],
                })
                .collect(),
        }
    };
    assert!(rig.renderer.upload_texture("t/no.dds", &cube(8)).is_err());
    rig.renderer
        .upload_texture("t/cube.dds", &cube(4))
        .expect("upload");
    let scope = rig
        .gpu
        .device
        .push_error_scope(wgpu::ErrorFilter::Validation);
    assert!(rig.renderer.set_lod_noise(Some("t/cube.dds")));
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "{error:?}");
}
