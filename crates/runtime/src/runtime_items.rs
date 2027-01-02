//! The runtime's side of items: sending the inventory events scripts
//! wait for, and what the game calls to fill, pick up, drop and move
//! items ([`crate::items`], [`crate::inventory`]).

use sky_loadorder::GlobalFormId;
use sky_papyrus::{Handle, Value};

use crate::handle::{alias_handle, form_handle};
use crate::inventory::{InventoryEvent, ItemNote};
use crate::items::PickedUp;
use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// Whether a script with `filters` (`AddInventoryEventFilter`) hears of
/// `form`: always without filters, else when one is the form or a form
/// list holding it.
fn passes(st: &mut State, filters: &[GlobalFormId], form: GlobalFormId) -> bool {
    filters.is_empty()
        || filters.iter().any(|&f| {
            f == form
                || (st.form_type(f) == "FormList"
                    && st.form_list(f).is_some_and(|l| l.contains(&form)))
        })
}

impl Runtime {
    /// Sends the inventory events queued since the last update; returns
    /// how many handlers were queued.
    pub(crate) fn sync_inventory(&mut self) -> usize {
        let events: Vec<InventoryEvent> = {
            let mut st = lock(&self.shared);
            if st.inventories.events.is_empty() {
                return 0;
            }
            st.inventories.events.drain(..).collect()
        };
        let mut n = 0;
        for e in events {
            n += self.send_inventory_event(e);
        }
        n
    }

    fn send_inventory_event(&mut self, e: InventoryEvent) -> usize {
        let value = |rt: &Runtime, id: Option<GlobalFormId>| {
            id.map_or(Value::None, |id| lock(&rt.shared).form_value(id))
        };
        match e {
            InventoryEvent::Added {
                holder,
                form,
                count,
                item_ref,
                source,
            } => {
                let args = vec![
                    value(self, Some(form)),
                    Value::Int(count.min(i32::MAX as u32) as i32),
                    value(self, item_ref),
                    value(self, source),
                ];
                self.send_filtered(holder, form, "OnItemAdded", args)
            }
            InventoryEvent::Removed {
                holder,
                form,
                count,
                item_ref,
                dest,
            } => {
                let args = vec![
                    value(self, Some(form)),
                    Value::Int(count.min(i32::MAX as u32) as i32),
                    value(self, item_ref),
                    value(self, dest),
                ];
                self.send_filtered(holder, form, "OnItemRemoved", args)
            }
            InventoryEvent::ContainerChanged { item_ref, new, old } => {
                // One just made has no script instance yet.
                self.attach_form(item_ref);
                let args = vec![value(self, new), value(self, old)];
                self.send_event(item_ref, "OnContainerChanged", args)
            }
            InventoryEvent::Gone { item_ref } => {
                self.delete_reference(item_ref);
                0
            }
            InventoryEvent::Equipped {
                actor,
                form,
                item_ref,
                on,
            } => {
                let (to_actor, to_item) = if on {
                    ("OnObjectEquipped", "OnEquipped")
                } else {
                    ("OnObjectUnequipped", "OnUnequipped")
                };
                let args = vec![value(self, Some(form)), value(self, item_ref)];
                let mut n = self.send_to_actor(actor, to_actor, args);
                if let Some(r) = item_ref {
                    let a = value(self, Some(actor));
                    n += self.send_event(r, to_item, vec![a]);
                }
                n
            }
        }
    }

    /// An inventory event to the scripts of `holder` and of the aliases
    /// holding it, each through its filters.
    fn send_filtered(
        &mut self,
        holder: GlobalFormId,
        form: GlobalFormId,
        name: &str,
        args: Vec<Value>,
    ) -> usize {
        let aliases = lock(&self.shared).aliases_holding(holder);
        let handles: Vec<Handle> = std::iter::once(form_handle(holder))
            .chain(aliases.into_iter().map(alias_handle))
            .collect();
        let mut n = 0;
        for h in handles {
            let Some(scripts) = self.attached.get(&h).cloned() else {
                continue;
            };
            for script in scripts {
                let hears = {
                    let mut st = lock(&self.shared);
                    let filters = st.inventory_filters(h, &script);
                    passes(&mut st, &filters, form)
                };
                if hears {
                    n += self.vm.send_event_to(h, &script, name, args.clone());
                }
            }
        }
        n
    }

    // ------------------------------------------------------------- game

    /// Moves what `holder`'s record gives it into its inventory, once
    /// ([`crate::items`]).
    pub fn fill_inventory(&mut self, holder: GlobalFormId) {
        lock(&self.shared).fill_inventory(holder)
    }

    /// What `holder` carries, its record's items too when they were not
    /// moved in yet; nothing is stored.
    pub fn peek_inventory(&self, holder: GlobalFormId) -> crate::inventory::Inventory {
        lock(&self.shared).peek_inventory(holder)
    }

    /// `taker` picks up the placed item `r` (see [`crate::items`]).
    pub fn pick_up(&mut self, r: GlobalFormId, taker: GlobalFormId) -> Option<PickedUp> {
        let mut st = lock(&self.shared);
        let picked = st.pick_up(r, taker)?;
        if taker == st.player {
            st.story_picked_up(picked.form, picked.stolen > 0);
        }
        Some(picked)
    }

    /// `holder` drops `count` of `form`; the reference standing for them
    /// (placed where the holder is).
    pub fn drop_item(
        &mut self,
        holder: GlobalFormId,
        form: GlobalFormId,
        count: u32,
    ) -> Option<GlobalFormId> {
        let mut st = lock(&self.shared);
        let item = st.drop_item(holder, form, count)?;
        if holder == st.player {
            st.story_dropped(item, form);
        }
        Some(item)
    }

    /// New references to `form` at `at` (`PlaceAtMe`).
    pub fn place_at(
        &mut self,
        form: GlobalFormId,
        at: GlobalFormId,
        count: u32,
    ) -> Option<GlobalFormId> {
        lock(&self.shared).place_at(form, at, count, false)
    }

    /// Moves up to `count` of `form` from `from` to `to`, stolen ones
    /// staying stolen; returns how many moved. Scripts are told.
    pub fn transfer(
        &mut self,
        from: GlobalFormId,
        to: GlobalFormId,
        form: GlobalFormId,
        count: u32,
    ) -> u32 {
        let mut st = lock(&self.shared);
        let moved = st.transfer(from, to, form, count);
        if moved > 0 {
            st.story_moved(from, to, form, false);
        }
        moved
    }

    /// Like [`Runtime::transfer`], the items marked stolen on the way
    /// (taken from what someone owns).
    pub fn transfer_stolen(
        &mut self,
        from: GlobalFormId,
        to: GlobalFormId,
        form: GlobalFormId,
        count: u32,
    ) -> u32 {
        let mut st = lock(&self.shared);
        let moved = st.transfer_stolen(from, to, form, count);
        if moved > 0 {
            st.story_moved(from, to, form, true);
        }
        moved
    }

    /// Whom taking from `r` steals from, when `taker` is the player and
    /// it is stealing ([`crate::items`]).
    pub fn stolen_from(&self, r: GlobalFormId, taker: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).stolen_from(r, taker)
    }

    /// Whether `actor` may take what `r` is for its own use: no one owns
    /// it, or the actor or a faction of its does.
    pub fn may_use(&self, actor: GlobalFormId, r: GlobalFormId) -> bool {
        lock(&self.shared).may_use(actor, r)
    }

    /// Gives the reference `r` to `owner` (an `NPC_` or a `FACT`; none:
    /// no one), as `SetActorOwner` and `SetFactionOwner` do.
    pub fn give_reference(&mut self, r: GlobalFormId, owner: Option<GlobalFormId>) {
        lock(&self.shared).give_reference(r, owner)
    }

    /// The base object of the reference `r`.
    pub fn base_of(&self, r: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).reference(r).and_then(|s| s.base)
    }

    /// How many items the placed reference `r` stands for.
    pub fn stack_size(&mut self, r: GlobalFormId) -> u32 {
        lock(&self.shared).stack_size(r)
    }

    /// Whether `r` was picked up (it is in an inventory).
    pub fn is_held(&self, r: GlobalFormId) -> bool {
        lock(&self.shared).is_held(r)
    }

    /// Whether `holder`'s record contents were moved in.
    pub fn is_filled(&self, holder: GlobalFormId) -> bool {
        lock(&self.shared).is_filled(holder)
    }

    /// The player stole things worth `value` from `owner` and
    /// `witnesses` saw it (see [`crate::items`]): the faction and the
    /// bounty added.
    pub fn report_theft(
        &mut self,
        owner: GlobalFormId,
        value: f32,
        witnesses: &[GlobalFormId],
    ) -> Option<(GlobalFormId, u32)> {
        lock(&self.shared).report_theft(owner, value, witnesses)
    }

    /// Sets what containers roll their leveled lists with: once, for a
    /// new game (a load brings the saved one).
    pub fn set_item_seed(&mut self, seed: u64) {
        lock(&self.shared).inventories.seed = seed;
    }

    /// What the HUD is to say of items scripts gave the player or took
    /// ("Iron Sword added"), oldest first.
    pub fn take_item_notes(&mut self) -> Vec<ItemNote> {
        lock(&self.shared).take_item_notes()
    }

    /// `EquipItem`/`UnequipItem` from scripts since the last take: actor,
    /// item, on. The runtime marked it; what else it takes off is the
    /// game's to work out.
    pub fn take_equip_requests(&mut self) -> Vec<(GlobalFormId, GlobalFormId, bool)> {
        lock(&self.shared).take_equip_requests()
    }
}
