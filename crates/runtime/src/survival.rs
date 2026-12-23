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

use sky_loadorder::GlobalFormId;

use crate::Runtime;
use crate::natives::lock;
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
    /// The temperature meter's state, below [`TEMPERATURES`].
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

impl Runtime {
    /// Survival Mode's state; None without its plugin. Asked every frame,
    /// so the globals are remembered as those a condition reads are, not
    /// decoded from their records again.
    pub fn survival_mode(&self) -> Option<SurvivalMode> {
        let mut st = lock(&self.shared);
        let mut read =
            |plugin, local| form(&st, plugin, local).and_then(|id| st.global(id));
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

    /// The settings' switch. The mode's main script acts on it a few seconds
    /// of play later. False without the plugin.
    pub fn set_survival_wanted(&mut self, on: bool) -> bool {
        let id = form(&lock(&self.shared), PLUGIN, TOGGLE);
        id.is_some_and(|id| self.set_global(id, f32::from(u8::from(on))))
    }
}
