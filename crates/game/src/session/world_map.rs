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
//! The player's own marker ([`sky_runtime::Runtime::player_marker`]): a
//! click away from every marker, or the movie's placing key (P), puts it
//! on the land under the cursor (found on a worker), at once when there is
//! none, else after `sMoveMarkerQuestion` (`sMoveMarker`, `sRemoveMarker`,
//! `sLeaveMarker`). A click on an unfound map marker asks
//! `sPlaceMarkerUndiscovered` and yes puts it there.
//!
//! The world stands still under it, so the markers are read once an
//! opening, and again after its journal closes or the player's marker
//! changes. The map itself is not saved; a load or a move to another space
//! drops it.
//!
//! From reading `map.swf` and `quest_journal.swf` (see `docs/clean-room.md`):
//! the icon numbers, the calls, and `ShowJournal`, which hides the map's bar
//! under a journal.
//!
//! TODO(unverified): a marker is under the cursor within [`REACH`]
//! (`fMaxMarkerSelectionDist` has no known unit); indoors the map shows
//! the world outside the nearest load door that leads there, and where no
//! door does, only the local map ([`super::local_map`]), or is refused with
//! `sNoFastTravelCell` if its movie has none; that a refusal is told
//! in the message box, and before the question; which objectives have the
//! several-targets icon (here those that share a place), what the box says
//! of a target, that a click on one does no more than on the marker under
//! it, that one with no way shown leaves the map on the player, and that
//! closing a journal opened by J leaves the map closed; of the player's
//! marker, that the first is placed without a question, the order of the
//! buttons, that a click on it over a found marker is for that marker, and
//! that `sPlaceMarker` belongs to no box here.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::{Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_records::world::{MAP_MARKER_CAN_TRAVEL, MAP_MARKER_VISIBLE};
use sky_ui::item_menu::printf;
use sky_ui::{
    DOOR_ICON, JournalPage, MapEvent, MapIcon, MapSpot, PLAYER_ICON, PLAYER_MARKER_ICON,
    QUEST_DOOR_ICON, QUEST_ICON, SEVERAL_TARGETS_ICON, UiLayer,
};

use super::Session;
use super::local_map::LocalView;
use crate::audio::AudioOut;
use crate::doors::{self, Destination};
use crate::fast_travel::Refusal;
use crate::names::Names;
use crate::quest_targets::{QuestMarkers, QuestPlace};
use crate::sink::SceneSink;
use crate::travel::SpaceKey;
use crate::world_map::{MapCamera, ground_hit, land_height};
use sky_runtime::{PlayerMarker, QuestTarget, Runtime};
use sky_world::{MapMarkers, World};

/// `Tamriel`.
const TAMRIEL: u64 = 0x3C;

/// How near the cursor must be to a marker, in screen heights.
pub(super) const REACH: f32 = 0.025;

#[derive(Default)]
pub(super) struct MapState {
    pub(super) request: bool,
    /// The right button is held: the mouse turns the map.
    pub(super) turning: bool,
    /// Where the cursor was at its last move with the button held; none
    /// after a press, whose own place the window may not have told.
    pub(super) turned_from: Option<(f64, f64)>,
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
    pub(super) heading: f32,
    /// The markers, once read (the movie's clips follow them in order, the
    /// player's arrow last).
    pins: Option<Vec<Pin>>,
    /// The local map, while it is shown instead.
    pub(super) local: Option<LocalView>,
    /// Whether there is a world map to show (not indoors with no door out).
    pub(super) outside: bool,
    /// The ways to the quests' targets.
    ways: QuestMarkers,
    /// The objective to show, and whether to centre on it once marked.
    pub(super) focus: Option<(GlobalFormId, u16)>,
    pub(super) center: bool,
    /// The journal is over the map.
    under_journal: bool,
    /// What was asked and the question's text.
    asked: Option<(Ask, String)>,
    /// The land under a click, being looked for.
    landing: Option<Receiver<Option<Vec3>>>,
    /// The view the clips were last placed for.
    placed: Option<(MapCamera, f32)>,
}

impl MapView {
    /// Leaves the local map: the world's markers are to be given again.
    pub(super) fn forget_markers(&mut self) {
        self.local = None;
        self.pins = None;
        self.placed = None;
    }

    /// What is marked is to be read again.
    fn stale(&mut self) {
        self.pins = None;
        if let Some(local) = &mut self.local {
            local.stale();
        }
    }

    /// The markers of the map that is up.
    fn shown(&self) -> &[Pin] {
        match &self.local {
            Some(local) => &local.pins,
            None => self.pins.as_deref().unwrap_or_default(),
        }
    }

    /// Where the map that is up draws `at`, in shares of a screen of
    /// `size` pixels; None off the local map's picture.
    pub(super) fn on_screen(&self, at: Vec3, size: (u32, u32)) -> Option<[f32; 2]> {
        match &self.local {
            Some(local) => local.on_screen(at, size),
            None => {
                let aspect = size.0.max(1) as f32 / size.1.max(1) as f32;
                self.camera.project(at, aspect)
            }
        }
    }
}

/// The quests' targets to mark: the tracked quests' and the objective the
/// journal asked for.
pub(super) fn shown_targets(
    rt: &mut Runtime,
    focus: Option<(GlobalFormId, u16)>,
) -> Vec<QuestTarget> {
    let mut targets = rt.quest_targets();
    if let Some(focus) = focus
        && !targets.iter().any(|t| t.of.contains(&focus))
    {
        for more in rt.objective_targets(focus.0, focus.1) {
            match targets.iter_mut().find(|t| t.reference == more.reference) {
                Some(t) => t.of.push(focus),
                None => targets.push(more),
            }
        }
    }
    targets
}

/// The map markers the player sees, on the map or not.
pub(super) fn marker_pins(
    rt: &Runtime,
    world: &World<'static>,
    names: Option<&Names>,
    markers: &MapMarkers,
) -> Vec<Pin> {
    let states = rt.map_marker_states(markers.all().iter().map(|m| (m.id, m.flags)));
    // `sCleared` after the name of a cleared place, as the local map
    // has it beside its title (TODO(unverified): how the world map's
    // popup words it).
    let cleared = rt.cleared_markers();
    let word = names.and_then(|n| n.setting_texts(world, &["sCleared"]).pop()?);
    let pins = markers.all().iter().zip(states).filter_map(|(m, flags)| {
        let flags = flags?;
        let mut name = names.and_then(|n| n.full(world, m.id)).unwrap_or_default();
        if let Some(word) = word.as_ref().filter(|_| cleared.contains(&m.id)) {
            name = format!("{name} ({word})");
        }
        Some(Pin {
            id: Some(m.id),
            at: m.position.into(),
            icon: m.kind,
            visible: flags & MAP_MARKER_VISIBLE != 0 && m.kind != 0,
            found: flags & MAP_MARKER_CAN_TRAVEL != 0,
            name,
            ..Pin::default()
        })
    });
    pins.collect()
}

/// The places of the quests' targets, named as the journal names them.
pub(super) fn target_pins(
    rt: &mut Runtime,
    world: &Arc<World<'static>>,
    names_of: Option<&Names>,
    places: Vec<QuestPlace>,
) -> Vec<Pin> {
    let (quests, misc) = crate::journal::quests(rt, world, names_of);
    let names: HashMap<u64, &str> = quests.iter().map(|q| (q.id, q.name.as_str())).collect();
    let texts: HashMap<(u64, u16), &str> = quests
        .iter()
        .flat_map(|q| &q.objectives)
        .chain(&misc)
        .map(|o| ((o.quest, o.index), o.text.as_str()))
        .collect();
    let pins = places.into_iter().map(|place| {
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
            of: place.of,
            lines,
            at: place.at,
            icon,
            visible: true,
            found: true,
            name,
            ..Pin::default()
        }
    });
    pins.collect()
}

/// The player's own marker, drawn at `at`.
pub(super) fn own_pin(at: Vec3, name: String) -> Pin {
    Pin {
        at,
        icon: PLAYER_MARKER_ICON,
        visible: true,
        found: true,
        name,
        own: true,
        ..Pin::default()
    }
}

/// A clip for each of `pins`, and the player's arrow after them.
pub(super) fn icons(pins: &[Pin]) -> Vec<MapIcon> {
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
    icons.chain([arrow]).collect()
}

/// The marker of `pins` under `cursor`; `on_screen` is where each is
/// drawn, on a screen `aspect` wide. The later ones are drawn over.
pub(super) fn under_cursor(
    pins: &[Pin],
    cursor: [f32; 2],
    aspect: f32,
    on_screen: impl Fn(Vec3) -> Option<[f32; 2]>,
) -> Option<usize> {
    let screen = Vec2::new(aspect, 1.0);
    pins.iter()
        .enumerate()
        .rev()
        .filter(|(_, p)| p.visible)
        .filter_map(|(i, p)| {
            let at = Vec2::from(on_screen(p.at)?);
            let d = ((at - Vec2::from(cursor)) * screen).length();
            (d <= REACH).then_some((d, i))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, i)| i)
}

/// What a box over the map asks about.
enum Ask {
    /// Fast travel to this map marker.
    Travel(GlobalFormId),
    /// Move the player's marker there, remove it or leave it.
    Move(Vec3),
    /// Put the player's marker on an unfound map marker.
    Place(Vec3),
}

#[derive(Default)]
pub(super) struct Pin {
    /// The map marker; none for a quest's target or a door.
    pub(super) id: Option<GlobalFormId>,
    /// The objectives marked here.
    pub(super) of: Vec<(GlobalFormId, u16)>,
    pub(super) lines: Vec<String>,
    pub(super) at: Vec3,
    pub(super) icon: u8,
    pub(super) visible: bool,
    pub(super) found: bool,
    pub(super) name: String,
    /// The player's own marker.
    pub(super) own: bool,
}

impl Pin {
    /// A load door of the local map.
    pub(super) fn is_door(&self) -> bool {
        self.id.is_none() && self.of.is_empty() && !self.own && self.icon == DOOR_ICON
    }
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

    fn open_map(&mut self, scene: &dyn SceneSink) {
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
        let indoors = matches!(self.travel.current(), SpaceKey::Interior(_));
        let outside = place.is_some();
        // With no way out there is still the local map, over Tamriel's.
        let place = place.or_else(|| {
            let tamriel = GlobalFormId(TAMRIEL);
            let space = self.world.map_worldspace(tamriel).ok()?;
            indoors.then_some((tamriel, Vec3::ZERO, space))
        });
        let Some((here, player, space)) = place else {
            self.refuse_place();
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
        let mut view = MapView {
            local: None,
            outside,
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
            landing: None,
            placed: None,
        };
        // Indoors the local map comes first, unless a target is asked for.
        let local = indoors && (focus.is_none() || !outside) && self.show_local(&mut view, scene);
        if !local && !outside {
            if let Some(ui) = self.ui.as_mut() {
                ui.drop_map();
            }
            self.refuse_place();
            return;
        }
        self.map.view = Some(view);
        eprintln!("map: {} opened", space.edid);
    }

    fn refuse_place(&mut self) {
        let text = Refusal::Place.text(&self.world, self.names.as_ref());
        self.notify(&text);
    }

    /// Opens the map on an objective's target, or shows it on the one
    /// that is up.
    pub(super) fn show_on_map(&mut self, quest: GlobalFormId, objective: u16) {
        match &mut self.map.view {
            Some(view) => {
                view.focus = Some((quest, objective));
                view.center = true;
                view.stale();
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
        let markers = Arc::clone(self.world.map_markers_ready(view.here)?);
        let rt = self.scripts.as_mut()?.host.runtime_mut()?;
        let targets = shown_targets(rt, view.focus);
        let from = (view.space, view.player);
        let places = view.ways.places(&self.world, rt, &targets, from, true);
        if view.ways.searching() {
            return None;
        }
        let names = self.names.as_ref();
        let mut pins = marker_pins(rt, &self.world, names, &markers);
        let marker = rt.player_marker().filter(|m| m.space == view.space);
        pins.extend(target_pins(rt, &self.world, names, places));
        // Last, so it is over the rest.
        if let Some(marker) = marker {
            pins.push(own_pin(marker.position.into(), self.own_marker_name()));
        }
        Some(pins)
    }

    pub(super) fn own_marker_name(&self) -> String {
        let [name] = self.map_texts(["sPlayerSetMarkerName"], ["Custom Destination"]);
        name
    }

    /// One frame of the map.
    pub(super) fn update_map(&mut self, dt: f32, scene: &dyn SceneSink) {
        if std::mem::take(&mut self.map.request) && self.map.view.is_none() {
            self.open_map(scene);
        }
        let Some(mut view) = self.map.view.take() else {
            return;
        };
        if let Some((_, question)) = &view.asked
            && let Some(i) = self
                .play
                .answers
                .iter()
                .position(|a| a.request.text == *question)
            && let Some((ask, _)) = view.asked.take()
        {
            let button = self.play.answers.remove(i).button;
            match (ask, button) {
                (Ask::Travel(marker), 0) => self.map.go = Some(marker),
                (Ask::Move(at) | Ask::Place(at), 0) => self.set_marker(&mut view, Some(at)),
                (Ask::Move(_), 1) => self.set_marker(&mut view, None),
                _ => {}
            }
        }
        self.land(&mut view);
        if view.under_journal && !self.journal_open() {
            view.under_journal = false;
            // What was tracked there is marked now.
            view.stale();
            if let Some(menu) = self.ui.as_mut().and_then(|u| u.map()) {
                menu.show_journal(false);
            }
        }
        // Another movie took over (the base game's, for a mod's): it
        // shows the world, which is no map where there is no way out.
        if view.local.is_some()
            && let Some(ui) = self.ui.as_mut()
            && ui.map().is_some_and(|m| m.local_rect().is_none())
        {
            view.forget_markers();
            if !view.outside && !self.show_local(&mut view, scene) {
                if let Some(ui) = self.ui.as_mut() {
                    ui.drop_map();
                }
                self.refuse_place();
                return;
            }
        }
        // A target asked for is shown on the world map.
        if view.local.is_some() && view.center && view.outside {
            self.hide_local(&mut view);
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
            None if view.local.is_none() => self.map_pins(&mut view),
            _ => None,
        };
        let Some(menu) = self.ui.as_mut().and_then(|u| u.map()) else {
            eprintln!("map: closed");
            return;
        };
        if let Some(pins) = pins {
            menu.set_markers(icons(&pins));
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
        if view.local.is_some() {
            self.local_frame(&mut view, input, dt);
        } else {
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
                let under = input.cursor.and_then(|c| {
                    under_cursor(pins, c, aspect, |at| view.camera.project(at, aspect))
                });
                if view.placed != Some((view.camera, aspect)) {
                    let arrow = spot(view.player, true, view.heading - view.camera.heading());
                    let spots: Vec<MapSpot> = pins
                        .iter()
                        .map(|p| spot(p.at, p.visible, 0.0))
                        .chain([arrow])
                        .collect();
                    menu.place_under(&spots, under);
                    view.placed = Some((view.camera, aspect));
                } else {
                    menu.select(under);
                }
            }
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
                MapEvent::ToggleLocal if view.local.is_none() => {
                    self.show_local(&mut view, scene);
                }
                MapEvent::ToggleLocal if view.outside => self.hide_local(&mut view),
                MapEvent::ToggleLocal => {}
                MapEvent::CurrentLocation if view.local.is_some() => {
                    self.local_to_player(&mut view);
                }
                MapEvent::CurrentLocation => view.camera.look_at(view.player.truncate()),
                // The movie hides "Set Destination" there.
                MapEvent::Clicked(_) | MapEvent::Place(_) if view.local.is_some() => {}
                MapEvent::Picked(i) => self.pick_marker(&mut view, i, input.cursor),
                MapEvent::Clicked(at) => self.aim(&mut view, at),
                MapEvent::Place(at) => {
                    let under = self.ui.as_mut().and_then(|u| u.map()?.selected());
                    let pin = under.zip(view.pins.as_ref()).and_then(|(i, p)| p.get(i));
                    match pin.filter(|p| !p.own).map(|p| p.at) {
                        Some(point) => self.put_marker(&mut view, point),
                        None => self.aim(&mut view, at),
                    }
                }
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

    /// The setting texts of `keys`, `english` where the data has none.
    fn map_texts<const N: usize>(&self, keys: [&str; N], english: [&str; N]) -> [String; N] {
        let names = self.names.as_ref();
        let found = names.map(|n| n.setting_texts(&self.world, &keys));
        let mut found = found.unwrap_or_default().into_iter();
        english.map(|e| found.next().flatten().unwrap_or_else(|| e.to_owned()))
    }

    /// Looks for the land under `share` of the screen, on a worker.
    fn aim(&mut self, view: &mut MapView, share: [f32; 2]) {
        let Some(ui) = self.ui.as_ref().filter(|u| !u.message_open()) else {
            return;
        };
        if view.landing.is_some() {
            return;
        }
        let (w, h) = ui.size();
        let aspect = w.max(1) as f32 / h.max(1) as f32;
        let (from, way) = view.camera.ray(Vec2::from(share), aspect);
        let (world, space) = (Arc::clone(&self.world), view.space);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let point = world.worldspace(space).ok().and_then(|space| {
                let mut cells = HashMap::new();
                ground_hit(from, way, |at| land_height(&world, &space, &mut cells, at))
            });
            let _ = tx.send(point);
        });
        view.landing = Some(rx);
    }

    /// Takes the land found under a click.
    fn land(&mut self, view: &mut MapView) {
        if view.under_journal || self.ui.as_ref().is_none_or(UiLayer::message_open) {
            return;
        }
        let Some(found) = view.landing.as_ref().map(Receiver::try_recv) else {
            return;
        };
        if matches!(found, Err(TryRecvError::Empty)) {
            return;
        }
        view.landing = None;
        if let Ok(Some(point)) = found {
            self.put_marker(view, point);
        }
    }

    /// The player's marker goes to `point`: at once when there is none,
    /// else it is asked.
    fn put_marker(&mut self, view: &mut MapView, point: Vec3) {
        if self.ui.as_ref().is_none_or(UiLayer::message_open) {
            return;
        }
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        if rt.and_then(|rt| rt.player_marker()).is_none() {
            self.set_marker(view, Some(point));
            return;
        }
        let [question, go, remove, leave] = self.map_texts(
            [
                "sMoveMarkerQuestion",
                "sMoveMarker",
                "sRemoveMarker",
                "sLeaveMarker",
            ],
            [
                "Do you want to move your marker or remove it?",
                "Move It",
                "Remove It",
                "Leave It",
            ],
        );
        self.map_asks(view, Ask::Move(point), question, &[&go, &remove, &leave]);
    }

    /// Sets (or removes) the player's marker on the map shown.
    fn set_marker(&mut self, view: &mut MapView, at: Option<Vec3>) {
        let marker = at.map(|at| PlayerMarker {
            space: view.space,
            position: at.to_array(),
        });
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            rt.set_player_marker(marker);
        }
        view.stale();
    }

    fn map_asks(&mut self, view: &mut MapView, ask: Ask, question: String, buttons: &[&str]) {
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        if let Some(menu) = ui.map() {
            menu.let_go();
        }
        ui.message(&question, buttons);
        view.asked = Some((ask, question));
    }

    /// A click on the marker of index `i`, the cursor at `cursor`: the
    /// question, or why not.
    fn pick_marker(&mut self, view: &mut MapView, i: usize, cursor: Option<[f32; 2]>) {
        // One box at a time: a movie may report a click twice.
        if self.ui.as_ref().is_none_or(UiLayer::message_open) {
            return;
        }
        let Some(size) = self.ui.as_ref().map(UiLayer::size) else {
            return;
        };
        let aspect = size.0.max(1) as f32 / size.1.max(1) as f32;
        let at = |p: &Pin| view.on_screen(p.at, size).map(Vec2::from);
        let pins = view.shown();
        let Some(picked) = pins.get(i).filter(|p| p.visible) else {
            return;
        };
        let pin = if picked.id.is_some() {
            Some(picked)
        } else if picked.is_door() {
            // Nothing to do.
            None
        } else {
            // A quest's target or the player's marker: the map marker under
            // it, if there is one (a found one, for the player's).
            at(picked).and_then(|from| {
                let near = pins
                    .iter()
                    .filter(|p| p.id.is_some() && p.visible && (p.found || !picked.own));
                near.filter_map(|p| Some((((at(p)? - from) * Vec2::new(aspect, 1.0)).length(), p)))
                    .filter(|(d, _)| *d <= REACH)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, p)| p)
            })
        };
        let Some((marker, name, place)) = pin.and_then(|p| Some((p.id?, p.name.clone(), p.at)))
        else {
            if picked.own && view.local.is_none() {
                let share = cursor.or_else(|| at(picked).map(Into::into));
                if let Some(share) = share {
                    self.aim(view, share);
                }
            }
            return;
        };
        if let Err(refusal) = self.travel_target(marker) {
            if refusal == Refusal::Undiscovered && view.local.is_none() {
                let [question, yes, no] = self.map_texts(
                    ["sPlaceMarkerUndiscovered", "sYes", "sNo"],
                    [
                        "You have not discovered this location yet.\nPlace marker?",
                        "Yes",
                        "No",
                    ],
                );
                self.map_asks(view, Ask::Place(place), question, &[&yes, &no]);
                return;
            }
            let text = refusal.text(&self.world, self.names.as_ref());
            eprintln!("map: fast travel refused: {text}");
            self.map_says(&text);
            return;
        }
        let [question, yes, no] = self.map_texts(
            ["sFastTravelConfirm", "sYes", "sNo"],
            ["Fast travel to %s?", "Yes", "No"],
        );
        let question = printf(&question, &[name]);
        self.map_asks(view, Ask::Travel(marker), question, &[&yes, &no]);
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

    fn drawn(&self, find: impl Fn(&Pin) -> bool) -> Option<[f32; 2]> {
        let view = self.map.view.as_ref()?;
        let pin = view.shown().iter().find(|p| p.visible && find(p))?;
        view.on_screen(pin.at, self.ui.as_ref()?.size())
    }

    /// Where the open map draws the marker `id`, in shares of the screen.
    pub fn map_marker_on_screen(&self, id: GlobalFormId) -> Option<[f32; 2]> {
        self.drawn(|p| p.id == Some(id))
    }

    /// Where the open map draws the player's marker, in shares of the
    /// screen.
    pub fn map_player_marker_on_screen(&self) -> Option<[f32; 2]> {
        self.drawn(|p| p.own)
    }

    /// The quest targets the open map marks: each one's objectives, icon
    /// and place on the screen.
    #[allow(clippy::type_complexity)]
    pub fn map_quest_markers(&self) -> Vec<(Vec<(GlobalFormId, u16)>, u8, Option<[f32; 2]>)> {
        let (Some(view), Some(ui)) = (self.map.view.as_ref(), self.ui.as_ref()) else {
            return Vec::new();
        };
        let size = ui.size();
        let pins = view.shown().iter().filter(|p| !p.of.is_empty());
        pins.map(|p| (p.of.clone(), p.icon, view.on_screen(p.at, size)))
            .collect()
    }
}
