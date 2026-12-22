//! Reading ([`crate::books`]): the book menu on a book asked for, its
//! pages turned, taken or closed, and the book drawn with its pages
//! before the eye.

use std::sync::Arc;

use super::Session;
use crate::audio::AudioOut;
use crate::sink::{RenderSink, SceneSink};
use sky_runtime::Runtime;

impl<A: AudioOut> Session<A> {
    /// Reading ([`crate::books`]): opens the book menu on a book asked
    /// for, turns its pages, takes or closes it, and draws the book with
    /// its pages before the eye.
    pub(super) fn update_books(
        &mut self,
        dt: f32,
        scene: &mut dyn SceneSink,
        render: &mut dyn RenderSink,
    ) {
        use crate::books::{BOOK_KEY, BookMotion, Turn, book_transform};
        use sky_ui::BookEvent;
        let menus_up = self.ui.is_some() || !self.ui_config.on;
        let mut requests = self.items.take_book_requests();
        if menus_up && let Some(book) = self.read_request.take() {
            if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
                let me = rt.player();
                if rt.item_count(me, book) == 0 {
                    rt.add_item(me, book, 1);
                }
            }
            requests.push(crate::item_menus::BookRequest {
                book,
                from: sky_runtime::books::ReadFrom::Inventory,
            });
        }
        for request in requests {
            if self.reading.is_none() {
                self.open_book(request, scene);
            }
        }
        let Some(r) = self.reading.as_mut() else {
            return;
        };
        let events = self
            .ui
            .as_mut()
            .map(sky_ui::UiLayer::take_book_events)
            .unwrap_or_default();
        let mut take = false;
        for e in events {
            match e {
                BookEvent::Turn(d) if !r.closing && !r.view.note => {
                    let turned = self
                        .ui
                        .as_mut()
                        .and_then(|u| u.book_pages())
                        .is_some_and(|p| p.turn(2 * d));
                    if turned {
                        // The leaf carries the spread it turns from.
                        let from = r.shown.take();
                        r.start_turn(if d > 0 { Turn::Forward } else { Turn::Back }, from);
                    }
                }
                BookEvent::Take if !r.closing => take = true,
                BookEvent::Close if !r.closing => {
                    r.play(BookMotion::Close);
                    r.closing = true;
                }
                _ => {}
            }
        }
        r.advance(dt);
        let request = r.request;
        if take {
            let taken = self.take_book(request);
            eprintln!("book {:08x}: taken: {taken}", request.book.0);
            if let (true, Some(r)) = (taken, self.reading.as_mut()) {
                r.play(BookMotion::Close);
                r.closing = true;
            }
        }
        let Some(r) = self.reading.as_mut() else {
            return;
        };
        if r.closing && r.pose.done() {
            self.close_book(scene);
            return;
        }
        if r.pages_dirty {
            r.pages_dirty = false;
            let shown = if r.view.note { 1 } else { 2 };
            let pages: Vec<Vec<u8>> = (0..shown)
                .filter_map(|k| self.ui.as_mut().and_then(|u| u.book_page_rgba(k)))
                .collect();
            if pages.len() == shown {
                r.shown = Some(if shown == 2 {
                    [pages[0].clone(), pages[1].clone()]
                } else {
                    [pages[0].clone(), Vec::new()]
                });
                r.textures_dirty = true;
            }
        }
        if r.textures_dirty {
            r.textures_dirty = false;
            let note = r.view.note;
            let vfs = &self.vfs;
            let paper: &Option<crate::books::Rgba> = self.book_paper[usize::from(note)]
                .get_or_insert_with(|| {
                    crate::books::load_rgba(vfs, crate::books::paper_texture(note))
                });
            let faces = crate::books::slot_faces(r.turning.as_ref().map(|t| t.direction));
            let n = crate::books::PAGE_PIXELS;
            let slots = if note { 1 } else { crate::books::PAGE_SLOTS };
            for (slot, face) in faces.into_iter().enumerate().take(slots) {
                let Some(px) = r.face_pixels(face) else {
                    continue;
                };
                let text = crate::books::Rgba {
                    width: n,
                    height: n,
                    pixels: px.to_vec(),
                };
                let page = crate::books::compose_page(
                    paper.as_ref(),
                    &text,
                    crate::books::page_left(note),
                );
                if let Err(e) = render.write_rgba_texture(
                    crate::books::PAGE_TEXTURES[slot],
                    page.width,
                    page.height,
                    &page.pixels,
                ) {
                    eprintln!("book page {slot}: {e}");
                }
            }
        }
        let Some(r) = self.reading.as_ref() else {
            return;
        };
        let pose = r.clip().map(|c| sky_render::ClipMix::new(&[c]));
        let at = book_transform(self.camera.position, self.camera.forward(), r.view.note);
        scene.set_actor_motion(BOOK_KEY, at, pose);
    }

    /// Opens the book menu on `request` (see [`Self::update_books`]):
    /// reading it does what it does first (a tome it teaches from the
    /// inventory is used up and opens nothing).
    fn open_book(&mut self, request: crate::item_menus::BookRequest, scene: &mut dyn SceneSink) {
        use crate::books::{BOOK_KEY, BookClips, BookTexts, Reading, book_transform, book_view};
        use sky_runtime::books::ReadFrom;
        let (world, vfs) = (self.world.clone(), self.vfs.clone());
        let Some(view) = book_view(&world, self.names.as_ref(), request.book) else {
            return;
        };
        let texts = match (&self.book_texts, &self.names) {
            (Some(t), _) => t.clone(),
            (None, Some(n)) => BookTexts::load(&world, n),
            (None, None) => BookTexts::default(),
        };
        self.book_texts = Some(texts.clone());
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let me = rt.player();
        if rt.combat_target(me).is_some() {
            if let Some(ui) = self.ui.as_mut() {
                ui.notify(&texts.in_combat);
            }
            return;
        }
        let read = rt.read_book(me, request.book, request.from);
        let take = match request.from {
            _ if view.cant_be_taken => None,
            ReadFrom::Inventory => None,
            ReadFrom::World(r) => Some(rt.stolen_from(r, me).is_some()),
            ReadFrom::Container(c) => Some(!rt.is_dead(c) && rt.stolen_from(c, me).is_some()),
        };
        let names = self.names.as_ref();
        let notes = texts.notes(&read, |s| {
            names.and_then(|n| n.full(&world, s)).unwrap_or_default()
        });
        eprintln!(
            "book {:08x} {:?}: {} ({:?}): {read:?}",
            request.book.0, view.name, view.model, request.from
        );
        if let Some(ui) = self.ui.as_mut() {
            for n in &notes {
                ui.notify(n);
            }
        }
        if read.consumed {
            return;
        }
        let Some(pages) = self
            .ui
            .as_mut()
            .and_then(|u| u.open_book(&view.text, view.note, take))
        else {
            eprintln!("book {:08x}: no book menu", request.book.0);
            return;
        };
        eprintln!("book {:08x}: {pages} pages", request.book.0);
        let clips = BookClips::load(&vfs, crate::books::book_project(view.note), view.note);
        let reading = Reading::new(request, view, clips);
        let at = book_transform(
            self.camera.position,
            self.camera.forward(),
            reading.view.note,
        );
        scene.add_instances(vec![sky_render::Instance {
            model: BOOK_KEY.to_owned(),
            transform: at,
            actor: Some(Arc::new(reading.recipe())),
            emittance: None,
            alternate: None,
            water: None,
        }]);
        self.reading = Some(reading);
    }

    /// The book menu's Take.
    fn take_book(&mut self, request: crate::item_menus::BookRequest) -> bool {
        let Some(sc) = self.scripts.as_mut() else {
            return false;
        };
        let world = self.world.clone();
        let Some(rt) = sc.host.runtime_mut() else {
            return false;
        };
        let ai = self.ai.as_ref();
        let witnesses = |rt: &Runtime| ai.map_or_else(Vec::new, |ai| ai.witnesses(rt));
        let mut cx = crate::item_menus::ItemsContext {
            rt,
            world: &world,
            names: self.names.as_ref(),
            witnesses: &witnesses,
        };
        self.items.take_book(&mut cx, self.ui.as_mut(), request)
    }

    /// Takes the book menu and the book down.
    pub(super) fn close_book(&mut self, scene: &mut dyn SceneSink) {
        if self.reading.take().is_none() {
            return;
        }
        if let Some(ui) = self.ui.as_mut() {
            ui.close_book();
        }
        scene.retain_instances(&mut |key, _| key != crate::books::BOOK_KEY);
    }
}
