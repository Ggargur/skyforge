//! What scripts hear of a thing used: `OnOpen(akActionRef)` and
//! `OnClose(akActionRef)` of a container (CK wiki "OnOpen -
//! ObjectReference", "OnClose - ObjectReference"; doors send theirs from
//! [`crate::Runtime::activate`]).
//!
//! A container is open while its menu is: the host says when it opens and
//! closes it. A script's `Activate` opens no menu here and sends neither.
//! TODO(unverified): the pages speak of the object having finished
//! opening or closing, not of the menu. Bodies send neither: they are not
//! opened, and no script of the masters waits for it on one.
//!
//! `OnSpellCast(akSpell)`: someone cast (CK wiki "OnSpellCast -
//! ObjectReference": a spell, enchantment, potion or ingredient; once for
//! a concentration spell, as it begins; not for a script's `Cast`). The
//! host says who cast what: hands, staffs and scrolls, powers, potions,
//! food and ingredients, and for a shout the spell of the words shouted,
//! which is what the game's `MQ104PlayerScript`, `MGBridgePlayerQuest`
//! and `DLC1LD_ForgemasterBossBattle` compare `akSpell` with.
//! TODO(unverified): the page says that for a shout `akSpell` "must be
//! assigned to a shout", which those scripts do not bear out; the shout
//! is not sent. A weapon's enchantment striking sends nothing.
//!
//! It goes to the caster's scripts, the aliases holding it, then the
//! scripts of the magic effects on it.
//!
//! `OnSit(akFurniture)` and `OnGetUp(akFurniture)`: an actor is on a
//! piece of furniture, or off it (CK wiki "OnSit - Actor", "OnGetUp -
//! Actor"), in the same order. The host says when: it sits once it holds
//! the marker's pose, and gets up as it leaves it.
//!
//! `OnPlayerLoadGame()`: a save was loaded (CK wiki "OnPlayerLoadGame -
//! Actor": to the player alone, not for a new game), in the same order.
//!
//! A potion, food or ingredient the player uses is also equipped
//! (`OnObjectEquipped` with no reference; "OnObjectEquipped - Actor"
//! counts consumables).

use sky_loadorder::GlobalFormId;

use crate::Runtime;
use crate::natives::lock;

impl Runtime {
    /// `by` has opened the container menu of `container`.
    pub fn container_opened(&mut self, container: GlobalFormId, by: GlobalFormId) -> usize {
        self.container_event(container, by, "OnOpen")
    }

    /// The menu of `container`, which `by` had open, has closed.
    pub fn container_closed(&mut self, container: GlobalFormId, by: GlobalFormId) -> usize {
        // What was taken or left in it is told before: the menu was open.
        self.sync_inventory();
        self.container_event(container, by, "OnClose")
    }

    /// `caster` has cast `spell` (see the module docs). Not for what a
    /// script casts.
    pub fn spell_was_cast(&mut self, caster: GlobalFormId, spell: GlobalFormId) {
        lock(&self.shared).story_cast(caster, spell);
        let spell = self.activator_value(Some(spell));
        self.send_to_actor(caster, "OnSpellCast", vec![spell]);
    }

    /// `actor` is on `furniture` now.
    pub fn actor_sat(&mut self, actor: GlobalFormId, furniture: GlobalFormId) {
        let on = self.activator_value(Some(furniture));
        self.send_to_actor(actor, "OnSit", vec![on]);
    }

    /// `actor` is off `furniture`, which it was on.
    pub fn actor_got_up(&mut self, actor: GlobalFormId, furniture: GlobalFormId) {
        let off = self.activator_value(Some(furniture));
        self.send_to_actor(actor, "OnGetUp", vec![off]);
    }

    /// A save has been loaded into this runtime.
    pub fn player_loaded_game(&mut self) {
        let me = self.player();
        self.send_to_actor(me, "OnPlayerLoadGame", Vec::new());
    }

    /// The player has used up one `item`, a potion, food or ingredient:
    /// cast, and equipped.
    pub fn player_consumed(&mut self, item: GlobalFormId) {
        let me = self.player();
        self.spell_was_cast(me, item);
        lock(&self.shared).note_consumed(me, item);
    }

    fn container_event(&mut self, container: GlobalFormId, by: GlobalFormId, name: &str) -> usize {
        // An actor's menu (a body, a pocket, a follower) opens no object.
        let is_actor = lock(&self.shared)
            .reference(container)
            .is_none_or(|r| r.signature == *b"ACHR");
        if is_actor {
            return 0;
        }
        let by = self.activator_value(Some(by));
        self.send_event(container, name, vec![by])
    }
}
