//! The game's menus: the original Scaleform (Flash AS2) movies in
//! `Interface/`, run by the Ruffle Flash player.
//!
//! Running the movies themselves keeps replacement menus from mods
//! working. What Scaleform adds over a Flash player is supplied here:
//!
//! - [`bridge`]: the game calls any AS2 function or variable by its path
//!   from the root, and gets the movie's `GameDelegate` calls back
//!   ([`Menu::invoke`], [`Menu::take_calls`]).
//! - [`fonts`]: the fonts named by `fontconfig.txt`, served as
//!   `gfxfontlib.swf`.
//! - [`gpu`]: drawing a menu into a texture on the game's device and
//!   blending it over the frame.
//! - [`hud`] and [`message_box`]: the HUD (meters, compass, crosshair,
//!   activate prompt, notifications) and Papyrus message boxes.
//! - [`dialogue_menu`]: the speaker's subtitle and the player's topics.
//! - [`item_menu`]: the inventory, container and barter menus.
//! - [`console_menu`]: the console.
//! - [`translations`]: the `$` strings, translated in static text and in
//!   text the movies set.
//! - [`lockpicking_menu`]: the lockpicking menu's bar (the lock is the
//!   game's models).
//! - [`book_menu`]: the book menu's bar and its pages (the book is the
//!   game's model).
//! - [`crafting_menu`]: the crafting menu of the forge, grindstone,
//!   workbench, alchemy lab and arcane enchanter.
//! - [`layer`]: all three over a game frame, with input routing and timing.
//! - [`heap`]: the allocation count behind the menus' script budget
//!   ([`ScriptBudget`]).

pub mod assets;
pub mod book_menu;
pub mod book_pictures;
pub mod bridge;
pub mod console_menu;
pub mod crafting_menu;
pub mod dialogue_menu;
pub mod fonts;
pub mod gpu;
pub mod heap;
pub mod hud;
pub mod item_menu;
pub mod journal_menu;
pub mod layer;
pub mod level_up_menu;
pub mod loading_menu;
pub mod lockpicking_menu;
pub mod main_menu;
pub mod map_menu;
pub mod menu;
pub mod message_box;
mod mouse_extensions;
pub mod patch;
pub mod race_sex_menu;
#[cfg(test)]
mod runaway;
pub mod sleep_wait_menu;
pub mod stats_menu;
pub mod training_menu;
pub mod translations;
pub mod tween_menu;
mod unchanged;
mod wheel;

pub use assets::UiAssets;
pub use book_menu::{BookClick, BookEvent, BookMenu, BookPages};
pub use console_menu::ConsoleMenu;
pub use crafting_menu::{
    CardExtra, CraftingCategory, CraftingEvent, CraftingItem, CraftingKind, CraftingMenu,
    CraftingView, Requirement, Sub,
};
pub use dialogue_menu::{DialogueEvent, DialogueMenu, DialogueTopic};
pub use fonts::{FontConfig, FontLibrary};
pub use hud::{
    CompassMarker, CrosshairTarget, Hud, HudState, MARKER_TYPES, MAX_WAITING, PLAYER_SET_FRAME,
    QUEST_DOOR_FRAME, QUEST_FRAME, QuestUpdate, StealthHud, SurvivalHud, heading_from_yaw,
    marker_frame,
};
pub use item_menu::{
    BarterInfo, FavoriteEntry, ItemCard, ItemKind, ItemMenu, ItemMenuEvent, ItemMenuKind, MenuItem,
    PlayerInfo,
};
pub use item_menu::{
    EquipMark, MagicCard, MagicEntry, MagicSection, MagicWord, section as magic_section,
};
pub use journal_menu::{
    JournalControl, JournalData, JournalEvent, JournalHelp, JournalMenu, JournalObjective,
    JournalOption, JournalPage, JournalQuest, JournalStat, JournalWidget, SaveRow,
};
pub use layer::{
    HUD_BARTER_MODE, HUD_BOOK_MODE, HUD_CRAFTING_MODE, HUD_DIALOGUE_MODE, HUD_INVENTORY_MODE,
    HUD_MAP_MODE, HUD_TWEEN_MODE, MenuOrigin, MenuStatus, UiLayer, UiOptions, UiTimings,
};
pub use level_up_menu::{LevelUpChoice, LevelUpMenu};
pub use loading_menu::LoadingMenu;
pub use lockpicking_menu::{LockInfo, LockpickingEvent, LockpickingMenu};
pub use main_menu::{MainMenu, MainMenuEvent};
pub use map_menu::{
    DOOR_ICON, MapEvent, MapIcon, MapInput, MapMenu, MapSpot, PLAYER_ICON, PLAYER_MARKER_ICON,
    QUEST_DOOR_ICON, QUEST_ICON, SEVERAL_TARGETS_ICON,
};
pub use message_box::{MessageAnswer, MessageBox, MessageRequest};
pub use race_sex_menu::{Choice, Control, RaceEntry, RaceSexEvent, RaceSexInfo, RaceSexMenu};
pub use sleep_wait_menu::{SleepWaitEvent, SleepWaitMenu};
pub use stats_menu::{StatsEvent, StatsMenu, StatsPerk, StatsPlayer, StatsSkill};
pub use training_menu::{TrainingEvent, TrainingInfo, TrainingMenu};
pub use translations::Translations;
pub use tween_menu::{TweenEvent, TweenInfo, TweenMenu, TweenSection};

pub use gpu::{UiCompositor, UiGpu, UiTexture};
pub use heap::CountingAlloc;
pub use menu::{Menu, ScriptBudget, ScriptPeaks, ScriptStop, UiCall, UiKey, UiMouse, Value};
pub use unchanged::skipping_unchanged;

/// The unit tests count allocations as the game does, for the heap cap.
#[cfg(test)]
#[global_allocator]
static HEAP: CountingAlloc = CountingAlloc;

#[derive(Debug, thiserror::Error)]
pub enum UiError {
    #[error("{0} not found")]
    NotFound(String),
    #[error("SWF: {0}")]
    Swf(String),
    #[error("GPU: {0}")]
    Gpu(String),
}
