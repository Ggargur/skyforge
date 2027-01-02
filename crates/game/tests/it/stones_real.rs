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
