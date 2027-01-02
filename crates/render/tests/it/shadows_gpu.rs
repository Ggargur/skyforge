//! Headless GPU check of the sun's shadows: what is shaded, by what, and
//! that the edges stay put when the camera moves. Needs a GPU (or a
//! software adapter); no game data:
//! `cargo test -p sky-render --test it shadows_gpu:: -- --ignored`

use glam::{Mat4, Vec3};
use sky_render::batch::{ActorTint, SkinnedItem};
use sky_render::batch::{Batch, DrawItem, FramePlan, InstanceRaw, MaterialId, MeshId};
use sky_render::grass::{GrassBatch, GrassInstance};
use sky_render::lod::LodShape;
use sky_render::lod_trees::{TreeBillboards, TreeInstance};
use sky_render::material::TextureSlots;
use sky_render::material::{
    AlphaBlend, AlphaCompare, AlphaState, AlphaTest, BlendFactor, Material,
};
use sky_render::shadow::ShadowSettings;
use sky_render::skin::SkinVertex;
use sky_render::terrain::{TerrainQuad, TerrainVertex};
use sky_render::{
    Aabb, FlyCamera, Gpu, Indices, Lighting, Model, Offscreen, PackedMesh, Renderer, ShadingSpace,
    SunShadows, TextureUpload, Vertex,
};

const SIZE: u32 = 128;

/// A renderer, the ground (a white square, lit by the sun alone) and a
/// wall 200 units wide and high across the x axis, its foot at its origin.
struct Stage {
    gpu: Gpu,
    r: Renderer,
    ground: MeshId,
    wall: MeshId,
    white: MaterialId,
}

fn quad(corners: [Vec3; 4], normal: Vec3, alpha: u8) -> PackedMesh {
    let t = normal.any_orthonormal_vector();
    PackedMesh {
        vertices: corners
            .map(|p| Vertex {
                position: p.to_array(),
                normal: normal.to_array(),
                tangent: [t.x, t.y, t.z, 1.0],
                uv: [0.0; 2],
                color: [255, 255, 255, alpha],
            })
            .to_vec(),
        indices: Indices::new([0, 1, 2, 0, 2, 3], 4),
        bounds: None,
        transform: Mat4::IDENTITY,
    }
}

fn wall(alpha: u8) -> PackedMesh {
    let p = |y, z| Vec3::new(0.0, y, z);
    let corners = [
        p(-100.0, 0.0),
        p(100.0, 0.0),
        p(100.0, 200.0),
        p(-100.0, 200.0),
    ];
    quad(corners, Vec3::X, alpha)
}

/// The sun in the west (-X), 45 degrees up: the wall's shadow is as long
/// as it is high, toward +X.
fn to_sun() -> Vec3 {
    Vec3::new(-1.0, 0.0, 1.0).normalize()
}

impl Stage {
    fn new() -> Stage {
        let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
        let mut r = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
        assert!(r.shadows_supported());
        let p = |x: f32, y: f32| Vec3::new(x, y, 0.0) * 20_000.0;
        let corners = [p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)];
        let ground = r.upload_mesh(&quad(corners, Vec3::Z, 255));
        let wall = r.upload_mesh(&wall(255));
        let white = r.add_material(&Material {
            two_sided: true,
            ..Material::default()
        });
        Stage {
            gpu,
            r,
            ground,
            wall,
            white,
        }
    }

    /// The red channel of the ground seen by `camera`, with `mesh` standing
    /// at `at`: in the shadow maps only, so that it covers nothing.
    fn see(
        &mut self,
        camera: &FlyCamera,
        (mesh, material): (MeshId, MaterialId),
        at: Vec3,
    ) -> Vec<u8> {
        let mut plan = self.floor((self.ground, self.white));
        maps(&mut plan, camera, 2048, |_| Some(((mesh, material), at)));
        self.shoot(camera, &plan)
    }

    /// `floor` lying in view.
    fn floor(&self, (mesh, material): (MeshId, MaterialId)) -> FramePlan {
        FramePlan {
            instances: vec![InstanceRaw::new(Mat4::IDENTITY)],
            opaque: vec![Batch {
                mesh,
                material,
                instances: 0..1,
                water: None,
            }],
            ..FramePlan::default()
        }
    }

    fn shoot(&mut self, camera: &FlyCamera, plan: &FramePlan) -> Vec<u8> {
        let lighting = Lighting {
            sun_direction: -to_sun(),
            sun_color: Vec3::ONE,
            ambient: Vec3::splat(0.2),
            ..Lighting::default()
        };
        let target = Offscreen::new(&self.gpu.device, SIZE, SIZE, self.r.color_format());
        let view = (SIZE, SIZE);
        self.r.render(
            &target.view,
            view,
            camera,
            &lighting,
            plan,
            wgpu::Color::BLACK,
        );
        let px = target
            .read_rgba8(&self.gpu.device, &self.gpu.queue)
            .expect("readback");
        px.as_chunks::<4>().0.iter().map(|p| p[0]).collect()
    }
}

/// Adds the sun's maps to `plan`, each with the shape `cast` gives it.
fn maps(
    plan: &mut FramePlan,
    camera: &FlyCamera,
    resolution: u32,
    cast: impl Fn(usize) -> Option<((MeshId, MaterialId), Vec3)>,
) {
    let sun = SunShadows {
        settings: ShadowSettings {
            resolution,
            ..ShadowSettings::default()
        },
        to_sun: to_sun(),
    };
    plan.shadows.settings = sun.settings;
    for (i, cascade) in sun.cascades(camera, 1.0).into_iter().enumerate() {
        let item = cast(i).map(|((mesh, material), at)| DrawItem {
            mesh,
            material,
            transform: Mat4::from_translation(at),
            blended: false,
            center: at,
            no_sort: false,
            emittance: None,
            water: None,
        });
        plan.add_shadow_map(cascade, item.as_slice(), &[]);
    }
}

fn centre(px: &[u8]) -> u8 {
    px[(SIZE / 2 * SIZE + SIZE / 2) as usize]
}

/// Straight down on `at` from `height` above it (as near as the pitch
/// goes).
fn over(at: Vec3, height: f32) -> FlyCamera {
    let mut c = FlyCamera {
        pitch: -FlyCamera::PITCH_LIMIT,
        // The heights the tests use are chosen for this view.
        fov_y: 65f32.to_radians(),
        ..FlyCamera::default()
    };
    c.position = at - c.forward() * height;
    c
}

/// Ambient 0.2 alone, and with the sun at 45 degrees on top.
const SHADED: u8 = 51;
const LIT: u8 = 231;

#[test]
#[ignore = "needs a GPU"]
fn the_wall_shades_the_ground_behind_it() {
    let mut s = Stage::new();
    let solid = (s.wall, s.white);
    let mut at = |x: f32| centre(&s.see(&over(Vec3::X * x, 300.0), solid, Vec3::ZERO));
    for (x, want) in [(-50.0, LIT), (100.0, SHADED), (180.0, SHADED), (230.0, LIT)] {
        let got = at(x);
        assert!(got.abs_diff(want) <= 2, "at {x}: {got}, not {want}");
    }
}

/// The wall stands behind the eye, out of view; its shadow falls before
/// it. And far off, seen by the wide map, but not past the distance.
#[test]
#[ignore = "needs a GPU"]
fn a_shadow_comes_from_out_of_view_and_ends_at_the_distance() {
    let mut s = Stage::new();
    let solid = (s.wall, s.white);
    let ahead = FlyCamera {
        position: Vec3::new(20.0, 0.0, 60.0),
        pitch: -45f32.to_radians(),
        ..FlyCamera::default()
    };
    assert!(centre(&s.see(&ahead, solid, Vec3::ZERO)).abs_diff(SHADED) <= 2);
    let mut from = |height| centre(&s.see(&over(Vec3::X * 100.0, height), solid, Vec3::ZERO));
    assert!(from(5000.0).abs_diff(SHADED) <= 2, "the wide map");
    let fading = from(7600.0);
    assert!(fading > SHADED + 20 && fading < LIT - 20, "{fading}");
    assert_eq!(from(9000.0), LIT);
}

/// What an alpha test cuts out lets the sun through, and a material that
/// casts nothing shades nothing.
#[test]
#[ignore = "needs a GPU"]
fn holes_and_shapes_that_cast_none_let_the_sun_through() {
    let mut s = Stage::new();
    let cut = Material {
        vertex_alpha: true,
        alpha: AlphaState {
            test: Some(AlphaTest {
                func: AlphaCompare::Greater,
                threshold: 0.5,
            }),
            ..Default::default()
        },
        ..Material::default()
    };
    let leaves = s.r.add_material(&cut);
    let none = s.r.add_material(&Material {
        casts_shadows: false,
        ..Material::default()
    });
    let gone = s.r.upload_mesh(&wall(40));
    let camera = over(Vec3::X * 100.0, 300.0);
    let full = s.wall;
    let mut see = |mesh, material| centre(&s.see(&camera, (mesh, material), Vec3::ZERO));
    assert!(see(full, leaves).abs_diff(SHADED) <= 2);
    assert_eq!(see(gone, leaves), LIT);
    assert_eq!(see(full, none), LIT);
}

/// The camera moves by whole pixels of the ground: the picture moves with
/// it and the shadow's edges stay as they were.
#[test]
#[ignore = "needs a GPU"]
fn the_edges_stay_put_as_the_camera_moves() {
    let mut s = Stage::new();
    let solid = (s.wall, s.white);
    let at = Vec3::new(0.37, 0.21, 0.0);
    let height = 200.0;
    let base = over(Vec3::X * 100.0, height);
    // A step sideways moves the middle rows by whole pixels; the others not
    // quite, since the camera cannot look straight down.
    let pixel = 2.0 * height * (base.fov_y * 0.5).tan() / SIZE as f32;
    let first = s.see(&base, solid, at);
    let edge = first.contains(&SHADED) && first.contains(&LIT);
    assert!(edge, "the edge is in the picture");
    for steps in [1usize, 3, 10] {
        let mut c = base;
        c.position += c.right() * pixel * steps as f32;
        let now = s.see(&c, solid, at);
        let size = SIZE as usize;
        let rows = first.chunks(size).zip(now.chunks(size));
        let rows = rows.skip(size / 2 - 4).take(8);
        let most = rows
            .flat_map(|(a, b)| a[steps..].iter().zip(&b[..size - steps]))
            .map(|(a, b)| a.abs_diff(*b))
            .max();
        assert!(most <= Some(3), "{steps} pixels on: {most:?} levels off");
    }
}

/// `material` as an actor's fade leaves it: blended, by its opacity alone.
fn faded(opacity: f32) -> Material {
    Material {
        cover: true,
        opacity,
        alpha: AlphaState {
            blend: Some(AlphaBlend {
                src: BlendFactor::SrcAlpha,
                dst: BlendFactor::OneMinusSrcAlpha,
            }),
            ..AlphaState::default()
        },
        ..Material::default()
    }
}

/// An actor made invisible throws no shadow, one hardly faded still does.
#[test]
#[ignore = "needs a GPU"]
fn an_invisible_actor_throws_no_shadow() {
    let mut s = Stage::new();
    let camera = over(Vec3::X * 100.0, 300.0);
    for (opacity, want) in [(0.0, LIT), (0.2, LIT), (0.9, SHADED)] {
        let material = s.r.add_material(&faded(opacity));
        let mesh = s.wall;
        let got = centre(&s.see(&camera, (mesh, material), Vec3::ZERO));
        assert!(got.abs_diff(want) <= 2, "{opacity}: {got}, not {want}");
    }
}

/// The ground in the maps too: it does not shade itself.
#[test]
#[ignore = "needs a GPU"]
fn a_lit_surface_does_not_shade_itself() {
    let mut s = Stage::new();
    let ground = (s.ground, s.white);
    for height in [300.0, 5000.0] {
        let px = s.see(&over(Vec3::X * 100.0, height), ground, Vec3::ZERO);
        assert!(px.iter().all(|v| v.abs_diff(LIT) <= 1), "{height}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn what_stands_past_the_maps_depth_still_casts() {
    let mut s = Stage::new();
    let solid = (s.wall, s.white);
    let c = over(Vec3::X * 100.0, 300.0);
    assert!(centre(&s.see(&c, solid, to_sun() * 60_000.0)).abs_diff(SHADED) <= 2);
}

/// An actor's shape is shaded where its bones take it.
#[test]
#[ignore = "needs a GPU"]
fn an_actors_shape_casts_where_its_bones_are() {
    let mut s = Stage::new();
    let bone = SkinVertex {
        bones: [0; 4],
        weights: [1.0, 0.0, 0.0, 0.0],
        morph: [0.0; 3],
        morph_dirs: [0; 3],
    };
    let mesh = s.r.upload_skinned_mesh(&wall(255), &[bone; 4]);
    let camera = over(Vec3::X * 100.0, 300.0);
    for (moved, want) in [(0.0, SHADED), (5000.0, LIT)] {
        s.r.set_palette(&[Mat4::from_translation(Vec3::Y * moved)]);
        let actor = SkinnedItem {
            mesh,
            material: s.white,
            transform: Mat4::IDENTITY,
            palette: 0,
            morph: 0.0,
            tint: ActorTint::default(),
            ranges: std::iter::once(0..6).collect(),
            blended: false,
            center: Vec3::ZERO,
        };
        let mut plan = s.floor((s.ground, s.white));
        let sun = SunShadows {
            settings: ShadowSettings::default(),
            to_sun: to_sun(),
        };
        plan.shadows.settings = sun.settings;
        for cascade in sun.cascades(&camera, 1.0) {
            plan.add_shadow_map(cascade, &[], [&actor]);
        }
        let got = centre(&s.shoot(&camera, &plan));
        assert!(got.abs_diff(want) <= 2, "{moved}: {got}, not {want}");
    }
}

/// The landscape, grass and distant LOD have shaders of their own.
#[test]
#[ignore = "needs a GPU"]
fn every_kind_of_ground_is_shaded() {
    let big = Aabb {
        min: Vec3::splat(-20_000.0),
        max: Vec3::splat(20_000.0),
    };
    let landscape = |r: &mut Renderer| {
        let at = |i: usize| (i as f32 - 8.0) * 100.0;
        let vertices = (0..17 * 17)
            .map(|i| TerrainVertex {
                position: [at(i % 17), at(i / 17), 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.0; 2],
                color: [1.0; 4],
                weights: [[1.0, 0.0, 0.0, 0.0], [0.0; 4]],
            })
            .collect();
        r.upload_terrain(&TerrainQuad {
            vertices,
            textures: Vec::new(),
            bounds: big,
            hidden: false,
        });
    };
    let grass = |r: &mut Renderer| {
        let p = |x: f32, y: f32| [x, y, 0.0];
        let mesh = sky_nif::Mesh {
            positions: vec![p(-2e3, -2e3), p(2e3, -2e3), p(2e3, 2e3), p(-2e3, 2e3)],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        };
        let model = Model::from_meshes([(mesh, Material::default())]).expect("model");
        r.add_grass_model("g.nif", &model);
        let up = [0.0, 0.0, 1.0];
        let one = GrassInstance::new([0.0; 3], 0.0, [1.0; 2], 0.0, up, 0.0, [1.0; 3]);
        let batch = GrassBatch {
            model: "g.nif".into(),
            instances: vec![one],
        };
        r.upload_grass(&batch, big);
    };
    let distant = |r: &mut Renderer| {
        let p = |x: f32, y: f32| Vec3::new(x, y, 0.0) * 2000.0;
        let corners = [p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)];
        let id = r.upload_lod(&LodShape {
            mesh: quad(corners, Vec3::Z, 255),
            cells: Vec::new(),
            diffuse: None,
            normal: None,
            model_space_normals: false,
            alpha_test: None,
            two_sided: false,
            clip_loaded: false,
            bounds: big,
        });
        r.set_lod_ranges(id, std::iter::once(0..6).collect());
    };
    type Lay<'a> = &'a dyn Fn(&mut Renderer);
    let kinds = [
        ("landscape", &landscape as Lay<'_>),
        ("grass", &grass),
        ("distant", &distant),
    ];
    for (name, lay) in kinds {
        let mut s = Stage::new();
        lay(&mut s.r);
        let solid = (s.wall, s.white);
        for (x, want) in [(100.0, SHADED), (300.0, LIT)] {
            let camera = over(Vec3::X * x, 300.0);
            let mut plan = FramePlan::default();
            maps(&mut plan, &camera, 2048, |_| Some((solid, Vec3::ZERO)));
            let got = centre(&s.shoot(&camera, &plan));
            assert!(got.abs_diff(want) <= 4, "{name} at {x}: {got}, not {want}");
        }
    }
}

/// A distant tree is a card turned to the eye: seen from the side, 50 units
/// up it, in the wall's shadow and past its end.
#[test]
#[ignore = "needs a GPU"]
fn a_distant_tree_is_shaded() {
    // Its normal leans from up toward the eye (0.7 to 1), its light from there.
    let lit = 255.0 * (0.2 + to_sun().z / 0.7f32.hypot(1.0));
    for (x, want) in [(100.0, SHADED), (300.0, lit.round() as u8)] {
        let mut s = Stage::new();
        s.r.write_rgba_texture("atlas", 1, 1, &[255; 4])
            .expect("atlas");
        let foot = Vec3::X * x;
        let trees = s.r.upload_tree_lod(&TreeBillboards {
            atlas: "atlas".into(),
            instances: vec![TreeInstance {
                position: foot.to_array(),
                size: [200.0; 2],
                uv: [0, 0, u16::MAX, u16::MAX],
            }],
            bounds: Aabb {
                min: foot - 200.0,
                max: foot + 200.0,
            },
        });
        s.r.show_tree_lod(trees, true);
        let camera = FlyCamera {
            position: foot + Vec3::new(0.0, -300.0, 50.0),
            yaw: 90f32.to_radians(),
            ..FlyCamera::default()
        };
        let solid = (s.wall, s.white);
        let mut plan = FramePlan::default();
        maps(&mut plan, &camera, 2048, |_| Some((solid, Vec3::ZERO)));
        let got = centre(&s.shoot(&camera, &plan));
        assert!(got.abs_diff(want) <= 4, "at {x}: {got}, not {want}");
    }
}

/// The far map alone is under a blanket: its shade comes in by degrees
/// along the near map's edge.
#[test]
#[ignore = "needs a GPU"]
fn the_maps_blend_into_each_other() {
    let mut s = Stage::new();
    let camera = over(Vec3::ZERO, 2600.0);
    let blanket = (s.ground, s.white);
    let mut plan = s.floor(blanket);
    maps(&mut plan, &camera, 2048, |i| {
        (i == 1).then_some((blanket, Vec3::Z * 500.0))
    });
    let px = s.shoot(&camera, &plan);
    let size = SIZE as usize;
    let row = &px[size / 2 * size..][..size];
    assert!(row.iter().any(|&v| v >= LIT - 2) && row.contains(&SHADED));
    let between = |v: &&u8| (SHADED + 15..LIT - 15).contains(*v);
    let steps = row.iter().filter(between).count();
    assert!(steps >= 6, "{steps}: {row:?}");
}

/// The hands are drawn with a frame of their own: it has the new maps when
/// their size changes.
#[test]
#[ignore = "needs a GPU"]
fn the_view_model_is_shaded_by_maps_made_anew() {
    let mut s = Stage::new();
    let camera = over(Vec3::X * 100.0, 300.0);
    let (solid, ground) = ((s.wall, s.white), (s.ground, s.white));
    for (resolution, cast, want) in [(2048, false, LIT), (1024, true, SHADED)] {
        let mut plan = s.floor(ground);
        plan.view_model.opaque = std::mem::take(&mut plan.opaque);
        maps(&mut plan, &camera, resolution, |_| {
            cast.then_some((solid, Vec3::ZERO))
        });
        let got = centre(&s.shoot(&camera, &plan));
        assert!(got.abs_diff(want) <= 2, "{resolution}: {got}, not {want}");
    }
}

/// A back face of a two-sided shape is lit by the way it is seen: it does
/// not shade itself either.
#[test]
#[ignore = "needs a GPU"]
fn a_back_face_does_not_shade_itself() {
    let mut s = Stage::new();
    let p = |x: f32, y: f32| Vec3::new(x, y, 0.0) * 20_000.0;
    let corners = [p(-1.0, 1.0), p(1.0, 1.0), p(1.0, -1.0), p(-1.0, -1.0)];
    let below = s.r.upload_mesh(&quad(corners, Vec3::NEG_Z, 255));
    let camera = over(Vec3::X * 100.0, 5000.0);
    let floor = (below, s.white);
    let mut plan = s.floor(floor);
    maps(&mut plan, &camera, 2048, |_| Some((floor, Vec3::ZERO)));
    let px = s.shoot(&camera, &plan);
    assert!(px.iter().all(|v| v.abs_diff(LIT) <= 2), "{:?}", centre(&px));
}

/// The holes are where the texture has them once it is moved, and a
/// texture's small sizes are raised only where the picture raises them.
#[test]
#[ignore = "needs a GPU"]
fn holes_follow_the_texture_as_the_picture_has_it() {
    let mut s = Stage::new();
    let camera = over(Vec3::X * 100.0, 300.0);
    let test = Some(AlphaTest {
        func: AlphaCompare::Greater,
        threshold: 0.5,
    });
    let of = |texture: &str, uv_offset, blend| Material {
        textures: TextureSlots {
            diffuse: Some(texture.into()),
            ..TextureSlots::default()
        },
        uv_offset,
        alpha: AlphaState {
            test,
            blend,
            ..AlphaState::default()
        },
        ..Material::default()
    };
    // Solid on the left half, a hole on the right.
    let half: Vec<u8> = (0..8 * 8)
        .flat_map(|i| [255, 255, 255, if i % 8 < 4 { 255 } else { 0 }])
        .collect();
    s.r.write_rgba_texture("half", 8, 8, &half).expect("half");
    let mesh = s.wall;
    for (offset, want) in [(0.25, SHADED), (0.75, LIT)] {
        let material = s.r.add_material(&of("half", [offset, 0.5], None));
        let got = centre(&s.see(&camera, (mesh, material), Vec3::ZERO));
        assert!(got.abs_diff(want) <= 2, "{offset}: {got}, not {want}");
    }
    // Just under the threshold at every size.
    s.r.upload_texture("thin", &thin()).expect("thin");
    let mut wide = wall(255);
    let ends = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
    for (v, uv) in wide.vertices.iter_mut().zip(ends) {
        v.uv = uv;
    }
    let mesh = s.r.upload_mesh(&wide);
    let hair = Some(AlphaBlend {
        src: BlendFactor::SrcAlpha,
        dst: BlendFactor::OneMinusSrcAlpha,
    });
    for (blend, want) in [(None, SHADED), (hair, LIT)] {
        let material = s.r.add_material(&of("thin", [0.0; 2], blend));
        let got = centre(&s.see(&camera, (mesh, material), Vec3::ZERO));
        assert!(got.abs_diff(want) <= 2, "{blend:?}: {got}, not {want}");
    }
}

/// 256 texels a side with all its smaller sizes, alpha 0.45 throughout.
fn thin() -> TextureUpload {
    let extent = |side| wgpu::Extent3d {
        width: side,
        height: side,
        depth_or_array_layers: 1,
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let levels = (0..9u32)
        .map(|mip| {
            let side = 256u32 >> mip;
            let row = (side * 4).next_multiple_of(256);
            sky_render::texture::UploadLevel {
                mip,
                layer: 0,
                size: extent(side),
                bytes_per_row: row,
                rows_per_image: side,
                data: [255, 255, 255, 115].repeat((row / 4 * side) as usize),
            }
        })
        .collect();
    TextureUpload {
        format,
        view_formats: vec![format.remove_srgb_suffix()],
        size: extent(256),
        dimension: wgpu::TextureDimension::D2,
        view_dimension: wgpu::TextureViewDimension::D2,
        mip_level_count: 9,
        levels,
    }
}
