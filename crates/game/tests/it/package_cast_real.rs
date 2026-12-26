//! `UseMagic` by order (issue #514), on the real data: the College's
//! practice at a marker and the temple's healing.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it package_cast_real:: -- --ignored --nocapture
//! ```

use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;

use crate::common::Headless;
use crate::common::real::{Place, start};

fn skyrim(id: u32) -> GlobalFormId {
    GlobalFormId::new(0, id)
}

const HALL: &str = "WinterholdCollegeHallofTheElements";
const ONMUND: u32 = 0x0001_C1A2;
/// Where his practice has him stand, and what it has him cast at.
const MARK: u32 = 0x0009_8B94;
const TARGET: u32 = 0x0009_8B98;
/// `WCollegeOnmundPracticeFlames12x4`, and the Flames it casts.
const FLAMES_PACKAGE: u32 = 0x0009_8B9B;
const FLAMES: u32 = 0x0001_2FCD;

/// `ObjectReference.MoveTo`.
fn move_to(r: &mut Headless, who: GlobalFormId, marker: GlobalFormId) {
    let rt = r.session.runtime_mut().expect("runtime");
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let args = vec![Value::Object(object(marker))];
    rt.vm_mut().call_method(object(who), "MoveTo", args);
    rt.run_ops(1_000_000);
}

/// Gives `who` the package over its own, whatever the hour and the dice
/// that pick among its practices say.
fn order(r: &mut Headless, who: GlobalFormId, package: u32) {
    let loaded = sky_game::ai::load_package(r.session.world(), skyrim(package));
    let mut package = loaded.expect("the package");
    package.conditions.clear();
    package.schedule.hour = -1;
    r.until("the actor run", 30, |s, _| {
        s.ai().is_some_and(|ai| ai.driver.ai.actor(who).is_some())
    });
    let ai = r.session.ai_mut().expect("ai");
    assert!(ai.driver.ai.set_alias_packages(who, vec![package]));
}

fn casting(r: &Headless, who: GlobalFormId) -> Option<GlobalFormId> {
    r.session.ai()?.driver.combat.casting(who)
}

fn in_state(r: &Headless, who: GlobalFormId, state: &str) -> bool {
    let ai = r.session.ai().expect("ai");
    let states = ai.driver.animator(who).expect("a graph").states();
    states.iter().any(|s| s == state)
}

/// No fight and nothing owed to the law.
fn assert_peace(r: &Headless, who: &[GlobalFormId]) {
    let ai = r.session.ai().expect("ai");
    for &id in who {
        assert_eq!(ai.driver.ai.combat(id), None, "{id:?}");
    }
    let rt = r.session.runtime().expect("runtime");
    let me = rt.player();
    assert_eq!(rt.actor_value_percentage(me, "health"), Some(1.0));
    assert!(!rt.was_assaulted(who[0]));
}

/// Onmund in the Hall of the Elements with his practice package.
fn onmund_at_practice() -> Option<(Headless, GlobalFormId)> {
    let mut r = start(Place::Cell(HALL), |_| {})?;
    let onmund = skyrim(ONMUND);
    move_to(&mut r, onmund, skyrim(MARK));
    r.until("Onmund in the hall", 30, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.ai.actor(onmund).is_some())
    });
    r.wait(120);
    order(&mut r, onmund, FLAMES_PACKAGE);
    Some((r, onmund))
}

/// The College's practice: Flames at the marker, again and again, though
/// Onmund's magicka stays; whoever steps into it stops it and takes it for
/// nothing.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn onmund_practises_at_his_mark_and_holds_for_one_in_the_way() {
    let Some((mut r, onmund)) = onmund_at_practice() else {
        return;
    };
    let rt = r.session.runtime().expect("runtime");
    let magicka = rt.actor_value(onmund, "magicka");
    r.until("the flames", 30, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.combat.casting(onmund) == Some(skyrim(FLAMES)))
    });
    r.wait(30);
    assert!(in_state(&r, onmund, "MagicCast_Standing"));
    r.until("the cool down", 10, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.combat.casting(onmund).is_none())
    });
    r.wait(30);
    assert!(!in_state(&r, onmund, "MagicCast_Standing"), "let go");
    r.until("the next cast", 15, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.combat.casting(onmund).is_some())
    });
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.actor_value(onmund, "magicka"), magicka, "not used up");
    assert_peace(&r, &[onmund]);

    // The player stands at the marker he casts at, in the line of it.
    move_to(&mut r, skyrim(0x14), skyrim(TARGET));
    r.until("he holds", 3, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.combat.casting(onmund).is_none())
    });
    for _ in 0..600 {
        r.wait(1);
        assert_eq!(casting(&r, onmund), None, "held");
    }
    assert_peace(&r, &[onmund]);
}

const JENSSEN: u32 = 0x000D_3E7A;
const SOLDIER: u32 = 0x000D_74F7;
/// `WhiterunTempleCastHealingSpellSoldier` and Healing Hands.
const HEAL_PACKAGE: u32 = 0x000D_7500;
const HEAL_OTHER: u32 = 0x0001_2FD2;

/// The temple's healer casts Healing Hands on the wounded soldier once,
/// which ends his package; a quicksave with the spell on its way, loaded
/// over the running game, has him cast it over again, once.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_temple_heals_its_soldier_once() {
    let Some(mut r) = start(Place::Cell("WhiterunTempleofKynareth"), |_| {}) else {
        return;
    };
    let (healer, soldier) = (skyrim(JENSSEN), skyrim(SOLDIER));
    r.wait(120);
    order(&mut r, healer, HEAL_PACKAGE);
    let casts = |r: &Headless| casting(r, healer) == Some(skyrim(HEAL_OTHER));
    r.until("the spell", 60, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.combat.casting(healer).is_some())
    });
    assert!(casts(&r));
    r.quicksave();
    r.wait(300);
    assert!(!casts(&r), "once");
    r.quickload();
    assert!(!casts(&r), "no cast in the save");
    order(&mut r, healer, HEAL_PACKAGE);
    r.until("the spell again", 60, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.combat.casting(healer).is_some())
    });
    let magicka = r
        .session
        .runtime()
        .and_then(|rt| rt.actor_value(healer, "magicka"));
    r.until("done", 30, |s, _| {
        let ai = s.ai().expect("ai");
        ai.driver.ai.act_pending(healer).is_none()
    });
    r.wait(60);
    assert!(!in_state(&r, healer, "MagicReady_Standing"), "hands down");
    for _ in 0..600 {
        r.wait(1);
        assert_eq!(casting(&r, healer), None, "once");
    }
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.actor_value(healer, "magicka"), magicka, "not used up");
    assert_peace(&r, &[soldier, healer]);
}

/// Mirabelle's casts at the barrier repeat by their template; a spell
/// given as a type (J'zargo's practice) is not done.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_repeating_template_repeats_and_a_spell_type_stands() {
    let Some(r) = start(Place::Cell(HALL), |_| {}) else {
        return;
    };
    let act = |id| {
        let p = sky_game::ai::load_package(r.session.world(), skyrim(id));
        p.expect("the package").act
    };
    let repeats = |id| match act(id).map(|a| a.deed) {
        Some(sky_ai::Deed::Cast(c)) => c.repeat,
        other => panic!("{other:?}"),
    };
    assert!(repeats(0x000F_E529));
    assert!(!repeats(FLAMES_PACKAGE));
    assert_eq!(act(0x0009_8B99), None);
}
