//! The vanilla book menu: the bar and the pages. Needs SKYRIM_DATA (a
//! Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::{BookClick, BookEvent, BookMenu, BookPages, Menu, UiAssets, UiKey, Value};
use sky_vfs::Vfs;

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let mut vfs = Vfs::builder().archive(dir.join("Skyrim - Interface.bsa"));
    // The pictures in books are textures.
    for n in 0..9 {
        let archive = dir.join(format!("Skyrim - Textures{n}.bsa"));
        if archive.exists() {
            vfs = vfs.archive(archive);
        }
    }
    let vfs = vfs.loose_dir(&dir).build().expect("vfs");
    UiAssets::from_vfs(Arc::new(vfs))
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
    book.show(1);
    assert_eq!(book.shown_page(), Some(3));
    // Past the movie's cache of four pages, and back.
    assert!(book.turn(2));
    book.show(0);
    assert_eq!(book.shown_page(), Some(4));
    assert!(book.turn(-2));
    book.show(1);
    assert_eq!(book.shown_page(), Some(3));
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
    book.show(0);
    assert_eq!(book.shown_page(), Some(0));
    book.prep_for_close();
}

/// `paragraphs` paragraphs of a few hundred characters, some in bold,
/// some opening on an illuminated letter as the game's books do.
fn paragraphs(paragraphs: usize) -> String {
    (0..paragraphs)
        .map(|p| {
            let words: Vec<String> = (0..40 + p % 23).map(|w| format!("p{p}w{w}")).collect();
            let words = words.join(" ");
            match p % 5 {
                0 => format!("<p><b>{words}</b></p>"),
                2 => format!(
                    "<p><img src='img://Textures/Interface/Books/Illuminated_Letters/A_letter.png'>\
                     <font size='22'>{words}</font></p>"
                ),
                _ => format!("<p>{words}</p>"),
            }
        })
        .collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_book_judged_in_windows_is_laid_out_as_on_the_whole_text() {
    // Several windows' worth of text, with images: each page as it
    // fits on the whole text (the windows once judged a page an image
    // off, a space Ruffle writes back after each).
    let mut book = pages();
    let n = book.set_text(&paragraphs(30), false);
    assert!(
        book.pages().last().unwrap().1 > 4 * 2048,
        "{:?}",
        book.pages()
    );
    assert!(n > 10, "{n}");
    let windowed = book.pages().to_vec();
    assert_eq!(windowed, book.whole_text_pages());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_long_book_is_laid_out_in_time_that_grows_with_its_length() {
    let mut long = pages();
    let text_40k = paragraphs(110);
    let started = cpu_time::ThreadTime::now();
    let pages_40k = long.set_text(&text_40k, false);
    let took_40k = started.elapsed();
    let cost_40k = long.layout_cost();
    let len_40k = long.pages().last().unwrap().1;
    assert!(len_40k > 35_000, "{len_40k}");

    // Four times the text: about four times the pages and the cost (it
    // was sixteen, every judgement loading the whole book).
    let mut longer = pages();
    let text_160k = paragraphs(440);
    let started = cpu_time::ThreadTime::now();
    let pages_160k = longer.set_text(&text_160k, false);
    let took = started.elapsed();
    assert!(pages_160k >= 4 * pages_40k - 4, "{pages_160k} {pages_40k}");
    let cost_160k = longer.layout_cost();
    assert!(cost_160k < 5 * cost_40k, "{cost_160k} vs {cost_40k}");
    assert_eq!(
        longer.pages()[..pages_40k - 1],
        long.pages()[..pages_40k - 1]
    );
    eprintln!(
        "{pages_160k} pages in {took:?} of CPU ({took_40k:?} for a quarter), {cost_160k} bytes loaded"
    );
    // For the work the bytes do not count: linear is 4, quadratic 16.
    assert!(took < 10 * took_40k, "{took:?} vs {took_40k:?}");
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
    // The bar shows M1 and M2 for turning pages: M1 back, M2 forward.
    bar.click(BookClick::Left);
    bar.click(BookClick::Right);
    assert_eq!(bar.take_events(), [BookEvent::Turn(-1), BookEvent::Turn(1)]);
    bar.set_take(None);
    assert_eq!(
        bar.menu_mut().get(&format!("{take}._visible")),
        Value::Bool(false)
    );
    bar.key(UiKey::Letter('e'), true);
    assert!(bar.take_events().is_empty());
}

/// Through the layer on a GPU: the book menu opens on a text, and the
/// page shown is drawn into the page texture (ink on the right page,
/// none on the empty left one, the stage from the top left).
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_layer_draws_the_pages_of_the_open_book() {
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    let ui = sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
    let mut layer = sky_ui::UiLayer::new(
        assets(),
        Some((ui, wgpu::TextureFormat::Rgba8Unorm)),
        (1280, 720),
        sky_ui::UiOptions::default(),
    );
    let html = format!(
        "[pagebreak]<p align=\"center\">A Title</p>[pagebreak]<p>{}</p>",
        long_text()
    );
    let count = layer.open_book(&html, false, Some(false)).expect("opened");
    eprintln!("{count} pages");
    assert!(count >= 4, "{count}");
    assert!(layer.book_open() && layer.wants_input());
    let n = sky_ui::book_menu::PAGE_PIXELS as usize;
    let ink = |px: &[u8], x0: usize, x1: usize| {
        (0..n)
            .flat_map(|y| (x0..x1).map(move |x| (y * n + x) * 4 + 3))
            .filter(|&i| px[i] > 0)
            .count()
    };
    let left = layer.book_page_rgba(0).expect("left");
    assert_eq!(left.len(), n * n * 4);
    assert_eq!(ink(&left, 0, n), 0);
    let right = layer.book_page_rgba(1).expect("right");
    assert!(ink(&right, 0, 300) > 50, "no title drawn");
    // Nothing right of the stage.
    assert_eq!(ink(&right, 310, n), 0);
    layer.close_book();
    assert!(!layer.book_open());
}

const LETTER: &str = "img://Textures/Interface/Books/Illuminated_Letters/A_letter.png";
const TREASURE_MAP: &str = "img://Textures/Interface/Books/dunBrokenHelmTreasMap.png";

fn texture(path: &str) -> Option<Vec<u8>> {
    assets().read(path)
}

fn pictured(html: &str, note: bool) -> (BookPages, usize) {
    let mut book = pages();
    let assets = assets();
    let n = book.set_text_with(html, note, &mut |p| assets.read(p));
    (book, n)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_picture_that_is_a_page_takes_the_whole_page() {
    // The treasure maps: the picture, 290x389, and nothing else.
    let html = format!("<img src='{TREASURE_MAP}' width='290' height='389'>");
    let (book, count) = pictured(&html, false);
    assert_eq!(count, 1);
    assert_eq!(book.picture_count(), 1);
    let boxes = book.picture_boxes(0);
    assert_eq!(boxes.len(), 1);
    let (x, y, w, h) = boxes[0];
    assert_eq!((w, h), (290, 389));
    // Inside the text field's 2-pixel inset, at the top left.
    assert!((x - 2.0).abs() < 0.6 && (y - 2.0).abs() < 0.6, "{boxes:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn two_page_sized_pictures_are_two_pages() {
    // The Oghma Infinium: two 296x471 pictures, each as tall as a page.
    let a = "img://Textures/Interface/Books/Daedric Artifact book/Daedric Artifac00.png";
    let b = "img://Textures/Interface/Books/Daedric Artifact book/Daedric Artifact01.png";
    let html = format!(
        "<img src='{a}' height='471' width='296'>\r\n<img src='{b}' height='471' width='296'>"
    );
    let (book, count) = pictured(&html, false);
    assert_eq!(count, 2, "{:?}", book.pages());
    for page in 0..2 {
        let boxes = book.picture_boxes(page);
        assert_eq!(boxes.len(), 1, "page {page}: {:?}", book.pages());
        assert_eq!((boxes[0].2, boxes[0].3), (296, 471));
        assert!((boxes[0].1 - 2.0).abs() < 0.6, "{boxes:?}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_illuminated_letter_leaves_its_room_and_the_text_follows_it() {
    let text = "zura, whose sphere is dusk and dawn, the magic in-between realms of twilight, \
                known as Moonshadow, Mother of the Rose, and Queen of the Night Sky. "
        .repeat(6);
    let with = format!("[pagebreak]\r\n<img src='{LETTER}'>{text}");
    let without = format!("[pagebreak]\r\nA{text}");
    let (mut book, _) = pictured(&with, false);
    let (mut plain, _) = pictured(&without, false);
    // The letter is a third of its 234x196 image, at the page's top left.
    let boxes = book.picture_boxes(1);
    assert_eq!(boxes.len(), 1, "{:?}", book.pages());
    assert_eq!((boxes[0].2, boxes[0].3), (78, 65));
    assert!(
        (boxes[0].0 - 2.0).abs() < 0.6 && (boxes[0].1 - 2.0).abs() < 0.6,
        "{boxes:?}"
    );
    // Its line is as tall as the picture, so the page holds fewer words
    // than the same text with a plain letter, and the first line starts
    // after the picture (same words, one line less room).
    let end = |b: &BookPages| b.pages()[1].1;
    assert!(end(&book) < end(&plain), "{} {}", end(&book), end(&plain));
    assert!(book.page_text(1).unwrap().contains("zura"));
    assert!(plain.page_text(1).unwrap().starts_with('A'));
    // The lines after the letter's are lines of the text's own size
    // (Ruffle gives a wrapped line the height of the first span of the
    // line before it, so the letter's room once made every one of them
    // as tall as the picture, or as short as the small spaces after it).
    let short = "zura, whose sphere is dusk and dawn, the magic in-between realms of twilight, \
                 known as Moonshadow, Mother of the Rose, and Queen of the Night Sky.";
    let (mut with, _) = pictured(
        &format!("[pagebreak]\r\n<img src='{LETTER}'>{short}"),
        false,
    );
    let (mut without, _) = pictured(&format!("[pagebreak]\r\nA{short}"), false);
    let (with, without) = (shown_height(&mut with, 1), shown_height(&mut without, 1));
    let extra = with - without;
    assert!(extra > 20.0 && extra < 45.0, "{with} vs {without}");
}

/// The height of the text of page `page` as the movie shows it.
fn shown_height(book: &mut BookPages, page: usize) -> f64 {
    let m = book.menu_mut();
    let count = match m.get("_root.BookMenu_mc.BookPages.length") {
        Value::Number(n) => n as usize,
        _ => 0,
    };
    for i in 0..count {
        let clip = format!("_root.BookMenu_mc.BookPages.{i}");
        if m.get(&format!("{clip}.pageNum")) == Value::Number(page as f64)
            && let Value::Number(h) = m.get(&format!("{clip}.PageTextField.textHeight"))
        {
            return h;
        }
    }
    panic!("page {page} is not made");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_picture_with_text_before_it_starts_where_the_text_ends() {
    let html = format!("one two\r\nthree <img src='{TREASURE_MAP}' width='100' height='50'> four");
    let (book, _) = pictured(&html, false);
    let boxes = book.picture_boxes(0);
    assert_eq!(boxes.len(), 1, "{:?}", book.pages());
    let (x, y, w, h) = boxes[0];
    assert_eq!((w, h), (100, 50));
    // On the second line, after "three ".
    assert!(x > 30.0 && x < 80.0, "{boxes:?}");
    assert!(y > 20.0 && y < 40.0, "{boxes:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_note_with_a_picture_is_one_page_with_it() {
    let html = "<img src='img://Textures/Interface/Books/DBHand.png' width='230' height='230'>";
    let (book, count) = pictured(html, true);
    assert_eq!(count, 1);
    assert_eq!(book.picture_boxes(0).len(), 1);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn pictures_that_cannot_be_read_leave_their_room_or_none() {
    // A blank box where the size is given; no room where it is not.
    let html = "[pagebreak]\r\n<img src='img://Textures/Nope/none.png' width='290' height='389'>\r\n\
                [pagebreak]\r\n<img src='img://Textures/Nope/none.png'>after\r\n\
                [pagebreak]\r\n<img src='Book/fancy_font/d_80x61.dds' width=80 height=61>text";
    let (mut book, count) = pictured(html, false);
    // Nothing is drawn and no picture placed, and the book opens: a
    // blank first page, then the three.
    assert_eq!(book.picture_count(), 0);
    assert_eq!(count, 4, "{:?}", book.pages());
    assert_eq!(book.page_text(1).unwrap().trim(), "");
    assert!(book.page_text(2).unwrap().trim().ends_with("after"));
    assert!(book.page_text(3).unwrap().trim().ends_with("text"));
    assert!(texture("textures/nope/none.png").is_none());
}

/// Through the layer on a GPU: a picture is drawn on its page, in its
/// box and nowhere else, over the movie's text.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_layer_draws_the_pictures_of_the_open_book() {
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    let ui = sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
    let mut layer = sky_ui::UiLayer::new(
        assets(),
        Some((ui, wgpu::TextureFormat::Rgba8Unorm)),
        (1280, 720),
        sky_ui::UiOptions::default(),
    );
    let html = format!(
        "[pagebreak]\r\n<p align=\"center\">A Title</p>[pagebreak]\r\n\
         <img src='{TREASURE_MAP}' width='290' height='389'>"
    );
    assert_eq!(layer.open_book(&html, false, None), Some(3));
    let n = sky_ui::book_menu::PAGE_PIXELS as usize;
    let alpha = |px: &[u8], x0: usize, x1: usize, y0: usize, y1: usize| {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (y * n + x) * 4 + 3))
            .filter(|&i| px[i] > 0)
            .count()
    };
    // Page 1 is the title; the picture is on page 2, which is the left
    // page of the next spread.
    assert!(layer.book_pages().unwrap().turn(2));
    let left = layer.book_page_rgba(0).expect("left");
    let (x, y, w, h) = layer.book_pages().unwrap().picture_boxes(2)[0];
    let (x, y, w, h) = (
        x.round() as usize,
        y.round() as usize,
        w as usize,
        h as usize,
    );
    let inside = alpha(&left, x, x + w, y, y + h);
    // The map has clear edges: most of the box is inked.
    assert!(inside > w * h / 2, "{inside} of {}", w * h);
    assert_eq!(alpha(&left, 0, n, y + h + 4, n), 0);
    assert_eq!(alpha(&left, x + w + 4, n, 0, n), 0);
    // The right page (3: none) has no picture.
    layer.close_book();
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_mouse_buttons_turn_the_pages_of_an_open_book_only() {
    let mut layer = sky_ui::UiLayer::new(assets(), None, (1280, 720), sky_ui::UiOptions::default());
    // No book: no turn, and no event later.
    assert!(!layer.book_click(BookClick::Right));
    let html = format!("<p>{}</p>", long_text());
    layer.open_book(&html, false, None).expect("opened");
    assert!(layer.book_click(BookClick::Right));
    assert!(layer.book_click(BookClick::Left));
    assert_eq!(
        layer.take_book_events(),
        [BookEvent::Turn(1), BookEvent::Turn(-1)]
    );
    layer.close_book();
    assert!(!layer.book_click(BookClick::Left));
    assert!(layer.take_book_events().is_empty());
}
