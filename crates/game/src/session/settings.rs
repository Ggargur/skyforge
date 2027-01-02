//! The journal's settings rows and what a change does to the game
//! ([`crate::settings`] keeps the values).
//!
//! The rows are those of the movie's three lists that something in the port
//! answers to; the movie drops the others. The sound categories are those
//! whose `SNCT` record has the "should appear on menu" flag, their volume
//! its `UNAM` default.

use std::collections::HashMap;

use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::sound::{SNCT_ON_MENU, Snct};
use sky_runtime::Runtime;
use sky_runtime::survival::SurvivalMode;
use sky_ui::{JournalOption, JournalWidget};

use super::Session;
use crate::audio::AudioOut;
use crate::combat::Difficulty;
use crate::settings::*;

/// The sliders run 0 to 1; the look sensitivity's ends here.
/// TODO(unverified): the original's range, and the brightness's.
const SENSITIVITY_TOP: f32 = 0.025;
/// Sound categories listed at most (vanilla: 4).
const MAX_CATEGORIES: usize = 32;
const MASTER_ID: u16 = 99;
const SURVIVAL_ID: u16 = 98;
const FIRST_CATEGORY_ID: u16 = 100;
/// [`ROWS`]'s id of the difficulty, after which the Survival Mode row goes.
const DIFFICULTY_ID: u16 = 3;

/// The stepper's places, as the movie names them.
const DIFFICULTIES: [&str; 6] = [
    "$Very Easy",
    "$Easy",
    "$Normal",
    "$Hard",
    "$Very Hard",
    "$Legendary",
];

/// Category (gameplay, display), id, key, the movie's name.
const ROWS: [(u8, u16, &str, &str); 9] = [
    (0, 1, INVERT_Y, "$Invert Y"),
    (0, 2, SENSITIVITY, "$Look Sensitivity"),
    (0, 3, DIFFICULTY, "$Difficulty"),
    (0, 4, SAVE_ON_TRAVEL, "$Save on Travel"),
    (1, 5, BRIGHTNESS, "$Brightness"),
    (1, 6, HUD_OPACITY, "$HUD Opacity"),
    (1, 7, CROSSHAIR, "$Crosshair"),
    (1, 8, DIALOGUE_SUBTITLES, "$Dialogue Subtitles"),
    (1, 9, GENERAL_SUBTITLES, "$General Subtitles"),
];

/// A sound category of the settings.
pub(super) struct SoundSlider {
    id: GlobalFormId,
    editor_id: String,
}

fn to_row(key: &str, value: f32) -> f32 {
    if key == SENSITIVITY {
        value / SENSITIVITY_TOP
    } else {
        value
    }
}

/// `base` is the ini's value or the default.
fn from_row(key: &str, value: f32, base: f32) -> f32 {
    if key == SENSITIVITY {
        // Never so low that the mouse is dead, unless the ini had it so.
        value.max((base / SENSITIVITY_TOP).min(0.05)) * SENSITIVITY_TOP
    } else {
        value
    }
}

/// The Survival Mode row, when the mode's script offers the switch. Not a
/// preference: the value is the game's global, kept by its saves. It has no
/// default of its own: a reset of the page puts back what it was as the
/// journal opened.
/// TODO(unverified): what the original's reset does to it.
fn survival_row(mode: Option<SurvivalMode>) -> Option<JournalOption> {
    let wanted = f32::from(u8::from(mode.filter(|m| m.offered)?.wanted));
    Some(JournalOption {
        category: 0,
        id: SURVIVAL_ID,
        text: "$Survival Mode".to_owned(),
        widget: JournalWidget::Checkbox,
        value: wanted,
        default: wanted,
    })
}

impl<A: AudioOut> Session<A> {
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Reads the menu's sound categories and their volumes, once.
    pub(super) fn load_sound_sliders(&mut self) {
        if self.sound_sliders.is_some() {
            return;
        }
        let mut out = Vec::new();
        for id in self.world.ids_with_signature(*b"SNCT") {
            if out.len() >= MAX_CATEGORIES {
                break;
            }
            let record = self.world.with_record(id, |info, body| {
                let r = Snct::decode(body, info.localized).ok()?;
                let menu = r.flags.is_some_and(|f| f & SNCT_ON_MENU != 0);
                menu.then(|| (r.edid.into_owned(), r.menu_default.unwrap_or(1.0)))
            });
            let Some(Ok(Some((editor_id, default)))) = record else {
                continue;
            };
            self.settings.add_volume(&editor_id, id.0, default);
            out.push(SoundSlider { id, editor_id });
        }
        self.sound_sliders = Some(out);
    }

    /// The journal's rows as they stand.
    pub(super) fn journal_options(&mut self) -> Vec<JournalOption> {
        self.load_sound_sliders();
        let s = &self.settings;
        let row = |category, id, key: &str, text: &str, widget| JournalOption {
            category,
            id,
            text: text.to_owned(),
            widget,
            value: to_row(key, s.get(key)),
            default: to_row(key, s.base(key)),
        };
        let widget = |key| match key {
            DIFFICULTY => JournalWidget::Stepper(&DIFFICULTIES),
            SENSITIVITY | BRIGHTNESS | HUD_OPACITY => JournalWidget::Slider,
            _ => JournalWidget::Checkbox,
        };
        let mut out: Vec<JournalOption> = ROWS
            .iter()
            .map(|&(c, id, key, text)| row(c, id, key, text, widget(key)))
            .collect();
        let runtime = self.scripts.as_ref().and_then(|s| s.host.runtime());
        if let Some(survival) = survival_row(runtime.and_then(Runtime::survival_mode)) {
            let at = out.iter().position(|o| o.id == DIFFICULTY_ID);
            out.insert(at.map_or(out.len(), |i| i + 1), survival);
        }
        let slider = JournalWidget::Slider;
        out.push(row(2, MASTER_ID, MASTER_VOLUME, "$Master", slider.clone()));
        for (i, c) in self.sound_sliders.iter().flatten().enumerate() {
            let key = format!("{VOLUME_PREFIX}{}", c.editor_id);
            let id = FIRST_CATEGORY_ID + i as u16;
            // Named here: the string tables are read after the sound
            // starts.
            let name = self.names.as_ref().and_then(|n| n.full(&self.world, c.id));
            let name = name.as_deref().unwrap_or(&c.editor_id);
            out.push(row(2, id, &key, name, slider.clone()));
        }
        out
    }

    /// The player moved the row `id` to `value`: it works at once.
    pub(super) fn set_option(&mut self, id: u16, value: f32) {
        if id == SURVIVAL_ID {
            let runtime = self.scripts.as_mut().and_then(|s| s.host.runtime_mut());
            if let Some(rt) = runtime {
                rt.set_survival_wanted(value == 1.0);
            }
            return;
        }
        let key = match ROWS.iter().find(|r| r.1 == id) {
            Some(r) => r.2.to_owned(),
            None if id == MASTER_ID => MASTER_VOLUME.to_owned(),
            None => {
                let at = id.checked_sub(FIRST_CATEGORY_ID).map(usize::from);
                let slider = at.and_then(|i| self.sound_sliders.as_ref()?.get(i));
                let Some(c) = slider else {
                    return;
                };
                format!("{VOLUME_PREFIX}{}", c.editor_id)
            }
        };
        let value = from_row(&key, value, self.settings.base(&key));
        if self.settings.set(&key, value) {
            self.apply_setting(&key);
        }
    }

    /// A changed setting does its work.
    pub(super) fn apply_setting(&mut self, key: &str) {
        match key {
            DIFFICULTY => {
                let at = self.settings.get(DIFFICULTY).round() as usize;
                self.difficulty = Difficulty::ALL[at.min(Difficulty::ALL.len() - 1)];
            }
            INVERT_Y => self.controls.invert_y = self.settings.on(INVERT_Y),
            SENSITIVITY => self.controls.sensitivity = self.settings.get(SENSITIVITY),
            SAVE_ON_TRAVEL => self.saves.autosave = self.settings.on(SAVE_ON_TRAVEL),
            k if k.starts_with(VOLUME_PREFIX) => self.apply_volumes(),
            // The rest is read where it shows.
            _ => {}
        }
    }

    pub(super) fn apply_volumes(&mut self) {
        let Some(audio) = self.audio.as_mut() else {
            return;
        };
        let sliders = self.sound_sliders.iter().flatten();
        let volumes: HashMap<GlobalFormId, (&str, f32)> = sliders
            .map(|c| {
                let key = format!("{VOLUME_PREFIX}{}", c.editor_id);
                (c.id, (c.editor_id.as_str(), self.settings.get(&key)))
            })
            .collect();
        audio.set_user_volumes(self.settings.get(MASTER_VOLUME), &volumes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_survival_row_is_there_when_offered_and_has_no_default_of_its_own() {
        let mode = |offered, wanted| {
            Some(SurvivalMode {
                offered,
                wanted,
                ..SurvivalMode::default()
            })
        };
        assert_eq!(survival_row(None), None);
        assert_eq!(survival_row(mode(false, true)), None);
        for wanted in [false, true] {
            let row = survival_row(mode(true, wanted)).expect("offered");
            assert_eq!(row.value == 1.0, wanted);
            assert_eq!(row.default, row.value);
        }
    }

    #[test]
    fn a_reset_gives_a_small_ini_sensitivity_back() {
        let reset = |base| from_row(SENSITIVITY, to_row(SENSITIVITY, base), base);
        assert!((reset(0.0005) - 0.0005).abs() < 1e-7);
        // A slider dragged to its end still moves the view.
        assert!((from_row(SENSITIVITY, 0.0, 0.0125) - 0.00125).abs() < 1e-7);
    }
}
