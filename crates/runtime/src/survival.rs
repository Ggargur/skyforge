//! What the engine does for Survival Mode (the Creation Club's
//! `ccqdrsse001-survivalmode.esl`). The mode itself is that plugin's quests
//! and scripts; the engine only shares a few globals with them:
//!
//! - `Survival_ModeToggle` (the plugin's `0x828`), the switch. Its script
//!   property says "Set externally via the UI or as part of game tutorial.
//!   1 = Turn On, 0 = Turn Off" (`Survival_MainScript`, which looks every
//!   few seconds and starts or stops the mode).
//! - `Survival_ModeCanBeEnabled` (`0xA0F`): "Setting this value controls the
//!   availability of the checkbox in the Gameplay Settings menu."
//! - `Survival_ModeEnabled` (`0x826`): whether it runs, "1 = On, 0 = Off".
//! - `Update.esm`'s `Survival_TemperatureLevel` (`0x2EDD`) and
//!   `Survival_Cold`/`Hunger`/`ExhaustionAttributePenaltyPercent`
//!   (`0x2EDE` to `0x2EE0`): written by the needs' scripts, read by no
//!   script for the HUD, whose `ShowSurvivalElements` takes them.
//!
//! They are globals, so a save keeps them as it keeps any other.
//!
//! # Warmth (`Actor.GetWarmthRating`)
//!
//! `Update.esm`'s keywords `Survival_ArmorWarm` and `Survival_ArmorCold`
//! mark what a piece is; one with neither is normal. A piece gives by the
//! slot it covers (UESP "Skyrim:Cold", read as a web search's excerpt:
//! the site refuses the fetch), cold, normal and warm:
//!
//! | Head | Body | Hands | Feet |
//! |---|---|---|---|
//! | 8, 18, 29 | 17, 27, 54 | 7, 13, 24 | 7, 13, 24 |
//!
//! TODO(unverified): that a piece counts once, by the body if it covers it,
//! else by the first of head, hands and feet, and that head and body are
//! both counted for one with `Survival_BodyAndHead` (twelve hooded robes,
//! by the keyword's name and theirs; their enchanted versions lack it);
//! that a circlet (slot 42 alone) gives nothing.
//!
//! Added to it: the actor value `Variable09`, which the data's warmth
//! effects raise (the soup's, the warm races'; `Survival_GlobalFunctions`'
//! `WarmthRatingAV` names it), and the magnitude of the plugin's
//! `Survival_ResistColdTorchEffect` while its ability holds (a torch: 50,
//! as UESP says; UESP "Skyrim:Cold" counts both soup and torch into the
//! warmth rating).

use sky_loadorder::GlobalFormId;

use crate::Runtime;
use crate::natives::lock;
use crate::natives_items::armor_slots;
use crate::state::State;

const PLUGIN: &str = "ccqdrsse001-survivalmode.esl";
const UPDATE: &str = "Update.esm";

const TOGGLE: u32 = 0x828;
const CAN_BE_ENABLED: u32 = 0xA0F;
const ENABLED: u32 = 0x826;
const TEMPERATURE: u32 = 0x2EDD;
const COLD_PENALTY: u32 = 0x2EDE;
const HUNGER_PENALTY: u32 = 0x2EDF;
const EXHAUSTION_PENALTY: u32 = 0x2EE0;
const ARMOR_COLD: u32 = 0x2ED8;
const ARMOR_WARM: u32 = 0x2ED9;
const BODY_AND_HEAD: u32 = 0x2EDB;
const TORCH_EFFECT: u32 = 0x965;

/// A biped slot's bit: slot 30 is bit 0.
const fn slot(n: u32) -> u32 {
    1 << (n - 30)
}

const BODY: u32 = slot(32);
/// Head, hands and feet, with what each gives: cold, normal, warm.
const PARTS: [(u32, [f32; 3]); 3] = [
    (slot(30) | slot(31), [8.0, 18.0, 29.0]),
    (slot(33), [7.0, 13.0, 24.0]),
    (slot(37), [7.0, 13.0, 24.0]),
];
const BODY_WARMTH: [f32; 3] = [17.0, 27.0, 54.0];

/// What a piece covering `slots` gives: `tier` 0 cold, 1 normal, 2 warm.
fn piece_warmth(slots: u32, tier: usize, body_and_head: bool) -> f32 {
    if slots & BODY != 0 {
        let head = if body_and_head { PARTS[0].1[tier] } else { 0.0 };
        return BODY_WARMTH[tier] + head;
    }
    let part = PARTS.iter().find(|(mask, _)| slots & mask != 0);
    part.map_or(0.0, |(_, warmth)| warmth[tier])
}

/// The temperature meter's states: neutral, by a fire, warm, cold, freezing.
const TEMPERATURES: u8 = 5;

/// Survival Mode as its globals stand.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SurvivalMode {
    /// The settings offer the switch.
    pub offered: bool,
    /// The switch.
    pub wanted: bool,
    /// The scripts run the mode.
    pub running: bool,
    /// The temperature meter's state, below 5.
    pub temperature: u8,
    /// Percent of health, stamina and magicka the needs take: 0 to 100.
    pub cold: f32,
    pub hunger: f32,
    pub exhaustion: f32,
}

fn form(st: &State, plugin: &str, local: u32) -> Option<GlobalFormId> {
    let index = st.world.load_order().index_of(plugin)?;
    Some(GlobalFormId::new(u32::try_from(index).ok()?, local))
}

/// A percentage from a global a script or a save may have set to anything.
fn percent(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 100.0) }
}

impl State {
    /// `GetWarmthRating` (see the module docs).
    pub(crate) fn warmth_rating(&mut self, actor: GlobalFormId) -> f32 {
        let [cold, warm, both] =
            [ARMOR_COLD, ARMOR_WARM, BODY_AND_HEAD].map(|local| form(self, UPDATE, local));
        let mut sum = 0.0;
        for item in self.inventory(actor).equipped {
            let slots = armor_slots(self, item);
            if slots == 0 {
                continue;
            }
            let keywords = self.keywords(item);
            let has = |k: Option<GlobalFormId>| k.is_some_and(|k| keywords.contains(&k));
            let tier = if has(warm) {
                2
            } else {
                usize::from(!has(cold))
            };
            sum += piece_warmth(slots, tier, has(both));
        }
        sum += self.av_get(actor, "Variable09").unwrap_or(0.0);
        if let Some(torch) = form(self, PLUGIN, TORCH_EFFECT) {
            let effects = self.active_effects(actor).iter();
            sum += effects
                .filter(|e| e.effect == torch)
                .map(|e| e.magnitude)
                .sum::<f32>();
        }
        if sum.is_finite() { sum } else { 0.0 }
    }
}

impl Runtime {
    /// What `actor`'s worn armor and effects give against the cold.
    pub fn warmth_rating(&mut self, actor: GlobalFormId) -> f32 {
        lock(&self.shared).warmth_rating(actor)
    }

    /// Survival Mode's state; None without its plugin. Asked every frame,
    /// so the globals are remembered as those a condition reads are, not
    /// decoded from their records again.
    pub fn survival_mode(&self) -> Option<SurvivalMode> {
        let mut st = lock(&self.shared);
        let mut read = |plugin, local| form(&st, plugin, local).and_then(|id| st.global(id));
        let toggle = read(PLUGIN, TOGGLE)?;
        // A cast of NaN or of less than zero is zero.
        let temperature = read(UPDATE, TEMPERATURE).unwrap_or(0.0) as u8;
        let offered = read(PLUGIN, CAN_BE_ENABLED) == Some(1.0);
        let running = read(PLUGIN, ENABLED) == Some(1.0);
        let mut penalty = |local| percent(read(UPDATE, local).unwrap_or(0.0));
        Some(SurvivalMode {
            offered,
            wanted: toggle == 1.0,
            running,
            temperature: temperature.min(TEMPERATURES - 1),
            cold: penalty(COLD_PENALTY),
            hunger: penalty(HUNGER_PENALTY),
            exhaustion: penalty(EXHAUSTION_PENALTY),
        })
    }

    /// `text` with Survival Mode's `[SURV=...]` as it shows now (see
    /// [`crate::text_tags::survival`]): for a description, book or perk
    /// that does not go through [`Runtime::expand_text`].
    pub fn survival_text(&self, text: &str) -> String {
        if !text.contains('[') {
            return text.to_owned();
        }
        let mut st = lock(&self.shared);
        let running = form(&st, PLUGIN, ENABLED).and_then(|id| st.global(id)) == Some(1.0);
        crate::text_tags::survival(text, running)
    }

    /// The settings' switch. The mode's main script acts on it a few seconds
    /// of play later. False without the plugin.
    pub fn set_survival_wanted(&mut self, on: bool) -> bool {
        let id = form(&lock(&self.shared), PLUGIN, TOGGLE);
        id.is_some_and(|id| self.set_global(id, f32::from(u8::from(on))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_gives_by_its_slot_and_kind() {
        let warmth = |slots: &[u32], tier| {
            piece_warmth(slots.iter().fold(0, |m, &n| m | slot(n)), tier, false)
        };
        assert_eq!([0, 1, 2].map(|t| warmth(&[32], t)), [17.0, 27.0, 54.0]);
        assert_eq!([0, 1, 2].map(|t| warmth(&[31, 42], t)), [8.0, 18.0, 29.0]);
        assert_eq!([0, 1, 2].map(|t| warmth(&[33], t)), [7.0, 13.0, 24.0]);
        assert_eq!([0, 1, 2].map(|t| warmth(&[37, 38], t)), [7.0, 13.0, 24.0]);
        // A circlet, a ring, a shield.
        assert_eq!([[42], [36], [39]].map(|s| warmth(&s, 2)), [0.0; 3]);
        // The body counts alone, unless the piece is head and body both.
        assert_eq!(warmth(&[31, 32], 2), 54.0);
        assert_eq!(piece_warmth(slot(31) | slot(32), 2, true), 83.0);
    }
}
