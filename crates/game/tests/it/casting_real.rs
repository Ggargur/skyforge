//! NPCs that cast, on the real data (issues #329, #516): the cast is the
//! graph's.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it casting_real:: -- --ignored --nocapture
//! ```

use sky_game::combat::Phase;

use crate::combat_real::{DT, data_dir, fight};

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bandit_mage_readies_charges_and_throws_firebolt_by_its_graph() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let me = f.rt.player();
    let bolt = f.rt.find_magic_item("Firebolt").expect("Firebolt").id;
    assert!(f.rt.add_spell(bandit, bolt));
    f.rt.set_actor_value(bandit, "Magicka", 500.0);
    f.rt.set_actor_value(me, "Health", 1000.0);
    // Too far for its sword: it casts.
    let feet = f.driver.ai.actor(bandit).expect("bandit").feet();
    f.player = feet + glam::Vec3::X * 700.0;
    f.driver.combat.start(bandit, me);
    let (mut readied, mut fired, mut spent) = (false, false, false);
    for _ in 0..(30.0 / DT) as usize {
        f.tick();
        let a = f.driver.animator(bandit).expect("graph");
        readied |= a.took("MRh_SpellAimedStart");
        fired |= a.raised("MRh_SpellFire_Event");
        if f.rt.actor_value(bandit, "Magicka").expect("magicka") < 500.0 {
            spent = true;
            assert!(fired, "the spell left before its graph let it go");
            break;
        }
    }
    assert!(readied && spent, "readied {readied}, cast {spent}");
    // Out of magicka it goes back to its sword, its hands at rest, and
    // the first blow is not lost to the equip: the foe is at its side.
    f.rt.set_actor_value(bandit, "Magicka", 0.0);
    f.player = f.driver.ai.actor(bandit).expect("bandit").feet() + glam::Vec3::X * 60.0;
    let (mut equipped, mut swung) = (false, false);
    for _ in 0..(12.0 / DT) as usize {
        f.tick();
        let phase = f.driver.combat.fighter(bandit).expect("fighting").phase;
        equipped |= phase == Phase::Drawing;
        if matches!(phase, Phase::Attacking { .. }) {
            swung = true;
            break;
        }
    }
    assert!(
        swung && equipped,
        "swung {swung}, after the equip {equipped}"
    );
    let a = f.driver.animator(bandit).expect("graph");
    assert_eq!(a.variable("bWantCastRight"), Some(0.0));
    assert_ne!(a.variable("iRightHandType"), Some(9.0));
}

/// By the records of its spells: a fight begins with what it conjures,
/// then its cloak, and only then what it throws.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_caster_conjures_and_cloaks_before_it_throws() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let me = f.rt.player();
    let spells = ["Firebolt", "ConjureFlameAtronach", "flameCloak"]
        .map(|s| f.rt.find_magic_item(s).expect(s).id);
    for s in spells {
        assert!(f.rt.add_spell(bandit, s));
    }
    f.rt.set_actor_value(bandit, "Magicka", 2000.0);
    f.rt.set_actor_value(me, "Health", 1000.0);
    let feet = f.driver.ai.actor(bandit).expect("bandit").feet();
    f.player = feet + glam::Vec3::X * 700.0;
    f.driver.combat.start(bandit, me);
    let mut cast = Vec::new();
    for _ in 0..(30.0 / DT) as usize {
        f.tick();
        if let Some(s) = f.driver.combat.casting(bandit)
            && cast.last() != Some(&s)
        {
            cast.push(s);
        }
        // What the host does: the creature comes to its side.
        for s in f.driver.combat.take_summons() {
            f.driver.combat.summoned(guard, s.caster, s.seconds);
        }
        if cast.len() >= 3 {
            break;
        }
    }
    let [bolt, atronach, cloak] = spells;
    assert_eq!(cast, [atronach, cloak, bolt]);
}

/// A caster raises the corpse its spell can raise, and lets one lie that
/// it cannot (too high a level, ash) for a spell that does something.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_necromancer_raises_a_corpse_once_and_then_throws() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    let me = f.rt.player();
    let spells = ["Firebolt", "RaiseZombie", "Revenant"].map(|s| f.rt.find_magic_item(s).expect(s));
    for s in &spells {
        assert!(f.rt.add_spell(bandit, s.id));
    }
    let [bolt, weak, strong] = spells;
    f.rt.set_actor_value(bandit, "Magicka", 5000.0);
    f.rt.set_actor_value(me, "Health", 5000.0);
    assert!(f.rt.kill_outright(guard, None));
    assert!(
        !f.rt.would_raise(&weak, bandit, guard),
        "level 6 at most, the guard is 20"
    );
    assert!(f.rt.would_raise(&strong, bandit, guard));
    let feet = f.driver.ai.actor(bandit).expect("bandit").feet();
    f.player = feet + glam::Vec3::X * 700.0;
    f.driver.combat.start(bandit, me);
    for _ in 0..(20.0 / DT) as usize {
        f.tick();
        if f.rt.raised_by(guard).is_some() {
            break;
        }
    }
    assert_eq!(f.rt.raised_by(guard), Some(bandit));
    // It falls to ash, and the bandit goes on with its bolts.
    f.rt.end_reanimation(guard);
    f.rt.vm_mut().call_method(
        sky_papyrus::ObjRef::new(sky_runtime::form_handle(guard), "Actor"),
        "AttachAshPile",
        vec![],
    );
    f.rt.run_ops(100_000);
    assert!(f.rt.is_dead(guard) && !f.rt.would_raise(&strong, bandit, guard));
    let mut threw = false;
    for _ in 0..(20.0 / DT) as usize {
        f.tick();
        if let Some(s) = f.driver.combat.casting(bandit) {
            assert_eq!(s, bolt.id, "nothing is cast at ash");
            threw = true;
        }
    }
    assert!(threw);
}

/// A staff holder casts by its graph: the staff by the staff's clips, and
/// a spell of its own with the left hand beside it (`casting` runs on the
/// clock, the spell leaving only when the graph lets it go).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_staff_holder_casts_its_staff_and_its_own_spell_by_the_graph() {
    let Some(data) = data_dir() else { return };
    let mut f = fight(&data);
    let (guard, bandit) = (f.guard.reference, f.bandit.reference);
    f.driver.remove_actor(guard);
    let me = f.rt.player();
    // The Staff of Fireballs.
    let staff = sky_loadorder::GlobalFormId::new(0, 0x0002_9B82);
    f.rt.add_item(bandit, staff, 1);
    sky_game::inventory::equip(&*f.setup.world, &mut f.rt, bandit, staff).expect("the staff");
    let gear = sky_game::inventory::gear_of(&*f.setup.world, &f.rt.inventory(bandit));
    f.driver.combat.set_gear(bandit, gear);
    f.rt.set_actor_value(bandit, "Magicka", 0.0);
    f.rt.set_actor_value(me, "Health", 5000.0);
    let feet = f.driver.ai.actor(bandit).expect("bandit").feet();
    f.player = feet + glam::Vec3::X * 700.0;
    f.driver.combat.start(bandit, me);
    let until = |f: &mut crate::combat_real::Fight, clip: &str| {
        let mut played = std::collections::BTreeSet::new();
        for _ in 0..(30.0 / DT) as usize {
            f.tick();
            let a = f.driver.animator(bandit).expect("graph");
            for c in a.clips() {
                let path = a.project().animation_path(c.animation).unwrap_or_default();
                let path = path.to_ascii_lowercase();
                if path.contains(clip) {
                    return;
                }
                played.insert(path);
            }
        }
        panic!("no {clip} in {played:#?}");
    };
    until(&mut f, "stfmagicright_release");
    // Costlier than what the staff casts, so it goes first.
    let bolt = f.rt.find_magic_item("Thunderbolt").expect("Thunderbolt").id;
    assert!(f.rt.add_spell(bandit, bolt));
    f.rt.set_actor_value(bandit, "Magicka", 5000.0);
    // The book of what it casts is made once a fight.
    f.driver.combat.forget(bandit);
    let gear = sky_game::inventory::gear_of(&*f.setup.world, &f.rt.inventory(bandit));
    f.driver.combat.set_gear(bandit, gear);
    f.driver.combat.start(bandit, me);
    until(&mut f, "mlh_release");
}
