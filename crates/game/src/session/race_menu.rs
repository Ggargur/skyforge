//! Character creation in a running game: the movie
//! ([`sky_ui::race_sex_menu`]) opened for `Game.ShowRaceMenu` (or
//! `--race-menu`), its choices handed to the runtime
//! ([`sky_runtime::character`]) and the camera before the player.
//!
//! TODO(unverified): the camera's distances and heights. The figure does
//! not turn with the mouse yet.

use super::*;
use sky_runtime::character::Look;
use sky_ui::{RaceEntry, RaceSexEvent, RaceSexInfo};

/// Distance of the camera from the player, and its height over the feet,
/// for the face and for the whole body (game units).
const FACE: (f32, f32) = (55.0, 115.0);
const BODY: (f32, f32) = (190.0, 80.0);

#[derive(Default)]
pub(super) struct RaceMenu {
    wanted: bool,
    open: Option<Open>,
}

struct Open {
    /// The races listed, in the menu's order.
    races: Vec<GlobalFormId>,
    face: bool,
}

impl<A: AudioOut> Session<A> {
    /// Opens character creation as soon as the menus can.
    pub fn ask_race_menu(&mut self) {
        self.race_menu.wanted = true;
    }

    /// Whether character creation is up.
    pub(super) fn creating_character(&self) -> bool {
        self.race_menu.open.is_some()
    }

    /// Takes the menu down with nothing chosen (a save loads).
    pub(super) fn close_race_menu(&mut self) {
        self.race_menu = RaceMenu::default();
        if let Some(menu) = self.ui.as_mut().and_then(|ui| ui.race_sex()) {
            menu.close();
        }
    }

    pub(super) fn update_race_menu(&mut self) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        self.race_menu.wanted |= rt.take_race_menu_request();
        let (Some(ui), Some(names)) = (self.ui.as_mut(), self.names.as_ref()) else {
            return;
        };
        if self.race_menu.wanted && !ui.wants_input() {
            self.race_menu.wanted = false;
            let world = &self.world;
            let mut races: Vec<(GlobalFormId, RaceEntry)> = rt
                .playable_races()
                .into_iter()
                .map(|id| {
                    let entry = RaceEntry {
                        name: names.full(world, id).unwrap_or_default(),
                        description: names.description(world, id).unwrap_or_default(),
                    };
                    (id, entry)
                })
                .collect();
            races.sort_by(|a, b| a.1.name.cmp(&b.1.name));
            let look = rt.player_look();
            let info = RaceSexInfo {
                race: races
                    .iter()
                    .position(|r| Some(r.0) == look.map(|l| l.race))
                    .unwrap_or(0),
                female: look.is_some_and(|l| l.female),
                name: rt.character().name,
                races: races.iter().map(|r| r.1.clone()).collect(),
            };
            if let Some(menu) = ui.race_sex() {
                menu.open(info);
                self.race_menu.open = Some(Open {
                    races: races.iter().map(|r| r.0).collect(),
                    face: true,
                });
            }
        }
        let events = ui.take_race_sex_events();
        let Some(open) = self.race_menu.open.as_mut() else {
            return;
        };
        for event in events {
            let was = rt.player_look();
            match event {
                RaceSexEvent::Race(i) => {
                    if let (Some(&race), Some(was)) = (open.races.get(i), was) {
                        rt.set_player_look(Look { race, ..was });
                    }
                }
                RaceSexEvent::Female(female) => {
                    if let Some(was) = was {
                        rt.set_player_look(Look { female, ..was });
                    }
                }
                RaceSexEvent::Zoom(face) => open.face = face,
                RaceSexEvent::Done(name) => rt.set_player_name(&name),
                RaceSexEvent::Sound(_) => {}
            }
        }
        if !ui.race_sex_open() {
            self.race_menu.open = None;
        }
    }

    /// The camera before the player while the menu is up.
    pub(super) fn race_menu_camera(&self) -> Option<FlyCamera> {
        let open = self.race_menu.open.as_ref()?;
        let (distance, height) = if open.face { FACE } else { BODY };
        let ahead = self.camera.forward().with_z(0.0).normalize_or_zero();
        let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        Some(FlyCamera {
            position: feet + ahead * distance + Vec3::Z * height * self.player_body.scale.max(0.5),
            yaw: self.camera.yaw + std::f32::consts::PI,
            pitch: 0.0,
            ..self.camera
        })
    }
}
