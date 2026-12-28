//! Stamina with the game's records: `SKYRIM_DATA=... cargo test -p
//! sky-game --test it stamina_real:: -- --ignored --nocapture`

use sky_game::player::Act;
use sky_game::session::Input;

use crate::common::real::{Place, start};
use crate::common::{DT, Headless};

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
    let Some(mut r) = start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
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
