//! The vanilla level-up and skills menus, and the HUD's skill-increase
//! notification. Needs SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::{
    Hud, LevelUpChoice, LevelUpMenu, Menu, StatsEvent, StatsMenu, StatsPerk, StatsPlayer,
    StatsSkill, UiAssets, UiKey, Value,
};
use sky_vfs::Vfs;

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    UiAssets::from_vfs(Arc::new(vfs))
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
fn the_level_up_menu_takes_the_players_choice() {
    let mut m = LevelUpMenu::new(load(sky_ui::level_up_menu::PATH));
    m.open();
    for _ in 0..10 {
        m.update(Duration::from_millis(33));
    }
    let prompt = text(m.menu_mut(), "_root.LevelUpMenu_mc.ItemTextField.text");
    eprintln!("{prompt:?}");
    assert!(!prompt.is_empty() && !prompt.starts_with('$'), "{prompt:?}");
    // Right of Health: Stamina. Enter presses it through the movie.
    m.key(UiKey::Right, true);
    m.key(UiKey::Right, false);
    assert_eq!(m.focused(), 2);
    m.key(UiKey::Enter, true);
    m.update(Duration::from_millis(33));
    assert_eq!(m.take_choices(), [LevelUpChoice::Stamina]);
    assert!(!m.is_open());
}

fn skills() -> Vec<StatsSkill> {
    sky_ui::stats_menu::RING
        .iter()
        .enumerate()
        .map(|(i, av)| StatsSkill {
            name: av.to_uppercase(),
            level: 15.0 + i as f32,
            progress: 0.25,
            description: format!("About {av}."),
            legendary: 0,
        })
        .collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_skills_menu_shows_the_ring_and_a_tree() {
    let mut m = StatsMenu::new(load(sky_ui::stats_menu::PATH));
    m.open(
        StatsPlayer {
            name: "Prisoner".into(),
            race: "Nord".into(),
            level: 3,
            progress: 0.4,
            perk_points: 2,
            health: (100.0, 120.0),
            magicka: (100.0, 100.0),
            stamina: (90.0, 110.0),
        },
        skills(),
    );
    for _ in 0..30 {
        m.update(Duration::from_millis(33));
    }
    // Faded in: the base clip is drawn.
    let alpha = m.menu_mut().get("_root.StatsMenuBaseInstance._alpha");
    assert!(matches!(alpha, Value::Number(a) if a > 90.0), "{alpha:?}");
    let log = m.menu_mut().take_log();
    assert!(!log.iter().any(|l| l.contains("Error")), "{log:?}");
    m.key(UiKey::Right, true);
    assert_eq!(m.skill(), "smithing");
    m.key(UiKey::Up, true);
    assert_eq!(m.take_events(), [StatsEvent::ShowTree("smithing")]);
    m.set_perks(vec![
        StatsPerk {
            node: 1,
            name: "Steel Smithing".into(),
            position: (0.0, 0.0),
            ranks: (1, 1),
            ..StatsPerk::default()
        },
        StatsPerk {
            node: 2,
            name: "Arcane Blacksmith".into(),
            position: (0.0, 2.0),
            open: true,
            parents: vec![0],
            ..StatsPerk::default()
        },
    ]);
    for _ in 0..10 {
        m.update(Duration::from_millis(33));
    }
    assert_eq!(m.selected().map(|p| p.node), Some(1));
    m.key(UiKey::Up, true);
    assert_eq!(m.selected().map(|p| p.node), Some(2));
    m.key(UiKey::Enter, true);
    assert_eq!(
        m.take_events(),
        [StatsEvent::TakePerk {
            skill: "smithing",
            node: 2
        }]
    );
    // The stars were drawn into the movie.
    assert_ne!(
        m.menu_mut()
            .get("_root.StatsMenuBaseInstance.SkyforgeConstellation"),
        Value::Undefined
    );
    m.key(UiKey::Escape, true);
    assert!(m.tree().is_none());
    m.key(UiKey::Escape, true);
    assert_eq!(m.take_events(), [StatsEvent::Closed]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_hud_shows_a_skill_increase_with_the_level_meter() {
    let mut hud = Hud::new(load("interface/hudmenu.swf"));
    hud.skill_increased("One-Handed increased to 16", 1, 0.9, 1.05);
    hud.pump();
    // The meter fills past the end of the level: once the animation is
    // done the movie shows the next level on it.
    let level = "_root.HUDMovieBaseInstance.QuestUpdateBaseInstance.LevelMeterBaseInstance.LevelTextBaseInstance.levelValue.text";
    let mut seen = Vec::new();
    for _ in 0..600 {
        hud.menu_mut().advance(Duration::from_millis(33));
        if let Value::String(t) = hud.menu_mut().get(level)
            && seen.last() != Some(&t)
        {
            seen.push(t);
        }
    }
    eprintln!("level shown: {seen:?}");
    assert!(seen.iter().any(|t| t.trim() == "2"), "{seen:?}");
}

/// A skill at 100 on the ring shows the movie's Legendary button, Space
/// asks to make it legendary, and the count the game sends shows on the
/// card; a skill below 100 shows the perk points and Space does nothing.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_skill_at_100_offers_to_become_legendary() {
    let mut m = StatsMenu::new(load(sky_ui::stats_menu::PATH));
    let mut sk = skills();
    sk[0].level = 100.0;
    sk[0].legendary = 2;
    m.open(
        StatsPlayer {
            perk_points: 3,
            ..Default::default()
        },
        sk,
    );
    for _ in 0..30 {
        m.update(Duration::from_millis(33));
    }
    let hint = |m: &mut StatsMenu| {
        m.menu_mut()
            .get("_root.StatsMenuBaseInstance.AddPerkTextInstance._currentframe")
    };
    // The first skill is at 100: the second frame is the Legendary one.
    assert_eq!(hint(&mut m), Value::Number(2.0));
    m.key(UiKey::Space, true);
    assert_eq!(m.take_events(), [StatsEvent::MakeLegendary("enchanting")]);
    // The next is not: the perk points, and Space does nothing.
    m.key(UiKey::Right, true);
    assert_eq!(hint(&mut m), Value::Number(1.0));
    let line = text(
        m.menu_mut(),
        "_root.StatsMenuBaseInstance.AddPerkTextInstance.AddPerkTextField.text",
    );
    assert!(line.contains('3'), "{line:?}");
    m.key(UiKey::Space, true);
    assert!(m.take_events().is_empty());
    // Back on it, with its tree: no button there.
    m.key(UiKey::Left, true);
    assert_eq!(hint(&mut m), Value::Number(2.0));
    m.key(UiKey::Up, true);
    assert_eq!(m.take_events(), [StatsEvent::ShowTree("enchanting")]);
    m.set_perks(vec![StatsPerk {
        node: 1,
        name: "Novice Alteration".into(),
        ranks: (0, 1),
        ..StatsPerk::default()
    }]);
    assert_eq!(hint(&mut m), Value::Number(1.0));
    m.key(UiKey::Space, true);
    assert!(m.take_events().is_empty());
}

/// A click on the sky: among a neighbour's stars it turns to it, among the
/// faced skill's it opens the tree; a drag and the bars do nothing.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_click_on_the_sky_faces_or_opens_a_skill() {
    let mut m = StatsMenu::new(load(sky_ui::stats_menu::PATH));
    m.open(StatsPlayer::default(), skills());
    for _ in 0..30 {
        m.update(Duration::from_millis(33));
    }
    let click = |m: &mut StatsMenu, x: f64, y: f64| {
        let (x, y) = (x * 1280.0, y * 720.0);
        m.mouse(sky_ui::UiMouse::Move { x, y });
        m.mouse(sky_ui::UiMouse::Down { x, y });
        m.mouse(sky_ui::UiMouse::Up { x, y });
    };
    // What the game's sky tells the menu with `faced` in the middle: the
    // stars of it and of its neighbours.
    let sky = |m: &mut StatsMenu| {
        let ring = sky_ui::stats_menu::RING.len();
        let mut places = vec![Vec::new(); ring];
        for (slot, x) in [(ring - 1, 0.28), (0, 0.5), (1, 0.72)] {
            places[(m.skill_index() + slot) % ring] = vec![Some((x, 0.4))];
        }
        m.set_sky_places(places);
    };
    for (x, skill) in [
        (0.72, "smithing"),
        (0.28, "enchanting"),
        (0.28, "alteration"),
    ] {
        sky(&mut m);
        click(&mut m, x, 0.4);
        assert_eq!(m.skill(), skill);
    }
    sky(&mut m);
    // Above the sky and under the names: nothing.
    click(&mut m, 0.72, 0.05);
    click(&mut m, 0.72, 0.85);
    assert_eq!(m.skill(), "alteration");
    assert!(m.take_events().is_empty());
    click(&mut m, 0.5, 0.4);
    assert_eq!(m.take_events(), [StatsEvent::ShowTree("alteration")]);
}
