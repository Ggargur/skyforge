//! `UseWeapon` by order (issue #514), on the real data: the Thieves
//! Guild's practice at its targets and dummies.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it package_weapon_real:: -- --ignored --nocapture
//! ```

use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;

use crate::common::Headless;
use crate::common::real::{Place, start};

fn skyrim(id: u32) -> GlobalFormId {
    GlobalFormId::new(0, id)
}

const GUILD: &str = "RiftenThievesGuildHeadquarters";
const CYNRIC: u32 = 0x000D_4FDA;
/// `ThievesGuildTrainingArcheryCistern14x4`, its mark and its target.
const ARCHERY: u32 = 0x0010_3299;
const MARK: u32 = 0x0010_3293;
const TARGET: u32 = 0x0010_384A;
const THRYNN: u32 = 0x000D_4FDD;
/// `ThievesGuildTrainingMeleeRoom18x4` and its mark: three volleys.
const MELEE: u32 = 0x0010_3581;
const MELEE_MARK: u32 = 0x0010_329B;

/// `ObjectReference.MoveTo`.
fn move_to(r: &mut Headless, who: GlobalFormId, marker: GlobalFormId) {
    let rt = r.session.runtime_mut().expect("runtime");
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let args = vec![Value::Object(object(marker))];
    rt.vm_mut().call_method(object(who), "MoveTo", args);
    rt.run_ops(1_000_000);
}

/// Gives `who` the package over its own, whatever the hour.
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

/// The practice arrows in the air or stuck.
fn arrows(r: &Headless) -> usize {
    let ai = r.session.ai().expect("ai");
    let flown = ai.driver.combat.arrows();
    flown.iter().filter(|a| a.order.is_some()).count()
}

fn drawn(r: &Headless, who: GlobalFormId) -> bool {
    let ai = r.session.ai().expect("ai");
    ai.driver.combat.fighter(who).is_some_and(|f| f.drawn)
}

fn states(r: &Headless, who: GlobalFormId) -> Vec<String> {
    let ai = r.session.ai().expect("ai");
    ai.driver.animator(who).expect("a graph").states()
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

/// Cynric shoots at his target again and again and his arrows stay by it;
/// with the player before him he waits; a quickload over it, and he takes
/// the bow out again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn cynric_shoots_at_his_target_and_holds_for_one_in_the_way() {
    let Some(mut r) = start(Place::Cell(GUILD), |_| {}) else {
        return;
    };
    let cynric = skyrim(CYNRIC);
    move_to(&mut r, cynric, skyrim(MARK));
    r.wait(120);
    order(&mut r, cynric, ARCHERY);
    r.until("the first arrow", 40, |s, _| {
        s.ai()
            .is_some_and(|ai| !ai.driver.combat.arrows().is_empty())
    });
    assert!(drawn(&r, cynric));
    let rt = r.session.runtime().expect("runtime");
    let target = glam::Vec3::from(rt.position(skyrim(TARGET)).expect("the target"));
    r.wait(120);
    let ai = r.session.ai().expect("ai");
    let flown = ai.driver.combat.arrows();
    let first = flown.first().expect("still there");
    assert!(first.order.is_some_and(|o| o.harmless));
    assert_eq!(first.raw, 0.0);
    let off = first.position.distance(target);
    assert!(off < 200.0, "stuck {off} from the target");
    r.until("more arrows", 30, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.driver.combat.arrows().len() >= 3)
    });
    assert_peace(&r, &[cynric]);

    // The player stands at what he shoots at, in the line of it.
    move_to(&mut r, skyrim(0x14), skyrim(TARGET));
    r.wait(120);
    let before = arrows(&r);
    r.wait(600);
    assert!(arrows(&r) <= before, "held");
    assert_peace(&r, &[cynric]);

    // Out of the way, over a save.
    move_to(&mut r, skyrim(0x14), skyrim(MARK - 1));
    r.quicksave();
    r.quickload();
    order(&mut r, cynric, ARCHERY);
    assert!(!drawn(&r, cynric), "the old draw is gone");
    r.until("shooting again", 40, |s, _| {
        s.ai()
            .is_some_and(|ai| !ai.driver.combat.arrows().is_empty())
    });
}

/// Thrynn swings at the dummy, three volleys, and puts his weapon away.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn thrynn_trains_at_the_dummy_and_is_done() {
    let Some(mut r) = start(Place::Cell(GUILD), |_| {}) else {
        return;
    };
    let thrynn = skyrim(THRYNN);
    move_to(&mut r, thrynn, skyrim(MELEE_MARK));
    r.wait(120);
    order(&mut r, thrynn, MELEE);
    r.until("the weapon out", 40, |s, _| {
        s.ai()
            .is_some_and(|ai| (ai.driver.combat.fighter(thrynn)).is_some_and(|f| f.drawn))
    });
    let mut seen = std::collections::BTreeSet::new();
    let mut frames = 0;
    while r
        .session
        .ai()
        .expect("ai")
        .driver
        .ai
        .act_pending(thrynn)
        .is_some()
    {
        r.wait(5);
        seen.extend(states(&r, thrynn));
        frames += 5;
        assert!(frames < 60 * 180, "never done: {seen:?}");
    }
    println!("{frames} frames, {seen:?}");
    assert!(
        seen.iter().any(|s| s.starts_with("AttackRight")),
        "{seen:?}"
    );
    r.wait(120);
    assert!(!drawn(&r, thrynn), "put away");
    assert_peace(&r, &[thrynn]);
}
