//! Bleak Falls Barrow on the game data: the lever of a large portcullis,
//! activated by the player with the game's scripts running, opens it, and
//! the player walks through. Needs a GPU and the game data; never runs in
//! CI:
//!
//! ```text
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it activators_real:: -- --ignored --nocapture
//! ```
//!
//! `ACTIVATOR_SHOTS=<dir>` also writes the gate shut and open there.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use sky_game::adapt::EYE_HEIGHT;
use sky_game::adapt::model_matrix;
use sky_game::boot::{GameLog, VfsScripts};
use sky_game::names::Names;
use sky_game::objects::{ObjectGraphs, ObjectModel};
use sky_game::physics::{PhysicsSink, Rig, collision_layers, movement, vfs_source};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::setup::load_cell;
use sky_game::sky::SkyClock;
use sky_loadorder::GlobalFormId;
use sky_papyrus::Value;
use sky_physics::{CollisionWorld, Gait, MoveInput, PlayerConfig, STEP};
use sky_render::{FlyCamera, Gpu, Lighting, NodePoses, Offscreen, Renderer, Scene, ShadingSpace};
use sky_runtime::Runtime;

const SIZE: (u32, u32) = (960, 540);
/// `Skyrim.esm` references of the barrow's first cell.
const LEVER: u32 = 0x0006_a9e2;
const GATE: u32 = 0x0003_b9f1;
/// How far in front of the gate and behind it the walk starts and aims.
const REACH: f32 = 220.0;

struct Barrow {
    host: ScriptHost,
    scene: Scene,
    rig: Rig,
    /// Seconds of game time run.
    t: f32,
}

impl Barrow {
    fn frame(&mut self, player: Vec3, input: &MoveInput) {
        self.t += STEP;
        let mut sink = PhysicsSink {
            scene: &mut self.scene,
            world: Some(&mut self.rig.world),
        };
        self.host.frame(
            &mut sink,
            &FrameInput {
                dt: Duration::from_secs_f32(STEP),
                clock: SkyClock::new(12.0, self.t),
                player,
                yaw: 0.0,
            },
        );
        self.scene.set_animation_time(f64::from(self.t));
        self.rig.frame(input, STEP, true);
    }

    /// Walks from `from` towards `to` for six seconds and returns how far
    /// it came.
    fn walk(&mut self, from: Vec3, to: Vec3) -> f32 {
        self.rig.teleport(from);
        let waiting = Instant::now();
        while self.rig.is_held() {
            assert!(waiting.elapsed() < Duration::from_secs(60), "never loaded");
            self.frame(from, &MoveInput::default());
            std::thread::sleep(Duration::from_millis(2));
        }
        let way = (to - from).truncate().normalize();
        let input = MoveInput {
            wish: way,
            gait: Gait::Walk,
            ..MoveInput::default()
        };
        for _ in 0..(6.0 / STEP) as usize {
            let feet = self.rig.player().feet();
            self.frame(feet, &input);
        }
        (self.rig.player().feet() - from).truncate().dot(way)
    }
}

/// The GPU side of a test that looks at what it does.
struct Camera {
    gpu: Gpu,
    renderer: Renderer,
    target: Offscreen,
    shots: Option<PathBuf>,
}

impl Camera {
    fn new() -> Camera {
        let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
        let renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
        let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
        let shots = std::env::var_os("ACTIVATOR_SHOTS").map(PathBuf::from);
        Camera {
            gpu,
            renderer,
            target,
            shots,
        }
    }

    /// Frames with the player at `at` until the cell's models, textures
    /// and collision are there.
    fn load(&mut self, b: &mut Barrow, at: Vec3) {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            b.frame(at, &MoveInput::default());
            b.scene.update(&mut self.renderer, 64 << 20);
            let s = b.scene.stats();
            let w = b.rig.world.stats();
            if s.models_pending == 0 && s.textures_pending == 0 && w.waiting == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "the cell did not load");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// With `ACTIVATOR_SHOTS`, writes `<name>.png` there: from `from`,
    /// looking at `at`.
    fn shot(&mut self, b: &mut Barrow, lighting: &Lighting, from: Vec3, at: Vec3, name: &str) {
        let dir = (at - from).normalize();
        let camera = FlyCamera {
            position: from,
            yaw: dir.y.atan2(dir.x),
            pitch: dir.z.asin(),
            ..FlyCamera::default()
        };
        b.scene.update(&mut self.renderer, 64 << 20);
        let plan = b.scene.frame_plan(camera.position);
        let view = &self.target.view;
        let black = wgpu::Color::BLACK;
        self.renderer
            .render(view, SIZE, &camera, lighting, &plan, black);
        let px = self
            .target
            .read_rgba8(&self.gpu.device, &self.gpu.queue)
            .expect("readback");
        if let Some(dir) = &self.shots {
            let file = std::fs::File::create(dir.join(format!("{name}.png"))).expect("file");
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), SIZE.0, SIZE.1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .and_then(|mut w| w.write_image_data(&px))
                .expect("png");
        }
    }
}

/// A gate started in the states it was opened into is posed open at once,
/// and takes its events from there.
fn left_open_stands_open(id: GlobalFormId, model: &Arc<ObjectModel>) {
    let mut graphs = ObjectGraphs::default();
    let shut = graphs.insert(id, Arc::clone(model), None);
    assert!(graphs.send(id, "open"), "a shut gate takes `open`");
    let (mut kept, mut open) = (Vec::new(), shut.clone());
    for _ in 0..600 {
        for s in graphs.step(1.0 / 30.0) {
            kept = s.states.unwrap_or(kept);
            open = s.pose.unwrap_or(open);
        }
    }
    assert!(!kept.is_empty() && open != shut, "it opened");
    graphs.remove(id);
    // States the project lacks are no states.
    let odd = graphs.insert(
        id,
        Arc::clone(model),
        Some(&[(u64::MAX, i32::MIN), (0, 999)]),
    );
    assert!(same(&odd, &shut));
    let again = graphs.insert(id, Arc::clone(model), Some(&kept));
    assert_eq!(graphs.active(), 0, "it stands");
    assert!(same(&again, &open), "not where it was left");
    assert!(graphs.send(id, "close"), "an open gate takes `close`");
    // Shut and sent `close` again (`default2StateActivator`'s `OnLoad`):
    // nothing takes it, so a wait on it would never end.
    graphs.insert(id, Arc::clone(model), None);
    assert!(!graphs.send(id, "close"));
}

fn same(a: &NodePoses, b: &NodePoses) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(a, b)| a.0 == b.0 && a.1.abs_diff_eq(b.1, 0.5))
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn a_lever_in_bleak_falls_barrow_opens_its_portcullis() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup = load_cell(&data, None, None, "BleakFallsBarrow01").expect("the barrow");
    let esm = setup
        .world
        .load_order()
        .index_of("Skyrim.esm")
        .expect("esm");
    let id = |local| GlobalFormId::new(u32::try_from(esm).expect("index"), local);
    let (lever, gate) = (id(LEVER), id(GATE));
    let found = |want| setup.refs.iter().find(|r| r.id == want).expect("placed");
    assert!(found(lever).object.is_some(), "the lever has a graph");
    assert!(found(gate).object.is_some(), "the gate has a graph");
    let draw = found(gate).draw.clone().expect("a model");
    // A step that is no time at all does nothing (an endless one would not
    // come back).
    let mut graphs = ObjectGraphs::default();
    graphs.insert(lever, found(lever).object.clone().expect("a graph"), None);
    graphs.send(lever, "FullPull");
    assert_eq!(graphs.active(), 1, "the lever is on its way");
    assert!(graphs.step(f32::INFINITY).is_empty() && graphs.step(f32::NAN).is_empty());

    left_open_stands_open(gate, &found(gate).object.clone().expect("a graph"));

    let mut camera = Camera::new();
    let mut rt = Runtime::new(
        Arc::clone(&setup.world),
        VfsScripts(Arc::clone(&setup.vfs)),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(rt);
    host.cell_loaded(CellKey::Interior, setup.refs.clone());

    // The portcullis closes a passage along its model's X axis.
    let xf = model_matrix(&draw.transform);
    let across = xf.transform_vector3(Vec3::X).normalize();
    let near = Vec3::from(draw.transform.position) + across * REACH;
    let cfg = PlayerConfig {
        movement: movement(&setup.world),
        ..PlayerConfig::default()
    };
    let layers = collision_layers(&setup.world).unwrap_or_default();
    let world = CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), 4, layers);
    let scene = Scene::new(Arc::clone(&setup.vfs), 4);
    let mut b = Barrow {
        host,
        scene,
        rig: Rig::new(world, cfg, near),
        t: 0.0,
    };
    camera.load(&mut b, near);

    // The gate's model is not centred on its origin.
    let bounds = b.scene.model_aabb(&draw.model).expect("bounds");
    let mut middle = (bounds.min + bounds.max) * 0.5;
    middle.z = 0.0;
    let foot = xf.transform_point3(middle);
    println!("gate {:?} bounds {bounds:?} foot {foot}", draw.transform);
    let sides = [1.0f32, -1.0].map(|s| foot + across * (REACH * s) + Vec3::Z * 40.0);

    let from = sides[0] + Vec3::Z * 80.0 + across * 80.0;
    let mut shot = |b: &mut Barrow, name: &str| {
        let at = foot + Vec3::Z * 100.0;
        camera.shot(b, &setup.lighting, from, at, &format!("gate-{name}"));
    };

    let way = Vec2::new(across.x, across.y);
    let shut = b.walk(sides[0], sides[1]);
    shot(&mut b, "shut");
    println!("shut: walked {shut:.0} of {:.0} ({way:?})", 2.0 * REACH);
    assert!(
        shut < REACH,
        "the shut gate lets the player through: {shut}"
    );

    // Nothing is stepped for what stands still (a dust fall scripts set
    // off now and then may be on its way).
    let near = b.rig.player().feet();
    for _ in 0..(12.0 / STEP) as usize {
        b.frame(near, &MoveInput::default());
    }
    let (loaded, active) = b.host.object_counts();
    println!("{loaded} objects with a graph, {active} on their way");
    assert!(loaded > 20 && active <= 2, "{active} of {loaded}");

    let rt = b.host.runtime_mut().expect("runtime");
    let player = rt.player();
    // The gate is its lever's alone ("Parent Activate Only" or not, the
    // player's hand on it does not move it).
    rt.activate(gate, Some(player));
    for _ in 0..(4.0 / STEP) as usize {
        b.frame(near, &MoveInput::default());
    }
    assert!(
        b.walk(sides[0], sides[1]) < REACH,
        "the gate moved by itself"
    );
    let rt = b.host.runtime_mut().expect("runtime");
    rt.activate(lever, Some(player));
    let at = b.rig.player().feet();
    let mut worst = Duration::ZERO;
    for _ in 0..(6.0 / STEP) as usize {
        let t = Instant::now();
        b.frame(at, &MoveInput::default());
        worst = worst.max(t.elapsed());
    }
    let open = b.walk(sides[0], sides[1]);
    shot(&mut b, "open");
    println!("open: walked {open:.0}; worst frame while it opened {worst:?}");
    assert!(
        open > REACH + 80.0,
        "the open gate stops the player: {open}"
    );

    // Saved, and loaded over the running game: the lever and the gate
    // stand as they were left from the first pose.
    let rt = b.host.runtime_mut().expect("runtime");
    let save = rt.snapshot();
    let left = [lever, gate].map(|id| b.host.object_pose(id).expect("a graph"));
    let mut loaded = Runtime::new(
        Arc::clone(&setup.world),
        VfsScripts(Arc::clone(&setup.vfs)),
        GameLog::new(None).expect("log"),
    );
    loaded.restore(&save);
    b.host.load_runtime(loaded, None, true);
    let at = b.rig.player().feet();
    let waiting = Instant::now();
    while b.host.reshow_pending() > 0 {
        assert!(waiting.elapsed() < Duration::from_secs(60), "never shown");
        b.frame(at, &MoveInput::default());
    }
    for (id, left) in [lever, gate].into_iter().zip(left) {
        let pose = b.host.object_pose(id).expect("a graph");
        assert!(same(&pose, &left), "{id:?} is not as it was left");
    }
    assert!(
        b.walk(sides[0], sides[1]) > REACH + 80.0,
        "shut by the load"
    );

    // Pulled back: the lever's script had its animation's end, or it
    // would still be busy, and the gate comes down again.
    let rt = b.host.runtime_mut().expect("runtime");
    rt.activate(lever, Some(player));
    let at = b.rig.player().feet();
    for _ in 0..(6.0 / STEP) as usize {
        b.frame(at, &MoveInput::default());
    }
    let again = b.walk(sides[0], sides[1]);
    println!("shut again: walked {again:.0}");
    assert!(again < REACH, "the gate did not come down: {again}");
}

/// The barrow's pillar puzzle: three pillars, the lever that asks them
/// (`defaultPillarPuzzleLever`) and, as their success, the portcullis.
const PILLARS: [u32; 3] = [0x000a_a8cb, 0x000a_a8cc, 0x000a_a8cd];
const PUZZLE_LEVER: u32 = 0x000a_a8c3;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_pillar_puzzle_of_bleak_falls_barrow_opens_its_portcullis() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup = load_cell(&data, None, None, "BleakFallsBarrow01").expect("the barrow");
    let esm = setup.world.load_order().index_of("Skyrim.esm");
    let id = |local| GlobalFormId::new(u32::try_from(esm.expect("esm")).expect("index"), local);
    let runtime = || {
        Runtime::new(
            Arc::clone(&setup.world),
            VfsScripts(Arc::clone(&setup.vfs)),
            GameLog::new(None).expect("log"),
        )
    };
    let mut rt = runtime();
    rt.start_new_game().expect("startup");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(rt);
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    let at = Vec3::new(5237.0, -1500.0, -600.0);
    let world = CollisionWorld::with_layers(
        vfs_source(Arc::clone(&setup.vfs)),
        4,
        collision_layers(&setup.world).unwrap_or_default(),
    );
    let mut b = Barrow {
        host,
        scene: Scene::new(Arc::clone(&setup.vfs), 4),
        rig: Rig::new(world, PlayerConfig::default(), at),
        t: 0.0,
    };
    let run = |b: &mut Barrow| {
        for _ in 0..(6.0 / STEP) as usize {
            b.frame(at, &MoveInput::default());
        }
    };
    let pull = |b: &mut Barrow, local: u32| {
        let rt = b.host.runtime_mut().expect("runtime");
        let player = rt.player();
        rt.activate(id(local), Some(player));
        run(b);
    };
    let open = |b: &Barrow| {
        let rt = b.host.runtime().expect("runtime");
        let vars = rt.vm();
        let var = vars.get_variable_on(sky_runtime::form_handle(id(GATE)), "::isOpen_var");
        matches!(var, Some(Value::Bool(true)))
    };
    run(&mut b);

    // Asked too early, the lever leaves the gate shut.
    pull(&mut b, PUZZLE_LEVER);
    assert!(!open(&b));
    // From where they start (1, 3, 1) to what they are to show (3, 2, 2).
    for (pillar, turns) in PILLARS.into_iter().zip([2, 2, 1]) {
        for _ in 0..turns {
            pull(&mut b, pillar);
        }
    }

    // Saved with the pillars turned and loaded into a new game's host:
    // they stand as they were left, though their scripts turn them to
    // their first position only once.
    let save = b.host.runtime_mut().expect("runtime").snapshot();
    let left = PILLARS.map(|p| b.host.object_pose(id(p)).expect("a graph"));
    let mut loaded = runtime();
    loaded.restore(&save);
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(loaded);
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    b.host = host;
    run(&mut b);
    for (p, left) in PILLARS.into_iter().zip(left) {
        let pose = b.host.object_pose(id(p)).expect("a graph");
        assert!(same(&pose, &left), "{p:06x} is not as it was left");
    }

    pull(&mut b, PUZZLE_LEVER);
    assert!(open(&b), "the solved puzzle");
}

/// The pillar puzzle solved, the barrow left for 40 days and entered
/// again: the cell reset starts the scripts over, so the pillars stand as
/// at first and the puzzle is there to solve again. Saved and loaded both
/// with the barrow left and between its reset and the way in.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_pillar_puzzle_is_there_again_after_a_cell_reset() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup = load_cell(&data, None, None, "BleakFallsBarrow01").expect("the barrow");
    let order = setup.world.load_order();
    let esm = order.index_of("Skyrim.esm").expect("esm");
    let id = |local| GlobalFormId::new(u32::try_from(esm).expect("index"), local);
    let cell = setup.world.reference_cell(id(PILLARS[0])).expect("placed");
    let runtime = || {
        Runtime::new(
            Arc::clone(&setup.world),
            VfsScripts(Arc::clone(&setup.vfs)),
            GameLog::new(None).expect("log"),
        )
    };
    let at = Vec3::new(5237.0, -1500.0, -600.0);
    let enter = |rt: Runtime| {
        let mut host = ScriptHost::new(HostConfig::default());
        host.set_runtime(rt);
        setup.world.cell_assembled(cell);
        host.cell_loaded_in(CellKey::Interior, Some(cell), setup.refs.clone());
        let world = CollisionWorld::with_layers(
            vfs_source(Arc::clone(&setup.vfs)),
            4,
            collision_layers(&setup.world).unwrap_or_default(),
        );
        Barrow {
            host,
            scene: Scene::new(Arc::clone(&setup.vfs), 4),
            rig: Rig::new(world, PlayerConfig::default(), at),
            t: 0.0,
        }
    };
    let run = |b: &mut Barrow| {
        for _ in 0..(6.0 / STEP) as usize {
            b.frame(at, &MoveInput::default());
        }
    };
    let pull = |b: &mut Barrow, local: u32| {
        let rt = b.host.runtime_mut().expect("runtime");
        let player = rt.player();
        rt.activate(id(local), Some(player));
        run(b);
    };
    let solve = |b: &mut Barrow| {
        for (pillar, turns) in PILLARS.into_iter().zip([2, 2, 1]) {
            for _ in 0..turns {
                pull(b, pillar);
            }
        }
        pull(b, PUZZLE_LEVER);
    };
    let poses = |b: &Barrow| PILLARS.map(|p| b.host.object_pose(id(p)).expect("a graph"));
    let open = |b: &Barrow| {
        let vm = b.host.runtime().expect("runtime").vm();
        let var = vm.get_variable_on(sky_runtime::form_handle(id(GATE)), "::isOpen_var");
        matches!(var, Some(Value::Bool(true)))
    };
    let reload = |b: &mut Barrow| {
        let save = b.host.runtime_mut().expect("runtime").snapshot();
        let mut loaded = runtime();
        loaded.restore(&save);
        loaded
    };

    let mut rt = runtime();
    rt.start_new_game().expect("startup");
    let mut b = enter(rt);
    run(&mut b);
    let first = poses(&b);
    solve(&mut b);
    assert!(open(&b), "the solved puzzle");

    b.host.cell_unloaded(CellKey::Interior);
    run(&mut b);
    let rt = b.host.runtime_mut().expect("runtime");
    rt.advance_time(Duration::from_millis(16), false, 40.0 * 24.0);
    let mut left = reload(&mut b);
    left.advance_time(Duration::ZERO, false, 0.0);
    // The cell is assembled (and so reset) some frames before it is
    // entered; a save in between keeps what is still to be told.
    setup.world.cell_assembled(cell);
    left.follow_cell_resets();
    let save = left.snapshot();
    assert!(!save.resets.events.is_empty(), "nothing waits for OnReset");
    let mut due = runtime();
    due.restore(&save);
    let started = Instant::now();
    let mut b = enter(due);
    let shown = started.elapsed();
    run(&mut b);
    println!("entered again in {shown:?}");
    assert!(!open(&b), "the gate did not reset");
    for (now, first) in poses(&b).iter().zip(&first) {
        assert!(same(now, first), "a pillar does not stand as at first");
    }
    solve(&mut b);
    assert!(open(&b), "solved again");
}

/// The claw door of Bleak Falls Barrow (`HallofStoriesKeyholeScript`): its
/// base, keyhole and three rings, all placed at [`DOOR`], facing +X.
const DOOR_BASE: u32 = 0x0004_e2b8;
const KEYHOLE: u32 = 0x0004_e2b9;
/// Outer, middle and inner ring, each two turns from where its script
/// wants it (3 to 2, 1 to 3, 2 to 1).
const RINGS: [u32; 3] = [0x0004_e2ba, 0x0004_e2bb, 0x0004_e2bc];
const GOLDEN_CLAW: u32 = 0x0003_9647;
const DOOR: Vec3 = Vec3::new(128.0, -320.0, -256.0);
/// Where the player stands, before the door and behind it.
const BEFORE: Vec3 = Vec3::new(298.0, -320.0, -240.0);
const BEHIND: Vec3 = Vec3::new(-42.0, -320.0, -240.0);
/// How high above [`DOOR`] the crosshair is put for the keyhole and each
/// ring.
const AIM_KEYHOLE: f32 = 80.0;
const AIM_RINGS: [f32; 3] = [164.0, 138.0, 108.0];

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn the_claw_door_of_bleak_falls_barrow_opens_to_the_right_combination() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup = load_cell(&data, None, None, "BleakFallsBarrow02").expect("the barrow");
    let esm = setup.world.load_order().index_of("Skyrim.esm");
    let id = |local| GlobalFormId::new(u32::try_from(esm.expect("esm")).expect("index"), local);
    let (names, _) = Names::load(&setup.world, &setup.vfs, "english");
    let runtime = || {
        Runtime::new(
            Arc::clone(&setup.world),
            VfsScripts(Arc::clone(&setup.vfs)),
            GameLog::new(None).expect("log"),
        )
    };
    let mut rt = runtime();
    rt.start_new_game().expect("startup");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(rt);
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    let cfg = PlayerConfig {
        movement: movement(&setup.world),
        ..PlayerConfig::default()
    };
    let layers = collision_layers(&setup.world).unwrap_or_default();
    let world = CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), 4, layers);
    let mut b = Barrow {
        host,
        scene: Scene::new(Arc::clone(&setup.vfs), 4),
        rig: Rig::new(world, cfg, BEFORE),
        t: 0.0,
    };
    let mut camera = Camera::new();
    camera.load(&mut b, BEFORE);
    let mut shot = |b: &mut Barrow, name: &str| {
        let from = DOOR + Vec3::new(230.0, 0.0, 120.0);
        camera.shot(b, &setup.lighting, from, DOOR + Vec3::Z * 100.0, name);
    };
    let stand = |b: &mut Barrow| {
        b.rig.teleport(BEFORE);
        for _ in 0..120 {
            let feet = b.rig.player().feet();
            b.frame(feet, &MoveInput::default());
        }
    };
    // What the player's eye sees at `height` on the door.
    let aim = |b: &Barrow, height: f32| {
        let eye = b.rig.player().feet() + Vec3::Z * EYE_HEIGHT;
        (eye, (DOOR + Vec3::Z * height - eye).normalize())
    };
    // The activate key with the crosshair there, then what follows.
    let use_at = |b: &mut Barrow, height: f32, local: u32, prompt: &str| {
        stand(b);
        let (eye, dir) = aim(b, height);
        let seen = b
            .host
            .prompt_with(eye, dir, &b.scene, &b.rig.world, &setup.world, &names)
            .expect("a prompt");
        assert_eq!((seen.target, seen.text.as_str()), (id(local), prompt));
        let a = b.host.activate_with(eye, dir, &b.scene, &b.rig.world);
        assert_eq!(a.map(|a| a.target), Some(id(local)));
        let feet = b.rig.player().feet();
        let mut worst = Duration::ZERO;
        for _ in 0..(7.0 / STEP) as usize {
            let start = Instant::now();
            b.frame(feet, &MoveInput::default());
            worst = worst.max(start.elapsed());
        }
        worst
    };
    let var = |b: &Barrow, name: &str| {
        let vm = b.host.runtime().expect("runtime").vm();
        vm.get_variable_on(sky_runtime::form_handle(id(KEYHOLE)), name)
    };
    let solved = |b: &Barrow| matches!(var(b, "::puzzleSolved_var"), Some(Value::Bool(true)));
    let through = |b: &mut Barrow| b.walk(BEFORE, BEHIND);
    let shut = BEFORE.x - DOOR.x;

    assert!(through(&mut b) < shut, "the shut door lets through");
    stand(&mut b);
    shot(&mut b, "claw-rings-start");

    // Without the claw: a message, and nothing else.
    b.host.runtime_mut().expect("runtime").take_messages();
    use_at(&mut b, AIM_KEYHOLE, KEYHOLE, "Activate Keyhole");
    let said = b.host.runtime_mut().expect("runtime").take_messages();
    assert_eq!(said.len(), 1, "{said:?}");

    // With it, and the rings as they are: the claw turns and the door
    // stays.
    let rt = b.host.runtime_mut().expect("runtime");
    let player = rt.player();
    rt.add_item(player, id(GOLDEN_CLAW), 1);
    use_at(&mut b, AIM_KEYHOLE, KEYHOLE, "Activate Keyhole");
    assert!(!solved(&b));
    assert!(through(&mut b) < shut, "a wrong combination opened it");

    // Two turns of each ring; the first is pictured.
    let ring_prompts = [
        "Activate Outer Ring",
        "Activate Middle Ring",
        "Activate Inner Ring",
    ];
    for turn in 0..2 {
        for ((ring, height), prompt) in RINGS.into_iter().zip(AIM_RINGS).zip(ring_prompts) {
            let pose = b.host.object_pose(id(ring)).expect("a graph");
            use_at(&mut b, height, ring, prompt);
            let turned = b.host.object_pose(id(ring)).expect("a graph");
            assert!(!same(&pose, &turned), "{ring:06x} did not turn");
        }
        shot(&mut b, &format!("claw-rings-turn{}", turn + 1));
    }
    assert!(matches!(
        var(&b, "::numRingsSolved_var"),
        Some(Value::Int(3))
    ));

    let mut worst = use_at(&mut b, AIM_KEYHOLE, KEYHOLE, "Activate Keyhole");
    assert!(solved(&b));
    // The door takes its time to go down.
    let feet = b.rig.player().feet();
    for _ in 0..(20.0 / STEP) as usize {
        let start = Instant::now();
        b.frame(feet, &MoveInput::default());
        worst = worst.max(start.elapsed());
    }
    println!("worst frame while the door opened {worst:?}");
    shot(&mut b, "claw-door-open");
    let went = through(&mut b);
    assert!(went > shut + 60.0, "the open door stops the player: {went}");

    // Saved and loaded into a new host: the door is still open.
    let save = b.host.runtime_mut().expect("runtime").snapshot();
    let parts: Vec<u32> = [DOOR_BASE, KEYHOLE].into_iter().chain(RINGS).collect();
    let left: Vec<_> = parts.iter().map(|&p| b.host.object_pose(id(p))).collect();
    let mut loaded = runtime();
    loaded.restore(&save);
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(loaded);
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    b.host = host;
    b.scene = Scene::new(Arc::clone(&setup.vfs), 4);
    let layers = collision_layers(&setup.world).unwrap_or_default();
    let world = CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), 4, layers);
    b.rig = Rig::new(world, cfg, BEFORE);
    camera.load(&mut b, BEFORE);
    for (&p, left) in parts.iter().zip(&left) {
        let pose = b.host.object_pose(id(p));
        let kept = match (&pose, left) {
            (Some(a), Some(b)) => same(a, b),
            (a, b) => a.is_none() == b.is_none(),
        };
        assert!(kept, "{p:06x} is not as it was left");
    }
    assert!(solved(&b));
    assert!(b.walk(BEFORE, BEHIND) > shut + 60.0, "shut by the load");
}
