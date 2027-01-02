//! Failing tests for the findings of the bug hunt of 2027-01-02 that need
//! the game crate. Each one asserts what the player should see.

use std::sync::Arc;

use glam::{Mat4, Vec3};
use sky_game::combat::Phase;
use sky_game::physics::Rig;
use sky_game::player::Act;
use sky_game::session::Input;
use sky_game::sink::SceneSink;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_physics::{CollisionWorld, LayerMask, PlayerConfig};
use sky_runtime::form_handle;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};

use super::combat_real::{DT, data_dir, fight};
use super::common::Headless;
use super::common::real::{Place, start};

fn id(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn act(r: &mut Headless, act: Act, frames: usize) {
    r.step(&Input {
        acts: vec![act],
        ..Input::default()
    });
    r.wait(frames);
}

/// What the hands hold (weapon, spell), left then right.
fn hands(r: &mut Headless) -> [(Option<u32>, Option<u32>); 2] {
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    let weapons = rt.inventory(me).hands;
    [HAND_LEFT, HAND_RIGHT].map(|h| {
        let spell = rt.equipped_spell(me, h);
        (
            weapons[h].map(|f| f.local_id()),
            spell.map(|f| f.local_id()),
        )
    })
}

fn count(r: &mut Headless, item: u32) -> u32 {
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    rt.item_count(me, id(item))
}

/// K3: one press of the cast button reads one scroll.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn holding_a_concentration_scroll_does_not_eat_the_whole_stack() {
    const DETECT_LIFE_SCROLL: u32 = 0x0010_19AE;
    let Some(mut r) = start(Place::Cell("QASmoke"), |c| c.fly = false) else {
        return;
    };
    r.wait(120);
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    rt.add_item(me, id(DETECT_LIFE_SCROLL), 3);
    assert!(rt.equip_spell(me, HAND_RIGHT, Some(id(DETECT_LIFE_SCROLL))));
    r.wait(30);
    assert_eq!(count(&mut r, DETECT_LIFE_SCROLL), 3);
    act(&mut r, Act::Cast, 60);
    let held = count(&mut r, DETECT_LIFE_SCROLL);
    act(&mut r, Act::Release, 30);
    eprintln!("scrolls left after holding the button for a second: {held}");
    assert!(
        held < 3,
        "the scroll was never read: the trigger did not happen"
    );
    assert_eq!(held, 2, "one scroll for one cast");
}

/// A1: the Bound Sword spell comes back to the hand it was in.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn a_bound_bow_over_a_bound_sword_gives_the_sword_spell_back() {
    const BOUND_SWORD: u32 = 0x0002_11EB;
    const BOUND_BOW: u32 = 0x0002_11ED;
    const BOUND_BOW_WEAPON: u32 = 0x0005_8F60;
    const BOUND_SWORD_WEAPON: u32 = 0x0005_8F5F;
    /// Takes `spell` in `hand` and casts it with that hand's key.
    fn cast(r: &mut Headless, spell: u32, hand: usize) {
        let rt = r.session.runtime_mut().expect("a runtime");
        let me = rt.player();
        rt.set_actor_value(me, "Magicka", 1000.0);
        rt.add_spell(me, id(spell));
        assert!(rt.equip_spell(me, hand, Some(id(spell))));
        let (press, release) = if hand == HAND_LEFT {
            (Act::CastLeft, Act::ReleaseLeft)
        } else {
            (Act::Cast, Act::Release)
        };
        act(r, press, 90);
        act(r, release, 90);
    }
    let Some(mut r) = start(Place::Cell("QASmoke"), |c| c.fly = false) else {
        return;
    };
    r.wait(120);
    cast(&mut r, BOUND_SWORD, HAND_LEFT);
    assert_eq!(hands(&mut r)[HAND_LEFT], (Some(BOUND_SWORD_WEAPON), None));
    cast(&mut r, BOUND_BOW, HAND_RIGHT);
    r.wait(10);
    assert_eq!(hands(&mut r)[HAND_RIGHT], (Some(BOUND_BOW_WEAPON), None));
    act(&mut r, Act::Ready, 90);
    if count(&mut r, BOUND_BOW_WEAPON) > 0 {
        act(&mut r, Act::Ready, 90);
    }
    assert_eq!(count(&mut r, BOUND_BOW_WEAPON), 0, "the bow is put away");
    assert_eq!(
        hands(&mut r),
        [(None, Some(BOUND_SWORD)), (None, Some(BOUND_BOW))],
        "(weapon, spell), left then right"
    );
}

/// D3: the moths and other insects of Riverwood's bridge, in the morning.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn the_insects_by_the_riverwood_bridge_appear() {
    // The moths and butterflies of the spawners' lists.
    const CRITTERS: [u32; 5] = [0x2221E, 0x22219, 0xB97AF, 0xC2D3F, 0x2220C];
    let feet = Vec3::new(21700.0, -37500.0, 200.0);
    let script_log = std::env::temp_dir().join("hunt_0102_critters.log");
    let Some(mut r) = start(Place::Spot("Tamriel", feet), |c| {
        c.scripts = Some(sky_game::boot::GameLog::new(Some(&script_log)).expect("log"));
    }) else {
        return;
    };
    r.console("set gamehour to 10");
    r.console("fw 81a");
    r.wait(1800);
    let rt = r.session.runtime_mut().expect("a runtime");
    let snap = rt.snapshot();
    let made: Vec<GlobalFormId> = snap
        .refs
        .iter()
        .map(|s| s.id)
        .filter(|&i| {
            rt.base_of(i)
                .is_some_and(|b| b != id(0x2220C) && CRITTERS.map(id).contains(&b))
        })
        .collect();
    let seen = made.iter().filter(|&&i| !rt.is_disabled(i)).count();
    eprintln!("critters made: {}, of which enabled: {seen}", made.len());
    eprintln!("script log: {}", script_log.display());
    assert!(
        !made.is_empty(),
        "no spawner ran: the trigger did not happen"
    );
    assert!(seen > 0, "{} critters made, none ever appears", made.len());
}

/// M1: a foe that breaks and flees while its guard is up lowers it.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn a_foe_that_flees_while_blocking_lowers_its_guard() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.combat.start(guard, bandit);
    f.driver.combat.start(bandit, guard);
    let mut blocker = None;
    for _ in 0..(90.0 / DT) as usize {
        f.tick();
        blocker = [guard, bandit].into_iter().find(|&a| {
            let blocking = f.driver.combat.fighter(a).map(|x| x.phase) == Some(Phase::Blocking);
            let graph = f.driver.animator(a).and_then(|g| g.variable("iWantBlock"));
            blocking && graph == Some(1.0)
        });
        if blocker.is_some() {
            break;
        }
    }
    let blocker = blocker.expect("neither ever blocked: the trigger did not happen");
    // A coward now, and badly hurt, by no blow that would stagger it.
    let actor = || ObjRef::new(form_handle(blocker), "Actor");
    f.rt.set_actor_value(blocker, "Confidence", 1.0);
    let health = f.rt.actor_value(blocker, "Health").expect("health");
    f.rt.vm_mut().call_method(
        actor(),
        "DamageActorValue",
        vec![Value::from("Health"), Value::Float(health * 0.7)],
    );
    f.rt.run_ops(100_000);
    let mut fled = false;
    for _ in 0..(3.0 / DT) as usize {
        f.tick();
        fled = f.driver.combat.fighter(blocker).map(|x| x.phase) == Some(Phase::Fleeing);
        if fled {
            break;
        }
    }
    assert!(fled, "it did not flee: the trigger did not happen");
    for _ in 0..(3.0 / DT) as usize {
        f.tick();
    }
    let graph = f
        .driver
        .animator(blocker)
        .and_then(|g| g.variable("iWantBlock"));
    assert_eq!(graph, Some(0.0), "it runs away with its guard still up");
}

/// The last pose each ragdoll was drawn in: the bones' places.
#[derive(Default)]
struct Drawn(std::collections::HashMap<String, Vec<Vec3>>);

impl SceneSink for Drawn {
    fn add_instances(&mut self, _: Vec<sky_render::Instance>) {}
    fn retain_instances(&mut self, _: &mut dyn FnMut(&str, &Mat4) -> bool) {}
    fn add_terrain(&mut self, _: u64, _: sky_render::terrain::TerrainMesh) {}
    fn remove_terrain(&mut self, _: u64) {}
    fn add_water(&mut self, _: u64, _: sky_render::WaterPlane) {}
    fn remove_water(&mut self, _: u64) {}
    fn model_bounds(&self, _: &str) -> Option<sky_render::Aabb> {
        None
    }
    fn ray_hit(&self, _: &str, _: &Mat4, _: Vec3, _: Vec3) -> Option<f32> {
        None
    }
    fn surface_hit(&self, _: &str, _: &Mat4, _: Vec3, _: Vec3) -> Option<(f32, Vec3)> {
        None
    }
    fn has_triangles(&self, _: &str) -> bool {
        false
    }
    fn set_prefetch(&mut self, _: Vec<String>, _: Vec<String>) {}
    fn prefetch_pending(&self) -> usize {
        0
    }
    fn set_actor_recipe(&mut self, _: &str, _: &Arc<sky_render::ActorRecipe>) {}
    fn set_ragdoll(&mut self, key: &str, bones: Option<sky_render::BonePose>) {
        if let Some(pose) = bones {
            let places = pose.bones.iter().map(|b| b.w_axis.truncate()).collect();
            self.0.insert(key.to_owned(), places);
        }
    }
}

/// J1: a load that puts a resting body back where the save had it draws it
/// there. The steps of `apply_world`'s `restore_ragdolls` over a rig that
/// has drawn the body at rest.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn a_load_draws_the_corpse_where_the_save_has_it() {
    const CORPSE: u64 = 7;
    const SKELETON: &str = "meshes/actors/character/character assets/skeleton.nif";
    let Some(data) = data_dir() else { return };
    let vfs = sky_vfs::Vfs::builder()
        .archives([
            data.join("Skyrim - Meshes0.bsa"),
            data.join("Skyrim - Meshes1.bsa"),
        ])
        .build()
        .expect("vfs");
    let source: sky_physics::ModelSource = Arc::new(move |p: &str| {
        vfs.read(p)
            .map(|b| b.into_owned())
            .map_err(|e| format!("{p}: {e}"))
    });
    let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
    let floor = Mat4::from_translation(Vec3::new(0.0, 0.0, -10.0));
    world.add_static_reference(1, "primitive:box:2000,2000,10:1", floor);
    assert!(world.settle(std::time::Duration::from_secs(10)), "floor");
    let mut rig = Rig::new(world, PlayerConfig::default(), Vec3::new(1000.0, 0.0, 0.0));
    let bodies =
        rig.world
            .add_actor_ragdoll(CORPSE, SKELETON, Mat4::IDENTITY, &|_| None, Vec3::ZERO);
    assert!(bodies > 0, "no ragdoll from the skeleton");
    let mut drawn = Drawn::default();
    let settle = |rig: &mut Rig, drawn: &mut Drawn| {
        for i in 0..3000 {
            rig.world.step();
            rig.sync(drawn);
            if i > 30 && rig.world.ragdoll_asleep(CORPSE) {
                // Well past it: asleep to the solver, not only slow.
                for _ in 0..900 {
                    rig.world.step();
                    rig.sync(drawn);
                }
                return;
            }
        }
        panic!("the body never came to rest");
    };
    settle(&mut rig, &mut drawn);
    assert!(!drawn.0.is_empty(), "the body was never drawn");
    let saved_pose = drawn.0.clone();
    let saved = rig.world.ragdoll_states();
    assert!(saved[0].asleep, "the save has a sleeping body");
    rig.world.push_ragdoll(CORPSE, Vec3::X * 600.0);
    rig.world.step();
    rig.sync(&mut drawn);
    settle(&mut rig, &mut drawn);
    let (key, before) = saved_pose.iter().next().expect("a pose");
    let moved = drawn.0[key][0].distance(before[0]);
    assert!(moved > 20.0, "the push did not move it: {moved}");
    rig.world.restore_ragdolls(saved);
    eprintln!(
        "asleep after the restore: {}",
        rig.world.ragdoll_asleep(CORPSE)
    );
    for _ in 0..5 {
        rig.world.step();
        eprintln!("asleep after a step: {}", rig.world.ragdoll_asleep(CORPSE));
        rig.sync(&mut drawn);
    }
    let off = drawn.0[key][0].distance(before[0]);
    assert!(off < 2.0, "drawn {off} units from where the save has it");
}
