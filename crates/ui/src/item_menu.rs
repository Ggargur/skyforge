//! The inventory, container, barter and magic menus
//! (`interface/inventorymenu.swf`, `interface/containermenu.swf`,
//! `interface/bartermenu.swf`, `interface/magicmenu.swf`): one category
//! list, one item list, the item card and the player's bar at the bottom.
//! What the magic menu does besides is in the `magic` submodule; the
//! favourites menu (`interface/favoritesmenu.swf`), a list alone, is in
//! `favorites`.
//!
//! The movies' root clip is `Menu_mc`, an `ItemMenu` (the names are
//! those SkyUI's open-source AS2 uses for the same menus, and the ones
//! seen through the bridge on the base game's movies). What the game
//! does with them:
//!
//! - `InitExtensions()` once, `SetPlatform(0, false)` (keyboard and
//!   mouse).
//! - `InventoryLists_mc.SetCategoriesList(text, flag, dontHide, …)`: three
//!   values per category. A category shows the items whose `filterFlag`
//!   has a bit of its `flag`; a flag of 0 is a divider.
//! - The items go into the item list's `entryList` (cleared and filled in
//!   place: the list's filter holds the same array), then
//!   `InventoryLists_mc.InvalidateListData()`. An entry has `text`,
//!   `count`, `equipState` (the mark, [`EquipMark`]: 1 worn, 2 left hand,
//!   3 right, 4 both), `filterFlag`, `favorite`, `enabled` and
//!   `isStealing`.
//! - A click or Enter sends `ItemSelect` (the player's side of the
//!   container menu `EquipItem`) with no slot; `AttemptEquip(slot,
//!   checkOverList)` sends the same with the slot, which the game calls
//!   for the left hand (slot 1). With `checkOverList` it does so only
//!   with the cursor over the list. On the container's side it takes the
//!   thing (seen through the bridge on the base game's movies). In these
//!   two menus the number after the request id is that slot, not an
//!   amount.
//! - `UpdatePlayerInfo(info)` fills the bar (`encumbrance`,
//!   `maxEncumbrance`, `gold`, `armor`, `damage`, the meters) and
//!   `UpdateItemCardInfo(card)` the card (`type`, `value`, `weight`,
//!   `damage`, `armor`, `effects`, `description`).
//!
//! And what the movies send through `GameDelegate.call`:
//! `UpdateItem3D(shown)` when the chosen item's model is to stand beside
//! the list or not ([`ItemMenu::model_item`]), `RequestItemCardInfo` when
//! the highlighted item changes, `ItemSelect`
//! (use or equip the highlighted item), `ItemDrop(amount)` after the game
//! asked for a drop with the `DropItem` callback, `ItemTransfer(amount,
//! fromContainer)` and `TakeAllItems` in the container menu, `EquipItem`
//! there for the player's own items, `CloseMenu` when the fade-out ends.
//!
//! The barter menu is the container menu's layout with the vendor's
//! items for the container's (seen through the bridge on the base
//! game's movie, and in SkyUI's `BarterMenu`):
//!
//! - `SetBarterMultipliers(buy, sell)` is a `GameDelegate` callback: the
//!   movie multiplies the value on the card by one or the other (the
//!   vendor's items by `buy`).
//! - `UpdatePlayerInfo(playerGold, vendorGold, vendorName, info)`: the
//!   bar shows both purses (the vendor's labelled with its name).
//! - The movie sends `ItemSelect(amount, value, isViewingVendorItems)`
//!   for a trade (after its quantity slider), and
//!   `GetRawDealWarningString(price)` first when the vendor cannot pay a
//!   sale in full; the answer is `ShowRawDealWarning(text)`, a yes/no
//!   box whose yes sends the `ItemSelect`.
//!
//! The keys go to the movie as keys: its own input handling (focus,
//! lists, the quantity slider) runs on them. R and F are the game's:
//! R asks for a drop (inventory) or presses the menu's X button (take
//! all, or store), F toggles a favourite.
//!
//! # Sources
//!
//! `interface/inventorymenu.swf`, `interface/containermenu.swf` and
//! `interface/bartermenu.swf` of the game's data: SkyUI's open-source
//! AS2 and the running movies, and, for the click rules, the movies'
//! own code (how it was read then is not recorded). Their compiled
//! ActionScript was read again and compared with this module
//! (docs/clean-room.md, "The interface movies"); nothing of the movies'
//! code is here. The names the engine has to use are theirs.

use crate::menu::{Menu, UiCall, UiKey, UiMouse, Value};

mod favorites;
mod magic;
pub use favorites::FavoriteEntry;
use magic::LEFT_SLOT;
pub use magic::{EquipMark, MagicCard, MagicEntry, MagicSection, MagicWord, section};

const ROOT: &str = "_root.Menu_mc";
const LISTS: &str = "_root.Menu_mc.InventoryLists_mc";
const ITEMS: &str = "_root.Menu_mc.InventoryLists_mc.ItemsListHolder.List_mc";

/// How long a movie takes at least before it listens to a close: a Tab or
/// Escape pressed before is kept for when it does
/// ([`ItemMenu::faded_in`]).
const FADE_IN: std::time::Duration = std::time::Duration::from_millis(200);
/// How long a closing menu waits for the movie to say its fade ended (a
/// mod's movie may never).
const FADE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Which movie a menu runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemMenuKind {
    Inventory,
    Container,
    Barter,
    Magic,
    Favorites,
}

impl ItemMenuKind {
    /// The movie's path.
    pub fn path(self) -> &'static str {
        match self {
            ItemMenuKind::Inventory => "interface/inventorymenu.swf",
            ItemMenuKind::Container => "interface/containermenu.swf",
            ItemMenuKind::Barter => "interface/bartermenu.swf",
            ItemMenuKind::Magic => "interface/magicmenu.swf",
            ItemMenuKind::Favorites => "interface/favoritesmenu.swf",
        }
    }

    /// Whether the menu shows a second side (a container's or a
    /// vendor's items) before the player's.
    fn two_sided(self) -> bool {
        matches!(self, ItemMenuKind::Container | ItemMenuKind::Barter)
    }

    /// Whether the movie fades itself out on closing.
    fn fades(self) -> bool {
        matches!(
            self,
            ItemMenuKind::Inventory | ItemMenuKind::Magic | ItemMenuKind::Favorites
        )
    }
}

/// The vendor's side of the barter menu.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BarterInfo {
    /// The vendor's name (its gold's label).
    pub vendor: String,
    pub vendor_gold: u32,
    /// What the vendor's items cost: value times this.
    pub buy_mult: f32,
    /// What the player's items fetch: value times this.
    pub sell_mult: f32,
    /// The warning shown before a sale the vendor cannot pay in full
    /// (`sNotEnoughVendorGold`): printf-style, the sale's price then the
    /// vendor's gold for its `%d`s.
    pub raw_deal: String,
}

/// What an item is, for its category and its card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Weapon,
    /// Armor and clothing.
    Apparel,
    Potion,
    Poison,
    Scroll,
    Food,
    Ingredient,
    Book,
    Key,
    Misc,
    SoulGem,
    Ammo,
    Light,
}

impl ItemKind {
    /// The category bit (on the player's side; a container's are
    /// shifted by [`CONTAINER_SHIFT`]).
    pub fn category(self) -> u32 {
        match self {
            ItemKind::Weapon | ItemKind::Ammo => cat::WEAPONS,
            ItemKind::Apparel | ItemKind::Light => cat::APPAREL,
            ItemKind::Potion | ItemKind::Poison => cat::POTIONS,
            ItemKind::Scroll => cat::SCROLLS,
            ItemKind::Food => cat::FOOD,
            ItemKind::Ingredient => cat::INGREDIENTS,
            ItemKind::Book => cat::BOOKS,
            ItemKind::Key => cat::KEYS,
            ItemKind::Misc | ItemKind::SoulGem => cat::MISC,
        }
    }

    /// The card's type (`InventoryDefines.ICT_*`).
    pub(crate) fn card_type(self) -> f64 {
        match self {
            ItemKind::Apparel | ItemKind::Light => 1.0,
            ItemKind::Weapon | ItemKind::Ammo => 2.0,
            ItemKind::Misc => 3.0,
            ItemKind::Book | ItemKind::Scroll => 4.0,
            ItemKind::Food => 5.0,
            ItemKind::Potion | ItemKind::Poison => 6.0,
            ItemKind::Ingredient => 8.0,
            ItemKind::Key => 9.0,
            ItemKind::SoulGem => 12.0,
        }
    }
}

/// The category flags of the player's side. The flag values are the
/// game's to choose (the movie only tests bits); these follow the order
/// of the categories.
pub mod cat {
    pub const FAVORITES: u32 = 1;
    pub const WEAPONS: u32 = 1 << 1;
    pub const APPAREL: u32 = 1 << 2;
    pub const POTIONS: u32 = 1 << 3;
    pub const SCROLLS: u32 = 1 << 4;
    pub const FOOD: u32 = 1 << 5;
    pub const INGREDIENTS: u32 = 1 << 6;
    pub const BOOKS: u32 = 1 << 7;
    pub const KEYS: u32 = 1 << 8;
    pub const MISC: u32 = 1 << 9;
    /// Every kind (not the favourites bit).
    pub const ALL: u32 = 0x3FE;
}

/// A container's items carry their category bits this far up, so one
/// list holds both sides of the container menu.
pub const CONTAINER_SHIFT: u32 = 10;

/// The player's categories in list order (text, flag).
const PLAYER_CATEGORIES: [(&str, u32); 11] = [
    ("Favorites", cat::FAVORITES),
    ("All", cat::ALL),
    ("Weapons", cat::WEAPONS),
    ("Apparel", cat::APPAREL),
    ("Potions", cat::POTIONS),
    ("Scrolls", cat::SCROLLS),
    ("Food", cat::FOOD),
    ("Ingredients", cat::INGREDIENTS),
    ("Books", cat::BOOKS),
    ("Keys", cat::KEYS),
    ("Misc", cat::MISC),
];

/// What the item card shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemCard {
    pub value: i32,
    pub weight: f32,
    /// Weapons: the damage shown.
    pub damage: Option<f32>,
    /// Apparel: the armor rating shown.
    pub armor: Option<f32>,
    /// Apparel: the skill it trains ("Light Armor"), empty for clothing.
    pub skill: String,
    /// Effects text (enchantments, potions); empty for none.
    pub effects: String,
    /// Ingredients: the effects in order, the known ones named and the
    /// others empty (the movie shows "UNKNOWN"); none for other kinds.
    pub ingredient_effects: Vec<String>,
    /// An enchanted weapon: the charge left, percent.
    pub charge: Option<f32>,
    /// The weapon carries a poison.
    pub poisoned: bool,
    /// Books: the description, if any.
    pub description: String,
    /// Pickpocketing: the chance (percent) to take or place one, shown
    /// as "TO STEAL" or "TO PLACE".
    pub pickpocket_chance: Option<f32>,
}

/// One line of the item list.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem {
    /// The game's id for it, given back in [`ItemMenuEvent`]s.
    pub id: u64,
    pub name: String,
    pub count: u32,
    pub kind: ItemKind,
    /// The mark beside it: the hand it is in, or plain when worn.
    pub equipped: EquipMark,
    pub favorite: bool,
    /// Taking it is stealing (shown in red).
    pub stealing: bool,
    /// In the container or the vendor's (the menu's other side is the
    /// player's).
    pub in_container: bool,
    pub card: ItemCard,
}

/// The player's figures in the bottom bar.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerInfo {
    pub encumbrance: f32,
    pub max_encumbrance: f32,
    pub gold: u32,
    pub armor: f32,
    pub damage: f32,
    pub health: (f32, f32),
    pub magicka: (f32, f32),
    pub stamina: (f32, f32),
}

/// What the player did in an item menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemMenuEvent {
    /// Equip (or take off), eat, drink or read the item; `in_container`
    /// when it is the container's (or the pickpocket victim's) and not
    /// the player's.
    Use {
        id: u64,
        in_container: bool,
        /// In the left hand: the right mouse button, or the key bound to
        /// "LeftEquip".
        left: bool,
    },
    /// Drop `count` of it into the world.
    Drop {
        id: u64,
        count: u32,
    },
    /// Take `count` of a container's item.
    Take {
        id: u64,
        count: u32,
    },
    /// Put `count` of the player's item into the container.
    Store {
        id: u64,
        count: u32,
    },
    TakeAll,
    /// Buy `count` of the vendor's item.
    Buy {
        id: u64,
        count: u32,
    },
    /// Sell `count` of the player's item.
    Sell {
        id: u64,
        count: u32,
    },
    /// Equip the magic menu's entry: in the left hand (the right one
    /// without), in the voice slot for a shout or power.
    MagicSelect {
        id: u64,
        left: bool,
    },
    /// Unlock a word of the shout with a dragon soul.
    Unlock {
        id: u64,
    },
    /// Toggle the favourite mark (in the favourites menu: take it off).
    Favorite {
        id: u64,
    },
    /// Equip or use the favourites menu's entry: the left hand's when
    /// `left` (the right button).
    FavoriteUse {
        id: u64,
        left: bool,
    },
    /// Give the favourites menu's entry the hotkey `slot` (from 0).
    Hotkey {
        id: u64,
        slot: u8,
    },
    /// The menu closed (the fade-out ended).
    Closed,
}

/// The inventory, container, barter, magic or favourites menu.
pub struct ItemMenu {
    menu: Menu,
    kind: ItemMenuKind,
    barter: BarterInfo,
    /// The container menu is on a living actor: pickpocketing.
    npc_mode: bool,
    open: bool,
    closing: bool,
    initialized: bool,
    items: Vec<MenuItem>,
    /// What the magic menu shows instead of items.
    magic: Vec<MagicEntry>,
    /// What the favourites menu shows.
    favorites: Vec<FavoriteEntry>,
    /// How long the menu has been open, and closing.
    age: std::time::Duration,
    closing_for: std::time::Duration,
    /// Tab or Escape pressed while the movie still faded in.
    close_wanted: bool,
    /// The title and player figures last shown (to show them again on
    /// another movie, [`ItemMenu::replace_menu`]).
    title: String,
    info: PlayerInfo,
    events: Vec<ItemMenuEvent>,
    /// The movie asks for the chosen item's model (`UpdateItem3D`).
    model_shown: bool,
    drawn: Option<std::time::Instant>,
}

pub(crate) fn obj(fields: Vec<(&str, Value)>) -> Value {
    Value::Object(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

pub(crate) fn num(n: impl Into<f64>) -> Value {
    Value::Number(n.into())
}

impl ItemMenu {
    pub fn new(menu: Menu, kind: ItemMenuKind) -> ItemMenu {
        ItemMenu {
            menu,
            kind,
            barter: BarterInfo::default(),
            npc_mode: false,
            open: false,
            closing: false,
            initialized: false,
            items: Vec::new(),
            magic: Vec::new(),
            favorites: Vec::new(),
            age: std::time::Duration::ZERO,
            closing_for: std::time::Duration::ZERO,
            close_wanted: false,
            title: String::new(),
            info: PlayerInfo::default(),
            events: Vec::new(),
            model_shown: false,
            drawn: None,
        }
    }

    /// Runs the menu on another movie (the base game's, when a mod's
    /// misbehaves): an open menu opens again on it with the same items.
    /// Returns the old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
        if self.npc_mode {
            self.set_npc_mode(true);
        }
        if self.open && self.kind == ItemMenuKind::Favorites {
            let entries = self.favorites.clone();
            // Nothing is highlighted on the new movie yet.
            self.favorites.clear();
            self.open_favorites(&entries);
        } else if self.open && self.kind == ItemMenuKind::Magic {
            let (entries, info) = (self.magic.clone(), self.info);
            self.open_magic(&entries, &info);
        } else if self.open {
            let (title, items, info) = (self.title.clone(), self.items.clone(), self.info);
            self.open(&title, &items, &info);
        }
        old
    }

    pub fn kind(&self) -> ItemMenuKind {
        self.kind
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Whether the menu is up (it takes the keyboard and mouse).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The items shown.
    pub fn items(&self) -> &[MenuItem] {
        &self.items
    }

    /// The barter menu's vendor: its gold, name and prices (shown when
    /// the menu opens, or at once when open).
    pub fn set_barter(&mut self, b: BarterInfo, info: &PlayerInfo) {
        self.barter = b;
        if self.open {
            self.send_multipliers();
            self.set_player_info(info);
            self.refresh_card();
        }
    }

    /// The container menu on a living actor (pickpocketing, the movie's
    /// `bNPCMode`): "Give" for storing, no "Take All", the card's chance.
    /// Set before [`ItemMenu::open`].
    pub fn set_npc_mode(&mut self, on: bool) {
        self.npc_mode = on;
        self.menu.set(&format!("{ROOT}.bNPCMode"), on.into());
    }

    /// Whether the menu is in pickpocketing mode.
    pub fn npc_mode(&self) -> bool {
        self.npc_mode
    }

    fn send_multipliers(&mut self) {
        let b = &self.barter;
        let args = [num(b.buy_mult), num(b.sell_mult)];
        self.menu.delegate("SetBarterMultipliers", &args);
    }

    /// Opens the menu on `items`. `title` names the container or the
    /// vendor (the menu's first category).
    pub fn open(&mut self, title: &str, items: &[MenuItem], info: &PlayerInfo) {
        self.title = title.to_string();
        self.show_movie();
        if self.kind == ItemMenuKind::Barter {
            self.send_multipliers();
        }
        self.set_categories(title);
        self.set_items(items, info);
        if self.kind.two_sided() {
            // The container's (vendor's) items come up at once (its
            // category is the first).
            self.menu.invoke(
                &format!("{LISTS}.CategoriesList.__set__selectedIndex"),
                &[num(0)],
            );
            // The container menu's root shows them; the barter menu's
            // has no such function, its lists do.
            let at = if self.kind == ItemMenuKind::Barter {
                LISTS
            } else {
                ROOT
            };
            self.menu.invoke(&format!("{at}.ShowItemsList"), &[]);
        }
    }

    /// Brings the movie up, ready for its categories and list.
    fn show_movie(&mut self) {
        let root = self.root();
        if !self.initialized {
            self.menu.invoke(&format!("{root}.InitExtensions"), &[]);
            self.menu
                .invoke(&format!("{root}.SetPlatform"), &[num(0), false.into()]);
            self.initialized = true;
        } else if self.kind == ItemMenuKind::Favorites {
            self.menu
                .invoke(&format!("{}.gotoAndPlay", favorites::HOLDER), &[num(1)]);
        } else {
            // The movie stays loaded between openings: back to the
            // category list, faded in (a menu closed without its fade is
            // still faded in).
            self.menu.set(&format!("{ROOT}.bMenuClosing"), false.into());
            if self.menu.get(&format!("{ROOT}.bFadedIn")) != Value::Bool(true) {
                self.menu.invoke(&format!("{ROOT}.ToggleMenuFade"), &[]);
            }
            // What a movie just loaded does not show goes. For an empty
            // list the movie hides neither the card nor the item's
            // buttons by itself, and it keeps the last item's figure on
            // the bar (read in `bartermenu.swf`: its bar takes its plain
            // frame again only from the first one).
            self.menu.invoke(&format!("{LISTS}.HideItemsList"), &[]);
            self.menu.invoke(
                &format!("{ROOT}.BottomBar_mc.PlayerInfoCard_mc.gotoAndStop"),
                &[num(1)],
            );
            self.menu
                .set(&format!("{ROOT}.ItemCard_mc.itemInfo"), Value::Undefined);
            // Not shown fading out: a card not yet shown is invisible.
            self.menu
                .set(&format!("{ROOT}.ItemCard_mc._visible"), false.into());
            self.menu
                .invoke(&format!("{LISTS}.ShowCategoriesList"), &[false.into()]);
        }
        self.menu.set(&format!("{root}._visible"), true.into());
        self.open = true;
        self.closing = false;
        self.close_wanted = false;
        self.model_shown = false;
        self.age = std::time::Duration::ZERO;
        self.drawn = None;
    }

    /// The movie's root clip.
    fn root(&self) -> &'static str {
        if self.kind == ItemMenuKind::Favorites {
            favorites::ROOT
        } else {
            ROOT
        }
    }

    /// Puts `entries` in the movie's item list.
    fn replace_entries(&mut self, entries: Vec<Value>) {
        self.menu.invoke(
            &format!("{ITEMS}.EntriesA.splice"),
            &[num(0), num(1_000_000)],
        );
        if !entries.is_empty() {
            self.menu
                .invoke(&format!("{ITEMS}.EntriesA.push"), &entries);
        }
        self.menu
            .invoke(&format!("{LISTS}.InvalidateListData"), &[]);
    }

    fn set_categories(&mut self, title: &str) {
        let mut args = Vec::new();
        let mut push = |text: &str, flag: u32, dont_hide: bool| {
            args.push(Value::String(text.to_string()));
            args.push(num(flag));
            args.push(dont_hide.into());
        };
        match self.kind {
            ItemMenuKind::Magic | ItemMenuKind::Favorites => return,
            ItemMenuKind::Inventory => {
                for (text, flag) in PLAYER_CATEGORIES {
                    push(text, flag, flag == cat::ALL);
                }
            }
            ItemMenuKind::Container | ItemMenuKind::Barter => {
                // TODO(unverified): the container's side as one category
                // named after it, then the player's after a divider.
                push(title, cat::ALL << CONTAINER_SHIFT, true);
                push("", 0, true);
                for (text, flag) in PLAYER_CATEGORIES.iter().skip(1) {
                    push(text, *flag, *flag == cat::ALL);
                }
            }
        }
        self.menu
            .invoke(&format!("{LISTS}.SetCategoriesList"), &args);
    }

    /// Shows `items` (after a change), keeping the selection where the
    /// movie keeps it.
    pub fn set_items(&mut self, items: &[MenuItem], info: &PlayerInfo) {
        let entries: Vec<Value> = items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let mut flag = it.kind.category();
                if it.favorite && !it.in_container {
                    flag |= cat::FAVORITES;
                }
                if it.in_container {
                    flag <<= CONTAINER_SHIFT;
                }
                obj(vec![
                    ("text", Value::String(it.name.clone())),
                    ("count", num(it.count)),
                    ("equipState", num(it.equipped.state())),
                    ("filterFlag", num(flag)),
                    ("favorite", it.favorite.into()),
                    ("enabled", true.into()),
                    ("isStealing", it.stealing.into()),
                    ("skyforgeIndex", num(i as u32)),
                ])
            })
            .collect();
        self.items = items.to_vec();
        self.replace_entries(entries);
        self.set_player_info(info);
        self.refresh_card();
    }

    /// Updates the bottom bar (the barter menu's with the vendor's gold
    /// of [`ItemMenu::set_barter`]).
    pub fn set_player_info(&mut self, p: &PlayerInfo) {
        self.info = *p;
        let info = obj(vec![
            ("encumbrance", num(p.encumbrance)),
            ("maxEncumbrance", num(p.max_encumbrance)),
            ("gold", num(p.gold)),
            ("armor", num(p.armor)),
            ("damage", num(p.damage)),
            ("health", num(p.health.0)),
            ("maxHealth", num(p.health.1)),
            ("magicka", num(p.magicka.0)),
            ("maxMagicka", num(p.magicka.1)),
            ("stamina", num(p.stamina.0)),
            ("maxStamina", num(p.stamina.1)),
        ]);
        let args = if self.kind == ItemMenuKind::Barter {
            vec![
                num(p.gold),
                num(self.barter.vendor_gold),
                Value::String(self.barter.vendor.clone()),
                info,
            ]
        } else {
            vec![info]
        };
        self.menu.invoke(&format!("{ROOT}.UpdatePlayerInfo"), &args);
    }

    /// The index (into [`ItemMenu::items`]) of the highlighted item.
    pub fn selected(&mut self) -> Option<usize> {
        let list = if self.kind == ItemMenuKind::Favorites {
            favorites::LIST
        } else {
            ITEMS
        };
        match self
            .menu
            .get(&format!("{list}.selectedEntry.skyforgeIndex"))
        {
            Value::Number(n) if n >= 0.0 && (n as usize) < self.len() => Some(n as usize),
            _ => None,
        }
    }

    /// The lines of the list shown.
    fn len(&self) -> usize {
        match self.kind {
            ItemMenuKind::Magic => self.magic.len(),
            ItemMenuKind::Favorites => self.favorites.len(),
            _ => self.items.len(),
        }
    }

    /// The item whose model stands beside the list now: the highlighted
    /// one of the inventory, container or barter menu, while its movie
    /// asks for it. The magic menu's models are not drawn.
    pub fn model_item(&mut self) -> Option<u64> {
        let items = matches!(
            self.kind,
            ItemMenuKind::Inventory | ItemMenuKind::Container | ItemMenuKind::Barter
        );
        if !(items && self.open && !self.closing && self.model_shown) {
            return None;
        }
        self.selected_id()
    }

    fn selected_id(&mut self) -> Option<u64> {
        let i = self.selected()?;
        match self.kind {
            ItemMenuKind::Magic => self.magic.get(i).map(|e| e.id),
            ItemMenuKind::Favorites => self.favorites.get(i).map(|e| e.id),
            _ => self.items.get(i).map(|e| e.id),
        }
    }

    /// Shows the highlighted item on the card.
    fn refresh_card(&mut self) {
        if self.kind == ItemMenuKind::Favorites {
            return;
        }
        if self.kind == ItemMenuKind::Magic {
            self.refresh_magic_card();
            return;
        }
        let Some(i) = self.selected() else {
            return;
        };
        let it = &self.items[i];
        let card = card_info(
            it.kind,
            &it.name,
            it.count,
            &it.card,
            it.favorite,
            it.stealing,
        );
        self.menu
            .invoke(&format!("{ROOT}.UpdateItemCardInfo"), &[card]);
    }

    /// Leaves the menu. The inventory and magic menus' movies fade out
    /// (`StartMenuFade`) and [`ItemMenuEvent::Closed`] comes when the
    /// fade ends; the container and barter movies have no fade-out of
    /// their own (the game takes them down), so they close at once (#141).
    pub fn close(&mut self) {
        if !self.open || self.closing {
            return;
        }
        if self.kind.fades() {
            self.start_closing();
            let fade = if self.kind == ItemMenuKind::Favorites {
                "startFadeOut"
            } else {
                "StartMenuFade"
            };
            self.menu.invoke(&format!("{}.{fade}", self.root()), &[]);
            self.handle_calls();
        } else {
            self.finish_close();
        }
    }

    fn start_closing(&mut self) {
        if !self.closing {
            self.closing = true;
            self.closing_for = std::time::Duration::ZERO;
        }
    }

    /// Takes the menu down at once, without the movie's fade (a load):
    /// the movie ignores `StartMenuFade` while it still fades in, and
    /// [`ItemMenu::close`] would then wait for good.
    pub fn take_down(&mut self) {
        self.finish_close();
    }

    /// Runs the movie and handles its calls; call once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if !self.open {
            return;
        }
        self.menu.advance(dt);
        self.handle_calls();
        self.age += dt;
        if self.close_wanted && self.faded_in() {
            self.close_wanted = false;
            self.close();
        }
        if self.closing {
            self.closing_for += dt;
            if self.closing_for >= FADE_TIMEOUT {
                self.finish_close();
            }
        }
    }

    /// Whether the movie listens to a close yet. Not before [`FADE_IN`]
    /// (a movie loaded just now says `bFadedIn` before it listens), nor
    /// while the inventory or magic movie says it still fades in (opened
    /// again, the magic one takes over 200 ms). One that never says it is
    /// faded in is not waited for past [`FADE_TIMEOUT`].
    fn faded_in(&mut self) -> bool {
        if self.age < FADE_IN {
            return false;
        }
        let faded = self.menu.get(&format!("{}.bFadedIn", self.root()));
        faded != Value::Bool(false) || self.age >= FADE_TIMEOUT
    }

    fn handle_calls(&mut self) {
        for c in self.menu.take_calls() {
            // The movie answers the choice of a dimmed line with
            // `ShowShoutFail`: a spent power is chosen all the same.
            if self.kind == ItemMenuKind::Magic
                && (c.name == "ItemSelect" || c.name == "ShowShoutFail" && self.selected_spent())
            {
                self.select_magic(&c);
                continue;
            }
            if self.kind == ItemMenuKind::Favorites {
                match c.name.as_str() {
                    "ItemSelect" => {
                        if let Some(id) = self.selected_id() {
                            self.events
                                .push(ItemMenuEvent::FavoriteUse { id, left: false });
                        }
                    }
                    "FadeDone" if self.closing => self.finish_close(),
                    _ => {}
                }
                continue;
            }
            match parse(&c) {
                Some(Call::Card) => self.refresh_card(),
                Some(Call::Model(shown)) => self.model_shown = shown,
                Some(Call::Select(amount)) => {
                    let Some(i) = self.selected() else {
                        continue;
                    };
                    let it = &self.items[i];
                    let (id, count) = (it.id, amount.min(it.count));
                    self.events.push(match self.kind {
                        ItemMenuKind::Barter if count == 0 => continue,
                        ItemMenuKind::Barter if it.in_container => ItemMenuEvent::Buy { id, count },
                        ItemMenuKind::Barter => ItemMenuEvent::Sell { id, count },
                        // The number is the slot here, not an amount.
                        _ => ItemMenuEvent::Use {
                            id,
                            in_container: it.in_container,
                            left: slot_is_left(&c),
                        },
                    });
                }
                Some(Call::RawDeal(price)) => {
                    let args = [price.to_string(), self.barter.vendor_gold.to_string()];
                    let text = Value::String(printf(&self.barter.raw_deal, &args));
                    self.menu
                        .invoke(&format!("{ROOT}.ShowRawDealWarning"), &[text]);
                }
                Some(Call::Drop(count)) => {
                    if let Some(id) = self.selected_id() {
                        self.events.push(ItemMenuEvent::Drop { id, count });
                    }
                }
                Some(Call::Transfer(count, from_container)) => {
                    if let Some(id) = self.selected_id() {
                        self.events.push(if from_container {
                            ItemMenuEvent::Take { id, count }
                        } else {
                            ItemMenuEvent::Store { id, count }
                        });
                    }
                }
                Some(Call::TakeAll) => self.events.push(ItemMenuEvent::TakeAll),
                Some(Call::Close) => {
                    // The inventory menu fades out by itself on Tab; the
                    // container and barter menus ask the game.
                    if self.closing || self.kind.fades() {
                        self.finish_close();
                    } else {
                        self.close();
                    }
                }
                Some(Call::Closing) => self.start_closing(),
                None => {}
            }
        }
    }

    fn finish_close(&mut self) {
        if self.open {
            self.open = false;
            self.closing = false;
            self.close_wanted = false;
            self.model_shown = false;
            self.menu
                .set(&format!("{}._visible", self.root()), false.into());
            self.events.push(ItemMenuEvent::Closed);
        }
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<ItemMenuEvent> {
        std::mem::take(&mut self.events)
    }

    /// Draws the menu (nothing when closed), at most at the movie's frame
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

    /// A key while the menu is open: to the movie, but for the game's own
    /// (see the module docs). Escape (and `I`, the inventory key) leave
    /// like Tab.
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open || self.closing {
            return;
        }
        // Each menu's own quick key leaves it too (the favourites menu's,
        // Q, arrives as Escape).
        let quick = if self.kind == ItemMenuKind::Magic {
            'p'
        } else {
            'i'
        };
        let key = if key == UiKey::Escape || key == UiKey::Letter(quick) {
            UiKey::Tab
        } else {
            key
        };
        // The movie would ignore it while it fades in.
        if key == UiKey::Tab && self.kind.fades() && !self.faded_in() {
            self.close_wanted |= down;
            return;
        }
        match (key, self.kind) {
            (_, ItemMenuKind::Favorites) => self.favorites_key(key, down),
            (UiKey::Letter('r'), ItemMenuKind::Inventory) => {
                if down {
                    self.menu.delegate("DropItem", &[]);
                }
            }
            (UiKey::Letter('r'), ItemMenuKind::Container) => {
                // The movie decides (no "Take All" when pickpocketing).
                if down {
                    self.menu.delegate("XButtonPress", &[]);
                }
            }
            (UiKey::Letter('r'), ItemMenuKind::Barter) => {}
            (UiKey::Letter('r'), ItemMenuKind::Magic) => {
                if down {
                    self.unlock_selected();
                }
            }
            // The key bound to "LeftEquip" (none by default).
            (UiKey::Letter('q'), ItemMenuKind::Magic) => {
                if down {
                    self.equip_left();
                }
            }
            (UiKey::Letter('f'), _) => {
                // Not the container's, nor an effect.
                let own = self.selected().is_some_and(|i| match self.kind {
                    ItemMenuKind::Magic => self.magic[i].section != MagicSection::Effect,
                    _ => !self.items[i].in_container,
                });
                if down
                    && own
                    && let Some(id) = self.selected_id()
                {
                    self.events.push(ItemMenuEvent::Favorite { id });
                }
            }
            (UiKey::Letter('e'), _) => self.menu.key(UiKey::Enter, down),
            (UiKey::Tab, ItemMenuKind::Container | ItemMenuKind::Barter) => {
                if down {
                    self.close();
                }
            }
            _ => self.menu.key(key, down),
        }
        self.handle_calls();
    }

    pub fn mouse(&mut self, m: UiMouse) {
        if self.open && !self.closing {
            self.menu.mouse(m);
            self.handle_calls();
        }
    }
}

/// The item card's `itemInfo` object for `count` of an item of `kind`
/// named `name` (the card's own field names).
pub(crate) fn card_info(
    kind: ItemKind,
    name: &str,
    count: u32,
    c: &ItemCard,
    favorite: bool,
    stolen: bool,
) -> Value {
    let mut fields = vec![
        ("type", num(kind.card_type())),
        ("name", Value::String(name.to_string())),
        ("value", num(c.value)),
        ("weight", num(c.weight)),
        ("effects", Value::String(c.effects.clone())),
        ("count", num(count)),
        ("favorite", favorite.into()),
        ("stolen", stolen.into()),
        ("skillText", Value::String(c.skill.clone())),
    ];
    if let Some(d) = c.damage {
        fields.push(("damage", num(d.round())));
    }
    if let Some(a) = c.armor {
        fields.push(("armor", num(a.round())));
    }
    if !c.description.is_empty() {
        fields.push(("description", Value::String(c.description.clone())));
    }
    if let Some(p) = c.pickpocket_chance {
        fields.push(("pickpocketChance", num(p.round().clamp(0.0, 100.0))));
    }
    if c.poisoned {
        fields.push(("poisoned", true.into()));
    }
    // The meter wants both; `charge` is the second bar it draws for a
    // change, so the same value shows none.
    if let Some(p) = c.charge.filter(|p| p.is_finite()) {
        let p = Value::Number(f64::from(p.clamp(0.0, 100.0)));
        fields.push(("usedCharge", p.clone()));
        fields.push(("charge", p));
    }
    const INGREDIENT: [&str; 4] = ["itemEffect0", "itemEffect1", "itemEffect2", "itemEffect3"];
    for (field, e) in INGREDIENT.into_iter().zip(&c.ingredient_effects) {
        fields.push((field, Value::String(e.clone())));
    }
    if !c.ingredient_effects.is_empty() {
        let n = c.ingredient_effects.len().min(INGREDIENT.len());
        fields.push(("numItemEffects", num(n as u32)));
    }
    obj(fields)
}

#[derive(Debug, PartialEq)]
enum Call {
    Card,
    /// Show the chosen item's model, or not.
    Model(bool),
    /// Use the item, or trade this many of it (barter).
    Select(u32),
    /// The price of a sale the vendor cannot pay in full.
    RawDeal(u32),
    Drop(u32),
    Transfer(u32, bool),
    TakeAll,
    Close,
    Closing,
}

fn count_arg(v: Option<&Value>) -> u32 {
    match v {
        Some(Value::Number(n)) if *n >= 1.0 => n.min(f64::from(u32::MAX)) as u32,
        _ => 1,
    }
}

/// `text` with its printf-style `%s`, `%d` and `%i` replaced by `args`
/// in order (`%%` is `%`); those past the arguments are left as they are.
pub fn printf(text: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut next = args.iter();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('%') => {
                chars.next();
                out.push('%');
            }
            Some('s' | 'd' | 'i') => {
                let spec = chars.next().unwrap_or('s');
                match next.next() {
                    Some(a) => out.push_str(a),
                    None => {
                        out.push('%');
                        out.push(spec);
                    }
                }
            }
            _ => out.push('%'),
        }
    }
    out
}

/// A barter amount: a number, 0 for anything else.
fn amount_arg(v: Option<&Value>) -> u32 {
    match v {
        Some(Value::Number(n)) if *n >= 1.0 => n.min(f64::from(u32::MAX)) as u32,
        _ => 0,
    }
}

/// Whether an `ItemSelect` or `EquipItem` names the left hand's slot
/// (`AttemptEquip` sends it after the request id; a click or Enter sends
/// none).
fn slot_is_left(call: &UiCall) -> bool {
    matches!(call.args.get(1), Some(Value::Number(n)) if *n == LEFT_SLOT)
}

/// What a `GameDelegate` call means. `GameDelegate.call` sends (name,
/// request id, args…).
fn parse(call: &UiCall) -> Option<Call> {
    let arg = |i: usize| call.args.get(i + 1);
    match call.name.as_str() {
        "RequestItemCardInfo" => Some(Call::Card),
        "UpdateItem3D" => Some(Call::Model(matches!(arg(0), Some(Value::Bool(true))))),
        "ItemSelect" if matches!(arg(0), Some(Value::Number(_))) => {
            Some(Call::Select(amount_arg(arg(0))))
        }
        "ItemSelect" | "EquipItem" => Some(Call::Select(1)),
        "GetRawDealWarningString" => Some(Call::RawDeal(amount_arg(arg(0)))),
        "ItemDrop" => Some(Call::Drop(count_arg(arg(0)))),
        "ItemTransfer" => Some(Call::Transfer(
            count_arg(arg(0)),
            matches!(arg(1), Some(Value::Bool(true))),
        )),
        "TakeAllItems" => Some(Call::TakeAll),
        "CloseMenu" => Some(Call::Close),
        "CloseTweenMenu" | "ShowTweenMenu" => Some(Call::Closing),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: Vec<Value>) -> UiCall {
        let mut all = vec![num(1)];
        all.extend(args);
        UiCall {
            name: name.into(),
            args: all,
        }
    }

    #[test]
    fn movie_calls_map_to_requests() {
        assert_eq!(parse(&call("ItemSelect", vec![])), Some(Call::Select(1)));
        // The barter menu's: amount, value, vendor's side.
        assert_eq!(
            parse(&call("ItemSelect", vec![num(3), num(30), true.into()])),
            Some(Call::Select(3))
        );
        assert_eq!(
            parse(&call("ItemSelect", vec![num(0), num(30), true.into()])),
            Some(Call::Select(0))
        );
        assert_eq!(
            parse(&call("GetRawDealWarningString", vec![num(400)])),
            Some(Call::RawDeal(400))
        );
        assert_eq!(parse(&call("ItemDrop", vec![num(3)])), Some(Call::Drop(3)));
        // A count that is not one is one.
        assert_eq!(parse(&call("ItemDrop", vec![])), Some(Call::Drop(1)));
        assert_eq!(
            parse(&call("ItemTransfer", vec![num(2), true.into()])),
            Some(Call::Transfer(2, true))
        );
        assert_eq!(
            parse(&call("ItemTransfer", vec![num(1), false.into()])),
            Some(Call::Transfer(1, false))
        );
        assert_eq!(parse(&call("TakeAllItems", vec![])), Some(Call::TakeAll));
        assert_eq!(parse(&call("CloseMenu", vec![])), Some(Call::Close));
        assert_eq!(
            parse(&call("UpdateItem3D", vec![true.into()])),
            Some(Call::Model(true))
        );
        assert_eq!(
            parse(&call("UpdateItem3D", vec![false.into()])),
            Some(Call::Model(false))
        );
        assert_eq!(parse(&call("PlaySound", vec![])), None);
    }

    #[test]
    fn printf_fills_its_arguments_in_order() {
        let args = ["400".to_string(), "5".to_string()];
        assert_eq!(
            printf(
                "Transaction value: %d gold.\r\nVendor only has %d gold.",
                &args
            ),
            "Transaction value: 400 gold.\r\nVendor only has 5 gold."
        );
        assert_eq!(printf("%s at 100%% %i %d", &args), "400 at 100% 5 %d");
        assert_eq!(printf("50% off %", &[]), "50% off %");
    }

    #[test]
    fn categories_cover_every_kind_and_container_items_sit_apart() {
        use ItemKind::*;
        for k in [
            Weapon, Apparel, Potion, Poison, Scroll, Food, Ingredient, Book, Key, Misc, SoulGem,
            Ammo, Light,
        ] {
            assert_ne!(k.category() & cat::ALL, 0, "{k:?}");
            assert_eq!(k.category() & cat::FAVORITES, 0);
            assert_eq!(
                (k.category() << CONTAINER_SHIFT) & (cat::ALL | cat::FAVORITES),
                0
            );
        }
    }
}
