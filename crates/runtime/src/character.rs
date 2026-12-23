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
use sky_records::actors::{HeadPartType, head_part_flags};
use sky_world::actor_stats::FIRST_SKILL_AV;
pub use sky_world::actors::Features;
use sky_world::actors::{ActorRecords, Form, NpcInfo, RaceInfo, offered_part};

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

/// Choices of one kind listed at most (modded lists).
const MAX_CHOICES: usize = 256;

/// What character creation lets the player choose besides race, sex and
/// weight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    Part(HeadPartType),
    HairColor,
    /// The face's texture set.
    Complexion,
}

/// The head part types offered, in the menu's order.
pub const FEATURES: [Feature; 7] = [
    Feature::Part(HeadPartType::Hair),
    Feature::HairColor,
    Feature::Part(HeadPartType::FacialHair),
    Feature::Part(HeadPartType::Eyes),
    Feature::Part(HeadPartType::Eyebrows),
    Feature::Part(HeadPartType::Scar),
    Feature::Complexion,
];

/// The forms a race and sex may choose for one [`Feature`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choices {
    pub feature: Feature,
    pub forms: Vec<GlobalFormId>,
    /// The worn one's place in `forms`.
    pub at: usize,
}

/// What the player chose; the default is what the records say and no name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Character {
    pub look: Option<Look>,
    pub name: String,
    pub features: Features,
}

impl Character {
    /// What a saved character must satisfy.
    pub fn check(&self) -> Result<(), &'static str> {
        if self.name.chars().count() > MAX_NAME || self.name.chars().any(char::is_control) {
            return Err("a character name that no menu takes");
        }
        let parts = &self.features.head_parts;
        if self.features.weight.is_some_and(|w| w > 100) {
            return Err("a body weight above 100");
        }
        if parts.len() > FEATURES.len() || (1..parts.len()).any(|i| parts[..i].contains(&parts[i]))
        {
            return Err("head parts that no menu chooses");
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

    /// The player's `NPC_` and its race and sex as they now stand.
    fn player_traits(&mut self) -> Option<(NpcInfo, RaceInfo, GlobalFormId, bool)> {
        let player = self.player;
        let Form::Npc(npc) = ActorRecords::form(&*self.world, GlobalFormId::new(0, 0x7))? else {
            return None;
        };
        let race_id = self.actor_race(player)?;
        let female = self.actor_is_female(player)?;
        Some((npc, self.race_info(race_id)?, race_id, female))
    }

    /// The body's weight, 0..=100: the chosen one, else the record's.
    pub(crate) fn player_weight(&mut self) -> u8 {
        let record = |(npc, ..): (NpcInfo, _, _, _)| npc.weight.clamp(0.0, 100.0).round() as u8;
        let chosen = self.character.features.weight;
        chosen.unwrap_or_else(|| self.player_traits().map_or(0, record))
    }

    /// What the player may choose, per [`FEATURES`] entry that has two or
    /// more. Parts and colours go by FormID, complexions as the race lists
    /// them (TODO(unverified): the original's order). A kind the player
    /// wears none of starts at the part without a model (the vanilla "no
    /// scar"), else at the first.
    pub(crate) fn character_choices(&mut self) -> Vec<Choices> {
        let Some((npc, race, race_id, female)) = self.player_traits() else {
            return Vec::new();
        };
        let sex = usize::from(female);
        // The record's own head stands only for its own race and sex.
        let own = npc.race == Some(race_id) && npc.female == female;
        let world = self.world.clone();
        let part = |id| match ActorRecords::form(&*world, id) {
            Some(Form::HeadPart(h)) => Some(h),
            _ => None,
        };
        let worn: Vec<GlobalFormId> = (npc.head_parts.iter().filter(|_| own))
            .chain(&race.head_parts[sex])
            .copied()
            .collect();
        let mut offered: Vec<(HeadPartType, GlobalFormId)> = world
            .ids_with_signature(*b"HDPT")
            .into_iter()
            .filter_map(|id| Some((offered_part(&*world, id, race_id, female)?, id)))
            .collect();
        offered.sort_by_key(|p| p.1);
        let chosen = self.character.features.clone();
        FEATURES
            .into_iter()
            .filter_map(|feature| {
                let (mut forms, current) = match feature {
                    Feature::Part(kind) => {
                        let forms: Vec<_> = (offered.iter())
                            .filter_map(|&(k, id)| (k == kind).then_some(id))
                            .collect();
                        let is_kind = |id: &GlobalFormId| {
                            part(*id).is_some_and(|h| {
                                h.part_type == kind && h.flags & head_part_flags::EXTRA == 0
                            })
                        };
                        let current = (chosen.head_parts.iter())
                            .find(|id| forms.contains(id))
                            .or_else(|| worn.iter().find(|id| is_kind(id)))
                            .copied()
                            .or_else(|| {
                                let bare = |id: &&_| part(**id).is_some_and(|h| h.model.is_none());
                                forms.iter().find(bare).copied()
                            });
                        (forms, current)
                    }
                    Feature::HairColor => {
                        let forms = race.hair_colors[sex].clone();
                        let current = (chosen.hair_color.filter(|c| forms.contains(c)))
                            .or(npc.hair_color.filter(|_| own))
                            .or(race.hair_color[sex]);
                        (forms, current)
                    }
                    Feature::Complexion => {
                        let forms = race.face_textures[sex].clone();
                        let current = (chosen.face_texture.filter(|t| forms.contains(t)))
                            .or(npc.face_texture.filter(|_| own))
                            .or(race.face_texture[sex]);
                        (forms, current)
                    }
                };
                forms.truncate(MAX_CHOICES);
                let at = current.and_then(|c| forms.iter().position(|&f| f == c));
                (forms.len() > 1).then(|| Choices {
                    feature,
                    forms,
                    at: at.unwrap_or(0),
                })
            })
            .collect()
    }

    /// Takes `form` as the player's `feature`; what the race does not offer
    /// is ignored when the body is made. Choices stay through a change of
    /// race or sex and show again where they fit (TODO(unverified): the
    /// movie shows nothing of what the original keeps).
    pub(crate) fn choose_feature(&mut self, feature: Feature, form: GlobalFormId) {
        let world = self.world.clone();
        let chosen = &mut self.character.features;
        match feature {
            Feature::Part(kind) => {
                chosen.head_parts.retain(|&id| {
                    matches!(ActorRecords::form(&*world, id),
                        Some(Form::HeadPart(h)) if h.part_type != kind)
                });
                if chosen.head_parts.len() < FEATURES.len() {
                    chosen.head_parts.push(form);
                }
            }
            Feature::HairColor => chosen.hair_color = Some(form),
            Feature::Complexion => chosen.face_texture = Some(form),
        }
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
