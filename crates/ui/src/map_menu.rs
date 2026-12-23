//! The world map's movie (`interface/map.swf`): the markers, their names
//! and the bar. The world behind it is the game's ([`MapMenu::take_input`]
//! gives what the player did to move it).
//!
//! From reading the movie's ActionScript (`map.swf`; see
//! `docs/clean-room.md`), in our own words. `_root.WorldMap` is the menu:
//!
//! - Its `MarkerData` array is read twice. To make the clips,
//!   `SetNumMarkers(n)` and then `CreateMarkers()` while
//!   `GetCreatingMarkers()` (ten a call), over name, icon number and "not
//!   found" per marker. To place them, the `RefreshMarkers` delegate, over
//!   shown, x, y (shares of the screen) and rotation (degrees).
//! - An icon number is the record's `TNAM`; [`PLAYER_ICON`] is the
//!   player's arrow, named to the movie in `PlayerLocationMarkerType`.
//! - `SetSelectedMarker(i)` rolls over a marker (-1: none) and
//!   `MarkerDescriptionObj.SetDescription(title, lines)` fills its box.
//!   The movie's list of clips has, before the player's arrow, the player's
//!   marker (65), one for several quest targets ([`SEVERAL_TARGETS_ICON`]),
//!   one for the door to one ([`QUEST_DOOR_ICON`]) and one for a target
//!   ([`QUEST_ICON`]). A line of the box is an `Item` and a `Value`; a
//!   colon follows an `Item` that is not empty.
//! - `ClickSelectedMarker()` makes the movie call `MarkerClick(i)`.
//!   `CurrentLocationCallback` asks for the player's place.
//! - A press outside the bar calls `ClickCallback`, with no place: the
//!   game knows the cursor's. The bar's "Set Destination" shows the left
//!   mouse button (`Mouse1`), and its "Current Location" the E key.
//! - The bar's Journal button (shown with the J key) calls
//!   `OpenJournalCallback`;
//!   `ShowJournal(shown)` hides the bar while the journal is over the map.
//!
//! A movie serves one opening: the layer drops it when it closes, so
//! nothing is kept for the next (compare #350).

use crate::item_menu::obj;
use crate::menu::{Menu, UiKey, UiMouse, Value};

/// The movie.
pub const PATH: &str = "interface/map.swf";

/// The icon of the player's arrow (`YouAreHereMarker` in the movie's list).
pub const PLAYER_ICON: u8 = 66;
/// The icons of a quest target, the door on the way to one, and a place
/// that stands for several objectives.
pub const QUEST_ICON: u8 = 62;
pub const QUEST_DOOR_ICON: u8 = 63;
pub const SEVERAL_TARGETS_ICON: u8 = 64;
/// The icon of the player's own marker.
pub const PLAYER_MARKER_ICON: u8 = 65;

const ROOT: &str = "_root.WorldMap";
/// A press that moves less than this share of the screen is a click.
const CLICK: f32 = 0.005;

/// A marker's clip to make.
#[derive(Debug, Clone, PartialEq)]
pub struct MapIcon {
    pub name: String,
    pub icon: u8,
    /// Shown as its outline.
    pub undiscovered: bool,
    /// The lines under the name when rolled over.
    pub lines: Vec<String>,
}

/// Where a marker's clip is, in shares of the screen (from the top left).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MapSpot {
    pub shown: bool,
    pub at: [f32; 2],
    /// Degrees, clockwise.
    pub rotation: f32,
}

/// What the player did to the view since the last take.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MapInput {
    /// The drag, in shares of the screen.
    pub drag: [f32; 2],
    /// The turn (the right button held), in pixels of raw mouse motion.
    pub turn: [f32; 2],
    /// Wheel notches, positive away from the player (zoom in).
    pub wheel: f32,
    /// The movement keys held: up, down, left, right.
    pub held: [bool; 4],
    /// Where the cursor is, in shares of the screen.
    pub cursor: Option<[f32; 2]>,
}

/// What the player asked of the menu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MapEvent {
    /// The marker of this index was clicked.
    Picked(usize),
    /// The map was clicked away from every marker, at this share of the
    /// screen.
    Clicked([f32; 2]),
    /// The key that places the player's marker, at the cursor.
    Place([f32; 2]),
    /// The bar's "current location".
    CurrentLocation,
    /// The bar's "journal".
    Journal,
    Closed,
}

/// The map menu.
pub struct MapMenu {
    menu: Menu,
    open: bool,
    icons: Vec<MapIcon>,
    /// The bar's date and the clips' places, to give another movie.
    date: String,
    spots: Vec<MapSpot>,
    selected: Option<usize>,
    input: MapInput,
    /// Where the button went down, while it is held, and whether it moved.
    press: Option<([f32; 2], bool)>,
    /// The movie said the press was outside its bar.
    outside: bool,
    events: Vec<MapEvent>,
    drawn: Option<std::time::Instant>,
}

impl MapMenu {
    pub fn new(mut menu: Menu) -> MapMenu {
        menu.invoke("_root.InitExtensions", &[]);
        menu.invoke("_root.SetPlatform", &[0.into(), false.into()]);
        menu.set(
            &format!("{ROOT}.PlayerLocationMarkerType"),
            f64::from(PLAYER_ICON).into(),
        );
        MapMenu {
            menu,
            open: true,
            icons: Vec::new(),
            date: String::new(),
            spots: Vec::new(),
            selected: None,
            input: MapInput::default(),
            press: None,
            outside: false,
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

    /// Runs on another movie (the base game's, when a mod's misbehaves).
    pub fn replace_menu(&mut self, menu: Menu) {
        let icons = std::mem::take(&mut self.icons);
        let fresh = MapMenu::new(menu);
        self.menu = fresh.menu;
        self.selected = None;
        let date = std::mem::take(&mut self.date);
        self.set_date(&date);
        self.set_markers(icons);
        let spots = std::mem::take(&mut self.spots);
        self.place(&spots);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The bar's date.
    pub fn set_date(&mut self, date: &str) {
        self.date = date.to_owned();
        self.menu
            .delegate("SetDateString", &[Value::String(date.to_owned())]);
    }

    /// Whether the journal is over the map.
    pub fn show_journal(&mut self, shown: bool) {
        self.menu.delegate("ShowJournal", &[shown.into()]);
    }

    /// Makes a clip per icon; [`MapMenu::place`] then puts them.
    pub fn set_markers(&mut self, icons: Vec<MapIcon>) {
        let data = icons
            .iter()
            .flat_map(|i| {
                [
                    Value::String(i.name.clone()),
                    f64::from(i.icon).into(),
                    i.undiscovered.into(),
                ]
            })
            .collect();
        self.menu
            .set(&format!("{ROOT}.MarkerData"), Value::List(data));
        self.selected = None;
        self.menu.invoke(
            &format!("{ROOT}.SetNumMarkers"),
            &[(icons.len() as f64).into()],
        );
        // Ten a call; a mod's movie that never ends is given up on.
        for _ in 0..=icons.len() / 10 + 1 {
            self.menu.invoke(&format!("{ROOT}.CreateMarkers"), &[]);
        }
        self.icons = icons;
    }

    /// Puts the clips where `spots` says, one per icon in order.
    pub fn place(&mut self, spots: &[MapSpot]) {
        self.spots = spots.to_vec();
        let data = spots
            .iter()
            .flat_map(|s| {
                [
                    s.shown.into(),
                    f64::from(s.at[0]).into(),
                    f64::from(s.at[1]).into(),
                    f64::from(s.rotation).into(),
                ]
            })
            .collect();
        self.menu
            .set(&format!("{ROOT}.MarkerData"), Value::List(data));
        self.menu.delegate("RefreshMarkers", &[]);
    }

    /// The marker under the cursor: rolled over, with its name shown.
    pub fn select(&mut self, index: Option<usize>) {
        if self.selected == index {
            return;
        }
        self.selected = index;
        self.menu.delegate(
            "SetSelectedMarker",
            &[index.map_or(-1.0, |i| i as f64).into()],
        );
        if let Some(icon) = index.and_then(|i| self.icons.get(i)) {
            let title = Value::String(icon.name.clone());
            let lines = icon.lines.iter().map(|l| {
                obj(vec![
                    ("Item", Value::String(String::new())),
                    ("Value", Value::String(l.clone())),
                ])
            });
            let lines = Value::List(lines.collect());
            self.menu.invoke(
                &format!("{ROOT}.MarkerDescriptionObj.SetDescription"),
                &[title, lines],
            );
        }
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// What moved the view since the last take; held keys stay held.
    pub fn take_input(&mut self) -> MapInput {
        let out = self.input;
        self.input = MapInput {
            held: out.held,
            cursor: out.cursor,
            ..MapInput::default()
        };
        out
    }

    /// The buttons and keys are let go: the focus is lost, or a box over
    /// the map takes their release.
    pub fn let_go(&mut self) {
        self.press = None;
        self.input.held = [false; 4];
    }

    pub fn turn(&mut self, dx: f32, dy: f32) {
        self.input.turn[0] += dx;
        self.input.turn[1] += dy;
    }

    pub fn wheel(&mut self, notches: f32) {
        self.input.wheel += notches;
    }

    pub fn close(&mut self) {
        if std::mem::take(&mut self.open) {
            self.events.push(MapEvent::Closed);
        }
    }

    pub fn take_events(&mut self) -> Vec<MapEvent> {
        std::mem::take(&mut self.events)
    }

    /// Runs the movie and reads its calls; once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if self.open {
            self.menu.advance(dt);
            self.handle_calls();
        }
    }

    fn handle_calls(&mut self) {
        for call in self.menu.take_calls() {
            match call.name.as_str() {
                "MarkerClick" => {
                    if let Some(Value::Number(n)) = call.args.last()
                        && *n >= 0.0
                        && (*n as usize) < self.icons.len()
                    {
                        self.events.push(MapEvent::Picked(*n as usize));
                    }
                }
                "CurrentLocationCallback" => self.events.push(MapEvent::CurrentLocation),
                "ClickCallback" => self.outside = true,
                "OpenJournalCallback" => self.events.push(MapEvent::Journal),
                _ => {}
            }
        }
    }

    /// Draws the movie at most at its frame rate.
    pub fn render(&mut self) {
        let interval = std::time::Duration::from_secs_f64(1.0 / self.menu.frame_rate().max(1.0));
        if !self.open || self.drawn.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.drawn = Some(std::time::Instant::now());
        self.menu.render();
    }

    /// Tab, Escape and the map key (`m`) close; `j` asks for the journal,
    /// `e` for the player's place and `p` places the player's marker; the
    /// arrows move the view; Enter clicks the marker rolled over.
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open {
            return;
        }
        match key {
            UiKey::Up => self.input.held[0] = down,
            UiKey::Down => self.input.held[1] = down,
            UiKey::Left => self.input.held[2] = down,
            UiKey::Right => self.input.held[3] = down,
            UiKey::Tab | UiKey::Escape | UiKey::Letter('m') if down => self.close(),
            UiKey::Letter('j') if down => self.events.push(MapEvent::Journal),
            UiKey::Letter('e') if down => self.events.push(MapEvent::CurrentLocation),
            UiKey::Letter('p') if down => {
                let at = self.input.cursor.unwrap_or([0.5, 0.5]);
                self.events.push(MapEvent::Place(at));
            }
            UiKey::Enter if down => {
                self.menu.delegate("ClickSelectedMarker", &[]);
                self.handle_calls();
            }
            _ => {}
        }
    }

    /// The pointer, in window pixels: the movie's buttons, the drag and
    /// the click.
    pub fn mouse(&mut self, m: UiMouse) {
        if !self.open {
            return;
        }
        let (w, h) = self.menu.size();
        let share = |x: f64, y: f64| {
            [
                (x / f64::from(w.max(1))) as f32,
                (y / f64::from(h.max(1))) as f32,
            ]
        };
        if matches!(m, UiMouse::Down { .. }) {
            self.outside = false;
        }
        self.menu.mouse(m);
        match m {
            UiMouse::Move { x, y } => {
                let at = share(x, y);
                if let (Some((from, moved)), Some(last)) = (&mut self.press, self.input.cursor) {
                    *moved |= (at[0] - from[0]).hypot(at[1] - from[1]) > CLICK;
                    if *moved {
                        self.input.drag[0] += at[0] - last[0];
                        self.input.drag[1] += at[1] - last[1];
                    }
                }
                self.input.cursor = Some(at);
            }
            UiMouse::Down { x, y } => {
                let at = share(x, y);
                self.input.cursor = Some(at);
                self.press = Some((at, false));
            }
            UiMouse::Up { .. } => {
                if let Some((from, false)) = self.press.take() {
                    self.handle_calls();
                    if self.selected.is_some() {
                        self.menu.delegate("ClickSelectedMarker", &[]);
                    } else if self.outside {
                        self.events.push(MapEvent::Clicked(from));
                    }
                }
            }
        }
        self.handle_calls();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::UiAssets;
    use crate::bridge::{Asm, SET_MEMBER};
    use crate::runaway::{INIT_OBJECT, movie};

    /// A menu on a movie that only has `_root.WorldMap`.
    fn map() -> Menu {
        let mut code = Asm::default();
        code.var("_root")
            .push_str("WorldMap")
            .push_int(0)
            .op(INIT_OBJECT)
            .op(SET_MEMBER);
        let bytes = movie(&code);
        let assets = UiAssets::new(move |p| (p == PATH).then(|| bytes.clone()));
        let renderer = ruffle_render::backend::null::NullRenderer::new(
            ruffle_render::backend::ViewportDimensions {
                width: 640,
                height: 480,
                scale_factor: 1.0,
            },
        );
        Menu::load(assets, PATH, Box::new(renderer), (640, 480)).expect("load")
    }

    #[test]
    fn another_movie_gets_the_date_and_the_places_again() {
        let mut m = MapMenu::new(map());
        m.set_date("Sundas, 17th of Last Seed");
        m.set_markers(vec![MapIcon {
            name: "Riverwood".into(),
            icon: 1,
            undiscovered: false,
            lines: Vec::new(),
        }]);
        let spot = MapSpot {
            shown: true,
            at: [0.25, 0.5],
            rotation: 0.0,
        };
        m.place(&[spot]);
        let data = format!("{ROOT}.MarkerData");
        let placed = m.menu.get(&data);
        m.replace_menu(map());
        assert_eq!(m.menu.get(&data), placed);
        assert_eq!(m.date, "Sundas, 17th of Last Seed");
    }
}
