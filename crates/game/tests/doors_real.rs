//! Load door timings on the game data: the time from pressing E to the
//! swap and to the first rendered destination frame, with the destination
//! prefetched (the camera stood by the door) and cold (nothing staged).
//! Needs a GPU and the game data; never runs in CI:
//!
//! ```text
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release \
//!     --test doors_real -- --ignored --nocapture --test-threads 1
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::doors::{self, Destination};
use sky_game::exterior::{ExteriorStream, open_worldspace};
use sky_game::scripts::{FrameInput, HostConfig, ScriptHost};
use sky_game::setup::load_cell_with;
use sky_game::sink::SceneSink;
use sky_game::sky::SkyClock;
use sky_game::stream::StreamConfig;
use sky_game::travel::{SpaceKey, Travel, TravelConfig, Trip};
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_render::{FlyCamera, Gpu, Lighting, Offscreen, Renderer, Scene, ShadingSpace, plan_frame};
use sky_runtime::Teleport;
use sky_world::{DoorLink, World};

const SIZE: (u32, u32) = (1280, 720);
const THREADS: usize = 4;
const BUDGET: usize = 64 << 20;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

/// Renders the scene once and waits for the GPU (a frame counts once it
/// is on screen).
struct Frames {
    gpu: Gpu,
    renderer: Renderer,
    target: Offscreen,
}

impl Frames {
    fn new() -> Frames {
        let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
        let renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
        let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
        Frames {
            gpu,
            renderer,
            target,
        }
    }

    fn draw(&mut self, scene: &mut Scene, camera: &FlyCamera) {
        scene.update(&mut self.renderer, BUDGET);
        let plan = plan_frame(&scene.draw_items(), camera.position);
        let clear = wgpu::Color::BLACK;
        self.renderer.render(
            &self.target.view,
            SIZE,
            camera,
            &Lighting::default(),
            &plan,
            clear,
        );
        // A small readback makes the frame complete before the clock stops.
        let _ = self
            .target
            .read_rgba8(&self.gpu.device, &self.gpu.queue)
            .expect("readback");
    }
}

fn input(camera: &FlyCamera) -> FrameInput {
    FrameInput {
        dt: Duration::from_millis(16),
        clock: SkyClock::new(12.0, 0.0),
        player: camera.position,
        yaw: camera.yaw,
    }
}

/// A camera above `door`, looking down at it (so it is the door aimed at).
fn above(door: Vec3) -> FlyCamera {
    FlyCamera {
        position: door + Vec3::new(0.0, 0.0, 150.0),
        pitch: -1.5,
        ..FlyCamera::default()
    }
}

/// A started space with its host, scene and renderer.
struct Run {
    world: Arc<World<'static>>,
    travel: Travel,
    host: ScriptHost,
    scene: Scene,
    frames: Frames,
}

impl Run {
    fn frame(&mut self, camera: &FlyCamera) -> Option<sky_game::travel::Arrival> {
        let a = self.travel.update(
            &mut self.scene,
            Some(&mut self.host),
            camera.position,
            camera.forward(),
            0.016,
            Instant::now(),
        );
        self.host.frame(&mut self.scene, &input(camera));
        self.frames.draw(&mut self.scene, camera);
        a
    }

    /// Frames until `done`, at most `secs` seconds.
    fn until(&mut self, camera: &FlyCamera, secs: u64, mut done: impl FnMut(&mut Run) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out");
            self.frame(camera);
        }
    }

    fn settled(&self) -> bool {
        let s = self.scene.stats();
        s.models_pending == 0 && s.textures_pending == 0 && s.prefetch_pending == 0
    }

    fn door(&self, id: GlobalFormId) -> Option<(Vec3, DoorLink)> {
        self.host
            .load_doors()
            .into_iter()
            .find(|d| d.0 == id)
            .map(|d| (d.1, d.2))
    }
}

fn cfg(prefetch: bool) -> TravelConfig {
    TravelConfig {
        threads: THREADS,
        prefetch,
        ..TravelConfig::default()
    }
}

fn start_interior(data: &Path, edid: &str, prefetch: bool) -> Run {
    start_interior_timed(data, edid, prefetch).0
}

/// [`start_interior`] with the camera at the cell's spawn point, as in the
/// viewer; also returns the times from showing the cell to everything
/// drawn resident and to everything (prefetched destinations too)
/// resident.
fn start_interior_timed(data: &Path, edid: &str, prefetch: bool) -> (Run, Duration, Duration) {
    let setup = load_cell_with(data, None, None, edid, WaterOptions::default()).expect("cell");
    let frames = Frames::new();
    let camera = FlyCamera {
        position: setup.spawn.position,
        yaw: setup.spawn.yaw,
        ..FlyCamera::default()
    };
    let t0 = Instant::now();
    let mut scene = Scene::new(Arc::clone(&setup.vfs), THREADS);
    let mut host = ScriptHost::new(HostConfig::default());
    let mut travel = Travel::in_interior(Arc::clone(&setup.world), cfg(prefetch), setup.interior);
    travel.show_current(&mut scene, Some(&mut host));
    let mut run = Run {
        world: setup.world,
        travel,
        host,
        scene,
        frames,
    };
    run.until(&camera, 300, |r| {
        let s = r.scene.stats();
        s.drawn_pending == 0 && s.models_resident > 0
    });
    let drawn = t0.elapsed();
    run.until(&camera, 300, |r| r.settled());
    (run, drawn, t0.elapsed())
}

/// Time to all resident at the start. Run each test alone after dropping
/// the page cache to compare cold starts.
fn start_times(data: &Path, edid: &str, prefetch: bool) {
    let (run, drawn, all) = start_interior_timed(data, edid, prefetch);
    println!(
        "{edid} start (prefetch {prefetch}): drawn resident {drawn:.2?}, \
         everything resident {all:.2?}; {:?}",
        run.scene.stats()
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn bannered_mare_start_without_prefetch() {
    let Some(d) = data_dir() else { return };
    start_times(&d, "WhiterunBanneredMare", false);
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn bannered_mare_start_with_prefetch() {
    let Some(d) = data_dir() else { return };
    start_times(&d, "WhiterunBanneredMare", true);
}

fn start_exterior(data: &Path, ws: &str, at: Vec3, prefetch: bool) -> Run {
    let grid = (
        (at.x / 4096.0).floor() as i32,
        (at.y / 4096.0).floor() as i32,
    );
    let setup = open_worldspace(data, None, None, ws, grid).expect("worldspace");
    let scene = Scene::new(Arc::clone(&setup.vfs), THREADS);
    let stream = ExteriorStream::with_refs(
        Arc::clone(&setup.world),
        setup.worldspace,
        StreamConfig::default(),
        THREADS,
        true,
    );
    let travel = Travel::in_exterior(
        Arc::clone(&setup.world),
        cfg(prefetch),
        setup.worldspace,
        stream,
        at,
    );
    let mut run = Run {
        world: setup.world,
        travel,
        host: ScriptHost::new(HostConfig::default()),
        scene,
        frames: Frames::new(),
    };
    let camera = FlyCamera {
        position: at,
        ..FlyCamera::default()
    };
    run.until(&camera, 300, |r| {
        r.travel
            .exterior()
            .is_some_and(|e| e.grid_resident(at) && e.in_flight() == 0)
            && r.settled()
    });
    run
}

/// Goes through `door` (standing at `at`, linked by `link`): prefetched
/// when the run prefetches (waits by the door until the destination is
/// staged and resident first), else cold. Prints and returns the times
/// from E to the swap, to the first destination frame and to everything
/// resident.
fn go_through(
    run: &mut Run,
    label: &str,
    door: GlobalFormId,
    at: Vec3,
    link: DoorLink,
    prefetch: bool,
) -> (Duration, Duration, Duration) {
    let camera = above(at);
    let dest = doors::destination(&run.world, link.door, link.position).expect("destination");
    let key = match dest {
        Destination::Interior { cell } => SpaceKey::Interior(cell),
        Destination::Exterior { world, .. } => SpaceKey::Exterior(world),
    };
    if prefetch {
        let t = Instant::now();
        run.until(&camera, 300, |r| {
            r.travel.staged().contains(&(key, true)) && r.scene.prefetch_pending() == 0
        });
        println!(
            "{label}: staged and resident {:.2?} after reaching the door",
            t.elapsed()
        );
    }
    let t = Teleport {
        door,
        destination: link.door,
        position: link.position,
        rotation: link.rotation,
    };
    let pressed = Instant::now();
    let trip = run
        .travel
        .teleport(t, &mut run.scene, Some(&mut run.host), pressed);
    let arrival = match trip {
        Trip::Arrived(a) => *a,
        Trip::Waiting => {
            assert!(
                !prefetch,
                "{label}: a prefetched destination must swap at once"
            );
            let deadline = pressed + Duration::from_secs(300);
            loop {
                assert!(Instant::now() < deadline, "{label}: never arrived");
                if let Some(a) = run.frame(&camera) {
                    break a;
                }
            }
        }
        Trip::Nowhere | Trip::Busy => panic!("{label}: {trip:?}"),
    };
    let swap = pressed.elapsed();
    let spawn = arrival.spawn;
    let camera = FlyCamera {
        position: spawn.position,
        yaw: spawn.yaw,
        ..FlyCamera::default()
    };
    run.host.frame(&mut run.scene, &input(&camera));
    run.frames.draw(&mut run.scene, &camera);
    let first = pressed.elapsed();
    run.until(&camera, 300, |r| r.settled());
    let resident = pressed.elapsed();
    assert_eq!(run.travel.current(), key);
    assert_eq!(arrival.prefetched, prefetch);
    println!(
        "{label} [{}] ({}): E to swap {swap:.2?}, E to first destination frame {first:.2?}, \
         E to all resident {resident:.2?}; {:?}",
        run.travel
            .interior()
            .map_or("exterior", |d| d.edid.as_str()),
        if prefetch { "prefetched" } else { "cold" },
        run.scene.stats()
    );
    (swap, first, resident)
}

/// The first load door of the current interior leading to a space that
/// `wanted` accepts: (door, where it stands, link).
fn door_to(run: &Run, wanted: impl Fn(&Destination) -> bool) -> (GlobalFormId, Vec3, DoorLink) {
    run.host
        .load_doors()
        .into_iter()
        .find(|d| {
            doors::destination(&run.world, d.2.door, d.2.position).is_some_and(|dest| wanted(&dest))
        })
        .expect("a matching load door")
}

fn mare_to_whiterun(data: &Path, prefetch: bool) {
    let mut run = start_interior(data, "WhiterunBanneredMare", prefetch);
    let ws = run
        .world
        .worldspace_id("WhiterunWorld")
        .expect("WhiterunWorld");
    let (door, at, link) = door_to(
        &run,
        |d| matches!(d, Destination::Exterior { world, .. } if *world == ws),
    );
    go_through(
        &mut run,
        "Bannered Mare -> Whiterun",
        door,
        at,
        link,
        prefetch,
    );
}

fn whiterun_to_mare(data: &Path, prefetch: bool) {
    // The Mare's exit door says where its outside door stands.
    let probe = start_interior(data, "WhiterunBanneredMare", false);
    let ws = probe
        .world
        .worldspace_id("WhiterunWorld")
        .expect("WhiterunWorld");
    let (inside, _, out) = door_to(
        &probe,
        |d| matches!(d, Destination::Exterior { world, .. } if *world == ws),
    );
    drop(probe);
    let at = Vec3::from(out.position) + Vec3::Z * 120.0;
    let mut run = start_exterior(data, "WhiterunWorld", at, prefetch);
    let (door_at, link) = run
        .door(out.door)
        .expect("the Mare's outside door is shown");
    assert_eq!(link.door, inside);
    go_through(
        &mut run,
        "Whiterun -> Bannered Mare",
        out.door,
        door_at,
        link,
        prefetch,
    );
}

fn within_dragonsreach(data: &Path, prefetch: bool) {
    let mut run = start_interior(data, "WhiterunDragonsreach", prefetch);
    let here = run.travel.current();
    let (door, at, link) = door_to(
        &run,
        |d| matches!(d, Destination::Interior { cell } if SpaceKey::Interior(*cell) != here),
    );
    let label = format!(
        "Dragonsreach -> {:?}",
        doors::destination(&run.world, link.door, link.position)
    );
    go_through(&mut run, &label, door, at, link, prefetch);
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn whiterun_to_bannered_mare_prefetched() {
    let Some(d) = data_dir() else { return };
    whiterun_to_mare(&d, true);
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn whiterun_to_bannered_mare_cold() {
    let Some(d) = data_dir() else { return };
    whiterun_to_mare(&d, false);
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn bannered_mare_to_whiterun_prefetched() {
    let Some(d) = data_dir() else { return };
    mare_to_whiterun(&d, true);
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn bannered_mare_to_whiterun_cold() {
    let Some(d) = data_dir() else { return };
    mare_to_whiterun(&d, false);
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn dragonsreach_interior_to_interior_prefetched() {
    let Some(d) = data_dir() else { return };
    within_dragonsreach(&d, true);
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn dragonsreach_interior_to_interior_cold() {
    let Some(d) = data_dir() else { return };
    within_dragonsreach(&d, false);
}
