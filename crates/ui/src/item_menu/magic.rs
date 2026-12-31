//! The magic menu (`interface/magicmenu.swf`), an item menu like the
//! others: one category list, one list of spells, shouts, powers and the
//! effects on the player, the card and the bar.
//!
//! The movie's root clip is `Menu_mc`, its lists, `UpdatePlayerInfo` and
//! `UpdateItemCardInfo` those of the inventory. What differs, seen
//! through the bridge on the base game's movie:
//!
//! - An entry's `equipState` marks the hand (the movie's
//!   `InventoryDefines.ES_*`: 1 equipped, 2 left, 3 right, 4 both).
//! - The card's `type` is `ICT_SPELL` (7: school level and cost),
//!   `ICT_SPELL_DEFAULT` (13: cost), `ICT_SHOUT` (10: the words and the
//!   recharge) or `ICT_ACTIVE_EFFECT` (11: the time left). A shout's
//!   words are `word0..2` (the translation), `dragonWord0..2` and
//!   `unlocked0..2`; a word left out is not shown.
//! - The bar shows the spell's school from the card's `magicSchoolName`,
//!   `magicSchoolLevel` and `magicSchoolPct`; a shout's dragon souls are
//!   written into `DragonSoulTextInstance`.
//! - A click or Enter sends `ItemSelect` without a hand (the right one);
//!   `AttemptEquip(slot, checkOverList)` sends it with the slot given,
//!   which the game calls for the left hand (slot 1).
//! - The bar's third button carries the R art and no label: the game
//!   labels it `$Unlock` (`SetButtonText`) on a shout with a word to
//!   unlock. `DragonSoulSpent` is the movie's callback after one.
//!
//! An entry that is not `enabled` is drawn dimmed, and choosing it sends
//! `ShowShoutFail` instead of `ItemSelect` (read in the movie's
//! ActionScript, `magicmenu.swf`); a spent greater power is such an entry.
//!
//! TODO(unverified): the categories' order, and that `ICT_SPELL_DEFAULT`
//! and `ICT_ACTIVE_EFFECT` are the cards of powers as the original uses
//! them.
//!
//! # Sources
//!
//! `interface/magicmenu.swf` of the game's data: SkyUI's open-source
//! AS2, the SKSE Scaleform docs and the running movie. Its compiled
//! ActionScript was read and compared with this module
//! (docs/clean-room.md, "The interface movies"); nothing of the movie's
//! code is here.

use super::*;

const CARD_SPELL: f64 = 7.0;
const CARD_SHOUT: f64 = 10.0;
const CARD_EFFECT: f64 = 11.0;
const CARD_DEFAULT: f64 = 13.0;

/// The slot `AttemptEquip` is given for the left hand.
pub(super) const LEFT_SLOT: f64 = 1.0;

/// The category bits.
pub mod section {
    pub const FAVORITES: u32 = 1;
    pub const ALL: u32 = 1 << 1;
    pub const ALTERATION: u32 = 1 << 2;
    pub const CONJURATION: u32 = 1 << 3;
    pub const DESTRUCTION: u32 = 1 << 4;
    pub const ILLUSION: u32 = 1 << 5;
    pub const RESTORATION: u32 = 1 << 6;
    pub const SHOUTS: u32 = 1 << 7;
    pub const POWERS: u32 = 1 << 8;
    pub const EFFECTS: u32 = 1 << 9;
}

const CATEGORIES: [(&str, u32); 10] = [
    ("Favorites", section::FAVORITES),
    ("All", section::ALL),
    ("Alteration", section::ALTERATION),
    ("Conjuration", section::CONJURATION),
    ("Destruction", section::DESTRUCTION),
    ("Illusion", section::ILLUSION),
    ("Restoration", section::RESTORATION),
    ("Shouts", section::SHOUTS),
    ("Powers", section::POWERS),
    ("Active Effects", section::EFFECTS),
];

/// Where an entry sits in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MagicSection {
    /// A spell and its school's category bit, none for a spell without
    /// one (it is under "All" only).
    Spell(Option<u32>),
    Power,
    Shout,
    /// An effect on the player.
    Effect,
}

impl MagicSection {
    fn flag(self) -> u32 {
        match self {
            MagicSection::Spell(school) => section::ALL | school.unwrap_or(0),
            MagicSection::Power => section::ALL | section::POWERS,
            MagicSection::Shout => section::ALL | section::SHOUTS,
            MagicSection::Effect => section::EFFECTS,
        }
    }
}

/// The mark beside an entry (the movie's `equipState`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EquipMark {
    #[default]
    None,
    /// In the voice slot.
    Voice,
    Left,
    Right,
    Both,
}

impl EquipMark {
    pub(super) fn state(self) -> u8 {
        match self {
            EquipMark::None => 0,
            EquipMark::Voice => 1,
            EquipMark::Left => 2,
            EquipMark::Right => 3,
            EquipMark::Both => 4,
        }
    }
}

/// A word of a shout the player learned.
#[derive(Debug, Clone, PartialEq)]
pub struct MagicWord {
    /// In the dragon tongue (the movie draws it in the dragon font).
    pub dragon: String,
    pub translation: String,
    pub unlocked: bool,
}

/// What an entry's card shows besides its name and description.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum MagicCard {
    Spell {
        /// Magicka a cast takes at the player's skill and perks, per
        /// second for a concentration spell.
        cost: f32,
        concentration: bool,
        /// "Novice" to "Master".
        level: String,
        /// The school's name, the player's level in it and how far to the
        /// next (percent), for the bar.
        school: String,
        skill: f32,
        progress: f32,
    },
    /// A spell without a school: its cost.
    Plain { cost: f32 },
    Shout {
        /// Words not learned are None.
        words: [Option<MagicWord>; 3],
        /// Seconds the voice needs after it.
        recovery: f32,
        /// "3 Dragon Souls".
        souls: String,
        /// Whether a word can be unlocked (the R button).
        unlockable: bool,
    },
    /// An effect on the player, or a power: seconds left, none for one
    /// that lasts.
    Effect { remaining: Option<f32> },
    #[default]
    Power,
    /// A greater power already used: its line is dimmed.
    SpentPower,
}

/// One line of the magic menu's list.
#[derive(Debug, Clone, PartialEq)]
pub struct MagicEntry {
    /// The game's id for it, given back in [`ItemMenuEvent`]s.
    pub id: u64,
    pub name: String,
    pub section: MagicSection,
    pub mark: EquipMark,
    pub favorite: bool,
    /// What it does.
    pub description: String,
    pub card: MagicCard,
}

impl ItemMenu {
    /// Opens the magic menu on `entries`.
    pub fn open_magic(&mut self, entries: &[MagicEntry], info: &PlayerInfo) {
        self.show_movie();
        let mut args = Vec::new();
        for (text, flag) in CATEGORIES {
            args.push(Value::String(text.to_string()));
            args.push(num(flag));
            args.push((flag == section::ALL).into());
        }
        self.menu
            .invoke(&format!("{LISTS}.SetCategoriesList"), &args);
        self.set_magic(entries, info);
    }

    /// Shows `entries` (after a change), keeping the selection where the
    /// movie keeps it.
    pub fn set_magic(&mut self, entries: &[MagicEntry], info: &PlayerInfo) {
        let list: Vec<Value> = entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                obj(vec![
                    ("text", Value::String(e.name.clone())),
                    ("count", num(1)),
                    ("equipState", num(e.mark.state())),
                    (
                        "filterFlag",
                        num(e.section.flag() | if e.favorite { section::FAVORITES } else { 0 }),
                    ),
                    ("favorite", e.favorite.into()),
                    ("enabled", (e.card != MagicCard::SpentPower).into()),
                    ("skyforgeIndex", num(i as u32)),
                ])
            })
            .collect();
        self.magic = entries.to_vec();
        self.replace_entries(list);
        self.set_player_info(info);
        self.refresh_card();
    }

    /// The entries shown.
    pub fn magic_entries(&self) -> &[MagicEntry] {
        &self.magic
    }

    /// The left hand's equip (the right mouse button, or the key bound to
    /// "LeftEquip") of the highlighted entry, in the inventory, container,
    /// magic and favourites menus. The container's movie takes the thing
    /// instead where the entry is the container's.
    pub fn equip_left(&mut self) {
        if !self.open || self.closing {
            return;
        }
        if self.kind == ItemMenuKind::Favorites {
            if let Some(id) = self.selected_id() {
                self.events
                    .push(ItemMenuEvent::FavoriteUse { id, left: true });
            }
        } else if self.kind != ItemMenuKind::Barter {
            self.menu.invoke(
                &format!("{ROOT}.AttemptEquip"),
                &[num(LEFT_SLOT), true.into()],
            );
            self.handle_calls();
        }
    }

    /// Whether the highlighted entry is a spent power.
    pub(super) fn selected_spent(&mut self) -> bool {
        self.selected()
            .is_some_and(|i| self.magic[i].card == MagicCard::SpentPower)
    }

    /// The word-unlock key on the highlighted shout.
    pub(super) fn unlock_selected(&mut self) {
        if let Some(e) = self.selected().map(|i| &self.magic[i])
            && matches!(
                e.card,
                MagicCard::Shout {
                    unlockable: true,
                    ..
                }
            )
        {
            self.events.push(ItemMenuEvent::Unlock { id: e.id });
        }
    }

    /// Tells the movie a dragon soul was spent.
    pub fn dragon_soul_spent(&mut self) {
        self.menu.delegate("DragonSoulSpent", &[]);
    }

    /// The `ItemSelect` of the highlighted entry: `left` when the movie
    /// was given the left hand's slot.
    pub(super) fn select_magic(&mut self, call: &UiCall) {
        let left = slot_is_left(call);
        if let Some(e) = self.selected().map(|i| &self.magic[i])
            && e.section != MagicSection::Effect
        {
            self.events
                .push(ItemMenuEvent::MagicSelect { id: e.id, left });
        }
    }

    pub(super) fn refresh_magic_card(&mut self) {
        let Some(i) = self.selected() else {
            self.menu.invoke(
                &format!("{ROOT}.BottomBar_mc.SetButtonText"),
                &[Value::String(String::new()), num(2)],
            );
            return;
        };
        let e = &self.magic[i];
        let card = magic_card_info(e);
        let (souls, unlock) = match &e.card {
            MagicCard::Shout {
                souls, unlockable, ..
            } => (Some(souls.clone()), *unlockable),
            _ => (None, false),
        };
        self.menu
            .invoke(&format!("{ROOT}.UpdateItemCardInfo"), &[card]);
        let label = if unlock { "$Unlock" } else { "" };
        self.menu.invoke(
            &format!("{ROOT}.BottomBar_mc.SetButtonText"),
            &[Value::String(label.to_string()), num(2)],
        );
        if let Some(souls) = souls {
            self.menu.set(
                &format!("{ROOT}.BottomBar_mc.PlayerInfoCard_mc.DragonSoulTextInstance.text"),
                Value::String(souls),
            );
        }
    }
}

/// The card's `itemInfo` object of an entry.
fn magic_card_info(e: &MagicEntry) -> Value {
    let mut fields = vec![
        ("name", Value::String(e.name.clone())),
        ("effects", Value::String(e.description.clone())),
        ("count", num(1)),
        ("favorite", e.favorite.into()),
    ];
    match &e.card {
        MagicCard::Spell {
            cost,
            concentration,
            level,
            school,
            skill,
            progress,
        } => {
            fields.push(("type", num(CARD_SPELL)));
            fields.push(("spellCost", num(cost.round())));
            fields.push(("castLevel", Value::String(level.clone())));
            // 0 is "per sec" on the card.
            fields.push(("castTime", num(u8::from(!*concentration))));
            fields.push(("magicSchoolName", Value::String(school.clone())));
            fields.push(("magicSchoolLevel", num(skill.floor())));
            fields.push(("magicSchoolPct", num(progress.clamp(0.0, 100.0))));
        }
        MagicCard::Plain { cost } => {
            fields.push(("type", num(CARD_DEFAULT)));
            fields.push(("spellCost", num(cost.round())));
        }
        MagicCard::Shout {
            words, recovery, ..
        } => {
            fields.push(("type", num(CARD_SHOUT)));
            fields.push(("spellCost", num(recovery.round())));
            const KEYS: [[&str; 3]; 3] = [
                ["word0", "dragonWord0", "unlocked0"],
                ["word1", "dragonWord1", "unlocked1"],
                ["word2", "dragonWord2", "unlocked2"],
            ];
            for ([word, dragon, unlocked], w) in KEYS.into_iter().zip(words) {
                let (t, d, u) = match w {
                    Some(w) => (w.translation.clone(), w.dragon.clone(), w.unlocked),
                    None => (String::new(), String::new(), false),
                };
                fields.push((word, Value::String(t)));
                fields.push((dragon, Value::String(d)));
                fields.push((unlocked, u.into()));
            }
        }
        MagicCard::Effect { remaining } => {
            fields.push(("type", num(CARD_EFFECT)));
            fields.push(("timeRemaining", num(remaining.unwrap_or(0.0).ceil())));
        }
        MagicCard::Power | MagicCard::SpentPower => {
            fields.push(("type", num(CARD_EFFECT)));
            fields.push(("timeRemaining", num(0)));
        }
    }
    obj(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sections_filter_into_their_categories() {
        let school = MagicSection::Spell(Some(section::DESTRUCTION)).flag();
        assert_eq!(school, section::ALL | section::DESTRUCTION);
        assert_eq!(MagicSection::Spell(None).flag(), section::ALL);
        assert_eq!(MagicSection::Effect.flag() & section::ALL, 0);
    }

    #[test]
    fn the_marks_are_the_movies_equip_states() {
        let states: Vec<u8> = [
            EquipMark::None,
            EquipMark::Voice,
            EquipMark::Left,
            EquipMark::Right,
            EquipMark::Both,
        ]
        .into_iter()
        .map(EquipMark::state)
        .collect();
        assert_eq!(states, [0, 1, 2, 3, 4]);
    }
}
