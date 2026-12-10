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
//! fit or at a line that starts with `[pagebreak]`, and the next starts
//! on the line after. A note has one page. Each page is then a copy of
//! the reference field cut down with `replaceText` to its lines,
//! between `getLineOffset(getLineIndexAtPoint(0, pageTop))` and the
//! same at its bottom; `ShowPageAtOffset(k)` shows page `left + k`.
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
//! (`img://Textures/Interface/Books/…`) are missing.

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

/// The book menu's bottom bar (`bookmenu.swf`).
pub struct BookMenu {
    menu: Menu,
    open: bool,
    initialized: bool,
    take: bool,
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
            events: Vec::new(),
            drawn: None,
        }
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
        self.menu.delegate(
            "ShowTakeButton",
            &[take.is_some().into(), take.unwrap_or(false).into()],
        );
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

/// `html` as read back from a text field, less the space Ruffle writes
/// after each `<IMG>` tag. The image is one character of the field's
/// text (a space) and its tag makes it anew when the HTML is read in,
/// but the getter writes that character out too, so the text read back
/// in would have one space more per image each time.
fn without_image_spaces(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find("<IMG ") {
        let Some(close) = rest[i..].find('>') else {
            break;
        };
        let after = i + close + 1;
        out.push_str(&rest[..after]);
        rest = &rest[after..];
        rest = rest.strip_prefix(' ').unwrap_or(rest);
    }
    out.push_str(rest);
    out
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
        self.note = note;
        self.loaded = 0;
        self.menu.delegate(
            "SetBookText",
            &[Value::String(one_newline(html)), note.into()],
        );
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
        self.pages.len()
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
        // its last paragraph, `\r`, where the book's text may not).
        let full = self.html();
        self.menu
            .set(&format!("{REFERENCE}.htmlText"), full.clone());
        let text = self.text();
        let mut windows = Windows::new(full.clone(), text.len(), windowed);
        let pages = paginate(&text, |s, e| self.fits(&mut windows, s, e));
        self.menu.set(&format!("{REFERENCE}.htmlText"), full);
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
    /// a field (see [`without_image_spaces`]).
    fn html(&mut self) -> Value {
        match self.menu.get(&format!("{REFERENCE}.htmlText")) {
            Value::String(h) => Value::String(without_image_spaces(&h)),
            v => v,
        }
    }

    /// Puts `html` in the reference field.
    fn load(&mut self, html: Value) {
        if let Value::String(h) = &html {
            self.loaded += h.len();
        }
        self.menu.set(&format!("{REFERENCE}.htmlText"), html);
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

fn is_space(c: u16) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0a | 0x0d | 0xa0)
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

    #[test]
    fn the_space_after_an_image_tag_read_back_is_dropped() {
        let read = "<P>ab<FONT SIZE=\"2\"><IMG SRC=\"img://a.png\">  </FONT>cd \
                    <IMG SRC=\"img://b.png\"></P>";
        assert_eq!(
            without_image_spaces(read),
            "<P>ab<FONT SIZE=\"2\"><IMG SRC=\"img://a.png\"> </FONT>cd \
             <IMG SRC=\"img://b.png\"></P>"
        );
        assert_eq!(without_image_spaces("<P>a  b</P>"), "<P>a  b</P>");
    }
}
