//! Animals and giants mind who comes near, over the real data (#525):
//! the player at set distances from a giant, a wolf, a sabre cat and a
//! deer, each brought into Embershard Mine alone (no collision there, so
//! nothing hides the player). Needs `SKYRIM_DATA`.

use std::sync::Arc;

use glam::Vec3;
use sky_game::ai::CellAi;
use sky_game::combat::comer::Minding;
use sky_loadorder::GlobalFormId;

use crate::combat_real::{DT, Fight, data_dir, fight_of};

const GIANT: u32 = 0x0003_3F9F;
const WOLF: u32 = 0x0002_3C67;
const SABRE_CAT: u32 = 0x0007_7524;
const DEER: u32 = 0x0009_E18C;

/// The actor placed as `reference`, alone.
fn alone(reference: u32) -> Option<(Fight, GlobalFormId)> {
    let mut f = fight_of(&data_dir()?, None, Some(reference));
    f.driver.remove_actor(f.bandit.reference);
    let id = f.guard.reference;
    Some((f, id))
}

/// The actor placed as `reference` where the world has it, outdoors, with
/// its cell's navmesh: a flight needs room.
fn in_its_own_cell(reference: u32) -> Option<(Fight, GlobalFormId)> {
    let mut f = fight_of(&data_dir()?, None, None);
    f.driver.remove_actor(f.bandit.reference);
    f.driver.remove_actor(f.guard.reference);
    let id = GlobalFormId::new(0, reference);
    let world = Arc::clone(&f.setup.world);
    let cell = world.reference_cell(id).expect("its cell");
    let scene = world.interior_cell(cell).expect("cell");
    let actor = scene.actors.iter().find(|a| a.reference == id);
    let actor = std::slice::from_ref(actor.expect("placed"));
    let mut c = CellAi::read(&world, cell, actor, f.setup.physics.player());
    let assets = sky_game::live::AiAssets::from_vfs(Arc::clone(&f.setup.vfs));
    assets.fill(&world, &scene, &mut c);
    f.driver.add_cell(c);
    Some((f, id))
}

fn feet(f: &Fight, id: GlobalFormId) -> Vec3 {
    f.driver.ai.actor(id).expect("running").feet()
}

fn minding(f: &Fight, id: GlobalFormId) -> Minding {
    let fighter = f.driver.combat.fighter(id);
    fighter.map_or(Minding::Nothing, |x| x.minding())
}

/// The player `distance` from where `id` stands now, for `seconds`, or
/// until `done`; returns the states its graph went through.
fn stand(
    f: &mut Fight,
    id: GlobalFormId,
    distance: f32,
    seconds: f32,
    done: impl Fn(&Fight) -> bool,
) -> Vec<String> {
    // In front of it: an actor facing away does not see one who stands.
    let yaw = f.driver.ai.actor(id).expect("running").yaw();
    f.player = feet(f, id) + Vec3::new(yaw.cos(), yaw.sin(), 0.0) * distance;
    let mut states: Vec<String> = Vec::new();
    for _ in 0..(seconds / DT) as usize {
        f.tick();
        if let Some(a) = f.driver.animator(id) {
            for s in a.states() {
                if !states.contains(&s) {
                    states.push(s);
                }
            }
        }
        if done(f) {
            break;
        }
    }
    states
}

/// Warned within `warn`, attacked for staying within `warn_attack`.
fn warns_then_attacks(reference: u32, far: f32, warn: Option<f32>, threat: f32) {
    let Some((mut f, id)) = alone(reference) else {
        return;
    };
    let player = f.rt.player();
    let never = |_: &Fight| false;
    let idle = stand(&mut f, id, far, 3.0, never);
    assert_eq!(minding(&f, id), Minding::Nothing, "at {far}");
    assert_eq!(f.rt.combat_target(id), None);
    if let Some(d) = warn {
        let states = stand(&mut f, id, d, 8.0, never);
        eprintln!("idle {idle:?}\nwarning {states:?}");
        assert_eq!(minding(&f, id), Minding::Warning, "at {d}");
        assert_eq!(f.rt.combat_target(id), None, "a warning is no fight");
        assert!(states.iter().any(|s| s.to_lowercase().contains("warn")));
        let at = feet(&f, id);
        let to = f.player - at;
        let yaw = f.driver.ai.actor(id).expect("actor").yaw();
        let off = (to.y.atan2(to.x) - yaw).sin().abs();
        assert!(off < 0.2, "faces the one it warns: {off}");
        // The player is put `far` from it again each second: its own walk
        // home, out of the cell loaded here, takes it about meanwhile.
        let mut after = Vec::new();
        for _ in 0..8 {
            after = stand(&mut f, id, far, 1.0, never);
        }
        assert_eq!(minding(&f, id), Minding::Nothing, "left alone again");
        let now = f.driver.animator(id).expect("graph").states();
        assert!(
            !now.iter().any(|s| s.starts_with("Combat")),
            "{now:?} {after:?}"
        );
    }
    let start = f.hour;
    let states = stand(&mut f, id, threat, 12.0, |f| {
        f.rt.combat_target(id) == Some(player)
    });
    let waited = (f.hour - start) * 3600.0;
    eprintln!("threatened {waited:.1} s: {states:?}");
    assert_eq!(f.rt.combat_target(id), Some(player), "attacks in the end");
    assert!((4.5..7.0).contains(&waited), "after {waited} s");
    strikes(&mut f, id);
}

/// The fight that follows the warning is a real one: a blow lands.
fn strikes(f: &mut Fight, id: GlobalFormId) {
    // Within a few steps: the mine leaves no room for a long run.
    f.player = feet(f, id) + Vec3::X * 150.0;
    for _ in 0..(30.0 / DT) as usize {
        f.tick();
        if f.driver
            .combat
            .take_blows()
            .iter()
            .any(|b| b.attacker == id)
        {
            return;
        }
    }
    panic!("{id:?} never struck");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_giant_warns_and_then_attacks() {
    // `EncGiant01`: 1024, 750, 375.
    warns_then_attacks(GIANT, 1300.0, Some(900.0), 600.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_wolf_warns_and_then_attacks() {
    // `EncWolf`: no warn radius, 2000, 1500.
    warns_then_attacks(WOLF, 2400.0, None, 1800.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sabre_cat_warns_and_then_attacks() {
    // `EncSabreCat`: no warn radius, 2000, 1500.
    warns_then_attacks(SABRE_CAT, 2400.0, None, 1800.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_wolf_attacks_one_who_walks_up_to_it() {
    let Some((mut f, id)) = alone(WOLF) else {
        return;
    };
    let player = f.rt.player();
    stand(&mut f, id, 700.0, 1.0, |f| {
        f.rt.combat_target(id) == Some(player)
    });
    assert_eq!(f.rt.combat_target(id), Some(player));
    strikes(&mut f, id);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_deer_runs_from_one_who_comes_near() {
    let Some((mut f, id)) = in_its_own_cell(DEER) else {
        return;
    };
    let never = |_: &Fight| false;
    stand(&mut f, id, 1800.0, 2.0, never);
    assert_eq!(minding(&f, id), Minding::Nothing);
    let from = feet(&f, id);
    stand(&mut f, id, 600.0, 8.0, never);
    assert_eq!(minding(&f, id), Minding::Fleeing);
    assert_eq!(f.rt.combat_target(id), None);
    let ran = feet(&f, id);
    let away = |p: Vec3| p.distance(f.player);
    // It was 600 from the player, who stands still.
    assert!(away(ran) > 1500.0, "got to {} from {from}", away(ran));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_teammate_minds_nobody_and_a_load_starts_over() {
    let Some((mut f, id)) = alone(WOLF) else {
        return;
    };
    f.rt.set_player_teammate(id, true);
    stand(&mut f, id, 700.0, 8.0, |_| false);
    assert_eq!(minding(&f, id), Minding::Nothing);
    assert_eq!(f.rt.combat_target(id), None);
    f.rt.set_player_teammate(id, false);
    stand(&mut f, id, 1800.0, 2.0, |_| false);
    assert_eq!(minding(&f, id), Minding::Warning);
    f.driver.combat.loaded();
    assert_eq!(minding(&f, id), Minding::Nothing);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_warning_wolf_that_is_struck_fights_at_once() {
    let Some((mut f, id)) = alone(WOLF) else {
        return;
    };
    let player = f.rt.player();
    stand(&mut f, id, 1800.0, 2.0, |_| false);
    assert_eq!(minding(&f, id), Minding::Warning);
    assert_eq!(f.rt.combat_target(id), None);
    let to = feet(&f, id) - Vec3::X * 60.0;
    f.player = to;
    let hit = f.driver.player_attack(&mut f.rt, to, 0.0, false);
    assert_eq!(hit.expect("in reach").target, id);
    f.tick();
    assert_eq!(f.rt.combat_target(id), Some(player));
    assert_eq!(minding(&f, id), Minding::Nothing);
}
