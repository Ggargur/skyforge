//! Reading a book in a running game: what the book menu shows, the book
//! or note drawn before the eye with the pages on it, and what reading
//! says ([`sky_runtime::books`] for what reading does,
//! [`sky_ui::book_menu`] for the menus).
//!
//! A `BOOK`'s text is its `DESC` in the book markup, read from the
//! language's `DLSTRINGS` for a localized plugin. Its `INAM` names the
//! static drawn while it is read: a book (`Clutter\Books\Book0X\…`), a
//! journal or a note (`Clutter\Books\Note01\…`, with its own behavior
//! project). The data files mark every book the same way (`DATA` type 0
//! for the notes too), so a note is told by its model: one under
//! `clutter/books/note`. TODO(unverified): how the original tells them.
//!
//! The model is drawn as an actor of its behavior project
//! (`book01project.hkx`, `note01.hkx`): it opens with `bookopen` and
//! turns its pages with `bookpagef`/`bookpageb`. Its page shapes
//! (`Base Page1`…`Base Page5`) take the page textures this module makes:
//! the paper (`LargeBookPaper01.dds`, `LargeNote01.dds`) with the page
//! the menu drew over it. The page shapes sample the left 0.632 (a
//! book's) of a square texture for the movie's 300×475 stage, so the
//! movie is drawn 1:1 into a 475-pixel square from its top left corner
//! and laid over the paper across the whole texture.
//!
//! The shapes are skinned to different bones ([`PAGE_SHAPES`]): `Base
//! Page1` to the cover's (it lies under the left page and does not move
//! while pages turn), `Base Page2` and `Base Page3` to the turning
//! leaf's (`Book TurnPage1`…`10`: its front, which lies on the right
//! before a forward turn, and its back, which lands on the left), and
//! `Base Page4` to the book's own (the right page under the leaf). So
//! while a leaf turns each shape shows its own page ([`slot_faces`]):
//! the leaf the page it carries away on its front and brings on its
//! back, the pages under it the ones it uncovers.
//! TODO(unverified): which shape lies where, which is from the bones
//! each is skinned to in `book02.nif` and where they lie when the book
//! is open; the original's own assignment is not known.

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use sky_records::{LString, StringTable};
use sky_runtime::books::BookRead;
use sky_world::World;
use sky_world::items::BookLesson;

use crate::names::Names;

/// The scene key the book being read is drawn under.
pub const BOOK_KEY: &str = "skyforge/book being read";
/// The page textures the book's page shapes are drawn with, one for
/// each of the shapes that show a page of their own ([`PAGE_SHAPES`]'
/// slots): the cover's page, the leaf's front, the leaf's back, the
/// right page under the leaf.
pub const PAGE_TEXTURES: [&str; PAGE_SLOTS] = [
    "textures/skyforge/book/page under left.dds",
    "textures/skyforge/book/page leaf front.dds",
    "textures/skyforge/book/page leaf back.dds",
    "textures/skyforge/book/page under right.dds",
];
/// How many page textures a book has.
pub const PAGE_SLOTS: usize = 4;
/// The movie's stage drawn 1:1 into a square this size from its top
/// left (see the module docs).
pub const PAGE_PIXELS: u32 = sky_ui::book_menu::PAGE_PIXELS;
/// The book's behavior project.
pub const BOOK_PROJECT: &str = "meshes/clutter/books/book01/book01project.hkx";
/// The note's.
pub const NOTE_PROJECT: &str = "meshes/clutter/books/note01/note01.hkx";
/// The book drawn when its `INAM` names none.
pub const DEFAULT_BOOK_MODEL: &str = "meshes/clutter/books/book02/character assets/book02.nif";
/// The book's page shapes and the slot of [`PAGE_TEXTURES`] each is
/// drawn with: `Base Page1` (the cover's page, left), `Base Page2` (the
/// leaf's front, right at rest), `Base Page3` (the leaf's back, left at
/// rest), `Base Page4` (the right page under the leaf). `Base Page5` and
/// `Base Page05`, which other models have, lie on the right.
pub const PAGE_SHAPES: [(&str, usize); 6] = [
    ("Base Page1", 0),
    ("Base Page2", 1),
    ("Base Page3", 2),
    ("Base Page4", 3),
    ("Base Page5", 1),
    ("Base Page05", 1),
];

/// A page the menu has drawn: of the spread the book shows now, or of
/// the one it turned from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageFace {
    NewLeft,
    NewRight,
    OldLeft,
    OldRight,
}

/// Which way a leaf turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    Forward,
    Back,
}

/// The page each slot of [`PAGE_TEXTURES`] shows: at rest the spread the
/// book is open at; while a leaf turns forward the cover's page and the
/// leaf's front are the old spread's (the leaf carries its right page
/// away) and the leaf's back and the page under the right are the new
/// one's; turning back it is the other way about.
pub fn slot_faces(turn: Option<Turn>) -> [PageFace; PAGE_SLOTS] {
    use PageFace::*;
    match turn {
        None => [NewLeft, NewRight, NewLeft, NewRight],
        Some(Turn::Forward) => [OldLeft, OldRight, NewLeft, NewRight],
        Some(Turn::Back) => [NewLeft, NewRight, OldLeft, OldRight],
    }
}

/// A leaf turning: which way and the spread it turns from, as the menu
/// drew it (premultiplied RGBA8 of the left page, then the right).
#[derive(Debug, Clone)]
pub struct Turning {
    pub direction: Turn,
    pub from: [Vec<u8>; 2],
}
/// The open book's middle (its spine) in the model: where the book
/// models' `Book Root` sits.
pub const BOOK_SPINE: Vec3 = Vec3::new(-8.7, 0.0, 0.0);
/// How far before the eye the book is drawn, and its scale there.
pub const VIEW_DISTANCE: f32 = 30.0;
pub const VIEW_SCALE: f32 = 1.0;

/// What the book menu shows of a book.
#[derive(Debug, Clone, PartialEq)]
pub struct BookView {
    pub book: GlobalFormId,
    pub name: String,
    /// The text, in the book markup (`<p>`, `<font>`, `[pagebreak]`).
    pub text: String,
    /// A note (one page, the note model).
    pub note: bool,
    /// The model drawn while it is read.
    pub model: String,
    pub lesson: BookLesson,
    /// It is read where it lies; it cannot be taken.
    pub cant_be_taken: bool,
}

/// Whether `model` (normalised) is a note's.
pub fn is_note_model(model: &str) -> bool {
    model
        .to_ascii_lowercase()
        .replace('\\', "/")
        .contains("clutter/books/note")
}

/// The text of `s`, from `table` of `plugin` when it is an id.
fn text_of(names: Option<&Names>, plugin: usize, s: &LString<'_>, table: StringTable) -> String {
    match s {
        LString::Inline(t) => t.to_string(),
        LString::Id { id, .. } => names
            .and_then(|n| n.table_text(plugin, *id, table))
            .unwrap_or_default(),
    }
}

/// What the book menu shows of `book`; None when it is no book.
pub fn book_view(world: &World<'_>, names: Option<&Names>, book: GlobalFormId) -> Option<BookView> {
    let info = world.book_info(book)?;
    let text = info
        .text
        .as_ref()
        .map(|t| text_of(names, info.plugin, t, StringTable::DlStrings))
        .unwrap_or_default();
    let model = info
        .inventory_art
        .and_then(|art| world.world_model_of(art))
        .unwrap_or_else(|| DEFAULT_BOOK_MODEL.to_owned());
    Some(BookView {
        book,
        name: names.and_then(|n| n.full(world, book)).unwrap_or_default(),
        text,
        note: is_note_model(&model),
        model,
        lesson: info.teaches,
        cant_be_taken: info.cant_be_taken,
    })
}

/// The game settings' texts reading shows.
#[derive(Debug, Clone, PartialEq)]
pub struct BookTexts {
    /// `sCanNotReadBook`: refused in combat.
    pub in_combat: String,
    /// `sSpellAdded`: a tome taught its spell.
    pub spell_added: String,
    /// `sAlreadyKnown`: a tome whose spell the reader knows.
    pub already_known: String,
}

impl Default for BookTexts {
    /// The vanilla English.
    fn default() -> BookTexts {
        BookTexts {
            in_combat: "You cannot read a book while in combat.".into(),
            spell_added: "New Spell Learned".into(),
            already_known: "You already know".into(),
        }
    }
}

impl BookTexts {
    /// The load order's, the vanilla English where it sets none.
    pub fn load(world: &World<'_>, names: &Names) -> BookTexts {
        let mut t = names
            .setting_texts(world, &["sCanNotReadBook", "sSpellAdded", "sAlreadyKnown"])
            .into_iter();
        let d = BookTexts::default();
        let mut next = |fallback: String| t.next().flatten().unwrap_or(fallback);
        BookTexts {
            in_combat: next(d.in_combat),
            spell_added: next(d.spell_added),
            already_known: next(d.already_known),
        }
    }

    /// What the HUD says of a read (the skill-up is announced with the
    /// others): `New Spell Learned: Flames`, `You already know Flames`.
    /// TODO(unverified): the original's punctuation.
    pub fn notes(
        &self,
        read: &BookRead,
        spell_name: impl Fn(GlobalFormId) -> String,
    ) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(s) = read.learned {
            out.push(format!("{}: {}", self.spell_added, spell_name(s)));
        }
        if let Some(s) = read.already_known {
            out.push(format!("{} {}", self.already_known, spell_name(s)));
        }
        out
    }
}

/// Where the book is drawn for an eye at `eye` looking along `forward`:
/// [`VIEW_DISTANCE`] ahead, its pages (the model's XY plane, Y up the
/// page) facing the eye, a book's spine ([`BOOK_SPINE`]) in the middle.
pub fn book_transform(eye: Vec3, forward: Vec3, note: bool) -> Mat4 {
    let f = forward.try_normalize().unwrap_or(Vec3::X);
    let right = f.cross(Vec3::Z).try_normalize().unwrap_or(Vec3::Y);
    let up = right.cross(f);
    // The model's X is right, Y up, Z towards the eye.
    let basis = Mat4::from_cols(
        right.extend(0.0),
        up.extend(0.0),
        (-f).extend(0.0),
        glam::Vec4::W,
    );
    Mat4::from_translation(eye + f * VIEW_DISTANCE)
        * basis
        * Mat4::from_scale(Vec3::splat(VIEW_SCALE))
        * if note {
            // The note model lies upside down to the book's.
            Mat4::from_rotation_z(std::f32::consts::PI)
        } else {
            Mat4::from_translation(-BOOK_SPINE)
        }
}

/// The light the book is read by: white, at the eye, reaching just past
/// the book (the scene's lights are behind it, the pages face the eye).
/// TODO(unverified): the original lights the menu's book its own way.
pub fn reading_light(eye: Vec3) -> sky_render::PointLight {
    sky_render::PointLight {
        position: eye,
        color: Vec3::splat(1.0),
        radius: VIEW_DISTANCE * 3.0,
        falloff: 1.0,
        flicker: None,
        emittance: None,
    }
}

/// An RGBA8 image, rows packed.
#[derive(Debug, Clone, PartialEq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Rgba {
    fn at(&self, u: f32, v: f32) -> [f32; 4] {
        let x = ((u * self.width as f32) as u32).min(self.width.saturating_sub(1));
        let y = ((v * self.height as f32) as u32).min(self.height.saturating_sub(1));
        let i = (y * self.width + x) as usize * 4;
        match self.pixels.get(i..i + 4) {
            Some(p) => [p[0], p[1], p[2], p[3]].map(f32::from),
            None => [0.0; 4],
        }
    }
}

/// A page texture: `text` (the movie's drawing, premultiplied alpha)
/// over `paper`, at the paper's size: the paper over the whole texture,
/// the text from `left` (the texture's u where the stage's left edge
/// goes) to its right edge. Without paper, the text over white.
pub fn compose_page(paper: Option<&Rgba>, text: &Rgba, left: f32) -> Rgba {
    let left = left.clamp(0.0, 0.9);
    let (width, height) = paper.map_or((text.width, text.height), |p| (p.width, p.height));
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (
                (x as f32 + 0.5) / width as f32,
                (y as f32 + 0.5) / height as f32,
            );
            let under = paper.map_or([255.0; 4], |p| p.at(u, v));
            let over = if u < left {
                [0.0; 4]
            } else {
                text.at((u - left) / (1.0 - left), v)
            };
            let k = 1.0 - over[3] / 255.0;
            for c in 0..3 {
                pixels.push((over[c] + under[c] * k).round().clamp(0.0, 255.0) as u8);
            }
            pixels.push(under[3] as u8);
        }
    }
    Rgba {
        width,
        height,
        pixels,
    }
}

/// Where the stage's left edge goes on a page texture: a book's pages
/// start at its left, the note's at the note model's smallest u
/// (`Base Page1` of `note01.nif`).
pub fn page_left(note: bool) -> f32 {
    if note { 0.06 } else { 0.0 }
}

/// The paper the pages of `model` are printed on.
pub fn paper_texture(note: bool) -> &'static str {
    if note {
        "textures/clutter/books/largenote01.dds"
    } else {
        "textures/clutter/books/largebookpaper01.dds"
    }
}

/// `path`'s top level as RGBA8; None when it cannot be read.
pub fn load_rgba(vfs: &sky_vfs::Vfs, path: &str) -> Option<Rgba> {
    let bytes = vfs.read(path).ok()?;
    let dds = sky_dds::Dds::parse(&bytes).ok()?;
    let pixels = dds.decode_rgba8(0, 0).ok()?;
    Some(Rgba {
        width: dds.width(),
        height: dds.height(),
        pixels,
    })
}

/// What a book or a note is drawn with that comes from files.
#[derive(Default)]
pub struct BookKind {
    pub clips: BookClips,
    pub paper: Option<Rgba>,
}

/// The animations and paper of the book and the note, read and decoded on a
/// thread of their own, started with the session, so that opening a book
/// reads no file on the frame's.
pub struct BookArt {
    reading: Option<std::thread::JoinHandle<[BookKind; 2]>>,
    kinds: [BookKind; 2],
}

impl BookArt {
    /// Starts reading.
    pub fn read(vfs: std::sync::Arc<sky_vfs::Vfs>) -> BookArt {
        let reading = std::thread::spawn(move || {
            [false, true].map(|note| BookKind {
                clips: BookClips::load(&vfs, book_project(note), note),
                paper: load_rgba(&vfs, paper_texture(note)),
            })
        });
        BookArt {
            reading: Some(reading),
            kinds: Default::default(),
        }
    }

    /// Whether the thread is done.
    pub fn is_read(&self) -> bool {
        self.reading.as_ref().is_none_or(|t| t.is_finished())
    }

    /// The book's or the note's, waiting for the thread if a book is opened
    /// before it is done (in the session's first moments).
    pub fn get(&mut self, note: bool) -> &BookKind {
        if let Some(t) = self.reading.take() {
            // A reader that panicked leaves the book without them.
            self.kinds = t.join().unwrap_or_default();
        }
        &self.kinds[usize::from(note)]
    }
}

/// The behavior project a book (or a note) is drawn with.
pub fn book_project(note: bool) -> &'static str {
    if note { NOTE_PROJECT } else { BOOK_PROJECT }
}

/// The animations a book or a note plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookMotion {
    Open,
    /// A page forward.
    PageForward,
    /// A page back.
    PageBack,
    Close,
}

impl BookMotion {
    /// The animation's file name in the project (`bookopen.hkx`).
    pub fn file(self, note: bool) -> &'static str {
        match (self, note) {
            (BookMotion::Open, false) => "animations/bookopen.hkx",
            (BookMotion::PageForward, false) => "animations/bookpagef.hkx",
            (BookMotion::PageBack, false) => "animations/bookpageb.hkx",
            (BookMotion::Close, false) => "animations/bookclose.hkx",
            (BookMotion::Close, true) => "animations/noteclose.hkx",
            (_, true) => "animations/noteopen.hkx",
        }
    }
}

/// The book being drawn: what it plays and since when.
#[derive(Debug, Clone, PartialEq)]
pub struct BookPose {
    pub motion: BookMotion,
    /// Seconds into it.
    pub time: f32,
    /// Its length (0: unknown, held at its start).
    pub length: f32,
}

impl BookPose {
    pub fn new(motion: BookMotion, length: f32) -> BookPose {
        BookPose {
            motion,
            time: 0.0,
            length,
        }
    }

    /// Plays on by `dt` seconds, holding the last frame.
    pub fn advance(&mut self, dt: f32) {
        self.time = (self.time + dt.max(0.0)).min(self.length.max(0.0));
    }

    /// Whether it has played to its end.
    pub fn done(&self) -> bool {
        self.time >= self.length
    }
}

/// A book's or a note's animations: their indices in its project and
/// their lengths.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BookClips {
    clips: Vec<(BookMotion, u32, f32)>,
}

impl BookClips {
    /// Read from the project at `project` and its animation files.
    pub fn load(vfs: &sky_vfs::Vfs, project: &str, note: bool) -> BookClips {
        let read = |p: &str| vfs.read(p).ok().map(|b| b.to_vec());
        let Ok(p) = sky_hkx::graph::Project::load_shared(project, &read) else {
            return BookClips::default();
        };
        let mut clips = Vec::new();
        for motion in [
            BookMotion::Open,
            BookMotion::PageForward,
            BookMotion::PageBack,
            BookMotion::Close,
        ] {
            let file = motion.file(note);
            let found = (0..64u32).find_map(|i| {
                let path = p.animation_path(i)?;
                path.to_ascii_lowercase()
                    .ends_with(file)
                    .then_some((i, path))
            });
            if let Some((i, path)) = found {
                let length = read(&path)
                    .and_then(|b| sky_hkx::AnimationContainer::parse(&b).ok())
                    .and_then(|c| c.animations.first().map(|a| a.duration))
                    .unwrap_or(0.0);
                clips.push((motion, i, length));
            }
        }
        BookClips { clips }
    }

    /// The index and length of `motion`.
    pub fn get(&self, motion: BookMotion) -> Option<(u32, f32)> {
        self.clips
            .iter()
            .find(|c| c.0 == motion)
            .map(|&(_, i, l)| (i, l))
    }
}

/// The book being read: what is shown, where it came from, and the model's
/// pose.
#[derive(Debug, Clone)]
pub struct Reading {
    pub request: crate::item_menus::BookRequest,
    pub view: BookView,
    pub clips: BookClips,
    pub pose: BookPose,
    /// The pages on the model are out of date: the menu's pages are
    /// drawn again.
    pub pages_dirty: bool,
    /// The page textures are out of date: made again from the pages
    /// drawn.
    pub textures_dirty: bool,
    /// The spread of the menu's pages as last drawn (left, right): what
    /// a turn turns from.
    pub shown: Option<[Vec<u8>; 2]>,
    /// A leaf is turning (until the model's turn has played).
    pub turning: Option<Turning>,
    /// The book is closing: the menu goes when the model has closed.
    pub closing: bool,
}

impl Reading {
    pub fn new(
        request: crate::item_menus::BookRequest,
        view: BookView,
        clips: BookClips,
    ) -> Reading {
        let length = clips.get(BookMotion::Open).map_or(0.0, |c| c.1);
        Reading {
            request,
            view,
            clips,
            pose: BookPose::new(BookMotion::Open, length),
            pages_dirty: true,
            textures_dirty: true,
            shown: None,
            turning: None,
            closing: false,
        }
    }

    /// The reader turns a page: the model plays the turn, and its page
    /// shapes show their own pages while it does (`from` is the spread
    /// being turned from, when it is known).
    pub fn start_turn(&mut self, direction: Turn, from: Option<[Vec<u8>; 2]>) {
        self.play(match direction {
            Turn::Forward => BookMotion::PageForward,
            Turn::Back => BookMotion::PageBack,
        });
        self.turning = from.map(|from| Turning { direction, from });
        self.pages_dirty = true;
    }

    /// The pixels of `face` (the menu's page as drawn), when it has
    /// been.
    pub fn face_pixels(&self, face: PageFace) -> Option<&[u8]> {
        let (spread, k) = match face {
            PageFace::NewLeft => (self.shown.as_ref(), 0),
            PageFace::NewRight => (self.shown.as_ref(), 1),
            PageFace::OldLeft => (self.turning.as_ref().map(|t| &t.from), 0),
            PageFace::OldRight => (self.turning.as_ref().map(|t| &t.from), 1),
        };
        let px = spread?.get(k)?;
        (!px.is_empty()).then_some(px.as_slice())
    }

    /// Plays the model on by `dt` seconds; a turn that has played to its
    /// end leaves the pages to rest (the textures are made again).
    pub fn advance(&mut self, dt: f32) {
        self.pose.advance(dt);
        if self.turning.is_some() && self.pose.done() {
            self.turning = None;
            self.textures_dirty = true;
        }
    }

    /// The behavior project the model is drawn with.
    pub fn project(&self) -> &'static str {
        book_project(self.view.note)
    }

    /// Plays `motion` from its start.
    pub fn play(&mut self, motion: BookMotion) {
        let length = self.clips.get(motion).map_or(0.0, |c| c.1);
        self.pose = BookPose::new(motion, length);
    }

    /// The model's pose now: its clip at its time.
    pub fn clip(&self) -> Option<sky_hkx::graph::ClipSample> {
        let (animation, _) = self.clips.get(self.pose.motion)?;
        Some(sky_hkx::graph::ClipSample {
            animation,
            time: self.pose.time,
            weight: 1.0,
            raw_weight: 1.0,
            mask: None,
            paced: false,
            mirrored: false,
        })
    }

    /// The actor the model is drawn as: its own skeleton, its page
    /// shapes with the page textures (a note's one page the left one).
    pub fn recipe(&self) -> sky_render::ActorRecipe {
        let shape_textures = if self.view.note {
            vec![(
                "Base Page1".to_owned(),
                vec![(0, PAGE_TEXTURES[0].to_owned())],
            )]
        } else {
            PAGE_SHAPES
                .iter()
                .map(|&(shape, page)| (shape.to_owned(), vec![(0, PAGE_TEXTURES[page].to_owned())]))
                .collect()
        };
        sky_render::ActorRecipe {
            skeleton: self.view.model.clone(),
            parts: vec![sky_render::ActorPart {
                model: self.view.model.clone(),
                shape_textures,
                ..Default::default()
            }],
            animation: Some(sky_render::ActorAnimation {
                project: self.project().to_owned(),
            }),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_told_by_their_model() {
        assert!(is_note_model("meshes/clutter/books/note01/note01.nif"));
        assert!(is_note_model(
            "Meshes\\Clutter\\Books\\Note01\\NoteTornPage.nif"
        ));
        assert!(!is_note_model(
            "meshes/clutter/books/book01/character assets/journalbasic.nif"
        ));
    }

    #[test]
    fn the_book_faces_the_eye_ahead_of_it() {
        let eye = Vec3::new(10.0, 20.0, 30.0);
        let m = book_transform(eye, Vec3::Y, false);
        let center = m.transform_point3(BOOK_SPINE);
        let note = book_transform(eye, Vec3::Y, true).transform_point3(Vec3::ZERO);
        assert!((note - center).length() < 1e-4);
        assert!((center - (eye + Vec3::Y * VIEW_DISTANCE)).length() < 1e-4);
        // The pages' normal (+Z) points back at the eye, their up (+Y)
        // is up and their right (+X) to the eye's right.
        assert!((m.transform_vector3(Vec3::Z).normalize() - -Vec3::Y).length() < 1e-4);
        assert!((m.transform_vector3(Vec3::Y).normalize() - Vec3::Z).length() < 1e-4);
        assert!((m.transform_vector3(Vec3::X).normalize() - Vec3::X).length() < 1e-4);
    }

    #[test]
    fn a_page_is_the_text_over_the_paper() {
        let paper = Rgba {
            width: 2,
            height: 2,
            pixels: [200, 180, 150, 255].repeat(4),
        };
        // Opaque black on the left, clear on the right (premultiplied).
        let text = Rgba {
            width: 4,
            height: 4,
            pixels: (0..16)
                .flat_map(|i| if i % 4 < 2 { [0, 0, 0, 255] } else { [0; 4] })
                .collect(),
        };
        let page = compose_page(Some(&paper), &text, 0.0);
        assert_eq!((page.width, page.height), (2, 2));
        // From halfway: the left half is paper alone.
        let shifted = compose_page(Some(&paper), &text, 0.5);
        assert_eq!(&shifted.pixels[0..4], &[200, 180, 150, 255]);
        assert_eq!(&page.pixels[0..4], &[0, 0, 0, 255]);
        assert_eq!(&page.pixels[4..8], &[200, 180, 150, 255]);
        // Half-covered: half the paper shows.
        let half = Rgba {
            width: 1,
            height: 1,
            pixels: vec![0, 0, 0, 128],
        };
        let page = compose_page(Some(&paper), &half, 0.0);
        assert_eq!(&page.pixels[0..4], &[100, 90, 75, 255]);
    }

    #[test]
    fn reading_a_tome_says_what_it_taught() {
        let t = BookTexts::default();
        let flames = GlobalFormId::new(0, 0x12FCD);
        let name = |_| "Flames".to_string();
        let learned = BookRead {
            learned: Some(flames),
            consumed: true,
            ..BookRead::default()
        };
        assert_eq!(t.notes(&learned, name), ["New Spell Learned: Flames"]);
        let known = BookRead {
            already_known: Some(flames),
            ..BookRead::default()
        };
        assert_eq!(t.notes(&known, name), ["You already know Flames"]);
        assert!(t.notes(&BookRead::default(), name).is_empty());
    }

    fn reading(note: bool) -> Reading {
        let view = BookView {
            book: GlobalFormId::new(0, 1),
            name: String::new(),
            text: String::new(),
            note,
            model: DEFAULT_BOOK_MODEL.to_owned(),
            lesson: BookLesson::Nothing,
            cant_be_taken: false,
        };
        let request = crate::item_menus::BookRequest {
            book: view.book,
            from: sky_runtime::books::ReadFrom::Inventory,
        };
        Reading::new(request, view, BookClips::default())
    }

    fn spread(a: u8, b: u8) -> [Vec<u8>; 2] {
        [vec![a; 4], vec![b; 4]]
    }

    #[test]
    fn each_page_shape_has_its_own_texture_but_the_extra_right_ones() {
        let r = reading(false).recipe();
        let textures = &r.parts[0].shape_textures;
        let tex = |shape: &str| {
            textures.iter().find(|t| t.0 == shape).unwrap().1[0]
                .1
                .clone()
        };
        let four: Vec<String> = ["Base Page1", "Base Page2", "Base Page3", "Base Page4"]
            .iter()
            .map(|s| tex(s))
            .collect();
        for (a, b) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
            assert_ne!(four[a], four[b]);
        }
        assert_eq!(tex("Base Page5"), tex("Base Page2"));
        assert_eq!(tex("Base Page05"), tex("Base Page2"));
        // A note is one page.
        let note = reading(true).recipe();
        assert_eq!(note.parts[0].shape_textures.len(), 1);
        assert_eq!(note.parts[0].shape_textures[0].1[0].1, PAGE_TEXTURES[0]);
    }

    #[test]
    fn at_rest_the_left_shapes_show_the_left_page_and_the_right_ones_the_right() {
        use PageFace::*;
        assert_eq!(slot_faces(None), [NewLeft, NewRight, NewLeft, NewRight]);
    }

    #[test]
    fn a_leaf_turning_forward_carries_the_old_right_page_and_brings_the_new_left() {
        use PageFace::*;
        // Under it the old left page lies, and the right page it uncovers.
        assert_eq!(
            slot_faces(Some(Turn::Forward)),
            [OldLeft, OldRight, NewLeft, NewRight]
        );
        // Back: the leaf lifts off the left page it leaves and brings the
        // new right one; the old right page lies under it.
        assert_eq!(
            slot_faces(Some(Turn::Back)),
            [NewLeft, NewRight, OldLeft, OldRight]
        );
    }

    #[test]
    fn a_turn_shows_the_old_spread_until_it_has_played_and_then_rests() {
        let mut r = reading(false);
        r.clips = BookClips {
            clips: vec![(BookMotion::PageForward, 1, 0.5)],
        };
        r.shown = Some(spread(1, 2));
        r.pages_dirty = false;
        r.textures_dirty = false;
        // The reader turns a page: the spread shown is what it turns
        // from; the menu's pages are drawn again for the new one.
        let from = r.shown.take();
        r.start_turn(Turn::Forward, from);
        assert!(r.pages_dirty);
        assert_eq!(r.pose.motion, BookMotion::PageForward);
        r.shown = Some(spread(3, 4));
        // The old pages are the old spread's, the new the new one's.
        assert_eq!(r.face_pixels(PageFace::OldLeft), Some(&[1u8; 4][..]));
        assert_eq!(r.face_pixels(PageFace::OldRight), Some(&[2u8; 4][..]));
        assert_eq!(r.face_pixels(PageFace::NewLeft), Some(&[3u8; 4][..]));
        assert_eq!(r.face_pixels(PageFace::NewRight), Some(&[4u8; 4][..]));
        r.advance(0.2);
        assert!(r.turning.is_some() && !r.textures_dirty);
        // When the turn has played, the textures are made again, at rest.
        r.advance(0.4);
        assert!(r.turning.is_none() && r.textures_dirty);
        assert_eq!(r.face_pixels(PageFace::OldLeft), None);
        // A turn with no spread to turn from (no GPU) has no old pages.
        r.start_turn(Turn::Back, None);
        assert!(r.turning.is_none());
    }

    #[test]
    fn a_page_not_drawn_has_no_pixels() {
        let mut r = reading(false);
        assert_eq!(r.face_pixels(PageFace::NewLeft), None);
        r.shown = Some([vec![7; 4], Vec::new()]);
        assert!(r.face_pixels(PageFace::NewLeft).is_some());
        assert_eq!(r.face_pixels(PageFace::NewRight), None);
    }

    #[test]
    fn a_pose_plays_to_its_end_and_holds() {
        let mut p = BookPose::new(BookMotion::Open, 1.0);
        p.advance(0.4);
        assert!(!p.done());
        p.advance(5.0);
        assert!(p.done());
        assert_eq!(p.time, 1.0);
        assert_eq!(BookMotion::PageBack.file(false), "animations/bookpageb.hkx");
        assert_eq!(
            BookMotion::PageForward.file(true),
            "animations/noteopen.hkx"
        );
    }

    /// The paper is read before a book asks for it.
    #[test]
    fn book_art_is_read_before_a_book_is_opened() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(paper_texture(false));
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("folders");
        // A 1x1 uncompressed DDS.
        let mut dds = b"DDS ".to_vec();
        let header = [124u32, 0x100f, 1, 1, 4, 0, 0];
        let format = [32u32, 0x41, 0, 32, 0x00ff_0000, 0xff00, 0xff, 0xff00_0000];
        let words = header.iter().chain(&[0; 11]).chain(&format);
        dds.extend(
            words
                .chain(&[0x1000, 0, 0, 0, 0])
                .flat_map(|w| w.to_le_bytes()),
        );
        dds.extend([1, 2, 3, 4]);
        std::fs::write(&path, dds).expect("paper");
        let vfs = sky_vfs::Vfs::builder().loose_dir(dir.path()).build();
        let mut art = BookArt::read(std::sync::Arc::new(vfs.expect("vfs")));
        while !art.is_read() {
            std::thread::yield_now();
        }
        std::fs::remove_file(&path).expect("removed");
        let paper = art.get(false).paper.as_ref().expect("read already");
        assert_eq!(paper.pixels, [3, 2, 1, 4]);
        assert!(art.get(true).paper.is_none());
    }
}
