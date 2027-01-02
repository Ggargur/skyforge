//! The AI in the game loop ([`LiveAi`]) on the real game data, headless:
//! Whiterun at a new game, with the exterior streamed around the
//! Bannered Mare's door as the viewer does, the collision world, the
//! script runtime and the AI. Lists every guard's package and where it
//! is after a game hour, and checks that no running actor floats above
//! the floor. A third test renders the market with the NPCs moving
//! (needs a GPU; the images go to `SKY_RENDER_OUT`).
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it live_real:: -- --ignored --nocapture --test-threads 1
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_ai::{AiConfig, GameTime};
use sky_game::boot::{GameLog, boot};
use sky_game::doors::{self, Destination};
use sky_game::exterior::ExteriorStream;
use sky_game::live::{LiveAi, LiveConfig, LiveFrame};
use sky_game::physics::{PhysicsData, PhysicsSink, collision_layers, vfs_source};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::sink::{RecordingScene, SceneSink};
use sky_game::sky::SkyClock;
use sky_game::stream::StreamConfig;
use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_world::World;

const THREADS: usize = 4;
pub(crate) const DT: f32 = 1.0 / 30.0;
pub(crate) const TIME_SCALE: f32 = 20.0;
/// How far above the floor (collision below its feet) a running actor
/// may stand once settled: a capsule rests on its skin, a kinematic
/// actor on the navmesh, which is drawn within about this of the floor.
const FLOAT: f32 = 48.0;
/// The garrison's staging cell behind Dragonsreach (issue #81).
const STAGING: (i32, i32) = (6, 0);

pub(crate) fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

/// The first `EDID` of a record.
fn edid(world: &World<'_>, id: GlobalFormId) -> String {
    world
        .with_record(id, |_, body| {
            let d = body.data();
            if d.len() >= 6 && &d[..4] == b"EDID" {
                let n = u16::from_le_bytes([d[4], d[5]]) as usize;
                let s = d.get(6..6 + n).unwrap_or_default();
                String::from_utf8_lossy(s).trim_end_matches('\0').to_owned()
            } else {
                format!("{:08x}", id.local_id())
            }
        })
        .and_then(Result::ok)
        .unwrap_or_else(|| format!("{:08x}", id.local_id()))
}

/// The Bannered Mare's door out to Whiterun: where it lets out.
pub(crate) fn mare_door_outside(world: &World<'_>, setup: &sky_game::setup::CellSetup) -> Vec3 {
    let ws = world.worldspace_id("WhiterunWorld").expect("WhiterunWorld");
    let link = setup
        .refs
        .iter()
        .filter_map(|r| r.teleport)
        .find(|l| {
            matches!(
                doors::destination(world, l.door, l.position),
                Some(Destination::Exterior { world, .. }) if world == ws
            )
        })
        .expect("a door to Whiterun");
    Vec3::from(link.position)
}

pub(crate) struct Town<S> {
    pub(crate) world: Arc<World<'static>>,
    pub(crate) vfs: Arc<sky_vfs::Vfs>,
    pub(crate) ws: GlobalFormId,
    pub(crate) host: ScriptHost,
    pub(crate) stream: ExteriorStream,
    pub(crate) collision: CollisionWorld,
    pub(crate) scene: S,
    pub(crate) ai: LiveAi,
    pub(crate) player: Vec3,
    pub(crate) clock: SkyClock,
}

impl<S: SceneSink> Town<S> {
    /// Whiterun at a new game (08:00), the player outside the Mare,
    /// shown in the scene `make` gives (with the data's files).
    pub(crate) fn new(make: impl FnOnce(&Arc<sky_vfs::Vfs>) -> S) -> Option<Town<S>> {
        Town::in_space(make, "WhiterunWorld", mare_door_outside)
    }

    /// Worldspace `space` at a new game (08:00), the player where `place`
    /// says, shown in the scene `make` gives.
    pub(crate) fn in_space(
        make: impl FnOnce(&Arc<sky_vfs::Vfs>) -> S,
        space: &str,
        place: impl FnOnce(&World<'_>, &sky_game::setup::CellSetup) -> Vec3,
    ) -> Option<Town<S>> {
        let data = data_dir()?;
        let setup =
            sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
        let world = Arc::clone(&setup.world);
        let ws = world.worldspace_id(space).expect("worldspace");
        let player = place(&world, &setup);
        let t = Instant::now();
        let b = boot(
            Arc::clone(&world),
            Arc::clone(&setup.vfs),
            GameLog::new(None).expect("log"),
        )
        .expect("script startup");
        eprintln!("scripts started in {:.2?}", t.elapsed());
        let mut host = ScriptHost::new(HostConfig::default());
        host.set_runtime(b.runtime);
        // Wide enough to hold the garrison's staging cell.
        let cfg = StreamConfig {
            radius: 4,
            unload_distance: 6,
            ..StreamConfig::default()
        };
        let stream = ExteriorStream::with_refs(Arc::clone(&world), ws, cfg, THREADS, true);
        let collision = CollisionWorld::with_layers(
            vfs_source(Arc::clone(&setup.vfs)),
            THREADS,
            collision_layers(&world).unwrap_or_default(),
        );
        let capsule = PhysicsData::read(&world).player();
        let ai = LiveAi::for_world(
            Arc::clone(&world),
            Some(sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs))),
            LiveConfig {
                ai: AiConfig::default(),
                capsule,
                ..LiveConfig::default()
            },
        )
        .expect("ai worker");
        ai.attach(&mut host);
        Some(Town {
            world,
            vfs: Arc::clone(&setup.vfs),
            scene: make(&setup.vfs),
            ws,
            host,
            stream,
            collision,
            ai,
            player,
            clock: SkyClock::new(8.0, TIME_SCALE),
        })
    }

    /// One frame as the viewer runs it: stream, collision, scripts, AI.
    pub(crate) fn frame(&mut self, ai: bool) -> Duration {
        self.clock.advance(DT);
        self.stream.update_scripted(
            &mut PhysicsSink {
                scene: &mut self.scene,
                world: Some(&mut self.collision),
            },
            &mut self.host,
            self.player,
            DT,
        );
        self.collision.update(Duration::from_millis(4));
        self.collision.set_focus(self.player);
        self.collision.step();
        self.host.frame(
            &mut PhysicsSink {
                scene: &mut self.scene,
                world: Some(&mut self.collision),
            },
            &FrameInput {
                dt: Duration::from_secs_f32(DT),
                clock: self.clock,
                player: self.player,
                yaw: 0.0,
            },
        );
        if !ai {
            return Duration::ZERO;
        }
        let cells: Vec<(GlobalFormId, CellKey)> = self
            .stream
            .loaded_grids()
            .into_iter()
            .filter_map(|g| Some((self.world.exterior_id(self.ws, g.0, g.1)?, CellKey::Grid(g))))
            .collect();
        let days = self.host.game_days().unwrap_or(8.0 / 24.0);
        let stream = &self.stream;
        let ready = |p: Vec3| stream.ready_around(p, 0);
        let s = self.ai.update(LiveFrame {
            world: &self.world,
            host: Some(&mut self.host),
            scene: &mut self.scene,
            collision: Some(&mut self.collision),
            here: Some(SpaceKey::Exterior(self.ws)),
            cells: &cells,
            player: self.player,
            view: Vec3::ZERO,
            dt: DT,
            time: GameTime::from_days_since_start(days),
            ground_ready: &ready,
        });
        s.time
    }

    fn position(&self, id: GlobalFormId) -> Option<Vec3> {
        self.host
            .runtime()
            .and_then(|rt| rt.position(id))
            .map(Vec3::from)
    }

    /// Frames until the AI's cell reads are in (frames here run faster
    /// than the worker reads).
    pub(crate) fn read_ai(&mut self) {
        let t = Instant::now();
        self.frame(true);
        while self.ai.pending() > 0 {
            assert!(t.elapsed() < Duration::from_secs(60), "AI reads never came");
            std::thread::sleep(Duration::from_millis(5));
            self.frame(true);
        }
    }

    /// Frames until the cells around the player are in, the runtime runs
    /// and the collision settled; the streamed grids.
    pub(crate) fn settle(&mut self) -> Vec<(i32, i32)> {
        let t = Instant::now();
        while !(self.stream.ready_around(self.player, 4) && self.host.is_running()) {
            self.frame(false);
            assert!(t.elapsed() < Duration::from_secs(120), "never streamed");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            self.collision.settle(Duration::from_secs(120)),
            "collision never settled"
        );
        let grids = self.stream.loaded_grids();
        eprintln!(
            "{} cells around {:?} streamed in {:.2?}",
            grids.len(),
            sky_world::grid_of(self.player.x, self.player.y),
            t.elapsed()
        );
        grids
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_guards_after_an_hour_of_a_new_game() {
    let Some(mut town) = Town::new(|_| RecordingScene::default()) else {
        return;
    };
    // Cells stream in and the collision settles before the AI starts.
    let grids = town.settle();
    assert!(grids.contains(&STAGING), "staging cell not in range");
    // The actors of the streamed cells, from the records.
    let mut actors: BTreeMap<GlobalFormId, (GlobalFormId, Vec3, (i32, i32))> = BTreeMap::new();
    for &(x, y) in &grids {
        if let Ok(Some(ext)) = town.world.exterior(town.ws, x, y) {
            for a in &ext.scene.actors {
                actors.insert(
                    a.reference,
                    (a.base, Vec3::from(a.transform.position), (x, y)),
                );
            }
        }
    }
    // One game hour from 08:00.
    let frames = (3600.0 / TIME_SCALE / DT) as usize;
    let mut times = Vec::with_capacity(frames);
    for _ in 0..frames {
        times.push(town.frame(true));
    }
    times.sort_unstable();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    eprintln!(
        "{frames} frames: AI p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms; {:?}",
        ms(times[frames / 2]),
        ms(times[frames * 99 / 100]),
        ms(times[frames - 1]),
        town.ai.stats()
    );

    // Every guard (and every actor of the staging cell): package, state
    // and where it is.
    let rt = town.host.runtime().expect("runtime");
    let mut staged_shown = Vec::new();
    eprintln!(
        "{:<40} {:<34} {:<9} {:<44} position",
        "guard", "base", "state", "package"
    );
    for (&id, &(base, editor, grid)) in &actors {
        let base_name = edid(&town.world, base);
        if !base_name.contains("Guard") && grid != STAGING {
            continue;
        }
        let running = town.ai.driver.ai.actor(id);
        let state = if rt.is_disabled(id) {
            "disabled"
        } else if rt.is_dead(id) {
            "dead"
        } else if let Some(a) = town.ai.away(id) {
            if town.host.is_shown(id) {
                "visiting"
            } else {
                match a.space {
                    SpaceKey::Interior(_) => "inside",
                    SpaceKey::Exterior(w) if w == town.ws => "away",
                    SpaceKey::Exterior(_) => "outside",
                }
            }
        } else if running.is_some() {
            "running"
        } else {
            "-"
        };
        let package = running
            .and_then(|a| a.package())
            .map_or("-".to_owned(), |p| p.edid.clone());
        let at = town.position(id).unwrap_or(editor);
        eprintln!(
            "{:<40} {:<34} {:<9} {:<44} {:.0?}{}",
            edid(&town.world, id),
            base_name,
            state,
            package,
            at,
            town.ai
                .away(id)
                .map(|a| format!(" in {:?}", a.space))
                .unwrap_or_default()
        );
        // The dead (the skeleton corpse) and an actor with no package stay
        // put.
        let has_package = running.is_none_or(|a| a.package().is_some());
        if grid == STAGING
            && has_package
            && !rt.is_dead(id)
            && town.host.is_shown(id)
            && at.distance(editor) < 512.0
        {
            staged_shown.push(edid(&town.world, id));
        }
    }
    // Issue #81: the garrison is at its posts or out of sight, never
    // standing at the staging markers.
    assert!(
        staged_shown.is_empty(),
        "shown at staging: {staged_shown:?}"
    );

    // No running actor floats: its feet are within FLOAT of the floor
    // under them, the collision or the navmesh (before #80 the steps of
    // Dragonsreach had a navmesh but no collision: the guards posted
    // there stood on the navmesh, 375 units above the nearest collision).
    let mut floating = Vec::new();
    let mut over_navmesh_only = Vec::new();
    for a in town.ai.driver.ai.actors() {
        let feet = a.feet();
        let ground = town.collision.ground_below(feet + Vec3::Z * 8.0, 4096.0);
        let nav = town
            .ai
            .driver
            .nav
            .locate(feet + Vec3::Z * 32.0)
            .map(|(_, p)| p.z)
            .filter(|z| *z <= feet.z + 32.0);
        let Some(floor) = ground.into_iter().chain(nav).reduce(f32::max) else {
            continue;
        };
        let name = edid(&town.world, a.reference);
        if ground.is_none_or(|g| feet.z - g > FLOAT) {
            over_navmesh_only.push(name.clone());
        }
        if feet.z - floor > FLOAT {
            floating.push((name, feet.z - floor, feet));
        }
    }
    let running = town.ai.driver.ai.actors().len();
    eprintln!(
        "{running} running actors; on the navmesh with no collision under: \
         {over_navmesh_only:?}; floating: {floating:.0?}"
    );
    assert!(running >= 5, "{running} running");
    assert!(floating.is_empty(), "floating: {floating:.0?}");
}

const SIZE: (u32, u32) = (1280, 720);

fn out_dir() -> PathBuf {
    let d = std::env::var_os("SKY_RENDER_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("sky-render-out"));
    std::fs::create_dir_all(&d).expect("create output dir");
    d
}

fn save_png(path: &Path, px: &[u8]) {
    let file = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), SIZE.0, SIZE.1);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(px).expect("png data");
}

/// The market at 08:15 with the live AI: the market guard at his post
/// and a day patrol walking past, from above the stalls, then from the
/// side of the walker a fifth of a second apart.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_the_market_with_live_npcs() {
    use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace};
    let Some(mut town) = Town::new(|vfs| Scene::new(Arc::clone(vfs), THREADS)) else {
        return;
    };
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let lighting = ExteriorStream::default_lighting();
    town.settle();
    town.read_ai();
    // A quarter of a game hour.
    let mut seconds = 0.0f64;
    for _ in 0..(900.0 / TIME_SCALE / DT) as usize {
        town.frame(true);
        seconds += f64::from(DT);
    }
    let (market, market_yaw) = town
        .ai
        .driver
        .ai
        .actors()
        .iter()
        .find(|a| edid(&town.world, a.reference) == "GuardWhiterunImperialMarket")
        .map(|a| (a.feet(), a.yaw()))
        .expect("the market guard runs");
    let walking = |town: &Town<Scene>| {
        town.ai
            .driver
            .ai
            .actors()
            .iter()
            .filter(|a| a.speed() > 50.0)
            // A guard if any walks, the nearest to the market.
            .min_by_key(|a| {
                let guard = edid(&town.world, a.reference).contains("Guard");
                (!guard, a.feet().distance(market) as u32)
            })
            .map(|a| a.reference)
    };
    let mut walker = walking(&town);
    for _ in 0..(30.0 / DT) as usize {
        if walker.is_some() {
            break;
        }
        town.frame(true);
        seconds += f64::from(DT);
        walker = walking(&town);
    }
    let dir = out_dir();
    let mut shoot = |town: &mut Town<Scene>, seconds: f64, camera: FlyCamera, name: &str| {
        town.scene.set_animation_view(Some(camera.position));
        town.scene.set_animation_time(seconds);
        assert!(
            town.scene
                .wait_idle(&mut renderer, Duration::from_secs(180))
        );
        let plan = town.scene.frame_plan(camera.position);
        renderer.render(
            &target.view,
            SIZE,
            &camera,
            &lighting,
            &plan,
            wgpu::Color {
                r: 0.55,
                g: 0.65,
                b: 0.8,
                a: 1.0,
            },
        );
        let px = target.read_rgba8(&gpu.device, &gpu.queue).expect("read");
        let path = dir.join(format!("{name}.png"));
        save_png(&path, &px);
        eprintln!("{}", path.display());
    };
    // The market guard at his post, from in front of him.
    let facing = Vec3::new(market_yaw.cos(), market_yaw.sin(), 0.0);
    let eye = market + facing * 320.0 + Vec3::Z * 160.0;
    let to = market + Vec3::Z * 80.0 - eye;
    shoot(
        &mut town,
        seconds,
        FlyCamera {
            position: eye,
            yaw: to.y.atan2(to.x),
            pitch: (to.z / to.truncate().length()).atan(),
            ..FlyCamera::default()
        },
        "market",
    );
    // Close up, to see his outfit (a Use All leveled list): the Whiterun
    // helmet and cuirass (Stormcloak meshes in Whiterun yellow, by their
    // alternate textures), boots, and the shield hung from his SHIELD node.
    let eye = market + facing * 150.0 + Vec3::Z * 110.0;
    let to = market + Vec3::Z * 80.0 - eye;
    shoot(
        &mut town,
        seconds,
        FlyCamera {
            position: eye,
            yaw: to.y.atan2(to.x),
            pitch: (to.z / to.truncate().length()).atan(),
            ..FlyCamera::default()
        },
        "market-guard",
    );
    let Some(walker) = walker else {
        eprintln!("nobody walking near the market");
        return;
    };
    for frame in 0..3 {
        for _ in 0..6 {
            town.frame(true);
            seconds += f64::from(DT);
        }
        let Some(a) = town.ai.driver.ai.actor(walker) else {
            break;
        };
        let (feet, yaw) = (a.feet(), a.yaw());
        eprintln!(
            "{} at {feet:.0?} speed {:.0} package {:?}",
            edid(&town.world, walker),
            a.speed(),
            a.package().map(|p| p.edid.clone())
        );
        let facing = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
        let side = Vec3::new(-facing.y, facing.x, 0.0);
        shoot(
            &mut town,
            seconds,
            FlyCamera {
                position: feet + side * 220.0 + Vec3::Z * 110.0,
                yaw: (-side.y).atan2(-side.x),
                pitch: -0.2,
                ..FlyCamera::default()
            },
            &format!("market-walker-{frame}"),
        );
    }
    assert!(town.scene.stats().actors_animated >= 1);
}

/// Issue #105: the Whiterun stables' carriage driver sits on his cart's bench.
/// Where the pelvis of `who` is drawn (world space, its graph's clips
/// posed on the human skeleton and placed as the scene has it), and the
/// names of the states its graph is in.
fn drawn_pelvis<S>(town: &Town<S>, who: GlobalFormId) -> (Vec3, Vec<String>) {
    use sky_hkx::AnimationContainer;
    use sky_render::anim::{Layer, PoseScratch, Rig};
    use sky_render::skin::Skeleton;
    let read = |p: &str| town.vfs.read(p).ok().map(|b| b.to_vec());
    let driver = &town.ai.driver;
    let anim = driver.animator(who).expect("animator");
    let project = anim.project();
    let nif = Skeleton::from_nif_bytes(
        &read("meshes/actors/character/character assets/skeleton.nif").expect("skeleton nif"),
    )
    .expect("nif");
    let rig = Arc::new(
        AnimationContainer::parse(&read(&project.rig_path()).expect("rig")).expect("rig hkx"),
    );
    let clips: Vec<(Arc<AnimationContainer>, f32, f32, f32)> = anim
        .clips()
        .iter()
        .map(|c| {
            let path = project.animation_path(c.animation).expect("clip path");
            let hkx = read(&path).unwrap_or_else(|| panic!("{path}"));
            (
                Arc::new(AnimationContainer::parse(&hkx).expect("clip")),
                c.time,
                c.weight,
                c.raw_weight,
            )
        })
        .collect();
    let first = Arc::clone(&clips.first().expect("a clip plays").0);
    let rig = Rig::new(&nif, rig, first, "pelvis").expect("rig binds");
    let layers: Vec<Layer<'_>> = clips
        .iter()
        .map(|(c, t, w, r)| Layer {
            clip: c,
            time: *t,
            weight: *w,
            raw_weight: *r,
            bones: None,
        })
        .collect();
    let mut world = Vec::new();
    rig.blend(&nif, &layers, &mut PoseScratch::default(), &mut world);
    let key = sky_game::adapt::actor_key(who);
    let m = driver
        .motions()
        .find(|(k, ..)| *k == key)
        .map(|(_, m, _)| m)
        .expect("motion");
    let at = nif.index["npc pelvis [pelv]"];
    (
        m.transform_point3(world[at].transform_point3(Vec3::ZERO)),
        anim.states(),
    )
}

/// The cart stands on the ground with its driver's marker 132 up on the
/// bench; his idle (`carttraveldriveridle`) already holds the pelvis 134
/// above the root, so the root stays on the cart's floor and his drawn
/// pelvis lands on the marker (issue #108 put the root 98 up, the body
/// 100 in the air). Renders him from the side and in front, to look at.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_carriage_driver_sits_on_his_bench() {
    use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace};
    let mut cart: Option<(GlobalFormId, Vec3, f32)> = None;
    let Some(mut town) = Town::in_space(
        |vfs| Scene::new(Arc::clone(vfs), THREADS),
        "Tamriel",
        |world, _| {
            let ws = world.worldspace_id("Tamriel").expect("Tamriel");
            let ext = world.exterior(ws, 4, -4).expect("cell").expect("(4, -4)");
            let i = ext
                .scene
                .instances
                .iter()
                .find(|i| i.model.to_ascii_lowercase().contains("cartfurndriver01"))
                .expect("the stables' cart");
            let at = Vec3::from(i.transform.position);
            cart = Some((i.reference, at, i.transform.scale));
            at
        },
    ) else {
        return;
    };
    let (cart, at, scale) = cart.expect("cart");
    town.settle();
    town.read_ai();
    // Until someone has held the driver's seat for eight seconds (the enter
    // clip played out), within a game hour.
    let mut seconds = 0.0f64;
    let mut held = 0;
    let mut driver = None;
    for _ in 0..(3600.0 / TIME_SCALE / DT) as usize {
        town.frame(true);
        seconds += f64::from(DT);
        let on = town
            .ai
            .driver
            .ai
            .actors()
            .iter()
            .find(|a| a.using().is_some_and(|s| s.furniture == cart))
            .map(|a| a.reference);
        held = if on.is_some() && on == driver {
            held + 1
        } else {
            0
        };
        driver = on;
        if held as f32 * DT > 8.0 {
            break;
        }
    }
    let driver = driver.expect("nobody took the driver's seat");
    let a = town.ai.driver.ai.actor(driver).expect("driver");
    let (feet, yaw) = (a.feet(), a.yaw());
    let rise = feet.z - at.z;
    eprintln!(
        "{} on the cart at {at:.0?}: feet {feet:.0?}, {rise:.1} above it",
        edid(&town.world, driver)
    );
    // The root stays on the cart's floor, the pelvis the clip draws lands
    // on the bench's marker (within the few units a seated pelvis rides
    // above its seat: a chair's does 5).
    let marker = at.z + 132.35 * scale;
    let (pelvis, states) = drawn_pelvis(&town, driver);
    let above = pelvis.z - marker;
    eprintln!("pelvis {pelvis:.1}, {above:.1} above the marker, states {states:?}");
    assert!(
        states.iter().any(|s| s == "CartTravelDriverIdle"),
        "{states:?}"
    );
    assert!(rise.abs() < 8.0, "root {rise} above the cart's floor");
    assert!(
        (-2.0..8.0).contains(&above),
        "pelvis {above} above the marker"
    );

    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let lighting = ExteriorStream::default_lighting();
    let dir = out_dir();
    let facing = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
    let side = Vec3::new(-facing.y, facing.x, 0.0);
    // Level with the bench from the side, then from in front and above.
    let seat = feet + Vec3::Z * 40.0;
    for (name, eye) in [
        ("cart-driver-side", seat + side * 260.0),
        ("cart-driver-front", seat + facing * 220.0 + Vec3::Z * 80.0),
    ] {
        let to = seat - eye;
        let camera = FlyCamera {
            position: eye,
            yaw: to.y.atan2(to.x),
            pitch: (to.z / to.truncate().length()).atan(),
            ..FlyCamera::default()
        };
        town.scene.set_animation_view(Some(camera.position));
        town.scene.set_animation_time(seconds);
        assert!(
            town.scene
                .wait_idle(&mut renderer, Duration::from_secs(180))
        );
        let plan = town.scene.frame_plan(camera.position);
        renderer.render(
            &target.view,
            SIZE,
            &camera,
            &lighting,
            &plan,
            wgpu::Color {
                r: 0.55,
                g: 0.65,
                b: 0.8,
                a: 1.0,
            },
        );
        let px = target.read_rgba8(&gpu.device, &gpu.queue).expect("read");
        let path = dir.join(format!("{name}.png"));
        save_png(&path, &px);
        eprintln!("{}", path.display());
    }
}

/// Issues #450 and #271: the stables' carriage driver, walked onto his
/// bench, is drawn on the cart's floor through his whole enter clip (which
/// holds the pelvis 134 up by its end; drawn at the standard height he
/// stood 98 units in the air), and stays on it when the player takes the
/// passenger seat, whose package of his then greets from the same seat.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_carriage_driver_climbs_on_and_stays_when_the_player_does() {
    let Some(mut town) = Town::in_space(
        |_| RecordingScene::default(),
        "Tamriel",
        |world, _| stables_cart(world),
    ) else {
        return;
    };
    town.settle();
    town.read_ai();
    town.warm_up();
    let driver = town
        .ai
        .driver
        .ai
        .actors()
        .iter()
        .map(|a| a.reference)
        .find(|&r| edid(&town.world, r) == "WhiterunCarriageDriver")
        .expect("the carriage driver");
    // The stables' driver cart and passenger seat.
    let (cart, passenger) = (
        GlobalFormId::new(0, 0x0010_70f1),
        GlobalFormId::new(0, 0x0010_70f0),
    );
    let on_cart = |t: &Town<RecordingScene>| {
        let a = t.ai.driver.ai.actor(driver).expect("driver");
        a.using().is_some_and(|s| s.furniture == cart)
    };
    let mut off = town.ai.driver.ai.actor(driver).expect("driver").feet();
    let floor = off.z;
    off.x -= 250.0;
    town.ai.driver.ai.teleport(driver, off);
    let mut climbed = false;
    for _ in 0..(30.0 / DT) as usize {
        town.frame(true);
        let a = town.ai.driver.ai.actor(driver).expect("driver");
        let anim = town.ai.driver.animator(driver).expect("graph");
        let drawn = anim.placement().map_or(a.feet().z, |p| p.0.z);
        assert!((drawn - floor).abs() < 12.0, "drawn {} up", drawn - floor);
        climbed |= anim.busy() && on_cart(&town);
        if climbed && !anim.busy() {
            break;
        }
    }
    assert!(climbed && on_cart(&town), "he never climbed on");
    let entry = town.ai.driver.ai.furniture.get(passenger).expect("seat");
    let entry = entry.markers[0].entry;
    let me = GlobalFormId::new(0, 0x14);
    assert!(
        town.ai
            .driver
            .player_take_seat(me, passenger, entry)
            .is_some()
    );
    let before = running(&town, driver);
    for _ in 0..(15.0 / DT) as usize {
        town.frame(true);
        assert!(
            on_cart(&town),
            "he got off, running {:?}",
            running(&town, driver)
        );
    }
    // The test means nothing if he took no other package.
    assert_ne!(running(&town, driver), before);
}

fn quest(world: &World<'_>, name: &str) -> GlobalFormId {
    let mut quests = world.ids_with_signature(*b"QUST").into_iter();
    quests.find(|&q| edid(world, q) == name).expect("quest")
}

/// The `EDID` of the package `actor` runs.
fn running<S>(town: &Town<S>, actor: GlobalFormId) -> Option<String> {
    let a = town.ai.driver.ai.actor(actor)?;
    a.package().map(|p| p.edid.clone())
}

/// Quest aliases decide what the Jarl does at a new game: `MQ103` gives
/// him a place to hold, above the throne `DialogueWhiterun` gives him
/// (priority 81 against 30). With `MQ103` stopped he takes the throne.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_jarl_follows_the_quest_alias_of_higher_priority() {
    let Some(mut town) = Town::new(|_| RecordingScene::default()) else {
        return;
    };
    town.settle();
    let mq103 = quest(&town.world, "MQ103");
    let dialogue = quest(&town.world, "DialogueWhiterun");
    let cell = town
        .world
        .interior("WhiterunDragonsreach")
        .expect("cell")
        .id;
    let rt = town.host.runtime().expect("runtime");
    let jarl = rt.alias_ref(dialogue, 2).expect("filled");
    for (package, stop) in [
        ("MQ103BalgruufHoldPosition", false),
        ("WhiterunJarlSitThrone8x12", true),
    ] {
        if stop {
            town.host.runtime_mut().expect("runtime").stop_quest(mq103);
        }
        let t = Instant::now();
        while running(&town, jarl).as_deref() != Some(package) {
            assert!(
                t.elapsed() < Duration::from_secs(60),
                "the Jarl runs {:?}, not {package}",
                running(&town, jarl)
            );
            std::thread::sleep(Duration::from_millis(5));
            town.ai.update(LiveFrame {
                world: &town.world,
                host: Some(&mut town.host),
                scene: &mut town.scene,
                collision: None,
                here: Some(SpaceKey::Interior(cell)),
                cells: &[(cell, CellKey::Interior)],
                player: town.player,
                view: Vec3::ZERO,
                dt: DT,
                time: GameTime::from_days_since_start(8.5 / 24.0),
                ground_ready: &|_| true,
            });
        }
    }
}

/// Where the load door of the interior `cell` lets out into `space`.
fn outside_of(world: &World<'_>, data: &Path, cell: &str, space: &str) -> Vec3 {
    let setup = sky_game::setup::load_cell(data, None, None, cell).expect("load");
    let ws = world.worldspace_id(space).expect("worldspace");
    let link = setup
        .refs
        .iter()
        .filter_map(|r| r.teleport)
        .find(|l| {
            matches!(
                doors::destination(world, l.door, l.position),
                Some(Destination::Exterior { world, .. }) if world == ws
            )
        })
        .unwrap_or_else(|| panic!("no door from {cell} to {space}"));
    Vec3::from(link.position)
}

/// The Whiterun stables' carriage.
fn stables_cart(world: &World<'_>) -> Vec3 {
    let ws = world.worldspace_id("Tamriel").expect("Tamriel");
    let ext = world.exterior(ws, 4, -4).expect("cell").expect("(4, -4)");
    let cart = ext
        .scene
        .instances
        .iter()
        .find(|i| i.model.to_ascii_lowercase().contains("cartfurndriver01"))
        .expect("the stables' cart");
    Vec3::from(cart.transform.position)
}

/// How much of the pose of `who` is walking or running clips.
fn walking_weight<S>(town: &Town<S>, who: GlobalFormId) -> f32 {
    let Some(anim) = town.ai.driver.animator(who) else {
        return 0.0;
    };
    let gait = |path: String| {
        let file = path.rsplit(['/', '\\']).next().unwrap_or_default();
        let file = file.to_ascii_lowercase();
        ["walk", "run", "sprint", "trot"]
            .iter()
            .any(|g| file.contains(g))
    };
    anim.clips()
        .iter()
        .filter(|c| anim.project().animation_path(c.animation).is_some_and(gait))
        .map(|c| c.weight)
        .sum()
}

impl<S: SceneSink> Town<S> {
    /// Frames until the AI's graphs are loaded and its actors have set
    /// off (frames here run faster than the workers load).
    fn warm_up(&mut self) {
        for _ in 0..(30.0 / DT) as usize {
            self.frame(true);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Runs a minute; the actors whose pose was a walk or a run for five
    /// seconds in which they got nowhere.
    fn walkers_on_the_spot(&mut self) -> BTreeMap<GlobalFormId, String> {
        let window = (5.0 / DT) as usize;
        // Where each began to walk on the spot, and for how many frames.
        let mut since: BTreeMap<GlobalFormId, (Vec3, usize)> = BTreeMap::new();
        let mut found = BTreeMap::new();
        for _ in 0..(60.0 / DT) as usize {
            self.frame(true);
            let actors: Vec<(GlobalFormId, Vec3)> = self
                .ai
                .driver
                .ai
                .actors()
                .iter()
                .map(|a| (a.reference, a.feet()))
                .collect();
            for (who, feet) in actors {
                if walking_weight(self, who) < 0.5 {
                    since.remove(&who);
                    continue;
                }
                let (from, frames) = since.entry(who).or_insert((feet, 0));
                if from.distance(feet) > 16.0 {
                    (*from, *frames) = (feet, 0);
                }
                *frames += 1;
                if *frames == window {
                    let a = self.ai.driver.ai.actor(who).expect("actor");
                    let states = self.ai.driver.animator(who).map(|x| x.states());
                    found.insert(
                        who,
                        format!(
                            "{} at {feet:.0?}, {:?}, drive {:.1}, held {}, walked {:.0}, corner {:?}, {states:?}",
                            edid(&self.world, who),
                            a.activity(),
                            a.drive_speed(),
                            self.ai.driver.ai.is_held(who),
                            a.stats.walked,
                            a.next_corner()
                        ),
                    );
                }
            }
        }
        found
    }
}

/// Issue #346: the Whiterun stables' carriage horse, sat on its cart's
/// marker by its package, stands there; it does not walk on the spot.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_carriage_horse_stands_in_its_harness() {
    let Some(mut town) = Town::in_space(
        |_| RecordingScene::default(),
        "Tamriel",
        |world, _| stables_cart(world),
    ) else {
        return;
    };
    town.settle();
    town.read_ai();
    town.warm_up();
    let horse = town
        .ai
        .driver
        .ai
        .actors()
        .iter()
        .map(|a| a.reference)
        .find(|&r| edid(&town.world, r) == "WhiterunCarriageHorse")
        .expect("the carriage horse");
    let actor = |t: &Town<RecordingScene>| {
        let a = t.ai.driver.ai.actor(horse).expect("horse");
        (a.feet(), a.using())
    };
    let (at, seat) = actor(&town);
    assert!(seat.is_some(), "not on its cart's marker");
    for _ in 0..(60.0 / DT) as usize {
        town.frame(true);
        assert_eq!(actor(&town), (at, seat));
        let states = town.ai.driver.animator(horse).expect("animator").states();
        assert!(
            walking_weight(&town, horse) < 0.01 && states.iter().any(|s| s == "StandingState"),
            "{states:?}"
        );
    }
}

/// Issue #346: nobody around the stables, in Whiterun, Riverwood or
/// Windhelm is animated as walking while getting nowhere.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn nobody_walks_on_the_spot() {
    let Some(data) = data_dir() else {
        return;
    };
    for (cell, space) in [
        (None, "Tamriel"),
        (Some("WhiterunBanneredMare"), "WhiterunWorld"),
        (Some("RiverwoodSleepingGiantInn"), "Tamriel"),
        (Some("WindhelmCandlehearthHall"), "WindhelmWorld"),
    ] {
        let Some(mut town) = Town::in_space(
            |_| RecordingScene::default(),
            space,
            |world, _| match cell {
                Some(cell) => outside_of(world, &data, cell, space),
                None => stables_cart(world),
            },
        ) else {
            return;
        };
        town.settle();
        town.read_ai();
        town.warm_up();
        let found = town.walkers_on_the_spot();
        let actors = town.ai.driver.ai.actors();
        let animated = actors
            .iter()
            .filter(|a| town.ai.driver.animator(a.reference).is_some())
            .count();
        let cell = cell.unwrap_or("the stables");
        eprintln!(
            "outside {cell}: {} actors ({animated} animated), {} walking on the spot: {found:#?}",
            actors.len(),
            found.len()
        );
        assert!(animated > 0, "outside {cell}: no graph loaded");
        assert!(found.is_empty(), "outside {cell}: {found:#?}");
    }
}

/// Where a placed reference's record has it.
fn recorded(world: &World<'_>, id: GlobalFormId) -> Vec3 {
    let mut refs = sky_game::ai::RefCache::default();
    let mut host = sky_game::ai::GameHost {
        world,
        refs: &mut refs,
        runtime: None,
        ways: None,
        nav: None,
        owners: None,
    };
    sky_ai::AiHost::position_of(&mut host, id).expect("placed")
}

/// The master package asks about its own inputs: Fort Greymoor's
/// bandits, recorded side by side in the yard, each stand at the marker
/// it is linked to, outside or inside the fort; one without a link
/// stays with its sandbox.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn fort_greymoor_bandits_stand_at_their_patrol_markers() {
    let gid = |n| GlobalFormId::new(0, n);
    let Some(mut town) = Town::in_space(
        |_| RecordingScene::default(),
        "Tamriel",
        |world, _| recorded(world, gid(0x000E_5F72)),
    ) else {
        return;
    };
    town.settle();
    town.read_ai();
    town.warm_up();
    let at = town.position(gid(0x000E_5F72)).expect("outside");
    let marker = recorded(&town.world, gid(0x000E_5FAB));
    assert!(at.distance(marker) < 256.0, "{at} not at {marker}");
    let rt = town.host.runtime().expect("runtime");
    let cell = rt.parent_cell(gid(0x000E_5F78));
    assert_eq!(cell, Some(gid(0x0003_52C7)), "not inside FortGreymoor02");
    let mut sandboxing = 0;
    for a in town.ai.driver.ai.actors() {
        let master = a
            .package()
            .is_some_and(|p| p.edid == "DefaultMasterPackage");
        let linked = town
            .host
            .runtime()
            .and_then(|rt| rt.linked_reference(a.reference, None));
        if master && linked.is_none() {
            let choice = a.choice().map(|c| c.procedure.clone());
            assert_eq!(
                choice,
                Some(sky_ai::ProcedureKind::Sandbox),
                "{:?}",
                a.reference
            );
            sandboxing += 1;
        }
    }
    eprintln!("{sandboxing} without a link sandbox");
}

/// The giant 00033F9F walks its patrol: to the marker 00033FA0 it is
/// linked to and on to 00033FA1.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_giant_walks_its_patrol() {
    let gid = |n| GlobalFormId::new(0, n);
    let giant = gid(0x0003_3F9F);
    let Some(mut town) = Town::in_space(
        |_| RecordingScene::default(),
        "Tamriel",
        |world, _| recorded(world, giant),
    ) else {
        return;
    };
    // Away from it, within the radius an actor of a default list walks in.
    town.player += Vec3::new(0.0, -3000.0, 400.0);
    town.settle();
    town.read_ai();
    let markers = [0x0003_3FA0, 0x0003_3FA1].map(|m| recorded(&town.world, gid(m)));
    let mut reached = 0;
    for _ in 0..(180.0 / DT) as usize {
        town.frame(true);
        let Some(at) = town.ai.driver.ai.actor(giant).map(sky_ai::AiActor::feet) else {
            continue;
        };
        if at.truncate().distance(markers[reached].truncate()) < 128.0 {
            reached += 1;
            if reached == markers.len() {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let a = town.ai.driver.ai.actor(giant);
    let choice = a.map(|a| (a.feet(), a.choice().cloned()));
    panic!("reached {reached} of {markers:?}: {choice:?}");
}

/// The master package's patrol starts at the nearest point: a warlock
/// recorded at a later point of its chain has that point for its place,
/// not the first one, 560 units away.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_patrol_that_starts_at_the_nearest_point_leaves_its_actor_there() {
    use sky_game::ai::{Places, RefCache, load_package};
    use sky_game::setup;
    let Some(data) = data_dir() else {
        return;
    };
    let setup = setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = &setup.world;
    let reference = GlobalFormId::new(0, 0x0001_F2F4);
    let feet = recorded(world, reference);
    let spec = sky_ai::ActorSpec {
        reference,
        packages: Vec::new(),
        feet,
        yaw: 0.0,
        editor_cell: world.reference_home_cell(reference),
        cell: world.reference_home_cell(reference),
        capsule: sky_physics::PlayerConfig::default(),
        modes: Default::default(),
    };
    let master = load_package(world, GlobalFormId::new(0, 0x0003_EAB9)).expect("master");
    let places = Places::of(world, &mut RefCache::default(), &spec, &master);
    let patrol = places
        .at(
            &master,
            Some(sky_ai::PackageLocation {
                place: sky_ai::Location::NearLinkedReference(None),
                radius: 0.0,
            }),
        )
        .expect("patrol place");
    let off = patrol.at.distance(feet);
    assert!(off < 64.0, "its place is {off} away");
}

/// One who follows somebody gone indoors stays outdoors: the coordinates
/// of an interior are no place in the worldspace. Virkmund follows Agni
/// about Morthal (`MorthalVirkmundFollowAgni8x4`) while her own day has her
/// in Falion's house.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_follower_of_one_gone_indoors_does_not_walk_off_after_her() {
    let virkmund = GlobalFormId(0x0001_AA6C);
    let at = Vec3::new(-38254.0, 66347.0, -13808.0);
    let Some(mut town) = Town::in_space(|_| RecordingScene::default(), "Tamriel", |_, _| at) else {
        return;
    };
    town.clock = SkyClock::new(11.2, TIME_SCALE);
    town.settle();
    let (x, y) = sky_world::grid_of(at.x, at.y);
    let cell = town.world.exterior_id(town.ws, x, y).expect("a cell");
    let rt = town.host.runtime_mut().expect("runtime");
    assert!(rt.set_reference_location(virkmund, at.to_array(), [0.0; 3], cell));
    town.read_ai();
    let mut farthest = 0.0f32;
    for _ in 0..(30.0 / DT) as usize {
        town.frame(true);
        let now = town.position(virkmund).expect("Virkmund");
        farthest = farthest.max(now.distance(at));
    }
    let run = town.ai.driver.ai.actor(virkmund).expect("run");
    let package = run.package().map(|p| p.edid.clone());
    assert_eq!(package.as_deref(), Some("MorthalVirkmundFollowAgni8x4"));
    assert!(farthest < 500.0, "he walked off: {farthest}");
}
