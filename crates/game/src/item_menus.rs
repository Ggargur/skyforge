//! The player's side of items in a running game: picking up what it
//! activates, the container menu on a chest or a body, the inventory
//! menu, what the HUD says of items, and carry weight
//! ([`crate::items`] for the pieces).
//!
//! Nothing here runs per frame but [`ItemsView::update`], which looks at
//! the inventories only when the runtime says one changed (its
//! revision).
//!
//! # Using an item (UESP "Skyrim:Inventory")
//!
//! Weapons, apparel and ammunition are equipped (or taken off); potions
//! and food are drunk or eaten (their effects on the player, one taken);
//! a poison goes on the weapon in hand. TODO: torches (no hand for
//! them in the equip rules), ingredients (their first effect), scrolls
//! and books (no book menu) are not used yet.
//!
//! TODO: favourites are not saved; a load forgets them.

use std::collections::BTreeSet;
use std::time::Instant;

use sky_loadorder::GlobalFormId;
use sky_runtime::magic::{Cast, MagicKind};
use sky_runtime::{DefaultAction, Runtime};
use sky_ui::{ItemMenuEvent, ItemMenuKind, MenuItem, PlayerInfo, UiLayer};
use sky_world::World;
use sky_world::items::ItemType;

use crate::items::{
    Encumbrance, ItemCatalog, carried_weight, gold_of, max_carry_weight, menu_items, note_text,
    player_info, take_from, value_of,
};
use crate::names::Names;

/// What the items need of the game for a step.
pub struct ItemsContext<'a> {
    pub rt: &'a mut Runtime,
    pub world: &'a World<'static>,
    pub names: Option<&'a Names>,
    /// Who sees the player now (asked only when it steals).
    pub witnesses: &'a dyn Fn(&Runtime) -> Vec<GlobalFormId>,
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
}

/// What a step changed that the game shows elsewhere.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ItemsStep {
    /// References dropped into the world: to show.
    pub dropped: Vec<GlobalFormId>,
}

/// The player's items as the viewer shows them.
#[derive(Debug, Default)]
pub struct ItemsView {
    pub catalog: ItemCatalog,
    favorites: BTreeSet<GlobalFormId>,
    encumbrance: Encumbrance,
    /// The inventory revision last looked at.
    revision: Option<u64>,
    /// The container (or body) the container menu is open on.
    container: Option<GlobalFormId>,
    /// How long the last menu took to open.
    pub last_open: Option<std::time::Duration>,
}

impl ItemsView {
    /// Whether the player carries too much to run.
    pub fn over_encumbered(&self) -> bool {
        self.encumbrance.is_over()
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
            DefaultAction::PickUp | DefaultAction::Read => {
                let me = cx.rt.player();
                let Some(p) = cx.rt.pick_up(target, me) else {
                    return Activated::Nothing;
                };
                let item = self.catalog.get(cx.world, cx.names, p.form);
                let theft = p.owner.map(|owner| {
                    let value = value_of(item.as_deref(), p.stolen);
                    let seen = (cx.witnesses)(cx.rt);
                    cx.rt.report_theft(owner, value, &seen)
                });
                if let Some(ui) = ui {
                    let name = item.as_ref().map_or("", |i| i.name.as_str());
                    ui.notify(&note_text(name, p.count, true));
                }
                Activated::PickedUp {
                    form: p.form,
                    count: p.count,
                    theft,
                }
            }
            _ => Activated::Nothing,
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
        let Some(ui) = ui else {
            for (form, n) in cx.rt.inventory(container).items {
                eprintln!("container {:08x}: {n} of {:08x}", container.0, form.0);
            }
            return;
        };
        if ui.open_item_menu().is_some() {
            return;
        }
        let title = cx
            .rt
            .base_of(container)
            .and_then(|b| cx.names.and_then(|n| n.full(cx.world, b)))
            .unwrap_or_default();
        let (items, info) = self.lists(cx, Some(container));
        if let Some(m) = ui.item_menu(ItemMenuKind::Container) {
            m.open(&title, &items, &info);
            self.container = Some(container);
            self.last_open = Some(t.elapsed());
        }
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
        let mine = cx.rt.inventory(me);
        let mut items = Vec::new();
        if let Some(c) = container {
            let stealing = !cx.rt.is_dead(c) && cx.rt.stolen_from(c, me).is_some();
            let theirs = cx.rt.inventory(c);
            items = menu_items(
                &mut self.catalog,
                cx.world,
                cx.names,
                &theirs,
                true,
                stealing,
                gold,
                &self.favorites,
            );
        }
        items.extend(menu_items(
            &mut self.catalog,
            cx.world,
            cx.names,
            &mine,
            false,
            false,
            gold,
            &self.favorites,
        ));
        let info = player_info(&mut self.catalog, cx.world, cx.names, cx.rt);
        (items, info)
    }

    /// One frame: the menus' events, scripts' equip requests and item
    /// notes, and (when an inventory changed) the open menu and the
    /// player's carry weight.
    pub fn update(&mut self, cx: &mut ItemsContext<'_>, mut ui: Option<&mut UiLayer>) -> ItemsStep {
        let mut step = ItemsStep::default();
        let events = ui.as_deref_mut().map(UiLayer::take_item_events);
        for (kind, e) in events.into_iter().flatten() {
            self.menu_event(cx, ui.as_deref_mut(), kind, e, &mut step);
        }
        for (actor, form, on) in cx.rt.take_equip_requests() {
            // The runtime marked it; what it takes off follows the rules.
            if on
                && let Ok(off) =
                    crate::inventory::displaced(cx.world, &cx.rt.inventory(actor), form)
            {
                for o in off {
                    cx.rt.set_equipped(actor, o, false);
                }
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
            ItemMenuKind::Inventory => None,
            ItemMenuKind::Container => self.container,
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
            ItemMenuEvent::Use { id } => self.use_item(cx, GlobalFormId(id)),
            ItemMenuEvent::Drop { id, count } => {
                if let Some(r) = cx.rt.drop_item(me, GlobalFormId(id), count) {
                    step.dropped.push(r);
                }
            }
            ItemMenuEvent::Take { id, count } => {
                if let Some(c) = self.container {
                    self.take(cx, c, GlobalFormId(id), count);
                }
            }
            ItemMenuEvent::Store { id, count } => {
                if let Some(c) = self.container {
                    let form = GlobalFormId(id);
                    if cx.rt.inventory(me).equipped.contains(&form)
                        && cx.rt.item_count(me, form) <= count
                    {
                        crate::inventory::unequip(cx.rt, me, form);
                    }
                    cx.rt.transfer(me, c, form, count);
                }
            }
            ItemMenuEvent::TakeAll => {
                if let Some(c) = self.container {
                    let items: Vec<_> = cx.rt.inventory(c).items.into_iter().collect();
                    for (form, n) in items {
                        let playable = self
                            .catalog
                            .get(cx.world, cx.names, form)
                            .is_some_and(|i| i.info.playable);
                        if playable {
                            self.take(cx, c, form, n);
                        }
                    }
                }
            }
            ItemMenuEvent::Favorite { id } => {
                let form = GlobalFormId(id);
                if !self.favorites.remove(&form) {
                    self.favorites.insert(form);
                }
                if let Some(ui) = ui {
                    self.refresh(cx, ui);
                }
            }
            ItemMenuEvent::Closed => {
                if kind == ItemMenuKind::Container {
                    self.container = None;
                }
            }
        }
    }

    /// The player takes from `container`; a theft is reported.
    fn take(
        &mut self,
        cx: &mut ItemsContext<'_>,
        container: GlobalFormId,
        form: GlobalFormId,
        n: u32,
    ) {
        let t = take_from(cx.rt, container, form, n);
        if let Some(owner) = t.owner.filter(|_| t.count > 0) {
            let item = self.catalog.get(cx.world, cx.names, form);
            let value = value_of(item.as_deref(), t.count);
            let seen = (cx.witnesses)(cx.rt);
            if let Some((faction, gold)) = cx.rt.report_theft(owner, value, &seen) {
                eprintln!("theft: {gold} gold bounty with {:08x}", faction.0);
            }
        }
    }

    /// Uses the player's `form` (see the module docs).
    fn use_item(&mut self, cx: &mut ItemsContext<'_>, form: GlobalFormId) {
        let me = cx.rt.player();
        if cx.rt.item_count(me, form) == 0 {
            return;
        }
        let Some(item) = self.catalog.get(cx.world, cx.names, form) else {
            return;
        };
        match item.info.kind {
            ItemType::Weapon | ItemType::Armor | ItemType::Ammo => {
                if cx.rt.inventory(me).equipped.contains(&form) {
                    crate::inventory::unequip(cx.rt, me, form);
                } else if let Err(e) = crate::inventory::equip(cx.world, cx.rt, me, form) {
                    eprintln!("equip {:08x}: {e}", form.0);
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
                cx.rt.remove_item(me, form, 1);
            }
            ItemType::Poison => {
                let poison = cx
                    .rt
                    .magic_item(form)
                    .is_some_and(|m| m.kind == MagicKind::Poison);
                if poison && cx.rt.poison_weapon(me, form) {
                    cx.rt.remove_item(me, form, 1);
                }
            }
            // TODO: torches, ingredients, scrolls, books (see the
            // module docs).
            _ => eprintln!("use {:08x}: not yet", form.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use sky_papyrus::{MemoryLog, MemorySource};
    use sky_world::item_fixture::*;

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
}
