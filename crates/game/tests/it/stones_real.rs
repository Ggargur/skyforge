//! The perks the standing stones' effects lend; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it stones_real:: -- --ignored --nocapture`

use sky_loadorder::GlobalFormId;

use crate::common::real::{Place, start};

const STEED: u32 = 0x0e5f5e;
const STEED_PERK: u32 = 0x01bac9;
const LOVER: u32 = 0x0e5f5a;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_stones_perk_comes_and_goes_with_its_ability() {
    let Some(mut g) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    let s = &mut g.session;
    let id = |n| GlobalFormId::new(0, n);
    // A gain of one-handed experience, as a blow gives it.
    let learns = |s: &mut sky_game::session::Session<_>| {
        let rt = s.runtime_mut().expect("scripts");
        let (me, before) = (rt.player(), rt.skill_xp("onehanded"));
        rt.advance_skill(me, "onehanded", 1.0);
        rt.skill_xp("onehanded") - before
    };
    let plain = learns(s);
    assert!(plain > 0.0);
    s.console("player.addspell 000e5f5a");
    let loved = learns(s);
    assert!((loved / plain - 1.15).abs() < 0.01, "{plain} {loved}");

    // The next stone takes the last one's away: its script removes the
    // ability, as here.
    let rt = s.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.remove_spell(me, id(LOVER));
    assert!((learns(s) - plain).abs() < 1e-4);

    // The Mage Stone is for other skills, the Warrior Stone for this one.
    for (stone, factor) in [(0x0e5f47, 1.0), (0x0e5f4c, 1.2)] {
        let rt = s.runtime_mut().expect("scripts");
        assert!(rt.add_spell(me, id(stone)));
        let learned = learns(s);
        assert!((learned / plain - factor).abs() < 0.01, "{plain} {learned}");
        s.runtime_mut()
            .expect("scripts")
            .remove_spell(me, id(stone));
    }

    s.console("player.equipitem 00012e49");
    let weight = |s: &mut sky_game::session::Session<_>| {
        let mut catalog = sky_game::items::ItemCatalog::default();
        let world = s.world().clone();
        let rt = s.runtime().expect("scripts");
        sky_game::items::carried_weight(&mut catalog, &world, None, rt, rt.player())
    };
    let worn = weight(s);
    s.console("player.addspell 000e5f5e");
    let rt = s.runtime_mut().expect("scripts");
    assert!(rt.has_perk(me, id(STEED_PERK)));
    // The iron armor weighs 30, and nothing on the Steed's back.
    assert!((worn - weight(s) - 30.0).abs() < 1e-3);
    let rt = s.runtime_mut().expect("scripts");
    rt.remove_spell(me, id(STEED));
    assert!(!rt.has_perk(me, id(STEED_PERK)));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn peak_modifiers_of_other_keywords_add_and_armor_points_count() {
    let Some(mut g) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    let s = &mut g.session;
    let av = |s: &sky_game::session::Session<_>, name| {
        let rt = s.runtime().expect("scripts");
        rt.actor_value(rt.player(), name).unwrap_or(0.0)
    };
    let before = av(s, "damageresist");
    // Oakflesh under Stoneflesh (one keyword): the larger, 60; the Lord
    // Stone's 50 (a plain modifier) with it.
    s.console("player.addspell 0005ad5c");
    s.console("player.addspell 0005ad5d");
    s.console("player.addspell 000e5f58");
    let runtime = s.runtime_mut().expect("scripts");
    let me = runtime.player();
    for spell in [0x05ad5c, 0x05ad5d] {
        let item = runtime
            .magic_item(GlobalFormId::new(0, spell))
            .expect("the spell");
        runtime.apply_magic(sky_runtime::magic::Cast {
            item: &item,
            target: me,
            caster: Some(me),
            seconds: None,
            splash: false,
        });
    }
    assert_eq!(av(s, "damageresist") - before, 110.0);
    // The Atronach Stone and Dragonskin, no keyword: 100 (UESP
    // "Skyrim:Spell Absorption").
    s.console("player.addspell 000e5f51");
    assert_eq!(av(s, "absorbchance"), 50.0);
    let rt = s.runtime_mut().expect("scripts");
    let skin = rt
        .magic_item(GlobalFormId::new(0, 0x0aa022))
        .expect("Dragonskin");
    rt.apply_magic(sky_runtime::magic::Cast {
        item: &skin,
        target: me,
        caster: Some(me),
        seconds: None,
        splash: false,
    });
    assert_eq!(av(s, "absorbchance"), 100.0);
    // So a disease from someone else never takes.
    let rt = s.runtime_mut().expect("scripts");
    let rockjoint = rt
        .magic_item(GlobalFormId::new(0, 0x0b8782))
        .expect("Rockjoint");
    for _ in 0..500 {
        rt.apply_magic(sky_runtime::magic::Cast {
            item: &rockjoint,
            target: me,
            caster: None,
            seconds: None,
            splash: false,
        });
    }
    assert!(
        rt.active_effects(me)
            .iter()
            .all(|e| e.source != rockjoint.id)
    );
}
