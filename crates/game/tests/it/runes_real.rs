//! Runes over the game's data; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it runes_real:: -- --ignored --nocapture`

use sky_game::player::Act;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::{Cast, HAND_RIGHT};

use super::common::Headless;
use super::common::real::{Place, start};

const FIRE_RUNE: u32 = 0x0005_DB90;

fn lying(r: &Headless) -> usize {
    r.session
        .ai()
        .expect("the AI")
        .driver
        .combat
        .runes()
        .count()
}

/// Fire Rune cast at the floor lies there, drawn by its `PROJ`'s model, and
/// comes back with the quicksave.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_fire_rune_lies_on_the_floor_and_is_kept_by_a_save() {
    let Some(mut r) = start(Place::Cell("QASmoke"), |c| c.fly = false) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    let rune = GlobalFormId::new(0, FIRE_RUNE);
    rt.add_spell(me, rune);
    rt.equip_spell(me, HAND_RIGHT, Some(rune));
    rt.set_actor_value(me, "Magicka", 1000.0);
    r.console("player.setangle x 60");
    for (act, frames) in [(Act::Ready, 90), (Act::Cast, 120), (Act::Release, 60)] {
        r.step(&Input {
            acts: vec![act],
            ..Input::default()
        });
        r.wait(frames);
    }
    assert_eq!(lying(&r), 1);
    let drawn = r.session.ai().expect("the AI").driver.combat.runes();
    let model = drawn.filter_map(|d| d.model).collect::<Vec<_>>();
    assert!(
        model[0].to_ascii_lowercase().contains("runefire"),
        "{model:?}"
    );
    r.quicksave();
    r.quickload();
    r.wait(60);
    assert_eq!(lying(&r), 1);
    // Loaded from another space too, as from the main menu.
    let hall = r.session.space();
    r.console("coc RiverwoodSleepingGiantInn");
    r.until("the inn", 180, |s, _| s.space() != hall && s.stands());
    assert_eq!(lying(&r), 0);
    r.quickload();
    r.wait(60);
    assert_eq!(lying(&r), 1);
}

/// Circle of Protection's effect (Spawn Hazard, `MGEF` archetype 40)
/// leaves its hazard where the caster stands.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_spawn_hazard_effect_leaves_its_hazard_at_the_caster() {
    let Some(mut r) = start(Place::Cell("QASmoke"), |c| c.fly = false) else {
        return;
    };
    r.wait(30);
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    // `CircleOfProtection`.
    let item = rt
        .magic_item(GlobalFormId::new(0, 0x0005_312D))
        .expect("the spell");
    rt.apply_magic(Cast {
        item: &item,
        target: me,
        caster: Some(me),
        seconds: None,
        splash: false,
    });
    r.wait(5);
    let feet = r.feet();
    let combat = &r.session.ai().expect("the AI").driver.combat;
    let hazard = combat.hazards().next().expect("a hazard");
    assert!(hazard.at.distance(feet) < 64.0, "{:?} {feet:?}", hazard.at);
}

/// A trap rune a cell has placed (`PGRE`) lies there, goes off under the
/// player and stays gone over a save.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_placed_rune_goes_off_once_and_stays_gone() {
    let Some(mut r) = start(Place::Cell("WarehouseTraps"), |c| c.fly = false) else {
        return;
    };
    r.wait(60);
    let before = lying(&r);
    assert!(before > 1, "no rune lies in the cell");
    let health = health(&r);
    r.console("player.moveto 73273");
    r.wait(60);
    let after = lying(&r);
    assert!(after < before, "{before} {after}");
    assert!(self::health(&r) < health, "the rune did no harm");
    assert!(sprung(&r, 0x0007_3273), "not the rune under the player");
    r.quicksave();
    r.quickload();
    r.wait(60);
    assert!(sprung(&r, 0x0007_3273), "a sprung rune came back");
    assert_eq!(lying(&r), after, "the others lie again");
}

/// A save made elsewhere, loaded beside placed runes: they stay behind.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_into_another_cell_leaves_the_placed_runes_behind() {
    let Some(mut r) = start(Place::Cell("QASmoke"), |c| c.fly = false) else {
        return;
    };
    r.wait(60);
    r.quicksave();
    r.console("coc WarehouseTraps");
    r.until("the placed runes", 60, |s, _| {
        let ai = s.ai().expect("the AI");
        ai.driver.combat.runes().count() > 0
    });
    r.quickload();
    r.wait(60);
    assert_eq!(lying(&r), 0);
}

fn sprung(r: &Headless, rune: u32) -> bool {
    let rt = r.session.runtime().expect("a runtime");
    rt.placed_rune(GlobalFormId::new(0, rune)).is_none()
}

fn health(r: &Headless) -> f32 {
    let rt = r.session.runtime().expect("a runtime");
    rt.actor_value(rt.player(), "Health").expect("health")
}
