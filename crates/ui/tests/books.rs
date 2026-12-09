//! The vanilla book menu: the bar and the pages. Needs SKYRIM_DATA (a
//! Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::{BookEvent, BookMenu, BookPages, Menu, UiAssets, UiKey, Value};
use sky_vfs::Vfs;

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    let assets = UiAssets::from_vfs(Arc::new(vfs));
    if cfg!(debug_assertions) {
        assets.set_script_time_limit(Duration::from_secs(1));
    }
    assets
}

fn load(path: &str, size: (u32, u32)) -> Menu {
    let null = Box::new(NullRenderer::new(ViewportDimensions {
        width: size.0,
        height: size.1,
        scale_factor: 1.0,
    }));
    Menu::load(assets(), path, null, size).expect("menu")
}

fn pages() -> BookPages {
    let mut m = load("interface/book.swf", (300, 475));
    m.advance(Duration::from_millis(33));
    BookPages::new(m)
}

/// A long paragraph: more than one page of words.
fn long_text() -> String {
    let words: Vec<String> = (0..600).map(|i| format!("word{i}")).collect();
    words.join(" ")
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_book_is_laid_out_into_pages_the_movie_shows() {
    let mut book = pages();
    let html = format!(
        "[pagebreak]\n<p align=\"center\">A Title\nBy Someone</p>[pagebreak]<p>{}</p>",
        long_text()
    );
    let count = book.set_text(&html, false);
    assert!(count >= 4, "{:?}", book.pages());
    // The movie's interval is stopped; its own pages are made.
    for _ in 0..5 {
        book.update(Duration::from_millis(33));
    }
    assert_eq!(book.page_text(0).as_deref(), Some(""));
    let title = book.page_text(1).expect("page 1");
    assert!(title.contains("A Title"), "{title:?}");
    assert!(!title.contains("[pagebreak]"), "{title:?}");
    // Turning a spread shows pages 2 and 3; the text runs on with no
    // word lost or repeated.
    assert!(book.turn(2));
    assert_eq!(book.left_page(), 2);
    let left = book.page_text(0).expect("page 2");
    let right = book.page_text(1).expect("page 3");
    assert!(left.starts_with("word0 "), "{left:?}");
    let last = left.split_whitespace().last().unwrap().to_string();
    let n: usize = last.trim_start_matches("word").parse().unwrap();
    assert!(right.starts_with(&format!("word{} ", n + 1)), "{right:?}");
    // No page overflows: each is shorter than the whole text.
    assert!(left.len() < long_text().len() / 2);
    assert!(!book.turn(-4));
    assert!(book.turn(-2));
    assert_eq!(book.left_page(), 0);
    book.prep_for_close();
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_note_is_one_page() {
    let mut book = pages();
    let count = book.set_text(&format!("<p>{}</p>", long_text()), true);
    assert_eq!(count, 1);
    assert!(book.page_text(0).unwrap().starts_with("word0"));
    assert!(!book.turn(1));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_bar_shows_take_or_steal_and_reads_the_keys() {
    let mut bar = BookMenu::new(load("interface/bookmenu.swf", (1280, 720)));
    bar.open(Some(true));
    for _ in 0..5 {
        bar.update(Duration::from_millis(33));
    }
    let take = "_root.BottomBar.TakeButton";
    assert_eq!(
        bar.menu_mut().get(&format!("{take}._visible")),
        Value::Bool(true)
    );
    assert_eq!(
        bar.menu_mut().get(&format!("{take}.label")),
        Value::String("$Steal".into())
    );
    bar.key(UiKey::Right, true);
    bar.key(UiKey::Letter('e'), true);
    bar.key(UiKey::Tab, true);
    assert_eq!(
        bar.take_events(),
        [BookEvent::Turn(1), BookEvent::Take, BookEvent::Close]
    );
    bar.set_take(None);
    assert_eq!(
        bar.menu_mut().get(&format!("{take}._visible")),
        Value::Bool(false)
    );
    bar.key(UiKey::Letter('e'), true);
    assert!(bar.take_events().is_empty());
}
