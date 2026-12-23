//! The local map in the session ([`crate::local_map`] has the camera,
//! [`sky_ui::MapMenu`] the movie): L or the bar's button switches between
//! it and the world map, and indoors the map opens on it (as the pages of
//! the mods that stop this say the game does). It shows the loaded cells,
//! the player's arrow and the load doors with the names of where they lead,
//! turned to the cell's `NorthMarker` ([`sky_world::World::cell_north`]).
//!
//! Indoors with no door to the outside, only the local map is shown.
//!
//! TODO(unverified): that the map does not remember which of the two was
//! last up; how near the cursor must be to a door (as on the world map);
//! the title (the cell's name, the worldspace's outdoors) and no "Cleared"
//! under it.

use std::sync::mpsc::{Receiver, channel};

use glam::{Vec2, Vec3};
use sky_render::MapShot;
use sky_render::lod::CELL_SIZE;
use sky_ui::{DOOR_ICON, MapIcon, MapInput, MapSpot, PLAYER_ICON};

use super::Session;
use super::world_map::{MapView, REACH};
use crate::audio::AudioOut;
use crate::local_map::LocalCamera;
use crate::sink::SceneSink;
use crate::travel::SpaceKey;

/// The local map while it is up.
pub(super) struct LocalView {
    camera: LocalCamera,
    /// The cell's north, being read; no picture until it is here.
    north: Option<Receiver<f32>>,
    /// The load doors: where each is and where it leads.
    doors: Vec<(Vec3, String)>,
    /// What the clips were last placed for.
    placed: Option<(LocalCamera, [f32; 4])>,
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
        let doors = self.scripts.as_ref().map(|s| s.host.load_doors());
        let doors: Vec<(Vec3, String)> = doors
            .unwrap_or_default()
            .into_iter()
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
        let Some(menu) = self.ui.as_mut().and_then(|u| u.map()) else {
            return false;
        };
        if !menu.show_local(true) {
            return false;
        }
        menu.set_title(&name.unwrap_or_default());
        let icon = |icon, name: &str| MapIcon {
            name: name.to_owned(),
            icon,
            undiscovered: false,
            lines: Vec::new(),
        };
        let icons = doors.iter().map(|(_, name)| icon(DOOR_ICON, name));
        menu.set_markers(icons.chain([icon(PLAYER_ICON, "")]).collect());
        view.local = Some(LocalView {
            camera: LocalCamera::new(loaded, self.camera.position),
            north,
            doors,
            placed: None,
        });
        true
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
        let Some(local) = view.local.as_mut() else {
            return;
        };
        let [left, top, right, bottom] = rect;
        let size = Vec2::new(right - left, bottom - top);
        let aspect = aspect(rect, (w, h));
        input.drag = (Vec2::from(input.drag) / size).into();
        if let Some(Ok(north)) = local.north.as_ref().map(Receiver::try_recv) {
            local.camera.north = north;
            local.north = None;
            local.placed = None;
        }
        local.camera.drive(&input, aspect, dt);
        let camera = local.camera;
        let on_picture = |share: &[f32; 2]| share.iter().all(|v| (0.0..=1.0).contains(v));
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
            let doors = local.doors.iter().map(|d| spot(d.0, 0.0));
            menu.place(&doors.chain([arrow]).collect::<Vec<_>>());
            local.placed = Some((camera, rect));
        }
        let screen = Vec2::new(aspect, 1.0);
        let under = input.cursor.and_then(|c| {
            let c = (Vec2::from(c) - Vec2::new(left, top)) / size;
            let doors = local.doors.iter().enumerate();
            doors
                .filter_map(|(i, d)| {
                    let at = camera.project(d.0, aspect);
                    let far = ((Vec2::from(at) - c) * screen).length();
                    (on_picture(&at) && far <= REACH).then_some((far, i))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, i)| i)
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
        let doors = local.into_iter().flat_map(|l| &l.doors);
        doors.map(|(at, name)| (name.clone(), *at)).collect()
    }
}

/// Width over height of `rect` (shares) on a screen of `size` pixels.
fn aspect([left, top, right, bottom]: [f32; 4], (w, h): (u32, u32)) -> f32 {
    ((right - left) * w.max(1) as f32) / ((bottom - top) * h.max(1) as f32)
}
