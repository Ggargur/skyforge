//! The vanilla lockpicking menu and the container menu in pickpocketing
//! mode. Needs SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::{
    ItemCard, ItemKind, ItemMenu, ItemMenuEvent, ItemMenuKind, LockInfo, LockpickingEvent,
    LockpickingMenu, Menu, MenuItem, PlayerInfo, UiAssets, UiKey, Value,
};
use sky_vfs::Vfs;

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    let assets = UiAssets::from_vfs(Arc::new(vfs));
    // An unoptimised build runs the menus' honest scripts past the
    // game's 50 ms limit (#145); a runaway one still stops.
    if cfg!(debug_assertions) {
        assets.set_script_time_limit(Duration::from_secs(1));
    }
    assets
}

fn load(path: &str) -> Menu {
    let null = Box::new(NullRenderer::new(ViewportDimensions {
        width: 1280,
        height: 720,
        scale_factor: 1.0,
    }));
    Menu::load(assets(), path, null, (1280, 720)).expect("menu")
}

fn text(m: &mut Menu, path: &str) -> String {
    match m.get(path) {
        Value::String(s) => s,
        other => panic!("{path}: {other:?}"),
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_lockpicking_menu_shows_the_lock_the_picks_and_the_skill() {
    let mut m = LockpickingMenu::new(load("interface/lockpickingmenu.swf"));
    m.open(&LockInfo {
        skill: 23,
        percent: 40.0,
        level: "Adept".into(),
        picks_left: 7,
    });
    for _ in 0..20 {
        m.update(Duration::from_millis(33));
    }
    let info = "_root.LockpickingMenu_mc.InfoRect_mc";
    let level = text(m.menu_mut(), &format!("{info}.LockLevelText.text"));
    let picks = text(m.menu_mut(), &format!("{info}.NumLockpicksText.text"));
    let skill = text(m.menu_mut(), &format!("{info}.SkillLevelCurrent.text"));
    eprintln!("{level:?} {picks:?} {skill:?}");
    assert!(level.ends_with(": Adept"), "{level:?}");
    assert!(!level.starts_with('$'), "translated: {level:?}");
    assert!(picks.contains('7'), "{picks:?}");
    assert!(skill.contains("23"), "{skill:?}");
    assert_eq!(
        m.menu_mut()
            .get("_root.LockpickingMenu_mc.BottomBar_mc._visible"),
        Value::Bool(true)
    );
    // A, D and the arrows are held; Tab leaves.
    m.key(UiKey::Letter('d'), true);
    assert!(m.turning());
    m.key(UiKey::Letter('d'), false);
    assert!(!m.turning());
    m.key(UiKey::Right, true);
    assert_eq!(m.arrow_turn(), 1.0);
    m.mouse_moved(12.0);
    assert_eq!(m.take_mouse(), 12.0);
    m.key(UiKey::Tab, true);
    assert_eq!(m.take_events(), [LockpickingEvent::Exit]);
    m.close();
    assert!(!m.is_open());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_container_menu_pickpockets_with_the_chance_and_without_take_all() {
    let mut m = ItemMenu::new(
        load(ItemMenuKind::Container.path()),
        ItemMenuKind::Container,
    );
    let card = |chance| ItemCard {
        value: 25,
        weight: 1.0,
        pickpocket_chance: Some(chance),
        ..Default::default()
    };
    let item = |id, name: &str, in_container, chance| MenuItem {
        id,
        name: name.into(),
        count: 1,
        kind: ItemKind::Misc,
        equipped: false,
        favorite: false,
        stealing: in_container,
        in_container,
        card: card(chance),
    };
    let items = [
        item(1, "Silver Ring", true, 45.0),
        item(2, "Coin Purse", true, 12.0),
        item(3, "Lockpick", false, 60.0),
    ];
    m.set_npc_mode(true);
    m.open("Brenuin", &items, &PlayerInfo::default());
    let run = |m: &mut ItemMenu, n| {
        for _ in 0..n {
            m.update(Duration::from_millis(16));
        }
    };
    let press = |m: &mut ItemMenu, k| {
        m.key(k, true);
        run(m, 2);
        m.key(k, false);
        run(m, 2);
    };
    run(&mut m, 40);
    assert!(m.npc_mode());
    let steal = "_root.Menu_mc.ItemCardFadeHolder_mc.StealTextInstance";
    let shown = m.menu_mut().get(&format!("{steal}._visible"));
    let chance = text(
        m.menu_mut(),
        &format!("{steal}.PercentTextInstance.htmlText"),
    );
    eprintln!("{shown:?} {chance:?}");
    assert_eq!(shown, Value::Bool(true));
    assert!(chance.contains("45%"), "{chance:?}");
    // #150: the percent is in `$EverywhereBoldFont`, which the container
    // menu does not import: it is laid out all the same (as Scaleform's
    // font library serves every movie), wider than "TO STEAL" alone.
    let width = |m: &mut ItemMenu, html: &str| {
        let field = format!("{steal}.PercentTextInstance");
        m.menu_mut()
            .set(&format!("{field}.htmlText"), Value::String(html.into()));
        match m.menu_mut().get(&format!("{field}.textWidth")) {
            Value::Number(w) => w,
            other => panic!("{other:?}"),
        }
    };
    let bold = width(
        &mut m,
        "<FONT FACE=\"$EverywhereBoldFont\" SIZE=\"30\">45%</FONT>",
    );
    let medium = width(
        &mut m,
        "<FONT FACE=\"$EverywhereMediumFont\" SIZE=\"30\">45%</FONT>",
    );
    eprintln!("45% is {bold} wide in bold, {medium} in medium");
    assert!(bold > 20.0, "the bold face has no glyphs: {bold}");
    m.menu_mut().set(
        &format!("{steal}.PercentTextInstance.htmlText"),
        Value::String(chance.clone()),
    );
    // R takes nothing all at once from a person; Enter takes one.
    press(&mut m, UiKey::Letter('r'));
    press(&mut m, UiKey::Enter);
    run(&mut m, 10);
    let events = m.take_events();
    eprintln!("{events:?}");
    assert!(!events.contains(&ItemMenuEvent::TakeAll), "{events:?}");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ItemMenuEvent::Take { id: 1, .. })),
        "{events:?}"
    );
}
