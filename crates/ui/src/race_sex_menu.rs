//! Character creation's movie (`interface/racesex_menu.swf`): the race
//! tab with its list and the race's description, the body tab with the sex
//! and weight, the head tab with its sliders, and the name asked at the end in the movie's own field.
//!
//! The panels are `_root.RaceSexMenuBaseInstance.RaceSexPanelsInstance`.
//! The game calls, through `GameDelegate`, `SetCategoriesList` (a text and
//! a flag for each tab, the race tab first), `SetRaceList` (name,
//! description and whether worn, for each race), `SetSliders` (text, the
//! tab's flag, the call to make, minimum, maximum, position, step and an
//! id, for each slider), `SetNameText` and `SetRaceText` (the bar below),
//! `ShowTextEntry` (the movie's field rather than a console's keyboard),
//! `ShowTextEntryField` and `HideLoadingIcon`. The movie calls back with
//! `ChangeRace` (the race's place; a little after the choice rests, its loading icon up until the game hides it), a slider's own
//! call (position, id; the movie's names for them are `ChangeSex`,
//! `ChangeWeight`, `ChangeHeadPreset`, `ChangeHeadPart`, `ChangeHairColorPreset`,
//! `ChangeFaceDetails`, `ChangeTintingMask`, `ChangePreset` for a face
//! type and `ChangeDoubleMorph` for a face morph), `ZoomPC` (the face or the body), `ConfirmDone`,
//! `ChangeName` (the name, or nothing when it was given up),
//! `SetAllowTextInput` and `PlaySound`.
//!
//! A slider of a list goes by place in it, one step each. The movie has no
//! colour picker: a tint's colour is such a slider over the colours the race
//! offers, and a face morph one over its steps.
//!
//! TODO(unverified): the tabs and which slider is on which, their texts
//! (`$RACE` is the interface translation's; the rest are written here),
//! the weight's step, the preset slider's tab, which tint sliders the original has and their
//! texts, that the original asks for no confirmation before the name, and the keys: R is
//! the movie's Done button, Escape gives the name up (the movie's Tab).
//!
//! # Sources
//!
//! `interface/racesex_menu.swf` of the game's data, its compiled
//! ActionScript read (docs/clean-room.md, "The interface movies"); nothing
//! of its code is here. `interface/translate_english.txt`.

use crate::menu::{Menu, UiCall, UiKey, UiMouse, Value};

/// The movie.
pub const PATH: &str = "interface/racesex_menu.swf";

const ROOT: &str = "_root.RaceSexMenuBaseInstance.RaceSexPanelsInstance";
/// The tabs' flags, which a slider names its tab with.
const RACE_TAB: f64 = 1.0;
const BODY_TAB: f64 = 2.0;
const HEAD_TAB: f64 = 4.0;
const WEIGHT: &str = "ChangeWeight";
/// The weight slider's places. Every slider steps by one: the movie sets a
/// slider's position before its step, so a clip reused after a coarser one
/// would round it.
const WEIGHT_PLACES: u8 = 20;
const SEX: &str = "ChangeSex";

/// A race the menu lists.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RaceEntry {
    pub name: String,
    /// What it says of the race and its bonuses.
    pub description: String,
}

/// A slider that walks a list of the game's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Hair,
    HairColor,
    FacialHair,
    Eyes,
    Brows,
    Scar,
    Complexion,
    /// A tint slider, by its place among them, the skin tone first.
    Tint(u8),
    /// A face slider by number: a morph below 18, else a type.
    Face(u8),
    /// The race's preset heads.
    Preset,
}

/// The face sliders' numbers that are morphs, and all of them.
const FACE_MORPHS: u8 = 18;
const FACES: u8 = 21;

/// The tint sliders' texts, the skin tone first.
const TINTS: [&str; 16] = [
    "Skin tone",
    "War paint",
    "War paint color",
    "Dirt",
    "Dirt color",
    "Lip color",
    "Cheek color",
    "Eyeliner",
    "Eye shadow",
    "Under eye color",
    "Lower cheek color",
    "Laugh lines",
    "Nose color",
    "Chin color",
    "Neck color",
    "Forehead color",
];
/// The ids of the face sliders start here, past the tints'.
const FACE_IDS: u8 = 32;
/// The ids of the tint sliders start here; those of the lists at 2.
const TINT_IDS: u8 = 16;

impl Control {
    const ALL: [Control; 8] = [
        Control::Hair,
        Control::HairColor,
        Control::FacialHair,
        Control::Eyes,
        Control::Brows,
        Control::Scar,
        Control::Complexion,
        Control::Preset,
    ];

    /// The id its slider goes by.
    fn id(self) -> u8 {
        match self {
            Control::Tint(n) => TINT_IDS.saturating_add(n),
            Control::Face(n) => FACE_IDS.saturating_add(n),
            list => 2 + Control::ALL.iter().position(|&c| c == list).unwrap_or(0) as u8,
        }
    }

    fn from_id(id: f64) -> Option<Control> {
        let faces = f64::from(FACE_IDS);
        if id >= faces {
            let n = (id - faces) as u8;
            return (n < FACES).then_some(Control::Face(n));
        }
        let tints = f64::from(TINT_IDS);
        if id >= tints {
            let n = (id - tints) as usize;
            return (n < TINTS.len()).then_some(Control::Tint(n as u8));
        }
        (id >= 2.0).then(|| Control::ALL.get((id - 2.0) as usize).copied())?
    }

    /// Its text and the movie's call for it.
    fn slider(self) -> (&'static str, &'static str) {
        match self {
            Control::Hair => ("Hair", "ChangeHeadPart"),
            Control::HairColor => ("Hair color", "ChangeHairColorPreset"),
            Control::FacialHair => ("Facial hair", "ChangeHeadPart"),
            Control::Eyes => ("Eyes", "ChangeHeadPart"),
            Control::Brows => ("Brow", "ChangeHeadPart"),
            Control::Scar => ("Scar", "ChangeHeadPart"),
            Control::Complexion => ("Complexion", "ChangeFaceDetails"),
            Control::Tint(n) => (
                TINTS.get(usize::from(n)).copied().unwrap_or_default(),
                "ChangeTintingMask",
            ),
            // Its text is the game's ([`RaceSexInfo::face_texts`]).
            Control::Face(n) if n < FACE_MORPHS => ("", "ChangeDoubleMorph"),
            Control::Face(_) => ("", "ChangePreset"),
            Control::Preset => ("Preset", "ChangeHeadPreset"),
        }
    }
}

/// What a list slider holds: the worn one's place among `count`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub control: Control,
    pub at: usize,
    pub count: usize,
}

/// What the menu opens with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RaceSexInfo {
    /// The body's weight, 0..=100.
    pub weight: u8,
    pub choices: Vec<Choice>,
    /// The face sliders' texts, by number.
    pub face_texts: Vec<String>,
    pub races: Vec<RaceEntry>,
    /// The worn one's place in `races`.
    pub race: usize,
    pub female: bool,
    pub name: String,
}

/// What the player did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RaceSexEvent {
    /// The race at this place of the list.
    Race(usize),
    Female(bool),
    /// The body's weight, 0..=100.
    Weight(u8),
    /// The place chosen on a list slider.
    Choice(Control, usize),
    /// The face (true) or the body is looked at.
    Zoom(bool),
    /// Character creation ends with this name; the menu has closed.
    Done(String),
    Sound(String),
}

/// The race and sex menu.
pub struct RaceSexMenu {
    menu: Menu,
    open: bool,
    initialized: bool,
    naming: bool,
    info: RaceSexInfo,
    events: Vec<RaceSexEvent>,
    drawn: Option<std::time::Instant>,
}

impl RaceSexMenu {
    pub fn new(menu: Menu) -> RaceSexMenu {
        RaceSexMenu {
            menu,
            open: false,
            initialized: false,
            naming: false,
            info: RaceSexInfo::default(),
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

    /// Runs the menu on another movie; an open menu opens again on it.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
        if self.open {
            let info = std::mem::take(&mut self.info);
            self.open(info);
        }
        old
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the name field has the keyboard.
    pub fn wants_text(&self) -> bool {
        self.open && self.naming
    }

    pub fn open(&mut self, info: RaceSexInfo) {
        if !self.initialized {
            self.menu.invoke("_root.InitExtensions", &[]);
            let pc = [Value::Number(0.0), Value::Bool(false)];
            self.menu.invoke("_root.SetPlatform", &pc);
            self.initialized = true;
        }
        self.menu.set("_root._visible", true.into());
        let text = |s: &str| Value::String(s.to_owned());
        let tabs = [
            text("$RACE"),
            Value::Number(RACE_TAB),
            text("BODY"),
            Value::Number(BODY_TAB),
            text("HEAD"),
            Value::Number(HEAD_TAB),
        ];
        self.menu.delegate("SetCategoriesList", &tabs);
        self.send_sliders(&info);
        let races: Vec<Value> = info
            .races
            .iter()
            .enumerate()
            .flat_map(|(i, r)| {
                [
                    text(&r.name),
                    text(&r.description),
                    Value::Number(f64::from(u8::from(i == info.race))),
                ]
            })
            .collect();
        self.menu.delegate("SetRaceList", &races);
        self.menu.delegate("SetNameText", &[text(&info.name)]);
        self.menu.delegate("HideLoadingIcon", &[]);
        self.menu.take_calls();
        self.info = info;
        self.open = true;
        self.naming = false;
        self.drawn = None;
    }

    /// Every slider: text, tab, the movie's call, minimum, maximum,
    /// position, step and id.
    fn send_sliders(&mut self, info: &RaceSexInfo) {
        let mut sliders = Vec::new();
        let mut add = |name: &str, tab, call: &str, max, at, step, id| {
            sliders.extend([
                Value::String(name.to_owned()),
                Value::Number(tab),
                Value::String(call.to_owned()),
                Value::Number(0.0),
                Value::Number(max),
                Value::Number(at),
                Value::Number(step),
                Value::Number(id),
            ]);
        };
        let female = f64::from(u8::from(info.female));
        add("Sex", BODY_TAB, SEX, 1.0, female, 1.0, 0.0);
        let places = f64::from(WEIGHT_PLACES);
        let weight = (f64::from(info.weight) * places / 100.0).round();
        add("Weight", BODY_TAB, WEIGHT, places, weight, 1.0, 1.0);
        for c in info.choices.iter().filter(|c| c.count > 1) {
            let (mut name, call) = c.control.slider();
            if let Control::Face(n) = c.control {
                name = info
                    .face_texts
                    .get(usize::from(n))
                    .map_or("", String::as_str);
            }
            let id = f64::from(c.control.id());
            // The skin tone colors the whole body, and a preset sets it.
            let tab = if matches!(c.control, Control::Tint(0) | Control::Preset) {
                BODY_TAB
            } else {
                HEAD_TAB
            };
            add(name, tab, call, (c.count - 1) as f64, c.at as f64, 1.0, id);
        }
        // The movie registers this one under a method it does not have:
        // the function itself is called.
        self.menu.invoke(&format!("{ROOT}.SetSliders"), &sliders);
    }

    /// Other lists for the sliders (another race, sex or preset), and the
    /// weight they stand at.
    pub fn set_choices(&mut self, weight: u8, choices: Vec<Choice>) {
        if self.open {
            let mut info = std::mem::take(&mut self.info);
            info.weight = weight;
            info.choices = choices;
            self.send_sliders(&info);
            self.info = info;
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.naming = false;
        self.menu.set("_root._visible", false.into());
    }

    /// What happened since the last take.
    pub fn take_events(&mut self) -> Vec<RaceSexEvent> {
        std::mem::take(&mut self.events)
    }

    /// Runs the movie and reads its calls; once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if self.open {
            self.menu.advance(dt);
            self.handle_calls();
        }
    }

    /// Draws the menu at most at the movie's frame rate.
    pub fn render(&mut self) {
        let interval = std::time::Duration::from_secs_f64(1.0 / self.menu.frame_rate().max(1.0));
        if !self.open || self.drawn.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.drawn = Some(std::time::Instant::now());
        self.menu.render();
    }

    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open {
            return;
        }
        // The movie gives the name up on Tab. Otherwise it has no use for
        // Tab, which as a Flash player's own key would take the focus off
        // the lists.
        let key = match key {
            UiKey::Escape if self.naming => UiKey::Tab,
            UiKey::Tab if down && !self.naming => return,
            k => k,
        };
        if down && !self.naming && key == UiKey::Letter('r') {
            self.menu.invoke(&format!("{ROOT}.onDoneClicked"), &[]);
        } else {
            self.menu.key(key, down);
        }
        self.handle_calls();
    }

    pub fn text_input(&mut self, c: char) {
        if self.wants_text() {
            self.menu.text_input(c);
            self.handle_calls();
        }
    }

    pub fn mouse(&mut self, m: UiMouse) {
        if self.open {
            self.menu.mouse(m);
            self.handle_calls();
        }
    }

    /// Gives the keyboard to a part of the panels.
    fn focus(&mut self, part: &str) {
        let path = Value::String(format!("{ROOT}.{part}"));
        self.menu.invoke("Selection.setFocus", &[path]);
    }

    fn take_selected_race(&mut self) {
        let path = format!("{ROOT}._SubList1.selectedIndex");
        if let Value::Number(n) = self.menu.get(&path)
            && n >= 0.0
            && (n as usize) < self.info.races.len()
            && n as usize != self.info.race
        {
            self.info.race = n as usize;
            self.events.push(RaceSexEvent::Race(self.info.race));
        }
    }

    fn handle_calls(&mut self) {
        for call in self.menu.take_calls() {
            self.handle(&call);
        }
    }

    fn handle(&mut self, call: &UiCall) {
        if !self.open {
            return;
        }
        // `GameDelegate` puts its own id before what the movie sends.
        let args = call.args.get(1..).unwrap_or_default();
        let number = |i: usize| match args.get(i) {
            Some(Value::Number(n)) => Some(*n),
            _ => None,
        };
        match call.name.as_str() {
            "ChangeRace" => {
                let at = number(0).filter(|n| *n >= 0.0).map(|n| n as usize);
                // The movie's timer for a race not rested yet outlives the
                // menu: a call for another than the selected one is stale.
                let selected = self.menu.get(&format!("{ROOT}._SubList1.selectedIndex"));
                let at = at.filter(|&a| selected == Value::Number(a as f64));
                if let Some(at) = at.filter(|&a| a < self.info.races.len()) {
                    self.info.race = at;
                    self.events.push(RaceSexEvent::Race(at));
                    let name = Value::String(self.info.races[at].name.clone());
                    self.menu.delegate("SetRaceText", &[name]);
                }
                self.menu.delegate("HideLoadingIcon", &[]);
            }
            SEX => {
                if let Some(n) = number(0) {
                    self.info.female = n >= 0.5;
                    self.events.push(RaceSexEvent::Female(self.info.female));
                }
            }
            WEIGHT => {
                if let Some(n) = number(0).filter(|n| n.is_finite()) {
                    let places = f64::from(WEIGHT_PLACES);
                    self.info.weight = (n.clamp(0.0, places) * 100.0 / places).round() as u8;
                    self.events.push(RaceSexEvent::Weight(self.info.weight));
                }
            }
            "ChangeHeadPreset"
            | "ChangeHeadPart"
            | "ChangeHairColorPreset"
            | "ChangeFaceDetails"
            | "ChangeTintingMask"
            | "ChangePreset"
            | "ChangeDoubleMorph" => {
                let control = number(1).and_then(Control::from_id);
                let choice = self
                    .info
                    .choices
                    .iter_mut()
                    .find(|c| Some(c.control) == control);
                if let (Some(n), Some(choice)) = (number(0).filter(|n| *n >= 0.0), choice) {
                    let at = n.round() as usize;
                    if at < choice.count && at != choice.at {
                        choice.at = at;
                        self.events.push(RaceSexEvent::Choice(choice.control, at));
                    }
                }
            }
            "ZoomPC" => {
                if let Some(Value::Bool(face)) = args.first() {
                    self.events.push(RaceSexEvent::Zoom(*face));
                }
            }
            "ConfirmDone" if !self.naming => {
                self.naming = true;
                self.menu.delegate("ShowTextEntry", &[Value::Bool(true)]);
                self.menu.delegate("ShowTextEntryField", &[]);
                // The keys go to the field, not to what was clicked last.
                self.focus("NameEntryInstance.TextInputInstance.textField");
            }
            "ChangeName" => match args.first() {
                Some(Value::String(name)) if !name.trim().is_empty() => {
                    let name = name.trim().to_owned();
                    // The movie reports a race only once the choice has
                    // rested: one chosen just before is read from the list.
                    self.take_selected_race();
                    self.events.push(RaceSexEvent::Done(name));
                    self.close();
                }
                _ => {
                    self.naming = false;
                    // The Tab that gave it up also moved the focus on:
                    // the arrows go to the shown tab's list again.
                    let tab = format!("{ROOT}._CategoriesList.selectedIndex");
                    let body = matches!(self.menu.get(&tab), Value::Number(n) if n > 0.0);
                    self.focus(if body { "_SubList2" } else { "_SubList1" });
                }
            },
            "PlaySound" => {
                if let Some(Value::String(s)) = args.first() {
                    self.events.push(RaceSexEvent::Sound(s.clone()));
                }
            }
            _ => {}
        }
    }
}
