//! The local map in the session ([`crate::local_map`] has the camera,
//! [`sky_ui::MapMenu`] the movie): L or the bar's button switches between
//! it and the world map, and indoors the map opens on it (as the pages of
//! the mods that stop this say the game does). It shows the loaded cells,
//! the player's arrow and the load doors with the names of where they lead,
//! turned to the cell's `NorthMarker` ([`sky_world::World::cell_north`]).
//!
//! Over the doors go the map markers of the loaded cells (out of doors),
//! the tracked quests' targets and the player's marker, each at its place
//! or at the door on the way from here ([`crate::quest_targets`]). A click
//! on a map marker asks for fast travel as on the world map. No click or
//! key places the player's marker here: `map.swf` hides the bar's "Set
//! Destination" while the local map is up (from reading the movie; see
//! `docs/clean-room.md`).
//!
//! Indoors with no door to the outside, only the local map is shown.
//!
//! TODO(unverified): that the map does not remember which of the two was
//! last up; how near the cursor must be to a door (as on the world map);
//! the title (the cell's name, the worldspace's outdoors) and no "Cleared"
//! under it; that the game places no marker here either, that a marker not
//! found is only refused here, and that a marker or target past the loaded
//! cells is not shown.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::{Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_render::MapShot;
use sky_render::lod::CELL_SIZE;
use sky_ui::{DOOR_ICON, MapInput, MapSpot};
use sky_world::{DOOR_HIDDEN, door_flags};

use super::Session;
use super::world_map::{
    MapView, Pin, icons, marker_pins, own_pin, shown_targets, target_pins, under_cursor,
};
use crate::audio::AudioOut;
use crate::local_map::LocalCamera;
use crate::quest_targets::QuestMarkers;
use crate::sink::SceneSink;
use crate::travel::SpaceKey;

/// The local map while it is up.
pub(super) struct LocalView {
    camera: LocalCamera,
    /// The cell's north, being read; no picture until it is here.
    north: Option<Receiver<f32>>,
    /// The loaded part.
    loaded: (Vec2, Vec2),
    /// What is marked: the load doors first, the rest once the ways to
    /// the targets are found.
    pub(super) pins: Vec<Pin>,
    /// The rest is still to be marked.
    pending: bool,
    /// The ways from here to the targets.
    ways: QuestMarkers,
    /// What the clips were last placed for.
    placed: Option<(LocalCamera, [f32; 4])>,
}

impl LocalView {
    /// What is marked over the doors is to be read again.
    pub(super) fn stale(&mut self) {
        self.pins.retain(Pin::is_door);
        self.pending = true;
    }

    /// Where `at` is drawn, in shares of a screen of `size` pixels; None
    /// off the picture.
    pub(super) fn on_screen(&self, at: Vec3, size: (u32, u32)) -> Option<[f32; 2]> {
        let (camera, rect) = self.placed?;
        let share = camera.project(at, aspect(rect, size));
        let [left, top, right, bottom] = rect;
        on_picture(&share).then(|| {
            [
                left + share[0] * (right - left),
                top + share[1] * (bottom - top),
            ]
        })
    }
}

impl<A: AudioOut> Session<A> {
    /// The box of the loaded part, seen from above.
    fn loaded_part(&self, scene: &dyn SceneSink) -> (Vec2, Vec2) {
        let player = self.camera.position.truncate();
        let around = (player - CELL_SIZE, player + CELL_SIZE);
        if let Some(exterior) = self.travel.exterior() {
            let cells = exterior.loaded_grids().into_iter().map(|(x, y)| {
                let low = Vec2::new(x as f32, y as f32) * CELL_SIZE;
                (low, low + CELL_SIZE)
            });
            let all = cells.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
            return all.unwrap_or(around);
        }
        let all = scene.bounds();
        all.map_or(around, |b| (b.min.truncate(), b.max.truncate()))
    }

    /// Switches to the local map; false for a movie without one.
    pub(super) fn show_local(&mut self, view: &mut MapView, scene: &dyn SceneSink) -> bool {
        let loaded = self.loaded_part(scene);
        let host = self.scripts.as_ref().map(|s| &s.host);
        let hidden = |id| {
            let base = host.and_then(|h| h.base_of(id));
            base.is_some_and(|b| door_flags(&self.world, b) & DOOR_HIDDEN != 0)
        };
        let doors = host.map(|h| h.load_doors());
        let doors: Vec<(Vec3, String)> = doors
            .unwrap_or_default()
            .into_iter()
            .filter(|&(id, ..)| !hidden(id))
            .map(|(_, at, link)| {
                let names = self.names.as_ref();
                let name = names.and_then(|n| n.destination(&self.world, &link));
                (at, name.unwrap_or_default())
            })
            .collect();
        let (place, north) = match self.travel.current() {
            SpaceKey::Interior(cell) => {
                let (tx, rx) = channel();
                let world = std::sync::Arc::clone(&self.world);
                std::thread::spawn(move || {
                    let _ = tx.send(world.cell_north(cell));
                });
                (cell, Some(rx))
            }
            SpaceKey::Exterior(world) => (world, None),
        };
        let name = self.names.as_ref().and_then(|n| n.full(&self.world, place));
        // `sCleared` beside the name of a cell whose location a script
        // marked cleared.
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        let cleared = self
            .world
            .cell_location(place)
            .filter(|&l| rt.is_some_and(|rt| rt.location_cleared(l)))
            .and(self.names.as_ref())
            .and_then(|n| n.setting_texts(&self.world, &["sCleared"]).pop()?);
        let Some(menu) = self.ui.as_mut().and_then(|u| u.map()) else {
            return false;
        };
        if !menu.show_local(true) {
            return false;
        }
        menu.set_title(&name.unwrap_or_default(), cleared.as_deref());
        let pins: Vec<Pin> = doors
            .into_iter()
            .map(|(at, name)| Pin {
                at,
                icon: DOOR_ICON,
                visible: true,
                found: true,
                name,
                ..Pin::default()
            })
            .collect();
        menu.set_markers(icons(&pins));
        view.local = Some(LocalView {
            camera: LocalCamera::new(loaded, self.camera.position),
            north,
            loaded,
            pins,
            pending: true,
            ways: QuestMarkers::default(),
            placed: None,
        });
        true
    }

    /// What is marked over the doors, once the ways to it are found.
    fn local_pins(
        &mut self,
        local: &mut LocalView,
        focus: Option<(GlobalFormId, u16)>,
    ) -> Option<Vec<Pin>> {
        let (here, out) = match self.travel.current() {
            SpaceKey::Interior(cell) => (cell, false),
            SpaceKey::Exterior(world) => (world, true),
        };
        let at = self.camera.position;
        let rt = self.scripts.as_mut()?.host.runtime_mut()?;
        let targets = shown_targets(rt, focus);
        let places = local
            .ways
            .places(&self.world, rt, &targets, (here, at), false);
        let own = local.ways.player_marker_place(&self.world, rt, here, at);
        if local.ways.searching() {
            return None;
        }
        let names = self.names.as_ref();
        let markers = self.world.map_markers_ready(here).filter(|_| out);
        let mut pins = markers.map_or_else(Vec::new, |m| marker_pins(rt, &self.world, names, m));
        let (low, high) = local.loaded;
        pins.retain(|p| {
            let at = p.at.truncate();
            p.visible && at.cmpge(low).all() && at.cmple(high).all()
        });
        pins.extend(target_pins(rt, &self.world, names, places));
        // Last, so it is over the rest.
        if let Some(at) = own {
            pins.push(own_pin(at, self.own_marker_name()));
        }
        Some(pins)
    }

    /// Back to the world map, whose markers are read again.
    pub(super) fn hide_local(&mut self, view: &mut MapView) {
        if let Some(menu) = self.ui.as_mut().and_then(|u| u.map()) {
            menu.show_local(false);
        }
        view.forget_markers();
    }

    /// One frame of the local map.
    pub(super) fn local_frame(&mut self, view: &mut MapView, mut input: MapInput, dt: f32) {
        let (player, heading) = (self.camera.position, view.heading);
        let Some(mut local) = view.local.take() else {
            return;
        };
        // The doors are up already; the rest comes with the ways to it.
        let focus = view.focus;
        let more = local.pending.then(|| self.local_pins(&mut local, focus));
        if let Some(more) = more.flatten() {
            local.pending = false;
            local.pins.extend(more);
            if let Some(menu) = self.ui.as_mut().and_then(|u| u.map()) {
                menu.set_markers(icons(&local.pins));
                local.placed = None;
            }
            // Asked for where there is no world map to show it on.
            if view.center && !view.outside {
                view.center = false;
                if let Some(p) = local
                    .pins
                    .iter()
                    .find(|p| focus.is_some_and(|f| p.of.contains(&f)))
                {
                    local.camera.look_at(p.at.truncate());
                }
            }
        }
        let local = view.local.insert(local);
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        let (w, h) = ui.size();
        let Some((menu, rect)) = ui.map().and_then(|m| {
            let rect = m.local_rect()?;
            Some((m, rect))
        }) else {
            // Another movie took over: it shows the world.
            view.forget_markers();
            return;
        };
        let [left, top, right, bottom] = rect;
        let size = Vec2::new(right - left, bottom - top);
        let aspect = aspect(rect, (w, h));
        input.drag = (Vec2::from(input.drag) / size).into();
        if let Some(north) = local.north.as_ref().and_then(north_read) {
            local.camera.north = north;
            local.north = None;
            local.placed = None;
        }
        local.camera.drive(&input, aspect, dt);
        let camera = local.camera;
        let spot = |at: Vec3, rotation: f32| {
            let share = camera.project(at, aspect);
            MapSpot {
                shown: on_picture(&share),
                at: share,
                rotation,
            }
        };
        if local.placed != Some((camera, rect)) {
            let arrow = spot(player, camera.turned(heading));
            let pins = local.pins.iter().map(|p| spot(p.at, 0.0));
            menu.place(&pins.chain([arrow]).collect::<Vec<_>>());
            local.placed = Some((camera, rect));
        }
        let under = input.cursor.and_then(|c| {
            let screen = w.max(1) as f32 / h.max(1) as f32;
            under_cursor(&local.pins, c, screen, |at| local.on_screen(at, (w, h)))
        });
        menu.select(under);
    }

    /// E: looks at the player.
    pub(super) fn local_to_player(&mut self, view: &mut MapView) {
        if let Some(local) = &mut view.local {
            local.camera.look_at(self.camera.position.truncate());
        }
    }

    /// The local map's picture, while it is up.
    pub(super) fn map_shot(&mut self) -> Option<MapShot> {
        let local = self.map.view.as_ref()?.local.as_ref()?;
        if local.north.is_some() {
            return None;
        }
        let camera = local.camera;
        let ui = self.ui.as_mut()?;
        let size = ui.size();
        let rect = ui.map()?.local_rect()?;
        Some(MapShot {
            camera: camera.camera(aspect(rect, size)),
            rect,
        })
    }

    /// The local map's load doors: where each leads and where it is.
    pub fn local_map_doors(&self) -> Vec<(String, Vec3)> {
        let local = self.map.view.as_ref().and_then(|v| v.local.as_ref());
        let pins = local.into_iter().flat_map(|l| &l.pins);
        let doors = pins.filter(|p| p.is_door());
        doors.map(|p| (p.name.clone(), p.at)).collect()
    }
}

/// The north the worker read; 0 (+Y) if it died without one, so that
/// the picture still comes.
fn north_read(north: &Receiver<f32>) -> Option<f32> {
    match north.try_recv() {
        Ok(north) => Some(north),
        Err(TryRecvError::Disconnected) => Some(0.0),
        Err(TryRecvError::Empty) => None,
    }
}

fn on_picture(share: &[f32; 2]) -> bool {
    share.iter().all(|v| (0.0..=1.0).contains(v))
}

/// Width over height of `rect` (shares) on a screen of `size` pixels.
fn aspect([left, top, right, bottom]: [f32; 4], (w, h): (u32, u32)) -> f32 {
    ((right - left) * w.max(1) as f32) / ((bottom - top) * h.max(1) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_north_reader_that_died_leaves_the_north_up() {
        let (tx, rx) = channel();
        assert_eq!(north_read(&rx), None);
        tx.send(1.5).expect("sent");
        assert_eq!(north_read(&rx), Some(1.5));
        drop(tx);
        assert_eq!(north_read(&rx), Some(0.0));
    }
}
