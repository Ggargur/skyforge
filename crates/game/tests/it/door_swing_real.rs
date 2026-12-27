//! A Whiterun house door on the game data: its model's `Open` and
//! `Close` sequences move its leaf when the runtime opens and shuts it,
//! and the collision follows. Needs a GPU and the game data; never runs
//! in CI:
//!
//! ```text
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it door_swing_real:: -- --ignored --nocapture --test-threads 1
//! ```
//!
//! `DOOR_SHOTS=<dir>` also writes screenshots of the door shut, half way
//! and open there.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::adapt::model_matrix;
use sky_game::boot::GameLog;
use sky_game::physics::{PhysicsSink, collision_layers, vfs_source};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::setup::load_cell_with;
use sky_game::sky::SkyClock;
use sky_game::water::WaterOptions;
use sky_papyrus::MemorySource;
use sky_physics::CollisionWorld;
use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace};
use sky_runtime::Runtime;

const SIZE: (u32, u32) = (960, 540);
const BUDGET: usize = 64 << 20;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

fn is_plain_door(r: &sky_game::adapt::CellRef) -> bool {
    r.door && r.teleport.is_none() && !r.initially_disabled && r.enable_parent.is_none()
}

fn input(t: f64) -> FrameInput {
    FrameInput {
        dt: Duration::from_millis(16),
        clock: SkyClock::new(12.0, t as f32),
        player: Vec3::new(0.0, 0.0, 0.0),
        yaw: 0.0,
    }
}

fn save_png(path: &Path, px: &[u8]) {
    let file = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), SIZE.0, SIZE.1);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(px).expect("png data");
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn a_breezehome_door_swings_open_and_shut() {
    let Some(data) = data_dir() else { return };
    // Whiterun's houses: the first interior with a door that is there as
    // the game starts (not one a quest swaps in) and is no load door.
    let (setup, which) = [
        "WhiterunBreezehome",
        "WhiterunJorrvaskr",
        "WhiterunBanneredMare",
        "WhiterunDragonsreach",
    ]
    .iter()
    .find_map(|edid| {
        let setup = load_cell_with(&data, None, None, edid, WaterOptions::default()).ok()?;
        setup
            .refs
            .iter()
            .any(is_plain_door)
            .then_some((setup, *edid))
    })
    .expect("a Whiterun interior with a plain door");
    let r = setup
        .refs
        .iter()
        .find(|r| is_plain_door(r))
        .expect("a door");
    let door = r.id;
    let draw = r.draw.clone().expect("a model");
    println!(
        "{which}: {door:08x} {} at {:?}, disabled {}, parent {:?}, scale {}",
        draw.model,
        draw.transform.position,
        r.initially_disabled,
        r.enable_parent,
        draw.transform.scale,
        door = door.0
    );

    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut scene = Scene::new(Arc::clone(&setup.vfs), 4);
    let mut rt = Runtime::new(
        Arc::clone(&setup.world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(rt);
    let mut collision = CollisionWorld::with_layers(
        vfs_source(Arc::clone(&setup.vfs)),
        4,
        collision_layers(&setup.world).unwrap_or_default(),
    );
    // A frame of the host, its collision following and stepped.
    macro_rules! frame {
        ($t:expr) => {{
            host.frame(
                &mut PhysicsSink {
                    scene: &mut scene,
                    world: Some(&mut collision),
                },
                &input($t),
            );
            collision.step();
        }};
    }
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        frame!(0.0);
        scene.update(&mut renderer, BUDGET);
        let s = scene.stats();
        if s.models_pending == 0 && s.drawn_pending == 0 && s.models_resident > 0 {
            break;
        }
        assert!(Instant::now() < deadline, "the cell did not load");
    }
    for _ in 0..30 {
        frame!(0.0);
    }
    assert!(collision.settle(Duration::from_secs(60)));
    // The world's queries know what was built from the next step on.
    collision.step();
    // Where the host placed it: the runtime's placement of the reference.
    let placed = host
        .runtime_mut()
        .expect("runtime")
        .placement(door)
        .expect("placement");
    let xf = model_matrix(&sky_world::Transform {
        position: placed.position,
        rotation: placed.angle,
        scale: draw.transform.scale,
    });

    // Looking at the door square on from each side (its thin axis), from
    // a little above its middle.
    let bounds = scene.model_aabb(&draw.model).expect("the model's bounds");
    let (lo, hi) = (bounds.min, bounds.max);
    let size = hi - lo;
    let thin = if size.x < size.y { Vec3::X } else { Vec3::Y };
    let middle = (lo + hi) * 0.5;
    let cameras: Vec<FlyCamera> = [1.0f32, -1.0]
        .iter()
        .map(|side| {
            let from = xf.transform_point3(middle + thin * (260.0 * side) + Vec3::Z * 20.0);
            let to = xf.transform_point3(middle);
            let dir = (to - from).normalize();
            FlyCamera {
                position: from,
                yaw: dir.y.atan2(dir.x),
                pitch: dir.z.asin(),
                ..FlyCamera::default()
            }
        })
        .collect();
    let shots = std::env::var_os("DOOR_SHOTS").map(PathBuf::from);
    // The frames from both sides.
    let shot = |scene: &mut Scene, renderer: &mut Renderer, name: &str| -> Vec<Vec<u8>> {
        scene.update(renderer, BUDGET);
        cameras
            .iter()
            .enumerate()
            .map(|(i, camera)| {
                let plan = scene.frame_plan(camera.position);
                renderer.render(
                    &target.view,
                    SIZE,
                    camera,
                    &setup.lighting,
                    &plan,
                    wgpu::Color::BLACK,
                );
                let px = target
                    .read_rgba8(&gpu.device, &gpu.queue)
                    .expect("readback");
                if let Some(dir) = &shots {
                    std::fs::create_dir_all(dir).expect("dir");
                    save_png(&dir.join(format!("door-{name}-{i}.png")), &px);
                }
                px
            })
            .collect()
    };
    // What is drawn within a leaf's reach of the door (effects elsewhere
    // flicker with the clock).
    let hinge = Vec3::from(draw.transform.position);
    let draws = |scene: &Scene| -> Vec<[f32; 16]> {
        scene
            .draw_items()
            .iter()
            .filter(|d| d.transform.w_axis.truncate().distance(hinge) < 130.0)
            .map(|d| d.transform.to_cols_array())
            .collect()
    };

    // The model has the sequences, and says how long the swing lasts.
    scene.set_door(&draw.model, &xf, false, false);
    println!(
        "doors told: {}, items {}, placed {:?}, stats {:?}",
        scene.door_count(),
        scene.draw_items().len(),
        placed,
        scene.stats()
    );
    let lasts = scene.set_door(&draw.model, &xf, false, true);
    println!("the Close sequence lasts {lasts:?}");
    assert!(lasts.is_some_and(|d| d > 0.2 && d < 3.0), "{lasts:?}");
    scene.set_animation_time(100.0);
    let shut = draws(&scene);
    let shut_px = shot(&mut scene, &mut renderer, "1-shut");

    // Where the door's own shapes are on a line, and whether they are
    // solid there: `ray_hit` meets a collider that is off too, the
    // world's ray does not.
    let stands = |w: &CollisionWorld, from: Vec3, to: Vec3, solid: bool| {
        let dir = (to - from).normalize();
        let len = from.distance(to);
        let Some(Some(own)) = w.ray_hit(door.0, from, dir, len) else {
            return false;
        };
        let met = w.world_ray(from, dir, len);
        !solid || met.is_some_and(|d| (d - own).abs() < 1.0)
    };

    // Whether the door's own collision crosses a line along the doorway,
    // a step to one side of it or the other: an open leaf stands there.
    let wide = Vec3::X + Vec3::Y - thin;
    let beside = |w: &CollisionWorld, solid: bool| {
        [-40.0f32, 40.0].iter().any(|&off| {
            let at = middle + thin * off - wide * (size.dot(wide) * 0.5);
            let from = xf.transform_point3(at);
            let to = xf.transform_point3(at + wide * size.dot(wide));
            stands(w, from, to, solid)
        })
    };
    let across = |w: &CollisionWorld, solid: bool| {
        let from = xf.transform_point3(middle + thin * 100.0 + wide * 20.0);
        let to = xf.transform_point3(middle - thin * 100.0 + wide * 20.0);
        stands(w, from, to, solid)
    };
    assert!(
        across(&collision, true) && !beside(&collision, false),
        "shut"
    );

    // Open it as the runtime does for an activation.
    host.runtime_mut().expect("runtime").activate(door, None);
    scene.set_animation_time(200.0);
    frame!(200.0);
    assert_eq!(scene.door_count(), 1);
    scene.set_animation_time(200.4);
    let half = draws(&scene);
    assert_ne!(half, shut, "the leaf is on its way");
    let half_px = shot(&mut scene, &mut renderer, "2-half");
    scene.set_animation_time(203.0);
    frame!(203.0);
    // The doorway is clear, and the leaf is solid where it is drawn.
    assert!(
        !across(&collision, false) && beside(&collision, true),
        "open"
    );
    let open = draws(&scene);
    assert_ne!(open, shut);
    assert_ne!(open, half);
    scene.set_animation_time(260.0);
    assert_eq!(draws(&scene), open, "it stays where the sequence ends");
    let open_px = shot(&mut scene, &mut renderer, "3-open");
    // Seen from one side or the other, the frame shows the leaf moving.
    let differs = |a: &[Vec<u8>], b: &[Vec<u8>]| a.iter().zip(b).any(|(x, y)| x != y);
    assert!(differs(&shut_px, &open_px), "the frame shows it open");
    assert!(differs(&half_px, &open_px), "and half way");

    // And shut it.
    host.runtime_mut().expect("runtime").activate(door, None);
    scene.set_animation_time(300.0);
    frame!(300.0);
    scene.set_animation_time(300.5);
    assert_ne!(draws(&scene), open, "on its way back");
    scene.set_animation_time(303.0);
    // Long enough for the host's own count of the swing.
    for _ in 0..200 {
        frame!(303.0);
    }
    assert!(
        across(&collision, true) && !beside(&collision, false),
        "shut again"
    );
    assert_eq!(draws(&scene), shut, "shut: the model is as it stood");
    let _ = shot(&mut scene, &mut renderer, "4-shut-again");

    // A save with the door open loads with the leaf standing there.
    let mut loaded = Runtime::new(
        Arc::clone(&setup.world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    loaded.start_new_game().expect("startup");
    loaded.reference_loaded(door);
    loaded.activate(door, None);
    loaded.take_open_changes();
    host.load_runtime(loaded, None, false).expect("loaded");
    scene.set_animation_time(400.0);
    for _ in 0..60 {
        frame!(400.0);
    }
    assert!(
        !across(&collision, false) && beside(&collision, true),
        "open as saved"
    );
}
