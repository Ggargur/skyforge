//! A creature's attacks go where its foe is, turn its body and stop at
//! the foe; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it creature_attacks_real:: -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::{Vec2, Vec3};
use sky_game::combat::Phase;

use crate::combat_real::{DT, Fight, data_dir, fight_of, hardy};

/// The giant of Bleakwind Basin, and a snow bear.
const GIANT: u32 = 0x033f9f;
const BEAR: u32 = 0x0d18fe;

const BACK: &str = "attackStart_BackAttack";

/// What one swing did: its attack, the foe's bearing as it began (degrees,
/// counter-clockwise), how far the body had turned once it was over, and
/// where the creature stood about its foe before and after.
#[derive(Debug)]
struct Swing {
    event: String,
    bearing: f32,
    turned: f32,
    before: Vec2,
    after: Vec2,
}

fn wrap(a: f32) -> f32 {
    let d = a.rem_euclid(TAU);
    if d > PI { d - TAU } else { d }
}

/// The creature `reference` fighting a player that stands still 150 units
/// from it, for `seconds`; while it waits to swing, the creature is kept
/// with its foe `off` degrees from its front (when given).
fn swings(reference: u32, seconds: f32, off: Option<f32>) -> Vec<Swing> {
    let Some(data) = data_dir() else {
        return Vec::new();
    };
    let mut f = fight_of(&data, None, Some(reference));
    let (me, player) = (f.guard.reference, f.rt.player());
    let at = Vec3::from(f.guard.transform.position);
    let toward = (Vec3::from(f.bandit.transform.position) - at).normalize();
    f.player = at + toward.with_z(0.0).normalize() * 150.0;
    hardy(&mut f, me);
    hardy(&mut f, player);
    f.driver.combat.start(me, player);
    let feet = |f: &Fight| f.driver.ai.actor(me).expect("the creature").feet();
    let yaw = |f: &Fight| f.driver.ai.actor(me).expect("the creature").yaw();
    let facing = |f: &Fight| {
        let to = f.player - feet(f);
        to.y.atan2(to.x)
    };
    let mut out: Vec<Swing> = Vec::new();
    let mut under_way: Option<(Swing, f32)> = None;
    for _ in 0..(seconds / DT) as usize {
        let ready = f.driver.combat.fighter(me).map(|x| x.phase) == Some(Phase::Ready);
        if ready && let Some(off) = off {
            let to = facing(&f);
            f.driver.ai.set_yaw(me, to - off.to_radians());
        }
        let (was, stood) = (yaw(&f), feet(&f));
        f.tick();
        let fighter = f.driver.combat.fighter(me).expect("fighting");
        let attacking = matches!(fighter.phase, Phase::Attacking { .. });
        match under_way.take() {
            None if attacking => {
                let to = f.player - stood;
                let swing = Swing {
                    event: fighter.attack_event().unwrap_or_default().to_owned(),
                    bearing: wrap(to.y.atan2(to.x) - was).to_degrees(),
                    turned: 0.0,
                    before: (stood - f.player).truncate(),
                    after: Vec2::ZERO,
                };
                under_way = Some((swing, was));
            }
            Some((mut swing, began)) if !attacking => {
                swing.turned = wrap(yaw(&f) - began).to_degrees();
                swing.after = (feet(&f) - f.player).truncate();
                out.push(swing);
            }
            other => under_way = other,
        }
    }
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for s in &out {
        *count.entry(&s.event).or_default() += 1;
    }
    eprintln!("{reference:06x} off {off:?}: {count:?}");
    out
}

/// A foe ahead never gets the back attack, and after a lunge the giant
/// stands on the same side of it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_giant_swings_at_the_foe_ahead_and_its_lunge_stops_there() {
    let all = swings(GIANT, 180.0, None);
    if data_dir().is_none() {
        return;
    }
    assert!(all.iter().all(|s| s.event != BACK), "{all:?}");
    let mut lunges = 0;
    for s in all.iter().filter(|s| s.event.contains("ForwardPower")) {
        lunges += 1;
        let across = s.before.angle_to(s.after).to_degrees();
        eprintln!(
            "lunge: {across:.0} degrees about the foe, {}",
            s.after.length()
        );
        assert!(across.abs() < 60.0, "{s:?}");
    }
    assert!(lunges > 0, "no power attack in {} swings", all.len());
}

/// A foe behind gets the back attack (or the stomp, all round), and the
/// back attack's clip turns the giant about.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_giant_swings_back_at_the_foe_behind_and_turns_about() {
    let all = swings(GIANT, 60.0, Some(180.0));
    if data_dir().is_none() {
        return;
    }
    let back: Vec<_> = all.iter().filter(|s| s.event == BACK).collect();
    assert!(!back.is_empty(), "{all:?}");
    assert!(
        all.iter()
            .all(|s| s.event == BACK || s.event.contains("Stomp") || s.bearing.abs() < 66.0),
        "{all:?}"
    );
    for s in back {
        eprintln!(
            "back attack: foe at {:.0}, turned {:.0}",
            s.bearing, s.turned
        );
        // The clip's root ends turned 221.5 degrees right of its start.
        assert!(wrap((s.turned - 138.5).to_radians()).abs() < 0.6, "{s:?}");
    }
}

/// Only the stomp (all round, a power attack) covers a foe just off the
/// giant's side: it turns to it instead of stomping each time.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_giant_does_not_stomp_each_time_its_foe_is_off_its_side() {
    let all = swings(GIANT, 30.0, Some(100.0));
    assert!(all.is_empty(), "{all:?}");
}

/// A foe at its side gets a bear's side attack, which turns it that way.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bear_swipes_to_the_side_and_turns_there() {
    for (side, event) in [
        (FRAC_PI_2, "attackStart_AttackLeft1"),
        (-FRAC_PI_2, "attackStart_AttackRight1"),
    ] {
        let off = side.to_degrees();
        let all = swings(BEAR, 30.0, Some(off));
        if data_dir().is_none() {
            return;
        }
        assert!(!all.is_empty(), "no swing at {off}");
        for s in &all {
            assert_eq!(s.event, event, "{all:?}");
            eprintln!("{event}: turned {:.0}", s.turned);
            assert!((s.turned - off).abs() < 20.0, "{s:?}");
        }
    }
}
