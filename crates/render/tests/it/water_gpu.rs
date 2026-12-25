//! Headless GPU checks of the water pass's place in the frame: blended
//! surfaces in front of the water stay in front of it (#115), and ones
//! under it stay under it. Needs a GPU (or a software adapter such as
//! lavapipe); no game data:
//! `cargo test -p sky-render --test it water_gpu:: -- --ignored --nocapture`

use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use sky_render::batch::{Batch, FramePlan, InstanceRaw, SkinnedBatch, SkinnedInstanceRaw};
use sky_render::material::{AlphaBlend, AlphaState, BlendFactor, Material};
use sky_render::skin::SkinVertex;
use sky_render::{
    ColorGrade, FlyCamera, Gpu, GradeChange, Indices, Lighting, Offscreen, PackedMesh,
    PrecipitationFrame, RelatedWaters, Renderer, ScreenBloodFrame, ScreenSplat, ShadingSpace, SkyFrame, UnderFog, Vertex,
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

/// A water of body colour `color` (shallow and deep alike) that fogs
/// fully by 100 units from above and by 500 under it.
fn water(name: &str, color: Vec3) -> WaterStyle {
    WaterStyle {
        name: name.into(),
        shallow: color,
        deep: color,
        fog_near: 0.0,
        fog_far: 100.0,
        fog_amount: 1.0,
        fresnel_amount: 0.0,
        reflectivity: 0.0,
        under_fog: UnderFog {
            amount: 1.0,
            near: 0.0,
            far: 500.0,
        },
        ..WaterStyle::default()
    }
}

/// A grey floor at z -400 under a plane of `style` at z 0, seen from
/// `eye` straight down; `sky` (a sky frame without a sun is night) and
/// white lighting. Every pixel.
fn view(style: WaterStyle, eye: f32, sky: Option<SkyFrame>) -> Vec<[u8; 4]> {
    view_with(style, eye, sky, |_| {})
}

/// [`view`] of a renderer `set` has had.
fn view_with(
    style: WaterStyle,
    eye: f32,
    sky: Option<SkyFrame>,
    set: impl Fn(&mut Renderer),
) -> Vec<[u8; 4]> {
    view_in(style, eye, None, |r| {
        r.set_sky(sky.clone());
        set(r);
    })
}

/// [`view`] in a place with the image space `place`.
fn view_in(
    style: WaterStyle,
    eye: f32,
    place: Option<ColorGrade>,
    set: impl Fn(&mut Renderer),
) -> Vec<[u8; 4]> {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut r = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let ground = r.upload_mesh(&floor(-400.0, 4000.0, [128, 128, 128, 255]));
    let ground_mat = r.add_material(&plain(true));
    let plan = FramePlan {
        instances: vec![InstanceRaw::new(Mat4::IDENTITY)],
        opaque: vec![Batch {
            mesh: ground,
            material: ground_mat,
            instances: 0..1,
            water: None,
        }],
        ..FramePlan::default()
    };
    r.add_water_plane(&WaterPlane {
        min: Vec2::splat(-4000.0),
        max: Vec2::splat(4000.0),
        height: 0.0,
        style: Arc::new(style),
    });
    set(&mut r);
    let camera = FlyCamera {
        position: Vec3::new(0.0, 0.0, eye),
        pitch: -89f32.to_radians(),
        ..FlyCamera::default()
    };
    let lighting = Lighting {
        ambient: Vec3::splat(1.0),
        sun_color: Vec3::ZERO,
        image_space: place,
        ..Lighting::default()
    };
    let target = Offscreen::new(&gpu.device, SIZE, SIZE, r.color_format());
    r.render(&target.view, (SIZE, SIZE), &camera, &lighting, &plan, CLEAR);
    let px = target
        .read_rgba8(&gpu.device, &gpu.queue)
        .expect("readback");
    px.as_chunks::<4>().0.to_vec()
}

fn middle(px: &[[u8; 4]]) -> [u8; 4] {
    px[(SIZE / 2 * SIZE + SIZE / 2) as usize]
}

const BLUE: Vec3 = Vec3::new(0.0, 0.2, 1.0);
const GREEN: Vec3 = Vec3::new(0.1, 1.0, 0.2);

/// #204: with the eye under the water, the floor 300 units away is fogged
/// toward the water's colour (a floor 400 under a plane the eye is over
/// is not, at the same distance below the camera).
#[test]
#[ignore = "needs a GPU"]
fn under_water_the_view_is_fogged_toward_the_water_colour() {
    let under = middle(&view(water("Blue", BLUE), -100.0, None));
    eprintln!("under water {under:?}");
    // The grey floor (0.5) 300 units on of a 500-unit fog: 60% blue.
    assert!(
        i32::from(under[2]) > i32::from(under[0]) + 60,
        "not fogged blue: {under:?}"
    );
}

/// The frame clears to the water's fog colour under water (the sky of a
/// level view beyond the floor).
#[test]
#[ignore = "needs a GPU"]
fn under_water_the_frame_clears_to_the_fog_colour() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut r = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    r.add_water_plane(&WaterPlane {
        min: Vec2::splat(-4000.0),
        max: Vec2::splat(4000.0),
        height: 0.0,
        style: Arc::new(water("Blue", BLUE)),
    });
    let camera = FlyCamera {
        position: Vec3::new(0.0, 0.0, -100.0),
        pitch: -89f32.to_radians(),
        ..FlyCamera::default()
    };
    let lighting = Lighting {
        ambient: Vec3::splat(1.0),
        sun_color: Vec3::ZERO,
        ..Lighting::default()
    };
    let target = Offscreen::new(&gpu.device, SIZE, SIZE, r.color_format());
    // Looking down at nothing: the clear colour shows (red here).
    r.render(
        &target.view,
        (SIZE, SIZE),
        &camera,
        &lighting,
        &FramePlan::default(),
        wgpu::Color::RED,
    );
    let px = target
        .read_rgba8(&gpu.device, &gpu.queue)
        .expect("readback");
    let p = middle(px.as_chunks::<4>().0);
    eprintln!("cleared under water: {p:?}");
    assert!(p[2] > 200 && p[0] < 30, "not the fog colour: {p:?}");
}

/// The water's image space grades the frame: saturation 0 makes every
/// pixel grey; without it the blue fog stays blue.
#[test]
#[ignore = "needs a GPU"]
fn the_under_water_image_space_grades_the_frame() {
    let plain = view(water("Blue", BLUE), -100.0, None);
    assert!(
        plain.iter().any(|p| p[2] > p[0].saturating_add(40)),
        "the ungraded frame is not coloured"
    );
    let mut grey = water("Blue", BLUE);
    grey.image_space = Some(ColorGrade {
        saturation: 0.0,
        ..ColorGrade::default()
    });
    let graded = view(grey, -100.0, None);
    assert!(
        graded
            .iter()
            .all(|p| p[0].abs_diff(p[1]) <= 2 && p[1].abs_diff(p[2]) <= 2),
        "the graded frame still has colour, e.g. {:?}",
        middle(&graded)
    );
}

/// Above the water the grade and the under-water fog stay off.
#[test]
#[ignore = "needs a GPU"]
fn above_the_water_nothing_changes() {
    let mut grey = water("Blue", BLUE);
    grey.image_space = Some(ColorGrade {
        saturation: 0.0,
        ..ColorGrade::default()
    });
    let above = view(grey, 600.0, None);
    // The water's body colour shows from above: blue, not grey.
    let c = middle(&above);
    assert!(c[2] > c[0].saturating_add(40), "graded from above: {c:?}");
}

/// The place's image space grades the world above the water; the water's
/// own goes first under it; a menu's scene and the switch leave it out.
#[test]
#[ignore = "needs a GPU"]
fn the_places_image_space_grades_the_world() {
    // Black, to tell from any scene.
    let black = ColorGrade {
        brightness: 0.0,
        ..ColorGrade::default()
    };
    let shot = |height, water_grade, hidden, off| {
        let mut style = water("Blue", BLUE);
        style.image_space = water_grade;
        middle(&view_in(style, height, Some(black), |r| {
            r.set_world_hidden(hidden);
            r.set_place_grade_off(off);
        }))[..3]
            == [0, 0, 0]
    };
    assert!(shot(600.0, None, false, false));
    assert!(!shot(600.0, None, false, true), "switched off");
    assert!(!shot(600.0, None, true, false), "a menu's scene");
    assert!(shot(-100.0, None, false, false), "water without one");
    let own = Some(ColorGrade {
        saturation: 0.0,
        ..ColorGrade::default()
    });
    assert!(!shot(-100.0, own, false, false), "water's own first");
}

/// Contrast scales around 0.5 in the pass itself, whatever the frame holds:
/// a flat dark frame goes black under contrast 2.
#[test]
#[ignore = "needs a GPU"]
fn the_pass_scales_contrast_around_mid_grey() {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut r = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let target = Offscreen::new(&gpu.device, SIZE, SIZE, r.color_format());
    let mut frame = |contrast| {
        let lighting = Lighting {
            image_space: Some(ColorGrade {
                contrast,
                ..ColorGrade::default()
            }),
            ..Lighting::default()
        };
        let dark = wgpu::Color {
            r: 0.1,
            g: 0.1,
            b: 0.1,
            a: 1.0,
        };
        let (camera, plan) = (FlyCamera::default(), FramePlan::default());
        r.render(&target.view, (SIZE, SIZE), &camera, &lighting, &plan, dark);
        let px = target
            .read_rgba8(&gpu.device, &gpu.queue)
            .expect("readback");
        middle(px.as_chunks::<4>().0)
    };
    assert!(frame(1.0)[0] > 0, "the frame is dark, not black");
    assert_eq!(frame(2.0)[..3], [0, 0, 0]);
}

/// Running image space modifiers grade, tint and cover the world's frame,
/// above the water too; a hidden world is drawn without them.
#[test]
#[ignore = "needs a GPU"]
fn a_modifier_greys_tints_and_covers_the_frame() {
    let none = GradeChange {
        saturation: [1.0, 0.0],
        brightness: [1.0, 0.0],
        contrast: [1.0, 0.0],
        tint: [0.0; 4],
        fade: [0.0; 4],
    };
    let with = |change: GradeChange, hidden: bool| {
        middle(&view_with(water("Blue", BLUE), 600.0, None, |r| {
            r.set_grade_change(Some(change));
            r.set_world_hidden(hidden);
        }))
    };
    let grey = GradeChange {
        saturation: [0.0, 0.0],
        ..none
    };
    let c = with(grey, false);
    assert!(
        c[0].abs_diff(c[1]) <= 2 && c[1].abs_diff(c[2]) <= 2,
        "{c:?}"
    );
    let red = GradeChange {
        tint: [1.0, 0.0, 0.0, 1.0],
        ..none
    };
    // Shades of red, as bright as the pixels are.
    let c = with(red, false);
    assert!(c[0] > 30 && c[1] == 0 && c[2] == 0, "{c:?}");
    let black = GradeChange {
        fade: [0.0, 0.0, 0.0, 1.0],
        ..red
    };
    assert_eq!(with(black, false)[..3], [0, 0, 0]);
    assert_ne!(with(black, true)[..3], [0, 0, 0], "a menu's scene");
}

/// `GNAM`: when submerged the underwater water's fog colour is used; the
/// nighttime one is drawn at night.
#[test]
#[ignore = "needs a GPU"]
fn related_waters_swap_by_depth_and_hour() {
    let mut base = water("Blue", BLUE);
    let green = Arc::new(water("Green", GREEN));
    base.related = RelatedWaters {
        underwater: Some(green.clone()),
        nighttime: Some(green),
        ..RelatedWaters::default()
    };
    // Submerged: the underwater water's fog, which is green.
    let under = middle(&view(base.clone(), -100.0, None));
    assert!(under[1] > under[2], "not the underwater water: {under:?}");
    // From above by day: the water itself.
    let day = middle(&view(base.clone(), 600.0, None));
    assert!(day[2] > day[1], "not the day water: {day:?}");
    // From above at night (a sky without a sun): the nighttime water.
    let night = middle(&view(base, 600.0, Some(SkyFrame::default())));
    assert!(night[1] > night[2], "not the night water: {night:?}");
}

/// The centre pixel for an eye `depth` under a water plane at z 0 looking
/// up at `pitch` degrees, over the draws `draws` adds to the plan.
fn from_under(
    depth: f32,
    pitch: f32,
    draws: impl FnOnce(&mut Renderer, &mut FramePlan),
) -> [u8; 4] {
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    let mut r = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::default());
    let mut plan = FramePlan {
        instances: vec![InstanceRaw::new(Mat4::IDENTITY)],
        ..FramePlan::default()
    };
    draws(&mut r, &mut plan);
    r.add_water_plane(&WaterPlane {
        min: Vec2::splat(-4000.0),
        max: Vec2::splat(4000.0),
        height: 0.0,
        style: Arc::new(water("Blue", BLUE)),
    });
    let camera = FlyCamera {
        position: Vec3::new(0.0, 0.0, -depth),
        pitch: pitch.to_radians(),
        ..FlyCamera::default()
    };
    let lighting = Lighting {
        ambient: Vec3::splat(1.0),
        sun_color: Vec3::ZERO,
        ..Lighting::default()
    };
    let target = Offscreen::new(&gpu.device, SIZE, SIZE, r.color_format());
    r.render(&target.view, (SIZE, SIZE), &camera, &lighting, &plan, CLEAR);
    let px = target
        .read_rgba8(&gpu.device, &gpu.queue)
        .expect("readback");
    middle(px.as_chunks::<4>().0)
}

/// A square of `color` and `material` at height `z`.
fn square(r: &mut Renderer, z: f32, color: [u8; 4], material: &Material) -> Batch {
    Batch {
        mesh: r.upload_mesh(&floor(z, 4000.0, color)),
        material: r.add_material(material),
        instances: 0..1,
        water: None,
    }
}

const RED: [u8; 4] = [255, 0, 0, 255];

/// [`from_under`] 100 units down with a red blended square of `material` at
/// height `glass`.
fn looking_up(pitch: f32, glass: Option<(f32, Material)>) -> [u8; 4] {
    from_under(100.0, pitch, |r, plan| {
        if let Some((z, material)) = glass {
            plan.blended.push(square(r, z, RED, &material));
        }
    })
}

fn blend(src: BlendFactor, dst: BlendFactor) -> Material {
    Material {
        alpha: AlphaState {
            blend: Some(AlphaBlend { src, dst }),
            ..AlphaState::default()
        },
        ..blended()
    }
}

/// #281: blended surfaces and effects above the water are seen from below
/// through the surface only: past the critical angle it mirrors the depths
/// and they are not there, straight up they are.
#[test]
#[ignore = "needs a GPU"]
fn from_under_water_blended_surfaces_above_it_are_seen_through_the_surface_only() {
    use BlendFactor::*;
    let grazing = looking_up(15.0, None);
    let up = looking_up(89.0, None);
    for (src, dst) in [
        (SrcAlpha, OneMinusSrcAlpha),
        (SrcAlpha, One),
        (One, One),
        (DstColor, Zero),
    ] {
        let seen = looking_up(15.0, Some((200.0, blend(src, dst))));
        assert!(
            close(seen, grazing),
            "{src:?}/{dst:?} above the water shows through its mirror: {seen:?} vs {grazing:?}"
        );
        let through = looking_up(89.0, Some((200.0, blend(src, dst))));
        // (A multiplying red over black water stays dark.)
        assert!(
            src == DstColor || !close(through, up),
            "{src:?}/{dst:?} is not seen through the surface: {through:?} vs {up:?}"
        );
    }
    // Under the surface nothing hides it.
    let under = looking_up(15.0, Some((-20.0, blended())));
    // (Fogged by its way through the water.)
    assert!(
        under[0] > grazing[0] + 60,
        "an effect under the water is gone: {under:?} vs {grazing:?}"
    );
}

/// #281: a multiplying blend above the water fades with the share the
/// surface lets through, in place of being cut off.
#[test]
#[ignore = "needs a GPU"]
fn from_under_water_a_multiplying_surface_above_it_fades() {
    use BlendFactor::*;
    // A white ceiling to multiply, at a pitch where the surface lets
    // through less than a half.
    let seen = |glass: bool| {
        from_under(100.0, 42.0, |r, plan| {
            let white = square(r, 400.0, [255; 4], &plain(true));
            plan.opaque.push(white);
            if glass {
                let glass = square(r, 200.0, RED, &blend(Zero, SrcColor));
                plan.blended.push(glass);
            }
        })
    };
    let (without, with) = (seen(false), seen(true));
    assert!(
        with[1] + 10 < without[1] && with[1] > without[1] / 4,
        "not faded: {with:?} over {without:?}"
    );
}

/// #281: a blended skinned shape (hair) above the water is in the copy the
/// water refracts, so it is mirrored once, as an opaque one is.
#[test]
#[ignore = "needs a GPU"]
fn from_under_water_a_blended_skinned_shape_is_mirrored_once() {
    let seen = |material: Material| {
        from_under(100.0, 43.0, |r, plan| {
            let vertex = SkinVertex {
                bones: [0; 4],
                weights: [1.0, 0.0, 0.0, 0.0],
                morph: [0.0; 3],
                morph_dirs: [0; 3],
            };
            let mesh = r.upload_skinned_mesh(&floor(200.0, 4000.0, RED), &[vertex; 4]);
            r.set_palette(&[Mat4::IDENTITY]);
            plan.skinned_instances.push(SkinnedInstanceRaw {
                model: Mat4::IDENTITY.to_cols_array_2d(),
                palette: 0,
                morph: 0.0,
                skin: 0,
                hair: 0,
            });
            plan.skinned.push(SkinnedBatch {
                mesh,
                material: r.add_material(&material),
                instance: 0,
                ranges: std::iter::once(0..6).collect(),
            });
        })
    };
    // An opaque shape that writes no depth either, as blended ones do not
    // (the water takes what is behind such a pixel for the sky).
    let flat = Material {
        z_write: false,
        ..plain(true)
    };
    let (blended, opaque) = (seen(blended()), seen(flat));
    let without = looking_up(43.0, None);
    assert!(!close(opaque, without), "nothing seen: {opaque:?}");
    assert!(close(blended, opaque), "{blended:?} vs {opaque:?}");
}

/// #281: nothing of the world covers the view model, the water's surface
/// included: its blended part above the surface shows as an opaque one does.
#[test]
#[ignore = "needs a GPU"]
fn from_under_water_the_view_model_is_not_mirrored() {
    let seen = |material: Material, opaque: bool| {
        from_under(10.0, 30.0, |r, plan| {
            let part = square(r, 10.0, RED, &material);
            if opaque {
                plan.view_model.opaque.push(part);
            } else {
                plan.view_model.blended.push(part);
            }
        })
    };
    let (blended, opaque) = (seen(blended(), false), seen(plain(true), true));
    assert!(opaque[0] > 200, "the part is not there: {opaque:?}");
    assert!(close(blended, opaque), "{blended:?} vs {opaque:?}");
}

/// The blood on the lens is the player's, not the map's.
#[test]
#[ignore = "needs a GPU"]
fn the_map_view_has_no_blood_on_the_lens() {
    let splat = ScreenBloodFrame {
        color: "red",
        alpha: "shape",
        splats: vec![ScreenSplat {
            center: [0.5, 0.5],
            size: 0.8,
            turn: 0.0,
            opacity: 1.0,
            cell: 0,
        }],
    };
    let frame = |map: bool, blood: bool| {
        view_with(water("Blue", BLUE), 600.0, None, |r| {
            r.write_rgba_texture("red", 1, 1, &[255; 4]).unwrap();
            r.write_rgba_texture("shape", 1, 1, &[255; 4]).unwrap();
            r.set_map_view(map);
            r.set_screen_blood(blood.then(|| splat.clone()));
        })
    };
    assert_ne!(frame(false, true), frame(false, false));
    assert_eq!(frame(true, true), frame(true, false));
}

/// Snow falls around the eye, wherever that is: the map's camera, over
/// water, must not have it.
#[test]
#[ignore = "needs a GPU"]
fn the_map_view_has_water_but_no_precipitation() {
    let flakes = PrecipitationFrame {
        texture: "flake".into(),
        snow: true,
        box_size: 500.0,
        particles: 2000,
        size: [20.0, 20.0],
        fall_speed: 100.0,
        spin: 0.0,
        subtextures: [1, 1],
        drift: 0.0,
        lean: 0.0,
        opacity: 1.0,
        time: 0.0,
    };
    let frame = |map: bool, snow: bool| {
        view_with(water("Blue", BLUE), 600.0, None, |r| {
            r.write_rgba_texture("flake", 1, 1, &[255; 4]).unwrap();
            r.set_map_view(map);
            r.set_precipitation(vec![flakes.clone(); usize::from(snow)]);
        })
    };
    assert_ne!(frame(false, true), frame(false, false));
    assert_eq!(frame(true, true), frame(true, false));
}
