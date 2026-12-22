//! The crafting menu (`interface/craftingmenu.swf`): the forge, the
//! grindstone and the workbench, the alchemy lab and the arcane
//! enchanter all run this one movie.
//!
//! The movie's root clip is `Menu`, a `CraftingMenu` (the class and its
//! members are the movie's own). It has a
//! labelled frame per bench (`ConstructibleObject`, `Smithing`,
//! `EnchantConstruct`, `EnchantDestruct`, `Alchemy`); the layout is the
//! same on each, and the game picks the frame for the bench.
//!
//! It holds the components the item menus import: the category and
//! item lists (`InventoryLists`), the item card (`ItemInfo`) and the
//! bottom bar (`BottomBarInfo`). What the game does with it:
//!
//! - `Initialize()` once (it finds its parts and listens to them), then
//!   `SetPlatform(0, false)` (keyboard and mouse);
//! - the categories through the lists' `SetCategoriesList(text, flag,
//!   dontHide, …)`, the items into the item list's entries, then
//!   `UpdateItemList(true)`. With `SetPartitionedFilterMode(true)` (the
//!   alchemy lab) an item's `filterFlag` holds up to four category
//!   numbers, a byte each, and a category's flag is its number (all
//!   bits for "all"); otherwise the flags are bits, as in the item menus;
//! - the item card through its `itemInfo`, and the line under it
//!   (`UpdateIngredients(title, [{Name, RequiredCount, PlayerCount}],
//!   showPlayerCount)`): what a recipe takes, greyed where the player
//!   has too few. The movie sets the line's `textAutoSize` to "shrink",
//!   which a Flash player ignores, so the host shrinks the font to fit
//!   ([`Menu::fit_text`]);
//! - `ButtonText` (select, exit, aux, craft) and `bCanCraft`: the bottom
//!   bar's buttons (`UpdateButtonText` hides the craft button when
//!   crafting is not possible, and select when no item is shown);
//! - the bar's skill meter: `BottomBarInfo.UpdateCraftingInfo(name,
//!   level, percent)`;
//! - the title above the categories: `MenuName` is the lists'
//!   `CategoryLabel` clip, whose text is its `textField`'s.
//!
//! What the movie sends through `GameDelegate.call`: `SetSelectedItem(i)`
//! when the highlighted item changes, `ChooseItem(i)` when one is chosen
//! (Enter or a click in the item list), `SetSelectedCategory(i)`,
//! `CraftButtonPress` (the craft button, when `bCanCraft`),
//! `AuxButtonPress`, `ShowItem3D(shown)`, `StartMouseRotation` and
//! `StopMouseRotation`, and `CloseMenu` (the exit button or the area
//! left of the lists).
//!
//! Keys go to the movie (its lists and focus), but Tab and Escape leave,
//! E chooses (Enter), R presses the craft button and F the aux button.
//!
//! # The slider and the name
//!
//! Enchanting a weapon asks for the strength of its effects, then for the
//! item's name, both on the item card ([`Sub`]):
//!
//! - [`CraftingMenu::show_slider`] calls the movie's `ShowSlider(max, min,
//!   current, snap)`, which shows the card's slider and gives it the
//!   focus (left and right move it, Enter keeps the value, Tab leaves it).
//!   Each change calls the game back with `CalculateCharge(value)`
//!   ([`CraftingEvent::SliderChanged`]); the movie's own answer callback,
//!   `SetChargeValues`, is not in the movie, so the game answers by
//!   showing the card again ([`CraftingMenu::show_result`] with
//!   [`CardExtra::EnchantingSlider`]: `sliderShown`, `usedCharge`,
//!   `totalCharges` and the effects' text). `SliderClose(kept, value)`
//!   ends it ([`CraftingEvent::SliderClosed`]).
//! - [`CraftingMenu::edit_name`] calls `EditItemName(text, maxChars)`: the
//!   card's name becomes an input field in focus. Characters reach it as
//!   text ([`CraftingMenu::text_input`]), Backspace, Delete and the arrows
//!   as keys; Enter ends it with `EndItemRename(use, name)` and Tab (or
//!   Escape) without ([`CraftingEvent::Named`]).
//!
//! While either is up every key but E (Enter) and Escape (Tab) goes to
//! the movie, and leaving the menu is its own business.
//!
//! The movie listens to no `messageConfirm` (its `ConfirmMessage` frame
//! has no one to answer to), so the game asks its confirmations through
//! the message box. [`CraftingMenu::set_confirm_leave`] makes Tab, Escape
//! and the exit button ask ([`CraftingEvent::Leave`]) instead of leaving.
//!
//! # Sources
//!
//! `interface/craftingmenu.swf` of the game's data. The names, the
//! order of the arguments and what the movie listens to come from its
//! compiled ActionScript, and from the running movie. It was compared
//! with this module (docs/clean-room.md, "The interface movies");
//! nothing of the movie's code is here.

use crate::item_menu::{ItemCard, ItemKind, card_info, num, obj};
use crate::menu::{Menu, UiCall, UiKey, UiMouse, Value};

const ROOT: &str = "_root.Menu";
const LISTS: &str = "_root.Menu.InventoryLists";
const ITEMS: &str = "_root.Menu.InventoryLists.ItemsListHolder.List_mc";

/// The movie's path.
pub const PATH: &str = "interface/craftingmenu.swf";

/// The most characters of a name taken from the movie.
const MAX_NAME_ARG: usize = 1024;

/// The category flag that shows every item in the partitioned mode.
pub const ALL_PARTITIONS: u32 = u32::MAX;

/// Which bench the menu is for (the movie's frame).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CraftingKind {
    /// Forge, tanning rack, smelter, cooking pot.
    Construct,
    /// Grindstone and workbench: improving.
    Smithing,
    /// The arcane enchanter.
    Enchanting,
    Alchemy,
}

impl CraftingKind {
    /// The movie's frame label.
    pub fn frame(self) -> &'static str {
        match self {
            CraftingKind::Construct => "ConstructibleObject",
            CraftingKind::Smithing => "Smithing",
            CraftingKind::Enchanting => "EnchantConstruct",
            CraftingKind::Alchemy => "Alchemy",
        }
    }
}

/// One line of the category list.
#[derive(Debug, Clone, PartialEq)]
pub struct CraftingCategory {
    pub text: String,
    /// The bits an item's filter must share with it, or (partitioned)
    /// its number.
    pub flag: u32,
}

/// One part a recipe takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Requirement {
    pub name: String,
    pub needed: u32,
    /// How many the player has.
    pub have: u32,
}

/// One line of the item list, with what the card shows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct CraftingItem {
    /// The game's id for it, given back in [`CraftingEvent`]s.
    pub id: u64,
    pub name: String,
    pub count: u32,
    pub kind: ItemKind,
    /// Its categories (see the module docs).
    pub filter: u32,
    /// Shown greyed when false (the player cannot make or improve it).
    pub enabled: bool,
    /// Chosen (alchemy's and enchanting's picks): the list's check mark.
    pub chosen: bool,
    pub card: ItemCard,
    /// What making or improving it takes, shown under the card.
    pub requirements: Vec<Requirement>,
    /// What else the card shows.
    pub extra: CardExtra,
}

/// What a card shows past the item's kind.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum CardExtra {
    #[default]
    None,
    /// An ingredient's card (`ICT_INGREDIENT`): its effects, the known
    /// ones named and the others empty, of `count` (the rest
    /// "UNKNOWN").
    Ingredient { effects: Vec<String>, count: u32 },
    /// The enchanter's card (`ICT_CRAFT_ENCHANTING`): an item's (with
    /// damage or armor), a soul gem's (with its soul's name) or an
    /// enchantment's; `effects` is the card's effects text.
    Enchanting { soul: Option<String> },
    /// The enchanter's card while the strength slider is up: the item's
    /// effects at the strength chosen, the share of the gem's charge a
    /// hit uses (a meter, 0 to 100) and how many hits the gem holds.
    EnchantingSlider { used_percent: f32, charges: u32 },
}

/// What the menu shows on opening.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CraftingView {
    /// Above the category list ("Smithing").
    pub title: String,
    /// Top right ("Select items to craft").
    pub description: String,
    pub categories: Vec<CraftingCategory>,
    /// Categories by number, an item in up to four (alchemy's effects).
    pub partitioned: bool,
    pub items: Vec<CraftingItem>,
    /// The bottom bar's texts: select, exit, aux, craft ("" hides one).
    pub buttons: [String; 4],
    /// The craft button shows.
    pub can_craft: bool,
    /// The title of the requirements line ("Requirements").
    pub requirements_title: String,
    /// The bottom bar's skill: its name, level and the percent of the
    /// way to the next.
    pub skill: Option<(String, u32, f32)>,
}

/// What the player is doing on the item card, over the lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sub {
    #[default]
    None,
    /// The strength slider of a weapon's enchantment.
    Slider,
    /// Typing the name of the item being made.
    Name,
}

/// What the player did in the crafting menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CraftingEvent {
    /// The highlighted item changed (None: none is).
    Highlight { id: Option<u64> },
    /// The item was chosen (Enter, E or a click).
    Choose { id: u64 },
    /// The craft button (R).
    Craft,
    /// The aux button (F).
    Aux,
    /// The menu closed.
    Closed,
    /// The slider moved to `value` (the movie's `CalculateCharge`; also
    /// once when it opens).
    SliderChanged { value: u32 },
    /// The slider closed: `kept` (Enter) or left (Tab) at `value`.
    SliderClosed { kept: bool, value: u32 },
    /// The name box closed: with the name typed (Enter), or None (Tab).
    Named { name: Option<String> },
    /// The player asked to leave, and the menu was told to ask first
    /// ([`CraftingMenu::set_confirm_leave`]); it is still open.
    Leave,
}

/// The crafting menu.
pub struct CraftingMenu {
    menu: Menu,
    kind: CraftingKind,
    open: bool,
    initialized: bool,
    view: CraftingView,
    /// Shown on the card in place of the highlighted item's (a potion
    /// or an enchantment to be made).
    result: Option<CraftingItem>,
    highlighted: Option<u64>,
    events: Vec<CraftingEvent>,
    drawn: Option<std::time::Instant>,
    sub: Sub,
    confirm_leave: bool,
    /// The slider's value as the movie last said (its own `SliderClose`
    /// leaves it out).
    slider_value: u32,
}

impl CraftingMenu {
    pub fn new(menu: Menu) -> CraftingMenu {
        CraftingMenu {
            menu,
            kind: CraftingKind::Construct,
            open: false,
            initialized: false,
            view: CraftingView::default(),
            result: None,
            highlighted: None,
            events: Vec::new(),
            drawn: None,
            sub: Sub::None,
            confirm_leave: false,
            slider_value: 0,
        }
    }

    /// Runs on `menu` instead (another movie of the same menu); an open
    /// menu opens again on it for the same bench, with its items and the
    /// card's result. Returns the old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
        // The new movie has no slider or name box up: what was asked of
        // them is answered as left.
        self.end_sub();
        if self.open {
            let result = self.result.take();
            let view = std::mem::take(&mut self.view);
            self.open(self.kind, view);
            if result.is_some() {
                self.show_result(result);
            }
        }
        old
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    pub fn kind(&self) -> CraftingKind {
        self.kind
    }

    /// Whether the menu is up (it takes the keyboard and mouse).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The items shown.
    pub fn items(&self) -> &[CraftingItem] {
        &self.view.items
    }

    /// Opens the menu for a `kind` bench on `view`.
    pub fn open(&mut self, kind: CraftingKind, view: CraftingView) {
        self.kind = kind;
        self.menu.invoke(
            &format!("{ROOT}.gotoAndStop"),
            &[Value::String(kind.frame().into())],
        );
        if !self.initialized {
            self.menu.invoke(&format!("{ROOT}.Initialize"), &[]);
            self.menu
                .invoke(&format!("{ROOT}.SetPlatform"), &[num(0), false.into()]);
            self.initialized = true;
        }
        self.menu.set(&format!("{ROOT}._visible"), true.into());
        self.open = true;
        self.drawn = None;
        self.result = None;
        self.highlighted = None;
        self.sub = Sub::None;
        self.confirm_leave = false;
        // `MenuName` is the lists' `CategoryLabel` clip; its text is in
        // its `textField`.
        self.menu.set(
            &format!("{ROOT}.MenuName.textField.text"),
            Value::String(view.title.clone()),
        );
        self.menu.set(
            &format!("{ROOT}.MenuDescription.text"),
            Value::String(view.description.clone()),
        );
        // No card nor requirements before an item is highlighted (not the
        // movie's placeholder, "Additional Description").
        self.menu
            .set(&format!("{ROOT}.AdditionalDescription.text"), "".into());
        self.menu.invoke(
            &format!("{ROOT}.SetPartitionedFilterMode"),
            &[view.partitioned.into()],
        );
        self.send_categories(&view.categories);
        self.view = view;
        self.send_items(true);
        // Back to the category list, the first category.
        self.menu
            .invoke(&format!("{LISTS}.ShowCategoriesList"), &[false.into()]);
        self.menu.invoke(
            &format!("{LISTS}.CategoriesList.__set__selectedIndex"),
            &[num(0)],
        );
        self.send_buttons();
        self.send_skill();
        self.handle_calls();
    }

    /// Shows `view`'s items, buttons and craft state again after a
    /// change (what was made, chosen or used up), keeping the lists'
    /// places.
    pub fn update_view(&mut self, view: CraftingView) {
        if !self.open {
            self.view = view;
            return;
        }
        if view.categories != self.view.categories {
            // Categories came or went (an effect learned, a material
            // used up): the movie keeps the one selected, by its text.
            self.menu.invoke(&format!("{ROOT}.PreRebuildList"), &[]);
            self.send_categories(&view.categories);
            self.view = view;
            self.send_items(true);
            self.menu
                .invoke(&format!("{ROOT}.PostRebuildList"), &[true.into()]);
        } else {
            self.view = view;
            self.send_items(false);
        }
        self.send_buttons();
        self.send_skill();
        self.refresh_card();
        self.handle_calls();
    }

    fn send_categories(&mut self, categories: &[CraftingCategory]) {
        let mut args = Vec::new();
        for c in categories {
            args.push(Value::String(c.text.clone()));
            args.push(num(c.flag));
            args.push(true.into());
        }
        self.menu
            .invoke(&format!("{LISTS}.SetCategoriesList"), &args);
    }

    fn send_items(&mut self, rebuild: bool) {
        let entries: Vec<Value> = self
            .view
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                obj(vec![
                    ("text", Value::String(it.name.clone())),
                    ("count", num(it.count)),
                    ("equipState", num(u8::from(it.chosen))),
                    ("filterFlag", num(it.filter)),
                    ("enabled", it.enabled.into()),
                    ("skyforgeIndex", num(i as u32)),
                ])
            })
            .collect();
        self.menu.invoke(
            &format!("{ITEMS}.EntriesA.splice"),
            &[num(0), num(1_000_000)],
        );
        if !entries.is_empty() {
            self.menu
                .invoke(&format!("{ITEMS}.EntriesA.push"), &entries);
        }
        if rebuild {
            self.menu
                .invoke(&format!("{ROOT}.UpdateItemList"), &[true.into()]);
        } else {
            self.menu.invoke(&format!("{ITEMS}.UpdateList"), &[]);
        }
    }

    fn send_skill(&mut self) {
        if let Some((name, level, percent)) = &self.view.skill {
            let args = [Value::String(name.clone()), num(*level), num(*percent)];
            self.menu
                .invoke(&format!("{ROOT}.BottomBarInfo.UpdateCraftingInfo"), &args);
        }
    }

    fn send_buttons(&mut self) {
        let texts: Vec<Value> = self
            .view
            .buttons
            .iter()
            .map(|t| Value::String(t.clone()))
            .collect();
        self.menu
            .set(&format!("{ROOT}.ButtonText"), Value::List(texts));
        // The setter updates the buttons.
        self.menu.invoke(
            &format!("{ROOT}.__set__bCanCraft"),
            &[self.view.can_craft.into()],
        );
    }

    /// Shows `item` on the card in place of the highlighted item (what
    /// the picks make), or the highlighted item again (None).
    pub fn show_result(&mut self, item: Option<CraftingItem>) {
        self.result = item;
        if self.open {
            self.refresh_card();
        }
    }

    /// The index (into [`CraftingMenu::items`]) of the highlighted item.
    pub fn selected(&mut self) -> Option<usize> {
        match self
            .menu
            .get(&format!("{ITEMS}.selectedEntry.skyforgeIndex"))
        {
            Value::Number(n) if n >= 0.0 && (n as usize) < self.view.items.len() => {
                Some(n as usize)
            }
            _ => None,
        }
    }

    /// Whether the item list (not the categories) has the focus.
    pub fn in_items(&mut self) -> bool {
        // InventoryLists.TWO_PANELS (2): the item list is out.
        matches!(
            self.menu.invoke(&format!("{LISTS}.__get__currentState"), &[]),
            Value::Number(n) if n == 2.0
        )
    }

    fn refresh_card(&mut self) {
        // The name being typed is the card's name field: not written over.
        if self.sub == Sub::Name {
            return;
        }
        let selected = self.selected();
        let shown = self
            .result
            .clone()
            .or_else(|| selected.map(|i| self.view.items[i].clone()));
        let Some(it) = shown else {
            self.menu
                .invoke(&format!("{ROOT}.FadeInfoCard"), &[true.into()]);
            self.menu
                .set(&format!("{ROOT}.AdditionalDescription.text"), "".into());
            return;
        };
        let mut card = card_info(it.kind, &it.name, it.count, &it.card, false, false);
        if let Value::Object(fields) = &mut card {
            extra_fields(&it.extra, fields);
        }
        self.menu.set(&format!("{ROOT}.ItemInfo.itemInfo"), card);
        self.menu
            .invoke(&format!("{ROOT}.FadeInfoCard"), &[false.into()]);
        let parts: Vec<Value> = it
            .requirements
            .iter()
            .map(|r| {
                obj(vec![
                    ("Name", Value::String(r.name.clone())),
                    ("RequiredCount", num(r.needed)),
                    ("PlayerCount", num(r.have)),
                ])
            })
            .collect();
        if parts.is_empty() {
            self.menu
                .set(&format!("{ROOT}.AdditionalDescription.text"), "".into());
        } else {
            let title = Value::String(self.view.requirements_title.clone());
            self.menu.invoke(
                &format!("{ROOT}.UpdateIngredients"),
                &[title, Value::List(parts), true.into()],
            );
            // `Initialize` sets the line's `textAutoSize` to "shrink":
            // a long list of parts gets a smaller font, not cut off.
            self.menu.fit_text(&format!("{ROOT}.AdditionalDescription"));
        }
    }

    /// Leaves the menu.
    pub fn close(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.result = None;
        self.sub = Sub::None;
        self.menu.set(&format!("{ROOT}._visible"), false.into());
        self.events.push(CraftingEvent::Closed);
    }

    /// The player asks to leave: the menu closes, or (with
    /// [`CraftingMenu::set_confirm_leave`]) tells the game and stays.
    fn leave(&mut self) {
        if self.confirm_leave {
            self.events.push(CraftingEvent::Leave);
        } else {
            self.close();
        }
    }

    /// Whether leaving asks the game first ([`CraftingEvent::Leave`]) (the
    /// confirmation of leaving with picks made).
    pub fn set_confirm_leave(&mut self, ask: bool) {
        self.confirm_leave = ask;
    }

    /// What the player is doing on the card.
    pub fn sub(&self) -> Sub {
        self.sub
    }

    /// Whether typed characters go to a text field ([`CraftingMenu::text_input`]).
    pub fn wants_text(&self) -> bool {
        self.open && self.sub == Sub::Name
    }

    /// A typed character, for the name box.
    pub fn text_input(&mut self, c: char) {
        if self.wants_text() {
            self.menu.text_input(c);
            self.handle_calls();
        }
    }

    /// Shows the strength slider on the card, from `min` to `max` at
    /// `current` (whole steps). The item card should be up (the game's
    /// [`CraftingMenu::show_result`]).
    pub fn show_slider(&mut self, min: u32, max: u32, current: u32) {
        if !self.open || self.sub != Sub::None {
            return;
        }
        let max = max.max(min);
        self.sub = Sub::Slider;
        self.slider_value = current.clamp(min, max);
        self.menu.invoke(
            &format!("{ROOT}.ShowSlider"),
            &[num(max), num(min), num(current.clamp(min, max)), num(1)],
        );
        self.handle_calls();
    }

    /// Makes the card's name a box to type in, at `text`, up to
    /// `max_chars` characters.
    pub fn edit_name(&mut self, text: &str, max_chars: u32) {
        if !self.open || self.sub != Sub::None {
            return;
        }
        self.sub = Sub::Name;
        self.menu.invoke(
            &format!("{ROOT}.EditItemName"),
            &[Value::String(text.into()), num(max_chars)],
        );
        self.handle_calls();
    }

    /// Whatever the player was doing on the card ends, left (the movie
    /// went away under it).
    fn end_sub(&mut self) {
        match std::mem::take(&mut self.sub) {
            Sub::None => {}
            Sub::Slider => self.events.push(CraftingEvent::SliderClosed {
                kept: false,
                value: 0,
            }),
            Sub::Name => self.events.push(CraftingEvent::Named { name: None }),
        }
    }

    /// Runs the movie and handles its calls; call once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if !self.open {
            return;
        }
        self.menu.advance(dt);
        self.handle_calls();
    }

    fn handle_calls(&mut self) {
        for c in self.menu.take_calls() {
            match parse(&c) {
                Some(Call::Highlight) => {
                    let id = self.selected().map(|i| self.view.items[i].id);
                    if id != self.highlighted {
                        self.highlighted = id;
                        self.events.push(CraftingEvent::Highlight { id });
                    }
                    self.refresh_card();
                }
                Some(Call::Choose) => {
                    if let Some(i) = self.selected() {
                        let id = self.view.items[i].id;
                        self.events.push(CraftingEvent::Choose { id });
                    }
                }
                Some(Call::Craft) => self.events.push(CraftingEvent::Craft),
                Some(Call::Aux) => self.events.push(CraftingEvent::Aux),
                Some(Call::Close) => self.leave(),
                Some(Call::Slider(value)) => {
                    if self.sub == Sub::Slider {
                        self.slider_value = value;
                        self.events.push(CraftingEvent::SliderChanged { value });
                    }
                }
                Some(Call::SliderClose { kept, value }) => {
                    if self.sub == Sub::Slider {
                        self.sub = Sub::None;
                        // The movie's `SliderClose` carries the value of
                        // the card's event, which has none: the last the
                        // slider reported is it.
                        let value = value.unwrap_or(self.slider_value);
                        self.events
                            .push(CraftingEvent::SliderClosed { kept, value });
                    }
                }
                Some(Call::Rename { kept, name }) if self.sub == Sub::Name => {
                    self.sub = Sub::None;
                    self.events.push(CraftingEvent::Named {
                        name: kept.then_some(name),
                    });
                }
                Some(Call::Rename { .. }) => {}
                None => {}
            }
        }
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<CraftingEvent> {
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

    /// A key while the menu is open (see the module docs).
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open {
            return;
        }
        match (self.sub, key) {
            // The slider: E keeps, Escape leaves it as Tab does.
            (Sub::Slider, UiKey::Escape) => self.menu.key(UiKey::Tab, down),
            (Sub::Slider, UiKey::Letter('e')) => self.menu.key(UiKey::Enter, down),
            (Sub::Slider, UiKey::Letter(_)) => {}
            (Sub::Slider, k) => self.menu.key(k, down),
            // The name: letters come as text, not as keys.
            (Sub::Name, UiKey::Escape) => self.menu.key(UiKey::Tab, down),
            (Sub::Name, UiKey::Letter(_) | UiKey::Space) => {}
            (Sub::Name, k) => self.menu.key(k, down),
            (Sub::None, k) => self.plain_key(k, down),
        }
        self.handle_calls();
    }

    fn plain_key(&mut self, key: UiKey, down: bool) {
        match key {
            UiKey::Tab | UiKey::Escape => {
                if down {
                    self.leave();
                }
            }
            UiKey::Letter('e') => self.menu.key(UiKey::Enter, down),
            UiKey::Letter('r') => {
                if down {
                    self.menu.invoke(&format!("{ROOT}.onCraftButtonPress"), &[]);
                }
            }
            UiKey::Letter('f') => {
                if down && !self.view.buttons[2].is_empty() {
                    self.menu.invoke(&format!("{ROOT}.onAuxButtonPress"), &[]);
                }
            }
            _ => self.menu.key(key, down),
        }
    }

    pub fn mouse(&mut self, m: UiMouse) {
        if self.open {
            self.menu.mouse(m);
            self.handle_calls();
        }
    }
}

/// The card's fields for `extra` (the movie's `ItemCard` names).
fn extra_fields(extra: &CardExtra, fields: &mut std::collections::BTreeMap<String, Value>) {
    match extra {
        CardExtra::None => {}
        CardExtra::Ingredient { effects, count } => {
            for (i, e) in effects.iter().enumerate().take(4) {
                fields.insert(format!("itemEffect{i}"), Value::String(e.clone()));
            }
            fields.insert("numItemEffects".into(), num(*count));
        }
        CardExtra::Enchanting { soul } => {
            // `ICT_CRAFT_ENCHANTING`.
            fields.insert("type".into(), num(15));
            if let Some(s) = soul {
                fields.insert("soulLVL".into(), Value::String(s.clone()));
            }
        }
        CardExtra::EnchantingSlider {
            used_percent,
            charges,
        } => {
            fields.insert("type".into(), num(15));
            fields.insert("sliderShown".into(), true.into());
            fields.insert(
                "usedCharge".into(),
                Value::Number(f64::from(used_percent.clamp(0.0, 100.0))),
            );
            fields.insert("totalCharges".into(), num(*charges));
        }
    }
}

#[derive(Debug, PartialEq)]
enum Call {
    Highlight,
    Choose,
    Craft,
    Aux,
    Close,
    Slider(u32),
    SliderClose { kept: bool, value: Option<u32> },
    Rename { kept: bool, name: String },
}

/// What a `GameDelegate` call means (`GameDelegate.call` sends the name,
/// a request id, then the arguments).
fn parse(call: &UiCall) -> Option<Call> {
    match call.name.as_str() {
        "SetSelectedItem" | "SetSelectedCategory" => Some(Call::Highlight),
        "ChooseItem" | "CraftSelectedItem" => Some(Call::Choose),
        "CraftButtonPress" => Some(Call::Craft),
        "AuxButtonPress" => Some(Call::Aux),
        "CloseMenu" => Some(Call::Close),
        // (name, request id, value)
        "CalculateCharge" => Some(Call::Slider(count(call.args.get(1)))),
        // (name, request id, kept, value)
        "SliderClose" => Some(Call::SliderClose {
            kept: matches!(call.args.get(1), Some(Value::Bool(true))),
            value: match call.args.get(2) {
                Some(Value::Number(_)) => Some(count(call.args.get(2))),
                _ => None,
            },
        }),
        // (name, request id, use the new name, the name)
        "EndItemRename" => Some(Call::Rename {
            kept: matches!(call.args.get(1), Some(Value::Bool(true))),
            name: match call.args.get(2) {
                Some(Value::String(s)) => s.chars().take(MAX_NAME_ARG).collect(),
                _ => String::new(),
            },
        }),
        _ => None,
    }
}

/// A whole count from a number the movie sent (0 for anything else).
fn count(v: Option<&Value>) -> u32 {
    match v {
        Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => *n as u32,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str) -> UiCall {
        UiCall {
            name: name.into(),
            args: vec![num(1), num(0)],
        }
    }

    #[test]
    fn movie_calls_map_to_requests() {
        assert_eq!(parse(&call("SetSelectedItem")), Some(Call::Highlight));
        assert_eq!(parse(&call("SetSelectedCategory")), Some(Call::Highlight));
        assert_eq!(parse(&call("ChooseItem")), Some(Call::Choose));
        assert_eq!(parse(&call("CraftSelectedItem")), Some(Call::Choose));
        assert_eq!(parse(&call("CraftButtonPress")), Some(Call::Craft));
        assert_eq!(parse(&call("AuxButtonPress")), Some(Call::Aux));
        assert_eq!(parse(&call("CloseMenu")), Some(Call::Close));
        assert_eq!(parse(&call("ShowItem3D")), None);
    }

    fn with(name: &str, args: Vec<Value>) -> UiCall {
        let mut all = vec![num(7)];
        all.extend(args);
        UiCall {
            name: name.into(),
            args: all,
        }
    }

    /// `GameDelegate.call` sends (name, request id, args...): the slider's
    /// value, whether it was kept, and the name typed come after the id.
    #[test]
    fn the_sliders_and_the_names_calls_carry_their_values() {
        assert_eq!(
            parse(&with("CalculateCharge", vec![num(12)])),
            Some(Call::Slider(12))
        );
        // Not a count: nothing, not a panic or a wrap.
        assert_eq!(
            parse(&with("CalculateCharge", vec![num(-4)])),
            Some(Call::Slider(0))
        );
        assert_eq!(
            parse(&with("CalculateCharge", vec![Value::Undefined])),
            Some(Call::Slider(0))
        );
        assert_eq!(
            parse(&with("SliderClose", vec![true.into(), num(9)])),
            Some(Call::SliderClose {
                kept: true,
                value: Some(9)
            })
        );
        // The card's event has no value: the menu's last is used.
        assert_eq!(
            parse(&with("SliderClose", vec![false.into(), Value::Undefined])),
            Some(Call::SliderClose {
                kept: false,
                value: None
            })
        );
        assert_eq!(
            parse(&with(
                "EndItemRename",
                vec![true.into(), Value::String("Flame Blade".into())]
            )),
            Some(Call::Rename {
                kept: true,
                name: "Flame Blade".into()
            })
        );
        assert_eq!(
            parse(&with("EndItemRename", vec![false.into(), "".into()])),
            Some(Call::Rename {
                kept: false,
                name: String::new()
            })
        );
        // A name past the limit is cut where it is taken.
        let long = "x".repeat(MAX_NAME_ARG + 50);
        let Some(Call::Rename { name, .. }) = parse(&with(
            "EndItemRename",
            vec![true.into(), Value::String(long)],
        )) else {
            panic!("a rename");
        };
        assert_eq!(name.chars().count(), MAX_NAME_ARG);
    }

    #[test]
    fn the_slider_card_carries_the_charge_fields() {
        let mut fields = std::collections::BTreeMap::new();
        extra_fields(
            &CardExtra::EnchantingSlider {
                used_percent: 140.0,
                charges: 31,
            },
            &mut fields,
        );
        assert_eq!(fields["type"], num(15));
        assert_eq!(fields["sliderShown"], Value::Bool(true));
        assert_eq!(fields["totalCharges"], num(31));
        // A meter past its end is held to it.
        assert_eq!(fields["usedCharge"], Value::Number(100.0));
    }

    #[test]
    fn each_bench_has_its_frame() {
        assert_eq!(CraftingKind::Construct.frame(), "ConstructibleObject");
        assert_eq!(CraftingKind::Smithing.frame(), "Smithing");
        assert_eq!(CraftingKind::Enchanting.frame(), "EnchantConstruct");
        assert_eq!(CraftingKind::Alchemy.frame(), "Alchemy");
    }
}
