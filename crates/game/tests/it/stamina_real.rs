//! Stamina with the game's records: `SKYRIM_DATA=... cargo test -p
//! sky-game --test it stamina_real:: -- --ignored --nocapture`

use sky_game::player::Act;
use sky_game::session::Input;

use crate::common::real::{Place, start};
use crate::common::{DT, Headless};
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

fn stamina(r: &Headless) -> f32 {
    let rt = r.session.runtime().expect("runtime");
    rt.actor_value(rt.player(), "Stamina").expect("stamina")
}

fn say(r: &mut Headless, line: &str) {
    r.session.console_checked(line).expect(line);
}

/// Seconds sprinting takes the player from full stamina to nothing.
fn sprint_out(r: &mut Headless) -> f32 {
    r.step(&Input::act(Act::Stop));
    for _ in 0..3600 {
        if stamina(r) >= 100.0 {
            break;
        }
        r.wait(1);
    }
    assert!(stamina(r) >= 100.0, "{}", stamina(r));
    r.step(&Input::act(Act::Sprint));
    let mut frames = 1;
    while stamina(r) > 0.0 && frames < 3600 {
        r.wait(1);
        frames += 1;
    }
    frames as f32 * DT
}

/// 100 stamina in clothes, in iron and in daedric armor, against 7 a
/// second and 2% more a unit of worn weight (UESP "Skyrim:Stamina"):
/// iron's cuirass, boots, gauntlets and helmet weigh 46, daedric's 81.
/// Out of it the sprint ends, and a save keeps a sprint's stamina.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sprint_lasts_as_the_armor_lets_it() {
    let Some(mut r) = start(Place::Grid("Tamriel", (4, -3)), |_| {}) else {
        return;
    };
    // Through trees and rocks: a sprint that gets nowhere costs nothing.
    say(&mut r, "tcl");
    let outfit = |r: &mut Headless, set: &str| {
        for part in ["Cuirass", "Boots", "Gauntlets", "Helmet"] {
            let item = format!("Armor{set}{part}");
            say(r, &format!("player.additem {item} 1"));
            say(r, &format!("player.equipitem {item}"));
        }
        r.wait(5);
    };
    let clothes = sprint_out(&mut r);
    // Held on, it neither sprints nor spends; it regenerates.
    r.wait(120);
    assert!(stamina(&r) > 5.0, "{}", stamina(&r));
    let was = stamina(&r);
    r.wait(30);
    assert!(stamina(&r) > was, "winded, the held key sprints no more");
    outfit(&mut r, "Iron");
    let iron = sprint_out(&mut r);
    outfit(&mut r, "Daedric");
    let daedric = sprint_out(&mut r);
    eprintln!("100 stamina: clothes {clothes:.2} s, iron {iron:.2} s, daedric {daedric:.2} s");
    let lasts = |weight: f32| 100.0 / (7.0 * (1.0 + 0.02 * weight));
    for (name, got, weight) in [("iron", iron, 46.0), ("daedric", daedric, 81.0)] {
        assert!((got - lasts(weight)).abs() < 0.3, "{name}: {got}");
    }
    // The clothes of the start weigh little.
    assert!(
        clothes > lasts(10.0) && clothes <= lasts(0.0) + 0.1,
        "{clothes}"
    );

    // Saved in a sprint, loaded over what came after.
    r.step(&Input::act(Act::Stop));
    r.wait(1800);
    r.step(&Input::act(Act::Sprint));
    r.wait(120);
    r.quicksave();
    let saved = stamina(&r);
    r.wait(120);
    assert!(stamina(&r) < saved - 10.0);
    r.quickload();
    assert!(
        (stamina(&r) - saved).abs() < 10.0,
        "{} {saved}",
        stamina(&r)
    );
}

/// A sprint held against a wall gets nowhere and costs nothing.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sprint_against_a_wall_costs_nothing() {
    let Some(mut r) = start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    r.step(&Input::act(Act::Sprint));
    r.wait(120);
    let began = stamina(&r);
    r.wait(180);
    let (from, full) = (r.feet(), stamina(&r));
    r.wait(60);
    assert!(began < 100.0, "it sprinted across the room: {began}");
    assert!(r.feet().distance(from) < 5.0, "{from} {}", r.feet());
    assert!(stamina(&r) >= full, "{} {full}", stamina(&r));
}

/// Worn weight slows a run: 3/23 % a unit (UESP "Skyrim:Transport"),
/// the player's and another's alike, and so does `SpeedMult`.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn armor_slows_a_run() {
    let Some(mut r) = start(Place::Grid("Tamriel", (4, -3)), |_| {}) else {
        return;
    };
    // Through trees and rocks, on the flat.
    say(&mut r, "tcl");
    r.step(&Input::act(Act::Forward));
    let mut runs = Vec::new();
    for set in ["", "Iron", "Daedric"] {
        if !set.is_empty() {
            for part in ["Cuirass", "Boots", "Gauntlets", "Helmet"] {
                let item = format!("Armor{set}{part}");
                say(&mut r, &format!("player.additem {item} 1"));
                say(&mut r, &format!("player.equipitem {item}"));
            }
        }
        runs.push(pace(&mut r).0);
    }
    eprintln!("runs {runs:?}");
    // 370 a second, less the armor's 46 and 81 units (and the clothes').
    let slowed = |weight: f32| 370.0 * (1.0 - weight * 3.0 / 23.0 / 100.0);
    assert!(runs[0] > slowed(10.0) && runs[0] <= 371.0, "{runs:?}");
    for (got, weight) in [(runs[1], 46.0), (runs[2], 81.0)] {
        assert!((got - slowed(weight)).abs() < 2.0, "{runs:?}");
    }
    say(&mut r, "player.setav speedmult 50");
    let (half, _) = pace(&mut r);
    assert!((half - runs[2] / 2.0).abs() < 2.0, "{half} {runs:?}");
}

/// Whether the player reels.
fn reels(r: &Headless) -> bool {
    r.session.player_staggered()
}

/// The player's own graph plays a stagger and ends it, in both views; it
/// swings, blocks, sprints and jumps to no effect meanwhile, and a load
/// ends one.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_staggers_in_both_views() {
    let Some(mut r) = start(Place::Grid("Tamriel", (4, -3)), |_| {}) else {
        return;
    };
    say(&mut r, "player.additem IronSword 1");
    say(&mut r, "player.equipitem IronSword");
    r.step(&Input::act(Act::Ready));
    r.wait(120);
    r.quicksave();
    for third in [false, true] {
        if third {
            r.step(&Input::act(Act::View));
            r.wait(60);
        }
        say(&mut r, "player.stagger");
        r.wait(2);
        assert!(reels(&r), "third {third}");
        let full = stamina(&r);
        r.step(&Input::act(Act::Power));
        r.step(&Input::act(Act::Block));
        r.wait(2);
        assert_eq!(stamina(&r), full, "no power attack");
        assert!(!r.session.player_blocks(), "no block");
        let mut frames = 4;
        while reels(&r) && frames < 600 {
            r.wait(1);
            frames += 1;
        }
        eprintln!("third {third}: {:.2} s", frames as f32 * DT);
        assert!((0.3..3.5).contains(&(frames as f32 * DT)), "{frames}");
        // And it fights again.
        r.wait(60);
        r.step(&Input::act(Act::Power));
        r.wait(2);
        assert!(stamina(&r) < full - 30.0, "{} {full}", stamina(&r));
        r.wait(1500);
    }
    // Staggered again while it reels: it still ends, and fights after.
    say(&mut r, "player.stagger");
    r.wait(30);
    say(&mut r, "player.stagger");
    r.wait(240);
    assert!(!reels(&r), "a second blow does not hold it for good");
    r.step(&Input::act(Act::Power));
    r.wait(2);
    assert!(stamina(&r) < 70.0, "{}", stamina(&r));
    r.wait(1500);
    // Raised block, staggered: it comes down, and a load ends the reel.
    r.step(&Input::act(Act::Block));
    r.wait(30);
    say(&mut r, "player.stagger");
    r.wait(2);
    assert!(reels(&r) && !r.session.player_blocks());
    r.quicksave();
    r.wait(2);
    r.quickload();
    r.wait(2);
    assert!(!reels(&r), "a load ends it");
    r.wait(120);
    r.step(&Input::act(Act::Power));
    r.wait(2);
    assert!(
        stamina(&r) < 70.0,
        "it fights after the load: {}",
        stamina(&r)
    );
}

/// The jump key does not lift a staggered player off the ground.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_staggered_player_does_not_jump() {
    let Some(mut r) = start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    r.wait(120);
    for staggered in [true, false] {
        assert!(r.session.player_grounded());
        if staggered {
            say(&mut r, "player.stagger");
        }
        r.tap(KeyCode::Space);
        let mut left = false;
        for _ in 0..20 {
            r.wait(1);
            left |= !r.session.player_grounded();
        }
        assert_eq!(left, !staggered);
        r.wait(120);
    }
}

/// Over a second, after half a second to get going: how far the player
/// went and what stamina it took.
fn pace(r: &mut Headless) -> (f32, f32) {
    r.wait(30);
    let (from, full) = (r.feet(), stamina(r));
    r.wait(60);
    let way = (r.feet() - from).truncate().length();
    (way / (60.0 * DT), full - stamina(r))
}

/// A raised guard slows the run (UESP "Skyrim:Block") and lets no sprint
/// start or go on, in either view. With a shield and the perk Shield
/// Charge one sprints behind it (the perk's description).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_raised_guard_stops_the_sprint() {
    let Some(mut r) = start(Place::Grid("Tamriel", (4, -3)), |_| {}) else {
        return;
    };
    for item in ["IronSword", "ArmorIronShield"] {
        say(&mut r, &format!("player.additem {item} 1"));
        say(&mut r, &format!("player.equipitem {item}"));
    }
    r.step(&Input::act(Act::Ready));
    r.wait(120);
    say(&mut r, "player.setangle z 180");
    r.wait(30);
    r.quicksave();
    let step = |r: &mut Headless, act| {
        r.step(&Input::act(act));
    };
    // Each run from the same spot, open ground ahead of it.
    let again = |r: &mut Headless| {
        step(r, Act::Unblock);
        step(r, Act::Stop);
        r.quickload();
        r.wait(60);
    };
    for first in [false, true] {
        again(&mut r);
        if first {
            step(&mut r, Act::View);
            r.wait(60);
        }
        step(&mut r, Act::Forward);
        let (run, _) = pace(&mut r);
        step(&mut r, Act::Sprint);
        let (sprint, paid) = pace(&mut r);
        assert!(
            run > 300.0 && sprint > run + 50.0 && paid > 5.0,
            "{run} {sprint}"
        );
        // Raised in the sprint: the guard's pace, nothing paid.
        step(&mut r, Act::Block);
        let (under, paid) = pace(&mut r);
        eprintln!("first {first}: run {run} sprint {sprint} guard {under} paid {paid}");
        assert!(under < run / 2.0 && paid <= 0.0, "{under} {paid}");
        // Held before the sprint key: none starts.
        again(&mut r);
        step(&mut r, Act::Block);
        step(&mut r, Act::Sprint);
        let (held, paid) = pace(&mut r);
        assert!(held < run / 2.0 && paid <= 0.0, "{held} {paid}");
        // Lowered with the key still held, it starts.
        step(&mut r, Act::Unblock);
        let (after, paid) = pace(&mut r);
        assert!(after > run + 50.0 && paid > 5.0, "{after} {paid}");
    }
    again(&mut r);
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.add_perk(rt.player(), GlobalFormId::new(0, 0x0005_8F6A)));
    step(&mut r, Act::Block);
    step(&mut r, Act::Sprint);
    let (charge, paid) = pace(&mut r);
    eprintln!("Shield Charge: {charge} paid {paid}");
    assert!(paid > 5.0, "{charge} {paid}");
    // With no shield up the perk changes nothing.
    again(&mut r);
    say(&mut r, "player.additem IronGreatsword 1");
    say(&mut r, "player.equipitem IronGreatsword");
    r.wait(120);
    step(&mut r, Act::Block);
    step(&mut r, Act::Sprint);
    let (two_handed, paid) = pace(&mut r);
    assert!(two_handed < 200.0 && paid <= 0.0, "{two_handed} {paid}");
}
