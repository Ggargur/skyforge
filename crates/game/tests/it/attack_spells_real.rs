//! A race attack's spell on whoever it hits, diseases and their cures;
//! never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it attack_spells_real:: -- --ignored --nocapture`

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use sky_runtime::magic::Cast;

use crate::combat_real::{DT, Fight, data_dir, fight_of, hardy};

/// A frostbite spider of Cronvangr Cave, the disease of wolves and the
/// potion that cures it.
const SPIDER: u32 = 0x02e07a;
const ROCKJOINT: u32 = 0x0b8782;
const CURE: u32 = 0x0ae723;

fn has(f: &Fight, source: u32) -> usize {
    let player = f.rt.player();
    let effects = f.rt.active_effects(player);
    effects
        .iter()
        .filter(|e| e.source == GlobalFormId::new(0, source))
        .count()
}

/// Puts the item `source` on the player `times` over.
fn put(f: &mut Fight, source: u32, times: usize) {
    let player = f.rt.player();
    let item = f
        .rt
        .magic_item(GlobalFormId::new(0, source))
        .expect("the item");
    for _ in 0..times {
        f.rt.apply_magic(Cast {
            item: &item,
            target: player,
            caster: Some(player),
            seconds: None,
            splash: false,
        });
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_spiders_bite_poisons_and_a_disease_is_caught_once_and_cured() {
    let Some(data) = data_dir() else { return };
    let mut f = fight_of(&data, None, Some(SPIDER));
    let (me, player) = (f.guard.reference, f.rt.player());
    let at = Vec3::from(f.guard.transform.position);
    let toward = (Vec3::from(f.bandit.transform.position) - at).normalize();
    f.player = at + toward.with_z(0.0).normalize() * 100.0;
    hardy(&mut f, me);
    hardy(&mut f, player);
    f.driver.combat.start(me, player);
    // `crSpider01PoisonBite`, the spell of every attack of its race.
    let mut poisoned = false;
    for _ in 0..(60.0 / DT) as usize {
        f.tick();
        poisoned |= has(&f, 0x0638b2) > 0;
        if poisoned {
            break;
        }
    }
    assert!(poisoned, "no bite poisoned");

    // Resist Disease 100: never caught.
    let resist = |f: &mut Fight, value: f32| {
        f.rt.vm_mut().call_method(
            ObjRef::new(form_handle(player), "Actor"),
            "SetActorValue",
            vec![Value::from("DiseaseResist"), Value::Float(value)],
        );
        f.rt.run_ops(100_000);
    };
    resist(&mut f, 100.0);
    put(&mut f, ROCKJOINT, 500);
    assert_eq!(has(&f, ROCKJOINT), 0);
    // Without it, caught once (a few hits in a hundred take), and it
    // stays through the conditions' rechecks.
    resist(&mut f, 0.0);
    // The message is the setting with the disease's name after it.
    let (names, _) = sky_game::names::Names::load(&f.setup.world, &f.setup.vfs, "english");
    let told = names.setting_texts(&f.setup.world, &["sContractedDisease"]);
    assert!(
        told[0].as_ref().is_some_and(|t| !t.contains("%s")),
        "{told:?}"
    );
    put(&mut f, ROCKJOINT, 2000);
    let caught = has(&f, ROCKJOINT);
    assert!(caught > 0);
    put(&mut f, ROCKJOINT, 2000);
    for _ in 0..(3.0 / DT) as usize {
        f.tick();
    }
    assert_eq!(has(&f, ROCKJOINT), caught);
    put(&mut f, CURE, 1);
    assert_eq!(has(&f, ROCKJOINT), 0);
}
