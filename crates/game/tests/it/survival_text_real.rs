//! Survival Mode's own text on a card: there while the mode runs, gone
//! without it. Needs SKYRIM_DATA.

use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::real::{self, Place};

/// `FoodWineAlto`.
const ALTO_WINE: u32 = 0x3133B;

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn alto_wines_card_says_its_hunger_only_in_survival_mode() {
    let cell = Place::Cell("WhiterunBanneredMare");
    let Some(mut r) = real::start(cell, |c| c.ui.on = true) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.add_item(me, GlobalFormId(ALTO_WINE.into()), 1);
    let esl = rt
        .world()
        .load_order()
        .index_of("ccqdrsse001-survivalmode.esl");
    let enabled = GlobalFormId::new(esl.expect("the plugin") as u32, 0x826);
    let mut card = |running: bool| {
        let rt = r.session.runtime_mut().expect("scripts");
        assert!(rt.set_global(enabled, f32::from(u8::from(running))));
        r.tap(KeyCode::KeyI);
        r.wait(30);
        r.tap(KeyCode::ArrowRight);
        r.wait(30);
        let text = r
            .session
            .ui_mut()
            .expect("ui")
            .item_menu(sky_ui::ItemMenuKind::Inventory)
            .expect("menu")
            .items()[0]
            .card
            .effects
            .clone();
        r.tap(KeyCode::Tab);
        r.until("the inventory gone", 10, |s, _| !s.world_paused());
        text
    };
    let without = card(false);
    let with = card(true);
    assert!(with.ends_with(" Restore 2 points of Hunger."), "{with}");
    assert_eq!(
        with.strip_suffix(" Restore 2 points of Hunger."),
        Some(without.as_str())
    );
}
