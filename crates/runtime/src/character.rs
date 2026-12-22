//! The character the player made in character creation: race, sex and
//! name, and what the race gives ([`crate::Runtime::set_player_look`]).
//!
//! The `Player` record (`NPC_` 0x7) stays what it is; a chosen [`Look`]
//! stands for its race and sex in every question about the player
//! (`GetRace`, `GetIsRace`, `GetSex`, the voice, the pronouns).
//!
//! Choosing a race moves the player from the old race's gifts to the new
//! one's (`RACE` `DATA` and `SPLO`, xEdit): the starting health, magicka
//! and stamina, the skill boosts, the regeneration and the unarmed damage
//! and reach move by the difference, so that what the player gained since
//! stays; the old race's spells go and the new one's come.
//!
//! `Game.ShowRaceMenu` asks the host for the menu
//! ([`crate::Runtime::take_race_menu_request`]) and returns at once; the
//! menu pauses the world, so a script's `Utility.Wait` after the call
//! (the vanilla `MQ101` has one) ends after it closes.
//! `ShowLimitedRaceMenu` (the face sculptor) is not done.
//!
//! TODO(unverified): that the original moves the values by the difference,
//! that it sends `OnRaceSwitchComplete` to the player when the menu changes
//! the race, and whether its scripts go on only after the menu closes.

use sky_loadorder::GlobalFormId;
use sky_world::actor_stats::FIRST_SKILL_AV;
use sky_world::actors::{ActorRecords, Form, RaceInfo};

use crate::actor_values::{HEALTH, MAGICKA, NAMES, STAMINA};
use crate::state::State;

/// The name's characters at most: the menu's text field takes 26
/// (`interface/racesex_menu.swf`).
pub const MAX_NAME: usize = 26;

/// `RACE` `DATA` flag: playable (xEdit).
const PLAYABLE: u32 = 0x1;

/// A race and a sex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub race: GlobalFormId,
    pub female: bool,
}

/// What the player chose; the default is what the records say and no name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Character {
    pub look: Option<Look>,
    pub name: String,
}

impl Character {
    /// What a saved character must satisfy.
    pub fn check(&self) -> Result<(), &'static str> {
        if self.name.chars().count() > MAX_NAME || self.name.chars().any(char::is_control) {
            return Err("a character name that no menu takes");
        }
        Ok(())
    }
}

impl State {
    pub(crate) fn race_info(&self, race: GlobalFormId) -> Option<RaceInfo> {
        match ActorRecords::form(&*self.world, race)? {
            Form::Race(r) => Some(r),
            _ => None,
        }
    }

    /// The races the load order lets the player choose, by FormID.
    pub(crate) fn playable_races(&self) -> Vec<GlobalFormId> {
        let mut races = self.world.ids_with_signature(*b"RACE");
        races.retain(|&r| {
            self.race_info(r)
                .and_then(|r| r.data)
                .is_some_and(|d| d.flags & PLAYABLE != 0)
        });
        races
    }

    /// Makes the player of `look`; true when the race or the sex changed.
    /// A form that is not a race changes nothing.
    pub(crate) fn set_player_look(&mut self, look: Look) -> bool {
        let player = self.player;
        let Some(new) = self.race_info(look.race) else {
            return false;
        };
        let was = self.actor_race(player);
        let female = self.actor_is_female(player).unwrap_or(false);
        if was == Some(look.race) && female == look.female {
            return false;
        }
        // Made from the records before the look stands for them.
        self.actor_state(player);
        self.actor_values(player);
        self.character.look = Some(look);
        if was == Some(look.race) {
            return true;
        }
        let old = was.and_then(|r| self.race_info(r)).unwrap_or_default();
        let (from, to) = (old.data.unwrap_or_default(), new.data.unwrap_or_default());
        let mut moved = vec![
            (HEALTH, to.starting_health - from.starting_health),
            (MAGICKA, to.starting_magicka - from.starting_magicka),
            (STAMINA, to.starting_stamina - from.starting_stamina),
            ("healrate", to.health_regen - from.health_regen),
            ("magickarate", to.magicka_regen - from.magicka_regen),
            ("staminarate", to.stamina_regen - from.stamina_regen),
            ("unarmeddamage", to.unarmed_damage - from.unarmed_damage),
            ("unarmedreach", to.unarmed_reach - from.unarmed_reach),
        ];
        for (data, sign) in [(from, -1.0), (to, 1.0)] {
            for (av, boost) in data.skill_boosts {
                let at = usize::from(av);
                if (FIRST_SKILL_AV as usize..FIRST_SKILL_AV as usize + 18).contains(&at) {
                    moved.push((NAMES[at], sign * f32::from(boost)));
                }
            }
        }
        for (name, by) in moved {
            if by != 0.0
                && by.is_finite()
                && let Some(base) = self.actor_values(player).map(|v| v.state(name).base)
            {
                self.av_set_base(player, name, base + by);
            }
        }
        for &s in old.spells.iter().filter(|s| !new.spells.contains(s)) {
            self.remove_spell(player, s);
        }
        for &s in &new.spells {
            self.add_spell(player, s);
        }
        true
    }
}
