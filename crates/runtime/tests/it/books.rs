//! Reading books: skill books, spell tomes, the read state and the
//! scripts' events, over `sky_world::item_fixture`.
use crate::common;

use std::sync::Arc;

use common::{P, game_scripts, library, vmad};
use sky_esp::testutil::sub;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::books::{BookRead, ReadFrom};
use sky_runtime::{DefaultAction, Message, Runtime};
use sky_world::World;
use sky_world::item_fixture::*;

/// On the chest, standing in for a book's reference: says what it hears.
fn reader_script() -> Script {
    let trace = |what: &str| {
        Func::new("None")
            .locals(&[("::NoneVar", "None")])
            .code(&format!("CallStatic Debug Trace ::NoneVar \"{what}\" 0"))
    };
    Script::new("BookRefScript")
        .extends("ObjectReference")
        .func("", "OnRead", trace("read"))
        .func(
            "",
            "OnEquipped",
            trace("equipped").params(&[("akActor", "Actor")]),
        )
}

fn world() -> Arc<World<'static>> {
    let script = sub(
        b"VMAD",
        &vmad(&[("BookRefScript", Vec::<(&str, P)>::new())]),
    );
    common::world_of(vec![("Items.esm", items_plugin_with(&[script]))])
}

fn booted() -> (Runtime, MemoryLog) {
    let mut src = MemorySource::default();
    for s in library()
        .iter()
        .chain(game_scripts().iter())
        .chain([reader_script()].iter())
    {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world(), src, log.clone());
    rt.start_new_game().expect("startup");
    rt.reference_loaded(iid(ROOM_CHEST));
    rt.run_ops(1_000_000);
    rt.take_messages();
    (rt, log)
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.run_ops(1_000_000);
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn a_skill_book_raises_its_skill_once() {
    let (mut rt, _) = booted();
    let player = rt.player();
    rt.set_actor_value(player, "Destruction", 20.0);
    rt.add_item(player, iid(SKILL_BOOK), 1);
    let first = rt.read_book(player, iid(SKILL_BOOK), ReadFrom::Inventory);
    assert!(first.first);
    let up = first.skill_up.expect("a skill-up");
    assert_eq!((up.skill.as_str(), up.level), ("destruction", 21));
    assert_eq!(rt.actor_value(player, "Destruction"), Some(21.0));
    assert_eq!(rt.take_skill_ups(), vec![up]);
    assert!(rt.is_book_read(iid(SKILL_BOOK)));
    // The book stays; a second read gives nothing.
    assert_eq!(rt.item_count(player, iid(SKILL_BOOK)), 1);
    let again = rt.read_book(player, iid(SKILL_BOOK), ReadFrom::Inventory);
    assert_eq!(again, BookRead::default());
    // One book, one skill book, however often it is opened.
    for stat in ["Books Read", "Skill Books Read"] {
        assert_eq!(rt.query_stat(stat), 1, "{stat}");
    }
    assert_eq!(rt.actor_value(player, "Destruction"), Some(21.0));
}

#[test]
fn a_skill_book_read_where_it_lies_counts_and_a_skill_at_100_stays() {
    let (mut rt, _) = booted();
    let player = rt.player();
    rt.set_actor_value(player, "Destruction", 100.0);
    let read = rt.read_book(player, iid(SKILL_BOOK), ReadFrom::World(iid(ROOM_CHEST)));
    assert!(read.first);
    assert_eq!(read.skill_up, None);
    assert_eq!(rt.actor_value(player, "Destruction"), Some(100.0));
    assert!(rt.is_book_read(iid(SKILL_BOOK)));
}

#[test]
fn a_spell_tome_teaches_its_spell_from_the_inventory_and_is_used_up() {
    let (mut rt, _) = booted();
    let player = rt.player();
    rt.add_item(player, iid(TOME), 2);
    // Where it lies, it only shows its text.
    let looked = rt.read_book(player, iid(TOME), ReadFrom::World(iid(ROOM_CHEST)));
    assert_eq!(looked.learned, None);
    assert!(!rt.actor_spells(player).contains(&iid(FLAMES)));
    let read = rt.read_book(player, iid(TOME), ReadFrom::Inventory);
    assert_eq!(read.learned, Some(iid(FLAMES)));
    assert!(read.consumed);
    assert!(rt.actor_spells(player).contains(&iid(FLAMES)));
    assert_eq!(rt.item_count(player, iid(TOME)), 1);
    // Known, the other tome stays.
    let again = rt.read_book(player, iid(TOME), ReadFrom::Inventory);
    assert_eq!(again.already_known, Some(iid(FLAMES)));
    assert!(!again.consumed);
    assert_eq!(rt.query_stat("Spells Learned"), 1);
    assert_eq!(rt.query_stat("Books Read"), 1);
    assert_eq!(rt.item_count(player, iid(TOME)), 1);
}

/// A tome cannot be read (CK wiki "Book"): activating one lying about
/// picks it up, and a book is read where it lies.
#[test]
fn activating_a_spell_tome_picks_it_up() {
    let (mut rt, _) = booted();
    let player = rt.player();
    for (book, action) in [
        (TOME, DefaultAction::PickUp),
        (SKILL_BOOK, DefaultAction::Read),
    ] {
        rt.add_item(player, iid(book), 1);
        let dropped = rt.drop_item(player, iid(book), 1).expect("dropped");
        assert_eq!(rt.activate(dropped, Some(player)).action, action);
    }
}

#[test]
fn only_the_players_reads_count() {
    let (mut rt, _) = booted();
    let npc = iid(ROOM_NPC);
    let read = rt.read_book(npc, iid(SKILL_BOOK), ReadFrom::World(iid(ROOM_CHEST)));
    assert_eq!(read, BookRead::default());
    assert!(!rt.is_book_read(iid(SKILL_BOOK)));
}

#[test]
fn the_books_reference_hears_it_was_read() {
    let (mut rt, _) = booted();
    let player = rt.player();
    rt.read_book(player, iid(BOOK), ReadFrom::World(iid(ROOM_CHEST)));
    assert_eq!(traces(&mut rt), vec!["read".to_string()]);
}

#[test]
fn the_read_books_are_saved() {
    let (mut rt, _) = booted();
    let player = rt.player();
    rt.read_book(player, iid(BOOK), ReadFrom::Inventory);
    rt.read_book(player, iid(SKILL_BOOK), ReadFrom::Inventory);
    let snap = rt.snapshot();
    let mut want = vec![iid(BOOK), iid(SKILL_BOOK)];
    want.sort();
    assert_eq!(snap.books.read, want);
    let (mut copy, _) = booted();
    copy.restore(&snap);
    assert!(copy.is_book_read(iid(SKILL_BOOK)));
    let player = copy.player();
    assert_eq!(
        copy.read_book(player, iid(SKILL_BOOK), ReadFrom::Inventory),
        BookRead::default()
    );
    // The counts come back, and what was read does not count again.
    assert_eq!(copy.query_stat("Books Read"), 2);
    assert_eq!(copy.query_stat("Skill Books Read"), 1);
}
