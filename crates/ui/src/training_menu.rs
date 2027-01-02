//! The training menu (`interface/trainingmenu.swf`): the skill a trainer
//! teaches, its meter, the trainer's rank, the trainings taken this level,
//! what the next costs and the player's gold, over a Train and an Exit
//! button.
//!
//! The movie's names are its own. Its root clip `TrainingMenuObj` is a
//! `TrainingMenu` whose `TrainingCard` holds the text fields
//! `SkillName`, `TrainerSkill`, `TimesTrained`, `TrainCost` and
//! `CurrentGold` and the meter `SkillMeter` (`Components.Meter`, filled
//! with `SetPercent`). The two CLIK buttons call the game through
//! `GameDelegate`: `Train` and `Exit`. The movie takes no keys of its
//! own (the buttons only show their art, E and Tab): E, Enter or Space
//! press Train and Escape or Tab press Exit, the way the mouse would.
//!
//! The card's four labels (`$Trainer`, `$Times Trained This Level`,
//! `$Cost`, `$Player Gold`) are the movie's own text, translated like any
//! other.
//!
//! # Sources
//!
//! `interface/trainingmenu.swf` of the game's data: the names as the
//! file and the running movie give them; whether its code was read when
//! the module was written is not recorded. Its compiled ActionScript
//! was read and compared with this module (docs/clean-room.md, "The
//! interface movies"); nothing of the movie's code is here.

use crate::menu::{Menu, UiKey, UiMouse, Value};

/// The movie.
pub const PATH: &str = "interface/trainingmenu.swf";

const ROOT: &str = "_root.TrainingMenuObj";
const CARD: &str = "_root.TrainingMenuObj.TrainingCard";
const TRAIN_BUTTON: &str = "_root.TrainingMenuObj.TrainingCard.AcceptButton";
const EXIT_BUTTON: &str = "_root.TrainingMenuObj.TrainingCard.ExitButton";

/// What the card shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrainingInfo {
    /// The skill's name.
    pub skill: String,
    /// The trainer's rank ("Journeyman", "Expert", "Master").
    pub rank: String,
    /// The player's way to the skill's next level, 0 to 1.
    pub progress: f32,
    /// Trainings taken this level, and how many there may be.
    pub trained: u8,
    pub allowed: u8,
    /// What the next training costs, and the player's gold.
    pub cost: u32,
    pub gold: u32,
}

/// What the player did in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrainingEvent {
    /// Train was pressed: the game trains, then sends the card again
    /// ([`TrainingMenu::set_info`]).
    Train,
    Closed,
}

/// The training menu.
pub struct TrainingMenu {
    menu: Menu,
    open: bool,
    initialized: bool,
    info: TrainingInfo,
    events: Vec<TrainingEvent>,
    drawn: Option<std::time::Instant>,
}

impl TrainingMenu {
    pub fn new(menu: Menu) -> TrainingMenu {
        TrainingMenu {
            menu,
            open: false,
            initialized: false,
            info: TrainingInfo::default(),
            events: Vec::new(),
            drawn: None,
        }
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Runs the menu on another movie (the base game's, when a mod's
    /// misbehaves); an open menu opens again on it. Returns the old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
        if self.open {
            let info = self.info.clone();
            self.open(info);
        }
        old
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The card as last sent.
    pub fn info(&self) -> &TrainingInfo {
        &self.info
    }

    /// Shows the menu with `info` on the card.
    pub fn open(&mut self, info: TrainingInfo) {
        if !self.initialized {
            self.menu.invoke("_root.SetPlatform", &[Value::Number(0.0)]);
            self.initialized = true;
        }
        self.menu.set(&format!("{ROOT}._visible"), true.into());
        self.open = true;
        self.drawn = None;
        self.set_info(info);
    }

    pub fn close(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.menu.set(&format!("{ROOT}._visible"), false.into());
        self.events.push(TrainingEvent::Closed);
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<TrainingEvent> {
        std::mem::take(&mut self.events)
    }

    /// Fills the card.
    pub fn set_info(&mut self, info: TrainingInfo) {
        let text = |m: &mut Menu, field: &str, s: String| {
            m.set(&format!("{CARD}.{field}.text"), Value::String(s));
        };
        text(&mut self.menu, "SkillName", info.skill.to_uppercase());
        text(&mut self.menu, "TrainerSkill", info.rank.clone());
        text(
            &mut self.menu,
            "TimesTrained",
            format!("{}/{}", info.trained, info.allowed),
        );
        text(&mut self.menu, "TrainCost", info.cost.to_string());
        text(&mut self.menu, "CurrentGold", info.gold.to_string());
        self.menu.invoke(
            &format!("{CARD}.SkillMeter.SetPercent"),
            &[Value::Number(f64::from(percent(info.progress)))],
        );
        self.info = info;
    }

    /// Runs the movie and reads its calls; once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if !self.open {
            return;
        }
        self.menu.advance(dt);
        self.handle_calls();
    }

    fn handle_calls(&mut self) {
        for call in self.menu.take_calls() {
            match call.name.as_str() {
                "Train" => self.events.push(TrainingEvent::Train),
                "Exit" => self.close(),
                _ => {}
            }
        }
    }

    /// Draws the menu at most at the movie's frame rate.
    pub fn render(&mut self) {
        if !self.open {
            return;
        }
        let interval = std::time::Duration::from_secs_f64(1.0 / self.menu.frame_rate().max(1.0));
        if self.drawn.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.drawn = Some(std::time::Instant::now());
        self.menu.render();
    }

    /// A key: E, Enter or Space train, Escape or Tab leave.
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open {
            return;
        }
        self.menu.key(key, down);
        if !down {
            return;
        }
        match key {
            UiKey::Enter | UiKey::Space | UiKey::Letter('e') => {
                self.menu.click(TRAIN_BUTTON);
            }
            UiKey::Escape | UiKey::Tab => {
                self.menu.click(EXIT_BUTTON);
            }
            _ => {}
        }
        self.handle_calls();
    }

    pub fn mouse(&mut self, m: UiMouse) {
        if self.open {
            self.menu.mouse(m);
            self.handle_calls();
        }
    }
}

/// A share as the meter takes it, 0 to 100.
fn percent(share: f32) -> f32 {
    if share.is_finite() {
        (share * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meter_takes_a_share_as_a_percent() {
        assert_eq!(percent(0.25), 25.0);
        assert_eq!(percent(2.0), 100.0);
        assert_eq!(percent(-1.0), 0.0);
        assert_eq!(percent(f32::NAN), 0.0);
    }
}
