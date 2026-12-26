//! The oil and lamps of Bleak Falls Barrow, the fire plates of Ustengrav
//! and the gas of Knifepoint Ridge. `SKYRIM_DATA=... cargo
//! test -p sky-game --test it oil_real:: -- --ignored --nocapture`.

use glam::Vec3;
use sky_game::combat::Difficulty;
use sky_game::player::Act;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::HAND_RIGHT;

use crate::traps_real::Walker;

const CELL: &str = "BleakFallsBarrow01";
const FLAMES: GlobalFormId = GlobalFormId(0x0001_2fcd);
const LONG_BOW: GlobalFormId = GlobalFormId(0x0003_b562);
const IRON_ARROW: GlobalFormId = GlobalFormId(0x0001_397d);
/// The pools of the corridor, and the lamp that hangs near its north end.
const POOLS: [u64; 5] = [
    0x0009_b0de,
    0x0009_b0df,
    0x0009_b0e0,
    0x0009_b0e3,
    0x0009_b0e6,
];
const LAMP: u64 = 0x0009_b0e1;
const LAMP_AT: Vec3 = Vec3::new(7289.4, -8192.3, -2383.8);

/// A pool of `BleakFallsBarrow02` and where it is.
const POOL_UNDER_FLOOR: (u64, Vec3) = (0x0009_b0e8, Vec3::new(4661.6, 17.0, -641.6));

fn stages(w: &Walker) -> Vec<i32> {
    let rt = w.r.session.runtime().expect("scripts");
    POOLS
        .iter()
        .map(|&p| rt.destruction_stage(GlobalFormId(p)))
        .collect()
}

/// The player with the draugr that walks here out of the way.
fn walker(start: Vec3) -> Option<Walker> {
    let mut w = Walker::cell(CELL, start, 270.0, 60, Difficulty::Adept)?;
    let rt = w.r.session.runtime_mut().expect("scripts");
    rt.set_disabled(GlobalFormId(0x0003_83f8), true);
    // What fire takes is not to heal away between two looks.
    let me = rt.player();
    rt.set_actor_value(me, "HealRate", 0.0);
    Some(w)
}

/// How many hazards stand.
fn fires(w: &Walker) -> usize {
    let ai = w.r.session.ai().expect("the ai");
    ai.driver.combat.hazards().count()
}

/// The stage of a pool that has burnt out.
const BURNT: i32 = 3;

/// Lights the row of pools with a second of Flames from its north end.
fn light_the_oil(w: &mut Walker) {
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.add_spell(me, FLAMES);
    assert!(rt.equip_spell(me, HAND_RIGHT, Some(FLAMES)));
    w.run(1.0);
    assert_eq!(stages(w), [-1; 5]);
    w.r.session.look(270f32.to_radians(), -0.5);
    w.r.step(&Input::act(Act::Cast));
    w.run(1.0);
    w.r.step(&Input::act(Act::Release));
    w.run(1.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn flames_light_the_oil_which_burns_who_stands_in_it() {
    let Some(mut w) = walker(Vec3::new(7320.0, -7930.0, -2540.0)) else {
        return;
    };
    light_the_oil(&mut w);
    // It runs along the whole row.
    assert!(stages(&w).iter().all(|&s| s >= 2), "{:?}", stages(&w));
    assert!(fires(&w) >= 5, "{}", fires(&w));
    // Into the fire of the nearest pool.
    w.r.session.look(270f32.to_radians(), 0.0);
    let before = w.health();
    w.walk(0.5);
    w.run(1.0);
    let burnt = before - w.health();
    eprintln!("burnt {burnt}");
    assert!(burnt > 10.0, "{burnt}");
    // The pools burn out, the fires with them.
    w.run(25.0);
    assert_eq!(stages(&w), [BURNT; 5]);
    assert_eq!(fires(&w), 0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_arrow_brings_the_lamp_down_on_the_oil() {
    let Some(mut w) = walker(Vec3::new(7320.0, -7850.0, -2540.0)) else {
        return;
    };
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.add_item(me, LONG_BOW, 1);
    rt.add_item(me, IRON_ARROW, 10);
    assert!(rt.set_equipped(me, LONG_BOW, true));
    assert!(rt.set_equipped(me, IRON_ARROW, true));
    w.run(1.0);
    let to = LAMP_AT - w.r.session.camera().position;
    w.r.session
        .look(to.y.atan2(to.x), (to.z / to.truncate().length()).atan());
    w.r.step(&Input::act(Act::Draw));
    w.run(2.0);
    w.r.step(&Input::act(Act::Loose));
    w.run(1.0);
    let lamp = |w: &Walker| {
        let rt = w.r.session.runtime().expect("scripts");
        rt.destruction_stage(GlobalFormId(LAMP))
    };
    assert_eq!(lamp(&w), 1, "shot");
    assert_eq!(stages(&w), [-1; 5], "not yet");
    w.run(5.0);
    assert_eq!(lamp(&w), 2, "broken");
    assert!(stages(&w).iter().all(|&s| s >= 2), "{:?}", stages(&w));
    assert!(fires(&w) >= 5, "{}", fires(&w));
}

/// A stream's way ends on the lamp's own collision.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn flames_set_the_lamp_off() {
    let Some(mut w) = walker(Vec3::new(7320.0, -8050.0, -2540.0)) else {
        return;
    };
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.add_spell(me, FLAMES);
    assert!(rt.equip_spell(me, HAND_RIGHT, Some(FLAMES)));
    w.run(1.0);
    let to = LAMP_AT - w.r.session.camera().position;
    w.r.session
        .look(to.y.atan2(to.x), (to.z / to.truncate().length()).atan());
    w.r.step(&Input::act(Act::Cast));
    w.run(1.0);
    w.r.step(&Input::act(Act::Release));
    let rt = w.r.session.runtime().expect("scripts");
    assert_eq!(rt.destruction_stage(GlobalFormId(LAMP)), 1);
}

/// The origin of this pool is 1.7 units under the floor's mesh: a
/// fireball's explosion on the floor lights it, and its fire stays on the
/// floor.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn oil_a_little_under_the_floor_burns_on_it() {
    let pool = POOL_UNDER_FLOOR;
    let fireball = GlobalFormId(0x0001_2eb5);
    let start = pool.1 + Vec3::new(30.0, 0.0, 12.0);
    let Some(mut w) = Walker::cell("BleakFallsBarrow02", start, 0.0, 60, Difficulty::Adept) else {
        return;
    };
    w.run(1.0);
    let rt = w.r.session.runtime_mut().expect("scripts");
    assert!(rt.place_at(fireball, rt.player(), 1).is_some());
    w.run(2.0);
    let rt = w.r.session.runtime().expect("scripts");
    assert!(rt.destruction_stage(GlobalFormId(pool.0)) >= 2);
    let ai = w.r.session.ai().expect("the ai");
    let fires: Vec<_> = ai.driver.combat.hazards().map(|h| h.at).collect();
    let near = |f: &&Vec3| f.distance(pool.1) < 10.0;
    assert!(fires.iter().any(|f| near(&f)), "{fires:?}");
}

/// Fires are not saved: a load over the burning oil ends them, and the
/// pools burn on to their end.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_ends_the_fires() {
    let Some(mut w) = walker(Vec3::new(7320.0, -7930.0, -2540.0)) else {
        return;
    };
    light_the_oil(&mut w);
    assert!(fires(&w) >= 5);
    w.save();
    w.r.quickload();
    w.run(1.0);
    assert_eq!(fires(&w), 0);
    w.run(30.0);
    assert_eq!(stages(&w), [BURNT; 5]);
}

/// The fire plates of Ustengrav place their flames (`PlaceAtMe` of a
/// hazard) under whoever steps on them.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_fire_plate_of_ustengrav_burns_who_stands_on_it() {
    let start = Vec3::new(3434.0, 700.0, -690.0);
    let Some(mut w) = Walker::cell("Ustengrav02", start, 270.0, 60, Difficulty::Adept) else {
        return;
    };
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.set_actor_value(me, "HealRate", 0.0);
    w.run(1.0);
    // The start is between two plates, which are down already.
    let before = w.health();
    w.walk(0.45);
    w.run(1.5);
    eprintln!("fires {}, burnt {}", fires(&w), before - w.health());
    assert!(fires(&w) >= 1);
    assert!(w.health() < before);
    // Off them all, the plates take their flames away again.
    w.walk_back(3.0);
    w.run(5.0);
    assert_eq!(fires(&w), 0);
}

/// The explosive gas of Knifepoint Ridge has no solid collision: Flames
/// meets it by its bounds and sets it off.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn flames_set_off_the_gas() {
    let start = Vec3::new(1185.0, 6946.0, 6600.0);
    let cell = "KnifepointRidge01";
    let Some(mut w) = Walker::cell(cell, start, 90.0, 60, Difficulty::Adept) else {
        return;
    };
    let gas = GlobalFormId(0x000a_6606);
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.add_spell(me, FLAMES);
    assert!(rt.equip_spell(me, HAND_RIGHT, Some(FLAMES)));
    w.run(1.0);
    let before = w.health();
    w.r.step(&Input::act(Act::Cast));
    w.run(1.0);
    w.r.step(&Input::act(Act::Release));
    w.run(2.0);
    let rt = w.r.session.runtime().expect("scripts");
    let stage = rt.destruction_stage(gas);
    eprintln!("gas at {stage}, burnt {}", before - w.health());
    assert!(stage >= 1, "{stage}");
}
