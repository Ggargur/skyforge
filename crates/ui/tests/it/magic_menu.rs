//! The magic menu on the game's own `magicmenu.swf`: its lists and card,
//! the clicks and keys that equip to each hand, the unlock key, and the
//! press and release of a button. Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::{
    EquipMark, HudState, ItemMenu, ItemMenuEvent, ItemMenuKind, MagicCard, MagicEntry,
    MagicSection, MagicWord, Menu, PlayerInfo, UiAssets, UiKey, UiLayer, UiMouse, UiOptions, Value,
    magic_section,
};
use sky_vfs::Vfs;

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    UiAssets::from_vfs(Arc::new(vfs))
}

fn info() -> PlayerInfo {
    PlayerInfo {
        encumbrance: 42.0,
        max_encumbrance: 300.0,
        gold: 125,
        armor: 25.0,
        damage: 7.0,
        health: (100.0, 100.0),
        magicka: (100.0, 100.0),
        stamina: (80.0, 100.0),
    }
}

fn entry(id: u64, name: &str, section: MagicSection, card: MagicCard) -> MagicEntry {
    MagicEntry {
        id,
        name: name.into(),
        section,
        mark: EquipMark::None,
        favorite: false,
        description: format!("What {name} does."),
        card,
    }
}

fn spell(id: u64, name: &str, school: u32) -> MagicEntry {
    entry(
        id,
        name,
        MagicSection::Spell(Some(school)),
        MagicCard::Spell {
            cost: 14.0,
            concentration: true,
            level: "Novice".into(),
            school: "Destruction".into(),
            skill: 25.0,
            progress: 40.0,
        },
    )
}

fn shout(id: u64, unlockable: bool) -> MagicEntry {
    let word = |d: &str, t: &str, unlocked| {
        Some(MagicWord {
            dragon: d.into(),
            translation: t.into(),
            unlocked,
        })
    };
    entry(
        id,
        "Unrelenting Force",
        MagicSection::Shout,
        MagicCard::Shout {
            words: [
                word("FUS", "Force", true),
                word("RO", "Balance", false),
                None,
            ],
            recovery: 15.0,
            souls: "3 Dragon Souls".into(),
            unlockable,
        },
    )
}

/// A spell in each hand, a shout, a power, a nameless spell of no school
/// (a mod's) and an effect.
fn entries() -> Vec<MagicEntry> {
    let mut flames = spell(1, "Flames", magic_section::DESTRUCTION);
    flames.mark = EquipMark::Left;
    let mut healing = spell(2, "Healing", magic_section::RESTORATION);
    healing.mark = EquipMark::Right;
    let power = entry(4, "Beast Form", MagicSection::Power, MagicCard::Power);
    let mut odd = entry(
        5,
        "",
        MagicSection::Spell(None),
        MagicCard::Plain { cost: 0.0 },
    );
    odd.description = String::new();
    let effect = entry(
        6,
        "Well Rested",
        MagicSection::Effect,
        MagicCard::Effect {
            remaining: Some(95.0),
        },
    );
    vec![flames, healing, shout(3, true), power, odd, effect]
}

struct Drawn {
    menu: ItemMenu,
    gpu: sky_render::Gpu,
    texture: Arc<std::sync::Mutex<wgpu::Texture>>,
}

/// The magic menu on `entries`, drawable.
fn open(entries: &[MagicEntry]) -> Drawn {
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    let ui = sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
    let (renderer, texture) = ui.renderer((1280, 720)).expect("renderer");
    let kind = ItemMenuKind::Magic;
    let movie = Menu::load(assets(), kind.path(), renderer, (1280, 720)).expect("menu");
    let mut menu = ItemMenu::new(movie, kind);
    menu.open_magic(entries, &info());
    let mut d = Drawn { menu, gpu, texture };
    d.run(40);
    d
}

impl Drawn {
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
        let path = format!("_root.Menu_mc.{path}");
        match self.menu.menu_mut().get(&path) {
            Value::String(s) => s.trim().to_string(),
            v => panic!("{path}: {v:?}"),
        }
    }

    /// The rows the item list shows.
    fn rows(&mut self) -> Vec<String> {
        let list = "_root.Menu_mc.InventoryLists_mc.ItemsListHolder.List_mc";
        (0..32)
            .filter_map(|i| {
                let row = format!("{list}.Entry{i}");
                let m = self.menu.menu_mut();
                if m.get(&format!("{row}._visible")) == Value::Bool(false) {
                    return None;
                }
                match m.get(&format!("{row}.textField.text")) {
                    Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                    _ => None,
                }
            })
            .collect()
    }

    /// Selects the entry called `name`, moving down the list.
    fn select(&mut self, name: &str) {
        for key in [UiKey::Down, UiKey::Up] {
            for _ in 0..8 {
                if self
                    .menu
                    .selected()
                    .is_some_and(|i| self.menu.magic_entries()[i].name == name)
                {
                    return;
                }
                self.press(key);
            }
        }
        panic!("no {name:?} in {:?}", self.rows());
    }

    fn png(&mut self, name: &str) {
        self.menu.menu_mut().render();
        let t = self.texture.lock().unwrap().clone();
        let rgba = sky_ui::gpu::read_rgba(&self.gpu.device, &self.gpu.queue, &t).expect("read");
        let out: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = u32::from(p[3]);
                let over = |c: u8| (u32::from(c) + 96 * (255 - a) / 255).min(255) as u8;
                [over(p[0]), over(p[1]), over(p[2])]
            })
            .collect();
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let f = std::fs::File::create(&path).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), 1280, 720);
        e.set_color(png::ColorType::Rgb);
        e.write_header().unwrap().write_image_data(&out).unwrap();
        eprintln!("wrote {}", path.display());
    }
}

/// Into the list from the categories ("All" is chosen as the menu
/// opens). The magic menu is the inventory's mirror image: left goes in.
fn into_list(d: &mut Drawn) {
    d.press(UiKey::Left);
    d.run(30);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_magic_menu_lists_spells_and_shows_their_cards() {
    let mut d = open(&entries());
    into_list(&mut d);
    let rows = d.rows();
    for name in ["Flames", "Healing", "Unrelenting Force", "Beast Form"] {
        assert!(
            rows.iter().any(|r| r.eq_ignore_ascii_case(name)),
            "{rows:?}"
        );
    }
    // Effects are in their own category only.
    assert!(!rows.iter().any(|r| r.eq_ignore_ascii_case("Well Rested")));

    d.select("Flames");
    d.png("magic_menu_spell.png");
    let log = d.menu.menu_mut().take_log();
    eprintln!("log: {log:?}");
    d.select("Unrelenting Force");
    d.png("magic_menu_shout.png");
    let souls = d.text("BottomBar_mc.PlayerInfoCard_mc.DragonSoulTextInstance.text");
    assert_eq!(souls, "3 Dragon Souls");
    d.select("Beast Form");
    d.png("magic_menu_power.png");
    d.select("");
    d.png("magic_menu_modded.png");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn keys_equip_to_each_hand_and_unlock_a_word() {
    let mut d = open(&entries());
    into_list(&mut d);
    d.select("Healing");
    assert_eq!(d.menu.take_events(), []);
    d.press(UiKey::Enter);
    assert_eq!(
        d.menu.take_events(),
        [ItemMenuEvent::MagicSelect { id: 2, left: false }]
    );
    d.press(UiKey::Letter('q'));
    assert_eq!(
        d.menu.take_events(),
        [ItemMenuEvent::MagicSelect { id: 2, left: true }]
    );
    d.menu.equip_left();
    d.run(8);
    assert_eq!(
        d.menu.take_events(),
        [ItemMenuEvent::MagicSelect { id: 2, left: true }]
    );
    // R unlocks a shout's word only.
    d.press(UiKey::Letter('r'));
    assert_eq!(d.menu.take_events(), []);
    d.select("Unrelenting Force");
    d.press(UiKey::Letter('r'));
    assert_eq!(d.menu.take_events(), [ItemMenuEvent::Unlock { id: 3 }]);
    d.menu.dragon_soul_spent();
    d.run(4);
    // What the game shows after it: no word left to unlock.
    let mut after = entries();
    after[2] = shout(3, false);
    d.menu.set_magic(&after, &info());
    d.run(8);
    d.press(UiKey::Letter('r'));
    assert_eq!(d.menu.take_events(), []);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_effects_category_shows_the_effects_and_equips_nothing() {
    let effect = entries().pop().expect("effect");
    let mut d = open(std::slice::from_ref(&effect));
    // "All" is empty; "Active Effects" is the next category shown.
    d.press(UiKey::Down);
    into_list(&mut d);
    let rows = d.rows();
    assert!(
        rows.iter().any(|r| r.eq_ignore_ascii_case("Well Rested")),
        "{rows:?}"
    );
    d.png("magic_menu_effect.png");
    d.press(UiKey::Enter);
    d.press(UiKey::Letter('q'));
    assert_eq!(d.menu.take_events(), []);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn right_from_the_categories_closes_the_magic_menu() {
    let mut d = open(&entries());
    d.press(UiKey::Right);
    d.run(60);
    assert_eq!(d.menu.take_events(), [ItemMenuEvent::Closed]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_player_with_no_spells_opens_an_empty_menu() {
    let mut d = open(&[]);
    into_list(&mut d);
    assert_eq!(d.menu.selected(), None);
    d.press(UiKey::Enter);
    d.press(UiKey::Letter('q'));
    d.press(UiKey::Letter('r'));
    d.menu.equip_left();
    d.run(4);
    assert_eq!(d.menu.take_events(), []);
    d.png("magic_menu_empty.png");
    d.press(UiKey::Tab);
    d.run(60);
    assert_eq!(d.menu.take_events(), [ItemMenuEvent::Closed]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn escape_and_the_quick_key_close_the_magic_menu() {
    for key in [UiKey::Tab, UiKey::Escape, UiKey::Letter('p')] {
        let mut d = open(&entries());
        d.press(key);
        d.run(60);
        assert_eq!(d.menu.take_events(), [ItemMenuEvent::Closed], "{key:?}");
        assert!(!d.menu.is_open());
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_click_on_a_spell_equips_it_and_the_release_reaches_the_menu() {
    let mut l = UiLayer::new(assets(), None, (1280, 720), UiOptions::default());
    let run = |l: &mut UiLayer| {
        let state = HudState::default();
        for _ in 0..40 {
            l.update(Duration::from_millis(33), &state);
        }
    };
    let kind = ItemMenuKind::Magic;
    l.item_menu(kind)
        .expect("magic menu")
        .open_magic(&entries(), &info());
    run(&mut l);
    // Into the list, then the pointer onto a row.
    l.key(UiKey::Left, true);
    l.key(UiKey::Left, false);
    run(&mut l);
    let menu = l.item_menu(kind).expect("magic menu").menu_mut();
    let list = "_root.Menu_mc.InventoryLists_mc.ItemsListHolder.List_mc";
    let row = (0..32)
        .map(|i| format!("{list}.Entry{i}"))
        .find(|row| {
            menu.get(&format!("{row}._visible")) != Value::Bool(false)
                && matches!(menu.get(&format!("{row}.textField.text")), Value::String(s)
                    if s.trim().eq_ignore_ascii_case("Healing"))
        })
        .expect("Healing's row");
    let (x, y) = menu.clip_center(&row).expect("row bounds");
    // The first click may only move the focus into the list.
    for _ in 0..2 {
        for m in [
            UiMouse::Move { x, y },
            UiMouse::Down { x, y },
            UiMouse::Up { x, y },
        ] {
            l.mouse(m);
            run(&mut l);
        }
    }
    let events = l.take_item_events();
    assert!(
        events.contains(&(kind, ItemMenuEvent::MagicSelect { id: 2, left: false })),
        "{events:?}"
    );
    // A press whose release the menu took leaves it working: Tab closes.
    l.key(UiKey::Tab, true);
    l.key(UiKey::Tab, false);
    run(&mut l);
    run(&mut l);
    assert_eq!(l.open_item_menu(), None);
}

/// A load while the movie still fades in: the menu goes at once, and
/// works when opened again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_menu_taken_down_while_it_fades_in_opens_and_closes_again() {
    let mut d = open(&entries());
    for frames in [0, 1, 6, 12] {
        d.menu.open_magic(&entries(), &info());
        d.run(frames);
        d.menu.take_down();
        assert!(!d.menu.is_open(), "after {frames} frames");
        assert!(d.menu.take_events().contains(&ItemMenuEvent::Closed));
        d.menu.open_magic(&entries(), &info());
        d.run(40);
        d.press(UiKey::Tab);
        d.run(60);
        assert!(!d.menu.is_open(), "Tab after {frames} frames");
    }
}

/// A greater power already used: the movie dims its line (the `enabled`
/// of its entry), and it is chosen all the same, by the key and in the
/// left hand's way.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_spent_power_is_dimmed_and_still_chosen() {
    let power = |id, name: &str, card| entry(id, name, MagicSection::Power, card);
    let mut d = open(&[
        power(1, "Battle Cry", MagicCard::SpentPower),
        power(2, "Night Eye", MagicCard::Power),
        power(3, "Dragonskin", MagicCard::Power),
    ]);
    into_list(&mut d);
    d.select("Night Eye");
    let list = "InventoryLists_mc.ItemsListHolder.List_mc";
    let colour = |d: &mut Drawn, name: &str| {
        (0..32)
            .find_map(|i| {
                let row = format!("_root.Menu_mc.{list}.Entry{i}.textField");
                let m = d.menu.menu_mut();
                matches!(m.get(&format!("{row}.text")), Value::String(s)
                    if s.trim().eq_ignore_ascii_case(name))
                .then(|| m.get(&format!("{row}.textColor")))
            })
            .expect(name)
    };
    let spent = colour(&mut d, "Battle Cry");
    assert_ne!(spent, colour(&mut d, "Dragonskin"));
    d.png("magic_spent_power.png");
    d.select("Battle Cry");
    d.press(UiKey::Enter);
    let chosen = ItemMenuEvent::MagicSelect { id: 1, left: false };
    assert_eq!(d.menu.take_events(), [chosen]);
}
