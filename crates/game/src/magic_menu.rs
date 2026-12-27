//! The player's side of the magic menu: what it lists (spells, powers,
//! shouts and the effects on the player), what choosing an entry equips
//! and the unlocking of a shout's word ([`sky_ui::MagicEntry`] is what
//! the menu shows).
//!
//! # What is listed (UESP "Skyrim:Magic")
//!
//! - Spells of type "spell" under their school (the costliest effect's),
//!   powers and lesser powers under "Powers"; abilities and diseases show
//!   as effects only. A spell of a mod with no school is under "All"
//!   alone, one with no name is a blank line.
//! - Shouts with at least one learned word.
//! - The effects on the player that do not hide in the UI (`MGEF` flag)
//!   and have a name.
//!
//! # The card
//!
//! The cost is at the player's skill and perks
//! ([`sky_runtime::Runtime::spell_cost`]); the level is the one the
//! costliest effect asks for (`MGEF` minimum skill); the description is
//! each shown effect's `DNAM` with `<mag>`, `<dur>` and `<area>` filled
//! in, with the caster's perks on them as a cast has them
//! ([`sky_runtime::Runtime::shown_effects`]). An effect on the player
//! with no text shows its ability's `DESC`. Survival Mode's `[SURV=...]`
//! shows its words only while the mode runs
//! ([`sky_runtime::text_tags::survival`]). A greater power already used
//! is dimmed by the movie's own flag for a line that cannot be had; it is
//! still chosen. TODO(unverified): that the original marks it at all.
//!
//! # Equipping
//!
//! A spell goes in the hand chosen, or the hands its `ETYP` names (both
//! for a master spell); what that hand held is put away. Choosing what
//! the hand holds already empties it (TODO(unverified)). Powers and
//! shouts go in the voice slot, and stay when chosen again
//! (TODO(unverified)). A shout with no unlocked word is refused.

use sky_loadorder::GlobalFormId;
use sky_records::magic::{MGEF_HIDE_IN_UI, Mgef, spell_type};
use sky_records::{LString, RecordView};
use sky_runtime::Runtime;
use sky_runtime::crafting::CreatedEffect;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT, ItemEffect, MagicItem, MagicKind, SpellSlot};
use sky_ui::{EquipMark, MagicCard, MagicEntry, MagicSection, MagicWord, magic_section};
use sky_world::World;

use crate::crafting::MadeRecords;
use crate::names::Names;

/// The bit of an effect's id in the list, apart from any form id.
const EFFECT_ID: u64 = 1 << 63;

/// The game settings' texts the menu shows.
#[derive(Debug, Clone, Default)]
pub struct MagicTexts {
    /// `sCantEquipGeneric`.
    pub cant_equip: String,
    /// `sFailSpendSoul`.
    pub no_soul: String,
    /// `sSingleDragonSoulCount` and `sMultipleDragonSoulCount`.
    pub soul: String,
    pub souls: String,
    /// The level names, novice to master.
    pub levels: [String; 5],
}

impl MagicTexts {
    pub fn read(world: &World<'_>, names: Option<&Names>) -> MagicTexts {
        let Some(names) = names else {
            return MagicTexts::default();
        };
        let mut t = names
            .setting_texts(
                world,
                &[
                    "sCantEquipGeneric",
                    "sFailSpendSoul",
                    "sSingleDragonSoulCount",
                    "sMultipleDragonSoulCount",
                    "sNoviceDisplayName",
                    "sApprenticeDisplayName",
                    "sJourneymanDisplayName",
                    "sExpertDisplayName",
                    "sMasterDisplayName",
                ],
            )
            .into_iter();
        let mut next = || t.next().flatten().unwrap_or_default();
        MagicTexts {
            cant_equip: next(),
            no_soul: next(),
            soul: next(),
            souls: next(),
            levels: std::array::from_fn(|_| next()),
        }
    }

    fn level(&self, minimum_skill: u32) -> String {
        const PLAIN: [&str; 5] = ["Novice", "Apprentice", "Adept", "Expert", "Master"];
        let i = (minimum_skill / 25).min(4) as usize;
        if self.levels[i].is_empty() {
            PLAIN[i].to_string()
        } else {
            self.levels[i].clone()
        }
    }

    fn soul_count(&self, n: u32) -> String {
        let t = if n == 1 { &self.soul } else { &self.souls };
        if t.is_empty() {
            format!("{n}")
        } else {
            sky_ui::item_menu::printf(t, &[n.to_string()])
        }
    }
}

fn name_of(world: &World<'_>, names: Option<&Names>, id: GlobalFormId) -> String {
    names.and_then(|n| n.full(world, id)).unwrap_or_default()
}

fn school_bit(skill: &str) -> Option<u32> {
    Some(match skill {
        "alteration" => magic_section::ALTERATION,
        "conjuration" => magic_section::CONJURATION,
        "destruction" => magic_section::DESTRUCTION,
        "illusion" => magic_section::ILLUSION,
        "restoration" => magic_section::RESTORATION,
        _ => return None,
    })
}

/// What one effect says: its `DNAM` filled in, None for one hidden in
/// the UI or without a text.
pub(crate) fn effect_text(
    rt: &Runtime,
    world: &World<'_>,
    names: Option<&Names>,
    e: &CreatedEffect,
) -> Option<String> {
    let text = world
        .with_record(e.effect, |info, body| {
            let m = Mgef::decode(body, info.localized).ok()?;
            if m.data.is_some_and(|d| d.flags & MGEF_HIDE_IN_UI != 0) {
                return None;
            }
            match m.description? {
                LString::Inline(t) => Some(t.to_string()),
                LString::Id { id, table } => names?.table_text(info.plugin, id, table),
            }
        })?
        .ok()
        .flatten()?;
    let text = rt.expand_text(&text);
    let filled = fill_description(&text, e.magnitude, e.duration, e.area);
    (!filled.is_empty()).then_some(filled)
}

/// `text` with `<mag>`, `<dur>` and `<area>` filled in, and the angle
/// brackets that mark other figures out.
pub(crate) fn fill_description(text: &str, magnitude: f32, duration: u32, area: u32) -> String {
    text.replace("<mag>", &format!("{}", magnitude.round() as i64))
        .replace("<dur>", &duration.to_string())
        .replace("<area>", &area.to_string())
        .replace(['<', '>'], "")
        .trim()
        .to_string()
}

pub(crate) fn describe(
    rt: &Runtime,
    world: &World<'_>,
    names: Option<&Names>,
    effects: &[ItemEffect],
) -> String {
    effects
        .iter()
        .filter_map(|e| {
            let e = CreatedEffect {
                effect: e.def.id,
                magnitude: e.magnitude,
                area: e.area,
                duration: e.duration,
            };
            effect_text(rt, world, names, &e)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn mark(rt: &Runtime, id: GlobalFormId) -> EquipMark {
    let me = rt.player();
    let left = rt.equipped_spell(me, HAND_LEFT) == Some(id);
    let right = rt.equipped_spell(me, HAND_RIGHT) == Some(id);
    match (left, right) {
        (true, true) => EquipMark::Both,
        (true, false) => EquipMark::Left,
        (false, true) => EquipMark::Right,
        _ if rt.equipped_shout(me) == Some(id) => EquipMark::Voice,
        _ => EquipMark::None,
    }
}

fn spell_entry(
    rt: &Runtime,
    world: &World<'_>,
    names: Option<&Names>,
    texts: &MagicTexts,
    item: &MagicItem,
) -> Option<MagicEntry> {
    if item.kind != MagicKind::Spell {
        return None;
    }
    let me = rt.player();
    let (section, card) = match item.spell_type {
        spell_type::POWER | spell_type::LESSER_POWER => {
            let card = if rt.power_ready(item.id) {
                MagicCard::Power
            } else {
                MagicCard::SpentPower
            };
            (MagicSection::Power, card)
        }
        spell_type::SPELL => {
            let school = item.skill().and_then(|s| Some((s, school_bit(s)?)));
            let cost = rt.spell_cost(me, item);
            let card = match school {
                Some((skill, _)) => {
                    let record = sky_runtime::progression::skill(skill).map(|k| k.record);
                    MagicCard::Spell {
                        cost,
                        concentration: item.concentration(),
                        level: texts.level(item.main_effect().map_or(0, |e| e.def.minimum_skill)),
                        school: record
                            .and_then(|r| names?.actor_value_names(world, &[r]).pop().flatten())
                            .unwrap_or_default(),
                        skill: rt.actor_value(me, skill).unwrap_or(0.0),
                        progress: rt.skill_progress(skill) * 100.0,
                    }
                }
                None => MagicCard::Plain { cost },
            };
            (MagicSection::Spell(school.map(|s| s.1)), card)
        }
        _ => return None,
    };
    Some(MagicEntry {
        id: item.id.0,
        name: name_of(world, names, item.id),
        section,
        mark: mark(rt, item.id),
        favorite: rt.is_favorite(item.id),
        description: describe(rt, world, names, &rt.shown_effects(me, item)),
        card,
    })
}

fn shout_entry(
    rt: &Runtime,
    world: &World<'_>,
    names: Option<&Names>,
    texts: &MagicTexts,
    shout: GlobalFormId,
) -> Option<MagicEntry> {
    let def = rt.shout_def(shout)?;
    let mut words: [Option<MagicWord>; 3] = Default::default();
    for (slot, w) in words.iter_mut().zip(&def.words) {
        let Some(word) = w.word.filter(|&w| rt.is_word_known(w)) else {
            continue;
        };
        *slot = Some(MagicWord {
            dragon: name_of(world, names, word),
            translation: word_translation(world, names, word),
            unlocked: rt.is_word_unlocked(word),
        });
    }
    if words.iter().all(Option::is_none) {
        return None;
    }
    let me = rt.player();
    // The recharge of the last word it can shout, or of the first.
    let usable = rt.shout_words(me, shout).max(1);
    let spell = def.words.get(usable - 1).and_then(|w| w.spell);
    // The shout's own description, or what its spell does.
    let description = names
        .and_then(|n| n.description(world, shout))
        .map(|d| rt.survival_text(&d))
        .filter(|d| !d.is_empty())
        .or_else(|| {
            let item = rt.magic_item(spell?)?;
            Some(describe(rt, world, names, &rt.shown_effects(me, &item)))
        })
        .unwrap_or_default();
    let souls = rt.actor_value(me, "dragonsouls").unwrap_or(0.0).max(0.0) as u32;
    Some(MagicEntry {
        id: shout.0,
        name: name_of(world, names, shout),
        section: MagicSection::Shout,
        mark: mark(rt, shout),
        favorite: rt.is_favorite(shout),
        description,
        card: MagicCard::Shout {
            words,
            recovery: def.words.get(usable - 1).map_or(0.0, |w| w.recovery),
            souls: texts.soul_count(souls),
            unlockable: next_word(rt, shout).is_some(),
        },
    })
}

/// A `WOOP`'s translation (`TNAM`).
fn word_translation(world: &World<'_>, names: Option<&Names>, word: GlobalFormId) -> String {
    use sky_records::shout::Woop;
    world
        .with_record(word, |info, body| {
            match Woop::decode(body, info.localized).ok()?.translation? {
                LString::Inline(t) => Some(t.to_string()),
                LString::Id { id, table } => names?.table_text(info.plugin, id, table),
            }
        })
        .and_then(|r| r.ok().flatten())
        .unwrap_or_default()
}

fn effect_entries(rt: &Runtime, world: &World<'_>, names: Option<&Names>) -> Vec<MagicEntry> {
    let me = rt.player();
    rt.active_effects(me)
        .into_iter()
        .filter_map(|e| {
            let def = rt.magic_effect(e.effect)?;
            if def.flags & MGEF_HIDE_IN_UI != 0 {
                return None;
            }
            let name = name_of(world, names, e.effect);
            if name.is_empty() {
                return None;
            }
            let area = rt
                .magic_item(e.source)
                .and_then(|i| i.effects.get(usize::from(e.index)).map(|x| x.area))
                .unwrap_or(0);
            let remaining = e
                .duration
                .filter(|_| !e.concentration)
                .map(|d| (d - e.elapsed).max(0.0));
            let text = CreatedEffect {
                effect: e.effect,
                magnitude: e.magnitude,
                area,
                duration: e.duration.map_or(0, |d| d.round() as u32),
            };
            Some(MagicEntry {
                id: EFFECT_ID | u64::from(e.id),
                name,
                section: MagicSection::Effect,
                mark: EquipMark::None,
                favorite: false,
                // An effect with no text of its own shows its ability's.
                description: effect_text(rt, world, names, &text)
                    .or_else(|| {
                        let source = rt.magic_item(e.source)?;
                        (source.spell_type == spell_type::ABILITY
                            && source.kind == MagicKind::Spell)
                            .then(|| names?.description(world, e.source))?
                            .map(|d| rt.survival_text(&d))
                    })
                    .unwrap_or_default(),
                card: MagicCard::Effect { remaining },
            })
        })
        .collect()
}

/// What the magic menu lists, by name.
pub fn entries(
    rt: &mut Runtime,
    world: &World<'_>,
    names: Option<&Names>,
    texts: &MagicTexts,
) -> Vec<MagicEntry> {
    let me = rt.player();
    // The racial abilities are effects on the player from the start.
    rt.ensure_abilities(me);
    let rt = &*rt;
    let mut out: Vec<MagicEntry> = rt
        .actor_spells(me)
        .into_iter()
        .filter_map(|s| rt.magic_item(s))
        .filter_map(|i| spell_entry(rt, world, names, texts, &i))
        .collect();
    out.extend(
        rt.actor_shouts(me)
            .into_iter()
            .filter_map(|s| shout_entry(rt, world, names, texts, s)),
    );
    out.extend(effect_entries(rt, world, names));
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    out
}

/// Why a choice equipped nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Not something the player can put anywhere.
    CantEquip,
}

/// The player chose `id` in the magic menu, for the left hand when
/// `left`.
pub fn choose(rt: &mut Runtime, world: &World<'_>, id: u64, left: bool) -> Result<(), Refused> {
    let me = rt.player();
    let form = GlobalFormId(id);
    if rt.shout_def(form).is_some() {
        if !rt.actor_shouts(me).contains(&form) || rt.shout_words(me, form) == 0 {
            return Err(Refused::CantEquip);
        }
        return if rt.equip_shout(me, form) {
            Ok(())
        } else {
            Err(Refused::CantEquip)
        };
    }
    let item = rt
        .magic_item(form)
        .filter(|i| i.kind == MagicKind::Spell && rt.actor_spells(me).contains(&form))
        .ok_or(Refused::CantEquip)?;
    match item.spell_type {
        spell_type::POWER | spell_type::LESSER_POWER => {
            if rt.equip_voice_power(me, form) {
                Ok(())
            } else {
                Err(Refused::CantEquip)
            }
        }
        spell_type::SPELL => {
            let hands: &[usize] = match item.slot {
                SpellSlot::Both => &[HAND_LEFT, HAND_RIGHT],
                SpellSlot::Left => &[HAND_LEFT],
                SpellSlot::Right => &[HAND_RIGHT],
                _ if left => &[HAND_LEFT],
                _ => &[HAND_RIGHT],
            };
            if hands
                .iter()
                .all(|&h| rt.equipped_spell(me, h) == Some(form))
            {
                for &h in hands {
                    rt.equip_spell(me, h, None);
                }
                return Ok(());
            }
            for &h in hands {
                let db = MadeRecords::new(world, rt, me);
                crate::inventory::free_hand(&db, rt, me, h);
            }
            for &h in hands {
                rt.equip_spell(me, h, Some(form));
            }
            Ok(())
        }
        _ => Err(Refused::CantEquip),
    }
}

/// The first learned word of `shout` still locked.
fn next_word(rt: &Runtime, shout: GlobalFormId) -> Option<GlobalFormId> {
    rt.shout_def(shout)?
        .words
        .iter()
        .filter_map(|w| w.word)
        .find(|&w| rt.is_word_known(w) && !rt.is_word_unlocked(w))
}

/// Unlocks the next learned word of `shout` with a dragon soul: false
/// when there is no soul (or no word).
pub fn unlock(rt: &mut Runtime, shout: u64) -> bool {
    let shout = GlobalFormId(shout);
    next_word(rt, shout).is_some_and(|w| rt.unlock_word_with_soul(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_has_its_figures_filled_in() {
        assert_eq!(
            fill_description("<mag> points for <dur>s in <area> feet. <50>%", 7.6, 30, 15),
            "8 points for 30s in 15 feet. 50%"
        );
    }

    #[test]
    fn levels_go_by_the_skill_asked_for() {
        let t = MagicTexts::default();
        let got: Vec<String> = [0, 25, 50, 75, 100, 999]
            .into_iter()
            .map(|s| t.level(s))
            .collect();
        assert_eq!(
            got,
            [
                "Novice",
                "Apprentice",
                "Adept",
                "Expert",
                "Master",
                "Master"
            ]
        );
    }
}
