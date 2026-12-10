//! Reading the real game's books: their text through the vanilla book
//! menu, a skill book, a spell tome and a note.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release \
//!     --test books_real -- --ignored --nocapture
//! ```

use std::sync::Arc;
use std::time::Duration;

use sky_game::books::{BookView, book_view};
use sky_game::boot::GameLog;
use sky_game::names::Names;
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_runtime::Runtime;
use sky_runtime::books::ReadFrom;
use sky_ui::{UiAssets, UiLayer, UiOptions};
use sky_vfs::Vfs;
use sky_world::World;
use sky_world::items::BookLesson;

/// "The Lusty Argonian Maid, v1".
const LUSTY_ARGONIAN_MAID: u32 = 0x1ACEF;

struct Data {
    world: Arc<World<'static>>,
    vfs: Arc<Vfs>,
    names: Names,
}

fn data() -> Option<Data> {
    let Ok(dir) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let world = World::open(
        &dir,
        &[
            "Skyrim.esm",
            "Update.esm",
            "Dawnguard.esm",
            "HearthFires.esm",
            "Dragonborn.esm",
        ],
    )
    .expect("world");
    let vfs = Vfs::builder()
        .archive(format!("{dir}/Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    let (names, _) = Names::load(&world, &vfs, "english");
    Some(Data {
        world: Arc::new(world),
        vfs: Arc::new(vfs),
        names,
    })
}

fn layer(d: &Data) -> UiLayer {
    let assets = UiAssets::from_vfs(Arc::clone(&d.vfs));
    if cfg!(debug_assertions) {
        assets.set_script_time_limit(Duration::from_secs(1));
    }
    UiLayer::new(assets, None, (1280, 720), UiOptions::default())
}

/// The first book `pick` takes, in form id order.
fn find(d: &Data, pick: impl Fn(&BookView) -> bool) -> BookView {
    let mut ids = d.world.ids_with_signature(*b"BOOK");
    ids.sort();
    ids.into_iter()
        .filter_map(|id| book_view(&d.world, Some(&d.names), id))
        .find(|v| pick(v))
        .expect("a book")
}

/// The pages the book menu lays `view` out into, and the first ones'
/// texts.
fn first_pages(d: &Data, view: &BookView, n: usize) -> (usize, Vec<String>) {
    let mut ui = layer(d);
    let count = ui
        .open_book(&view.text, view.note, None)
        .expect("book menu");
    let pages = ui.book_pages().expect("pages");
    let texts = (0..n)
        .map(|k| pages.page_text(k).unwrap_or_default())
        .collect();
    ui.close_book();
    (count, texts)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_lusty_argonian_maid_opens_on_its_title_page() {
    let Some(d) = data() else {
        return;
    };
    let view = book_view(
        &d.world,
        Some(&d.names),
        GlobalFormId::new(0, LUSTY_ARGONIAN_MAID),
    )
    .expect("the book");
    assert_eq!(view.name, "The Lusty Argonian Maid, v1");
    assert!(!view.note);
    assert!(view.model.ends_with("book07.nif"), "{}", view.model);
    assert_eq!(view.lesson, BookLesson::Nothing);
    let (count, pages) = first_pages(&d, &view, 3);
    eprintln!("{count} pages: {pages:#?}");
    assert!(count > 2, "{count}");
    // It starts with a page break: the left page is blank, the title
    // on the right.
    assert_eq!(pages[0].trim(), "");
    let title: Vec<&str> = pages[1].split_whitespace().collect();
    assert_eq!(
        title.join(" "),
        "The Lusty Argonian Maid Volume 1 By: Crassius Curio"
    );
    assert!(
        pages[2]
            .trim_start()
            .starts_with("Act IV, Scene III, continued"),
        "{:?}",
        pages[2]
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_skill_book_shows_its_text_and_raises_its_skill_once() {
    let Some(d) = data() else {
        return;
    };
    let view = find(&d, |v| matches!(v.lesson, BookLesson::Skill(_)));
    let BookLesson::Skill(av) = view.lesson else {
        unreachable!()
    };
    eprintln!("{} ({:08x}): skill {av}", view.name, view.book.0);
    let (count, pages) = first_pages(&d, &view, 2);
    eprintln!("{count} pages: {pages:#?}");
    assert!(pages.iter().any(|p| p.split_whitespace().count() > 3));
    let mut rt = Runtime::new(
        Arc::clone(&d.world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let me = rt.player();
    rt.add_item(me, view.book, 1);
    let first = rt.read_book(me, view.book, ReadFrom::Inventory);
    let up = first.skill_up.expect("a skill-up");
    eprintln!("{up:?}");
    assert!(rt.is_book_read(view.book));
    assert_eq!(
        rt.read_book(me, view.book, ReadFrom::Inventory).skill_up,
        None
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_spell_tome_teaches_its_spell_and_is_used_up() {
    let Some(d) = data() else {
        return;
    };
    // The first the new player does not know (it starts with Flames and
    // Healing).
    let view = find(&d, |v| {
        matches!(v.lesson, BookLesson::Spell(_))
            && !v.name.ends_with("Flames")
            && !v.name.ends_with("Healing")
    });
    let BookLesson::Spell(spell) = view.lesson else {
        unreachable!()
    };
    let spell_name = d.names.full(&d.world, spell).unwrap_or_default();
    eprintln!("{} ({:08x}) teaches {spell_name}", view.name, view.book.0);
    assert!(view.name.starts_with("Spell Tome: "), "{}", view.name);
    assert!(view.name.ends_with(&spell_name), "{}", view.name);
    let mut rt = Runtime::new(
        Arc::clone(&d.world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let me = rt.player();
    rt.add_item(me, view.book, 1);
    let read = rt.read_book(me, view.book, ReadFrom::Inventory);
    assert_eq!(read.learned, Some(spell));
    assert!(read.consumed);
    assert_eq!(rt.item_count(me, view.book), 0);
    // Another copy: known already, kept.
    rt.add_item(me, view.book, 1);
    let again = rt.read_book(me, view.book, ReadFrom::Inventory);
    assert_eq!(again.already_known, Some(spell));
    assert_eq!(rt.item_count(me, view.book), 1);
    let texts = sky_game::books::BookTexts::load(&d.world, &d.names);
    let notes = texts.notes(&read, |_| spell_name.clone());
    eprintln!("{notes:?}");
    assert_eq!(notes, [format!("{}: {spell_name}", texts.spell_added)]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_note_is_one_page_on_the_note_model() {
    let Some(d) = data() else {
        return;
    };
    let view = find(&d, |v| v.note && !v.text.trim().is_empty());
    eprintln!("{} ({:08x}): {}", view.name, view.book.0, view.model);
    assert!(view.model.contains("clutter/books/note"), "{}", view.model);
    let (count, pages) = first_pages(&d, &view, 1);
    assert_eq!(count, 1);
    assert!(!pages[0].trim().is_empty());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_longest_book_opens_quickly() {
    let Some(d) = data() else {
        return;
    };
    // The longest text of a book (The Real Barenziah, v5, about 40K
    // characters) used to take seconds to lay out, all on the frame.
    let view = find(&d, |v| !v.note && v.text.len() > 35_000);
    let started = std::time::Instant::now();
    let (count, pages) = first_pages(&d, &view, 2);
    let took = started.elapsed();
    eprintln!("{}: {count} pages in {took:?}", view.name);
    assert!(count > 50, "{count}");
    assert!(!pages[1].trim().is_empty(), "{pages:?}");
    if !cfg!(debug_assertions) {
        assert!(took < Duration::from_secs(2), "{took:?}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn illustrated_books_are_laid_out_as_judged_on_the_whole_text() {
    let Some(d) = data() else {
        return;
    };
    // Books with illuminated letters (`<IMG>`), which the windows once
    // judged off by a space a letter: their pages, some clipped.
    for id in [
        0x1ACC8, 0x1ACE3, 0x1ACE4, 0x1ACE5, 0x1AF94, 0x1AFC8, 0x1B22B, 0xB7736,
    ] {
        let view = book_view(&d.world, Some(&d.names), GlobalFormId(id)).expect("book");
        assert!(
            view.text.contains("<IMG") || view.text.contains("<img"),
            "{id:#x}"
        );
        let mut ui = layer(&d);
        ui.open_book(&view.text, view.note, None)
            .expect("book menu");
        let pages = ui.book_pages().expect("pages");
        let windowed = pages.pages().to_vec();
        assert_eq!(windowed, pages.whole_text_pages(), "{id:#x} {}", view.name);
        ui.close_book();
    }
}

/// Every page of the open book as the movie shows it, against the text
/// the layout cut it from (`text[s..e]` of the reference field): the
/// pages that differ, as (page, shown, laid out).
fn shown_pages_that_differ(ui: &mut UiLayer) -> Vec<(usize, String, String)> {
    let pages = ui.book_pages().expect("pages");
    let text: Vec<u16> = match pages
        .menu_mut()
        .get("_root.BookMenu_mc.ReferenceTextField.text")
    {
        sky_ui::Value::String(s) => s.encode_utf16().collect(),
        _ => Vec::new(),
    };
    let laid_out = pages.pages().to_vec();
    let mut wrong = Vec::new();
    loop {
        let left = pages.left_page();
        for k in 0..2 {
            let Some(&(s, e)) = laid_out.get(left + k) else {
                continue;
            };
            let want = String::from_utf16_lossy(&text[s.min(text.len())..e.min(text.len())]);
            let shown = pages.page_text(k).unwrap_or_default();
            if shown != want {
                wrong.push((left + k, shown, want));
            }
        }
        if !pages.turn(2) {
            break;
        }
    }
    wrong
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn illustrated_books_show_the_pages_laid_out() {
    let Some(d) = data() else {
        return;
    };
    // Mythic Dawn Commentaries 1 (its blank first page once showed the
    // book's last words), The Nightingales v1 (a page once started
    // mid-word), and the books with illuminated letters above: each
    // page the movie copies out of the reference field once read an
    // image's space more per `<IMG>` before it.
    for id in [
        0x86EF8, 0xF68AC, 0x1ACC8, 0x1ACE3, 0x1ACE4, 0x1ACE5, 0x1AF94, 0x1AFC8, 0x1B22B, 0xB7736,
    ] {
        let view = book_view(&d.world, Some(&d.names), GlobalFormId(id)).expect("book");
        assert!(view.text.to_ascii_lowercase().contains("<img"), "{id:#x}");
        let mut ui = layer(&d);
        let count = ui
            .open_book(&view.text, view.note, None)
            .expect("book menu");
        assert!(count > 2, "{id:#x} {count}");
        let wrong = shown_pages_that_differ(&mut ui);
        assert!(wrong.is_empty(), "{id:#x} {}: {wrong:#?}", view.name);
        ui.close_book();
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn handwritten_books_are_laid_out_in_their_font() {
    let Some(d) = data() else {
        return;
    };
    // Cicero's Journal - Final Volume and the Thalmor dossiers on
    // Delphine and Ulfric, in `$HandwrittenFont`, which only their text
    // names: the movie once had no such font, so the text had no height
    // and the whole book was one page.
    for id in [0x19514, 0xF6845, 0xF6846] {
        let view = book_view(&d.world, Some(&d.names), GlobalFormId(id)).expect("book");
        assert!(view.text.contains("$Handwritten"), "{id:#x}");
        assert!(view.text.len() > 900, "{id:#x}");
        let mut ui = layer(&d);
        let count = ui
            .open_book(&view.text, view.note, None)
            .expect("book menu");
        let pages = ui.book_pages().expect("pages");
        let height = pages
            .menu_mut()
            .get("_root.BookMenu_mc.ReferenceTextField.textHeight");
        assert!(
            matches!(height, sky_ui::Value::Number(h) if h > 0.0),
            "{id:#x} {height:?}"
        );
        assert!(count > 2, "{id:#x} {}: {:?}", view.name, pages.pages());
        let wrong = shown_pages_that_differ(&mut ui);
        assert!(wrong.is_empty(), "{id:#x}: {wrong:#?}");
        ui.close_book();
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_pages_are_offsets_into_the_text_the_field_holds() {
    let Some(d) = data() else {
        return;
    };
    // The first read-back of the HTML once had a paragraph end more or
    // less than the field's text after it: the last page ended one
    // character off (past the text in Cicero's journal).
    for id in [LUSTY_ARGONIAN_MAID, 0x19514] {
        let view = book_view(&d.world, Some(&d.names), GlobalFormId::new(0, id)).expect("book");
        let mut ui = layer(&d);
        ui.open_book(&view.text, view.note, None)
            .expect("book menu");
        let pages = ui.book_pages().expect("pages");
        let len = match pages
            .menu_mut()
            .get("_root.BookMenu_mc.ReferenceTextField.text")
        {
            sky_ui::Value::String(s) => s.encode_utf16().count(),
            _ => 0,
        };
        let laid_out = pages.pages().to_vec();
        assert_eq!(laid_out.last().map(|p| p.1), Some(len), "{id:#x}");
        assert_eq!(laid_out, pages.whole_text_pages(), "{id:#x}");
        ui.close_book();
    }
}
