//! Issue #140 on the real data, in the Bannered Mare (Whiterun): people
//! sit on its chairs and lean on its counter (the idle tree picks the
//! furniture animations), and walk up to the beds on its upper floor.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it mare_real:: -- --ignored --nocapture --test-threads 1
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec3};
use sky_ai::furniture::{MarkerUse, Seat, Side};
use sky_ai::procedure::Order;
use sky_ai::{AiConfig, GameTime};
use sky_game::adapt::{is_visible, model_matrix};
use sky_game::ai::{AiDriver, AiFrame, CellAi};
use sky_game::idles::{FurnitureAsk, IdleTree, project_behavior};
use sky_game::pelvis::PelvisHeights;
use sky_game::physics::{PhysicsSink, collision_layers, vfs_source};
use sky_game::player_exit::exit_spot;
use sky_game::player_furniture::{PlayerFurniture, PlayerSeat, Rise};
use sky_game::player_graph::{PlayerFrame, PlayerGraph};
use sky_game::setup::CellSetup;
use sky_game::sink::{RecordingScene, SceneSink};
use sky_hkx::AnimationContainer;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_records::{Furn, RecordView};
use sky_render::anim::{Layer, PoseScratch, Rig};
use sky_render::skin::Skeleton;
use sky_world::World;

const DT: f32 = 1.0 / 60.0;
/// The first plain chair of the Mare's ground floor (`CommonChair02`,
/// by the fire).
const CHAIR: u32 = 0x000C_8FC0;
/// The bar's counter lean markers (`CounterBarLeanMarker`).
const COUNTER: [u32; 2] = [0x0005_8E17, 0x0005_8E6C];
/// A bed upstairs (`CommonBed01`, in the room at the west end).
const UPSTAIRS_BED: u32 = 0x0006_16D1;

fn data_dir() -> Option<PathBuf> {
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
                format!("{id:?}")
            }
        })
        .and_then(Result::ok)
        .unwrap_or_else(|| format!("{id:?}"))
}

fn mare() -> Option<(CellSetup, CellAi)> {
    let data = data_dir()?;
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = Arc::clone(&setup.world);
    let scene = world.interior_cell(setup.interior.cell).expect("cell");
    let mut c = CellAi::read(
        &world,
        setup.interior.cell,
        &scene.actors,
        setup.physics.player(),
    );
    c.actors.retain(|a| !a.starts_dead);
    sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs)).fill(&world, &scene, &mut c);
    Some((setup, c))
}

/// The Mare's reference `local` (Skyrim.esm).
fn mare_ref(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

/// Every Mare furniture marker gets its animations from the idle tree:
/// chairs and benches sit, beds lie down, the bar's counter markers
/// (animation type "sit") lean on the counter, and the cooking spit is
/// turned.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_idle_tree_picks_the_mares_furniture_animations() {
    let Some((setup, c)) = mare() else { return };
    let world = &setup.world;
    let t = Instant::now();
    let tree = IdleTree::read(world);
    eprintln!("{} idles read in {:.2?}", tree.len(), t.elapsed());
    assert!(tree.len() > 3000);
    let project = c
        .actors
        .iter()
        .find_map(|a| a.project.clone())
        .expect("a human project");
    let behavior = project_behavior(&project);
    assert_eq!(behavior, "actors/character/behaviors/0_master.hkx");
    let scene = world.interior_cell(setup.interior.cell).expect("cell");
    let mut picked: BTreeMap<String, (String, String)> = BTreeMap::new();
    for f in &c.furniture {
        let Some(i) = scene.instances.iter().find(|i| i.reference == f.reference) else {
            continue;
        };
        let base = edid(world, i.base);
        for m in &f.markers {
            let ask = FurnitureAsk {
                actor_keywords: Vec::new(),
                actor: mare_ref(0x19DF0),
                furniture: f.reference,
                keywords: f.keywords.clone(),
                anim_type: m.kind.animation_type(),
                entry: m.side.bit(),
                child: false,
            };
            let events = tree
                .furniture_events(&behavior, &ask)
                .unwrap_or_else(|| panic!("{base}: no idle for {m:?}"));
            for e in [&events.0, &events.1] {
                assert!(project.event(e).is_some(), "{base}: {e} not in the graph");
            }
            eprintln!("{base} {:?} from {:?}: {events:?}", m.kind, m.side);
            let want = match base.as_str() {
                "CounterBarLeanMarker" => "IdleBarCounterEnter",
                "CraftingCookingFireSpit" => "IdleCookingSpitEnter",
                "WoodenBarStool" => "IdleStoolEnter",
                // A bench at a table, got onto from behind.
                "TestBardNordBench01" => "IdleTableEnter",
                b if b.contains("Bed") => "IdleBed",
                _ => "IdleChair",
            };
            assert!(events.0.starts_with(want), "{base}: {events:?}");
            picked.insert(format!("{base} {:?}", m.side), events);
        }
    }
    // `CommonChair02L` can only be got onto from the left.
    assert!(picked.contains_key("CommonChair02L Left"), "{picked:?}");
    assert!(
        !picked
            .keys()
            .any(|k| k.starts_with("CommonChair02L ") && !k.ends_with("Left"))
    );
}

/// Ticks `driver` `seconds` with no runtime.
fn run(
    driver: &mut AiDriver,
    world: &World<'_>,
    mut collision: Option<&mut CollisionWorld>,
    player: Vec3,
    seconds: f32,
    mut each: impl FnMut(&AiDriver, usize),
) {
    let ready = |_: Vec3| true;
    for k in 0..(seconds / DT) as usize {
        if let Some(c) = collision.as_deref_mut() {
            c.update(Duration::from_millis(2));
            c.set_focus(player);
            c.step();
        }
        driver.tick(AiFrame {
            world,
            runtime: None,
            collision: collision.as_deref_mut(),
            player,
            dt: DT,
            time: GameTime::from_days_since_start(10.0 / 24.0),
            ground_ready: &ready,
            ways: None,
        });
        each(driver, k);
    }
}

/// Where the pelvis of `who` is, posed by its graph's clips (in world
/// space), and the names of the states its graph is in.
fn pelvis(
    driver: &AiDriver,
    setup: &CellSetup,
    who: GlobalFormId,
    skeleton_nif: &str,
) -> (Vec3, Vec<String>) {
    let read = |p: &str| setup.vfs.read(p).ok().map(|b| b.to_vec());
    let anim = driver.animator(who).expect("animator");
    let project = anim.project();
    let nif = Skeleton::from_nif_bytes(&read(skeleton_nif).expect("skeleton nif")).expect("nif");
    let rig = Arc::new(
        AnimationContainer::parse(&read(&project.rig_path()).expect("rig")).expect("rig hkx"),
    );
    let clips: Vec<(Arc<AnimationContainer>, f32, f32)> = anim
        .clips()
        .iter()
        .map(|c| {
            let path = project.animation_path(c.animation).expect("clip path");
            let hkx = read(&path).unwrap_or_else(|| panic!("{path}"));
            (
                Arc::new(AnimationContainer::parse(&hkx).expect("clip")),
                c.time,
                c.weight,
            )
        })
        .collect();
    let first = Arc::clone(&clips.first().expect("a clip plays").0);
    let rig = Rig::new(&nif, rig, first, "pelvis").expect("rig binds");
    let layers: Vec<Layer<'_>> = clips
        .iter()
        .map(|(c, t, w)| Layer {
            clip: c,
            time: *t,
            weight: *w,
            raw_weight: *w,
            bones: None,
        })
        .collect();
    let mut world = Vec::new();
    rig.blend(&nif, &layers, &mut PoseScratch::default(), &mut world);
    let key = sky_game::adapt::actor_key(who);
    let m: Mat4 = driver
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

/// The model bounds of a `FURN`.
fn bounds(world: &World<'_>, base: GlobalFormId) -> (Vec3, Vec3) {
    world
        .with_record(base, |_, body| {
            let b = Furn::decode(body, false).ok()?.bounds?;
            Some((
                Vec3::from(b.min.map(f32::from)),
                Vec3::from(b.max.map(f32::from)),
            ))
        })
        .and_then(Result::ok)
        .flatten()
        .expect("FURN bounds")
}

/// Issue #140 (and #105 item 1): an actor put on a Mare chair ends with
/// its pelvis on the seat, inside the chair's bounds; Hulda put on the
/// bar's counter marker leans on the counter standing (she used to sit
/// on nothing behind it).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn actors_sit_on_the_chair_and_lean_on_the_counter() {
    let Some((setup, c)) = mare() else { return };
    let world = Arc::clone(&setup.world);
    let scene = world.interior_cell(setup.interior.cell).expect("cell");
    let hulda = c
        .actors
        .iter()
        .find(|a| edid(&world, a_base(&scene, a.spec.reference)) == "Hulda")
        .expect("Hulda");
    let who = hulda.spec.reference;
    let skeleton = hulda.recipe.as_ref().expect("recipe").skeleton.clone();
    let others: Vec<GlobalFormId> = c.actors.iter().map(|a| a.spec.reference).collect();
    let furniture = c.furniture.clone();
    let mut driver = AiDriver::new(AiConfig::default());
    driver.set_pelvis_heights(Some(PelvisHeights::from_vfs(Arc::clone(&setup.vfs))));
    driver.add_cell(c);
    for r in others.into_iter().filter(|r| *r != who) {
        driver.ai.hold(r, true);
    }
    let seat_of = |local: u32| Seat {
        furniture: mare_ref(local),
        marker: 0,
    };
    for (local, sit) in [(CHAIR, true), (COUNTER[1], false), (COUNTER[0], false)] {
        let seat = seat_of(local);
        let f = furniture
            .iter()
            .find(|f| f.reference == seat.furniture)
            .expect("furniture");
        let marker = f.markers[0];
        driver.ai.teleport(who, marker.entry);
        driver.ai.set_combat(who, Some(Order::Use(seat)));
        // Long enough for the enter clip to end.
        run(
            &mut driver,
            &world,
            None,
            setup.spawn.position,
            10.0,
            |_, _| {},
        );
        let a = driver.ai.actor(who).expect("actor");
        assert_eq!(a.using(), Some(seat));
        let (at, states) = pelvis(&driver, &setup, who, &skeleton);
        let i = scene
            .instances
            .iter()
            .find(|i| i.reference == seat.furniture)
            .expect("instance");
        let floor = i.transform.position[2];
        let (lo, hi) = bounds(&world, i.base);
        // The pelvis in the furniture's model space.
        let model = Mat4::from_translation(Vec3::from(i.transform.position))
            * Mat4::from_rotation_z(-i.transform.rotation[2]);
        let local_at = model.inverse().transform_point3(at);
        eprintln!(
            "{}: pelvis {:.1} above the floor, at {local_at:.1} in the model (bounds {lo} .. {hi}), states {states:?}",
            edid(&world, i.base),
            at.z - floor
        );
        if sit {
            let seat_z = floor + marker.height;
            assert!(
                (0.0..16.0).contains(&(at.z - seat_z)),
                "pelvis {:.1} above the seat",
                at.z - seat_z
            );
            for k in 0..2 {
                assert!(
                    (lo[k] - 4.0..=hi[k] + 4.0).contains(&local_at[k]),
                    "pelvis off the chair: {local_at} not in {lo} .. {hi}"
                );
            }
            assert!(
                states.iter().any(|s| s.to_lowercase().contains("chair")),
                "{states:?}"
            );
        } else {
            // Standing at the counter, not seated on nothing.
            assert!(
                at.z - floor > 55.0,
                "pelvis {:.1} above the floor",
                at.z - floor
            );
            assert!(states.iter().any(|s| s == "BarCounter_State"), "{states:?}");
        }
        // Let go: she gets up (her own package may take her back to the
        // counter, which must not leave her graph stuck in its exit).
        driver.ai.set_combat(who, None);
        let mut up = false;
        run(
            &mut driver,
            &world,
            None,
            setup.spawn.position,
            8.0,
            |d, _| {
                let an = d.animator(who).expect("animator");
                up |= an.pose().is_none() && !an.busy();
            },
        );
        assert!(up, "never got up");
        let an = driver.animator(who).expect("animator");
        if an.pose().is_some() {
            let last = an.states().last().cloned().unwrap_or_default();
            assert!(
                !last.contains("Exit"),
                "stuck getting up: {:?}",
                an.states()
            );
        }
    }
}

fn a_base(scene: &sky_world::CellScene, r: GlobalFormId) -> GlobalFormId {
    scene
        .actors
        .iter()
        .find(|a| a.reference == r)
        .map(|a| a.base)
        .expect("actor")
}

/// The Mare's collision, each reference under its id (so a door's can be
/// switched off), settled.
fn mare_collision(setup: &CellSetup) -> CollisionWorld {
    let world = &setup.world;
    let scene = world.interior_cell(setup.interior.cell).expect("cell");
    let mut collision = CollisionWorld::with_layers(
        vfs_source(Arc::clone(&setup.vfs)),
        4,
        collision_layers(world).unwrap_or_default(),
    );
    let refs = scene
        .instances
        .iter()
        .filter(|i| is_visible(&i.flags) && !i.is_marker() && !i.is_primitive())
        .map(|i| {
            (
                i.reference.0,
                sky_render::Instance::new(i.model.to_string(), model_matrix(&i.transform)),
            )
        })
        .collect();
    PhysicsSink {
        scene: &mut RecordingScene::default(),
        world: Some(&mut collision),
    }
    .add_references(refs);
    assert!(collision.settle(Duration::from_secs(60)));
    collision
}

/// Issue #140: the way from the bar to a bed upstairs exists (up the
/// stairs and through the closed door of its room), and Hulda, sent to
/// sleep in it, walks it with her capsule against the Mare's collision,
/// opens the door and lies down.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_actor_walks_upstairs_to_a_bed() {
    let Some((setup, c)) = mare() else { return };
    let world = Arc::clone(&setup.world);
    let scene = world.interior_cell(setup.interior.cell).expect("cell");
    assert!(!c.inner_doors.is_empty(), "the Mare's room doors");
    let hulda = c
        .actors
        .iter()
        .find(|a| edid(&world, a_base(&scene, a.spec.reference)) == "Hulda")
        .expect("Hulda");
    let who = hulda.spec.reference;
    let others: Vec<GlobalFormId> = c.actors.iter().map(|a| a.spec.reference).collect();
    let bed = Seat {
        furniture: mare_ref(UPSTAIRS_BED),
        marker: 0,
    };
    let entry = c
        .furniture
        .iter()
        .find(|f| f.reference == bed.furniture)
        .expect("the bed")
        .markers[0]
        .entry;
    let mut driver = AiDriver::new(AiConfig::default());
    driver.add_cell(c);
    // From the ground floor, by the bar.
    let start = Vec3::new(-100.0, -150.0, 64.0);
    let path = driver
        .nav
        .find_path(start, entry, sky_ai::navmesh::PathLimits::default())
        .expect("a way up");
    let top = path.points.iter().map(|p| p.z).fold(f32::MIN, f32::max);
    assert!(top > 300.0, "the way goes upstairs: {:?}", path.points);
    let mut collision = mare_collision(&setup);
    for r in others.into_iter().filter(|r| *r != who) {
        driver.ai.hold(r, true);
    }
    driver.ai.teleport(who, start);
    driver.ai.detour(who, Some(entry));
    let mut highest = f32::MIN;
    let mut arrived = None;
    let player = setup.spawn.position;
    for k in 0..(120.0 / DT) as usize {
        collision.update(Duration::from_millis(2));
        collision.set_focus(player);
        collision.step();
        let ready = |_: Vec3| true;
        driver.tick(AiFrame {
            world: &world,
            runtime: None,
            collision: Some(&mut collision),
            player,
            dt: DT,
            time: GameTime::from_days_since_start(10.0 / 24.0),
            ground_ready: &ready,
            ways: None,
        });
        let a = driver.ai.actor(who).expect("actor");
        highest = highest.max(a.feet().z);
        if k % 300 == 0 {
            eprintln!(
                "{:.0} s: at {:.0}, next {:.0?}",
                k as f32 * DT,
                a.feet(),
                a.next_corner()
            );
        }
        if a.feet().truncate().distance(entry.truncate()) < 48.0 && a.feet().z > entry.z - 32.0 {
            arrived = Some(k as f32 * DT);
            break;
        }
    }
    let a = driver.ai.actor(who).expect("actor");
    let t = arrived
        .unwrap_or_else(|| panic!("never got to the bed: at {} (highest {highest})", a.feet()));
    eprintln!("at the bed after {t:.0} s");
    // Through the room's door: an actor opened it.
    let opened: Vec<_> = scene
        .instances
        .iter()
        .filter(|i| &i.base_type.0 == b"DOOR" && driver.door_opened(i.reference))
        .map(|i| i.reference)
        .collect();
    eprintln!("doors opened: {opened:?}");
    assert!(!opened.is_empty(), "the room door was never opened");
    // And into the bed.
    driver.ai.detour(who, None);
    driver.ai.set_combat(who, Some(Order::Use(bed)));
    run(
        &mut driver,
        &world,
        Some(&mut collision),
        player,
        3.0,
        |_, _| {},
    );
    let a = driver.ai.actor(who).expect("actor");
    assert_eq!(a.using(), Some(bed));
}

/// The root goes where the clip the graph plays puts the body on the
/// marker (the carriage driver, whose clip holds the pelvis 134 up, sat
/// 100 units in the air when the root went by the chair clips' 34): on
/// every chair, bench, stool and bed of the Mare the drawn pelvis lands
/// within a hand's breadth of the marker (a sitter's pelvis rides 5 above
/// the seat, a sleeper's 16 above the mattress), the user's root on the
/// floor wherever the furniture's own clip carries the seat's height (the
/// bar stool's did not, and its user stood 15 units up, in the air).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_seat_and_bed_puts_the_pelvis_on_its_marker() {
    let Some((setup, c)) = mare() else { return };
    let world = Arc::clone(&setup.world);
    let scene = world.interior_cell(setup.interior.cell).expect("cell");
    let hulda = c
        .actors
        .iter()
        .find(|a| edid(&world, a_base(&scene, a.spec.reference)) == "Hulda")
        .expect("Hulda");
    let who = hulda.spec.reference;
    let skeleton = hulda.recipe.as_ref().expect("recipe").skeleton.clone();
    let others: Vec<GlobalFormId> = c.actors.iter().map(|a| a.spec.reference).collect();
    let furniture = c.furniture.clone();
    let mut driver = AiDriver::new(AiConfig::default());
    driver.set_pelvis_heights(Some(PelvisHeights::from_vfs(Arc::clone(&setup.vfs))));
    driver.add_cell(c);
    for r in others.into_iter().filter(|r| *r != who) {
        driver.ai.hold(r, true);
    }
    let mut seen = BTreeMap::new();
    for f in &furniture {
        let Some(i) = scene.instances.iter().find(|i| i.reference == f.reference) else {
            continue;
        };
        let model = i.model.to_ascii_lowercase();
        if !["chair", "bench", "bed", "stool"]
            .iter()
            .any(|k| model.contains(k))
        {
            continue;
        }
        for (k, m) in f.markers.iter().enumerate() {
            if !matches!(m.kind, MarkerUse::Sit | MarkerUse::Sleep) {
                continue;
            }
            // One of each model and use, and the first sides taken.
            if seen
                .insert((model.clone(), m.kind.animation_type()), ())
                .is_some()
            {
                continue;
            }
            let seat = Seat {
                furniture: f.reference,
                marker: k as u8,
            };
            driver.ai.teleport(who, m.entry);
            driver.ai.set_combat(who, Some(Order::Use(seat)));
            run(
                &mut driver,
                &world,
                None,
                setup.spawn.position,
                14.0,
                |_, _| {},
            );
            assert_eq!(driver.ai.actor(who).expect("actor").using(), Some(seat));
            let (at, states) = pelvis(&driver, &setup, who, &skeleton);
            let floor = i.transform.position[2];
            let above = at.z - (floor + m.height);
            let root = driver.ai.actor(who).expect("actor").feet().z - floor;
            eprintln!(
                "{model} {:?}: marker {:.1}, pelvis {above:.1} above it, root {root:.1} above the floor, states {states:?}",
                m.kind, m.height
            );
            let most = if m.kind == MarkerUse::Sleep {
                24.0
            } else {
                12.0
            };
            assert!(
                (-2.0..most).contains(&above),
                "{model}: pelvis {above:.1} above the marker"
            );
            // The clips of every one of these hold the seat at the marker:
            // nothing lifts the user off the floor.
            assert!(root.abs() < 2.0, "{model}: root {root:.1} above the floor");
            driver.ai.set_combat(who, None);
            run(
                &mut driver,
                &world,
                None,
                setup.spawn.position,
                8.0,
                |_, _| {},
            );
        }
    }
    assert!(seen.len() >= 4, "{:?}", seen.keys());
}

/// Issue #289: the player on every kind of seat and bed of the Mare has
/// its root on the floor (its seat follows the clip it plays, as the
/// actors' does; a bar stool's user floated 15 units), gets up held until
/// its exit clip ends, and ends where its capsule fits, off the marker.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_sits_on_the_seat_and_gets_up_free_of_it() {
    let Some((setup, mut c)) = mare() else { return };
    let world = Arc::clone(&setup.world);
    let scene = world.interior_cell(setup.interior.cell).expect("cell");
    let mut collision = mare_collision(&setup);
    // The queries see what was inserted from the first step on.
    collision.step();
    let project = sky_game::animation::vfs_projects(Arc::clone(&setup.vfs))(
        "meshes/actors/character/defaultmale.hkx",
    )
    .expect("the male project");
    // Every seat free: nobody else in the cell.
    c.actors.clear();
    let furniture = c.furniture.clone();
    let mut driver = AiDriver::new(AiConfig::default());
    driver.set_idles(Arc::new(IdleTree::read(&world)));
    driver.set_pelvis_heights(Some(PelvisHeights::from_vfs(Arc::clone(&setup.vfs))));
    driver.add_cell(c);
    let me = GlobalFormId::new(0, 0x14);
    let cfg = setup.physics.player();
    let mut seen = BTreeMap::new();
    let mut by_clip = 0;
    for f in &furniture {
        let Some(i) = scene.instances.iter().find(|i| i.reference == f.reference) else {
            continue;
        };
        let model = i.model.to_ascii_lowercase();
        if !["chair", "bench", "bed", "stool"]
            .iter()
            .any(|k| model.contains(k))
        {
            continue;
        }
        let kind = f.markers[0].kind;
        if !matches!(kind, MarkerUse::Sit | MarkerUse::Sleep)
            || seen.insert(model.clone(), ()).is_some()
        {
            continue;
        }
        driver.set_player_graph(Some(PlayerGraph::new(Arc::clone(&project))));
        let seat = driver
            .player_take_seat(me, f.reference, f.markers[0].at)
            .expect("a free marker");
        let mut state = PlayerFurniture {
            seated: Some(seat),
            ..PlayerFurniture::default()
        };
        let mut frame = PlayerFrame {
            grounded: true,
            yaw: seat.marker.yaw,
            feet: seat.marker.at - Vec3::X * 40.0,
            ..PlayerFrame::default()
        };
        driver.animate_player(&frame, DT, me);
        frame.pose = Some(seat.pose);
        let floor = seat.marker.entry.z;
        let mut marker = seat.marker;
        for _ in 0..(20.0 / DT) as usize {
            frame.feet = marker.at;
            driver.animate_player(&frame, DT, me);
            if let Some(m) = driver.player_hold_height(seat.seat, 1.0) {
                marker = m;
                state.seated = state.seated.map(|s| PlayerSeat { marker, ..s });
            }
            // Nor through the enter clip (issue #271: a bar stool's user
            // was drawn 15 up until it was over).
            if let Some((at, _)) = driver.player_graph().and_then(|g| g.placement()) {
                let up = at.z - floor;
                assert!(up < 2.0, "{model}: drawn {up:.1} up getting on");
            }
        }
        let root = marker.at.z - floor;
        assert!(root.abs() < 2.0, "{model}: root {root:.1} above the floor");
        state.stand_up(false).expect("seated");
        driver.player_leave_seat(me);
        frame.pose = None;
        let mut held = 0.0;
        let clip_end = loop {
            driver.animate_player(&frame, DT, me);
            match state.rise(driver.player_graph_mut()).expect("getting up") {
                Rise::Held(at, _) => frame.feet = at,
                Rise::Up { clip_end, .. } => break clip_end,
            }
            held += DT;
            assert!(held < 30.0, "{model}: never up");
        };
        let at = exit_spot(&collision, &cfg, sky_physics::PLAYER, &marker, clip_end);
        let off = at.truncate().distance(marker.at.truncate());
        eprintln!(
            "{model} {kind:?}: held {held:.2} s, clip end {clip_end:?}, stands {off:.0} units off, {:.1} above the floor",
            at.z - floor
        );
        assert!(held > 0.5, "{model}: held only {held} s");
        assert!(
            !collision.capsule_blocked(
                at + Vec3::Z * 8.0,
                cfg.radius,
                cfg.height,
                Some(sky_physics::PLAYER)
            ),
            "{model}: inside something at {at}"
        );
        assert!(
            collision.ground_below(at + Vec3::Z * 8.0, 16.0).is_some(),
            "{model}: no ground under {at}"
        );
        assert!(
            (15.0..200.0).contains(&off),
            "{model}: {off} off the marker"
        );
        if clip_end.is_some_and(|e| e.truncate().distance(at.truncate()) < 1.0) {
            by_clip += 1;
        }
    }
    assert!(seen.len() >= 4, "{:?}", seen.keys());
    // Most have room where their clip ends.
    assert!(by_clip * 2 > seen.len(), "{by_clip} of {}", seen.len());
}

/// Point 41 of issue #525: the enter clip begins beside the chair, as far
/// off the marker as its root motion travels: 63.5 units from the front,
/// 52 from a side, for both sexes.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_enter_clips_begin_beside_the_chair() {
    let Some((setup, mut c)) = mare() else { return };
    let world = Arc::clone(&setup.world);
    c.actors.clear();
    let furniture = c.furniture.clone();
    let mut driver = AiDriver::new(AiConfig::default());
    driver.set_idles(Arc::new(IdleTree::read(&world)));
    driver.add_cell(c);
    let me = GlobalFormId::new(0, 0x14);
    for sex in ["defaultmale", "defaultfemale"] {
        let project = sky_game::animation::vfs_projects(Arc::clone(&setup.vfs))(&format!(
            "meshes/actors/character/{sex}.hkx"
        ))
        .expect("the project");
        for (chair, side, travel) in [
            (CHAIR, Side::Front, 63.5),
            (0x000C_8FC3, Side::Left, 52.1),
            (0x000C_8FC3, Side::Right, 52.1),
        ] {
            let f = furniture
                .iter()
                .find(|f| f.reference == GlobalFormId(u64::from(chair)))
                .expect("the chair");
            driver.set_player_graph(Some(PlayerGraph::new(Arc::clone(&project))));
            let m = f.markers[0];
            let from = m.at + (m.entry_for(side) - m.at) * 2.0;
            let seat = driver
                .player_take_seat(me, f.reference, from)
                .expect("a free marker");
            assert_eq!(seat.pose.1, side);
            let mut frame = PlayerFrame {
                grounded: true,
                yaw: m.yaw,
                feet: from,
                ..PlayerFrame::default()
            };
            driver.animate_player(&frame, DT, me);
            frame.pose = Some(seat.pose);
            frame.feet = m.at;
            driver.animate_player(&frame, DT, me);
            let (at, _) = driver
                .player_graph()
                .and_then(|g| g.placement())
                .expect("placed by the enter");
            let off = at.truncate().distance(m.at.truncate());
            eprintln!("{sex} {side:?}: starts {off:.1} off");
            assert!((off - travel).abs() < 1.0, "{sex} {side:?}: {off}");
            driver.player_leave_seat(me);
        }
    }
}
