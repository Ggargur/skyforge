//! The player's side of items in a running game: picking up what it
//! activates, the container menu on a chest or a body, the inventory
//! menu, the barter menu with a vendor, what the HUD says of items, and
//! carry weight ([`crate::items`] for the pieces).
//!
//! Nothing here runs per frame but [`ItemsView::update`], which looks at
//! the inventories only when the runtime says one changed (its
//! revision).
//!
//! # Using an item (UESP "Skyrim:Inventory")
//!
//! Weapons, apparel and ammunition are equipped (or taken off); potions
//! and food are drunk or eaten (their effects on the player, one taken);
//! a poison goes on the weapon in hand; an ingredient is eaten (its
//! first effect, and the effects it shows learned:
//! [`sky_runtime::alchemy`]); a book is read ([`crate::books`]: the game
//! opens the book menu on [`ItemsView::take_book_requests`]); a scroll
//! goes to the right hand, to be read like a spell. The magic menu is
//! the same kind of menu over [`crate::magic_menu`]'s lists. A torch is
//! equipped to the left hand or taken out of it.
//!
//! Potions and items made at play are listed by the names crafting
//! gives them, and an improved item with its quality and bonus
//! ([`crate::crafting`]).
//!
//! # Books
//!
//! Activating a book where it lies asks for it to be read there
//! ([`Activated::Reading`]); so does using one in the inventory, or one
//! of the container's in the container menu. The book menu's Take picks
//! it up or takes it from the container ([`ItemsView::take_book`]), a
//! theft when someone owns it. A skill book picked up or taken is read
//! with it (UESP "Skill Books").
//!
//! # Favourites
//!
//! F marks an item or a spell in the inventory and magic menus; Q opens
//! the favourites menu on them ([`crate::favorites`]), where 1 to 8 give
//! one a hotkey that equips or uses it in the world
//! ([`ItemsView::hotkey`]).
//!
//! # Barter ([`sky_runtime::barter`])
//!
//! A vendor's barter line (`ShowBarterMenu`) opens the barter menu over
//! the dialogue: the vendor's chest (restocked when due; its gold is the
//! vendor's purse, not for sale) on one side, the player's items the
//! vendor buys on the other, priced by the runtime. A trade that goes
//! through moves the items and the gold; the lists and purses follow.
//! Skills raised by trading are announced (`sSkillIncreased`).
//!
//! # Pickpocketing ([`sky_runtime::pickpocket`])
//!
//! Activating a living actor while sneaking opens the container menu on
//! it in the NPC mode of `containermenu.swf` (see [`sky_ui::item_menu`]
//! for how that movie was read): the actor's items (what it wears only
//! when a perk lets it go) and the player's, each card with the chance
//! to steal or to place one (all of a stack of gold). Taking or giving
//! is one try at that chance: a success moves the items (taken ones are
//! stolen), a failure closes the menu with `sPickpocketFail` and is a
//! crime ([`ItemsStep::caught`]: the game makes a victim no crime faction
//! answers for attack). An actor that caught the player lately refuses
//! (`<name> has already caught you.`, `sNoPickPocketAgain`).
//! TODO(unverified): that worn items are hidden rather than listed and
//! refused.

use std::collections::BTreeSet;
use std::time::Instant;

use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_render::AlternateTextures;
use sky_runtime::barter::Vendor;
use sky_runtime::books::ReadFrom;
use sky_runtime::magic::{Cast, HAND_LEFT, MagicKind};
use sky_runtime::{DefaultAction, Runtime};
use sky_ui::{
    BarterInfo, EquipMark, ItemKind, ItemMenuEvent, ItemMenuKind, MagicEntry, MenuItem, PlayerInfo,
    UiLayer,
};
use sky_world::World;
use sky_world::items::{ItemSound, ItemType};

use crate::crafting::MadeRecords;
use crate::favorites;
use crate::items::{
    Encumbrance, ItemCatalog, carried_weight, describe_items, gold_of, mark_worn, max_carry_weight,
    menu_items, note_text, player_info, take_from, value_of,
};
use crate::magic_menu::{self, MagicTexts};
use crate::names::Names;

/// What the items need of the game for a step.
pub struct ItemsContext<'a> {
    pub rt: &'a mut Runtime,
    pub world: &'a World<'static>,
    pub names: Option<&'a Names>,
    /// Who sees the player now (asked only when it steals).
    pub witnesses: &'a dyn Fn(&Runtime) -> Vec<GlobalFormId>,
}

/// The actor being pickpocketed and what it wears.
#[derive(Debug, Clone, PartialEq)]
struct Pocket {
    victim: GlobalFormId,
    worn: BTreeSet<GlobalFormId>,
}

/// What activating a reference came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Activated {
    /// Not an item, a container or a body.
    Nothing,
    PickedUp {
        form: GlobalFormId,
        count: u32,
        /// The crime faction and bounty when it was stealing and seen.
        theft: Option<Option<(GlobalFormId, u32)>>,
    },
    /// The container menu opened on it (or would have, without menus).
    Opened,
    /// A plant was harvested; its sound (`SNDR`).
    Harvested { sound: Option<GlobalFormId> },
    /// A book to read where it lies: the game opens the book menu
    /// ([`ItemsView::take_book_requests`]).
    Reading { book: GlobalFormId },
}

/// A book the player asked to read (see [`crate::books`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookRequest {
    pub book: GlobalFormId,
    pub from: ReadFrom,
}

/// What a step changed that the game shows elsewhere.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ItemsStep {
    /// References dropped into the world: to show.
    pub dropped: Vec<GlobalFormId>,
    /// The player was caught pickpocketing this actor: the crime's
    /// faction and bounty, None when no crime faction took it (the
    /// victim attacks).
    pub caught: Option<(GlobalFormId, Option<(GlobalFormId, u32)>)>,
}

/// What the item view draws of an item ([`ItemsView::model`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemModel {
    pub model: String,
    pub alternate: Option<Arc<AlternateTextures>>,
}

/// The player's items as the viewer shows them.
#[derive(Debug, Default)]
pub struct ItemsView {
    pub catalog: ItemCatalog,
    encumbrance: Encumbrance,
    /// The inventory revision last looked at.
    revision: Option<u64>,
    /// The container (or body) the container menu is open on.
    container: Option<GlobalFormId>,
    /// The actor the container menu pickpockets.
    pocket: Option<Pocket>,
    /// The follower the container menu trades with, and the cell it was in.
    trade: Option<(GlobalFormId, Option<GlobalFormId>)>,
    /// The vendor the barter menu is open on, and its name.
    vendor: Option<(Vendor, String)>,
    /// The barter texts, read once.
    texts: Option<BarterTexts>,
    /// The magic menu's texts, read once the names are there.
    magic_texts: Option<MagicTexts>,
    /// How long the last menu took to open.
    pub last_open: Option<std::time::Duration>,
    /// The season the next harvest is in (0 spring to 3 winter), told by
    /// the game before it.
    pub season: usize,
    /// Books asked to be read, for the game to open.
    books: Vec<BookRequest>,
    /// What happened to the player's items, to be heard.
    sounds: Vec<(GlobalFormId, ItemSound)>,
    /// The game setting of what was refused (a quest object's drop), to
    /// be said by the next frame.
    refused: Option<&'static str>,
    /// The record whose model was last asked for, and that model.
    model: Option<(GlobalFormId, Option<ItemModel>)>,
}

/// Item sounds kept until the frame takes them.
const MOST_SOUNDS: usize = 8;

/// The game settings' texts barter shows.
#[derive(Debug, Clone, Default)]
struct BarterTexts {
    /// `sNotEnoughVendorGold`: asked before a sale the vendor cannot pay.
    raw_deal: String,
    /// `sSkillIncreased`: a skill went up.
    skill_increased: String,
    /// `sPickpocketFail`: caught.
    caught: String,
    /// `sNoPickPocketAgain`: after the victim's name.
    caught_already: String,
}

impl ItemsView {
    /// Whether the player carries too much to run.
    pub fn over_encumbered(&self) -> bool {
        self.encumbrance.is_over()
    }

    /// The world model of the item record `base` (a made item's base), as
    /// lying on the ground: armour's is its `MOD2`. Read once while the
    /// same one is asked for. None without a model, as for a potion made
    /// at play, which has no record.
    pub fn model(&mut self, world: &World<'_>, base: GlobalFormId) -> Option<&ItemModel> {
        if self.model.as_ref().is_none_or(|(b, _)| *b != base) {
            let model = world.world_model_of(base).map(|model| {
                let textures = world.instance_alternates(base);
                ItemModel {
                    model,
                    alternate: crate::adapt::alternate_with(textures.as_deref(), None),
                }
            });
            self.model = Some((base, model));
        }
        self.model.as_ref()?.1.as_ref()
    }

    /// The container whose menu is open.
    pub fn container(&self) -> Option<GlobalFormId> {
        self.container
    }

    /// The player activated `target`, whose default action is `action`:
    /// an item is picked up (stolen when someone owns it, the crime
    /// reported to who saw it), a container or a body opens the
    /// container menu. Locked containers stay shut (their action says
    /// so before this).
    pub fn activate(
        &mut self,
        cx: &mut ItemsContext<'_>,
        ui: Option<&mut UiLayer>,
        target: GlobalFormId,
        action: &DefaultAction,
    ) -> Activated {
        let body = cx.rt.is_dead(target);
        match action {
            _ if body => {
                self.open_container(cx, ui, target);
                Activated::Opened
            }
            DefaultAction::Container => {
                self.open_container(cx, ui, target);
                Activated::Opened
            }
            DefaultAction::Read => {
                let Some(book) = cx.rt.base_of(target).filter(|_| !cx.rt.is_held(target)) else {
                    return Activated::Nothing;
                };
                self.books.push(BookRequest {
                    book,
                    from: ReadFrom::World(target),
                });
                Activated::Reading { book }
            }
            DefaultAction::PickUp => self.pick_up(cx, ui, target, cx.rt.player()),
            DefaultAction::Harvest => self.harvest(cx, ui, target),
            _ => Activated::Nothing,
        }
    }

    /// The player harvests the plant `target`: what it gives is said as
    /// what he picks up is, and theft is reported the same way.
    fn harvest(
        &mut self,
        cx: &mut ItemsContext<'_>,
        mut ui: Option<&mut UiLayer>,
        target: GlobalFormId,
    ) -> Activated {
        let me = cx.rt.player();
        let Some(got) = cx.rt.harvest(target, me, self.season) else {
            return Activated::Nothing;
        };
        let mut value = 0.0;
        for &(form, count) in &got.items {
            let item = self.catalog.get(cx.world, cx.names, form);
            let stolen = if got.owner.is_some() { count } else { 0 };
            value += value_of(item.as_deref(), stolen);
            if let Some(ui) = ui.as_deref_mut() {
                let name = item.as_ref().map_or("", |i| i.name.as_str());
                ui.notify(&note_text(name, count, true));
            }
        }
        if let Some(owner) = got.owner {
            let seen = (cx.witnesses)(cx.rt);
            cx.rt.report_theft(owner, value, &seen);
        }
        Activated::Harvested { sound: got.sound }
    }

    /// The player picks `target` up (stolen when someone owns it, the
    /// crime reported to who saw it).
    fn pick_up(
        &mut self,
        cx: &mut ItemsContext<'_>,
        ui: Option<&mut UiLayer>,
        target: GlobalFormId,
        taker: GlobalFormId,
    ) -> Activated {
        let own = taker == cx.rt.player();
        let got = if own {
            cx.rt.pick_up(target, taker)
        } else {
            cx.rt.fetch_item(target, taker)
        };
        let Some(p) = got else {
            return Activated::Nothing;
        };
        let item = self.catalog.get(cx.world, cx.names, p.form);
        let theft = p.owner.map(|owner| {
            let value = value_of(item.as_deref(), p.stolen);
            let seen = (cx.witnesses)(cx.rt);
            cx.rt.report_theft(owner, value, &seen)
        });
        if own {
            self.heard(p.form, ItemSound::PickUp);
            if let Some(ui) = ui {
                let name = item.as_ref().map_or("", |i| i.name.as_str());
                ui.notify(&note_text(name, p.count, true));
            }
            read_skill_book(cx, p.form, ReadFrom::World(target));
        }
        Activated::PickedUp {
            form: p.form,
            count: p.count,
            theft,
        }
    }

    /// A follower picks `target` up on the player's order: theft is the
    /// player's.
    pub fn fetch(
        &mut self,
        cx: &mut ItemsContext<'_>,
        target: GlobalFormId,
        taker: GlobalFormId,
    ) -> bool {
        matches!(
            self.pick_up(cx, None, target, taker),
            Activated::PickedUp { .. }
        )
    }

    /// `act` happened to the player's `form`: to be heard. The same twice
    /// in a frame is once.
    pub(crate) fn heard(&mut self, form: GlobalFormId, act: ItemSound) {
        if self.sounds.len() < MOST_SOUNDS && !self.sounds.contains(&(form, act)) {
            self.sounds.push((form, act));
        }
    }

    /// What is to be heard of the items since the last take.
    pub fn take_sounds(&mut self) -> Vec<(GlobalFormId, ItemSound)> {
        std::mem::take(&mut self.sounds)
    }

    /// Books the player asked to read since the last take.
    pub fn take_book_requests(&mut self) -> Vec<BookRequest> {
        std::mem::take(&mut self.books)
    }

    /// The book menu's Take: the book read where it lies or in a
    /// container goes to the player (stolen when someone owns it).
    /// Whether it was taken.
    pub fn take_book(
        &mut self,
        cx: &mut ItemsContext<'_>,
        ui: Option<&mut UiLayer>,
        request: BookRequest,
    ) -> bool {
        match request.from {
            ReadFrom::Inventory => false,
            ReadFrom::World(r) => {
                let me = cx.rt.player();
                matches!(self.pick_up(cx, ui, r, me), Activated::PickedUp { .. })
            }
            // Taking from a person's pockets is a pickpocket's try, not
            // the book menu's (which is never opened on one).
            ReadFrom::Container(_) if self.pocket.is_some() => false,
            ReadFrom::Container(c) => self.take(cx, c, request.book, 1) > 0,
        }
    }

    /// Opens the inventory menu (I).
    pub fn open_inventory(&mut self, cx: &mut ItemsContext<'_>, ui: &mut UiLayer) {
        if ui.open_item_menu().is_some() {
            return;
        }
        let t = Instant::now();
        let (items, info) = self.lists(cx, None);
        if let Some(m) = ui.item_menu(ItemMenuKind::Inventory) {
            m.open("", &items, &info);
            self.last_open = Some(t.elapsed());
        }
    }

    /// Opens the magic menu (P, or the tween menu's Magic).
    pub fn open_magic(&mut self, cx: &mut ItemsContext<'_>, ui: &mut UiLayer) {
        if ui.open_item_menu().is_some() {
            return;
        }
        let t = Instant::now();
        let (entries, info) = self.magic_lists(cx);
        if let Some(m) = ui.item_menu(ItemMenuKind::Magic) {
            m.open_magic(&entries, &info);
            self.last_open = Some(t.elapsed());
        }
    }

    /// Opens the favourites menu (Q).
    pub fn open_favorites(&mut self, cx: &mut ItemsContext<'_>, ui: &mut UiLayer) {
        if ui.wants_input() {
            return;
        }
        let t = Instant::now();
        let entries = favorites::entries(self, cx.world, cx.names, cx.rt);
        if let Some(m) = ui.item_menu(ItemMenuKind::Favorites) {
            m.open_favorites(&entries);
            self.last_open = Some(t.elapsed());
        }
    }

    /// The hotkey `slot` (from 0) pressed in the world: the favourite on it
    /// is equipped, used or put away. Nothing without one, or when the
    /// player no longer has it.
    pub fn hotkey(&mut self, cx: &mut ItemsContext<'_>, ui: Option<&mut UiLayer>, slot: u8) {
        let Some(form) = cx.rt.hotkey_form(slot) else {
            return;
        };
        if favorites::may_favorite(self, cx, form) && !favorites::activate(self, cx, form, None) {
            let text = self.magic_texts(cx).cant_equip;
            match ui {
                Some(ui) => ui.notify(&text),
                None => eprintln!("notification: {text}"),
            }
        }
    }

    fn magic_texts(&mut self, cx: &ItemsContext<'_>) -> MagicTexts {
        if let Some(t) = &self.magic_texts {
            return t.clone();
        }
        let t = MagicTexts::read(cx.world, cx.names);
        if cx.names.is_some() {
            self.magic_texts = Some(t.clone());
        }
        t
    }

    fn magic_lists(&mut self, cx: &mut ItemsContext<'_>) -> (Vec<MagicEntry>, PlayerInfo) {
        let texts = self.magic_texts(cx);
        let entries = magic_menu::entries(cx.rt, cx.world, cx.names, &texts);
        let info = player_info(&mut self.catalog, cx.world, cx.names, cx.rt);
        (entries, info)
    }

    /// Fills `container` from its record (once) and opens the container
    /// menu on it.
    pub fn open_container(
        &mut self,
        cx: &mut ItemsContext<'_>,
        ui: Option<&mut UiLayer>,
        container: GlobalFormId,
    ) {
        let t = Instant::now();
        cx.rt.fill_inventory(container);
        let me = cx.rt.player();
        let Some(ui) = ui else {
            cx.rt.container_opened(container, me);
            for (form, n) in cx.rt.inventory(container).items {
                eprintln!("container {:08x}: {n} of {:08x}", container.0, form.0);
            }
            return;
        };
        if ui.open_item_menu().is_some() {
            return;
        }
        let title = actor_name(cx, container);
        self.pocket = None;
        self.trade = None;
        let (items, info) = self.lists(cx, Some(container));
        if let Some(m) = ui.item_menu(ItemMenuKind::Container) {
            m.set_npc_mode(false);
            m.open(&title, &items, &info);
            self.container = Some(container);
            self.last_open = Some(t.elapsed());
            cx.rt.container_opened(container, me);
        }
    }

    /// The follower the container menu trades with.
    pub fn trading_with(&self) -> Option<GlobalFormId> {
        self.trade.map(|t| t.0)
    }

    /// Whether taking from `container` is theft: not from the dead, nor
    /// from the follower traded with.
    pub fn steals_from(&self, rt: &mut Runtime, container: GlobalFormId) -> bool {
        let me = rt.player();
        self.trading_with() != Some(container)
            && !rt.is_dead(container)
            && rt.stolen_from(container, me).is_some()
    }

    /// Opens what `Actor.OpenInventory` asked for: a teammate's things to
    /// trade ([`crate::follower_trade`]), anyone else's (forced) as a
    /// container's. TODO(unverified): how the original shows the latter.
    pub fn open_actor_inventory(
        &mut self,
        cx: &mut ItemsContext<'_>,
        ui: Option<&mut UiLayer>,
        actor: GlobalFormId,
    ) -> bool {
        let busy = ui.as_ref().is_some_and(|ui| ui.open_item_menu().is_some());
        if busy || cx.rt.is_dead(actor) || cx.rt.is_disabled(actor) {
            return false;
        }
        if !cx.rt.is_player_teammate(actor) {
            self.open_container(cx, ui, actor);
            return true;
        }
        cx.rt.fill_inventory(actor);
        cx.rt.set_dressed(actor);
        crate::follower_trade::wear(cx.world, cx.rt, actor);
        self.pocket = None;
        self.trade = Some((actor, cx.rt.parent_cell(actor)));
        self.container = Some(actor);
        let Some(ui) = ui else {
            return true;
        };
        let name = actor_name(cx, actor);
        let (items, info) = self.lists(cx, Some(actor));
        let Some(m) = ui.item_menu(ItemMenuKind::Container) else {
            (self.trade, self.container) = (None, None);
            return false;
        };
        m.set_npc_mode(true);
        m.open(&name, &items, &info);
        true
    }

    /// A follower that died, was disabled or dismissed, or left the cell
    /// takes its menu with it.
    fn end_lost_trade(&mut self, cx: &ItemsContext<'_>, ui: Option<&mut UiLayer>) {
        let Some((actor, cell)) = self.trade else {
            return;
        };
        let lost = cx.rt.is_dead(actor)
            || cx.rt.is_disabled(actor)
            || !cx.rt.is_player_teammate(actor)
            || cx.rt.parent_cell(actor) != cell;
        if lost {
            if let Some(m) = ui.and_then(|ui| ui.item_menu(ItemMenuKind::Container)) {
                m.close();
            }
            (self.trade, self.container) = (None, None);
        }
    }

    /// Takes from or gives to the follower: what it refuses is said.
    fn trade(
        &mut self,
        cx: &mut ItemsContext<'_>,
        ui: Option<&mut UiLayer>,
        (form, count): (GlobalFormId, u32),
        giving: bool,
    ) {
        use crate::follower_trade::{Refusal, refuses_give, refuses_take, wear};
        let Some((actor, _)) = self.trade else {
            return;
        };
        let me = cx.rt.player();
        let count = if giving {
            self.may_part(cx, form, count, None)
        } else {
            count
        };
        if count == 0 {
            return;
        }
        let refusal = if giving {
            let it = (form, count);
            refuses_give(cx.world, cx.names, &mut self.catalog, cx.rt, actor, it)
        } else {
            refuses_take(cx.world, cx.rt, actor, form)
        };
        if let Some(refusal) = refusal {
            let setting = match refusal {
                Refusal::TakeOutfit => "sTeammateCantTakeOutfit",
                Refusal::GiveOutfit => "sTeammateCantGiveOutfit",
                Refusal::Overencumbered => "sTeammateOverencumbered",
            };
            let mut text = cx
                .names
                .and_then(|n| n.setting_texts(cx.world, &[setting]).pop().flatten())
                .unwrap_or_default();
            if refusal == Refusal::Overencumbered {
                text = after_name(&actor_name(cx, actor), &format!(" {text}")).unwrap_or_default();
            }
            if text.is_empty() {
                return;
            }
            match ui {
                Some(ui) => ui.notify(&text),
                None => eprintln!("notification: {text}"),
            }
            return;
        }
        if giving {
            if cx.rt.inventory(me).equipped.contains(&form) && cx.rt.item_count(me, form) <= count {
                crate::inventory::unequip(cx.rt, me, form);
            }
            if cx.rt.transfer(me, actor, form, count) > 0 {
                self.heard(form, ItemSound::PutDown);
            }
        } else {
            self.take(cx, actor, form, count);
        }
        wear(cx.world, cx.rt, actor);
    }

    /// The actor the container menu pickpockets.
    pub fn pickpocket_victim(&self) -> Option<GlobalFormId> {
        self.pocket.as_ref().map(|p| p.victim)
    }

    /// Opens the container menu on the living `victim` to pickpocket it
    /// (see the module docs); `worn` is what it wears. False when it
    /// refuses or another item menu is up.
    pub fn open_pickpocket(
        &mut self,
        cx: &mut ItemsContext<'_>,
        ui: Option<&mut UiLayer>,
        victim: GlobalFormId,
        worn: &[GlobalFormId],
    ) -> bool {
        let t = Instant::now();
        let name = actor_name(cx, victim);
        if cx.rt.pickpocket_refused(victim) {
            let again = self.texts(cx).caught_already.clone();
            if let Some(text) = after_name(&name, &again) {
                match ui {
                    Some(ui) => ui.notify(&text),
                    None => eprintln!("notification: {text}"),
                }
            }
            return false;
        }
        cx.rt.fill_inventory(victim);
        let pocket = Pocket {
            victim,
            worn: worn.iter().copied().collect(),
        };
        let Some(ui) = ui else {
            self.pocket = Some(pocket);
            self.container = Some(victim);
            return true;
        };
        if ui.open_item_menu().is_some() {
            return false;
        }
        self.pocket = Some(pocket);
        self.trade = None;
        let (items, info) = self.lists(cx, Some(victim));
        let Some(m) = ui.item_menu(ItemMenuKind::Container) else {
            self.pocket = None;
            return false;
        };
        m.set_npc_mode(true);
        m.open(&name, &items, &info);
        self.container = Some(victim);
        self.last_open = Some(t.elapsed());
        true
    }

    /// A try at the pocket: taking the victim's `form` or placing the
    /// player's.
    fn pickpocket(
        &mut self,
        cx: &mut ItemsContext<'_>,
        ui: Option<&mut UiLayer>,
        form: GlobalFormId,
        count: u32,
        placing: bool,
        step: &mut ItemsStep,
    ) {
        let Some(p) = self.pocket.clone() else {
            return;
        };
        let me = cx.rt.player();
        // An equipped item placed stays equipped until the plant works:
        // the last one gone, the runtime unequips it.
        let attempt = sky_runtime::pickpocket::PickpocketTry {
            victim: p.victim,
            form,
            count,
            placing,
            detected: cx.rt.detects(p.victim, me),
            equipped: !placing && p.worn.contains(&form),
        };
        let seen = (cx.witnesses)(cx.rt);
        let r = cx.rt.pickpocket(&attempt, &seen);
        if matches!(
            r,
            sky_runtime::pickpocket::Pickpocketed::Taken { .. }
                | sky_runtime::pickpocket::Pickpocketed::Placed { .. }
        ) {
            let act = if placing {
                ItemSound::PutDown
            } else {
                ItemSound::PickUp
            };
            self.heard(form, act);
        }
        if let sky_runtime::pickpocket::Pickpocketed::Caught { crime } = r {
            step.caught = Some((p.victim, crime));
            let text = self.texts(cx).caught.clone();
            if let Some(ui) = ui {
                if !text.is_empty() {
                    ui.notify(&text);
                }
                if let Some(m) = ui.item_menu(ItemMenuKind::Container) {
                    m.close();
                }
            }
            self.pocket = None;
            self.container = None;
        }
    }

    /// The vendor whose barter menu is open.
    pub fn vendor(&self) -> Option<GlobalFormId> {
        self.vendor.as_ref().map(|(v, _)| v.actor)
    }

    /// Opens the barter menu on `actor`'s wares (see the module docs);
    /// false when it does not trade or another item menu is up.
    pub fn open_barter(
        &mut self,
        cx: &mut ItemsContext<'_>,
        ui: Option<&mut UiLayer>,
        actor: GlobalFormId,
    ) -> bool {
        let t = Instant::now();
        let busy = ui.as_ref().is_some_and(|ui| ui.open_item_menu().is_some());
        let Some((vendor, chest)) = Self::stock_for_barter(cx, actor, busy) else {
            return false;
        };
        let Some(ui) = ui else {
            let p = cx.rt.barter_prices(&vendor);
            eprintln!(
                "barter {:08x}: chest {:08x}, {} gold, buy x{:.2}, sell x{:.2}",
                actor.0,
                chest.0,
                cx.rt.vendor_gold(&vendor),
                p.buy,
                p.sell
            );
            return true;
        };
        let name = actor_name(cx, actor);
        self.vendor = Some((vendor, name.clone()));
        let (items, info, barter) = self.barter_lists(cx);
        let Some(m) = ui.item_menu(ItemMenuKind::Barter) else {
            self.vendor = None;
            return false;
        };
        m.set_barter(barter, &info);
        m.open(&name, &items, &info);
        self.last_open = Some(t.elapsed());
        true
    }

    /// `actor`'s vendor and its chest, stocked for a barter; nothing (and
    /// no restock) when it does not trade or another item menu is up
    /// (`busy`).
    fn stock_for_barter(
        cx: &mut ItemsContext<'_>,
        actor: GlobalFormId,
        busy: bool,
    ) -> Option<(sky_runtime::barter::Vendor, GlobalFormId)> {
        if busy {
            return None;
        }
        let vendor = cx.rt.vendor_of(actor)?;
        let chest = cx.rt.stock_vendor(&vendor)?;
        Some((vendor, chest))
    }

    fn texts(&mut self, cx: &ItemsContext<'_>) -> &BarterTexts {
        self.texts.get_or_insert_with(|| {
            let Some(names) = cx.names else {
                return BarterTexts::default();
            };
            let mut t = names
                .setting_texts(
                    cx.world,
                    &[
                        "sNotEnoughVendorGold",
                        "sSkillIncreased",
                        "sPickpocketFail",
                        "sNoPickPocketAgain",
                    ],
                )
                .into_iter();
            let mut next = || t.next().flatten().unwrap_or_default();
            BarterTexts {
                raw_deal: next(),
                skill_increased: next(),
                caught: next(),
                caught_already: next(),
            }
        })
    }

    /// What the barter menu lists: the vendor's wares, then what of the
    /// player's the vendor buys (as many as it would take); the bottom
    /// bar; the vendor's side.
    fn barter_lists(
        &mut self,
        cx: &mut ItemsContext<'_>,
    ) -> (Vec<MenuItem>, PlayerInfo, BarterInfo) {
        let info = player_info(&mut self.catalog, cx.world, cx.names, cx.rt);
        let raw_deal = self.texts(cx).raw_deal.clone();
        let Some((v, name)) = self.vendor.clone() else {
            return (Vec::new(), info, BarterInfo::default());
        };
        let gold = gold_of(cx.rt);
        let marked = marked(cx.rt);
        let mut items = Vec::new();
        if let Some(chest) = v.chest() {
            let mut wares = cx.rt.inventory(chest);
            let for_sale = cx.rt.for_sale(&v);
            wares.items.retain(|f, _| for_sale.contains_key(f));
            items = menu_items(
                &mut self.catalog,
                cx.world,
                cx.names,
                &wares,
                true,
                false,
                gold,
                &marked,
            );
        }
        let mut mine = cx.rt.inventory(cx.rt.player());
        let sellable = cx.rt.sellable_items(&v);
        mine.items.retain(|f, n| match sellable.get(f) {
            Some(&k) => {
                *n = k;
                true
            }
            None => false,
        });
        items.extend(menu_items(
            &mut self.catalog,
            cx.world,
            cx.names,
            &mine,
            false,
            false,
            gold,
            &marked,
        ));
        self.describe(cx, v.chest(), &mut items);
        let p = cx.rt.barter_prices(&v);
        let barter = BarterInfo {
            vendor: name,
            vendor_gold: cx.rt.vendor_gold(&v),
            buy_mult: p.buy,
            sell_mult: p.sell,
            raw_deal,
        };
        (items, info, barter)
    }

    /// What the open menu lists: the player's items, and `container`'s
    /// when there is one; the bottom bar.
    fn lists(
        &mut self,
        cx: &mut ItemsContext<'_>,
        container: Option<GlobalFormId>,
    ) -> (Vec<MenuItem>, PlayerInfo) {
        let me = cx.rt.player();
        let gold = gold_of(cx.rt);
        let marked = marked(cx.rt);
        let mine = cx.rt.inventory(me);
        let mut items = Vec::new();
        if let Some(p) = self.pocket.clone().filter(|p| Some(p.victim) == container) {
            return self.pocket_lists(cx, &p);
        }
        if let Some(c) = container {
            let stealing = self.steals_from(cx.rt, c);
            let theirs = cx.rt.inventory(c);
            items = menu_items(
                &mut self.catalog,
                cx.world,
                cx.names,
                &theirs,
                true,
                stealing,
                gold,
                &marked,
            );
            // What a follower wears shows as worn.
            if self.trading_with() == Some(c) {
                for i in &mut items {
                    i.equipped = mark_worn(theirs.equipped.contains(&GlobalFormId(i.id)));
                }
            }
        }
        items.extend(menu_items(
            &mut self.catalog,
            cx.world,
            cx.names,
            &mine,
            false,
            false,
            gold,
            &marked,
        ));
        self.describe(cx, container, &mut items);
        let info = player_info(&mut self.catalog, cx.world, cx.names, cx.rt);
        (items, info)
    }

    fn describe(
        &mut self,
        cx: &ItemsContext<'_>,
        other: Option<GlobalFormId>,
        items: &mut [MenuItem],
    ) {
        let catalog = &mut self.catalog;
        describe_items(catalog, cx.rt, cx.world, cx.names, other, items);
        // The player's weapons and torch are marked by the hand they are in.
        let torch = cx.rt.equipped_item_type(cx.rt.player(), HAND_LEFT) == 11;
        let held = cx.rt.hands_of(cx.rt.player())[HAND_LEFT];
        for i in items.iter_mut().filter(|i| !i.in_container) {
            let form = GlobalFormId(i.id);
            if i.equipped == EquipMark::None {
            } else if i.kind == ItemKind::Weapon {
                i.equipped = favorites::item_mark(cx.world, cx.rt, form, ItemType::Weapon);
            } else if torch && held == Some(form) {
                i.equipped = EquipMark::Left;
            }
        }
    }

    /// What the pickpocket menu lists: what of the victim's may be tried
    /// for, then the player's, each with its chance.
    fn pocket_lists(
        &mut self,
        cx: &mut ItemsContext<'_>,
        p: &Pocket,
    ) -> (Vec<MenuItem>, PlayerInfo) {
        use sky_runtime::pickpocket::PickpocketTry;
        let me = cx.rt.player();
        let gold = gold_of(cx.rt);
        let detected = cx.rt.detects(p.victim, me);
        let marked = marked(cx.rt);
        let mut theirs = cx.rt.inventory(p.victim);
        let forms: Vec<GlobalFormId> = theirs.items.keys().copied().collect();
        for f in forms {
            if p.worn.contains(&f) && (detected || !cx.rt.can_pickpocket_equipped(p.victim, f)) {
                theirs.items.remove(&f);
            }
        }
        let mut items = menu_items(
            &mut self.catalog,
            cx.world,
            cx.names,
            &theirs,
            true,
            true,
            gold,
            &marked,
        );
        items.extend(menu_items(
            &mut self.catalog,
            cx.world,
            cx.names,
            &cx.rt.inventory(me),
            false,
            false,
            gold,
            &marked,
        ));
        for i in &mut items {
            let form = GlobalFormId(i.id);
            let placing = !i.in_container;
            if !placing {
                i.equipped = mark_worn(p.worn.contains(&form));
            }
            let count = if form == gold { i.count } else { 1 };
            let chance = cx.rt.pickpocket_chance(&PickpocketTry {
                victim: p.victim,
                form,
                count,
                placing,
                detected,
                equipped: i.equipped != EquipMark::None && !placing,
            });
            i.card.pickpocket_chance = Some(chance);
        }
        self.describe(cx, Some(p.victim), &mut items);
        let info = player_info(&mut self.catalog, cx.world, cx.names, cx.rt);
        (items, info)
    }

    /// One frame: the menus' events, scripts' equip requests and item
    /// notes, and (when an inventory changed) the open menu and the
    /// player's carry weight.
    pub fn update(&mut self, cx: &mut ItemsContext<'_>, mut ui: Option<&mut UiLayer>) -> ItemsStep {
        let mut step = ItemsStep::default();
        self.end_lost_trade(cx, ui.as_deref_mut());
        self.catalog.sync_made(cx.world, cx.names, cx.rt);
        let events = ui.as_deref_mut().map(UiLayer::take_item_events);
        for (kind, e) in events.into_iter().flatten() {
            self.menu_event(cx, ui.as_deref_mut(), kind, e, &mut step);
        }
        if let Some(setting) = self.refused.take() {
            let text = cx
                .names
                .and_then(|n| n.setting_texts(cx.world, &[setting]).pop().flatten());
            match (ui.as_deref_mut(), text) {
                (Some(ui), Some(text)) => ui.notify(&text),
                (_, text) => eprintln!("notification: {}", text.as_deref().unwrap_or(setting)),
            }
        }
        for (actor, form, on) in cx.rt.take_equip_requests() {
            // The runtime marked it; what it takes off follows the rules,
            // and a weapon goes to the right hand.
            if on {
                let db = MadeRecords::new(cx.world, cx.rt, actor);
                let _ = crate::inventory::equip(&db, cx.rt, actor, form);
            }
        }
        for up in cx.rt.take_skill_ups() {
            let template = self.texts(cx).skill_increased.clone();
            // The skill's record (Illusion's is `AVMysticism`).
            let record = sky_runtime::progression::skill(&up.skill)
                .map_or_else(|| format!("AV{}", up.skill), |k| k.record.to_string());
            let skill = cx
                .names
                .and_then(|n| n.actor_value_names(cx.world, &[&record]).pop().flatten())
                .unwrap_or_else(|| up.skill.clone());
            // `%s Increased to %i`; without the setting, the name and level.
            let template = if template.is_empty() {
                "%s %i"
            } else {
                &template
            };
            let text = sky_ui::item_menu::printf(template, &[skill, up.level.to_string()]);
            // The top-of-screen notification with the level meter filling.
            match ui.as_deref_mut() {
                Some(ui) => ui.skill_increased(&text, up.player_level, up.meter.0, up.meter.1),
                None => eprintln!("notification: {text}"),
            }
        }
        for e in cx.rt.take_crafting_events() {
            let texts = self.catalog.crafting_texts(cx.world, cx.names);
            let Some(text) = texts.event_text(&e, cx.world, cx.names) else {
                continue;
            };
            match ui.as_deref_mut() {
                Some(ui) => ui.notify(&text),
                None => eprintln!("notification: {text}"),
            }
        }
        for n in cx.rt.take_item_notes() {
            let name = self
                .catalog
                .get(cx.world, cx.names, n.form)
                .map_or_else(String::new, |i| i.name.clone());
            let text = note_text(&name, n.count, n.added);
            match ui.as_deref_mut() {
                Some(ui) => ui.notify(&text),
                None => eprintln!("notification: {text}"),
            }
        }
        let revision = cx.rt.inventory_revision();
        if self.revision != Some(revision) {
            self.revision = Some(revision);
            let me = cx.rt.player();
            let weight =
                carried_weight(&mut self.catalog, cx.world, cx.names, &cx.rt.inventory(me));
            let (_, said) = self.encumbrance.update(weight, max_carry_weight(cx.rt));
            if let Some(text) = said {
                match ui.as_deref_mut() {
                    Some(ui) => ui.notify(text),
                    None => eprintln!("notification: {text}"),
                }
            }
            if let Some(ui) = ui {
                self.refresh(cx, ui);
            }
        }
        step
    }

    /// The open menu shows the inventories as they are now.
    fn refresh(&mut self, cx: &mut ItemsContext<'_>, ui: &mut UiLayer) {
        let Some(kind) = ui.open_item_menu() else {
            return;
        };
        let container = match kind {
            ItemMenuKind::Favorites => {
                let entries = favorites::entries(self, cx.world, cx.names, cx.rt);
                if let Some(m) = ui.item_menu(kind) {
                    m.set_favorites(&entries);
                }
                return;
            }
            ItemMenuKind::Magic => {
                let (entries, info) = self.magic_lists(cx);
                if let Some(m) = ui.item_menu(kind) {
                    m.set_magic(&entries, &info);
                }
                return;
            }
            ItemMenuKind::Inventory => None,
            ItemMenuKind::Container => self.container,
            ItemMenuKind::Barter => {
                let (items, info, barter) = self.barter_lists(cx);
                if let Some(m) = ui.item_menu(kind) {
                    m.set_barter(barter, &info);
                    m.set_items(&items, &info);
                }
                return;
            }
        };
        let (items, info) = self.lists(cx, container);
        if let Some(m) = ui.item_menu(kind) {
            m.set_items(&items, &info);
        }
    }

    fn menu_event(
        &mut self,
        cx: &mut ItemsContext<'_>,
        ui: Option<&mut UiLayer>,
        kind: ItemMenuKind,
        e: ItemMenuEvent,
        step: &mut ItemsStep,
    ) {
        let me = cx.rt.player();
        match e {
            ItemMenuEvent::Use {
                id,
                in_container,
                left,
            } => {
                let form = GlobalFormId(id);
                match self.container.filter(|_| kind == ItemMenuKind::Container) {
                    // Nothing is read or used from a person's pockets (in
                    // vanilla the pickpocket menu reads no books either).
                    _ if in_container && self.pocket.is_some() => {}
                    // A spell tome cannot be read (CK wiki "Book"): it
                    // is taken. TODO(unverified): what the original does.
                    Some(c) if in_container && cx.world.is_spell_tome(form) => {
                        self.take(cx, c, form, 1);
                    }
                    // A book in the container is read there.
                    Some(c)
                        if in_container
                            && cx.rt.item_count(c, form) > 0
                            && cx.world.book_info(form).is_some() =>
                    {
                        self.books.push(BookRequest {
                            book: form,
                            from: ReadFrom::Container(c),
                        });
                    }
                    // The container's item is not the player's to use.
                    _ if in_container => {}
                    // Weapons go to the hand asked for, as the
                    // favourites menu puts them.
                    _ if cx.rt.item_count(me, form) > 0 => {
                        crate::favorites::activate_item(self, cx, form, Some(left));
                    }
                    _ => {}
                }
            }
            ItemMenuEvent::Drop { id, count } => {
                let form = GlobalFormId(id);
                let count = self.may_part(cx, form, count, None);
                if let Some(r) = cx.rt.drop_item(me, form, count) {
                    step.dropped.push(r);
                }
            }
            ItemMenuEvent::Take { id, count } if self.pocket.is_some() => {
                self.pickpocket(cx, ui, GlobalFormId(id), count, false, step);
            }
            ItemMenuEvent::Store { id, count } if self.pocket.is_some() => {
                self.pickpocket(cx, ui, GlobalFormId(id), count, true, step);
            }
            // Not from a person's pockets (the movie sends none either).
            ItemMenuEvent::TakeAll if self.pocket.is_some() => {}
            ItemMenuEvent::Take { id, count } if self.trade.is_some() => {
                self.trade(cx, ui, (GlobalFormId(id), count), false);
            }
            ItemMenuEvent::Store { id, count } if self.trade.is_some() => {
                self.trade(cx, ui, (GlobalFormId(id), count), true);
            }
            // The movie's NPC mode has no "Take All".
            ItemMenuEvent::TakeAll if self.trade.is_some() => {}
            ItemMenuEvent::Take { id, count } => {
                if let Some(c) = self.container {
                    self.take(cx, c, GlobalFormId(id), count);
                }
            }
            ItemMenuEvent::Store { id, count } => {
                if let Some(c) = self.container {
                    let form = GlobalFormId(id);
                    let count = self.may_part(cx, form, count, Some(c));
                    if count == 0 {
                        return;
                    }
                    if cx.rt.inventory(me).equipped.contains(&form)
                        && cx.rt.item_count(me, form) <= count
                    {
                        crate::inventory::unequip(cx.rt, me, form);
                    }
                    if cx.rt.transfer(me, c, form, count) > 0 {
                        self.heard(form, ItemSound::PutDown);
                    }
                }
            }
            ItemMenuEvent::TakeAll => {
                if let Some(c) = self.container {
                    let items: Vec<_> = cx.rt.inventory(c).items.into_iter().collect();
                    // Heard once, not once a thing. TODO(unverified):
                    // which of their sounds the original plays.
                    let first = self.sounds.len() + 1;
                    for (form, n) in items {
                        let playable = self
                            .catalog
                            .get(cx.world, cx.names, form)
                            .is_some_and(|i| i.info.playable);
                        if playable {
                            self.take(cx, c, form, n);
                        }
                    }
                    self.sounds.truncate(first);
                    // The movie only sends `TakeAllItems`: the game closes
                    // the menu (UESP, Skyrim talk:Glitches/Archive 1), the
                    // way its `CloseMenu` does.
                    // TODO(unverified): that it closes with something left
                    // behind (what the menu does not list stays) too.
                    if let Some(m) = ui.and_then(|ui| ui.item_menu(ItemMenuKind::Container)) {
                        m.close();
                        // Its `Closed` is taken now: left for the next
                        // frame, it would take away a container opened
                        // before then.
                        for e in m.take_events() {
                            self.menu_event(cx, None, kind, e, step);
                        }
                    }
                }
            }
            ItemMenuEvent::Buy { id, count } => {
                if let Some((v, _)) = self.vendor.clone() {
                    let p = cx.rt.barter_prices(&v);
                    let t = cx.rt.buy_from(&v, p, GlobalFormId(id), count);
                    eprintln!("barter: buy {count} of {id:08x}: {t:?}");
                }
            }
            ItemMenuEvent::Sell { id, count } => {
                if let Some((v, _)) = self.vendor.clone() {
                    let form = GlobalFormId(id);
                    let p = cx.rt.barter_prices(&v);
                    let sold = cx.rt.sellable(&v, form).min(count);
                    if cx.rt.inventory(me).equipped.contains(&form)
                        && cx.rt.item_count(me, form) <= sold
                    {
                        crate::inventory::unequip(cx.rt, me, form);
                    }
                    let t = cx.rt.sell_to(&v, p, form, count);
                    eprintln!("barter: sell {count} of {id:08x}: {t:?}");
                }
            }
            ItemMenuEvent::Favorite { id } => {
                let form = GlobalFormId(id);
                if cx.rt.is_favorite(form) || favorites::may_favorite(self, cx, form) {
                    cx.rt.toggle_favorite(form);
                }
                if let Some(ui) = ui {
                    self.refresh(cx, ui);
                }
            }
            ItemMenuEvent::FavoriteUse { id, left } => {
                let form = GlobalFormId(id);
                let done = favorites::may_favorite(self, cx, form)
                    && favorites::activate(self, cx, form, Some(left));
                if let Some(ui) = ui {
                    if !done {
                        let text = self.magic_texts(cx).cant_equip;
                        ui.notify(&text);
                    }
                    self.refresh(cx, ui);
                }
            }
            ItemMenuEvent::Hotkey { id, slot } => {
                cx.rt.assign_hotkey(GlobalFormId(id), slot);
                if let Some(ui) = ui {
                    self.refresh(cx, ui);
                }
            }
            ItemMenuEvent::MagicSelect { id, left } => {
                let chosen = magic_menu::choose(cx.rt, cx.world, id, left);
                if let Some(ui) = ui {
                    if chosen.is_err() {
                        let text = self.magic_texts(cx).cant_equip;
                        ui.notify(&text);
                    }
                    self.refresh(cx, ui);
                }
            }
            ItemMenuEvent::Unlock { id } => {
                let spent = magic_menu::unlock(cx.rt, id);
                if let Some(ui) = ui {
                    if spent {
                        if let Some(m) = ui.item_menu(ItemMenuKind::Magic) {
                            m.dragon_soul_spent();
                        }
                    } else {
                        let text = self.magic_texts(cx).no_soul;
                        ui.notify(&text);
                    }
                    self.refresh(cx, ui);
                }
            }
            ItemMenuEvent::Closed => match kind {
                ItemMenuKind::Container => {
                    if let Some(c) = self.container.take() {
                        let me = cx.rt.player();
                        cx.rt.container_closed(c, me);
                    }
                    self.pocket = None;
                    self.trade = None;
                }
                ItemMenuKind::Barter => self.vendor = None,
                ItemMenuKind::Inventory | ItemMenuKind::Magic | ItemMenuKind::Favorites => {}
            },
        }
    }

    /// The player takes from `container`; a theft is reported.
    fn take(
        &mut self,
        cx: &mut ItemsContext<'_>,
        container: GlobalFormId,
        form: GlobalFormId,
        n: u32,
    ) -> u32 {
        // A follower's things are no theft, a book's taken included.
        if self.trading_with() == Some(container) {
            let me = cx.rt.player();
            let moved = cx.rt.transfer(container, me, form, n);
            if moved > 0 {
                self.heard(form, ItemSound::PickUp);
                read_skill_book(cx, form, ReadFrom::Container(container));
            }
            return moved;
        }
        let t = take_from(cx.rt, container, form, n);
        if let Some(owner) = t.owner.filter(|_| t.count > 0) {
            let item = self.catalog.get(cx.world, cx.names, form);
            let value = value_of(item.as_deref(), t.count);
            let seen = (cx.witnesses)(cx.rt);
            if let Some((faction, gold)) = cx.rt.report_theft(owner, value, &seen) {
                eprintln!("theft: {gold} gold bounty with {:08x}", faction.0);
            }
        }
        if t.count > 0 {
            self.heard(form, ItemSound::PickUp);
            read_skill_book(cx, form, ReadFrom::Container(container));
        }
        t.count
    }

    /// How many of `count` of `form` the player may drop, give away or
    /// store in `into`; with none because it is a quest object, he is
    /// told.
    fn may_part(
        &mut self,
        cx: &mut ItemsContext<'_>,
        form: GlobalFormId,
        count: u32,
        into: Option<GlobalFormId>,
    ) -> u32 {
        let may = cx.rt.player_may_part(form, count, into);
        if may == 0 && count > 0 && cx.rt.item_count(cx.rt.player(), form) > 0 {
            self.refused = Some("sDropQuestItemWarning");
        }
        may
    }

    /// Uses the player's `form` (see the module docs).
    pub(crate) fn use_item(&mut self, cx: &mut ItemsContext<'_>, form: GlobalFormId) {
        let me = cx.rt.player();
        if cx.rt.item_count(me, form) == 0 {
            return;
        }
        let Some(item) = self.catalog.get(cx.world, cx.names, form) else {
            return;
        };
        // Nor is a quest object eaten.
        let eaten = matches!(
            item.info.kind,
            ItemType::Potion | ItemType::Food | ItemType::Ingredient
        );
        if eaten && cx.rt.player_may_part(form, 1, None) == 0 {
            self.refused = Some("sNoEatQuestItem");
            return;
        }
        match item.info.kind {
            ItemType::Weapon | ItemType::Armor | ItemType::Ammo | ItemType::Light => {
                if cx.rt.inventory(me).equipped.contains(&form) {
                    crate::inventory::unequip(cx.rt, me, form);
                } else {
                    let db = MadeRecords::new(cx.world, cx.rt, me);
                    if let Err(e) = crate::inventory::equip(&db, cx.rt, me, form) {
                        eprintln!("equip {:08x}: {e}", form.0);
                    }
                }
            }
            ItemType::Potion | ItemType::Food => {
                if let Some(m) = cx.rt.magic_item(form) {
                    cx.rt.apply_magic(Cast {
                        item: &m,
                        target: me,
                        caster: Some(me),
                        seconds: None,
                        splash: false,
                    });
                }
                if cx.rt.remove_item(me, form, 1) > 0 {
                    self.heard(form, ItemSound::Use);
                    cx.rt.player_consumed(form);
                    let stat = if item.info.kind == ItemType::Food {
                        "Food Eaten"
                    } else {
                        "Potions Used"
                    };
                    cx.rt.increment_stat(stat, 1);
                }
            }
            ItemType::Poison => {
                let poison = cx
                    .rt
                    .magic_item(form)
                    .is_some_and(|m| m.kind == MagicKind::Poison);
                if poison && cx.rt.poison_weapon(me, form) {
                    self.heard(form, ItemSound::Use);
                    cx.rt.remove_item(me, form, 1);
                    cx.rt.increment_stat("Poisons Used", 1);
                }
            }
            // Eating one shows its first unknown effect
            // (`Runtime::eat_ingredient`).
            ItemType::Ingredient => {
                if cx.rt.eat_ingredient(form) {
                    cx.rt.player_consumed(form);
                }
            }
            ItemType::Book => self.books.push(BookRequest {
                book: form,
                from: ReadFrom::Inventory,
            }),
            ItemType::Scroll => hold_scroll(cx.world, cx.rt, form),
            _ => eprintln!("use {:08x}: not yet", form.0),
        }
    }
}

/// The name of the actor or container `r` ([`Names::name_of`]).
fn actor_name(cx: &ItemsContext<'_>, r: GlobalFormId) -> String {
    cx.rt
        .base_of(r)
        .and_then(|b| cx.names.and_then(|n| n.name_of(cx.world, b, r)))
        .unwrap_or_default()
}

/// A notification that starts with a name (`<name> has already caught
/// you.`): none without the name, rather than one that starts with a gap.
/// TODO(unverified): what the original shows for an actor with no name.
fn after_name(name: &str, rest: &str) -> Option<String> {
    (!name.is_empty()).then(|| format!("{name}{rest}"))
}

/// The forms the player marked, for the item lists.
fn marked(rt: &Runtime) -> BTreeSet<GlobalFormId> {
    rt.favorites().into_iter().map(|f| f.form).collect()
}

/// A scroll goes to the right hand (the weapon there goes away, and so
/// does a spell held in both hands): the attack key reads it like a
/// spell, and it is used up ([`crate::combat`]). Used again, it leaves
/// the hand.
pub fn hold_scroll(world: &World<'_>, rt: &mut Runtime, scroll: GlobalFormId) {
    let me = rt.player();
    let right = sky_runtime::magic::HAND_RIGHT;
    if rt.equipped_spell(me, right) == Some(scroll) {
        rt.equip_spell(me, right, None);
    } else {
        let db = MadeRecords::new(world, rt, me);
        crate::inventory::free_hand(&db, rt, me, right);
        rt.equip_spell(me, right, Some(scroll));
    }
}

/// A skill book the player picks up or takes is read with it (UESP
/// "Skill Books": picking one up "reads" it), unless read before: its
/// skill goes up. A tome or another book is not.
fn read_skill_book(cx: &mut ItemsContext<'_>, form: GlobalFormId, from: ReadFrom) {
    let skill = cx
        .world
        .book_info(form)
        .is_some_and(|b| matches!(b.teaches, sky_world::items::BookLesson::Skill(_)));
    if skill && !cx.rt.is_book_read(form) {
        let me = cx.rt.player();
        cx.rt.read_book(me, form, from);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use sky_papyrus::{MemoryLog, MemorySource};
    use sky_ui::EquipMark;
    use sky_world::item_fixture::*;

    #[test]
    fn closing_the_containers_menu_tells_the_chest() {
        use sky_papyrus::testutil::{Func, Script};
        let world: Arc<World<'static>> = items_world().expect("world");
        let trace = Func::new("None")
            .params(&[("a", "ObjectReference")])
            .code("CallStatic Debug Trace ::NoneVar \"shut\" 0");
        let debug = Script::new("Debug").func(
            "",
            "Trace",
            Func::new("None")
                .params(&[("s", "String"), ("n", "Int")])
                .native()
                .global(),
        );
        let shut = Script::new("Shut").func("", "OnClose", trace.locals(&[("::NoneVar", "None")]));
        let mut source = MemorySource::default();
        for s in [debug, shut] {
            source.insert(s.name(), s.build());
        }
        let mut rt = Runtime::new(world.clone(), source, MemoryLog::default());
        let handle = sky_runtime::form_handle(iid(ROOM_CHEST));
        rt.vm_mut().attach(handle, "Shut").expect("attached");
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut rt,
            world: &world,
            names: None,
            witnesses: &nobody,
        };
        // As a shown menu holds it (there is no movie here).
        let mut view = ItemsView {
            container: Some(iid(ROOM_CHEST)),
            ..ItemsView::default()
        };
        let mut step = ItemsStep::default();
        for _ in 0..2 {
            view.menu_event(
                &mut cx,
                None,
                ItemMenuKind::Container,
                ItemMenuEvent::Closed,
                &mut step,
            );
        }
        cx.rt.run_ops(10_000);
        let told = cx.rt.take_messages();
        let traces = told
            .iter()
            .filter(|m| matches!(m, sky_runtime::Message::Trace { .. }));
        assert_eq!(traces.count(), 1, "{told:?}");
    }

    #[test]
    fn activating_picks_up_steals_and_opens_containers() {
        let world: Arc<World<'static>> = items_world().expect("world");
        let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let me = rt.player();
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut rt,
            world: &world,
            names: None,
            witnesses: &nobody,
        };
        let mut view = ItemsView::default();
        let potion = view.activate(&mut cx, None, iid(ROOM_POTION), &DefaultAction::PickUp);
        assert_eq!(
            potion,
            Activated::PickedUp {
                form: iid(POTION),
                count: 1,
                theft: None
            }
        );
        // The sword is the NPC's: stolen, but nobody saw.
        let sword = view.activate(&mut cx, None, iid(ROOM_SWORD), &DefaultAction::PickUp);
        assert_eq!(
            sword,
            Activated::PickedUp {
                form: iid(SWORD),
                count: 1,
                theft: Some(None)
            }
        );
        // Picked up already: nothing.
        let again = view.activate(&mut cx, None, iid(ROOM_SWORD), &DefaultAction::PickUp);
        assert_eq!(again, Activated::Nothing);
        let chest = view.activate(&mut cx, None, iid(ROOM_CHEST), &DefaultAction::Container);
        assert_eq!(chest, Activated::Opened);
        assert!(cx.rt.is_filled(iid(ROOM_CHEST)));
        let talk = view.activate(&mut cx, None, iid(ROOM_NPC), &DefaultAction::Talk);
        assert_eq!(talk, Activated::Nothing);
        // A frame weighs what the player carries, once per change.
        view.update(&mut cx, None);
        assert!(!view.over_encumbered());
        let inv = cx.rt.inventory(me);
        assert_eq!(inv.items.get(&iid(SWORD)), Some(&1));
        assert_eq!(inv.stolen_count(iid(SWORD)), 1);
    }

    /// A teammate's things change hands with no theft, it wears what it
    /// is given, and keeps its outfit and what it cannot carry is not
    /// taken.
    #[test]
    fn a_follower_trades_keeps_its_outfit_and_wears_what_it_is_given() {
        let world: Arc<World<'static>> = items_world().expect("world");
        let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let me = rt.player();
        let her = iid(ROOM_NPC);
        rt.set_player_teammate(her, true);
        rt.set_actor_value(her, "CarryWeight", 300.0);
        rt.add_item(me, iid(SWORD), 2);
        rt.add_item(me, iid(CUIRASS), 1);
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut rt,
            world: &world,
            names: None,
            witnesses: &nobody,
        };
        let mut view = ItemsView::default();
        cx.rt.give_reference(her, Some(iid(NPC)));
        assert!(view.steals_from(cx.rt, her), "someone's");
        assert!(view.open_actor_inventory(&mut cx, None, her));
        assert!(!view.steals_from(cx.rt, her), "a trade");
        assert_eq!(view.trading_with(), Some(her));
        assert_eq!(cx.rt.dressed_actors(), [her]);
        assert!(cx.rt.inventory(her).equipped.contains(&iid(CUIRASS)));
        let (items, _) = view.lists(&mut cx, Some(her));
        assert!(items.iter().all(|i| !i.stealing));
        let cuirass = items.iter().find(|i| i.id == iid(CUIRASS).0);
        assert!(
            cuirass.is_some_and(|i| i.in_container && i.equipped != EquipMark::None),
            "worn"
        );
        let send = |view: &mut ItemsView, cx: &mut ItemsContext<'_>, e| {
            let mut step = ItemsStep::default();
            view.menu_event(cx, None, ItemMenuKind::Container, e, &mut step);
        };
        let (id, count) = (iid(SWORD).0, 1);
        send(&mut view, &mut cx, ItemMenuEvent::Store { id, count });
        assert_eq!(cx.rt.item_count(her, iid(SWORD)), 2);
        assert!(
            cx.rt.inventory(her).equipped.contains(&iid(SWORD)),
            "in hand"
        );
        send(&mut view, &mut cx, ItemMenuEvent::Take { id, count });
        assert_eq!(cx.rt.item_count(me, iid(SWORD)), 2);
        assert_eq!(cx.rt.inventory(me).stolen_count(iid(SWORD)), 0);
        assert_eq!(cx.rt.item_count(her, iid(SWORD)), 1);
        // The outfit's cuirass stays, and she takes no second one.
        let armor = iid(CUIRASS).0;
        let had = cx.rt.item_count(her, iid(CUIRASS));
        send(&mut view, &mut cx, ItemMenuEvent::Take { id: armor, count });
        send(
            &mut view,
            &mut cx,
            ItemMenuEvent::Store { id: armor, count },
        );
        assert_eq!(cx.rt.item_count(her, iid(CUIRASS)), had);
        assert_eq!(cx.rt.item_count(me, iid(CUIRASS)), 1);
        // Nor one the player enchanted.
        let made = GlobalFormId::new(sky_runtime::CREATED_PLUGIN, 0x900);
        let mut snap = cx.rt.snapshot();
        snap.crafting.items = vec![sky_runtime::crafting::CreatedItem {
            id: made,
            base: iid(CUIRASS),
            enchantment: iid(CUIRASS),
            charge: 0,
            name: String::new(),
            value: 1,
        }];
        cx.rt.restore(&snap);
        cx.rt.add_item(me, made, 1);
        let id_made = made.0;
        send(
            &mut view,
            &mut cx,
            ItemMenuEvent::Store { id: id_made, count },
        );
        assert_eq!(cx.rt.item_count(her, made), 0);
        // No room for a sword of weight 9.
        cx.rt.set_actor_value(her, "CarryWeight", 1.0);
        send(&mut view, &mut cx, ItemMenuEvent::Store { id, count });
        assert_eq!(cx.rt.item_count(her, iid(SWORD)), 1);
        // Dismissed, the menu is no longer a trade.
        cx.rt.set_player_teammate(her, false);
        view.update(&mut cx, None);
        assert_eq!((view.trading_with(), view.container()), (None, None));
        // Not a teammate: only a forced one asks, as for a container.
        assert!(view.open_actor_inventory(&mut cx, None, her));
        assert_eq!(view.trading_with(), None);
    }

    /// A script's `EquipItem` of a weapon (the runtime marks it equipped
    /// and asks the game) puts it in the right hand, as the player
    /// equipping it would: `GetEquippedWeapon` reads the hand.
    #[test]
    fn a_script_equips_a_weapon_in_the_right_hand() {
        let world: Arc<World<'static>> = items_world().expect("world");
        let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let me = rt.player();
        rt.add_item(me, iid(SWORD), 1);
        // What the `EquipItem` native does before the request.
        assert!(rt.set_equipped(me, iid(SWORD), true));
        assert_eq!(rt.inventory(me).hands, [None; 2], "marked, in no hand");
        let world_ref: &World<'static> = &world;
        assert_eq!(
            crate::inventory::equip(world_ref, &mut rt, me, iid(SWORD)),
            Ok(vec![])
        );
        assert_eq!(rt.hands_of(me), [None, Some(iid(SWORD))]);
        assert!(rt.inventory(me).equipped.contains(&iid(SWORD)));
    }

    #[test]
    fn barter_trades_through_the_vendors_chest() {
        use sky_world::barter_fixture::*;
        let world = barter_world().expect("world");
        let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let me = rt.player();
        rt.add_to_faction(bid(MERCHANT_REF), bid(MERCHANT_FACTION));
        rt.set_actor_value(me, sky_runtime::barter::SPEECH, 15.0);
        rt.add_item(me, bid(GOLD), 400);
        rt.add_item(me, bid(SWORD), 1);
        rt.add_item(me, bid(GEM), 1);
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut rt,
            world: &world,
            names: None,
            witnesses: &nobody,
        };
        let mut view = ItemsView::default();
        // With another item menu up nothing is stocked (#137).
        assert!(ItemsView::stock_for_barter(&mut cx, bid(MERCHANT_REF), true).is_none());
        assert!(!cx.rt.is_filled(bid(MERCHANT_CHEST)));
        // Without menus it only stocks the chest.
        assert!(!view.open_barter(&mut cx, None, bid(FENCE_REF)));
        assert!(view.open_barter(&mut cx, None, bid(MERCHANT_REF)));
        assert!(cx.rt.is_filled(bid(MERCHANT_CHEST)));
        view.vendor = cx
            .rt
            .vendor_of(bid(MERCHANT_REF))
            .map(|v| (v, "Merchant".into()));
        // In the chest but not on the merchant's list: not shown.
        cx.rt.add_item(bid(MERCHANT_CHEST), bid(GEM), 1);
        let (items, info, barter) = view.barter_lists(&mut cx);
        // The chest's wares without its gold, then the player's sword
        // (the gem the merchant does not buy; gold is never listed).
        let listed: Vec<(u64, bool)> = items.iter().map(|i| (i.id, i.in_container)).collect();
        assert_eq!(listed.len(), 3, "{listed:?}");
        assert!(listed.contains(&(bid(SWORD).0, true)));
        assert!(listed.contains(&(bid(POTION).0, true)));
        assert!(listed.contains(&(bid(SWORD).0, false)));
        assert_eq!(info.gold, 400);
        assert_eq!(barter.vendor_gold, 500);
        assert!((barter.buy_mult - 3.105).abs() < 1e-3);
        let mut step = ItemsStep::default();
        let sword = bid(SWORD).0;
        view.menu_event(
            &mut cx,
            None,
            ItemMenuKind::Barter,
            ItemMenuEvent::Sell {
                id: sword,
                count: 1,
            },
            &mut step,
        );
        assert_eq!(cx.rt.item_count(me, bid(GOLD)), 400 + 32);
        view.menu_event(
            &mut cx,
            None,
            ItemMenuKind::Barter,
            ItemMenuEvent::Buy {
                id: sword,
                count: 1,
            },
            &mut step,
        );
        assert_eq!(cx.rt.item_count(me, bid(SWORD)), 1);
        assert_eq!(cx.rt.item_count(me, bid(GOLD)), 400 + 32 - 311);
        view.menu_event(
            &mut cx,
            None,
            ItemMenuKind::Barter,
            ItemMenuEvent::Closed,
            &mut step,
        );
        assert_eq!(view.vendor(), None);
    }

    #[test]
    fn pickpocketing_lists_the_chances_and_a_failure_is_reported() {
        let world: Arc<World<'static>> = items_world().expect("world");
        let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let me = rt.player();
        let npc = iid(ROOM_NPC);
        rt.set_actor_value(me, sky_runtime::pickpocket::PICKPOCKET, 0.0);
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut rt,
            world: &world,
            names: None,
            witnesses: &nobody,
        };
        let mut view = ItemsView::default();
        // It wears the sword: not listed without a perk.
        assert!(view.open_pickpocket(&mut cx, None, npc, &[iid(SWORD)]));
        assert_eq!(view.pickpocket_victim(), Some(npc));
        let (items, _) = view.lists(&mut cx, Some(npc));
        let theirs: Vec<&MenuItem> = items.iter().filter(|i| i.in_container).collect();
        assert!(!theirs.is_empty());
        assert!(!theirs.iter().any(|i| i.id == iid(SWORD).0));
        assert!(
            items.iter().all(|i| i.card.pickpocket_chance.is_some()),
            "every card has its chance"
        );
        // Not worn, the sword is listed; it weighs too much to take.
        assert!(view.open_pickpocket(&mut cx, None, npc, &[]));
        let mut step = ItemsStep::default();
        view.menu_event(
            &mut cx,
            None,
            ItemMenuKind::Container,
            ItemMenuEvent::Take {
                id: iid(SWORD).0,
                count: 1,
            },
            &mut step,
        );
        // No crime faction answers for the owner: the victim will fight.
        assert_eq!(step.caught, Some((npc, None)));
        assert_eq!(view.pickpocket_victim(), None);
        assert_eq!(cx.rt.item_count(me, iid(SWORD)), 0);
        // It remembers.
        assert!(!view.open_pickpocket(&mut cx, None, npc, &[]));
    }

    /// Using a book asks for it to be read; one of the container's is
    /// read in the container; Take takes it; a skill book taken is read
    /// with it.
    #[test]
    fn books_are_read_from_the_inventory_and_containers_and_taken() {
        let world: Arc<World<'static>> = items_world().expect("world");
        let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let me = rt.player();
        rt.set_actor_value(me, "Destruction", 20.0);
        let chest = iid(ROOM_CHEST);
        rt.fill_inventory(chest);
        rt.add_item(chest, iid(SKILL_BOOK), 1);
        rt.add_item(me, iid(BOOK), 1);
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut rt,
            world: &world,
            names: None,
            witnesses: &nobody,
        };
        let mut view = ItemsView::default();
        let mut step = ItemsStep::default();
        let use_it = |id: u32| ItemMenuEvent::Use {
            id: iid(id).0,
            in_container: false,
            left: false,
        };
        let use_theirs = |id: u32| ItemMenuEvent::Use {
            id: iid(id).0,
            in_container: true,
            left: false,
        };
        view.menu_event(
            &mut cx,
            None,
            ItemMenuKind::Inventory,
            use_it(BOOK),
            &mut step,
        );
        let inventory = BookRequest {
            book: iid(BOOK),
            from: ReadFrom::Inventory,
        };
        assert_eq!(view.take_book_requests(), [inventory]);
        // In the container menu, the chest's skill book.
        view.container = Some(chest);
        let kind = ItemMenuKind::Container;
        view.menu_event(&mut cx, None, kind, use_theirs(SKILL_BOOK), &mut step);
        let there = BookRequest {
            book: iid(SKILL_BOOK),
            from: ReadFrom::Container(chest),
        };
        assert_eq!(view.take_book_requests(), [there]);
        // The chest's copy of a book the player carries too is read from
        // the chest; the player's from the inventory.
        cx.rt.add_item(chest, iid(BOOK), 1);
        view.menu_event(&mut cx, None, kind, use_theirs(BOOK), &mut step);
        view.menu_event(&mut cx, None, kind, use_it(BOOK), &mut step);
        assert_eq!(
            view.take_book_requests(),
            [
                BookRequest {
                    book: iid(BOOK),
                    from: ReadFrom::Container(chest),
                },
                inventory
            ]
        );
        // A carried book has no Take; the chest's goes to the player and
        // is read with it.
        assert!(!view.take_book(&mut cx, None, inventory));
        assert!(view.take_book(&mut cx, None, there));
        assert_eq!(cx.rt.item_count(me, iid(SKILL_BOOK)), 1);
        assert!(cx.rt.is_book_read(iid(SKILL_BOOK)));
        assert_eq!(cx.rt.actor_value(me, "Destruction"), Some(21.0));
        assert!(!view.take_book(&mut cx, None, there));
        // A spell tome in the chest is not read there: it is taken.
        cx.rt.add_item(chest, iid(TOME), 1);
        view.menu_event(&mut cx, None, kind, use_theirs(TOME), &mut step);
        assert_eq!(view.take_book_requests(), []);
        assert_eq!(cx.rt.item_count(me, iid(TOME)), 1);
        assert_eq!(cx.rt.item_count(chest, iid(TOME)), 0);
        // Activating a book where it lies asks for it read there.
        assert_eq!(
            view.activate(&mut cx, None, iid(ROOM_POTION), &DefaultAction::Read),
            Activated::Reading { book: iid(POTION) }
        );
        assert_eq!(view.take_book_requests().len(), 1);
    }

    /// The pickpocket menu reads no book: its Take is the pickpocket's
    /// try, never the book menu's.
    #[test]
    fn a_pocketed_book_is_not_read_or_taken_past_the_pickpocket_roll() {
        let world: Arc<World<'static>> = items_world().expect("world");
        let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let me = rt.player();
        let npc = iid(ROOM_NPC);
        rt.add_item(npc, iid(SKILL_BOOK), 1);
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut rt,
            world: &world,
            names: None,
            witnesses: &nobody,
        };
        let mut view = ItemsView::default();
        assert!(view.open_pickpocket(&mut cx, None, npc, &[]));
        let mut step = ItemsStep::default();
        view.menu_event(
            &mut cx,
            None,
            ItemMenuKind::Container,
            ItemMenuEvent::Use {
                id: iid(SKILL_BOOK).0,
                in_container: true,
                left: false,
            },
            &mut step,
        );
        assert_eq!(view.take_book_requests(), []);
        // Nor does a request made up anyway take it.
        let from_pocket = BookRequest {
            book: iid(SKILL_BOOK),
            from: ReadFrom::Container(npc),
        };
        assert!(!view.take_book(&mut cx, None, from_pocket));
        assert_eq!(cx.rt.item_count(me, iid(SKILL_BOOK)), 0);
        assert_eq!(cx.rt.item_count(npc, iid(SKILL_BOOK)), 1);
        assert!(!cx.rt.is_book_read(iid(SKILL_BOOK)));
        assert_eq!(step.caught, None);
    }

    /// F marks what may be marked; the favourites menu lists it with its
    /// count and mark, its buttons are the two hands, and what is gone is
    /// forgotten.
    #[test]
    fn favourites_are_marked_listed_and_equipped_by_hand() {
        let world: Arc<World<'static>> = items_world().expect("world");
        let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let me = rt.player();
        rt.add_item(me, iid(SWORD), 2);
        rt.add_item(me, iid(POTION), 3);
        rt.add_item(me, iid(KEY), 1);
        rt.add_item(iid(ROOM_CHEST), iid(APPLE), 1);
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut rt,
            world: &world,
            names: None,
            witnesses: &nobody,
        };
        let mut view = ItemsView::default();
        let mut step = ItemsStep::default();
        let kind = ItemMenuKind::Favorites;
        let send = |view: &mut ItemsView, cx: &mut ItemsContext<'_>, e| {
            view.menu_event(cx, None, kind, e, &mut ItemsStep::default());
        };
        // A key, and what the player does not carry, are not marked.
        for form in [SWORD, POTION, KEY, APPLE] {
            let e = ItemMenuEvent::Favorite { id: iid(form).0 };
            view.menu_event(&mut cx, None, ItemMenuKind::Inventory, e, &mut step);
        }
        assert_eq!(cx.rt.favorites().len(), 2);
        let list = |view: &mut ItemsView, cx: &mut ItemsContext<'_>| {
            crate::favorites::entries(view, cx.world, cx.names, cx.rt)
        };
        let of = |l: &[sky_ui::FavoriteEntry], form: u32| {
            let e = l.iter().find(|e| e.id == iid(form).0).expect("listed");
            (e.name.clone(), e.mark, e.hotkey)
        };
        let listed = list(&mut view, &mut cx);
        assert_eq!(listed.len(), 2);
        assert!(of(&listed, POTION).0.ends_with(" (3)"));
        assert_eq!(of(&listed, SWORD).1, EquipMark::None);
        let sword = |left| ItemMenuEvent::FavoriteUse {
            id: iid(SWORD).0,
            left,
        };
        // The right button's hand, the left, both.
        send(&mut view, &mut cx, sword(false));
        assert_eq!(of(&list(&mut view, &mut cx), SWORD).1, EquipMark::Right);
        send(&mut view, &mut cx, sword(true));
        assert_eq!(of(&list(&mut view, &mut cx), SWORD).1, EquipMark::Both);
        send(&mut view, &mut cx, sword(false));
        assert_eq!(of(&list(&mut view, &mut cx), SWORD).1, EquipMark::Left);
        send(&mut view, &mut cx, sword(true));
        assert_eq!(of(&list(&mut view, &mut cx), SWORD).1, EquipMark::None);
        // With one sword the left hand takes it from the right.
        cx.rt.remove_item(me, iid(SWORD), 1);
        send(&mut view, &mut cx, sword(false));
        send(&mut view, &mut cx, sword(true));
        assert_eq!(of(&list(&mut view, &mut cx), SWORD).1, EquipMark::Left);
        assert_eq!(cx.rt.inventory(me).hands[0], Some(iid(SWORD)));
        assert_eq!(cx.rt.inventory(me).hands[1], None);
        send(
            &mut view,
            &mut cx,
            ItemMenuEvent::Hotkey {
                id: iid(SWORD).0,
                slot: 4,
            },
        );
        assert_eq!(of(&list(&mut view, &mut cx), SWORD).2, Some(4));
        // Its hotkey puts it away whichever hand holds it.
        view.hotkey(&mut cx, None, 4);
        assert!(cx.rt.inventory(me).equipped.is_empty());
        // Drunk to the last: gone from the list and the marks.
        for _ in 0..3 {
            let id = iid(POTION).0;
            send(
                &mut view,
                &mut cx,
                ItemMenuEvent::FavoriteUse { id, left: false },
            );
        }
        assert_eq!(cx.rt.item_count(me, iid(POTION)), 0);
        assert_eq!(list(&mut view, &mut cx).len(), 1);
        assert!(!cx.rt.is_favorite(iid(POTION)));
    }
    #[test]
    fn a_notification_that_starts_with_a_name_is_left_out_without_one() {
        assert_eq!(
            after_name("Whiterun Guard", " has already caught you.").as_deref(),
            Some("Whiterun Guard has already caught you.")
        );
        assert_eq!(after_name("", " has already caught you."), None);
    }
}
