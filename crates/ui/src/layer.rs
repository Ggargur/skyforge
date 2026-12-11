//! The menus a game frame shows: the HUD under the inventory, container
//! and barter menus, under the dialogue menu, under the message box;
//! their input, drawing and timing. An item menu opened from dialogue
//! (barter) hides the dialogue menu while it is up.
//!
//! Each menu loads on its own, so one that fails leaves the others up.
//! Mods replace menu movies routinely, and a replacement may rely on
//! Scaleform behaviour the player lacks: a runaway script in one can
//! exhaust memory faster than the player's script time limit stops it
//! (the limit is not checked everywhere a script can run). So a menu a
//! mod replaces is only used with [`UiOptions::modded_menus`]; otherwise,
//! and when the mod's movie fails to load or one of its scripts runs into
//! the time limit, the base game's movie is used instead, with a warning.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ruffle_render::backend::RenderBackend;

use crate::book_menu::{BookEvent, BookMenu, BookPages, PAGE_PIXELS};
use crate::crafting_menu::{CraftingEvent, CraftingMenu};
use crate::dialogue_menu::{DialogueEvent, DialogueMenu};
use crate::gpu::{UiCompositor, UiGpu, UiTexture};
use crate::hud::{Hud, HudState};
use crate::item_menu::{ItemMenu, ItemMenuEvent, ItemMenuKind};
use crate::lockpicking_menu::{LockpickingEvent, LockpickingMenu};
use crate::menu::{Menu, UiKey, UiMouse};
use crate::message_box::{MessageAnswer, MessageBox};
use crate::{UiAssets, UiError};

const HUD: &str = "interface/hudmenu.swf";
const MESSAGE_BOX: &str = "interface/messagebox.swf";
const DIALOGUE: &str = "interface/dialoguemenu.swf";
const INVENTORY: &str = "interface/inventorymenu.swf";
const CONTAINER: &str = "interface/containermenu.swf";
const BARTER: &str = "interface/bartermenu.swf";
const LOCKPICKING: &str = "interface/lockpickingmenu.swf";
const BOOK_BAR: &str = "interface/bookmenu.swf";
const BOOK_PAGES: &str = "interface/book.swf";
const CRAFTING: &str = crate::crafting_menu::PATH;
/// The HUD's mode under the crafting menu ([`Hud::set_mode`]).
pub const HUD_CRAFTING_MODE: &str = "InventoryMode";
/// The item menus, in the order they are looked at.
const ITEM_MENUS: [ItemMenuKind; 3] = [
    ItemMenuKind::Inventory,
    ItemMenuKind::Container,
    ItemMenuKind::Barter,
];

/// Wall time spent in the UI per frame (advance and render, CPU side,
/// including submitting Ruffle's GPU work), over the last frames.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UiTimings {
    pub last: Duration,
    pub mean: Duration,
    pub max: Duration,
}

impl UiTimings {
    /// Frames of UI time the timings are over.
    pub const WINDOW: usize = 120;
}

/// How the layer picks its menus.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UiOptions {
    /// Use the menus mods replace (falling back to the base game's when
    /// one fails or misbehaves). Off, the base game's are always used.
    pub modded_menus: bool,
}

/// Where a running menu's movie came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuOrigin {
    /// The base game's (or the only one there is).
    Base,
    /// A mod's replacement.
    Mod,
}

/// One running menu: the HUD or the message box, its texture and origin.
struct Slot<T> {
    item: T,
    texture: Option<UiTexture>,
    origin: MenuOrigin,
    /// The base game's movie also ran into the time limit (warned once).
    warned: bool,
}

/// The HUD and the message box, drawn over the game.
pub struct UiLayer {
    assets: Arc<UiAssets>,
    options: UiOptions,
    size: (u32, u32),
    hud: Option<Slot<Hud>>,
    message: Option<Slot<MessageBox>>,
    dialogue: Option<Slot<DialogueMenu>>,
    inventory: Option<Slot<ItemMenu>>,
    container: Option<Slot<ItemMenu>>,
    barter: Option<Slot<ItemMenu>>,
    lockpicking: Option<Slot<LockpickingMenu>>,
    book: Option<Slot<BookMenu>>,
    crafting: Option<Slot<CraftingMenu>>,
    /// The pages of the book being read (a movie per book).
    pages: Option<(BookPages, Option<UiTexture>)>,
    gpu: Option<(UiGpu, UiCompositor)>,
    times: std::collections::VecDeque<Duration>,
}

impl UiLayer {
    /// Loads `hudmenu.swf` and `messagebox.swf`. With `gpu` they draw
    /// into textures blended over frames of `target` format; without,
    /// they run headless. A menu that cannot load is left out (logged).
    pub fn new(
        assets: Arc<UiAssets>,
        gpu: Option<(UiGpu, wgpu::TextureFormat)>,
        size: (u32, u32),
        options: UiOptions,
    ) -> UiLayer {
        let gpu = gpu.map(|(g, format)| {
            let c = UiCompositor::new(g.device(), format);
            (g, c)
        });
        let mut layer = UiLayer {
            assets,
            options,
            size,
            hud: None,
            message: None,
            dialogue: None,
            inventory: None,
            container: None,
            barter: None,
            lockpicking: None,
            book: None,
            crafting: None,
            pages: None,
            gpu,
            times: Default::default(),
        };
        layer.hud = layer.open(HUD).map(|(menu, texture, origin)| Slot {
            item: Hud::new(menu),
            texture,
            origin,
            warned: false,
        });
        layer.message = layer.open(MESSAGE_BOX).map(|(menu, texture, origin)| Slot {
            item: MessageBox::new(menu),
            texture,
            origin,
            warned: false,
        });
        layer.dialogue = layer.open(DIALOGUE).map(|(menu, texture, origin)| Slot {
            item: DialogueMenu::new(menu),
            texture,
            origin,
            warned: false,
        });
        for (path, kind) in [
            (INVENTORY, ItemMenuKind::Inventory),
            (CONTAINER, ItemMenuKind::Container),
            (BARTER, ItemMenuKind::Barter),
        ] {
            let slot = layer.open(path).map(|(menu, texture, origin)| Slot {
                item: ItemMenu::new(menu, kind),
                texture,
                origin,
                warned: false,
            });
            match kind {
                ItemMenuKind::Inventory => layer.inventory = slot,
                ItemMenuKind::Container => layer.container = slot,
                ItemMenuKind::Barter => layer.barter = slot,
            }
        }
        layer.lockpicking = layer.open(LOCKPICKING).map(|(menu, texture, origin)| Slot {
            item: LockpickingMenu::new(menu),
            texture,
            origin,
            warned: false,
        });
        layer.book = layer.open(BOOK_BAR).map(|(menu, texture, origin)| Slot {
            item: BookMenu::new(menu),
            texture,
            origin,
            warned: false,
        });
        layer.crafting = layer.open(CRAFTING).map(|(menu, texture, origin)| Slot {
            item: CraftingMenu::new(menu),
            texture,
            origin,
            warned: false,
        });
        layer
    }

    /// The crafting menu, when it loaded.
    pub fn crafting(&mut self) -> Option<&mut CraftingMenu> {
        self.crafting.as_mut().map(|s| &mut s.item)
    }

    /// Whether the crafting menu is up.
    pub fn crafting_open(&self) -> bool {
        self.crafting.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// What the player did in the crafting menu since the last take.
    pub fn take_crafting_events(&mut self) -> Vec<CraftingEvent> {
        self.crafting()
            .map(CraftingMenu::take_events)
            .unwrap_or_default()
    }

    /// The lockpicking menu, when it loaded.
    pub fn lockpicking(&mut self) -> Option<&mut LockpickingMenu> {
        self.lockpicking.as_mut().map(|s| &mut s.item)
    }

    /// Whether the lockpicking menu is up.
    pub fn lockpicking_open(&self) -> bool {
        self.lockpicking.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// What the player did in the lockpicking menu since the last take.
    pub fn take_lockpicking_events(&mut self) -> Vec<LockpickingEvent> {
        self.lockpicking()
            .map(LockpickingMenu::take_events)
            .unwrap_or_default()
    }

    /// Opens the book menu on a book's text (`note`: one page): the bar,
    /// with the Take button for `take` (`Some(steal)`), and a fresh page
    /// movie. The number of pages; None when the menus cannot load.
    pub fn open_book(&mut self, text: &str, note: bool, take: Option<bool>) -> Option<usize> {
        let (menu, texture) =
            match self.load_sized(BOOK_PAGES, MenuOrigin::Base, (PAGE_PIXELS, PAGE_PIXELS)) {
                Ok(m) => m,
                Err(e) => {
                    eprintln!("ui: {BOOK_PAGES} off: {e}");
                    return None;
                }
            };
        let bar = &mut self.book.as_mut()?.item;
        bar.open(take);
        let mut pages = BookPages::new(menu);
        // The stage drawn 1:1 from the texture's top left (the page
        // shapes' layout, see `sky_game::books`).
        pages.menu_mut().set("Stage.scaleMode", "noScale".into());
        pages.menu_mut().set("Stage.align", "TL".into());
        // And the stage area shown is the square from there (a note's page
        // goes 20 in from its left).
        let rect = [
            ("x", 0.0),
            ("y", 0.0),
            ("width", f64::from(PAGE_PIXELS)),
            ("height", f64::from(PAGE_PIXELS)),
        ]
        .map(|(k, v)| (k.to_string(), crate::Value::Number(v)));
        pages
            .menu_mut()
            .set("Stage.visibleRect", crate::Value::Object(rect.into()));
        pages.update(Duration::from_millis(33));
        let count = pages.set_text(text, note);
        self.pages = Some((pages, texture));
        Some(count)
    }

    /// Whether the book menu is up.
    pub fn book_open(&self) -> bool {
        self.book.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// The book's pages, while the book menu is up.
    pub fn book_pages(&mut self) -> Option<&mut BookPages> {
        self.pages.as_mut().map(|(p, _)| p)
    }

    /// Shows or hides the book menu's Take button.
    pub fn set_book_take(&mut self, take: Option<bool>) {
        if let Some(b) = self.book.as_mut() {
            b.item.set_take(take);
        }
    }

    /// Closes the book menu.
    pub fn close_book(&mut self) {
        if let Some((p, _)) = self.pages.as_mut() {
            p.prep_for_close();
        }
        self.pages = None;
        if let Some(b) = self.book.as_mut() {
            b.item.close();
        }
    }

    /// What the player did in the book menu since the last take.
    pub fn take_book_events(&mut self) -> Vec<BookEvent> {
        self.book
            .as_mut()
            .map(|s| s.item.take_events())
            .unwrap_or_default()
    }

    /// The page at `left + offset` as the movie draws it: `PAGE_PIXELS`
    /// square, premultiplied RGBA8, the stage from the top left. None
    /// without a GPU or a book.
    pub fn book_page_rgba(&mut self, offset: usize) -> Option<Vec<u8>> {
        let (g, _) = self.gpu.as_ref()?;
        let (pages, texture) = self.pages.as_mut()?;
        let texture = texture.as_ref()?;
        pages.show(offset);
        pages.update(Duration::ZERO);
        pages.render();
        let t = texture.lock().unwrap_or_else(|e| e.into_inner());
        match crate::gpu::read_rgba(g.device(), g.queue(), &t) {
            Ok(px) => Some(px),
            Err(e) => {
                eprintln!("ui: book page: {e}");
                None
            }
        }
    }

    /// The inventory, container or barter menu, when it loaded.
    pub fn item_menu(&mut self, kind: ItemMenuKind) -> Option<&mut ItemMenu> {
        match kind {
            ItemMenuKind::Inventory => self.inventory.as_mut(),
            ItemMenuKind::Container => self.container.as_mut(),
            ItemMenuKind::Barter => self.barter.as_mut(),
        }
        .map(|s| &mut s.item)
    }

    fn item_slot(&self, kind: ItemMenuKind) -> Option<&Slot<ItemMenu>> {
        match kind {
            ItemMenuKind::Inventory => self.inventory.as_ref(),
            ItemMenuKind::Container => self.container.as_ref(),
            ItemMenuKind::Barter => self.barter.as_ref(),
        }
    }

    /// The item menu that is open, if any.
    pub fn open_item_menu(&self) -> Option<ItemMenuKind> {
        [&self.inventory, &self.container, &self.barter]
            .into_iter()
            .flatten()
            .find(|s| s.item.is_open())
            .map(|s| s.item.kind())
    }

    /// What the player did in the item menus since the last take.
    pub fn take_item_events(&mut self) -> Vec<(ItemMenuKind, ItemMenuEvent)> {
        let mut out = Vec::new();
        for kind in ITEM_MENUS {
            if let Some(m) = self.item_menu(kind) {
                out.extend(m.take_events().into_iter().map(|e| (kind, e)));
            }
        }
        out
    }

    /// The dialogue menu, when it loaded.
    pub fn dialogue(&mut self) -> Option<&mut DialogueMenu> {
        self.dialogue.as_mut().map(|s| &mut s.item)
    }

    /// What the player did in the dialogue menu since the last take.
    pub fn take_dialogue_events(&mut self) -> Vec<DialogueEvent> {
        self.dialogue()
            .map(DialogueMenu::take_events)
            .unwrap_or_default()
    }

    fn dialogue_open(&self) -> bool {
        self.dialogue.as_ref().is_some_and(|s| s.item.is_open())
    }

    fn message_open(&self) -> bool {
        self.message.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// The HUD, when it loaded.
    pub fn hud(&mut self) -> Option<&mut Hud> {
        self.hud.as_mut().map(|s| &mut s.item)
    }

    /// The message box, when it loaded.
    pub fn message_box(&mut self) -> Option<&mut MessageBox> {
        self.message.as_mut().map(|s| &mut s.item)
    }

    /// Where the HUD and the message box came from (none: not loaded).
    pub fn origins(&self) -> (Option<MenuOrigin>, Option<MenuOrigin>) {
        (
            self.hud.as_ref().map(|s| s.origin),
            self.message.as_ref().map(|s| s.origin),
        )
    }

    /// Whether a menu takes the keyboard and mouse from the game.
    pub fn wants_input(&self) -> bool {
        self.message_open()
            || self.dialogue_open()
            || self.open_item_menu().is_some()
            || self.lockpicking_open()
            || self.book_open()
            || self.crafting_open()
    }

    /// Whether [`UiLayer::render`] draws the HUD: not while the
    /// lockpicking or the book menu stands for it. While crafting it is
    /// drawn in its crafting mode ([`Hud::mode`]) over the crafting menu,
    /// so what crafting tells the player shows.
    pub fn hud_drawn(&self) -> bool {
        self.hud.is_some() && !self.lockpicking_open() && !self.book_open()
    }

    /// `Debug.Notification` (logged without a HUD).
    pub fn notify(&mut self, text: &str) {
        match self.hud() {
            Some(h) => h.notify(text),
            None => eprintln!("notification: {text}"),
        }
    }

    /// `Debug.MessageBox` (one `Ok` button) or a message with buttons
    /// (logged, and never answered, without a message box).
    pub fn message(&mut self, text: &str, buttons: &[&str]) {
        match self.message_box() {
            Some(m) => m.show(text, buttons),
            None => eprintln!("message box: {text}"),
        }
    }

    /// Message box answers since the last take.
    pub fn take_answers(&mut self) -> Vec<MessageAnswer> {
        self.message_box()
            .map(MessageBox::take_answers)
            .unwrap_or_default()
    }

    /// A key, for the open menu (the HUD takes none): the message box
    /// when one is up, then the lockpicking menu, an item menu, the
    /// dialogue menu.
    pub fn key(&mut self, key: UiKey, down: bool) {
        if self.message_open() {
            if let Some(m) = self.message_box() {
                m.key(key, down);
            }
        } else if self.book_open() {
            if let Some(b) = self.book.as_mut() {
                b.item.key(key, down);
            }
        } else if self.lockpicking_open() {
            if let Some(l) = self.lockpicking() {
                l.key(key, down);
            }
        } else if self.crafting_open() {
            if let Some(c) = self.crafting() {
                c.key(key, down);
            }
        } else if let Some(kind) = self.open_item_menu() {
            if let Some(m) = self.item_menu(kind) {
                m.key(key, down);
            }
        } else if let Some(d) = self.dialogue() {
            d.key(key, down);
        }
        self.check_overruns();
    }

    pub fn mouse(&mut self, m: UiMouse) {
        if self.book_open() && !self.message_open() {
            return;
        }
        if self.message_open() {
            if let Some(b) = self.message_box() {
                b.mouse(m);
            }
        } else if self.crafting_open() {
            if let Some(c) = self.crafting() {
                c.mouse(m);
            }
        } else if let Some(kind) = self.open_item_menu() {
            if let Some(i) = self.item_menu(kind) {
                i.mouse(m);
            }
        } else if let Some(d) = self.dialogue() {
            d.mouse(m);
        }
        self.check_overruns();
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
        if let Some(h) = self.hud() {
            h.menu_mut().resize(width, height);
        }
        if let Some(m) = self.message_box() {
            m.menu_mut().resize(width, height);
        }
        if let Some(d) = self.dialogue() {
            d.menu_mut().resize(width, height);
        }
        for kind in ITEM_MENUS {
            if let Some(i) = self.item_menu(kind) {
                i.menu_mut().resize(width, height);
            }
        }
        if let Some(l) = self.lockpicking() {
            l.menu_mut().resize(width, height);
        }
        if let Some(b) = self.book.as_mut() {
            b.item.menu_mut().resize(width, height);
        }
        if let Some(c) = self.crafting() {
            c.menu_mut().resize(width, height);
        }
    }

    /// Advances the menus by `dt` with the game's `state`.
    pub fn update(&mut self, dt: Duration, state: &HudState) {
        let t = Instant::now();
        // Under the crafting menu the HUD shows only its notifications
        // (what crafting tells the player, the skill increases); the
        // movie has no crafting mode, and its inventory mode is the one
        // that keeps just those.
        let mode = self.crafting_open().then_some(HUD_CRAFTING_MODE);
        if let Some(h) = self.hud() {
            h.set_mode(mode);
            h.update(state);
            h.menu_mut().advance(dt);
        }
        if let Some(m) = self.message_box() {
            m.update(dt);
        }
        if let Some(d) = self.dialogue() {
            d.update(dt);
        }
        for kind in ITEM_MENUS {
            if let Some(i) = self.item_menu(kind) {
                i.update(dt);
            }
        }
        if let Some(l) = self.lockpicking() {
            l.update(dt);
        }
        if let Some(b) = self.book.as_mut() {
            b.item.update(dt);
        }
        if let Some((p, _)) = self.pages.as_mut() {
            p.update(dt);
        }
        if let Some(c) = self.crafting() {
            c.update(dt);
        }
        self.check_overruns();
        self.record(t.elapsed());
    }

    /// Draws the menus over `view` (the frame the game just drew).
    pub fn render(&mut self, view: &wgpu::TextureView) {
        let t = Instant::now();
        // The lockpicking menu and the book menu stand for the HUD while
        // they are up; the book hides the item menu it was read from.
        // Under the crafting menu the HUD shows only its notifications,
        // drawn over the menu ([`composite_order`]).
        let picking = self.lockpicking_open();
        let reading = self.book_open();
        let crafting = self.crafting_open();
        let hud = self.hud_drawn();
        if hud && let Some(h) = self.hud() {
            h.menu_mut().render();
        }
        if let Some(c) = self.crafting() {
            c.render();
        }
        if let Some(l) = self.lockpicking() {
            l.render();
        }
        if let Some(b) = self.book.as_mut() {
            b.item.render();
        }
        let open = self.message_open();
        let talking = self.dialogue_open();
        let items = self.open_item_menu().filter(|_| !reading);
        if let Some(m) = self.message_box() {
            m.render();
        }
        if items.is_none()
            && let Some(d) = self.dialogue()
        {
            d.render();
        }
        if let Some(i) = items.and_then(|k| self.item_menu(k)) {
            i.render();
        }
        if let Some((g, c)) = &self.gpu {
            let shown = Shown {
                hud,
                picking,
                crafting,
                reading,
                items: items.is_some(),
                talking,
                message: open,
            };
            let menus: Vec<&UiTexture> = composite_order(shown)
                .into_iter()
                .filter_map(|drawn| match drawn {
                    Drawn::Hud => self.hud.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Lockpicking => {
                        self.lockpicking.as_ref().and_then(|s| s.texture.as_ref())
                    }
                    Drawn::Crafting => self.crafting.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Book => self.book.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Item => items
                        .and_then(|k| self.item_slot(k))
                        .and_then(|s| s.texture.as_ref()),
                    Drawn::Dialogue => self.dialogue.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Message => self.message.as_ref().and_then(|s| s.texture.as_ref()),
                })
                .collect();
            let mut enc = g
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ui") });
            c.draw(g.device(), &mut enc, view, &menus);
            g.queue().submit([enc.finish()]);
        }
        // Rendering is part of the same frame's UI time.
        if let Some(last) = self.times.back_mut() {
            *last += t.elapsed();
        }
    }

    /// A renderer (and its texture) for one menu.
    fn renderer(
        &self,
        size: (u32, u32),
    ) -> Result<(Box<dyn RenderBackend>, Option<UiTexture>), UiError> {
        match &self.gpu {
            Some((g, _)) => {
                let (renderer, texture) = g.renderer(size)?;
                Ok((renderer, Some(texture)))
            }
            None => Ok((
                Box::new(ruffle_render::backend::null::NullRenderer::new(
                    ruffle_render::backend::ViewportDimensions {
                        width: size.0,
                        height: size.1,
                        scale_factor: 1.0,
                    },
                )),
                None,
            )),
        }
    }

    /// Loads `path`'s movie from `origin`.
    fn load(&self, path: &str, origin: MenuOrigin) -> Result<(Menu, Option<UiTexture>), UiError> {
        self.load_sized(path, origin, self.size)
    }

    /// [`UiLayer::load`] into a `size` viewport.
    fn load_sized(
        &self,
        path: &str,
        origin: MenuOrigin,
        size: (u32, u32),
    ) -> Result<(Menu, Option<UiTexture>), UiError> {
        let bytes = match origin {
            MenuOrigin::Mod => self.assets.read(path),
            MenuOrigin::Base => self
                .assets
                .read_vanilla(path)
                .or_else(|| self.assets.read(path)),
        }
        .ok_or_else(|| UiError::NotFound(path.to_string()))?;
        let (renderer, texture) = self.renderer(size)?;
        let menu = Menu::from_bytes(Arc::clone(&self.assets), path, &bytes, renderer, size)?;
        Ok((menu, texture))
    }

    /// Loads `path`, from a mod when it replaces it and the options allow
    /// it, else (or when the mod's fails) the base game's.
    fn open(&self, path: &str) -> Option<(Menu, Option<UiTexture>, MenuOrigin)> {
        if self.assets.is_modded(path) {
            if self.options.modded_menus {
                match self.load(path, MenuOrigin::Mod) {
                    Ok((m, t)) => return Some((m, t, MenuOrigin::Mod)),
                    Err(e) => {
                        eprintln!("ui: {path} from a mod failed ({e}); using the base game's")
                    }
                }
            } else {
                eprintln!(
                    "ui: a mod replaces {path}; using the base game's (modded menus are off)"
                );
            }
        }
        match self.load(path, MenuOrigin::Base) {
            Ok((m, t)) => Some((m, t, MenuOrigin::Base)),
            Err(e) => {
                eprintln!("ui: {path} off: {e}");
                None
            }
        }
    }

    /// A mod's menu whose script ran into the time limit is swapped for
    /// the base game's (the player stopped the script mid-way, so the
    /// movie cannot be trusted from then on).
    fn check_overruns(&mut self) {
        let hud = self
            .hud
            .as_mut()
            .and_then(|s| overran(HUD, s.item.menu(), s.origin, &mut s.warned))
            == Some(true);
        if hud && let Some((menu, texture, origin)) = self.open_base(HUD) {
            self.hud = Some(Slot {
                item: Hud::new(menu),
                texture,
                origin,
                warned: false,
            });
        }
        let message = self
            .message
            .as_mut()
            .and_then(|s| overran(MESSAGE_BOX, s.item.menu(), s.origin, &mut s.warned))
            == Some(true);
        if message
            && let Some((menu, texture, origin)) = self.open_base(MESSAGE_BOX)
            && let Some(slot) = self.message.as_mut()
        {
            slot.item.replace_menu(menu);
            slot.texture = texture;
            slot.origin = origin;
        }
        self.check_dialogue_overrun();
    }

    fn check_dialogue_overrun(&mut self) {
        let swap = self
            .dialogue
            .as_mut()
            .and_then(|s| overran(DIALOGUE, s.item.menu(), s.origin, &mut s.warned))
            == Some(true);
        if swap
            && let Some((menu, texture, origin)) = self.open_base(DIALOGUE)
            && let Some(slot) = self.dialogue.as_mut()
        {
            slot.item.replace_menu(menu);
            slot.texture = texture;
            slot.origin = origin;
        }
    }

    fn open_base(&self, path: &str) -> Option<(Menu, Option<UiTexture>, MenuOrigin)> {
        match self.load(path, MenuOrigin::Base) {
            Ok((m, t)) => Some((m, t, MenuOrigin::Base)),
            Err(e) => {
                eprintln!("ui: the base game's {path} failed too: {e}");
                None
            }
        }
    }

    fn record(&mut self, d: Duration) {
        if self.times.len() == UiTimings::WINDOW {
            self.times.pop_front();
        }
        self.times.push_back(d);
    }

    pub fn timings(&self) -> UiTimings {
        let n = self.times.len().max(1) as u32;
        UiTimings {
            last: self.times.back().copied().unwrap_or_default(),
            mean: self.times.iter().sum::<Duration>() / n,
            max: self.times.iter().max().copied().unwrap_or_default(),
        }
    }
}

/// A menu's texture in [`UiLayer::render`]'s composite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawn {
    Hud,
    Lockpicking,
    Crafting,
    Book,
    Item,
    Dialogue,
    Message,
}

/// Which menus are up for one frame's composite.
#[derive(Debug, Clone, Copy, Default)]
struct Shown {
    /// [`UiLayer::hud_drawn`].
    hud: bool,
    picking: bool,
    crafting: bool,
    reading: bool,
    /// An item menu is up (and not hidden by the book read from it).
    items: bool,
    talking: bool,
    message: bool,
}

/// The textures [`UiLayer::render`] composites, bottom first. The
/// lockpicking, crafting and book menus take the place of one another
/// (in that priority) over the HUD, except that under the crafting menu
/// the HUD, in its inventory mode, shows only the notifications and quest
/// updates and goes over the menu, so what crafting tells the player is
/// not hidden by it. An item menu hides the dialogue menu; the message
/// box is on top.
fn composite_order(s: Shown) -> Vec<Drawn> {
    let mut order = Vec::new();
    let hud_over = s.crafting && !s.picking;
    if s.hud && !hud_over {
        order.push(Drawn::Hud);
    }
    if s.picking {
        order.push(Drawn::Lockpicking);
    } else if s.crafting {
        order.push(Drawn::Crafting);
    } else if s.reading {
        order.push(Drawn::Book);
    }
    if s.hud && hud_over {
        order.push(Drawn::Hud);
    }
    if s.items {
        order.push(Drawn::Item);
    }
    if s.talking && !s.items && !s.reading {
        order.push(Drawn::Dialogue);
    }
    if s.message {
        order.push(Drawn::Message);
    }
    order
}

/// Whether `menu` (from `origin`) must be swapped for the base game's:
/// `Some(true)` for a mod's movie that ran into the script time limit.
/// The base game's own is only warned about, once.
fn overran(path: &str, menu: &Menu, origin: MenuOrigin, warned: &mut bool) -> Option<bool> {
    if !menu.overran() {
        return None;
    }
    match origin {
        MenuOrigin::Mod => {
            eprintln!(
                "ui: a script in the mod's {path} ran into the time limit; using the base game's"
            );
            Some(true)
        }
        MenuOrigin::Base => {
            if !*warned {
                eprintln!("ui: a script in {path} ran into the time limit");
                *warned = true;
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{Asm, SET_MEMBER};
    use crate::patch::{TAG_DO_ACTION, build_movie, tag};

    const POP: u8 = 0x17;
    const INIT_OBJECT: u8 = 0x43;
    const JUMP: u8 = 0x99;

    /// A movie whose frame 1 runs `code`.
    fn movie(code: &Asm) -> Vec<u8> {
        let mut action = code.0.clone();
        action.push(0);
        build_movie(10, 640, 480, &[tag(TAG_DO_ACTION, &action)])
    }

    fn empty_movie() -> Vec<u8> {
        movie(&Asm::default())
    }

    /// `_root.MessageMenu = {InitExtensions: function () { for (;;) {} }}`:
    /// a message box whose set-up never returns.
    fn spinning_message_box() -> Vec<u8> {
        let mut spin = Asm::default();
        spin.long_op(JUMP, &(-5i16).to_le_bytes());
        let mut code = Asm::default();
        code.var("_root")
            .push_str("MessageMenu")
            .push_str("InitExtensions")
            .function(&[], &spin.0)
            .push_int(1)
            .op(INIT_OBJECT)
            .op(SET_MEMBER);
        movie(&code)
    }

    /// The base game's movies for both menus; `mods` replaces some.
    fn assets(mods: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> Arc<UiAssets> {
        let base = |p: &str| {
            (p == HUD || p == MESSAGE_BOX || p == DIALOGUE || p == INVENTORY || p == CONTAINER)
                .then(empty_movie)
        };
        UiAssets::with_vanilla(move |p| mods(p).or_else(|| base(p)), base)
    }

    fn layer(assets: Arc<UiAssets>, modded_menus: bool) -> UiLayer {
        UiLayer::new(assets, None, (640, 480), UiOptions { modded_menus })
    }

    #[test]
    fn the_hud_goes_over_the_crafting_menu() {
        let crafting = Shown {
            hud: true,
            crafting: true,
            ..Shown::default()
        };
        assert_eq!(composite_order(crafting), [Drawn::Crafting, Drawn::Hud]);
        let message = Shown {
            message: true,
            ..crafting
        };
        assert_eq!(
            composite_order(message),
            [Drawn::Crafting, Drawn::Hud, Drawn::Message]
        );
    }

    #[test]
    fn the_hud_stays_under_the_other_menus() {
        let hud = Shown {
            hud: true,
            ..Shown::default()
        };
        assert_eq!(composite_order(hud), [Drawn::Hud]);
        let items = Shown {
            items: true,
            talking: true,
            ..hud
        };
        assert_eq!(composite_order(items), [Drawn::Hud, Drawn::Item]);
        let talking = Shown {
            talking: true,
            ..hud
        };
        assert_eq!(composite_order(talking), [Drawn::Hud, Drawn::Dialogue]);
        let picking = Shown {
            picking: true,
            crafting: true,
            ..Shown::default()
        };
        assert_eq!(composite_order(picking), [Drawn::Lockpicking]);
        let reading = Shown {
            reading: true,
            talking: true,
            ..Shown::default()
        };
        assert_eq!(composite_order(reading), [Drawn::Book]);
    }

    #[test]
    fn a_mods_menus_are_only_used_when_allowed() {
        let mut code = Asm::default();
        code.push_null().op(POP);
        let other = movie(&code);
        let a = assets(move |p| (p == HUD).then(|| other.clone()));
        assert_eq!(
            layer(Arc::clone(&a), false).origins(),
            (Some(MenuOrigin::Base), Some(MenuOrigin::Base))
        );
        assert_eq!(
            layer(a, true).origins(),
            (Some(MenuOrigin::Mod), Some(MenuOrigin::Base))
        );
    }

    #[test]
    fn a_mods_menu_that_fails_to_load_falls_back_and_one_failure_leaves_the_rest() {
        let a = assets(|p| (p == MESSAGE_BOX).then(|| b"not a movie".to_vec()));
        assert_eq!(
            layer(a, true).origins(),
            (Some(MenuOrigin::Base), Some(MenuOrigin::Base))
        );
        // No HUD at all: the message box still runs.
        let only_box = UiAssets::new(|p| (p == MESSAGE_BOX).then(empty_movie));
        let mut l = layer(only_box, false);
        assert_eq!(l.origins(), (None, Some(MenuOrigin::Base)));
        l.message("Still here", &[]);
        l.update(Duration::from_millis(16), &HudState::default());
        assert!(l.wants_input());
    }

    #[test]
    fn a_mods_menu_whose_script_runs_into_the_time_limit_is_swapped_for_the_base_games() {
        let spin = spinning_message_box();
        let a = assets(move |p| (p == MESSAGE_BOX).then(|| spin.clone()));
        let mut l = layer(a, true);
        assert_eq!(l.origins().1, Some(MenuOrigin::Mod));
        l.message("First", &["Yes", "No"]);
        l.message("Second", &[]);
        l.update(Duration::from_millis(16), &HudState::default());
        assert_eq!(l.origins().1, Some(MenuOrigin::Base));
        // The open message shows again on the base game's movie.
        let m = l.message_box().unwrap();
        assert_eq!(m.current().unwrap().text, "First");
        assert!(!m.menu().overran());
    }

    #[test]
    fn an_open_dialogue_menu_takes_the_input_under_the_message_box() {
        let mut l = layer(assets(|_| None), false);
        assert!(!l.wants_input());
        l.dialogue().expect("dialogue menu").open("Hulda");
        assert!(l.wants_input());
        // Tab goes to the dialogue menu.
        l.key(UiKey::Tab, true);
        assert_eq!(l.take_dialogue_events(), [DialogueEvent::Leave]);
        // A message box over it takes the keys instead.
        l.message("Wait", &[]);
        l.key(UiKey::Tab, true);
        assert!(l.take_dialogue_events().is_empty());
        // A layer without the movie has no dialogue menu.
        let only_box = UiAssets::new(|p| (p == MESSAGE_BOX).then(empty_movie));
        let mut l = layer(only_box, false);
        assert!(l.dialogue().is_none());
        assert!(l.take_dialogue_events().is_empty());
        assert!(l.item_menu(ItemMenuKind::Inventory).is_none());
        assert!(l.take_item_events().is_empty());
    }

    #[test]
    fn an_open_item_menu_takes_the_input_over_the_dialogue_menu() {
        use crate::item_menu::PlayerInfo;
        let mut l = layer(assets(|_| None), false);
        assert_eq!(l.open_item_menu(), None);
        l.dialogue().expect("dialogue menu").open("Hulda");
        l.item_menu(ItemMenuKind::Container)
            .expect("container menu")
            .open("Chest", &[], &PlayerInfo::default());
        assert_eq!(l.open_item_menu(), Some(ItemMenuKind::Container));
        assert!(l.wants_input());
        // Tab closes the container menu, not the dialogue menu under it.
        l.key(UiKey::Tab, true);
        assert!(l.take_dialogue_events().is_empty());
    }
}
