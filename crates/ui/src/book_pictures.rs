//! Pictures in books: `<img src='img://Textures/Interface/Books/…png'>` in
//! a book's text (a map, a painting, the illuminated letter that opens a
//! paragraph).
//!
//! Ruffle lays an `<img>` out as one space of size 2, so the text runs
//! over the place a picture goes and nothing is drawn. The host does both
//! halves. Before the text goes to the movie, each `<img>` becomes a
//! *spacer*, a run of no-break spaces ([`SPACER`]) in a font size whose
//! line is as tall as the picture and as wide as it, so the movie's own
//! layout and pagination (see [`crate::book_menu`]) leave the room. A
//! plain space goes before it ([`Spacer::html`]): when a line wraps,
//! Ruffle starts the next with the height of the font its *first* span
//! had, so a line that began with the spacer would make every line after
//! it as tall as the picture (or, with a small first span, as short as
//! it), and the end of a paragraph takes the format of its first span.
//! Once the pages are laid out the host measures where each spacer fell
//! and draws the picture there ([`blit`]) over what the movie drew.
//!
//! The picture's size is its `width` and `height` (a Flash player scales
//! the picture to them). Without them it is the image's own, scaled by
//! [`UNSIZED_SCALE`] (and by no more than fits a page), and with one of
//! the two the other keeps the image's proportions. A picture larger
//! than a page's text area ([`MAX_WIDTH`]×[`MAX_HEIGHT`]) is drawn at its
//! size and cut by the page, as the Creation Kit tutorials on book
//! images say ("a larger picture will still be displayed but all the
//! pixels out of the 296x471 area will be hidden"); its spacer is no
//! larger than the area.
//! TODO(unverified): the scale of a picture with no size (the vanilla
//! illuminated letters are 234×196 and 145×197 and have none; a third
//! of that matches the 80×61 letter of the old-style `<IMG>` in
//! Tolfdir's Book), and that a picture's bottom sits on the line's
//! bottom edge, not its baseline.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// The character a spacer is made of. It has to be a no-break space
/// because Ruffle gives no other blank character a width; the layout
/// then never ends a line or a page inside a spacer.
pub const SPACER: char = '\u{a0}';
/// The most pictures one book has: the tags after them stay as they are
/// (Ruffle's one space).
pub const MAX_PICTURES: usize = 128;
/// The most unique images one book decodes (and, in all, [`MAX_BOOK_PIXELS`]).
pub const MAX_IMAGES: usize = 32;
/// A page's text area: the widest and tallest a spacer is.
pub const MAX_WIDTH: u32 = 296;
pub const MAX_HEIGHT: u32 = 471;
/// The largest a picture's side is drawn (what is off the page is cut).
const MAX_SIDE_DRAWN: f64 = 4096.0;
/// What a picture with no size is scaled by.
pub const UNSIZED_SCALE: f64 = 1.0 / 3.0;
/// The largest an image's side or its area is decoded: more is refused,
/// so a book cannot make the game allocate without end.
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 4 << 20;
/// The most pixels all of a book's images have: 64 MB decoded.
const MAX_BOOK_PIXELS: u64 = 16 << 20;
/// The tallest font size a spacer is made in.
const MAX_FONT: u32 = 400;
/// The size of the small spaces that fill out a spacer's width.
const FILLER_FONT: u32 = 4;
/// The most characters in one spacer.
const MAX_SPACER: usize = 700;

/// An `<img>` tag in a book's text.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageTag {
    /// Where the tag is in the text (bytes).
    pub range: Range<usize>,
    /// `src`, as written.
    pub src: String,
    pub width: Option<f64>,
    pub height: Option<f64>,
}

/// The `<img>` tags in `html` (at most [`MAX_PICTURES`]), in order. Tags
/// are read as leniently as the books are written: any case, `'`, `"`
/// or no quotes around a value, a quote left open.
pub fn find_images(html: &str) -> Vec<ImageTag> {
    let lower = html.to_ascii_lowercase();
    let mut tags = Vec::new();
    let mut from = 0;
    while tags.len() < MAX_PICTURES
        && let Some(p) = lower[from..].find("<img")
    {
        let start = from + p;
        let after = start + 4;
        from = after;
        if !matches!(
            lower.as_bytes().get(after),
            Some(b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>')
        ) {
            continue;
        }
        let Some(close) = html[after..].find('>') else {
            break;
        };
        let end = after + close + 1;
        let mut tag = ImageTag {
            range: start..end,
            src: String::new(),
            width: None,
            height: None,
        };
        for (name, value) in attributes(&html[after..end - 1]) {
            match name.as_str() {
                "src" => tag.src = value,
                "width" => tag.width = length(&value),
                "height" => tag.height = length(&value),
                _ => {}
            }
        }
        tags.push(tag);
        from = end;
    }
    tags
}

/// A tag's `name=value` pairs, the names in lower case.
fn attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(rest.len());
        let name = rest[..name_end].to_ascii_lowercase();
        rest = rest[name_end..].trim_start();
        if name.is_empty() && rest.is_empty() {
            break;
        }
        let mut value = String::new();
        if let Some(r) = rest.strip_prefix('=') {
            let r = r.trim_start();
            match r.chars().next() {
                Some(q @ ('\'' | '"')) => {
                    let r = &r[1..];
                    match r.find(q) {
                        Some(i) => {
                            value = r[..i].to_string();
                            rest = &r[i + 1..];
                        }
                        // A quote left open (the tag's `>` ends it).
                        None => {
                            value = r.trim_end_matches(['\'', '"']).to_string();
                            rest = "";
                        }
                    }
                }
                _ => {
                    let end = r.find(char::is_whitespace).unwrap_or(r.len());
                    value = r[..end].to_string();
                    rest = &r[end..];
                }
            }
        }
        if !name.is_empty() {
            out.push((name, value));
        } else if rest.is_empty() {
            break;
        }
    }
    out
}

/// A `width`/`height` value (`80`, `80px`): positive and finite.
fn length(v: &str) -> Option<f64> {
    let n: f64 = v.trim().trim_end_matches("px").trim().parse().ok()?;
    (n.is_finite() && n > 0.0).then_some(n)
}

/// The path of the texture an `img://` source names, as the files are
/// looked up (lower case, `/`); None for other sources (a Flash player
/// finds those relative to the movie, which has no such files).
pub fn texture_path(src: &str) -> Option<String> {
    let src = src.trim();
    let (scheme, rest) = src.split_at_checked(6)?;
    if !scheme.eq_ignore_ascii_case("img://") {
        return None;
    }
    let path = rest.replace('\\', "/").to_ascii_lowercase();
    let path = path.trim_start_matches('/');
    (!path.is_empty() && !path.split('/').any(|p| p == "..")).then(|| path.to_string())
}

/// The box a picture is drawn in: its `width` and `height`, or the
/// image's own size scaled (see the module docs); whole pixels, at least
/// one. None when there is neither a size nor an image to take one from.
pub fn box_size(
    width: Option<f64>,
    height: Option<f64>,
    native: Option<(u32, u32)>,
) -> Option<(u32, u32)> {
    let ratio = native.map(|(w, h)| f64::from(w) / f64::from(h.max(1)));
    let (w, h) = match (width, height, native) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, _) => (w, w / ratio?),
        (None, Some(h), _) => (h * ratio?, h),
        (None, None, Some((w, h))) => {
            let (mut w, mut h) = (f64::from(w) * UNSIZED_SCALE, f64::from(h) * UNSIZED_SCALE);
            // A big image is scaled down to the page.
            let k = (f64::from(MAX_WIDTH) / w)
                .min(f64::from(MAX_HEIGHT) / h)
                .min(1.0);
            w *= k;
            h *= k;
            (w, h)
        }
        (None, None, None) => return None,
    };
    if !(w.is_finite() && h.is_finite()) {
        return None;
    }
    let clamp = |v: f64| v.round().clamp(1.0, MAX_SIDE_DRAWN) as u32;
    Some((clamp(w), clamp(h)))
}

/// A decoded image: RGBA8, premultiplied (what the movie draws).
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// A PNG decoded; None when it is not one or is bigger than
/// [`MAX_SIDE`] / [`MAX_PIXELS`].
pub fn decode_png(bytes: &[u8]) -> Option<Image> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (color, depth) = reader.output_color_type();
    if depth != png::BitDepth::Eight {
        return None;
    }
    let data = buf.get(..info.buffer_size())?;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    let mut push = |r: u8, g: u8, b: u8, a: u8| {
        let k = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        pixels.extend_from_slice(&[k(r), k(g), k(b), a]);
    };
    match color {
        png::ColorType::Rgba => data
            .as_chunks::<4>()
            .0
            .iter()
            .for_each(|p| push(p[0], p[1], p[2], p[3])),
        png::ColorType::Rgb => data
            .as_chunks::<3>()
            .0
            .iter()
            .for_each(|p| push(p[0], p[1], p[2], 255)),
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>()
            .0
            .iter()
            .for_each(|p| push(p[0], p[0], p[0], p[1])),
        png::ColorType::Grayscale => data.iter().for_each(|&g| push(g, g, g, 255)),
        png::ColorType::Indexed => return None,
    }
    (pixels.len() == width as usize * height as usize * 4).then_some(Image {
        width,
        height,
        pixels,
    })
}

/// Draws `image` scaled into the `w`×`h` box at (`x`, `y`) of `dst`
/// (premultiplied RGBA8, `dst_w`×`dst_h`), over what is there; what falls
/// outside `dst` is not drawn. Each pixel takes the average of the
/// image pixels it covers.
pub fn blit(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    image: &Image,
    (x, y, w, h): (i64, i64, u32, u32),
) {
    if w == 0
        || h == 0
        || image.width == 0
        || image.height == 0
        || dst.len() < dst_w as usize * dst_h as usize * 4
        || image.pixels.len() < image.width as usize * image.height as usize * 4
    {
        return;
    }
    let sx = f64::from(image.width) / f64::from(w);
    let sy = f64::from(image.height) / f64::from(h);
    // Only the part of the box on the page is walked.
    let rows = (-y).max(0)..i64::from(h).min(i64::from(dst_h) - y);
    let columns = (-x).max(0)..i64::from(w).min(i64::from(dst_w) - x);
    for oy in rows {
        let py = y + oy;
        let (y0, y1) = span(oy as f64 * sy, sy, image.height);
        for ox in columns.clone() {
            let px = x + ox;
            let (x0, x1) = span(ox as f64 * sx, sx, image.width);
            let mut sum = [0u32; 4];
            for iy in y0..y1 {
                for ix in x0..x1 {
                    let i = (iy as usize * image.width as usize + ix as usize) * 4;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u32::from(image.pixels[i + c]);
                    }
                }
            }
            let n = (x1 - x0) * (y1 - y0);
            let src = sum.map(|s| ((s + n / 2) / n) as u8);
            let i = (py as usize * dst_w as usize + px as usize) * 4;
            let keep = 255 - u32::from(src[3]);
            for c in 0..4 {
                let under = (u32::from(dst[i + c]) * keep + 127) / 255;
                dst[i + c] = (u32::from(src[c]) + under).min(255) as u8;
            }
        }
    }
}

/// The source pixels `start..start + len` covers, at least one, inside
/// `limit`.
fn span(start: f64, len: f64, limit: u32) -> (u32, u32) {
    let a = (start.floor() as u32).min(limit - 1);
    let b = ((start + len).ceil() as u32).clamp(a + 1, limit);
    (a, b)
}

/// What the spacers' sizes are measured with: the width and height
/// (`textWidth`, `textHeight`) the text field gives an HTML text laid
/// out on one line; None when it cannot say.
pub type Measure<'a> = dyn FnMut(&str) -> Option<(f64, f64)> + 'a;

/// A spacer: the HTML that holds a picture's room in the text.
#[derive(Debug, Clone, PartialEq)]
pub struct Spacer {
    /// A plain space (in the text's own format) and the runs of no-break
    /// spaces; `chars` counts the latter, which follow the space.
    pub html: String,
    /// Its characters in the text.
    pub chars: usize,
    /// What it measures.
    pub width: f64,
    pub height: f64,
}

/// Makes spacers, learning the font's metrics by measuring.
pub struct Spacers<'a> {
    measure: &'a mut Measure<'a>,
    heights: HashMap<u32, f64>,
    advances: HashMap<u32, f64>,
    made: HashMap<(u32, u32), Option<Spacer>>,
}

fn run(size: u32, n: usize) -> String {
    format!("<font size='{size}'>{}</font>", "&#160;".repeat(n))
}

impl<'a> Spacers<'a> {
    pub fn new(measure: &'a mut Measure<'a>) -> Spacers<'a> {
        Spacers {
            measure,
            heights: HashMap::new(),
            advances: HashMap::new(),
            made: HashMap::new(),
        }
    }

    /// The line height at font size `size`.
    fn height(&mut self, size: u32) -> Option<f64> {
        if let Some(&h) = self.heights.get(&size) {
            return Some(h);
        }
        let h = (self.measure)(&run(size, 1))?.1;
        self.heights.insert(size, h);
        Some(h)
    }

    /// How wide one space is at `size` (measured on a few, as widths are
    /// whole pixels).
    fn advance(&mut self, size: u32) -> Option<f64> {
        if let Some(&a) = self.advances.get(&size) {
            return Some(a);
        }
        let n = (240.0 / (0.5 * f64::from(size))).clamp(1.0, 64.0) as usize;
        let a = (self.measure)(&run(size, n))?.0 / n as f64;
        self.advances.insert(size, a);
        (a > 0.0).then_some(a)
    }

    /// A spacer `w` wide and (at most) `h` tall. The font size is the
    /// largest whose line is no taller than `h`; the width is made of as
    /// many of those spaces as fit and small ones for the rest.
    pub fn make(&mut self, w: u32, h: u32) -> Option<Spacer> {
        if let Some(s) = self.made.get(&(w, h)) {
            return s.clone();
        }
        let s = self.build(w, h);
        self.made.insert((w, h), s.clone());
        s
    }

    fn build(&mut self, w: u32, h: u32) -> Option<Spacer> {
        let (w, h) = (f64::from(w), f64::from(h));
        // The largest size whose line is no taller than `h` (a line
        // grows with the size).
        let (mut lo, mut hi) = (1, MAX_FONT);
        if self.height(lo)? > h {
            hi = lo;
        }
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if self.height(mid)? <= h {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let size = lo;
        let a = self.advance(size)?;
        let small = self.advance(FILLER_FONT)?;
        let n = (((w - small) / a).floor() as usize).clamp(1, MAX_SPACER - 1);
        let rest = (w - n as f64 * a).max(0.0);
        let mut m = ((rest / small).round() as usize).clamp(1, MAX_SPACER - n);
        let build = |m: usize| format!("{}{}", run(FILLER_FONT, m), run(size, n));
        let mut html = build(m);
        let (mut width, mut height) = (self.measure)(&html)?;
        // One correction for what the rounding left.
        let off = ((w - width) / small).round();
        if off != 0.0 {
            m = (m as f64 + off).clamp(1.0, (MAX_SPACER - n) as f64) as usize;
            html = build(m);
            (width, height) = (self.measure)(&html)?;
        }
        let html = format!(" {html}");
        Some(Spacer {
            html,
            chars: n + m,
            width,
            height,
        })
    }
}

/// A picture of a book: where its spacer is and what it draws.
#[derive(Debug, Clone)]
pub struct Picture {
    pub spacer: Spacer,
    /// The box it is drawn in (the page cuts what is off it).
    pub size: (u32, u32),
    /// None when the image could not be read (the spacer stays blank).
    pub image: Option<Arc<Image>>,
}

/// A book's text with its `<img>` tags made spacers, and the pictures
/// they stand for in the order of the tags.
pub struct Prepared {
    pub html: String,
    pub pictures: Vec<Picture>,
}

/// Replaces the `<img>` tags of `html` with spacers. `read` gives the
/// bytes of a texture by its path. A tag with no size and no image to
/// take one from is dropped.
pub fn prepare(
    html: &str,
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    spacers: &mut Spacers<'_>,
) -> Prepared {
    let tags = find_images(html);
    let mut out = String::with_capacity(html.len());
    let mut pictures = Vec::new();
    let mut images: HashMap<String, Option<Arc<Image>>> = HashMap::new();
    let mut pixels_used = 0u64;
    let mut last = 0;
    for tag in tags {
        out.push_str(&html[last..tag.range.start]);
        last = tag.range.end;
        let image = texture_path(&tag.src).and_then(|path| {
            if !images.contains_key(&path) && images.len() >= MAX_IMAGES {
                return None;
            }
            images
                .entry(path.clone())
                .or_insert_with(|| {
                    let image = read(&path).and_then(|b| decode_png(&b))?;
                    let pixels = u64::from(image.width) * u64::from(image.height);
                    pixels_used += pixels;
                    (pixels_used <= MAX_BOOK_PIXELS).then(|| Arc::new(image))
                })
                .clone()
        });
        let native = image.as_ref().map(|i| (i.width, i.height));
        let Some((w, h)) = box_size(tag.width, tag.height, native) else {
            continue;
        };
        let Some(spacer) = spacers.make(w.min(MAX_WIDTH), h.min(MAX_HEIGHT)) else {
            continue;
        };
        out.push_str(&spacer.html);
        pictures.push(Picture {
            spacer,
            size: (w, h),
            image,
        });
    }
    out.push_str(&html[last..]);
    Prepared {
        html: out,
        pictures,
    }
}

/// Where the spacers of `pictures` are in `text` (UTF-16 offsets), in
/// order: each is that many [`SPACER`]s, the first such run after the
/// last. None for a picture whose spacer is not there (the text the
/// movie shows is not what was given it).
pub fn find_spacers(text: &[u16], pictures: &[Picture]) -> Vec<Option<usize>> {
    let mut from = 0;
    pictures
        .iter()
        .map(|p| {
            let n = p.spacer.chars;
            let mut run = 0;
            for (i, &c) in text.iter().enumerate().skip(from) {
                run = if c == SPACER as u16 { run + 1 } else { 0 };
                if run == n {
                    from = i + 1;
                    return Some(i + 1 - n);
                }
            }
            None
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_read_as_the_books_write_them() {
        let html = "a <img src='img://Textures/A.png' height='471' width='296'> b \
                    <IMG src=\"img://x.png\" width=80 HEIGHT=61>c<img src='img://y.png\"> d \
                    <imgx src='z'> <img src='img://w.png' WIDTH='33px'/>";
        let tags = find_images(html);
        assert_eq!(tags.len(), 4);
        assert_eq!(
            &html[tags[0].range.clone()],
            "<img src='img://Textures/A.png' height='471' width='296'>"
        );
        assert_eq!(tags[0].src, "img://Textures/A.png");
        assert_eq!((tags[0].width, tags[0].height), (Some(296.0), Some(471.0)));
        assert_eq!(tags[1].src, "img://x.png");
        assert_eq!((tags[1].width, tags[1].height), (Some(80.0), Some(61.0)));
        // A quote left open runs to the tag's end.
        assert_eq!(tags[2].src, "img://y.png");
        assert_eq!((tags[2].width, tags[2].height), (None, None));
        assert_eq!(tags[3].src, "img://w.png");
        assert_eq!(tags[3].width, Some(33.0));
    }

    #[test]
    fn a_tag_with_no_end_or_a_bad_size_is_no_picture() {
        assert!(find_images("text <img src='img://a.png'").is_empty());
        let t = find_images("<img src='img://a.png' width='-4' height='nan'>");
        assert_eq!((t[0].width, t[0].height), (None, None));
        let many = "<img src='img://a.png'>".repeat(MAX_PICTURES + 10);
        assert_eq!(find_images(&many).len(), MAX_PICTURES);
    }

    #[test]
    fn only_img_sources_name_textures() {
        assert_eq!(
            texture_path("img://Textures\\Interface/Books/A_letter.png").as_deref(),
            Some("textures/interface/books/a_letter.png")
        );
        assert_eq!(texture_path("IMG://x.png").as_deref(), Some("x.png"));
        assert_eq!(texture_path("Book/fancy_font/d_80x61.dds"), None);
        assert_eq!(texture_path("img://../secret.png"), None);
        assert_eq!(texture_path("img://"), None);
    }

    #[test]
    fn a_picture_takes_its_size_or_the_images_scaled() {
        // Both given: those.
        assert_eq!(box_size(Some(296.0), Some(471.0), None), Some((296, 471)));
        // One given: the image's proportions.
        assert_eq!(
            box_size(Some(100.0), None, Some((200, 50))),
            Some((100, 25))
        );
        assert_eq!(
            box_size(None, Some(50.0), Some((200, 100))),
            Some((100, 50))
        );
        // None given: a third of the image's.
        assert_eq!(box_size(None, None, Some((234, 195))), Some((78, 65)));
        // A big image is scaled down to the page.
        assert_eq!(box_size(None, None, Some((2400, 2400))), Some((296, 296)));
        // Nothing to go by, or too much: nothing / the page.
        assert_eq!(box_size(None, None, None), None);
        assert_eq!(box_size(Some(100.0), None, None), None);
        assert_eq!(box_size(Some(300.0), Some(300.0), None), Some((300, 300)));
        assert_eq!(box_size(Some(5e6), Some(9e9), None), Some((4096, 4096)));
        assert_eq!(box_size(Some(0.2), Some(0.2), None), Some((1, 1)));
    }

    fn png_of(width: u32, height: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, width, height);
        e.set_color(color);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(data).unwrap();
        out
    }

    #[test]
    fn a_png_is_decoded_premultiplied() {
        let rgba = png_of(
            2,
            1,
            png::ColorType::Rgba,
            &[200, 100, 50, 255, 200, 100, 50, 128],
        );
        let image = decode_png(&rgba).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(&image.pixels[..4], &[200, 100, 50, 255]);
        assert_eq!(&image.pixels[4..], &[100, 50, 25, 128]);
        let gray = decode_png(&png_of(1, 1, png::ColorType::Grayscale, &[90])).unwrap();
        assert_eq!(gray.pixels, [90, 90, 90, 255]);
        let rgb = decode_png(&png_of(1, 1, png::ColorType::Rgb, &[1, 2, 3])).unwrap();
        assert_eq!(rgb.pixels, [1, 2, 3, 255]);
    }

    #[test]
    fn a_broken_or_huge_png_is_refused() {
        assert_eq!(decode_png(b"not a png"), None);
        assert_eq!(decode_png(&[]), None);
        let png = png_of(1, 1, png::ColorType::Rgba, &[1, 2, 3, 4]);
        assert_eq!(decode_png(&png[..png.len() / 2]), None);
        // Too big a side.
        let wide = png_of(
            MAX_SIDE + 1,
            1,
            png::ColorType::Grayscale,
            &vec![0; MAX_SIDE as usize + 1],
        );
        assert_eq!(decode_png(&wide), None);
        let ok = png_of(
            MAX_SIDE,
            1,
            png::ColorType::Grayscale,
            &vec![0; MAX_SIDE as usize],
        );
        assert!(decode_png(&ok).is_some());
    }

    fn solid(width: u32, height: u32, px: [u8; 4]) -> Image {
        Image {
            width,
            height,
            pixels: px.repeat((width * height) as usize),
        }
    }

    #[test]
    fn a_picture_is_drawn_over_the_page_where_it_goes_and_only_there() {
        let mut dst = vec![0u8; 8 * 8 * 4];
        blit(
            &mut dst,
            8,
            8,
            &solid(2, 2, [10, 20, 30, 255]),
            (2, 3, 4, 2),
        );
        let at = |x: usize, y: usize| &dst[(y * 8 + x) * 4..][..4];
        assert_eq!(at(2, 3), [10, 20, 30, 255]);
        assert_eq!(at(5, 4), [10, 20, 30, 255]);
        assert_eq!(at(1, 3), [0; 4]);
        assert_eq!(at(6, 3), [0; 4]);
        assert_eq!(at(2, 2), [0; 4]);
        assert_eq!(at(2, 5), [0; 4]);
    }

    #[test]
    fn a_picture_is_clipped_by_the_page_not_scaled_by_it() {
        let mut dst = vec![0u8; 4 * 4 * 4];
        // Half off the left and top, and a box far larger than the page.
        blit(&mut dst, 4, 4, &solid(1, 1, [9, 9, 9, 255]), (-2, -2, 4, 4));
        let lit = dst.chunks(4).filter(|p| p[3] == 255).count();
        assert_eq!(lit, 4);
        blit(
            &mut dst,
            4,
            4,
            &solid(1, 1, [1, 1, 1, 255]),
            (1_000_000, -5, u32::MAX / 2, 3),
        );
        blit(&mut dst, 4, 4, &solid(1, 1, [1, 1, 1, 255]), (0, 0, 0, 5));
        assert_eq!(dst.chunks(4).filter(|p| p[3] == 255).count(), 4);
    }

    #[test]
    fn a_translucent_picture_lets_the_page_through() {
        // Premultiplied: half transparent black over white-ish text.
        let mut dst = [200, 200, 200, 255];
        blit(&mut dst, 1, 1, &solid(1, 1, [0, 0, 0, 128]), (0, 0, 1, 1));
        assert_eq!(dst, [100, 100, 100, 255]);
    }

    #[test]
    fn a_shrunk_picture_averages_the_pixels_it_covers() {
        let image = Image {
            width: 2,
            height: 1,
            pixels: vec![255, 0, 0, 255, 0, 0, 255, 255],
        };
        let mut dst = [0u8; 4];
        blit(&mut dst, 1, 1, &image, (0, 0, 1, 1));
        assert_eq!(dst, [128, 0, 128, 255]);
    }

    /// A font whose spaces are `0.47·size` wide in whole pixels and whose
    /// lines are `1.37·size` high, as measured from the book font.
    fn font(html: &str) -> Option<(f64, f64)> {
        let mut width = 0.0;
        let mut height: f64 = 0.0;
        for part in html.split("</font>").filter(|p| !p.is_empty()) {
            let size: f64 = part
                .split("size='")
                .nth(1)?
                .split('\'')
                .next()?
                .parse()
                .ok()?;
            let n = part.matches("&#160;").count() as f64;
            width += (n * 0.47 * size).round();
            height = height.max((1.37 * size).round());
        }
        Some((width, height))
    }

    #[test]
    fn a_spacer_is_as_wide_as_the_picture_and_no_taller() {
        let mut measure = font;
        let mut spacers = Spacers::new(&mut measure);
        for (w, h) in [
            (296, 471),
            (78, 65),
            (33, 64),
            (290, 389),
            (128, 171),
            (5, 5),
        ] {
            let s = spacers.make(w, h).unwrap();
            assert!(
                s.height <= f64::from(h) && s.height >= f64::from(h) - 2.0,
                "{w}x{h}: {s:?}"
            );
            assert!((s.width - f64::from(w)).abs() <= 2.0, "{w}x{h}: {s:?}");
            assert_eq!(s.html.matches("&#160;").count(), s.chars);
        }
        // The same size is made once.
        assert_eq!(spacers.make(78, 65), spacers.make(78, 65));
    }

    #[test]
    fn a_spacer_has_a_bounded_length() {
        let mut measure = font;
        let mut spacers = Spacers::new(&mut measure);
        let s = spacers.make(296, 1).unwrap();
        assert!(s.chars <= MAX_SPACER, "{}", s.chars);
        // A font that cannot be measured makes none.
        let mut none = |_: &str| None;
        assert_eq!(Spacers::new(&mut none).make(10, 10), None);
    }

    #[test]
    fn tags_become_spacers_and_unknown_pictures_are_dropped() {
        let png = png_of(30, 20, png::ColorType::Rgba, &[255; 30 * 20 * 4]);
        let mut read = |path: &str| (path == "textures/a.png").then(|| png.clone());
        let mut measure = font;
        let mut spacers = Spacers::new(&mut measure);
        let html = "x<img src='img://Textures/a.png'>y<img src='img://nope.png'>z\
                    <img src='img://nope.png' width='10' height='20'>w";
        let p = prepare(html, &mut read, &mut spacers);
        // The first by its image (a third of it), the second has no size
        // and no image, the third is a blank box.
        assert_eq!(p.pictures.len(), 2);
        assert_eq!(p.pictures[0].size, (10, 7));
        assert!(p.pictures[0].image.is_some());
        assert_eq!(p.pictures[1].size, (10, 20));
        assert!(p.pictures[1].image.is_none());
        assert!(!p.html.contains("<img"));
        assert!(p.html.starts_with('x') && p.html.ends_with('w'));
        assert!(p.html.contains(&p.pictures[0].spacer.html));
    }

    #[test]
    fn a_picture_larger_than_the_page_is_drawn_whole_and_has_a_page_sized_spacer() {
        let mut read = |_: &str| None;
        let mut measure = font;
        let mut spacers = Spacers::new(&mut measure);
        let p = prepare(
            "<img src='img://a.png' width='300' height='600'>",
            &mut read,
            &mut spacers,
        );
        assert_eq!(p.pictures[0].size, (300, 600));
        let s = &p.pictures[0].spacer;
        assert!(s.width <= f64::from(MAX_WIDTH) + 2.0 && s.height <= f64::from(MAX_HEIGHT));
    }

    #[test]
    fn a_book_decodes_a_bounded_number_of_images() {
        let png = png_of(4, 4, png::ColorType::Rgba, &[255; 64]);
        let mut reads = 0;
        let mut read = |_: &str| {
            reads += 1;
            Some(png.clone())
        };
        let mut measure = font;
        let mut spacers = Spacers::new(&mut measure);
        let html: String = (0..MAX_IMAGES + 20)
            .map(|i| format!("<img src='img://i{i}.png' width='4' height='4'>"))
            .collect();
        let p = prepare(&html, &mut read, &mut spacers);
        assert_eq!(p.pictures.len(), MAX_IMAGES + 20);
        assert_eq!(
            p.pictures.iter().filter(|p| p.image.is_some()).count(),
            MAX_IMAGES
        );
        assert_eq!(reads, MAX_IMAGES);
    }

    #[test]
    fn all_of_a_books_images_together_are_bounded() {
        // Eight images of 4M pixels (the most one is) are 32M, twice
        // what a book may decode.
        let side = 2048u32;
        let png = png_of(
            side,
            side,
            png::ColorType::Grayscale,
            &vec![9; (side * side) as usize],
        );
        let mut read = |_: &str| Some(png.clone());
        let mut measure = font;
        let mut spacers = Spacers::new(&mut measure);
        let html: String = (0..8)
            .map(|i| format!("<img src='img://i{i}.png' width='4' height='4'>"))
            .collect();
        let p = prepare(&html, &mut read, &mut spacers);
        let decoded = p.pictures.iter().filter(|p| p.image.is_some()).count();
        assert_eq!(decoded, 4);
    }

    #[test]
    fn spacers_are_found_in_the_text_in_order() {
        let spacer = |chars| Picture {
            spacer: Spacer {
                html: String::new(),
                chars,
                width: 0.0,
                height: 0.0,
            },
            size: (1, 1),
            image: None,
        };
        let text: Vec<u16> = "ab\u{a0}c\u{a0}\u{a0}\u{a0}d\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}"
            .encode_utf16()
            .collect();
        // A lone no-break space in the text is no spacer of three.
        assert_eq!(
            find_spacers(&text, &[spacer(3), spacer(2)]),
            [Some(4), Some(8)]
        );
        assert_eq!(
            find_spacers(&text, &[spacer(3), spacer(9)]),
            [Some(4), None]
        );
        assert!(find_spacers(&text, &[]).is_empty());
    }
}
