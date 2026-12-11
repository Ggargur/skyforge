//! The crafting menu (`interface/craftingmenu.swf`): the forge, the
//! grindstone and the workbench, the alchemy lab and the arcane
//! enchanter all run this one movie.
//!
//! The movie's root clip is `Menu`, a `CraftingMenu` (the class and its
//! members are the movie's own, read from the data file). It has a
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

use crate::item_menu::{ItemCard, ItemKind, card_info, num, obj};
use crate::menu::{Menu, UiCall, UiKey, UiMouse, Value};

const ROOT: &str = "_root.Menu";
const LISTS: &str = "_root.Menu.InventoryLists";
const ITEMS: &str = "_root.Menu.InventoryLists.ItemsListHolder.List_mc";

/// The movie's path.
pub const PATH: &str = "interface/craftingmenu.swf";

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

/// What the player did in the crafting menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
        }
    }

    /// Runs on `menu` instead (another movie of the same menu); an open
    /// menu opens again on it for the same bench, with its items and the
    /// card's result. Returns the old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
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
        self.menu.set(&format!("{ROOT}._visible"), false.into());
        self.events.push(CraftingEvent::Closed);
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
                Some(Call::Close) => self.close(),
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
        match key {
            UiKey::Tab | UiKey::Escape => {
                if down {
                    self.close();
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
        self.handle_calls();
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
    }
}

#[derive(Debug, PartialEq)]
enum Call {
    Highlight,
    Choose,
    Craft,
    Aux,
    Close,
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
        _ => None,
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

    #[test]
    fn each_bench_has_its_frame() {
        assert_eq!(CraftingKind::Construct.frame(), "ConstructibleObject");
        assert_eq!(CraftingKind::Smithing.frame(), "Smithing");
        assert_eq!(CraftingKind::Enchanting.frame(), "EnchantConstruct");
        assert_eq!(CraftingKind::Alchemy.frame(), "Alchemy");
    }
}
