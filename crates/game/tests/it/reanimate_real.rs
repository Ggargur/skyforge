//! Reanimation over the game's data: a corpse raised by the player's
//! spell fights for him, and dies again to ash.

use sky_game::player::Act;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::HAND_RIGHT;

use super::common::Headless;
use super::common::real::{Place, start};

const REANIMATE_CORPSE: u32 = 0x0006_5BD7;
const BANDIT: u32 = 0x0001_BCD8;

fn raised(r: &Headless, who: GlobalFormId) -> bool {
    r.session.ai().is_some_and(|a| {
        let list = a.driver.combat.summons();
        list.iter().any(|s| s.creature == who && s.raised)
    })
}

#[test]
#[ignore = "needs the game data"]
fn a_raised_corpse_serves_across_a_load_and_ends_as_ash() {
    let Some(mut r) = start(Place::Cell("QASmoke"), |c| c.fly = false) else {
        return;
    };
    r.wait(60);
    r.console("tgm");
    let feet = r.feet();
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    let bandit = rt
        .place_at(GlobalFormId::new(0, BANDIT), me, 1)
        .expect("placed");
    let at = feet + glam::Vec3::new(150.0, 0.0, 0.0);
    rt.set_reference_placement(bandit, at.to_array(), [0.0; 3]);
    r.wait(60);
    let rt = r.session.runtime_mut().expect("a runtime");
    rt.script_kill(bandit);
    // It falls and lies still.
    r.wait(240);
    let rt = r.session.runtime_mut().expect("a runtime");
    assert!(rt.is_dead(bandit));
    let lies = glam::Vec3::from(rt.position(bandit).expect("somewhere"));
    rt.set_actor_value(me, "Magicka", 1000.0);
    rt.add_spell(me, GlobalFormId::new(0, REANIMATE_CORPSE));
    let spell = Some(GlobalFormId::new(0, REANIMATE_CORPSE));
    assert!(rt.equip_spell(me, HAND_RIGHT, spell));
    r.face(lies + glam::Vec3::Z * 10.0);
    for act in [Act::Cast, Act::Release] {
        r.step(&Input {
            acts: vec![act],
            ..Input::default()
        });
        r.wait(90);
    }
    let rt = r.session.runtime_mut().expect("a runtime");
    assert!(!rt.is_dead(bandit), "raised");
    assert_eq!(rt.raised_by(bandit), Some(me));
    assert!(raised(&r, bandit), "a summon of the player");
    assert!(
        r.session
            .ai()
            .is_some_and(|a| a.driver.ai.actor(bandit).is_some())
    );

    r.quicksave();
    r.quickload();
    r.wait(60);
    let rt = r.session.runtime_mut().expect("a runtime");
    assert!(!rt.is_dead(bandit));
    assert!(raised(&r, bandit), "still his after the load");

    // Its minute is over.
    r.wait(60 * 65);
    let rt = r.session.runtime_mut().expect("a runtime");
    assert!(rt.is_dead(bandit), "dead again");
    assert!(rt.raised().is_empty() && !raised(&r, bandit));
    let bodies = r.session.runtime_mut().expect("a runtime").bodies();
    assert!(
        bodies.iter().any(|b| b.actor == bandit && b.pile.is_some()),
        "ash"
    );
}
