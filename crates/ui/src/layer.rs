//! The menus a game frame shows: the HUD under the inventory, container
//! and barter menus, under the dialogue menu, under the message box;
//! their input, drawing and timing. An item menu opened from dialogue
//! (barter) hides the dialogue menu while it is up.
//!
//! Each menu loads on its own, so one that fails leaves the others up.
//! Mods replace menu movies routinely, and a replacement may rely on
//! Scaleform behaviour the player lacks: a script can run away, and
//! allocate gigabytes within one frame. So a menu a mod replaces runs
//! under a [`ScriptBudget`] (script actions and heap growth per call,
//! checked before every action). When the mod's movie fails to load or
//! one of its scripts runs past the budget, the base game's movie takes
//! its place, with a warning. [`UiOptions::modded_menus`] off, the base
//! game's movies always run. They run under a larger budget: one of their
//! menus stopped is left (the game is told) and its movie loaded afresh.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ruffle_render::backend::RenderBackend;

use crate::book_menu::{BookClick, BookEvent, BookMenu, BookPages, PAGE_PIXELS};
use crate::console_menu::ConsoleMenu;
use crate::crafting_menu::{CraftingEvent, CraftingMenu};
use crate::dialogue_menu::{DialogueEvent, DialogueMenu};
use crate::gpu::{UiCompositor, UiGpu, UiTexture};
use crate::hud::{Hud, HudState, QuestUpdate};
use crate::item_menu::{ItemMenu, ItemMenuEvent, ItemMenuKind};
use crate::journal_menu::{JournalData, JournalEvent, JournalMenu, JournalPage};
use crate::level_up_menu::{LevelUpChoice, LevelUpMenu};
use crate::loading_menu::LoadingMenu;
use crate::lockpicking_menu::{LockpickingEvent, LockpickingMenu};
use crate::main_menu::MainMenu;
use crate::map_menu::{MapEvent, MapMenu};
use crate::menu::{Menu, ScriptBudget, ScriptPeaks, ScriptStop, UiKey, UiMouse};
use crate::message_box::{MessageAnswer, MessageBox};
use crate::race_sex_menu::{RaceSexEvent, RaceSexMenu};
use crate::sleep_wait_menu::{SleepWaitEvent, SleepWaitMenu};
use crate::stats_menu::{StatsEvent, StatsMenu};
use crate::training_menu::{TrainingEvent, TrainingMenu};
use crate::tween_menu::{TweenEvent, TweenMenu};
use crate::wheel::Wheel;
use crate::{UiAssets, UiError};

const HUD: &str = "interface/hudmenu.swf";
/// HUD sounds kept until the host takes them.
const MAX_HUD_SOUNDS: usize = 16;
const MESSAGE_BOX: &str = "interface/messagebox.swf";
const DIALOGUE: &str = "interface/dialoguemenu.swf";
const INVENTORY: &str = "interface/inventorymenu.swf";
const CONTAINER: &str = "interface/containermenu.swf";
const BARTER: &str = "interface/bartermenu.swf";
const MAGIC: &str = "interface/magicmenu.swf";
const FAVORITES: &str = "interface/favoritesmenu.swf";
const LOCKPICKING: &str = "interface/lockpickingmenu.swf";
const BOOK_BAR: &str = "interface/bookmenu.swf";
const BOOK_PAGES: &str = "interface/book.swf";
const CRAFTING: &str = crate::crafting_menu::PATH;
const STATS: &str = crate::stats_menu::PATH;
const LEVEL_UP: &str = crate::level_up_menu::PATH;
const RACE_SEX: &str = crate::race_sex_menu::PATH;
const TRAINING: &str = crate::training_menu::PATH;
const CONSOLE: &str = crate::console_menu::PATH;
const SLEEP_WAIT: &str = crate::sleep_wait_menu::PATH;
const TWEEN: &str = crate::tween_menu::PATH;
const JOURNAL: &str = crate::journal_menu::PATH;
const MAP: &str = crate::map_menu::PATH;
const MAIN_MENU: &str = crate::main_menu::PATH;
const LOADING: &str = crate::loading_menu::PATH;
/// The menus [`UiLayer::load_next`] loads.
const GAME_MENUS: usize = 17;
/// The HUD's mode under the crafting menu ([`Hud::set_mode`]).
pub const HUD_CRAFTING_MODE: &str = "InventoryMode";
/// The HUD's mode under the inventory.
///
/// This and the four below are the movie's own modes, and none of them
/// shows the subtitle (read from the running movie).
/// TODO(unverified): the movie has no mode for the container and magic
/// menus; they take the inventory's, so that no subtitle stands over them.
/// Under the message box and the favourites, which leave the HUD to be
/// seen, it stays as it was (the line under them waits with its voice).
/// Under the other menus that stop the world the HUD is not drawn
/// ([`UiLayer::hud_drawn`]).
pub const HUD_INVENTORY_MODE: &str = "InventoryMode";
/// The HUD's mode under the barter menu.
pub const HUD_BARTER_MODE: &str = "BarterMode";
/// The HUD's mode under a book.
pub const HUD_BOOK_MODE: &str = "BookMode";
/// The HUD's mode under the tween menu.
pub const HUD_TWEEN_MODE: &str = "TweenMode";
/// The HUD's mode under the map.
pub const HUD_MAP_MODE: &str = "WorldMapMode";
/// The HUD's mode while someone talks to the player: the crosshair and
/// its prompt, which would stand over the speaker's name, are hidden.
pub const HUD_DIALOGUE_MODE: &str = "DialogueMode";
/// The item menus, in the order they are looked at.
const ITEM_MENUS: [ItemMenuKind; 5] = [
    ItemMenuKind::Inventory,
    ItemMenuKind::Container,
    ItemMenuKind::Barter,
    ItemMenuKind::Magic,
    ItemMenuKind::Favorites,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiOptions {
    /// Use the menus mods replace, under `mod_budget` (falling back to
    /// the base game's when one fails to load or runs past it). On by
    /// default; off, the base game's are always used.
    pub modded_menus: bool,
    /// What one call into a mod's menu may spend.
    pub mod_budget: ScriptBudget,
}

impl Default for UiOptions {
    fn default() -> UiOptions {
        UiOptions {
            modded_menus: true,
            mod_budget: ScriptBudget::MOD,
        }
    }
}

/// One loaded menu, as [`UiLayer::statuses`] lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuStatus {
    /// `interface/hudmenu.swf`, …
    pub path: &'static str,
    pub origin: MenuOrigin,
    /// The most one call took.
    pub peaks: ScriptPeaks,
    /// Why its scripts were stopped, if they were.
    pub stopped: Option<ScriptStop>,
}

/// A menu's wrapper, as far as swapping its movie goes.
trait Swap {
    fn menu(&self) -> &Menu;
    /// Whether the menu is up.
    fn is_up(&self) -> bool {
        false
    }
    /// Leaves the menu without the movie (its scripts were stopped),
    /// telling the game what leaving it by hand would.
    fn give_up(&mut self) {}
    /// Whether it has something yet to show, which needs a working movie.
    fn waiting(&self) -> bool {
        false
    }
    /// Answers what waits, when there is no movie to show it on.
    fn refuse_waiting(&mut self) {}
    /// Runs on `menu` instead, showing again what was shown.
    fn swap(&mut self, menu: Menu);
}

impl Swap for Hud {
    fn menu(&self) -> &Menu {
        Hud::menu(self)
    }
    fn swap(&mut self, menu: Menu) {
        // The HUD's state comes from the game every frame; its mode (the
        // crafting menu's) is the layer's, so it stays.
        let mode = self.mode();
        *self = Hud::new(menu);
        self.set_mode(mode);
    }
}

impl Swap for CraftingMenu {
    fn menu(&self) -> &Menu {
        CraftingMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.close();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for MessageBox {
    fn menu(&self) -> &Menu {
        MessageBox::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.dismiss();
    }
    fn waiting(&self) -> bool {
        self.has_queued()
    }
    fn refuse_waiting(&mut self) {
        self.decline_queued();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for DialogueMenu {
    fn menu(&self) -> &Menu {
        DialogueMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.abandon();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for ItemMenu {
    fn menu(&self) -> &Menu {
        ItemMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.take_down();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for LockpickingMenu {
    fn menu(&self) -> &Menu {
        LockpickingMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.abandon();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for StatsMenu {
    fn menu(&self) -> &Menu {
        StatsMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.close();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for LevelUpMenu {
    fn menu(&self) -> &Menu {
        LevelUpMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.close();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for RaceSexMenu {
    fn menu(&self) -> &Menu {
        RaceSexMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.close();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for ConsoleMenu {
    fn menu(&self) -> &Menu {
        ConsoleMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.close();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}
impl Swap for TrainingMenu {
    fn menu(&self) -> &Menu {
        TrainingMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.close();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for SleepWaitMenu {
    fn menu(&self) -> &Menu {
        SleepWaitMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        SleepWaitMenu::give_up(self);
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for TweenMenu {
    fn menu(&self) -> &Menu {
        TweenMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.close();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for BookMenu {
    fn menu(&self) -> &Menu {
        BookMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.abandon();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for JournalMenu {
    fn menu(&self) -> &Menu {
        JournalMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.close();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
}

impl Swap for MainMenu {
    fn menu(&self) -> &Menu {
        MainMenu::menu(self)
    }

    fn swap(&mut self, menu: Menu) {
        let saves = self.shown();
        *self = MainMenu::new(menu);
        if let Some(saves) = saves {
            self.show(saves);
        }
    }
}

impl Swap for LoadingMenu {
    fn menu(&self) -> &Menu {
        LoadingMenu::menu(self)
    }

    fn is_up(&self) -> bool {
        self.is_open()
    }

    fn swap(&mut self, menu: Menu) {
        let open = self.is_open();
        *self = LoadingMenu::new(menu);
        if open {
            self.open();
        }
    }
}

impl Swap for MapMenu {
    fn menu(&self) -> &Menu {
        MapMenu::menu(self)
    }
    fn is_up(&self) -> bool {
        self.is_open()
    }
    fn give_up(&mut self) {
        self.close();
    }
    fn swap(&mut self, menu: Menu) {
        self.replace_menu(menu);
    }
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
    /// Its script was stopped and that was dealt with (warned once).
    warned: bool,
    /// Its movie was loaded afresh after its script was stopped.
    reloaded: bool,
}

/// A menu that takes the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MouseMenu {
    Message,
    LevelUp,
    RaceSex,
    Stats,
    Training,
    SleepWait,
    Crafting,
    Item(ItemMenuKind),
    Tween,
    Dialogue,
    Journal,
    Map,
    Main,
}

/// The HUD and the message box, drawn over the game.
pub struct UiLayer {
    assets: Arc<UiAssets>,
    options: UiOptions,
    size: (u32, u32),
    hud: Option<Slot<Hud>>,
    /// The sounds the HUD asked for, until the host takes them.
    hud_sounds: Vec<String>,
    message: Option<Slot<MessageBox>>,
    dialogue: Option<Slot<DialogueMenu>>,
    inventory: Option<Slot<ItemMenu>>,
    container: Option<Slot<ItemMenu>>,
    barter: Option<Slot<ItemMenu>>,
    magic: Option<Slot<ItemMenu>>,
    favorites: Option<Slot<ItemMenu>>,
    lockpicking: Option<Slot<LockpickingMenu>>,
    book: Option<Slot<BookMenu>>,
    crafting: Option<Slot<CraftingMenu>>,
    stats: Option<Slot<StatsMenu>>,
    level_up: Option<Slot<LevelUpMenu>>,
    race_sex: Option<Slot<RaceSexMenu>>,
    training: Option<Slot<TrainingMenu>>,
    /// The console, over everything ([`UiLayer::console`]).
    console: Option<Slot<ConsoleMenu>>,
    sleep_wait: Option<Slot<SleepWaitMenu>>,
    tween: Option<Slot<TweenMenu>>,
    /// The journal, loaded as it opens (its movie keeps its pages' state).
    journal: Option<Slot<JournalMenu>>,
    /// The world map, loaded as it opens.
    map: Option<Slot<MapMenu>>,
    /// The main menu, in a layer of its own ([`UiLayer::main_menu_layer`]).
    main_menu: Option<Slot<MainMenu>>,
    /// The loading screen.
    loading: Option<Slot<LoadingMenu>>,
    /// The game menus loaded so far, of [`GAME_MENUS`].
    loaded: usize,
    /// The pages of the book being read (a movie per book).
    pages: Option<(BookPages, Option<UiTexture>)>,
    /// The menu that took the mouse button's press, until its release.
    pressed: Option<MouseMenu>,
    /// The mouse wheel's turns not yet sent to the menu in front.
    wheel: Wheel<MouseMenu>,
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
        let mut layer = UiLayer::stepped(assets, gpu, size, options);
        while !layer.load_next() {}
        layer
    }

    /// [`UiLayer::new`] with only the loading screen and the console
    /// loaded: the other
    /// menus load one at a time ([`UiLayer::load_next`]), so that the
    /// screen goes on between them.
    pub fn stepped(
        assets: Arc<UiAssets>,
        gpu: Option<(UiGpu, wgpu::TextureFormat)>,
        size: (u32, u32),
        options: UiOptions,
    ) -> UiLayer {
        let mut layer = UiLayer::empty(assets, gpu, size, options);
        layer.loading = layer.open(LOADING).map(|(menu, texture, origin)| Slot {
            item: LoadingMenu::new(menu),
            texture,
            origin,
            warned: false,
            reloaded: false,
        });
        // Small, and the console may be wanted while the rest load.
        layer.load_console();
        layer
    }

    /// Whether every menu has been loaded.
    pub fn complete(&self) -> bool {
        self.loaded >= GAME_MENUS
    }

    /// The loading screen, when it loaded.
    pub fn loading(&mut self) -> Option<&mut LoadingMenu> {
        self.loading.as_mut().map(|s| &mut s.item)
    }

    pub fn loading_open(&self) -> bool {
        self.loading.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// The layer of the main menu: its movie and the message box alone,
    /// so that it is up at once. `None` without the movie.
    pub fn main_menu_layer(
        assets: Arc<UiAssets>,
        gpu: Option<(UiGpu, wgpu::TextureFormat)>,
        size: (u32, u32),
        options: UiOptions,
    ) -> Option<UiLayer> {
        let mut layer = UiLayer::empty(assets, gpu, size, options);
        let (menu, texture, origin) = layer.open(MAIN_MENU)?;
        layer.main_menu = Some(Slot {
            item: MainMenu::new(menu),
            texture,
            origin,
            warned: false,
            reloaded: false,
        });
        layer.load_message_box();
        layer.load_console();
        Some(layer)
    }

    /// The main menu, in its layer.
    pub fn main_menu(&mut self) -> Option<&mut MainMenu> {
        self.main_menu.as_mut().map(|s| &mut s.item)
    }

    fn load_console(&mut self) {
        self.console = self.open(CONSOLE).map(|(menu, texture, origin)| Slot {
            item: ConsoleMenu::new(menu),
            texture,
            origin,
            warned: false,
            reloaded: false,
        });
    }

    /// The console, when it loaded.
    pub fn console(&mut self) -> Option<&mut ConsoleMenu> {
        self.console.as_mut().map(|s| &mut s.item)
    }

    /// Whether the console has the input.
    pub fn console_open(&self) -> bool {
        self.console.as_ref().is_some_and(|s| s.item.is_open())
    }

    fn load_message_box(&mut self) {
        self.message = self.open(MESSAGE_BOX).map(|(menu, texture, origin)| Slot {
            item: MessageBox::new(menu),
            texture,
            origin,
            warned: false,
            reloaded: false,
        });
    }

    fn empty(
        assets: Arc<UiAssets>,
        gpu: Option<(UiGpu, wgpu::TextureFormat)>,
        size: (u32, u32),
        options: UiOptions,
    ) -> UiLayer {
        let gpu = gpu.map(|(g, format)| {
            let c = UiCompositor::new(g.device(), format);
            (g, c)
        });
        UiLayer {
            assets,
            options,
            size,
            hud: None,
            hud_sounds: Vec::new(),
            message: None,
            dialogue: None,
            inventory: None,
            container: None,
            barter: None,
            magic: None,
            favorites: None,
            lockpicking: None,
            book: None,
            crafting: None,
            stats: None,
            level_up: None,
            race_sex: None,
            training: None,
            console: None,
            sleep_wait: None,
            tween: None,
            journal: None,
            map: None,
            main_menu: None,
            loading: None,
            loaded: 0,
            pages: None,
            pressed: None,
            wheel: Wheel::default(),
            gpu,
            times: Default::default(),
        }
    }

    /// Loads the next of the game's menus; true once all are.
    pub fn load_next(&mut self) -> bool {
        let layer = self;
        match layer.loaded {
            0 => {
                layer.hud = layer.open(HUD).map(|(menu, texture, origin)| Slot {
                    item: Hud::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            1 => layer.load_message_box(),
            2 => {
                layer.dialogue = layer.open(DIALOGUE).map(|(menu, texture, origin)| Slot {
                    item: DialogueMenu::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            3 => layer.inventory = layer.open_items(INVENTORY, ItemMenuKind::Inventory),
            4 => layer.container = layer.open_items(CONTAINER, ItemMenuKind::Container),
            5 => layer.barter = layer.open_items(BARTER, ItemMenuKind::Barter),
            6 => layer.magic = layer.open_items(MAGIC, ItemMenuKind::Magic),
            7 => layer.favorites = layer.open_items(FAVORITES, ItemMenuKind::Favorites),
            8 => {
                layer.lockpicking = layer.open(LOCKPICKING).map(|(menu, texture, origin)| Slot {
                    item: LockpickingMenu::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            9 => {
                layer.book = layer.open(BOOK_BAR).map(|(menu, texture, origin)| Slot {
                    item: BookMenu::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            10 => {
                layer.crafting = layer.open(CRAFTING).map(|(menu, texture, origin)| Slot {
                    item: CraftingMenu::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            11 => {
                layer.stats = layer.open(STATS).map(|(menu, texture, origin)| Slot {
                    item: StatsMenu::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            12 => {
                layer.level_up = layer.open(LEVEL_UP).map(|(menu, texture, origin)| Slot {
                    item: LevelUpMenu::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            13 => {
                layer.training = layer.open(TRAINING).map(|(menu, texture, origin)| Slot {
                    item: TrainingMenu::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            14 => {
                layer.sleep_wait = layer.open(SLEEP_WAIT).map(|(menu, texture, origin)| Slot {
                    item: SleepWaitMenu::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            15 => {
                layer.tween = layer.open(TWEEN).map(|(menu, texture, origin)| Slot {
                    item: TweenMenu::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            16 => {
                layer.race_sex = layer.open(RACE_SEX).map(|(menu, texture, origin)| Slot {
                    item: RaceSexMenu::new(menu),
                    texture,
                    origin,
                    warned: false,
                    reloaded: false,
                })
            }
            _ => return true,
        }
        layer.loaded += 1;
        layer.complete()
    }

    fn open_items(&self, path: &str, kind: ItemMenuKind) -> Option<Slot<ItemMenu>> {
        self.open(path).map(|(menu, texture, origin)| Slot {
            item: ItemMenu::new(menu, kind),
            texture,
            origin,
            warned: false,
            reloaded: false,
        })
    }

    /// The sleep and wait menu, when it loaded.
    pub fn sleep_wait(&mut self) -> Option<&mut SleepWaitMenu> {
        self.sleep_wait.as_mut().map(|s| &mut s.item)
    }

    /// Whether the sleep and wait menu is up.
    pub fn sleep_wait_open(&self) -> bool {
        self.sleep_wait.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// What the player did in the sleep and wait menu since the last take.
    pub fn take_sleep_wait_events(&mut self) -> Vec<SleepWaitEvent> {
        self.sleep_wait()
            .map(SleepWaitMenu::take_events)
            .unwrap_or_default()
    }

    /// The training menu, when it loaded.
    pub fn training(&mut self) -> Option<&mut TrainingMenu> {
        self.training.as_mut().map(|s| &mut s.item)
    }

    /// Whether the training menu is up.
    pub fn training_open(&self) -> bool {
        self.training.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// What the player did in the training menu since the last take.
    pub fn take_training_events(&mut self) -> Vec<TrainingEvent> {
        self.training()
            .map(TrainingMenu::take_events)
            .unwrap_or_default()
    }

    /// The tween menu, when it loaded.
    pub fn tween(&mut self) -> Option<&mut TweenMenu> {
        self.tween.as_mut().map(|s| &mut s.item)
    }

    /// Whether the tween menu is up.
    pub fn tween_open(&self) -> bool {
        self.tween.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// What the player did in the tween menu since the last take.
    pub fn take_tween_events(&mut self) -> Vec<TweenEvent> {
        self.tween().map(TweenMenu::take_events).unwrap_or_default()
    }

    /// Opens the journal on `page`, on a fresh movie. False when it
    /// cannot load.
    pub fn open_journal(&mut self, page: JournalPage, data: JournalData) -> bool {
        let Some((menu, texture, origin)) = self.open(JOURNAL) else {
            return false;
        };
        let mut item = JournalMenu::new(menu);
        item.open(page, data);
        self.journal = Some(Slot {
            item,
            texture,
            origin,
            warned: false,
            reloaded: false,
        });
        self.check_overruns();
        true
    }

    /// The journal, while it is open (or closed and not yet taken).
    pub fn journal(&mut self) -> Option<&mut JournalMenu> {
        self.journal.as_mut().map(|s| &mut s.item)
    }

    /// Whether the journal is up: the game stands still under it.
    pub fn journal_open(&self) -> bool {
        self.journal.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// What the player did in the journal since the last take; its movie
    /// is let go once it closed.
    pub fn take_journal_events(&mut self) -> Vec<JournalEvent> {
        let events = self
            .journal()
            .map(JournalMenu::take_events)
            .unwrap_or_default();
        if !self.journal_open() {
            self.journal = None;
        }
        events
    }

    /// Opens the world map on a movie fresh from the data; false
    /// without one.
    pub fn open_map(&mut self) -> bool {
        let Some((menu, texture, origin)) = self.open(MAP) else {
            return false;
        };
        self.map = Some(Slot {
            item: MapMenu::new(menu),
            texture,
            origin,
            warned: false,
            reloaded: false,
        });
        self.check_overruns();
        true
    }

    /// The world map, while it is up.
    pub fn map(&mut self) -> Option<&mut MapMenu> {
        self.map.as_mut().map(|s| &mut s.item)
    }

    /// Whether the world map is up.
    pub fn map_open(&self) -> bool {
        self.map.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// What the player did in the map since the last take; its movie is
    /// let go once it closed.
    pub fn take_map_events(&mut self) -> Vec<MapEvent> {
        let events = self.map().map(MapMenu::take_events).unwrap_or_default();
        if !self.map_open() {
            self.map = None;
        }
        events
    }

    /// Takes the map down with nothing said (a load).
    pub fn drop_map(&mut self) {
        self.map = None;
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

    /// The skills menu, when it loaded.
    pub fn stats(&mut self) -> Option<&mut StatsMenu> {
        self.stats.as_mut().map(|s| &mut s.item)
    }

    /// Whether the skills menu is up.
    pub fn stats_open(&self) -> bool {
        self.stats.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// What the player did in the skills menu since the last take.
    pub fn take_stats_events(&mut self) -> Vec<StatsEvent> {
        self.stats().map(StatsMenu::take_events).unwrap_or_default()
    }

    /// Character creation's menu, when it loaded.
    pub fn race_sex(&mut self) -> Option<&mut RaceSexMenu> {
        self.race_sex.as_mut().map(|s| &mut s.item)
    }

    pub fn race_sex_open(&self) -> bool {
        self.race_sex.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// What the player did in character creation since the last take.
    pub fn take_race_sex_events(&mut self) -> Vec<RaceSexEvent> {
        self.race_sex()
            .map(RaceSexMenu::take_events)
            .unwrap_or_default()
    }

    /// The level-up menu, when it loaded.
    pub fn level_up(&mut self) -> Option<&mut LevelUpMenu> {
        self.level_up.as_mut().map(|s| &mut s.item)
    }

    /// Whether the level-up menu is up.
    pub fn level_up_open(&self) -> bool {
        self.level_up.as_ref().is_some_and(|s| s.item.is_open())
    }

    /// The attributes chosen in the level-up menu since the last take.
    pub fn take_level_up_choices(&mut self) -> Vec<LevelUpChoice> {
        self.level_up()
            .map(LevelUpMenu::take_choices)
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
        let assets = Arc::clone(&self.assets);
        let count = pages.set_text_with(text, note, &mut |path| assets.read(path));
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

    /// A mouse button pressed over the book: M1 and M2 turn its pages
    /// (the bar shows them). False when no book is open for it.
    pub fn book_click(&mut self, button: BookClick) -> bool {
        if !self.book_open() || self.message_open() {
            return false;
        }
        if let Some(b) = self.book.as_mut() {
            b.item.click(button);
        }
        true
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
            Ok(mut px) => {
                let page = pages.left_page() + offset;
                pages.draw_pictures(page, &mut px, PAGE_PIXELS);
                Some(px)
            }
            Err(e) => {
                eprintln!("ui: book page: {e}");
                None
            }
        }
    }

    /// The inventory, container, barter, magic or favourites menu, when it
    /// loaded.
    pub fn item_menu(&mut self, kind: ItemMenuKind) -> Option<&mut ItemMenu> {
        match kind {
            ItemMenuKind::Inventory => self.inventory.as_mut(),
            ItemMenuKind::Container => self.container.as_mut(),
            ItemMenuKind::Barter => self.barter.as_mut(),
            ItemMenuKind::Magic => self.magic.as_mut(),
            ItemMenuKind::Favorites => self.favorites.as_mut(),
        }
        .map(|s| &mut s.item)
    }

    fn item_slot(&self, kind: ItemMenuKind) -> Option<&Slot<ItemMenu>> {
        match kind {
            ItemMenuKind::Inventory => self.inventory.as_ref(),
            ItemMenuKind::Container => self.container.as_ref(),
            ItemMenuKind::Barter => self.barter.as_ref(),
            ItemMenuKind::Magic => self.magic.as_ref(),
            ItemMenuKind::Favorites => self.favorites.as_ref(),
        }
    }

    /// The item menu that is open, if any.
    pub fn open_item_menu(&self) -> Option<ItemMenuKind> {
        [
            &self.inventory,
            &self.container,
            &self.barter,
            &self.magic,
            &self.favorites,
        ]
        .into_iter()
        .flatten()
        .find(|s| s.item.is_open())
        .map(|s| s.item.kind())
    }

    /// The item whose model the open item menu wants shown
    /// ([`ItemMenu::model_item`]). None under the book menu, whose book
    /// would stand in it.
    pub fn item_model(&mut self) -> Option<u64> {
        if self.book_open() {
            return None;
        }
        let kind = self.open_item_menu()?;
        self.item_menu(kind)?.model_item()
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

    /// Whether an open menu stops the world: the one place that says which
    /// do. The set comes from public accounts of the game, menu by menu
    /// (docs/ui.md#pausing cites them): the item menus (the favourites menu
    /// is one here), the book, lockpicking, message box, tween, skills,
    /// level up, training, sleep and wait, and journal menus do; the dialogue and
    /// crafting menus do
    /// not. A menu added here is one more line.
    pub fn pauses_game(&self) -> bool {
        self.console_open() || self.pauses_game_under_console()
    }

    /// [`UiLayer::pauses_game`] with the console left out: what a command
    /// typed in it finds under way.
    pub fn pauses_game_under_console(&self) -> bool {
        self.message_open()
            || self.open_item_menu().is_some()
            || self.book_open()
            || self.lockpicking_open()
            || self.stats_open()
            || self.level_up_open()
            || self.race_sex_open()
            || self.training_open()
            || self.sleep_wait_open()
            || self.tween_open()
            || self.journal_open()
            || self.map_open()
    }

    /// Takes down the message box and those waiting (a save loads: they
    /// were the game's left behind).
    pub fn clear_messages(&mut self) {
        if let Some(m) = self.message_box() {
            m.clear();
        }
    }

    /// Whether the message box is up.
    pub fn message_open(&self) -> bool {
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

    /// Every loaded menu: its movie, where it came from and how its
    /// scripts fare.
    pub fn statuses(&self) -> Vec<MenuStatus> {
        fn status<T: Swap>(path: &'static str, s: &Option<Slot<T>>) -> Option<MenuStatus> {
            s.as_ref().map(|s| MenuStatus {
                path,
                origin: s.origin,
                peaks: s.item.menu().script_peaks(),
                stopped: s.item.menu().stopped(),
            })
        }
        [
            status(HUD, &self.hud),
            status(MESSAGE_BOX, &self.message),
            status(DIALOGUE, &self.dialogue),
            status(INVENTORY, &self.inventory),
            status(CONTAINER, &self.container),
            status(BARTER, &self.barter),
            status(MAGIC, &self.magic),
            status(FAVORITES, &self.favorites),
            status(LOCKPICKING, &self.lockpicking),
            status(CRAFTING, &self.crafting),
            status(BOOK_BAR, &self.book),
            status(STATS, &self.stats),
            status(LEVEL_UP, &self.level_up),
            status(TRAINING, &self.training),
            status(CONSOLE, &self.console),
            status(RACE_SEX, &self.race_sex),
            status(SLEEP_WAIT, &self.sleep_wait),
            status(TWEEN, &self.tween),
            status(JOURNAL, &self.journal),
            status(MAP, &self.map),
            status(MAIN_MENU, &self.main_menu),
            status(LOADING, &self.loading),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Whether a menu takes the keyboard and mouse from the game.
    pub fn wants_input(&self) -> bool {
        self.console_open() || self.wants_input_under_console()
    }

    /// [`UiLayer::wants_input`] with the console left out: what a command
    /// typed in it finds under way.
    pub fn wants_input_under_console(&self) -> bool {
        self.wants_input_over_tween() || self.tween_open()
    }

    /// Whether a menu other than the tween menu takes the input: the
    /// tween menu, which stands hidden while a menu it opened is up,
    /// shows again once this is false.
    pub fn wants_input_over_tween(&self) -> bool {
        self.message_open()
            || self.map_open()
            || self.dialogue_open()
            || self.open_item_menu().is_some()
            || self.lockpicking_open()
            || self.book_open()
            || self.crafting_open()
            || self.stats_open()
            || self.race_sex_open()
            || self.level_up_open()
            || self.training_open()
            || self.sleep_wait_open()
            || self.journal_open()
    }

    /// Whether [`UiLayer::render`] draws the HUD: not under a loading
    /// screen, nor while the lockpicking or the book menu stands for it.
    /// While crafting it is drawn in its crafting mode ([`Hud::mode`]) over
    /// the crafting menu, so what crafting tells the player shows.
    pub fn hud_drawn(&self) -> bool {
        self.hud.is_some()
            && !self.loading_open()
            && !self.lockpicking_open()
            && !self.book_open()
            && !self.stats_open()
            && !self.race_sex_open()
            && !self.level_up_open()
            && !self.training_open()
            && !self.sleep_wait_open()
            && !self.tween_open()
            && !self.journal_open()
            && !self.map_open()
    }

    /// A quest's news for the HUD ([`Hud::announce`]; logged without one).
    pub fn announce(&mut self, update: QuestUpdate) {
        match self.hud() {
            Some(h) => h.announce(update),
            None => eprintln!("quest update: {update:?}"),
        }
    }

    /// Drops the HUD's announcements and the sounds it asked for.
    pub fn clear_announcements(&mut self) {
        if let Some(h) = self.hud() {
            h.clear_announcements();
        }
        self.hud_sounds.clear();
    }

    /// The sounds the HUD's movie asked for ([`Hud::take_sounds`]).
    pub fn take_hud_sounds(&mut self) -> Vec<String> {
        std::mem::take(&mut self.hud_sounds)
    }

    /// `Debug.Notification` (logged without a HUD).
    pub fn notify(&mut self, text: &str) {
        match self.hud() {
            Some(h) => h.notify(text),
            None => eprintln!("notification: {text}"),
        }
    }

    /// The help message on the HUD ([`Hud::help`]).
    pub fn help(&mut self, text: Option<&str>) {
        if let Some(h) = self.hud() {
            h.help(text);
        }
    }

    /// The player's HUD settings ([`Hud::settings`]).
    pub fn hud_settings(&mut self, crosshair: bool, opacity: f32) {
        if let Some(h) = self.hud() {
            h.settings(crosshair, opacity);
        }
    }

    /// The subtitle of a line said in the world ([`Hud::subtitle`]; none
    /// without a HUD).
    pub fn subtitle(&mut self, text: Option<&str>) {
        if let Some(h) = self.hud() {
            h.subtitle(text);
        }
    }

    /// The "Skill increased" notification with the player's level meter
    /// going from `start` to `end` ([`Hud::skill_increased`]; logged
    /// without a HUD).
    pub fn skill_increased(&mut self, text: &str, level: u16, start: f32, end: f32) {
        match self.hud() {
            Some(h) => h.skill_increased(text, level, start, end),
            None => eprintln!("notification: {text}"),
        }
    }

    /// A map marker found ([`Hud::discovered`]).
    pub fn discovered(&mut self, line: &str) {
        match self.hud() {
            Some(h) => h.discovered(line),
            None => eprintln!("notification: {line}"),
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

    /// A yes or no question that Tab answers with no
    /// ([`MessageBox::confirm`]).
    pub fn confirm(&mut self, text: &str, yes: &str, no: &str) {
        match self.message_box() {
            Some(m) => m.confirm(text, yes, no),
            None => eprintln!("message box: {text}"),
        }
    }

    /// A script's message box ([`MessageBox::ask`]). False without a
    /// message box: nobody will answer it.
    pub fn ask(&mut self, ticket: u64, text: &str, buttons: &[&str]) -> bool {
        let shown = self.message_box().map(|m| m.ask(ticket, text, buttons));
        shown.is_some()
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
        // Over everything: a scripted run's menu keys are the console's too.
        if self.console_open() {
            if down && let Some(c) = self.console() {
                c.key(key);
            }
            self.check_overruns();
            return;
        }
        // The lock stops turning even with a box over it.
        if !down
            && self.message_open()
            && let Some(l) = self.lockpicking()
        {
            l.key(key, false);
        }
        if self.message_open() {
            if let Some(m) = self.message_box() {
                m.key(key, down);
            }
        } else if let Some(m) = self.main_menu() {
            m.key(key, down);
        } else if self.journal_open() {
            if let Some(j) = self.journal() {
                j.key(key, down);
            }
        } else if self.map_open() {
            if let Some(m) = self.map() {
                m.key(key, down);
            }
        } else if self.race_sex_open() {
            if let Some(m) = self.race_sex() {
                m.key(key, down);
            }
        } else if self.level_up_open() {
            if let Some(l) = self.level_up() {
                l.key(key, down);
            }
        } else if self.stats_open() {
            if let Some(m) = self.stats() {
                m.key(key, down);
            }
        } else if self.training_open() {
            if let Some(m) = self.training() {
                m.key(key, down);
            }
        } else if self.sleep_wait_open() {
            if let Some(m) = self.sleep_wait() {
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
        } else if self.tween_open() {
            if let Some(t) = self.tween() {
                t.key(key, down);
            }
        } else if let Some(d) = self.dialogue() {
            d.key(key, down);
        }
        self.check_overruns();
    }

    /// Whether typed characters go to a text field of the open menu (the
    /// name of an enchanted item): the keys' letters then come through
    /// [`UiLayer::text_input`], not [`UiLayer::key`].
    pub fn wants_text(&mut self) -> bool {
        self.console_open() || self.field_wants_text()
    }

    /// Whether a text field of a menu other than the console takes typed
    /// characters.
    pub fn field_wants_text(&mut self) -> bool {
        !self.message_open()
            && (self.race_sex().is_some_and(|r| r.wants_text())
                || self.crafting().is_some_and(|c| c.wants_text()))
    }

    /// A typed character for the text field of the open menu.
    pub fn text_input(&mut self, c: char) {
        if self.console_open() {
            if let Some(m) = self.console() {
                m.text_input(c);
            }
        } else if self.wants_text() {
            if self.race_sex_open() {
                if let Some(r) = self.race_sex() {
                    r.text_input(c);
                }
            } else if let Some(m) = self.crafting() {
                m.text_input(c);
            }
        }
        self.check_overruns();
    }

    /// The mouse, for the menu in front (none while a book is read).
    /// The release goes to the movie that took the press, also when that
    /// menu is hidden, closed or covered by then: a press opens and
    /// closes menus, and a movie that never gets the release holds the
    /// button down, so its next hover and click do nothing.
    pub fn mouse(&mut self, m: UiMouse) {
        let front = self.mouse_menu();
        match m {
            UiMouse::Down { .. } => {
                self.pressed = front;
                if let Some(to) = front {
                    self.send_mouse(to, m);
                }
            }
            UiMouse::Up { .. } => match self.pressed.take() {
                Some(to) => {
                    if front == Some(to) {
                        self.send_mouse(to, m);
                    }
                    // The menu did not pass it on: the movie gets it
                    // alone, and what it asks then is dropped.
                    if let Some(menu) = self.movie(to)
                        && menu.held()
                    {
                        menu.mouse(m);
                        menu.take_calls();
                    }
                }
                None => {
                    if let Some(to) = front {
                        self.send_mouse(to, m);
                    }
                }
            },
            UiMouse::Move { .. } | UiMouse::Wheel { .. } => {
                if let Some(to) = front {
                    self.send_mouse(to, m);
                }
            }
        }
        self.check_overruns();
    }

    /// The wheel turned by `notches` (positive away from the player), for
    /// the menu in front: its list under the pointer moves a row a notch.
    /// The map zooms by the turn itself; a book takes none.
    pub fn wheel(&mut self, notches: f32) {
        let front = self.wheel_menu();
        if front == Some(MouseMenu::Map) {
            if let Some(map) = self.map() {
                map.wheel(notches);
            }
        } else {
            let steps = self.wheel.turn(front, notches);
            for _ in 0..steps.unsigned_abs() {
                let lines = f64::from(steps.signum());
                // Looked up again: a row may have closed the menu.
                if self.wheel_menu() == front
                    && let Some(to) = front
                {
                    self.send_mouse(to, UiMouse::Wheel { lines });
                }
            }
        }
        self.check_overruns();
    }

    /// The menu in front, None while the game has the input. The main menu
    /// is in a layer of its own, which [`UiLayer::wants_input`] does not
    /// speak of.
    fn wheel_menu(&self) -> Option<MouseMenu> {
        self.mouse_menu()
            .filter(|&m| m == MouseMenu::Main || self.wants_input())
    }

    fn mouse_menu(&self) -> Option<MouseMenu> {
        // The console's clicks pick a reference; its movie takes none.
        if self.console_open() {
            return None;
        }
        Some(if self.message_open() {
            MouseMenu::Message
        } else if self.book_open() {
            return None;
        } else if self.main_menu.is_some() {
            MouseMenu::Main
        } else if self.journal_open() {
            MouseMenu::Journal
        } else if self.map_open() {
            MouseMenu::Map
        } else if self.race_sex_open() {
            MouseMenu::RaceSex
        } else if self.level_up_open() {
            MouseMenu::LevelUp
        } else if self.stats_open() {
            MouseMenu::Stats
        } else if self.training_open() {
            MouseMenu::Training
        } else if self.sleep_wait_open() {
            MouseMenu::SleepWait
        } else if self.crafting_open() {
            MouseMenu::Crafting
        } else if let Some(kind) = self.open_item_menu() {
            MouseMenu::Item(kind)
        } else if self.tween_open() {
            MouseMenu::Tween
        } else {
            MouseMenu::Dialogue
        })
    }

    fn send_mouse(&mut self, to: MouseMenu, m: UiMouse) {
        match to {
            MouseMenu::Message => {
                if let Some(b) = self.message_box() {
                    b.mouse(m);
                }
            }
            MouseMenu::RaceSex => {
                if let Some(r) = self.race_sex() {
                    r.mouse(m);
                }
            }
            MouseMenu::LevelUp => {
                if let Some(l) = self.level_up() {
                    l.mouse(m);
                }
            }
            MouseMenu::Stats => {
                if let Some(s) = self.stats() {
                    s.mouse(m);
                }
            }
            MouseMenu::Training => {
                if let Some(t) = self.training() {
                    t.mouse(m);
                }
            }
            MouseMenu::SleepWait => {
                if let Some(s) = self.sleep_wait() {
                    s.mouse(m);
                }
            }
            MouseMenu::Crafting => {
                if let Some(c) = self.crafting() {
                    c.mouse(m);
                }
            }
            MouseMenu::Item(kind) => {
                if let Some(i) = self.item_menu(kind) {
                    i.mouse(m);
                }
            }
            MouseMenu::Tween => {
                if let Some(t) = self.tween() {
                    t.mouse(m);
                }
            }
            MouseMenu::Dialogue => {
                if let Some(d) = self.dialogue() {
                    d.mouse(m);
                }
            }
            MouseMenu::Journal => {
                if let Some(j) = self.journal() {
                    j.mouse(m);
                }
            }
            MouseMenu::Map => {
                if let Some(map) = self.map() {
                    map.mouse(m);
                }
            }
            MouseMenu::Main => {
                if let Some(main) = self.main_menu() {
                    main.mouse(m);
                }
            }
        }
    }

    fn movie(&mut self, of: MouseMenu) -> Option<&mut Menu> {
        match of {
            MouseMenu::Message => self.message_box().map(MessageBox::menu_mut),
            MouseMenu::RaceSex => self.race_sex().map(RaceSexMenu::menu_mut),
            MouseMenu::LevelUp => self.level_up().map(LevelUpMenu::menu_mut),
            MouseMenu::Stats => self.stats().map(StatsMenu::menu_mut),
            MouseMenu::Training => self.training().map(TrainingMenu::menu_mut),
            MouseMenu::SleepWait => self.sleep_wait().map(SleepWaitMenu::menu_mut),
            MouseMenu::Crafting => self.crafting().map(CraftingMenu::menu_mut),
            MouseMenu::Item(kind) => self.item_menu(kind).map(ItemMenu::menu_mut),
            MouseMenu::Tween => self.tween().map(TweenMenu::menu_mut),
            MouseMenu::Dialogue => self.dialogue().map(DialogueMenu::menu_mut),
            MouseMenu::Journal => self.journal().map(JournalMenu::menu_mut),
            MouseMenu::Map => self.map().map(MapMenu::menu_mut),
            MouseMenu::Main => self.main_menu().map(MainMenu::menu_mut),
        }
    }

    /// The window's size in pixels, as last told.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
        if let Some(h) = self.hud() {
            h.menu_mut().resize(width, height);
        }
        if let Some(m) = self.message_box() {
            m.menu_mut().resize(width, height);
        }
        if let Some(c) = self.console() {
            c.menu_mut().resize(width, height);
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
        if let Some(s) = self.stats() {
            s.menu_mut().resize(width, height);
        }
        if let Some(l) = self.level_up() {
            l.menu_mut().resize(width, height);
        }
        if let Some(r) = self.race_sex() {
            r.menu_mut().resize(width, height);
        }
        if let Some(t) = self.training() {
            t.menu_mut().resize(width, height);
        }
        if let Some(m) = self.sleep_wait() {
            m.menu_mut().resize(width, height);
        }
        if let Some(t) = self.tween() {
            t.menu_mut().resize(width, height);
        }
        if let Some(j) = self.journal() {
            j.menu_mut().resize(width, height);
        }
        if let Some(m) = self.map() {
            m.menu_mut().resize(width, height);
        }
        if let Some(m) = self.main_menu() {
            m.menu_mut().resize(width, height);
        }
        if let Some(l) = self.loading() {
            l.menu_mut().resize(width, height);
        }
    }

    /// The HUD's mode under the menu that is up, if it has one.
    fn menu_hud_mode(&self) -> Option<&'static str> {
        // Under the crafting menu the HUD shows only its notifications
        // (what crafting tells the player, the skill increases); the
        // movie has no crafting mode, and its inventory mode is the one
        // that keeps just those.
        if self.crafting_open() {
            return Some(HUD_CRAFTING_MODE);
        }
        // Ahead of the dialogue's: bartering comes out of a conversation.
        match self.open_item_menu() {
            Some(ItemMenuKind::Barter) => return Some(HUD_BARTER_MODE),
            Some(ItemMenuKind::Favorites) | None => {}
            Some(_) => return Some(HUD_INVENTORY_MODE),
        }
        if self.book_open() {
            Some(HUD_BOOK_MODE)
        } else if self.tween_open() {
            Some(HUD_TWEEN_MODE)
        } else if self.map_open() {
            Some(HUD_MAP_MODE)
        } else if self.dialogue_open() {
            Some(HUD_DIALOGUE_MODE)
        } else {
            None
        }
    }

    /// Advances the menus by `dt` with the game's `state`.
    pub fn update(&mut self, dt: Duration, state: &HudState) {
        let t = Instant::now();
        let front = self.wheel_menu();
        self.wheel.frame(front);
        let mode = self.menu_hud_mode().or(state.mode);
        let drawn = self.hud_drawn();
        let mut sounds = Vec::new();
        if let Some(h) = self.hud() {
            h.set_mode(mode);
            h.update(state);
            if drawn {
                h.pump();
            }
            h.menu_mut().advance(dt);
            sounds = h.take_sounds();
        }
        self.hud_sounds.append(&mut sounds);
        // Nobody has to take them.
        let over = self.hud_sounds.len().saturating_sub(MAX_HUD_SOUNDS);
        self.hud_sounds.drain(..over);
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
        if let Some(s) = self.stats() {
            s.update(dt);
        }
        if let Some(l) = self.level_up() {
            l.update(dt);
        }
        if let Some(r) = self.race_sex() {
            r.update(dt);
        }
        if let Some(t) = self.training() {
            t.update(dt);
        }
        if let Some(m) = self.sleep_wait() {
            m.update(dt);
        }
        if let Some(t) = self.tween() {
            t.update(dt);
        }
        if let Some(j) = self.journal() {
            j.update(dt);
        }
        if let Some(m) = self.map() {
            m.update(dt);
        }
        if let Some(m) = self.main_menu() {
            m.update(dt);
        }
        if let Some(l) = self.loading() {
            l.update(dt);
        }
        if let Some(c) = self.console() {
            c.update(dt);
        }
        self.check_overruns();
        self.record(t.elapsed());
    }

    /// Draws the menus over `view` (the frame the game just drew).
    pub fn render(&mut self, view: &wgpu::TextureView) {
        let t = Instant::now();
        let console = self.console.as_mut().is_some_and(|s| s.item.is_up());
        if let Some(c) = self.console() {
            c.render();
        }
        // The loading screen is drawn alone, but for the console.
        if self.loading_open() {
            if let Some(l) = self.loading.as_mut() {
                l.item.menu_mut().render();
            }
            let over = self.console.as_ref().filter(|_| console);
            self.composite(
                view,
                &[
                    self.loading.as_ref().and_then(|s| s.texture.as_ref()),
                    over.and_then(|s| s.texture.as_ref()),
                ],
            );
            return;
        }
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
        let skills = self.stats_open();
        let leveling = self.level_up_open();
        let training = self.training_open();
        let sleep_wait = self.sleep_wait_open();
        let tween = self.tween_open();
        if let Some(t) = self.tween() {
            t.render();
        }
        if let Some(s) = self.stats() {
            s.render();
        }
        if let Some(t) = self.training() {
            t.render();
        }
        if let Some(m) = self.sleep_wait() {
            m.render();
        }
        if let Some(l) = self.level_up() {
            l.render();
        }
        let creating = self.race_sex_open();
        if let Some(r) = self.race_sex() {
            r.render();
        }
        let journal = self.journal_open();
        if let Some(j) = self.journal() {
            j.render();
        }
        let map = self.map_open();
        if let Some(m) = self.map() {
            m.render();
        }
        if let Some(m) = self.main_menu() {
            m.render();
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
                skills,
                leveling,
                creating,
                training,
                sleep_wait,
                tween,
                journal,
                map,
                main_menu: self.main_menu.is_some(),
                message: open,
                console,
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
                    Drawn::Stats => self.stats.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::RaceSex => self.race_sex.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::LevelUp => self.level_up.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Training => self.training.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::SleepWait => self.sleep_wait.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Tween => self.tween.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Journal => self.journal.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Map => self.map.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Main => self.main_menu.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Message => self.message.as_ref().and_then(|s| s.texture.as_ref()),
                    Drawn::Console => self.console.as_ref().and_then(|s| s.texture.as_ref()),
                })
                .collect();
            Self::submit(g, c, view, &menus);
        }
        // Rendering is part of the same frame's UI time.
        if let Some(last) = self.times.back_mut() {
            *last += t.elapsed();
        }
    }

    fn composite(&self, view: &wgpu::TextureView, menus: &[Option<&UiTexture>]) {
        if let Some((g, c)) = &self.gpu {
            let menus: Vec<&UiTexture> = menus.iter().flatten().copied().collect();
            Self::submit(g, c, view, &menus);
        }
    }

    fn submit(g: &UiGpu, c: &UiCompositor, view: &wgpu::TextureView, menus: &[&UiTexture]) {
        let mut enc = g
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ui") });
        c.draw(g.device(), &mut enc, view, menus);
        g.queue().submit([enc.finish()]);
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
        let (mut renderer, texture) = self.renderer(size)?;
        // The HUD is up all the time and seldom changes.
        if path == HUD {
            renderer = crate::skipping_unchanged(renderer);
        }
        let budget = match origin {
            MenuOrigin::Mod => self.options.mod_budget,
            MenuOrigin::Base => ScriptBudget::GAME,
        };
        let mut menu = Menu::with_budget(
            Arc::clone(&self.assets),
            path,
            &bytes,
            renderer,
            size,
            budget,
        )?;
        if path == HUD {
            menu.mouse_leaves();
        }
        Ok((menu, texture))
    }

    /// Loads `path`, from a mod when it replaces it and the options allow
    /// it, else (or when the mod's fails to load, or its scripts ran past
    /// the budget while loading) the base game's.
    fn open(&self, path: &str) -> Option<(Menu, Option<UiTexture>, MenuOrigin)> {
        if self.assets.is_modded(path) {
            if self.options.modded_menus {
                match self.load(path, MenuOrigin::Mod) {
                    Ok((m, _)) if m.overran() => {
                        let why = m.stopped().map(|s| s.to_string()).unwrap_or_default();
                        eprintln!(
                            "ui: the mod's {path} {why} while loading; using the base game's"
                        );
                    }
                    Ok((m, t)) => {
                        eprintln!("ui: {path} is a mod's; running it under its script budget");
                        return Some((m, t, MenuOrigin::Mod));
                    }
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

    /// A menu whose script was stopped (it ran past its budget) runs no
    /// more of its movie's scripts: a mod's is swapped for the base game's,
    /// which shows what it showed, and the base game's is left
    /// ([`UiLayer::swap_if_stopped`]).
    fn check_overruns(&mut self) {
        // The pages are a movie per book: a stopped one is not reloaded,
        // the book is left.
        if let Some((pages, _)) = &self.pages
            && let Some(why) = pages.menu().stopped()
        {
            eprintln!("ui: a script in {BOOK_PAGES} {why}; stopped, leaving the book");
            self.pages = None;
            if let Some(b) = self.book.as_mut() {
                b.item.abandon();
            }
        }
        let mut hud = self.hud.take();
        self.swap_if_stopped(&mut hud, HUD);
        self.hud = hud;
        let mut message = self.message.take();
        self.swap_if_stopped(&mut message, MESSAGE_BOX);
        self.message = message;
        let mut dialogue = self.dialogue.take();
        self.swap_if_stopped(&mut dialogue, DIALOGUE);
        self.dialogue = dialogue;
        for (path, kind) in [
            (INVENTORY, ItemMenuKind::Inventory),
            (CONTAINER, ItemMenuKind::Container),
            (BARTER, ItemMenuKind::Barter),
            (MAGIC, ItemMenuKind::Magic),
            (FAVORITES, ItemMenuKind::Favorites),
        ] {
            let field = match kind {
                ItemMenuKind::Inventory => &mut self.inventory,
                ItemMenuKind::Container => &mut self.container,
                ItemMenuKind::Barter => &mut self.barter,
                ItemMenuKind::Magic => &mut self.magic,
                ItemMenuKind::Favorites => &mut self.favorites,
            };
            let mut slot = field.take();
            self.swap_if_stopped(&mut slot, path);
            match kind {
                ItemMenuKind::Inventory => self.inventory = slot,
                ItemMenuKind::Container => self.container = slot,
                ItemMenuKind::Barter => self.barter = slot,
                ItemMenuKind::Magic => self.magic = slot,
                ItemMenuKind::Favorites => self.favorites = slot,
            }
        }
        let mut lockpicking = self.lockpicking.take();
        self.swap_if_stopped(&mut lockpicking, LOCKPICKING);
        self.lockpicking = lockpicking;
        let mut crafting = self.crafting.take();
        self.swap_if_stopped(&mut crafting, CRAFTING);
        self.crafting = crafting;
        let mut book = self.book.take();
        self.swap_if_stopped(&mut book, BOOK_BAR);
        self.book = book;
        let mut stats = self.stats.take();
        self.swap_if_stopped(&mut stats, STATS);
        self.stats = stats;
        let mut race_sex = self.race_sex.take();
        self.swap_if_stopped(&mut race_sex, RACE_SEX);
        self.race_sex = race_sex;
        let mut level_up = self.level_up.take();
        self.swap_if_stopped(&mut level_up, LEVEL_UP);
        self.level_up = level_up;
        let mut training = self.training.take();
        self.swap_if_stopped(&mut training, TRAINING);
        self.training = training;
        let mut sleep_wait = self.sleep_wait.take();
        self.swap_if_stopped(&mut sleep_wait, SLEEP_WAIT);
        self.sleep_wait = sleep_wait;
        let mut tween = self.tween.take();
        self.swap_if_stopped(&mut tween, TWEEN);
        self.tween = tween;
        let mut console = self.console.take();
        self.swap_if_stopped(&mut console, CONSOLE);
        self.console = console;
        let mut loading = self.loading.take();
        self.swap_if_stopped(&mut loading, LOADING);
        self.loading = loading;
        let mut main_menu = self.main_menu.take();
        self.swap_if_stopped(&mut main_menu, MAIN_MENU);
        self.main_menu = main_menu;
        let mut map = self.map.take();
        self.swap_if_stopped(&mut map, MAP);
        self.map = map;
        let mut journal = self.journal.take();
        self.swap_if_stopped(&mut journal, JOURNAL);
        self.journal = journal;
    }

    /// [`UiLayer::check_overruns`] for one slot (taken out of the layer):
    /// a mod's movie whose script was stopped is swapped for the base
    /// game's. When the base game's own is stopped (or there is nothing to
    /// swap to), its menu is left, so that it does not hold the input or
    /// the world, and the base game's movie is loaded afresh: once while
    /// it is not up (the HUD, a movie stopped as it loaded), and each time
    /// it is up, which only the player or a script brings about. Something
    /// waiting to be shown gets one more load; when that movie is stopped
    /// too, or there is none, it is answered unseen, so that nothing waits
    /// for good and no movie is loaded every frame.
    fn swap_if_stopped<T: Swap>(&self, slot: &mut Option<Slot<T>>, path: &str) {
        let Some(s) = slot.as_mut() else {
            return;
        };
        let Some(why) = s.item.menu().stopped() else {
            return;
        };
        let up = s.item.is_up();
        if s.warned && !up && !s.item.waiting() {
            return;
        }
        if s.origin == MenuOrigin::Mod
            && let Some((menu, texture, origin)) = self.open_base(path)
        {
            eprintln!("ui: a script in the mod's {path} {why}; stopped, using the base game's");
            s.item.swap(menu);
            s.texture = texture;
            s.origin = origin;
            s.warned = false;
            return;
        }
        s.warned = true;
        eprintln!(
            "ui: a script in {path} {why}; stopped{}",
            if up { ", leaving the menu" } else { "" }
        );
        s.item.give_up();
        if s.origin == MenuOrigin::Base
            && (up || !s.reloaded || s.item.waiting())
            && let Some((menu, texture, _)) = self.open_base(path)
        {
            s.item.swap(menu);
            s.texture = texture;
            s.reloaded = true;
            s.warned = false;
        }
        // Still stopped, with nothing opened on it: no movie will show
        // what waits.
        if s.item.menu().stopped().is_some() && !s.item.is_up() {
            s.item.refuse_waiting();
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
    Stats,
    RaceSex,
    LevelUp,
    Training,
    SleepWait,
    Tween,
    Journal,
    Map,
    Main,
    Message,
    Console,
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
    /// The skills menu.
    skills: bool,
    /// The level-up menu.
    leveling: bool,
    /// Character creation.
    creating: bool,
    /// The training menu.
    training: bool,
    /// The sleep and wait menu.
    sleep_wait: bool,
    /// The tween menu.
    tween: bool,
    /// The world map.
    map: bool,
    journal: bool,
    main_menu: bool,
    message: bool,
    console: bool,
}

/// The textures [`UiLayer::render`] composites, bottom first. The
/// lockpicking, crafting and book menus take the place of one another
/// (in that priority) over the HUD, except that under the crafting menu
/// the HUD, in its inventory mode, shows only the notifications and quest
/// updates and goes over the menu, so what crafting tells the player is
/// not hidden by it. An item menu hides the dialogue menu; the tween menu
/// comes next, then the skills menu and the training menu (the tween menu
/// hides while the one it opened is up) and the level-up menu over them;
/// the journal and the message box are on top, in that order, and the
/// console over them.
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
    if s.tween {
        order.push(Drawn::Tween);
    }
    if s.skills {
        order.push(Drawn::Stats);
    }
    if s.training {
        order.push(Drawn::Training);
    }
    if s.sleep_wait {
        order.push(Drawn::SleepWait);
    }
    if s.leveling {
        order.push(Drawn::LevelUp);
    }
    if s.creating {
        order.push(Drawn::RaceSex);
    }
    if s.main_menu {
        order.push(Drawn::Main);
    }
    if s.map {
        order.push(Drawn::Map);
    }
    if s.journal {
        order.push(Drawn::Journal);
    }
    if s.message {
        order.push(Drawn::Message);
    }
    if s.console {
        order.push(Drawn::Console);
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{Asm, SET_MEMBER};

    use crate::runaway::{INIT_OBJECT, JUMP, POP, movie};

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
            [HUD, MESSAGE_BOX, DIALOGUE, INVENTORY, CONTAINER, CRAFTING]
                .contains(&p)
                .then(empty_movie)
        };
        UiAssets::with_vanilla(move |p| mods(p).or_else(|| base(p)), base)
    }

    /// A budget small enough for debug builds to run into quickly, and
    /// far above what the test movies' honest scripts take.
    const TEST_BUDGET: ScriptBudget = ScriptBudget {
        actions: 200_000,
        heap: 32 << 20,
        time: crate::menu::SCRIPT_TIME,
    };

    fn layer(assets: Arc<UiAssets>, modded_menus: bool) -> UiLayer {
        layer_with(assets, modded_menus, TEST_BUDGET)
    }

    fn layer_with(assets: Arc<UiAssets>, modded_menus: bool, budget: ScriptBudget) -> UiLayer {
        UiLayer::new(
            assets,
            None,
            (640, 480),
            UiOptions {
                modded_menus,
                mod_budget: budget,
            },
        )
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
        let leveling = Shown {
            hud: false,
            skills: true,
            leveling: true,
            message: true,
            ..Shown::default()
        };
        assert_eq!(
            composite_order(leveling),
            [Drawn::Stats, Drawn::LevelUp, Drawn::Message]
        );
        let reading = Shown {
            reading: true,
            talking: true,
            ..Shown::default()
        };
        assert_eq!(composite_order(reading), [Drawn::Book]);
        // The tween menu is under what it opens, and the HUD under both.
        let tweening = Shown {
            hud: true,
            tween: true,
            skills: true,
            ..Shown::default()
        };
        assert_eq!(
            composite_order(tweening),
            [Drawn::Hud, Drawn::Tween, Drawn::Stats]
        );
        let training = Shown {
            training: true,
            message: true,
            ..Shown::default()
        };
        assert_eq!(composite_order(training), [Drawn::Training, Drawn::Message]);
        // The journal hides the HUD; a message box is asked over it.
        let paused = Shown {
            journal: true,
            message: true,
            ..Shown::default()
        };
        assert_eq!(composite_order(paused), [Drawn::Journal, Drawn::Message]);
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
    fn a_mods_menu_whose_script_runs_past_its_action_budget_is_swapped_for_the_base_games() {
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
        // Which runs as the base game's, its scripts running.
        assert!(m.menu().stopped().is_none());
    }

    /// Better MessageBox Controls' failure, rebuilt: the mod's box opens,
    /// then an interval it set up allocates without end. The box is
    /// swapped for the base game's within the heap cap, and quickly.
    #[test]
    fn a_mods_message_box_that_allocates_without_end_is_contained_and_swapped() {
        let hoard = crate::runaway::message_box_with_interval(&crate::runaway::hoard());
        let a = assets(move |p| (p == MESSAGE_BOX).then(|| hoard.clone()));
        let mut l = layer(a, true);
        assert_eq!(l.origins().1, Some(MenuOrigin::Mod));
        let t = cpu_time::ThreadTime::now();
        l.message("The forge is lit.", &["Yes", "No"]);
        crate::heap::reset_peak();
        let base = crate::heap::thread_net().expect("CountingAlloc in tests");
        for _ in 0..10 {
            l.update(Duration::from_millis(16), &HudState::default());
        }
        let peak = crate::heap::thread_peak().unwrap() - base;
        assert_eq!(l.origins().1, Some(MenuOrigin::Base));
        assert_eq!(
            l.message_box().unwrap().current().unwrap().text,
            "The forge is lit."
        );
        // The cap, then loading the base game's movie in its place
        // (about 15 MiB in a debug build). Unbounded, this ran into
        // gigabytes.
        let cap = TEST_BUDGET.heap as i64;
        assert!(peak < cap + (24 << 20), "peak {} MiB", peak >> 20);
        assert!(t.elapsed() < Duration::from_secs(30), "{:?}", t.elapsed());
    }

    /// A call under 1024 actions never reads the clock while it runs.
    #[test]
    fn a_mods_message_box_of_few_slow_actions_is_swapped() {
        let mut init = Asm::default();
        init.0.extend(crate::runaway::long_string().0);
        crate::runaway::set_interval(&mut init, "slow", 1);
        let mut code = Asm::default();
        crate::runaway::define(&mut code, "slow", &crate::runaway::scan(30));
        code.var("_root")
            .push_str("MessageMenu")
            .push_str("InitExtensions")
            .function(&[], &init.0)
            .push_int(1)
            .op(INIT_OBJECT)
            .op(SET_MEMBER);
        let slow = movie(&code);
        let a = assets(move |p| (p == MESSAGE_BOX).then(|| slow.clone()));
        let budget = ScriptBudget {
            time: Duration::from_millis(100),
            ..TEST_BUDGET
        };
        let mut l = layer_with(a, true, budget);
        assert_eq!(l.origins().1, Some(MenuOrigin::Mod));
        l.message("First", &["Yes", "No"]);
        l.update(Duration::from_millis(16), &HudState::default());
        assert_eq!(l.origins().1, Some(MenuOrigin::Base));
        assert_eq!(l.message_box().unwrap().current().unwrap().text, "First");
        assert!(l.take_answers().is_empty());
    }

    #[test]
    fn a_message_behind_one_answered_by_a_stopped_movie_is_still_shown() {
        let mut script = crate::runaway::press_button();
        script.0.extend(crate::runaway::spin().0);
        let box_ = crate::runaway::message_box_with_interval(&script);
        let base = move |p: &str| (p == MESSAGE_BOX).then(|| box_.clone());
        let a = UiAssets::with_vanilla(base.clone(), base);
        let mut l = layer(a, true);
        l.message("First", &["Yes", "No"]);
        l.message("Second", &["Yes", "No"]);
        l.message("Third", &["Yes", "No"]);
        // Twice over: the second stop finds the box already reloaded once.
        for (answered, shown) in [("First", "Second"), ("Second", "Third")] {
            l.update(Duration::from_millis(16), &HudState::default());
            let answers = l.take_answers();
            assert_eq!(answers.len(), 1, "{answers:?}");
            assert_eq!(answers[0].request.text, answered);
            assert_eq!(answers[0].button, 0);
            assert_eq!(l.message_box().unwrap().current().unwrap().text, shown);
        }
    }

    #[test]
    fn a_book_whose_page_movie_is_stopped_is_left() {
        // The page movie loads, then spins a second later.
        let mut code = Asm::default();
        crate::runaway::define(&mut code, "runaway", &crate::runaway::spin());
        crate::runaway::set_interval(&mut code, "runaway", 1000);
        let spin = movie(&code);
        let base = move |p: &str| match p {
            BOOK_PAGES => Some(spin.clone()),
            BOOK_BAR => Some(empty_movie()),
            _ => None,
        };
        let a = UiAssets::with_vanilla(base.clone(), base);
        let mut l = layer(a, true);
        l.open_book("Text", false, None);
        assert!(l.book_open() && l.book_pages().is_some());
        l.update(Duration::from_millis(1100), &HudState::default());
        assert!(!l.book_open() && l.book_pages().is_none());
        assert_eq!(l.take_book_events(), [crate::BookEvent::Close]);
    }

    #[test]
    fn a_sleep_menu_whose_movie_is_stopped_is_cancelled() {
        // The movie loads, then spins a second later.
        let mut code = Asm::default();
        crate::runaway::define(&mut code, "runaway", &crate::runaway::spin());
        crate::runaway::set_interval(&mut code, "runaway", 1000);
        let spin = movie(&code);
        let base = move |p: &str| (p == SLEEP_WAIT).then(|| spin.clone());
        let a = UiAssets::with_vanilla(base.clone(), base);
        let mut l = layer(a, true);
        l.sleep_wait().unwrap().open(false, "");
        assert!(l.pauses_game());
        l.update(Duration::from_millis(1100), &HudState::default());
        assert!(!l.sleep_wait_open() && !l.pauses_game());
        assert_eq!(l.take_sleep_wait_events(), [SleepWaitEvent::Cancel]);
    }

    #[test]
    fn a_mods_menu_that_runs_away_while_loading_is_not_used() {
        let hud = crate::runaway::interval_movie(&crate::runaway::double());
        let a = assets(move |p| (p == HUD).then(|| hud.clone()));
        let l = layer(a, true);
        assert_eq!(l.origins().0, Some(MenuOrigin::Base));
    }

    #[test]
    fn a_mods_menu_doing_honest_work_every_frame_keeps_running() {
        let hud = crate::runaway::interval_movie(&crate::runaway::honest(2_000));
        let a = assets(move |p| (p == HUD).then(|| hud.clone()));
        // The real budget: what the game runs with.
        let mut l = layer_with(a, true, ScriptBudget::MOD);
        for _ in 0..300 {
            l.update(Duration::from_millis(16), &HudState::default());
        }
        assert_eq!(l.origins().0, Some(MenuOrigin::Mod));
        let peaks = l.hud().unwrap().menu().script_peaks();
        assert!(peaks.actions > 10_000, "{peaks:?}");
    }

    #[test]
    fn a_stopped_base_game_message_box_is_left_and_does_not_hold_the_world() {
        // Without a mod there is nothing to fall back to.
        let spin = spinning_message_box();
        let base = move |p: &str| (p == MESSAGE_BOX).then(|| spin.clone());
        let a = UiAssets::with_vanilla(base.clone(), base);
        let mut l = layer(a, true);
        l.message("First", &["Yes", "No"]);
        l.update(Duration::from_millis(16), &HudState::default());
        assert!(!l.message_open() && !l.pauses_game() && !l.wants_input());
        // Answered as declined, for whoever asked.
        let answers = l.take_answers();
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].button, 1);
        // On a fresh movie, so the next message is dealt with anew.
        assert!(!l.message_box().unwrap().menu().overran());
        l.message("Second", &[]);
        assert!(l.message_open());
        l.update(Duration::from_millis(16), &HudState::default());
        assert!(!l.message_open());
        assert_eq!(l.take_answers().len(), 1);
        assert_eq!(l.origins().1, Some(MenuOrigin::Base));
    }

    #[test]
    fn queued_messages_are_not_lost_with_the_one_whose_script_was_stopped() {
        let spin = spinning_message_box();
        let base = move |p: &str| (p == MESSAGE_BOX).then(|| spin.clone());
        let a = UiAssets::with_vanilla(base.clone(), base);
        let mut l = layer(a, true);
        l.message("First", &[]);
        l.message("Second", &[]);
        for _ in 0..3 {
            l.update(Duration::from_millis(16), &HudState::default());
        }
        let answers = l.take_answers();
        let texts: Vec<&str> = answers.iter().map(|a| a.request.text.as_str()).collect();
        assert_eq!(texts, ["First", "Second"]);
        assert!(!l.pauses_game());
    }

    #[test]
    fn messages_sent_after_earlier_stops_are_still_shown() {
        // The box answers, then runs away.
        let mut script = crate::runaway::press_button();
        script.0.extend(crate::runaway::spin().0);
        let box_ = crate::runaway::message_box_with_interval(&script);
        let base = move |p: &str| (p == MESSAGE_BOX).then(|| box_.clone());
        let a = UiAssets::with_vanilla(base.clone(), base);
        let mut l = layer(a, true);
        for text in ["One", "Two", "Three", "Four", "Five"] {
            l.message(text, &["Yes", "No"]);
            for _ in 0..3 {
                l.update(Duration::from_millis(16), &HudState::default());
            }
            let answers = l.take_answers();
            assert_eq!(answers.len(), 1, "{text}: {answers:?}");
            assert_eq!(answers[0].request.text, text);
            // The movie's own answer: it was shown.
            assert_eq!(answers[0].button, 0);
        }
    }

    /// A box stopped as it loads (and, with `then_gone`, one that then
    /// fails to load): messages are declined and no movie is loaded every frame.
    #[test]
    fn a_message_box_with_no_working_movie_declines_and_is_not_reloaded_every_frame() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        for then_gone in [false, true] {
            // Runs away after the bridge starts, before the load ends.
            let mut code = Asm::default();
            crate::runaway::define(&mut code, "runaway", &crate::runaway::spin());
            crate::runaway::set_interval(&mut code, "runaway", 80);
            let spin = movie(&code);
            let loads = Arc::new(AtomicUsize::new(0));
            let gone = Arc::new(AtomicBool::new(false));
            let (count, missing) = (Arc::clone(&loads), Arc::clone(&gone));
            let base = move |p: &str| {
                if p != MESSAGE_BOX {
                    return None;
                }
                count.fetch_add(1, Ordering::SeqCst);
                (!missing.load(Ordering::SeqCst)).then(|| spin.clone())
            };
            let a = UiAssets::with_vanilla(|_| None, base);
            let mut l = layer(a, false);
            assert!(l.message_box().unwrap().menu().overran());
            gone.store(then_gone, Ordering::SeqCst);
            // Sent before the first update, then after some of them.
            for texts in [["First", "Second"], ["Third", "Fourth"]] {
                for text in texts {
                    l.message(text, &["Yes", "No"]);
                }
                let before = loads.load(Ordering::SeqCst);
                l.update(Duration::from_millis(16), &HudState::default());
                let answers = l.take_answers();
                let got: Vec<&str> = answers.iter().map(|a| a.request.text.as_str()).collect();
                assert_eq!(got, texts);
                assert!(answers.iter().all(|a| a.button == 1));
                assert!(!l.pauses_game());
                let after = loads.load(Ordering::SeqCst);
                assert!(after <= before + 1, "{before} {after}");
                for _ in 0..3 {
                    l.update(Duration::from_millis(16), &HudState::default());
                }
                assert_eq!(loads.load(Ordering::SeqCst), after);
            }
        }
    }

    /// `_root.Menu_mc.InitExtensions = function () { for (;;) {} }`.
    fn spinning_item_movie() -> Vec<u8> {
        let mut code = Asm::default();
        code.var("_root")
            .push_str("Menu_mc")
            .push_str("InitExtensions")
            .function(&[], &crate::runaway::spin().0)
            .push_int(1)
            .op(INIT_OBJECT)
            .op(SET_MEMBER);
        movie(&code)
    }

    #[test]
    fn a_stopped_journal_is_closed_and_does_not_hold_the_world() {
        // `_root.InitExtensions = function () { for (;;) {} }`.
        let mut code = Asm::default();
        code.var("_root")
            .push_str("InitExtensions")
            .function(&[], &crate::runaway::spin().0)
            .op(SET_MEMBER);
        let spin = movie(&code);
        let base = move |p: &str| (p == JOURNAL).then(|| spin.clone());
        let a = UiAssets::with_vanilla(base.clone(), base);
        let mut l = layer(a, true);
        for _ in 0..2 {
            assert!(l.open_journal(JournalPage::System, JournalData::default()));
            assert!(!l.pauses_game() && !l.wants_input());
            assert_eq!(l.take_journal_events(), [JournalEvent::Closed(None)]);
        }
    }

    #[test]
    fn a_stopped_base_game_item_menu_is_closed_and_the_game_told() {
        use crate::item_menu::{ItemMenuEvent, PlayerInfo};
        let spin = spinning_item_movie();
        let base = move |p: &str| (p == CONTAINER).then(|| spin.clone());
        let a = UiAssets::with_vanilla(base.clone(), base);
        let mut l = layer(a, true);
        for _ in 0..2 {
            let menu = l.item_menu(ItemMenuKind::Container).unwrap();
            menu.open("Chest", &[], &PlayerInfo::default());
            l.update(Duration::from_millis(16), &HudState::default());
            assert!(!l.pauses_game() && !l.wants_input());
            assert_eq!(
                l.take_item_events(),
                [(ItemMenuKind::Container, ItemMenuEvent::Closed)]
            );
        }
    }

    #[test]
    fn an_open_item_menu_opens_again_on_the_base_games_movie() {
        use crate::item_menu::{ItemKind, MenuItem, PlayerInfo};
        // The mod's container menu spins once opened.
        let mut code = Asm::default();
        code.var("_root")
            .push_str("Menu_mc")
            .push_str("InitExtensions")
            .function(&[], &crate::runaway::spin().0)
            .push_int(1)
            .op(INIT_OBJECT)
            .op(SET_MEMBER);
        let spin = movie(&code);
        let a = assets(move |p| (p == CONTAINER).then(|| spin.clone()));
        let mut l = layer(a, true);
        let items = vec![MenuItem {
            id: 1,
            name: "Iron Sword".into(),
            count: 1,
            kind: ItemKind::Weapon,
            equipped: Default::default(),
            favorite: false,
            stealing: false,
            in_container: true,
            card: Default::default(),
        }];
        let menu = l.item_menu(ItemMenuKind::Container).unwrap();
        menu.open("Chest", &items, &PlayerInfo::default());
        l.update(Duration::from_millis(16), &HudState::default());
        let slot = l.item_slot(ItemMenuKind::Container).unwrap();
        assert_eq!(slot.origin, MenuOrigin::Base);
        let menu = l.item_menu(ItemMenuKind::Container).unwrap();
        assert!(menu.is_open());
        assert_eq!(menu.items(), &items[..]);
    }

    /// `<object> = {<method>: function () { for (;;) {} }}`: a movie
    /// whose `object.method` never returns once the game calls it.
    fn spinning(object: &str, method: &str) -> Vec<u8> {
        let (parent, name) = object.rsplit_once('.').expect("_root.X");
        let mut code = Asm::default();
        code.var(parent)
            .push_str(name)
            .push_str(method)
            .function(&[], &crate::runaway::spin().0)
            .push_int(1)
            .op(INIT_OBJECT)
            .op(SET_MEMBER);
        movie(&code)
    }

    fn origin_of(l: &UiLayer, path: &str) -> Option<MenuOrigin> {
        l.statuses()
            .into_iter()
            .find(|s| s.path == path)
            .map(|s| s.origin)
    }

    #[test]
    fn an_open_crafting_menu_opens_again_on_the_base_games_movie() {
        use crate::crafting_menu::{CraftingItem, CraftingKind, CraftingView};
        use crate::item_menu::ItemKind;
        // The mod's crafting menu spins once opened.
        let spin = spinning("_root.Menu", "Initialize");
        let a = assets(move |p| (p == CRAFTING).then(|| spin.clone()));
        let mut l = layer(a, true);
        assert_eq!(origin_of(&l, CRAFTING), Some(MenuOrigin::Mod));
        let view = CraftingView {
            title: "Smithing".into(),
            items: vec![CraftingItem {
                id: 7,
                name: "Iron Dagger".into(),
                count: 1,
                kind: ItemKind::Weapon,
                filter: 1,
                enabled: true,
                chosen: false,
                card: Default::default(),
                requirements: Vec::new(),
                extra: Default::default(),
            }],
            ..Default::default()
        };
        l.crafting()
            .expect("crafting menu")
            .open(CraftingKind::Smithing, view.clone());
        assert!(l.crafting().unwrap().menu().overran());
        l.update(Duration::from_millis(16), &HudState::default());
        assert_eq!(origin_of(&l, CRAFTING), Some(MenuOrigin::Base));
        let c = l.crafting().unwrap();
        assert!(!c.menu().overran());
        assert!(c.is_open());
        assert_eq!(c.kind(), CraftingKind::Smithing);
        assert_eq!(c.items(), &view.items[..]);
        assert!(l.crafting_open());
    }

    #[test]
    fn a_swapped_hud_keeps_its_mode() {
        // The mod's HUD spins on its first update, under the crafting menu.
        let spin = spinning("_root.HUDMovieBaseInstance", "SetCompassAngle");
        let a = assets(move |p| (p == HUD).then(|| spin.clone()));
        let mut l = layer(a, true);
        assert_eq!(l.origins().0, Some(MenuOrigin::Mod));
        l.crafting().expect("crafting menu").open(
            crate::crafting_menu::CraftingKind::Construct,
            Default::default(),
        );
        l.update(Duration::from_millis(16), &HudState::default());
        assert_eq!(l.origins().0, Some(MenuOrigin::Base));
        let h = l.hud().unwrap();
        assert!(!h.menu().overran());
        assert_eq!(h.mode(), Some(HUD_CRAFTING_MODE));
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
