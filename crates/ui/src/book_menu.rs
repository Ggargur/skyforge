//! The book menu: the bottom bar (`interface/bookmenu.swf`) and the page
//! renderer (`interface/book.swf`). The book itself is not in either
//! movie: the game draws the book or note model and puts the rendered
//! pages on it (`sky_game::books`).
//!
//! `bookmenu.swf` (1280×720) is the bar alone. Its root has
//! `InitExtensions()`, which registers the `GameDelegate` callbacks
//! `ShowTakeButton(show, steal)` (`$Take` or `$Steal`) and
//! `UpdateTurnPagesButton(buttonId)`, and `SetPlatform(platform, ps3)`.
//!
//! `book.swf` (300×475) is one page. Its root clip `BookMenu_mc`, a
//! `BookMenu`, registers `SetBookText(text, isNote)`, `TurnPage(delta)`
//! and `PrepForClose()`. `SetBookText` puts the book's HTML in a hidden
//! reference field and paginates it on an interval with Scaleform's
//! line extensions (`numLines`, `getLineOffset`, `getCharBoundaries`,
//! `getLineIndexAtPoint`): a page ends where the next line would not
//! fit or at a line that is `[pagebreak]`, and the next starts
//! on the line after. A note has one page. Each page is then a copy of
//! the reference field cut down with `replaceText` to its lines, which
//! it finds by asking for the line at the page's top and at its bottom
//! (`getLineIndexAtPoint`, `getLineOffset`); `ShowPageAtOffset(k)` shows
//! page `left + k`.
//!
//! Ruffle has none of those line extensions, so the vanilla pagination
//! finds no lines and every page comes out empty. [`BookPages`] stops
//! its interval and lays the pages out itself, with the player as the
//! judge of what fits: the reference field, held at the page's height,
//! gets the candidate page's text and fits when it does not scroll
//! (`maxscroll` 1). The page tops it then gives the movie are line
//! numbers into a table of the pages' character offsets, which the
//! bridge's `getLineOffset`/`getLineIndexAtPoint` read
//! ([`crate::bridge::LINES`]); the movie's own `UpdatePages`,
//! `CreateDisplayPage`, `TurnPage` and `ShowPageAtOffset` then run
//! unchanged.
//!
//! Ruffle also lays out no `<img>`: the pictures some books show
//! (`img://Textures/Interface/Books/…`) get room in the text as
//! spacers and are drawn over the page where the layout put them
//! ([`crate::book_pictures`]).
//!
//! # Sources
//!
//! `interface/book.swf` and `interface/bookmenu.swf` of the game's
//! data. What is said here about how the page movie paginates and keeps
//! its pages can only be known from its code, though how that was read
//! when the module was written is not recorded. Its compiled
//! ActionScript was read again and compared with this module
//! (docs/clean-room.md, "The interface movies"): the layout here
//! ([`paginate`]) is its own, and nothing of the movies' code is here.

use std::sync::Arc;

use crate::book_pictures::{self, Image, Picture, Spacers};
use crate::bridge::LINES;
use crate::menu::{Menu, UiKey, Value};

const BAR: &str = "_root";
const PAGES: &str = "_root.BookMenu_mc";
const REFERENCE: &str = "_root.BookMenu_mc.ReferenceTextField";
/// The square the page movie draws into, its stage 1:1 from the top
/// left: as tall as the stage (300×475), so a page fills the left
/// 0.632 of it and a note (400 wide, 20 in) most of it.
pub const PAGE_PIXELS: u32 = 475;
/// The text that ends a page where it starts a line.
pub const PAGE_BREAK: &str = "[pagebreak]";
/// A text field's inset from its edges, which text starts inside of.
const GUTTER: f64 = 2.0;

fn num(n: impl Into<f64>) -> Value {
    Value::Number(n.into())
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => Some(*n),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

/// What the player did in the book menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookEvent {
    /// Turn `delta` pages (−1 back, 1 forward).
    Turn(i32),
    /// Take (or steal) the book.
    Take,
    /// Close the book (Tab or Escape).
    Close,
}

/// A mouse button that turns the book's pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookClick {
    Left,
    Right,
}

/// The book menu's bottom bar (`bookmenu.swf`).
pub struct BookMenu {
    menu: Menu,
    open: bool,
    initialized: bool,
    take: bool,
    /// The Take button reads `$Steal`.
    steal: bool,
    events: Vec<BookEvent>,
    drawn: Option<std::time::Instant>,
}

impl BookMenu {
    pub fn new(menu: Menu) -> BookMenu {
        BookMenu {
            menu,
            open: false,
            initialized: false,
            take: false,
            steal: false,
            events: Vec::new(),
            drawn: None,
        }
    }

    /// Runs the bar on another movie (the base game's, when a mod's
    /// misbehaves): an open bar opens again on it. Returns the old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
        if self.open {
            let take = self.take.then_some(self.steal);
            let events = std::mem::take(&mut self.events);
            self.open(take);
            self.events = events;
        }
        old
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Whether the menu is up.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the bar. `take` is `None` for a book already carried (no
    /// Take button), `Some(steal)` for one in the world or a container,
    /// labelled `$Steal` when taking it is theft.
    pub fn open(&mut self, take: Option<bool>) {
        if !self.initialized {
            self.menu.invoke(&format!("{BAR}.InitExtensions"), &[]);
            self.menu
                .invoke(&format!("{BAR}.SetPlatform"), &[num(0), false.into()]);
            self.initialized = true;
        }
        self.menu.set(&format!("{BAR}._visible"), true.into());
        self.open = true;
        self.drawn = None;
        self.events.clear();
        self.set_take(take);
    }

    /// Shows or hides the Take button (`Some(steal)` shows it).
    pub fn set_take(&mut self, take: Option<bool>) {
        self.take = take.is_some();
        self.steal = take.unwrap_or(false);
        self.menu.delegate(
            "ShowTakeButton",
            &[take.is_some().into(), take.unwrap_or(false).into()],
        );
    }

    /// Takes the menu down without the movie (its scripts were stopped),
    /// telling the game, as Tab does.
    pub fn abandon(&mut self) {
        if self.open {
            self.close();
            self.events.push(BookEvent::Close);
        }
    }

    /// Closes the menu.
    pub fn close(&mut self) {
        if self.open {
            self.open = false;
            self.menu.set(&format!("{BAR}._visible"), false.into());
        }
    }

    /// Runs the movie; call once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if self.open {
            self.menu.advance(dt);
            self.menu.take_calls();
        }
    }

    /// Draws the bar (nothing when closed), at most at the movie's frame
    /// rate.
    pub fn render(&mut self) {
        if !self.open {
            return;
        }
        let interval = std::time::Duration::from_secs_f64(1.0 / self.menu.frame_rate().max(1.0));
        if self.drawn.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.drawn = Some(std::time::Instant::now());
        self.menu.render();
    }

    /// A key while the book is open: the left and right arrows (and A,
    /// D) turn the pages, E takes the book when it can be taken, Tab and
    /// Escape close it.
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open || !down {
            return;
        }
        let event = match key {
            UiKey::Left | UiKey::Letter('a') => BookEvent::Turn(-1),
            UiKey::Right | UiKey::Letter('d') => BookEvent::Turn(1),
            UiKey::Letter('e') | UiKey::Enter if self.take => BookEvent::Take,
            UiKey::Tab | UiKey::Escape => BookEvent::Close,
            _ => return,
        };
        self.events.push(event);
    }

    /// A mouse button while the book is open: the bar shows M1 and M2
    /// for turning pages, the left button back and the right forward
    /// (Skyrim's controls, as the players of the PC version give them).
    /// TODO(unverified): the direction of each, from players' accounts.
    pub fn click(&mut self, button: BookClick) {
        if self.open {
            self.events.push(BookEvent::Turn(match button {
                BookClick::Left => -1,
                BookClick::Right => 1,
            }));
        }
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<BookEvent> {
        std::mem::take(&mut self.events)
    }
}

/// The book's pages (`book.swf`), one shown at a time.
pub struct BookPages {
    menu: Menu,
    pages: Vec<(usize, usize)>,
    note: bool,
    loaded: usize,
    pictures: Vec<Placed>,
}

/// A picture of the book, where it falls on its page.
struct Placed {
    page: usize,
    /// The top left of its box on the page (stage pixels).
    x: f64,
    y: f64,
    size: (u32, u32),
    image: Arc<Image>,
}

/// Windows of the book's HTML for the layout to judge pages in, so that
/// judging one costs about a page and not the whole book.
///
/// Level 0 is the text from some offset on, [`WINDOW`] long (longer when
/// a page asks for more); each level is cut from the next one up, which
/// is [`WINDOW_STEP`] times as long, and the last from the whole text.
/// A level is cut again only when the page leaves it, so cutting them
/// all costs a few times the text's length. A window's text is the
/// book's from its start on (see [`BookPages::html`]).
struct Windows {
    full: Value,
    len: usize,
    /// Per level: its HTML and the text offsets it holds.
    levels: Vec<Option<(Value, usize, usize)>>,
}

/// The UTF-16 units in the smallest window: some pages.
const WINDOW: usize = 2048;
/// How much longer each window is than the one below it.
const WINDOW_STEP: usize = 16;

impl Windows {
    /// Windows of `full`, `len` long; none (every page judged on the
    /// whole text) unless `windowed`.
    fn new(full: Value, len: usize, windowed: bool) -> Windows {
        let mut levels = 0;
        let mut size = WINDOW;
        while windowed && size < len {
            levels += 1;
            size = size.saturating_mul(WINDOW_STEP);
        }
        Windows {
            full,
            len,
            levels: vec![None; levels],
        }
    }

    /// A window that holds `s..e`: its HTML and the offset it starts at.
    fn cover(&mut self, pages: &mut BookPages, s: usize, e: usize) -> (Value, usize) {
        self.level(pages, 0, s, e)
    }

    fn level(&mut self, pages: &mut BookPages, k: usize, s: usize, e: usize) -> (Value, usize) {
        if k >= self.levels.len() {
            return (self.full.clone(), 0);
        }
        if let Some((html, a, b)) = &self.levels[k]
            && *a <= s
            && e <= *b
        {
            return (html.clone(), *a);
        }
        let size = WINDOW
            .saturating_mul(WINDOW_STEP.saturating_pow(k as u32))
            .max(2 * (e - s));
        let end = s.saturating_add(size).min(self.len);
        let (html, start) = self.level(pages, k + 1, s, end);
        pages.cut(html, s - start, end - start);
        let html = pages.html();
        self.levels[k] = Some((html.clone(), s, end));
        (html, s)
    }
}

impl BookPages {
    /// The movie loaded fresh for one book (the movie keeps the pages it
    /// made, so a new book takes a new movie).
    pub fn new(menu: Menu) -> BookPages {
        BookPages {
            menu,
            pages: Vec::new(),
            note: false,
            loaded: 0,
            pictures: Vec::new(),
        }
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Whether the text is a note's (one page).
    pub fn is_note(&self) -> bool {
        self.note
    }

    /// Gives the movie the book's text (its `DESC`, HTML) and lays out
    /// the pages; returns how many there are.
    pub fn set_text(&mut self, html: &str, note: bool) -> usize {
        self.set_text_with(html, note, &mut |_| None)
    }

    /// [`BookPages::set_text`] with pictures: `read` gives the bytes of
    /// a texture by its path (`textures/interface/books/….png`), for the
    /// `<img>` tags in the text.
    pub fn set_text_with(
        &mut self,
        html: &str,
        note: bool,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> usize {
        self.note = note;
        self.loaded = 0;
        self.pictures.clear();
        let html = one_newline(html);
        let prepared = self.prepare_pictures(&html, read);
        self.menu
            .delegate("SetBookText", &[Value::String(prepared.html), note.into()]);
        // The movie's own pagination finds no lines in Ruffle: stop it.
        let interval = self.menu.get(&format!("{PAGES}.iPaginationIndex"));
        self.menu.invoke("_global.clearInterval", &[interval]);
        self.menu.set(&format!("{PAGES}.iPaginationIndex"), num(-1));

        self.pages = if note {
            vec![(0, self.text().len())]
        } else {
            let height = self.menu.get(&format!("{PAGES}.iMaxPageHeight"));
            self.menu.set(
                &format!("{REFERENCE}.autoSize"),
                Value::String("none".into()),
            );
            self.menu.set(&format!("{REFERENCE}._height"), height);
            self.layout(true)
        };

        let info = (0..self.pages.len())
            .map(|k| {
                Value::Object(
                    [
                        ("pageTop".to_string(), num(2.0 * k as f64)),
                        ("pageHeight".to_string(), num(1)),
                    ]
                    .into(),
                )
            })
            .collect();
        self.menu
            .set(&format!("{PAGES}.PageInfoA"), Value::List(info));
        let lines = self
            .pages
            .iter()
            .flat_map(|&(s, e)| [num(s as f64), num(e as f64)])
            .collect();
        self.menu
            .set(&format!("{REFERENCE}.{LINES}"), Value::List(lines));
        self.menu.invoke(&format!("{PAGES}.UpdatePages"), &[]);
        self.pictures = self.place(&prepared.pictures);
        self.pages.len()
    }

    /// `html` with its pictures made spacers, which the reference field
    /// measures (on one line, as the layout then sets it again).
    fn prepare_pictures(
        &mut self,
        html: &str,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> book_pictures::Prepared {
        if book_pictures::find_images(html).is_empty() {
            return book_pictures::Prepared {
                html: html.to_string(),
                pictures: Vec::new(),
            };
        }
        let wrap = format!("{REFERENCE}.wordWrap");
        let was = self.menu.get(&wrap);
        self.menu.set(&wrap, false.into());
        let menu = &mut self.menu;
        let mut measure = |html: &str| {
            let field = format!("{REFERENCE}.htmlText");
            menu.set(&field, Value::String(String::new()));
            menu.set(&field, Value::String(html.to_string()));
            let width = number(&menu.get(&format!("{REFERENCE}.textWidth")))?;
            let height = number(&menu.get(&format!("{REFERENCE}.textHeight")))?;
            Some((width, height))
        };
        let prepared = book_pictures::prepare(html, read, &mut Spacers::new(&mut measure));
        if matches!(was, Value::Bool(_)) {
            self.menu.set(&wrap, was);
        }
        prepared
    }

    /// Where each of `pictures` falls: its spacer is found in the text
    /// of the reference field (holding all of it) and the page it is on
    /// laid out again as far as the spacer, which gives the line it is
    /// on (the height so far, less its own) and, when text comes before
    /// it on its line, how far along the line it starts. A picture that
    /// cannot be placed (no image, no spacer, a page that breaks in the
    /// middle of it) is not drawn.
    fn place(&mut self, pictures: &[Picture]) -> Vec<Placed> {
        if pictures.iter().all(|p| p.image.is_none()) {
            return Vec::new();
        }
        let full = self.html();
        let text = self.text();
        let spots = book_pictures::find_spacers(&text, pictures);
        let mut windows = Windows::new(full.clone(), text.len(), true);
        let field = number(&self.menu.get(&format!("{REFERENCE}._width"))).unwrap_or(300.0);
        let mut placed = Vec::new();
        for (picture, at) in pictures.iter().zip(spots) {
            let (Some(at), Some(image)) = (at, &picture.image) else {
                continue;
            };
            let end = at + picture.spacer.chars;
            let Some(page) = self.pages.iter().position(|&(s, e)| s <= at && end <= e) else {
                continue;
            };
            let s = self.pages[page].0;
            let (html, start) = windows.cover(self, s, end);
            self.cut(html.clone(), s - start, end - start);
            let Some(height) = number(&self.menu.get(&format!("{REFERENCE}.textHeight"))) else {
                continue;
            };
            // The picture's line: the spacer with the space before it
            // (a line is at least as tall as the text's own).
            let mut line_height = picture.spacer.height;
            if at > s && text[at - 1] == 0x20 {
                self.cut(html.clone(), at - 1 - start, end - start);
                if let Some(h) = number(&self.menu.get(&format!("{REFERENCE}.textHeight"))) {
                    line_height = h;
                }
            }
            let line = text[s..at]
                .iter()
                .rposition(|&c| matches!(c, 0x0a | 0x0d))
                .map_or(s, |i| s + i + 1);
            // A picture that starts its line sits at the line's start,
            // the space before its spacer after it; one after text
            // follows the text.
            let mut x = GUTTER;
            if line + 1 < at {
                self.cut(html, line - start, at - start);
                x += number(&self.menu.get(&format!("{REFERENCE}.textWidth"))).unwrap_or(0.0);
            }
            // A picture that would run off the page's right edge (after
            // the spaces that indent it) is moved in to fit.
            let x = x
                .min(field - GUTTER - f64::from(picture.size.0))
                .max(GUTTER);
            placed.push(Placed {
                page,
                x,
                y: GUTTER + (height - line_height).max(0.0),
                size: picture.size,
                image: Arc::clone(image),
            });
        }
        self.load(full);
        placed
    }

    /// Draws the pictures of page `page` over `px` (what the movie drew
    /// of it: premultiplied RGBA8, `size` pixels square, the stage from
    /// the top left).
    pub fn draw_pictures(&self, page: usize, px: &mut [u8], size: u32) {
        for p in self.pictures.iter().filter(|p| p.page == page) {
            book_pictures::blit(
                px,
                size,
                size,
                &p.image,
                (p.x.round() as i64, p.y.round() as i64, p.size.0, p.size.1),
            );
        }
    }

    /// How many pictures are laid on the pages (tests).
    pub fn picture_count(&self) -> usize {
        self.pictures.len()
    }

    /// Where the pictures of page `page` are: left, top, width, height
    /// on the stage (tests).
    pub fn picture_boxes(&self, page: usize) -> Vec<(f64, f64, u32, u32)> {
        self.pictures
            .iter()
            .filter(|p| p.page == page)
            .map(|p| (p.x, p.y, p.size.0, p.size.1))
            .collect()
    }

    /// The reference field's text, UTF-16.
    fn text(&mut self) -> Vec<u16> {
        match self.menu.get(&format!("{REFERENCE}.text")) {
            Value::String(s) => s.encode_utf16().collect(),
            _ => Vec::new(),
        }
    }

    /// The pages of the text in the reference field (held at a page's
    /// height), judged in windows of it or on all of it; the field keeps
    /// the text.
    fn layout(&mut self, windowed: bool) -> Vec<(usize, usize)> {
        // The text as the windows give it: the HTML read back (which ends
        // its last paragraph, `\r`, where the book's text may not), read
        // in and back until it reads back the same (the first read-back
        // can have a paragraph end more or less than the text it makes).
        let mut full = self.html();
        for _ in 0..4 {
            self.load(full.clone());
            let again = self.html();
            if again == full {
                break;
            }
            full = again;
        }
        self.load(full.clone());
        let text = self.text();
        let mut windows = Windows::new(full.clone(), text.len(), windowed);
        let mut pages = paginate(&text, |s, e| self.fits(&mut windows, s, e));
        self.load(full);
        // Offsets into the text the field holds.
        let len = self.text().len();
        for page in &mut pages {
            *page = (page.0.min(len), page.1.min(len));
        }
        pages
    }

    /// The book's pages judged each on the whole text, as the layout did
    /// before it judged them in windows (tests: the pages it gives must
    /// be these).
    pub fn whole_text_pages(&mut self) -> Vec<(usize, usize)> {
        if self.note {
            return self.pages.clone();
        }
        self.layout(false)
    }

    /// Whether the text from `s` to `e` (UTF-16 offsets) fits one page:
    /// the reference field gets a window of the text around it (see
    /// [`Windows`]), cut down to the page.
    fn fits(&mut self, windows: &mut Windows, s: usize, e: usize) -> bool {
        let (html, start) = windows.cover(self, s, e);
        self.cut(html, s - start, e - start);
        number(&self.menu.get(&format!("{REFERENCE}.maxscroll"))).is_none_or(|m| m <= 1.0)
    }

    /// Puts `html` in the reference field and cuts its text down to
    /// `s..e` (UTF-16 offsets into it).
    fn cut(&mut self, html: Value, s: usize, e: usize) {
        self.load(html);
        let length = number(&self.menu.get(&format!("{REFERENCE}.length"))).unwrap_or(0.0);
        let replace = format!("{REFERENCE}.replaceText");
        if (e as f64) < length {
            self.menu.invoke(
                &replace,
                &[num(e as f64), num(length), Value::String(String::new())],
            );
        }
        if s > 0 {
            self.menu.invoke(
                &replace,
                &[num(0), num(s as f64), Value::String(String::new())],
            );
        }
    }

    /// The reference field's HTML, which gives its text back when put in
    /// a field (see [`crate::bridge::without_image_spaces`]).
    fn html(&mut self) -> Value {
        self.menu.get(&format!("{REFERENCE}.htmlText"))
    }

    /// Puts `html` in the reference field, emptied first: the same HTML
    /// put over other text can make a paragraph end (`\r`) more.
    fn load(&mut self, html: Value) {
        if let Value::String(h) = &html {
            self.loaded += h.len();
        }
        let field = format!("{REFERENCE}.htmlText");
        self.menu.set(&field, Value::String(String::new()));
        self.menu.set(&field, html);
    }

    /// The HTML loaded into the reference field while laying out the last
    /// text, in bytes: the layout's cost, which grows with the text's
    /// length and not with its square (tests).
    pub fn layout_cost(&self) -> usize {
        self.loaded
    }

    /// The pages laid out, as UTF-16 offsets into the text.
    pub fn pages(&self) -> &[(usize, usize)] {
        &self.pages
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The page on the left (the first shown).
    pub fn left_page(&mut self) -> usize {
        number(&self.menu.get(&format!("{PAGES}.iLeftPageNumber")))
            .map_or(0, |n| n.max(0.0) as usize)
    }

    /// Turns `delta` pages (2 a spread for a book); false when there
    /// are none that way.
    pub fn turn(&mut self, delta: i32) -> bool {
        matches!(
            self.menu
                .invoke(&format!("{PAGES}.TurnPage"), &[num(delta)]),
            Value::Bool(true)
        )
    }

    /// Shows page `left + offset` alone, for drawing it. The movie's
    /// `ShowPageAtOffset` counts from the first page it keeps made
    /// (`iPageSetIndex`), which a turn moves only past its cache.
    pub fn show(&mut self, offset: usize) {
        let set = number(&self.menu.get(&format!("{PAGES}.iPageSetIndex"))).unwrap_or(0.0);
        let at = (self.left_page() + offset) as f64 - set;
        self.menu
            .invoke(&format!("{PAGES}.ShowPageAtOffset"), &[num(at)]);
    }

    /// The page the movie shows now (tests): its number, None when it
    /// shows none.
    pub fn shown_page(&mut self) -> Option<usize> {
        let count = number(&self.menu.get(&format!("{PAGES}.BookPages.length")))? as usize;
        (0..count).find_map(|i| {
            let page = format!("{PAGES}.BookPages.{i}");
            let visible = self.menu.get(&format!("{page}._visible")) == Value::Bool(true);
            let n = number(&self.menu.get(&format!("{page}.pageNum")))?;
            visible.then_some(n as usize)
        })
    }

    /// The text of the page shown at `left + offset` (tests).
    pub fn page_text(&mut self, offset: usize) -> Option<String> {
        let want = self.left_page() + offset;
        let count = number(&self.menu.get(&format!("{PAGES}.BookPages.length")))? as usize;
        (0..count).find_map(|i| {
            let page = format!("{PAGES}.BookPages.{i}");
            let n = number(&self.menu.get(&format!("{page}.pageNum")))?;
            (n as usize == want).then(|| {
                match self.menu.get(&format!("{page}.PageTextField.text")) {
                    Value::String(s) => s,
                    _ => String::new(),
                }
            })
        })
    }

    /// Before the menu closes (the movie's own bookkeeping).
    pub fn prep_for_close(&mut self) {
        self.menu.delegate("PrepForClose", &[]);
    }

    /// Runs the movie.
    pub fn update(&mut self, dt: std::time::Duration) {
        self.menu.advance(dt);
        self.menu.take_calls();
    }

    /// Draws the page shown (now: the movie does not know a page it
    /// was told to show changed the frame).
    pub fn render(&mut self) {
        self.menu.render_now();
    }
}

/// `text` with each CR LF (the data files' line ends) as one LF: a Flash
/// player breaks a line at each of the two. TODO(unverified): that
/// Scaleform breaks once.
pub fn one_newline(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Whitespace, where a line or a page may end. A no-break space is not:
/// it holds a picture's room ([`crate::book_pictures::SPACER`]).
fn is_space(c: u16) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0a | 0x0d)
}

/// Lays `text` (UTF-16) out into pages, as `[start, end)` offsets, with
/// `fits(start, end)` judging whether a page holds that much.
///
/// A line that starts with [`PAGE_BREAK`] ends a page where it starts
/// (an empty page when it is the page's first) and the next page starts
/// on the line after; a trailing break opens no page. Otherwise a page
/// takes all the words that fit, ending after the whitespace of the
/// last (judged without it, so a line's end does not count as another
/// line), and a word longer than a page gets one to itself.
pub fn paginate(text: &[u16], mut fits: impl FnMut(usize, usize) -> bool) -> Vec<(usize, usize)> {
    let tag: Vec<u16> = PAGE_BREAK.encode_utf16().collect();
    // The stretches between breaks.
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i + tag.len() <= text.len() {
        let line_start = i == 0 || matches!(text[i - 1], 0x0a | 0x0d);
        if line_start && text[i..i + tag.len()] == tag[..] {
            parts.push((start, i));
            i += tag.len();
            if matches!(text.get(i), Some(0x0a | 0x0d)) {
                i += 1;
            }
            start = i;
        } else {
            i += 1;
        }
    }
    let last = (start, text.len());
    if parts.is_empty() || text[start..].iter().any(|&c| !is_space(c)) {
        parts.push(last);
    }

    let trim = |e: usize, s: usize| {
        let mut e = e;
        while e > s && is_space(text[e - 1]) {
            e -= 1;
        }
        e
    };
    let mut pages = Vec::new();
    let mut hint: usize = 0;
    for (mut s, end) in parts {
        loop {
            if s >= end || trim(end, s) == s {
                pages.push((s, end.max(s)));
                break;
            }
            // Where the page may end: after each word (a position after
            // whitespace, before `end`), then at `end`; found only as
            // far as the search looks.
            let mut ends: Vec<usize> = Vec::new();
            let mut next = s + 1;
            let mut candidate = |k: usize, ends: &mut Vec<usize>| {
                while ends.len() <= k && next <= end {
                    if next == end || (is_space(text[next - 1]) && !is_space(text[next])) {
                        ends.push(next);
                    }
                    next += 1;
                }
                ends.get(k).copied()
            };
            // The last that fits (fitting is monotonic in the end): from
            // as many words as the last page took, gallop out until one
            // does not fit (or in until one does), then search between
            // the last two tried. A page like the last costs two
            // judgements, any page about twice the log of its words,
            // each over at most about twice the page.
            let (mut lo, mut hi) = (0, 0);
            let up = match hint.checked_sub(1).map(|k| (k, candidate(k, &mut ends))) {
                None => true,
                Some((_, None)) => {
                    hi = ends.len();
                    false
                }
                Some((k, Some(b))) if fits(s, trim(b, s)) => {
                    lo = k + 1;
                    true
                }
                Some((k, Some(_))) => {
                    hi = k;
                    let mut step = 1;
                    while hi > 0 {
                        let probe = hi.saturating_sub(step);
                        if fits(s, trim(ends[probe], s)) {
                            lo = probe + 1;
                            break;
                        }
                        hi = probe;
                        step *= 2;
                    }
                    false
                }
            };
            if up {
                let mut step = 1;
                loop {
                    let k = lo + step - 1;
                    match candidate(k, &mut ends) {
                        Some(b) if fits(s, trim(b, s)) => {
                            lo = k + 1;
                            step *= 2;
                        }
                        Some(_) => {
                            hi = k;
                            break;
                        }
                        None => {
                            hi = ends.len();
                            break;
                        }
                    }
                }
            }
            while lo < hi {
                let mid = (lo + hi) / 2;
                if fits(s, trim(ends[mid], s)) {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            // A word longer than a page gets one to itself.
            let e = ends[lo.max(1) - 1];
            hint = lo.max(1);
            pages.push((s, e));
            if e >= end {
                break;
            }
            s = e;
        }
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn texts(text: &str, pages: &[(usize, usize)]) -> Vec<String> {
        let t = u(text);
        pages
            .iter()
            .map(|&(s, e)| String::from_utf16_lossy(&t[s..e]))
            .collect()
    }

    /// A page holds `n` characters (whitespace included).
    fn holds(n: usize) -> impl FnMut(usize, usize) -> bool {
        move |s, e| e - s <= n
    }

    #[test]
    fn a_break_ends_a_page_and_one_first_leaves_it_empty() {
        let text = "[pagebreak]\rTitle\rBy someone\r[pagebreak]\rOnce upon a time";
        let pages = paginate(&u(text), holds(100));
        assert_eq!(
            texts(text, &pages),
            ["", "Title\rBy someone\r", "Once upon a time"]
        );
    }

    #[test]
    fn a_page_takes_the_words_that_fit() {
        let text = "one two three four five";
        let pages = paginate(&u(text), holds(9));
        assert_eq!(texts(text, &pages), ["one two ", "three ", "four five"]);
    }

    #[test]
    fn a_word_longer_than_a_page_gets_one_and_a_trailing_break_none() {
        let text = "abcdefghij kl\r[pagebreak]\r";
        let pages = paginate(&u(text), holds(4));
        assert_eq!(texts(text, &pages), ["abcdefghij ", "kl\r"]);
        assert_eq!(paginate(&u(""), holds(4)), [(0, 0)]);
    }

    #[test]
    fn a_line_end_is_one_break() {
        assert_eq!(one_newline("a\r\n\r\nb\nc\r"), "a\n\nb\nc\r");
    }

    #[test]
    fn a_break_inside_a_line_is_text() {
        let text = "see [pagebreak] here";
        assert_eq!(paginate(&u(text), holds(100)), [(0, text.len())]);
    }

    #[test]
    fn a_long_text_costs_a_few_judgements_a_page_each_near_the_page() {
        // 180K characters of words, 44 (396 characters) to a page: every
        // judgement looks
        // at most about two pages past the page's start, and a page
        // takes a few judgements, however long the text.
        let words: Vec<String> = (0..20_000).map(|i| format!("w{:07}", i)).collect();
        let text = u(&words.join(" "));
        let (mut calls, mut widest) = (0, 0);
        let pages = paginate(&text, |s, e| {
            calls += 1;
            widest = widest.max(e - s);
            e - s <= 400
        });
        assert_eq!(pages.len(), text.len().div_ceil(396), "{:?}", &pages[..3]);
        assert!(pages[..pages.len() - 1].iter().all(|&(s, e)| e - s == 396));
        assert!(widest <= 2 * 400 + 16, "{widest}");
        // Pages alike: two judgements each (the last page's words fit,
        // one more does not).
        assert!(calls <= 2 * pages.len() + 16, "{calls}");
        // The pages cover the text in order with nothing lost.
        assert_eq!(pages[0].0, 0);
        assert_eq!(pages.last().unwrap().1, text.len());
        assert!(pages.windows(2).all(|w| w[0].1 == w[1].0));
    }

    #[test]
    fn pages_of_any_length_are_the_longest_that_fit() {
        // Pages that hold 3 to 40 characters by turns, over words of
        // varied length: each page is the most words that fit (one word
        // when none does), whatever the last page took.
        let words: Vec<String> = (0..400).map(|i| "x".repeat(1 + i * 7 % 11)).collect();
        let text = u(&words.join(" "));
        let caps = [3, 40, 9, 25, 4, 33, 12];
        let cap_at = |s: usize| caps[s % caps.len()];
        let pages = paginate(&text, |s, e| e - s <= cap_at(s));
        assert_eq!(pages.last().unwrap().1, text.len());
        for w in pages.windows(2) {
            let (s, e) = w[0];
            assert_eq!(e, w[1].0);
            let page = String::from_utf16_lossy(&text[s..e]);
            let fit = page.trim_end().len();
            let words = page.split_whitespace().count();
            assert!(fit <= cap_at(s) || words == 1, "{page:?}");
            // One more word would not fit.
            let more = String::from_utf16_lossy(&text[s..w[1].1]);
            let next: Vec<&str> = more.split_whitespace().take(words + 1).collect();
            assert!(next.join(" ").len() > cap_at(s), "{page:?}");
        }
    }
}
