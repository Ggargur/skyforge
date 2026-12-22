//! The favourites menu on the game's own `favoritesmenu.swf`: the list
//! with its marks and hotkeys, the keys and clicks, closing and opening
//! again; and the item menus' closing limits (#322). Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::{
    EquipMark, FavoriteEntry, ItemMenu, ItemMenuEvent, ItemMenuKind, Menu, PlayerInfo,
    ScriptBudget, UiAssets, UiKey, UiMouse, Value,
};
use sky_vfs::Vfs;

const LIST: &str = "_root.MenuHolder.Menu_mc.List_mc";
/// `sky_runtime::favorites::MAX_FAVORITES` (this crate does not depend on
/// it).
const MAX_FAVORITES: usize = 1024;

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    UiAssets::from_vfs(Arc::new(vfs))
}

struct Run {
    menu: ItemMenu,
    _gpu: sky_render::Gpu,
}

fn load(kind: ItemMenuKind) -> Run {
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    let ui = sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
    let (renderer, _) = ui.renderer((1280, 720)).expect("renderer");
    let movie = Menu::load(assets(), kind.path(), renderer, (1280, 720)).expect("menu");
    Run {
        menu: ItemMenu::new(movie, kind),
        _gpu: gpu,
    }
}

impl Run {
    fn run(&mut self, frames: usize) {
        for _ in 0..frames {
            self.menu.update(Duration::from_millis(16));
        }
    }

    fn press(&mut self, key: UiKey) {
        self.menu.key(key, true);
        self.run(2);
        self.menu.key(key, false);
        self.run(8);
    }

    fn text(&mut self, path: &str) -> String {
        match self.menu.menu_mut().get(path) {
            Value::String(s) => s,
            v => format!("{v:?}"),
        }
    }

    /// The names the list's clips show, the highlighted one being the
    /// middle one (`Entry3`).
    fn shown(&mut self) -> Vec<String> {
        let mut names = Vec::new();
        for i in 0..7 {
            let shown = self
                .menu
                .menu_mut()
                .get(&format!("{LIST}.Entry{i}._visible"));
            if shown == Value::Bool(true) {
                names.push(self.text(&format!("{LIST}.Entry{i}.textField.text")));
            }
        }
        names
    }

    fn highlighted(&mut self) -> String {
        self.text(&format!("{LIST}.Entry3.textField.text"))
    }
}

fn entry(id: u64, name: &str, mark: EquipMark, hotkey: Option<u8>) -> FavoriteEntry {
    FavoriteEntry {
        id,
        name: name.into(),
        mark,
        hotkey,
    }
}

fn entries() -> Vec<FavoriteEntry> {
    vec![
        entry(10, "Flames", EquipMark::Left, Some(0)),
        entry(20, "Iron Sword", EquipMark::Right, None),
        entry(30, "Potion of Healing (3)", EquipMark::None, Some(7)),
    ]
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_favourites_menu_lists_marks_and_takes_its_keys() {
    let mut r = load(ItemMenuKind::Favorites);
    r.menu.open_favorites(&entries());
    r.run(20);
    assert_eq!(
        r.shown(),
        ["1. Flames", "Iron Sword", "8. Potion of Healing (3)"]
    );
    assert_eq!(r.highlighted(), "1. Flames");
    let frame = |r: &mut Run, i: u32| {
        r.menu
            .menu_mut()
            .get(&format!("{LIST}.Entry{i}.EquipIcon._currentframe"))
    };
    // The movie's frames: equipped, left, right, both, none.
    assert_eq!(frame(&mut r, 3), Value::Number(2.0), "left");
    assert_eq!(frame(&mut r, 4), Value::Number(3.0), "right");
    assert_eq!(frame(&mut r, 5), Value::Number(5.0), "none");

    r.press(UiKey::Enter);
    r.menu.equip_left();
    r.press(UiKey::Down);
    r.press(UiKey::Letter('5'));
    r.press(UiKey::Letter('f'));
    assert_eq!(
        r.menu.take_events(),
        [
            ItemMenuEvent::FavoriteUse {
                id: 10,
                left: false
            },
            ItemMenuEvent::FavoriteUse { id: 10, left: true },
            ItemMenuEvent::Hotkey { id: 20, slot: 4 },
            ItemMenuEvent::Favorite { id: 20 },
        ]
    );
    // A click is the movie's own (the highlighted entry).
    let (x, y) = r
        .menu
        .menu_mut()
        .clip_center(&format!("{LIST}.Entry3"))
        .expect("the clip");
    r.menu.mouse(UiMouse::Move { x, y });
    r.menu.mouse(UiMouse::Down { x, y });
    r.menu.mouse(UiMouse::Up { x, y });
    r.run(5);
    assert_eq!(
        r.menu.take_events(),
        [ItemMenuEvent::FavoriteUse {
            id: 20,
            left: false
        }]
    );
    // Taken off: the highlight stays at its place, and follows an entry
    // that moved.
    let mut left = entries();
    left.remove(1);
    r.menu.set_favorites(&left);
    r.run(5);
    assert_eq!(r.highlighted(), "8. Potion of Healing (3)");
    left.insert(0, entry(5, "Bow", EquipMark::None, None));
    r.menu.set_favorites(&left);
    r.run(5);
    assert_eq!(r.highlighted(), "8. Potion of Healing (3)");

    // Tab fades out and closes; opened again it is shown and listens.
    r.press(UiKey::Tab);
    r.run(30);
    assert!(!r.menu.is_open());
    assert_eq!(r.menu.take_events(), [ItemMenuEvent::Closed]);
    r.menu.open_favorites(&entries());
    r.run(20);
    assert_eq!(r.shown().len(), 3);
    r.press(UiKey::Escape);
    r.run(30);
    assert_eq!(r.menu.take_events(), [ItemMenuEvent::Closed]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_empty_list_and_two_hundred_favourites() {
    let mut r = load(ItemMenuKind::Favorites);
    r.menu.open_favorites(&[]);
    r.run(20);
    r.press(UiKey::Enter);
    r.press(UiKey::Letter('1'));
    r.press(UiKey::Letter('f'));
    assert_eq!(r.menu.take_events(), []);
    let many: Vec<FavoriteEntry> = (0..200)
        .map(|i| entry(i, &format!("Thing {i:03}"), EquipMark::None, None))
        .collect();
    r.menu.set_favorites(&many);
    r.run(10);
    for _ in 0..199 {
        r.menu.key(UiKey::Down, true);
        r.menu.key(UiKey::Down, false);
        r.run(1);
    }
    r.run(10);
    assert_eq!(r.highlighted(), "Thing 199");
    r.press(UiKey::Enter);
    assert_eq!(
        r.menu.take_events(),
        [ItemMenuEvent::FavoriteUse {
            id: 199,
            left: false
        }]
    );
}

/// The longest list the game can hand the menu (`MAX_FAVORITES` of
/// `sky-runtime`) opens, its last entry is reached and chosen, and no
/// script is stopped on the way.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_full_favourites_list_opens_and_its_last_entry_is_chosen() {
    let mut r = load(ItemMenuKind::Favorites);
    let full: Vec<FavoriteEntry> = (0..MAX_FAVORITES as u64)
        .map(|i| entry(i, &format!("Thing {i:04}"), EquipMark::None, None))
        .collect();
    r.menu.open_favorites(&full);
    r.run(20);
    assert_eq!(r.highlighted(), "Thing 0000");
    // Up from the first stays there; down to the end one by one.
    for _ in 1..MAX_FAVORITES {
        r.menu.key(UiKey::Down, true);
        r.menu.key(UiKey::Down, false);
    }
    r.run(10);
    assert_eq!(r.highlighted(), "Thing 1023");
    r.press(UiKey::Enter);
    assert_eq!(
        r.menu.take_events(),
        [ItemMenuEvent::FavoriteUse {
            id: MAX_FAVORITES as u64 - 1,
            left: false
        }]
    );
    // Shown again (a change under it) it walks back to that entry.
    r.menu.set_favorites(&full[1..]);
    r.run(10);
    assert_eq!(r.highlighted(), "Thing 1023");
    let peaks = r.menu.menu().script_peaks();
    eprintln!("1024 favourites: {peaks:?}");
    assert_eq!(r.menu.menu().stopped(), None);
    // Room to spare in the base game's budget, and a mod's replacement of
    // the menu gets this far too.
    assert!(peaks.actions * 8 < ScriptBudget::GAME.actions, "{peaks:?}");
    assert!(peaks.heap * 8 < ScriptBudget::GAME.heap as i64, "{peaks:?}");
    assert!(peaks.actions < ScriptBudget::MOD.actions, "{peaks:?}");
    assert!(peaks.heap < ScriptBudget::MOD.heap as i64, "{peaks:?}");
}

/// A Tab or Escape while the movie still fades in closes it when the fade
/// is over; a movie that never says its fade ended is taken down after a
/// while (#322).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_early_tab_closes_the_menu_and_a_silent_movie_cannot_hold_it_open() {
    for (kind, key) in [
        (ItemMenuKind::Inventory, UiKey::Tab),
        (ItemMenuKind::Magic, UiKey::Escape),
        (ItemMenuKind::Favorites, UiKey::Tab),
    ] {
        let mut r = load(kind);
        let open = |r: &mut Run| match kind {
            ItemMenuKind::Magic => r.menu.open_magic(&[], &PlayerInfo::default()),
            ItemMenuKind::Favorites => r.menu.open_favorites(&entries()),
            _ => r.menu.open("", &[], &PlayerInfo::default()),
        };
        open(&mut r);
        r.menu.key(key, true);
        r.menu.key(key, false);
        r.run(120);
        assert!(!r.menu.is_open(), "{kind:?}: an early {key:?}");
        assert_eq!(r.menu.take_events(), [ItemMenuEvent::Closed], "{kind:?}");

        // Again, the movie's fade taken away.
        open(&mut r);
        r.run(30);
        let fade = match kind {
            ItemMenuKind::Favorites => "_root.MenuHolder.Menu_mc.startFadeOut",
            _ => "_root.Menu_mc.StartMenuFade",
        };
        r.menu.menu_mut().set(fade, Value::Null);
        r.menu.close();
        r.run(150);
        assert!(r.menu.is_open(), "{kind:?}: still waiting");
        r.run(60);
        assert!(!r.menu.is_open(), "{kind:?}: given up");
        assert_eq!(r.menu.take_events(), [ItemMenuEvent::Closed], "{kind:?}");
    }
}

/// Opened again, the inventory and magic movies fade in anew, the magic
/// one for longer than 200 ms: an early Tab or Escape waits for the movie
/// to say it is faded in, whatever the frame rate.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_early_tab_closes_a_menu_opened_again() {
    for (kind, key) in [
        (ItemMenuKind::Inventory, UiKey::Tab),
        (ItemMenuKind::Magic, UiKey::Escape),
    ] {
        for hz in [60_u32, 144] {
            let mut r = load(kind);
            let dt = Duration::from_secs_f64(1.0 / f64::from(hz));
            // The first opening, then two more on the loaded movie.
            for (opening, frames_before) in [(0, 0), (1, 0), (2, 3)] {
                match kind {
                    ItemMenuKind::Magic => r.menu.open_magic(&[], &PlayerInfo::default()),
                    _ => r.menu.open("", &[], &PlayerInfo::default()),
                }
                for _ in 0..frames_before {
                    r.menu.update(dt);
                }
                r.menu.key(key, true);
                r.menu.key(key, false);
                // 600 ms.
                for _ in 0..hz * 6 / 10 {
                    r.menu.update(dt);
                }
                let at = format!("{kind:?} at {hz} Hz, opening {opening}");
                assert!(!r.menu.is_open(), "{at}");
                assert_eq!(r.menu.take_events(), [ItemMenuEvent::Closed], "{at}");
            }
        }
    }
}
