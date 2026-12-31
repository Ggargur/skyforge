//! The hands from the inventory, through the session's own mouse and keys
//! and the vanilla movie. Needs SKYRIM_DATA.

use sky_game::session::{Input, Pointer, PointerButton};
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use sky_ui::{EquipMark, ItemMenuKind, Value};
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

const DAGGER: u32 = 0x1397E;
const SHIELD: u32 = 0x12EB6;
const GREATSWORD: u32 = 0x1359D;
const FLAMES: u32 = 0x12FCD;

fn id(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn pointer(r: &mut Headless, p: Pointer) {
    r.step(&Input {
        pointer: vec![p],
        ..Input::default()
    });
}

fn click(r: &mut Headless, button: PointerButton) {
    for pressed in [true, false] {
        pointer(r, Pointer::Button { button, pressed });
        r.wait(2);
    }
    r.wait(10);
}

/// Puts the cursor over the row of `list` that starts with `name` (the
/// rows scroll: which of the list's clips holds it is the movie's).
fn over_row(r: &mut Headless, kind: ItemMenuKind, list: &str, name: &str) {
    let ui = r.session.ui_mut().expect("menus");
    let menu = ui.item_menu(kind).expect("the menu").menu_mut();
    let (x, y) = (0..32)
        .find_map(|i| {
            let row = format!("_root.Menu_mc.InventoryLists_mc.{list}.Entry{i}");
            let shown = menu.get(&format!("{row}.textField.text"));
            let shows = matches!(&shown, Value::String(s) if s.trim().starts_with(name));
            let visible = menu.get(&format!("{row}._visible")) != Value::Bool(false);
            (shows && visible).then(|| menu.clip_center(&row)).flatten()
        })
        .unwrap_or_else(|| panic!("{list} shows no {name}"));
    pointer(r, Pointer::Cursor { x, y });
    r.wait(5);
}

fn click_row(r: &mut Headless, kind: ItemMenuKind, list: &str, name: &str) {
    over_row(r, kind, list, name);
    click(r, PointerButton::Left);
}

fn point_at(r: &mut Headless, kind: ItemMenuKind, name: &str) {
    over_row(r, kind, "ItemsListHolder.List_mc", name);
}

fn hands(r: &Headless) -> [Option<GlobalFormId>; 2] {
    let rt = r.session.runtime().expect("runtime");
    let held = rt.hands_of(rt.player());
    [held[HAND_LEFT], held[HAND_RIGHT]]
}

fn mark(r: &mut Headless, form: u32) -> EquipMark {
    let ui = r.session.ui_mut().expect("menus");
    let menu = ui.item_menu(ItemMenuKind::Inventory).expect("inventory");
    let item = menu.items().iter().find(|i| i.id == id(form).0);
    item.expect("listed").equipped
}

fn open_inventory(r: &mut Headless) {
    r.tap(KeyCode::KeyI);
    r.wait(40);
    r.tap(KeyCode::ArrowRight);
    r.wait(10);
}

fn close(r: &mut Headless) {
    r.tap(KeyCode::Tab);
    r.wait(40);
    assert_eq!(r.session.ui_mut().and_then(|u| u.open_item_menu()), None);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_right_button_and_e_fill_the_hands_from_the_inventory() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |c| c.ui.on = true) else {
        return;
    };
    r.console("player.additem 1397e 2");
    r.console("player.additem 12eb6 1");
    r.console("player.additem 1359d 1");
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.equip_spell(me, HAND_LEFT, Some(id(FLAMES)));
    assert_eq!(rt.equipped_spell(me, HAND_LEFT), Some(id(FLAMES)));
    r.wait(5);
    let dagger = Some(id(DAGGER));
    open_inventory(&mut r);
    point_at(&mut r, ItemMenuKind::Inventory, "Iron Dagger");
    // The right button: the left hand, and the spell there goes.
    click(&mut r, PointerButton::Right);
    assert_eq!(hands(&r), [dagger, None]);
    assert_eq!(mark(&mut r, DAGGER), EquipMark::Left);
    let spell = r.session.runtime().expect("runtime");
    assert_eq!(spell.equipped_spell(me, HAND_LEFT), None);
    // E: the second of the two, in the right.
    r.tap(KeyCode::KeyE);
    r.wait(10);
    assert_eq!(hands(&r), [dagger, dagger]);
    assert_eq!(mark(&mut r, DAGGER), EquipMark::Both);
    // The right button on a held one empties the left hand.
    click(&mut r, PointerButton::Right);
    assert_eq!(hands(&r), [None, dagger]);
    assert_eq!(mark(&mut r, DAGGER), EquipMark::Right);
    // The left button: the right hand again, taken off.
    click(&mut r, PointerButton::Left);
    assert_eq!(hands(&r), [None, None]);
    click(&mut r, PointerButton::Left);
    assert_eq!(hands(&r), [None, dagger]);
    click(&mut r, PointerButton::Right);
    assert_eq!(hands(&r), [dagger, dagger]);
    // Under a book read over the menu the button is the page's alone.
    let ui = r.session.ui_mut().expect("menus");
    assert!(ui.open_book("text", false, None).is_some(), "a book");
    r.wait(20);
    click(&mut r, PointerButton::Right);
    assert_eq!(hands(&r), [dagger, dagger], "read over the menu");
    r.session.ui_mut().expect("menus").close_book();
    r.wait(10);
    // Both hands full, saved and loaded.
    close(&mut r);
    r.quicksave();
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(sky_game::inventory::unequip(rt, me, id(DAGGER)));
    r.wait(5);
    r.quickload();
    r.wait(30);
    assert_eq!(hands(&r), [dagger, dagger]);
    open_inventory(&mut r);
    assert_eq!(mark(&mut r, DAGGER), EquipMark::Both);
    // One dagger left cannot be in both: the right button moves it.
    close(&mut r);
    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.remove_item(me, id(DAGGER), 1), 1);
    r.wait(5);
    open_inventory(&mut r);
    point_at(&mut r, ItemMenuKind::Inventory, "Iron Dagger");
    let before = hands(&r);
    eprintln!("one dagger: {before:?}");
    for (button, want) in [
        (PointerButton::Left, [None, dagger]),
        (PointerButton::Right, [dagger, None]),
        (PointerButton::Left, [None, dagger]),
    ] {
        if hands(&r) != want {
            click(&mut r, button);
        }
        assert_eq!(hands(&r), want, "{button:?}");
    }
    // A shield and a two-hander, by the right button.
    point_at(&mut r, ItemMenuKind::Inventory, "Iron Shield");
    click(&mut r, PointerButton::Right);
    let rt = r.session.runtime().expect("runtime");
    assert!(rt.inventory(me).equipped.contains(&id(SHIELD)));
    point_at(&mut r, ItemMenuKind::Inventory, "Iron Greatsword");
    click(&mut r, PointerButton::Right);
    assert_eq!(hands(&r)[1], Some(id(GREATSWORD)));
    assert_eq!(mark(&mut r, GREATSWORD), EquipMark::Both);
}

/// The container menu, the player's own side: the movie sends the slot
/// with `EquipItem` there. On the container's side the right button does
/// what the movie does with it (it takes the thing).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_containers_own_side_equips_either_hand() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |c| c.ui.on = true) else {
        return;
    };
    r.console("player.additem 1397e 2");
    r.console("000616df.activate");
    r.wait(60);
    let open = |r: &mut Headless| r.session.ui_mut().and_then(|u| u.open_item_menu());
    assert_eq!(open(&mut r), Some(ItemMenuKind::Container));
    // The wardrobe's own row: the movie's right button takes it.
    let carried = |r: &Headless| {
        let rt = r.session.runtime().expect("runtime");
        rt.inventory(rt.player()).items.len()
    };
    let before = carried(&r);
    r.tap(KeyCode::ArrowDown);
    r.wait(10);
    let ui = r.session.ui_mut().expect("menus");
    let menu = ui.item_menu(ItemMenuKind::Container).expect("the menu");
    let theirs = menu.items().iter().find(|i| i.in_container);
    let theirs = theirs.expect("a wardrobe with clothes").name.clone();
    point_at(&mut r, ItemMenuKind::Container, &theirs);
    click(&mut r, PointerButton::Right);
    assert_eq!(carried(&r), before + 1);
    // The player's side of the categories: "All", clicked.
    click_row(&mut r, ItemMenuKind::Container, "CategoriesList", "All");
    let dagger = Some(id(DAGGER));
    point_at(&mut r, ItemMenuKind::Container, "Iron Dagger");
    click(&mut r, PointerButton::Right);
    assert_eq!(hands(&r), [dagger, None]);
    r.tap(KeyCode::KeyE);
    r.wait(10);
    assert_eq!(hands(&r), [dagger, dagger]);
}
