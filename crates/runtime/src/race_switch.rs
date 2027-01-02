//! `Actor.SetRace` on the player, and the beast form the transformation
//! scripts put up (`Game.SetBeastForm`). No other actor changes race yet.
//!
//! The race given stands over the character's own (character creation's
//! or the record's), which stays and comes back with `SetRace(None)` or
//! the own race named (CK wiki "SetRace - Actor"). The new race's spells
//! replace the old one's, and the starting health, magicka, stamina,
//! regeneration and unarmed values move by the difference, so what was
//! lost or gained since stays ([`crate::character`]). The skill boosts
//! stay: skills are the character's. A race given to the dead is not
//! taken ("can only be used on living NPCs", the same page).
//!
//! What was worn at the switch to another body is put on again at the way back,
//! as far as it is still carried: the shipped
//! `PlayerWerewolfChangeScript` removes its transition skin first because
//! `SetRace` "stored all equipped items". The script itself takes them
//! off (`UnequipAll`).
//!
//! The own race's vampire race (`PlayerVampireQuestScript`) is the same
//! person: the clothes stay as they are, a beast form goes back to it too,
//! and the character's own body and face stay drawn.
//! TODO(unverified): a vampire's own head parts and eyes are not drawn
//! (#516).
//!
//! TODO(unverified): that the values move by the difference, that skills
//! stay, and that a weapon goes back to the hand it was in.

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::natives::{Native, boolean, form_arg, this_ref};
use crate::state::{Command, State};

/// Worn things remembered at most.
pub const MAX_WORN: usize = 64;
/// Bodies remembered as eaten at most: the oldest go first.
pub const MAX_EATEN: usize = 1024;

/// The player's switched race.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RaceSwitch {
    /// The race standing over the character's own.
    pub race: Option<GlobalFormId>,
    /// What was worn when the character's own body was left.
    pub worn: Vec<GlobalFormId>,
    /// `Game.SetBeastForm`: a werewolf or vampire lord, as the menus and
    /// activation see it.
    pub beast: bool,
    /// The bodies fed on (`HasBeenEaten`), the oldest first.
    /// TODO(unverified): when the original marks one. Here it is as a
    /// choice runs at once from a perk that asks `HasBeenEaten`
    /// (`PlayerWerewolfFeed`). A choice picked from a box marks none:
    /// `DA04BloodHarvestPerk`'s blood is no feeding, and nothing tells it
    /// from `DA11Cannibalism`'s and `VampireFeed`'s, which are left.
    pub eaten: Vec<GlobalFormId>,
}

impl RaceSwitch {
    /// What a saved switch must satisfy.
    pub fn check(&self) -> Result<(), String> {
        let worn = &self.worn;
        if worn.len() > MAX_WORN || (1..worn.len()).any(|i| worn[..i].contains(&worn[i])) {
            return Err("worn things no race switch remembers".to_owned());
        }
        let mut seen = std::collections::HashSet::new();
        if self.eaten.len() > MAX_EATEN || !self.eaten.iter().all(|e| seen.insert(*e)) {
            return Err("eaten bodies no race switch remembers".to_owned());
        }
        Ok(())
    }
}

impl State {
    /// The character's own race, asked without the switch.
    fn own_race(&mut self) -> Option<GlobalFormId> {
        let over = self.race_switch.race.take();
        let own = self.actor_race(self.player);
        self.race_switch.race = over;
        own
    }

    /// Whether `race` is the character's `own` or its vampire race (the
    /// `Vampire` keyword, and the own race as its morph race).
    fn same_person(&self, race: GlobalFormId, own: GlobalFormId) -> bool {
        race == own
            || self.race_info(race).is_some_and(|r| {
                r.vampire
                    && self
                        .race_info(own)
                        .is_some_and(|o| o.morph_race == r.morph_race)
            })
    }

    /// Puts a saved switch in place; what is no race is dropped.
    pub(crate) fn restore_race_switch(&mut self, saved: &RaceSwitch) {
        self.race_switch = saved.clone();
        let race = saved.race.filter(|&r| self.race_info(r).is_some());
        self.race_switch.race = race;
        let own = self.own_race();
        self.race_body = race.filter(|&r| !own.is_some_and(|o| self.same_person(r, o)));
    }

    /// `SetRace` on the player: `race`, or (`None`) the character's own.
    /// False when nothing was taken.
    pub(crate) fn switch_player_race(&mut self, race: Option<GlobalFormId>) -> bool {
        let player = self.player;
        let was = self.actor_race(player);
        let own = self.own_race();
        let (Some(was), Some(to)) = (was, race.or(own)) else {
            return false;
        };
        if self.race_info(to).is_none() || self.is_dead(player) == Some(true) {
            return false;
        }
        if was == to {
            return true;
        }
        // Made from the records of the old race, before the new stands.
        self.actor_state(player);
        self.actor_values(player);
        self.fill_inventory(player);
        let other = |st: &Self, r| !own.is_some_and(|o| st.same_person(r, o));
        let (left, leaves) = (other(self, was), other(self, to));
        if leaves && !left {
            self.race_switch.worn = self.worn_forms(player);
        }
        self.race_switch.race = (Some(to) != own).then_some(to);
        self.race_body = leaves.then_some(to);
        self.move_race_gifts(Some(was), to, false);
        if left && !leaves {
            for form in std::mem::take(&mut self.race_switch.worn) {
                if self.item_count(player, form) > 0 && self.set_equipped(player, form, true) {
                    self.request_equip(player, form, true);
                }
            }
        }
        true
    }

    /// Whether the player's race wields nothing but its hands: no bit but
    /// the first of `RACE` `VNAM`'s thirteen equipment flags (xEdit). The
    /// werewolf's does; the vampire lord's has bit 10 beside it.
    pub(crate) fn hands_only(&mut self) -> bool {
        let Some(race) = self.actor_race(self.player) else {
            return false;
        };
        let flags = self.world.with_record(race, |_, body| {
            Subrecords::new(body.data())
                .filter_map(Result::ok)
                .find(|s| &s.signature.0 == b"VNAM")
                .and_then(|s| s.data.first_chunk().copied())
                .map(u32::from_le_bytes)
        });
        matches!(flags, Some(Ok(Some(f))) if f & 0x1fff == 1)
    }

    /// `body` was fed on.
    pub(crate) fn eat(&mut self, body: GlobalFormId) {
        let eaten = &mut self.race_switch.eaten;
        if !eaten.contains(&body) {
            if eaten.len() >= MAX_EATEN {
                eaten.remove(0);
            }
            eaten.push(body);
        }
    }

    /// `body` is whole again: alive, reset or gone.
    pub(crate) fn uneat(&mut self, body: GlobalFormId) {
        self.race_switch.eaten.retain(|&e| e != body);
    }

    /// What `actor` has equipped.
    fn worn_forms(&self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        let inventory = self.inventories.by_holder.get(&actor).into_iter();
        inventory
            .flat_map(|i| i.equipped.iter().copied())
            .take(MAX_WORN)
            .collect()
    }
}

/// `Actor.SetRace(akRace = None)`. The player is told the switch is over
/// (`OnRaceSwitchComplete`) once it is taken.
fn set_race(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    if actor == st.player && st.switch_player_race(form_arg(c, 0)) {
        st.commands.push_back(Command::RaceSwitched { actor });
    }
    Ok(Value::None)
}

/// `Game.SetBeastForm(abEntering)`.
fn set_beast_form(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    st.race_switch.beast = boolean(c, 0, true);
    Ok(Value::None)
}

/// `Actor.UnequipAll()`.
fn unequip_all(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let actor = this_ref(st, c)?;
    if st.is_actor(actor) {
        st.fill_inventory(actor);
        for form in st.worn_forms(actor) {
            st.set_equipped(actor, form, false);
            st.request_equip(actor, form, false);
        }
    }
    Ok(Value::None)
}

pub(crate) const NATIVES: [(&str, &str); 3] = [
    ("Actor", "SetRace"),
    ("Actor", "UnequipAll"),
    ("Game", "SetBeastForm"),
];

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Actor", "SetRace") => set_race,
        ("Actor", "UnequipAll") => unequip_all,
        ("Game", "SetBeastForm") => set_beast_form,
        _ => return None,
    })
}
