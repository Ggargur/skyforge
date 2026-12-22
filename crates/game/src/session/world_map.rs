//! The world map in the session: opening it (the Map key, the tween
//! menu's entry) and what it shows ([`crate::world_map`] has the camera,
//! [`sky_ui::MapMenu`] the movie). A click on a marker asks
//! `sFastTravelConfirm` in the message box; yes takes the player there
//! ([`Session::fast_travel`]) and closes the map and the tween menu under
//! it. A trip the game refuses says why in the box instead.
//!
//! The tracked quests' targets are marked with the movie's own icons: at
//! their place, or at the way out to them ([`crate::quest_targets`]).
//! Pointing at one names the quest, with its objectives under it; a click
//! takes the marker under it. The journal's "Show on Map" opens the map on
//! the objective's target, tracked or not; the map's Journal button opens
//! the journal over it, and closing that goes back to the map.
//!
//! The world stands still under it, so the markers are read once an
//! opening, and again after its journal closes. Nothing is saved; a load
//! or a move to another space drops it.
//!
//! From reading `map.swf` and `quest_journal.swf` (see `docs/clean-room.md`):
//! the icon numbers, the calls, and `ShowJournal`, which hides the map's bar
//! under a journal.
//!
//! TODO(unverified): a marker is under the cursor within [`REACH`]
//! (`fMaxMarkerSelectionDist` has no known unit); indoors the map shows
//! the world outside the nearest load door that leads there, and where no
//! door does, is refused with `sNoFastTravelCell`; that a refusal is told
//! in the message box, and before the question; which objectives have the
//! several-targets icon (here those that share a place), what the box says
//! of a target, that a click on one does no more than on the marker under
//! it, that one with no way shown leaves the map on the player, and that
//! closing a journal opened by J leaves the map closed.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_records::world::{MAP_MARKER_CAN_TRAVEL, MAP_MARKER_VISIBLE};
use sky_ui::item_menu::printf;
use sky_ui::{
    JournalPage, MapEvent, MapIcon, MapSpot, PLAYER_ICON, QUEST_DOOR_ICON, QUEST_ICON,
    SEVERAL_TARGETS_ICON, UiLayer,
};

use super::Session;
use crate::audio::AudioOut;
use crate::doors::{self, Destination};
use crate::fast_travel::Refusal;
use crate::quest_targets::QuestMarkers;
use crate::sink::SceneSink;
use crate::travel::SpaceKey;
use crate::world_map::MapCamera;

/// How near the cursor must be to a marker, in screen heights.
const REACH: f32 = 0.025;

#[derive(Default)]
pub(super) struct MapState {
    pub(super) request: bool,
    /// The right button is held: the mouse turns the map.
    pub(super) turning: bool,
    pub(super) view: Option<MapView>,
    /// The marker the player said yes to: travelled to at the frame's end.
    go: Option<GlobalFormId>,
    /// The objective the journal asked to be shown, for the next opening.
    focus: Option<(GlobalFormId, u16)>,
}

/// An open map.
pub(super) struct MapView {
    /// Where the player was when it opened.
    at_space: SpaceKey,
    /// The worldspace whose markers are shown (the player's, or the one
    /// outside its door).
    here: GlobalFormId,
    /// The worldspace whose map is shown.
    pub(super) space: GlobalFormId,
    pub(super) camera: MapCamera,
    /// The player's place in it, and heading (degrees from north).
    player: Vec3,
    heading: f32,
    /// The markers, once read (the movie's clips follow them in order, the
    /// player's arrow last).
    pins: Option<Vec<Pin>>,
    /// The ways to the quests' targets.
    ways: QuestMarkers,
    /// The objective to show, and whether to centre on it once marked.
    focus: Option<(GlobalFormId, u16)>,
    center: bool,
    /// The journal is over the map.
    under_journal: bool,
    /// The marker asked about and the question's text.
    asked: Option<(GlobalFormId, String)>,
    /// The view the clips were last placed for.
    placed: Option<(MapCamera, f32)>,
}

struct Pin {
    /// The map marker; none for a quest's target.
    id: Option<GlobalFormId>,
    /// The objectives marked here.
    of: Vec<(GlobalFormId, u16)>,
    lines: Vec<String>,
    at: Vec3,
    icon: u8,
    visible: bool,
    found: bool,
    name: String,
}

impl<A: AudioOut> Session<A> {
    /// The world the map shows from where the player is, and the player's
    /// place in it.
    fn map_place(&self) -> Option<(GlobalFormId, Vec3)> {
        let here = self.camera.position;
        match self.travel.current() {
            SpaceKey::Exterior(world) => Some((world, here)),
            SpaceKey::Interior(_) => self
                .scripts
                .as_ref()?
                .host
                .load_doors()
                .into_iter()
                .filter_map(|(_, door, link)| {
                    match doors::destination(&self.world, link.door, link.position)? {
                        Destination::Exterior { world, at } => Some((door, world, at)),
                        Destination::Interior { .. } => None,
                    }
                })
                .min_by(|a, b| a.0.distance(here).total_cmp(&b.0.distance(here)))
                .map(|(_, world, at)| (world, at)),
        }
    }

    fn open_map(&mut self) {
        // One refused is not kept for the next opening.
        let focus = self.map.focus.take();
        if self.ui.as_ref().is_none_or(|u| u.wants_input_over_tween())
            || self.travel.is_waiting()
            || self.saves.flow.is_loading()
            || self.turn.is_dead()
        {
            return;
        }
        let place = self.map_place().and_then(|(here, player)| {
            let space = self.world.map_worldspace(here).ok()?;
            Some((here, player, space))
        });
        let Some((here, player, space)) = place else {
            let text = Refusal::Place.text(&self.world, self.names.as_ref());
            self.notify(&text);
            return;
        };
        let days = self.scripts.as_ref().and_then(|s| s.host.game_days());
        let date = self.progression.date_text(&self.world, days.unwrap_or(0.0));
        if !self.ui.as_mut().is_some_and(|u| u.open_map()) {
            eprintln!("map: no map menu");
            return;
        }
        if let Some(menu) = self.ui.as_mut().and_then(|u| u.map()) {
            menu.set_date(&date);
        }
        // Read off the frame thread ([`sky_world::World::map_markers`]).
        let world = Arc::clone(&self.world);
        std::thread::spawn(move || {
            world.map_markers(here);
        });
        let yaw = self.camera.yaw.to_degrees();
        self.map.view = Some(MapView {
            ways: QuestMarkers::default(),
            focus,
            center: focus.is_some(),
            under_journal: false,
            at_space: self.travel.current(),
            here,
            space: space.id,
            camera: MapCamera::new(&space, player.truncate()),
            player,
            heading: 90.0 - yaw,
            pins: None,
            asked: None,
            placed: None,
        });
        eprintln!("map: {} opened", space.edid);
    }

    /// Opens the map on an objective's target, or shows it on the one
    /// that is up.
    pub(super) fn show_on_map(&mut self, quest: GlobalFormId, objective: u16) {
        match &mut self.map.view {
            Some(view) => {
                view.focus = Some((quest, objective));
                view.center = true;
                view.pins = None;
            }
            None => {
                self.map.focus = Some((quest, objective));
                self.map.request = true;
            }
        }
    }

    /// The markers of the map, once the reader has them, the scripts are
    /// up and the ways to the targets are found.
    fn map_pins(&mut self, view: &mut MapView) -> Option<Vec<Pin>> {
        let markers = self.world.map_markers_ready(view.here)?;
        let rt = self.scripts.as_mut()?.host.runtime_mut()?;
        let mut targets = rt.quest_targets();
        if let Some(focus) = view.focus
            && !targets.iter().any(|t| t.of.contains(&focus))
        {
            for more in rt.objective_targets(focus.0, focus.1) {
                match targets.iter_mut().find(|t| t.reference == more.reference) {
                    Some(t) => t.of.push(focus),
                    None => targets.push(more),
                }
            }
        }
        let from = (view.space, view.player);
        let places = view.ways.places(&self.world, rt, &targets, from, true);
        if view.ways.searching() {
            return None;
        }
        let states = rt.map_marker_states(markers.all().iter().map(|m| (m.id, m.flags)));
        let pins = markers.all().iter().zip(states).filter_map(|(m, flags)| {
            let flags = flags?;
            let name = self
                .names
                .as_ref()
                .and_then(|n| n.full(&self.world, m.id))
                .unwrap_or_default();
            Some(Pin {
                id: Some(m.id),
                of: Vec::new(),
                lines: Vec::new(),
                at: m.position.into(),
                icon: m.kind,
                visible: flags & MAP_MARKER_VISIBLE != 0 && m.kind != 0,
                found: flags & MAP_MARKER_CAN_TRAVEL != 0,
                name,
            })
        });
        let mut pins: Vec<Pin> = pins.collect();
        if places.is_empty() {
            return Some(pins);
        }
        // The quests' names and objectives' texts, as the journal has them.
        let (quests, misc) = crate::journal::quests(rt, &self.world, self.names.as_ref());
        let names: HashMap<u64, &str> = quests.iter().map(|q| (q.id, q.name.as_str())).collect();
        let texts: HashMap<(u64, u16), &str> = quests
            .iter()
            .flat_map(|q| &q.objectives)
            .chain(&misc)
            .map(|o| ((o.quest, o.index), o.text.as_str()))
            .collect();
        pins.extend(places.into_iter().map(|place| {
            let name = place.of.first().and_then(|o| names.get(&o.0.0));
            let mut lines: Vec<String> = place
                .of
                .iter()
                .filter_map(|o| Some((*texts.get(&(o.0.0, o.1))?).to_owned()))
                .collect();
            // A miscellaneous objective has no quest to name it.
            let name = match name {
                Some(n) => (*n).to_owned(),
                None if lines.is_empty() => String::new(),
                None => lines.remove(0),
            };
            let icon = match (place.of.len(), place.door) {
                (2.., _) => SEVERAL_TARGETS_ICON,
                (_, true) => QUEST_DOOR_ICON,
                (_, false) => QUEST_ICON,
            };
            Pin {
                id: None,
                of: place.of,
                lines,
                at: place.at,
                icon,
                visible: true,
                found: true,
                name,
            }
        }));
        Some(pins)
    }

    /// One frame of the map.
    pub(super) fn update_map(&mut self, dt: f32) {
        if std::mem::take(&mut self.map.request) && self.map.view.is_none() {
            self.open_map();
        }
        let Some(mut view) = self.map.view.take() else {
            return;
        };
        if let Some((marker, question)) = &view.asked
            && let Some(i) = self
                .answers
                .iter()
                .position(|a| a.request.text == *question)
        {
            if self.answers.remove(i).button == 0 {
                self.map.go = Some(*marker);
            }
            view.asked = None;
        }
        if view.under_journal && !self.journal_open() {
            view.under_journal = false;
            // What was tracked there is marked now.
            view.pins = None;
            if let Some(menu) = self.ui.as_mut().and_then(|u| u.map()) {
                menu.show_journal(false);
            }
        }
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        if view.at_space != self.travel.current() {
            ui.drop_map();
            return;
        }
        let (w, h) = ui.size();
        let aspect = w.max(1) as f32 / h.max(1) as f32;
        let mut events = ui.take_map_events();
        let pins = match &view.pins {
            Some(_) => None,
            None => self.map_pins(&mut view),
        };
        let Some(menu) = self.ui.as_mut().and_then(|u| u.map()) else {
            eprintln!("map: closed");
            return;
        };
        if let Some(pins) = pins {
            let arrow = MapIcon {
                name: String::new(),
                icon: PLAYER_ICON,
                undiscovered: false,
                lines: Vec::new(),
            };
            let icons = pins.iter().map(|p| MapIcon {
                name: p.name.clone(),
                icon: p.icon,
                undiscovered: !p.found,
                lines: p.lines.clone(),
            });
            menu.set_markers(icons.chain([arrow]).collect());
            if let Some(focus) = view.focus.filter(|_| view.center) {
                view.center = false;
                if let Some(p) = pins.iter().find(|p| p.of.contains(&focus)) {
                    view.camera.look_at(p.at.truncate());
                }
            }
            view.placed = None;
            view.pins = Some(pins);
        }
        events.extend(menu.take_events());
        let input = menu.take_input();
        view.camera.drive(&input, aspect, dt);
        if let Some(pins) = &view.pins {
            let spot = |at: Vec3, shown: bool, rotation: f32| {
                let share = view.camera.project(at, aspect);
                MapSpot {
                    shown: shown
                        && share.is_some_and(|s| s.iter().all(|v| (0.0..=1.0).contains(v))),
                    at: share.unwrap_or_default(),
                    rotation,
                }
            };
            if view.placed != Some((view.camera, aspect)) {
                let arrow = spot(view.player, true, view.heading - view.camera.heading());
                let spots: Vec<MapSpot> = pins
                    .iter()
                    .map(|p| spot(p.at, p.visible, 0.0))
                    .chain([arrow])
                    .collect();
                menu.place(&spots);
                view.placed = Some((view.camera, aspect));
            }
            let screen = Vec2::new(aspect, 1.0);
            let under = input.cursor.and_then(|c| {
                // Quests' targets are drawn over the markers.
                pins.iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, p)| p.visible)
                    .filter_map(|(i, p)| {
                        let at = Vec2::from(view.camera.project(p.at, aspect)?);
                        let d = ((at - Vec2::from(c)) * screen).length();
                        (d <= REACH).then_some((d, i))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, i)| i)
            });
            menu.select(under);
        }
        for event in events {
            match event {
                // Its movie is dropped with the next take.
                MapEvent::Closed => {
                    self.map.view = None;
                    if let Some(ui) = self.ui.as_mut() {
                        ui.drop_map();
                    }
                    eprintln!("map: closed");
                    return;
                }
                MapEvent::CurrentLocation => view.camera.look_at(view.player.truncate()),
                MapEvent::Picked(i) => self.pick_marker(&mut view, i),
                MapEvent::Journal => {
                    if self.open_journal(JournalPage::Quests) {
                        view.under_journal = true;
                        self.map.turning = false;
                        if let Some(menu) = self.ui.as_mut().and_then(|u| u.map()) {
                            menu.let_go();
                            menu.show_journal(true);
                        }
                    }
                }
            }
        }
        self.map.view = Some(view);
    }

    /// A click on the marker of index `i`: the question, or why not.
    fn pick_marker(&mut self, view: &mut MapView, i: usize) {
        // One box at a time: a movie may report a click twice.
        if self.ui.as_ref().is_none_or(UiLayer::message_open) {
            return;
        }
        let Some((ui, pins)) = self.ui.as_ref().zip(view.pins.as_ref()) else {
            return;
        };
        let (w, h) = ui.size();
        let aspect = w.max(1) as f32 / h.max(1) as f32;
        let at = |p: &Pin| view.camera.project(p.at, aspect).map(Vec2::from);
        let pin = pins.get(i).filter(|p| p.visible).and_then(|picked| {
            if picked.id.is_some() {
                return Some(picked);
            }
            // A quest's target: the marker under it, if there is one.
            let from = at(picked)?;
            let near = pins.iter().filter(|p| p.id.is_some() && p.visible);
            near.filter_map(|p| Some((((at(p)? - from) * Vec2::new(aspect, 1.0)).length(), p)))
                .filter(|(d, _)| *d <= REACH)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, p)| p)
        });
        let Some((marker, name)) = pin.and_then(|p| Some((p.id?, p.name.clone()))) else {
            return;
        };
        if let Err(refusal) = self.travel_target(marker) {
            let text = refusal.text(&self.world, self.names.as_ref());
            eprintln!("map: fast travel refused: {text}");
            self.map_says(&text);
            return;
        }
        let keys = ["sFastTravelConfirm", "sYes", "sNo"];
        let texts = self
            .names
            .as_ref()
            .map(|n| n.setting_texts(&self.world, &keys))
            .unwrap_or_default();
        let text = |i: usize, english: &str| {
            let found = texts.get(i).cloned().flatten();
            found.unwrap_or_else(|| english.to_owned())
        };
        let question = printf(&text(0, "Fast travel to %s?"), &[name]);
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        if let Some(menu) = ui.map() {
            menu.let_go();
        }
        ui.message(&question, &[&text(1, "Yes"), &text(2, "No")]);
        view.asked = Some((marker, question));
    }

    /// Shows `text` over the map (the HUD is not drawn under it).
    fn map_says(&mut self, text: &str) {
        if let Some(ui) = self.ui.as_mut() {
            if let Some(menu) = ui.map() {
                menu.let_go();
            }
            ui.message(text, &[]);
        }
    }

    /// The trip the player said yes to: the map and the tween menu under
    /// it close. One that cannot start after all leaves them.
    pub(super) fn map_travel(&mut self, scene: &mut dyn SceneSink) {
        let Some(marker) = self.map.go.take() else {
            return;
        };
        if let Err(e) = self.fast_travel(marker, scene) {
            eprintln!("map: fast travel: {e}");
            let text = Refusal::Unavailable.text(&self.world, self.names.as_ref());
            self.map_says(&text);
            return;
        }
        self.map = MapState::default();
        if let Some(ui) = self.ui.as_mut() {
            ui.drop_map();
            if let Some(tween) = ui.tween() {
                tween.close();
            }
        }
    }

    /// Where the open map draws the marker `id`, in shares of the screen.
    pub fn map_marker_on_screen(&self, id: GlobalFormId) -> Option<[f32; 2]> {
        let view = self.map.view.as_ref()?;
        let pin = view
            .pins
            .as_ref()?
            .iter()
            .find(|p| p.id == Some(id) && p.visible)?;
        let (w, h) = self.ui.as_ref()?.size();
        view.camera
            .project(pin.at, w.max(1) as f32 / h.max(1) as f32)
    }

    /// The quest targets the open map marks: each one's objectives, icon
    /// and place on the screen.
    #[allow(clippy::type_complexity)]
    pub fn map_quest_markers(&self) -> Vec<(Vec<(GlobalFormId, u16)>, u8, Option<[f32; 2]>)> {
        let (Some(view), Some(ui)) = (self.map.view.as_ref(), self.ui.as_ref()) else {
            return Vec::new();
        };
        let (w, h) = ui.size();
        let aspect = w.max(1) as f32 / h.max(1) as f32;
        let pins = view.pins.iter().flatten().filter(|p| p.id.is_none());
        pins.map(|p| (p.of.clone(), p.icon, view.camera.project(p.at, aspect)))
            .collect()
    }
}
