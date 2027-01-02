//! Bound weapons: the Bound Weapon archetype puts the effect's `WEAP`
//! (its associated item, "Bound Weapon" in xEdit's names, TES5Edit
//! 34846d81) in the caster's hand for the effect's time.
//!
//! UESP "Skyrim:Bound Weapon": the weapon appears in the hand the spell
//! was cast from, the left one for a dual cast, a bow or a battleaxe
//! takes both; sheathing it, or putting another weapon or spell in its
//! hand, dispels it. The bow's arrows are the effect's script's
//! (`BoundBowEffectScript`). Its record is not playable, so no menu
//! lists it, drops it or trades it.
//!
//! TODO(unverified): that what the hands held at the cast (the spell
//! itself, a shield, the arrows) comes back when it ends.

use sky_loadorder::GlobalFormId;
use sky_world::actors::{ActorRecords, Form, SHIELD_SLOT};

use crate::magic::{HAND_LEFT, HAND_RIGHT};
use crate::state::State;

/// `WeapTypeBoundArrow` (`Skyrim.esm`), on the bound bow's arrows.
const BOUND_ARROW_KEYWORD: u32 = 0x0010_D501;

/// A weapon in a hand for as long as its effect lasts, and what was
/// there before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundWeapon {
    /// The effect's id ([`crate::magic::ActiveEffect`]).
    pub effect: u32,
    pub actor: GlobalFormId,
    pub weapon: GlobalFormId,
    /// A bow or two-handed weapon: both hands.
    pub both: bool,
    /// A one-handed one in the left hand.
    pub left: bool,
    /// What the hands it took held (left, right): weapons and spells.
    pub items: [Option<GlobalFormId>; 2],
    pub spells: [Option<GlobalFormId>; 2],
    pub shield: Option<GlobalFormId>,
    pub ammo: Option<GlobalFormId>,
}

impl BoundWeapon {
    fn takes(&self, hand: usize) -> bool {
        self.both || self.left == (hand == HAND_LEFT)
    }

    /// The hand the weapon itself is in.
    fn hand(&self) -> usize {
        if self.left && !self.both {
            HAND_LEFT
        } else {
            HAND_RIGHT
        }
    }
}

impl State {
    /// The game says which hand `actor`'s cast goes out from, and `None`
    /// once it has gone.
    pub(crate) fn set_cast_hand(&mut self, cast: Option<(GlobalFormId, usize)>) {
        self.magic.cast_hand = cast;
    }

    /// Which hand a bound spell `source` is cast from: the left for a
    /// dual cast, else the one the game says, else the left when only it
    /// holds the spell.
    pub(crate) fn bound_left(&self, actor: GlobalFormId, source: GlobalFormId, dual: bool) -> bool {
        if let Some((_, hand)) = self.magic.cast_hand.filter(|c| c.0 == actor) {
            return dual || hand == HAND_LEFT;
        }
        let holds = |h| self.equipped_spell(actor, h) == Some(source);
        dual || holds(HAND_LEFT) && !holds(HAND_RIGHT)
    }

    /// Puts `weapon` in `actor`'s hand for the effect `effect` of the
    /// item `source`.
    pub(crate) fn bind_weapon(
        &mut self,
        effect: u32,
        actor: GlobalFormId,
        weapon: GlobalFormId,
        source: GlobalFormId,
        dual: bool,
    ) {
        let Some(Form::Weapon(w)) = self.world.form(weapon) else {
            return;
        };
        let both = matches!(w.animation_type, 5..=7 | 9);
        let left = !both && self.bound_left(actor, source, dual);
        // A bound weapon in a hand this one takes ends first: what it
        // took comes back, and that is what this one remembers.
        let old: Vec<u32> = (self.magic.bound.iter())
            .filter(|o| o.actor == actor)
            .filter(|o| {
                [HAND_LEFT, HAND_RIGHT]
                    .into_iter()
                    .any(|h| o.takes(h) && (both || left == (h == HAND_LEFT)))
            })
            .map(|o| o.effect)
            .collect();
        if !old.is_empty() {
            self.dispel_where(actor, |e| old.contains(&e.id));
        }
        self.fill_inventory(actor);
        if self.give_quietly(actor, weapon, 1, 0) == 0 {
            return;
        }
        let mut b = BoundWeapon {
            effect,
            actor,
            weapon,
            both,
            left,
            items: [None; 2],
            spells: [None; 2],
            shield: None,
            ammo: None,
        };
        let inv = self.inventory(actor);
        for f in inv.equipped.iter().copied() {
            match self.world.form(self.base_item(f)) {
                Some(Form::Armor(a)) if a.slots & SHIELD_SLOT != 0 && (both || left) => {
                    b.shield = Some(f);
                }
                Some(Form::Ammo(_)) => b.ammo = Some(f),
                _ => {}
            }
        }
        for h in [HAND_LEFT, HAND_RIGHT] {
            if b.takes(h) {
                b.items[h] = inv.hands[h];
                b.spells[h] = self.equipped_spell(actor, h);
            }
        }
        for h in [HAND_LEFT, HAND_RIGHT] {
            if b.takes(h) {
                self.equip_spell(actor, h, None);
                self.set_hand(actor, h, None);
            }
        }
        if let Some(s) = b.shield {
            self.set_equipped(actor, s, false);
        }
        self.set_hand(actor, b.hand(), Some(weapon));
        self.magic.bound.push(b);
    }

    /// Whether `weapon` in `actor`'s hands is a spell's.
    pub fn is_bound_weapon(&self, actor: GlobalFormId, weapon: GlobalFormId) -> bool {
        let mut bound = self.magic.bound.iter();
        bound.any(|b| b.actor == actor && b.weapon == weapon)
    }

    /// A bound bow's arrow: nobody picks it up or finds it on a body
    /// (UESP "Skyrim:Bound Weapon").
    pub fn is_bound_arrow(&mut self, ammo: GlobalFormId) -> bool {
        let record = self.base_item(ammo);
        self.has_keyword(record, GlobalFormId::new(0, BOUND_ARROW_KEYWORD))
    }

    /// What `actor`'s inventory has in its hands, without copying it.
    fn weapons_in(&self, actor: GlobalFormId) -> [Option<GlobalFormId>; 2] {
        let inv = self.inventories.by_holder.get(&actor);
        inv.map_or([None; 2], |i| i.hands)
    }

    /// Whether the hands `b` took still hold its weapon and nothing else.
    fn bound_held(&self, b: &BoundWeapon) -> bool {
        let hands = self.weapons_in(b.actor);
        [HAND_LEFT, HAND_RIGHT]
            .into_iter()
            .filter(|&h| b.takes(h))
            .all(|h| {
                hands[h] == (h == b.hand()).then_some(b.weapon)
                    && self.equipped_spell(b.actor, h).is_none()
            })
    }

    /// The effect `effect` ended: its weapon goes, and what was held
    /// comes back unless something else took its place.
    pub(crate) fn unbind_weapon(&mut self, effect: u32) {
        let Some(i) = self.magic.bound.iter().position(|b| b.effect == effect) else {
            return;
        };
        let b = self.magic.bound.remove(i);
        let intact = self.bound_held(&b);
        // Out of its hand first: one of two would else be taken out of
        // the other.
        if self.weapons_in(b.actor)[b.hand()] == Some(b.weapon) {
            self.set_hand(b.actor, b.hand(), None);
        }
        self.remove_item(b.actor, b.weapon, 1);
        if !intact || self.reference(b.actor).is_some_and(|r| r.dead) {
            return;
        }
        for h in [HAND_LEFT, HAND_RIGHT] {
            if let Some(f) = b.items[h] {
                self.set_hand(b.actor, h, Some(f));
            }
            if let Some(s) = b.spells[h] {
                self.equip_spell(b.actor, h, Some(s));
            }
        }
        if let Some(s) = b.shield {
            self.set_equipped(b.actor, s, true);
        }
        if b.both
            && let Some(ammo) = b.ammo
            && self.item_count(b.actor, ammo) > 0
        {
            let mut on: Vec<GlobalFormId> = self.inventory(b.actor).equipped.into_iter().collect();
            on.retain(|&f| matches!(self.world.form(self.base_item(f)), Some(Form::Ammo(_))));
            // Others put on since were chosen for the bound bow: they stay.
            if on.iter().any(|&f| !self.is_bound_arrow(f)) {
                return;
            }
            for f in on {
                self.set_equipped(b.actor, f, false);
            }
            self.set_equipped(b.actor, ammo, true);
        }
    }

    /// Bound weapons put down, dropped from the hand or swapped for
    /// something else: their effects end.
    pub(crate) fn check_bound(&mut self) {
        // From the end: a dispel takes its entry out.
        for i in (0..self.magic.bound.len()).rev() {
            let Some(&b) = self.magic.bound.get(i) else {
                continue;
            };
            if !self.bound_held(&b) {
                self.dispel_where(b.actor, |e| e.id == b.effect);
            }
        }
    }

    /// `actor` put its weapons away: its bound ones are dispelled.
    pub fn sheathe_bound(&mut self, actor: GlobalFormId) {
        let ids: Vec<u32> = self
            .magic
            .bound
            .iter()
            .filter(|b| b.actor == actor)
            .map(|b| b.effect)
            .collect();
        if !ids.is_empty() {
            self.dispel_where(actor, |e| ids.contains(&e.id));
        }
    }
}
