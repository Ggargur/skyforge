//! Character creation in a running game: the movie
//! ([`sky_ui::race_sex_menu`]) opened for `Game.ShowRaceMenu` (or
//! `--race-menu`), its choices handed to the runtime
//! ([`sky_runtime::character`]) and the camera before the player. Another
//! race or sex sends the movie that one's lists.
//!
//! The figure turns when the mouse is dragged with the right button held;
//! the camera stays, and stops short of a wall behind it.
//!
//! TODO(unverified): the camera's distances and heights, and how the
//! original turns the figure: the movie has no call for it, so the button
//! and the speed are chosen here.

use super::*;
use sky_records::actors::HeadPartType;
use sky_runtime::character::{Choices, Feature, Look, TINT_SLOTS, TintSlot};
use sky_ui::{Choice, Control, RaceEntry, RaceSexEvent, RaceSexInfo};
use sky_world::face::TEXT_SETTINGS;

/// Distance of the camera from the player, and its height over the feet,
/// for the face and for the whole body (game units).
const FACE: (f32, f32) = (55.0, 115.0);
const BODY: (f32, f32) = (190.0, 80.0);
/// Radians the figure turns for a pixel of drag.
const TURN_PER_PIXEL: f32 = 0.01;
/// How far in front of a wall the camera stops (game units).
const WALL_GAP: f32 = 8.0;

#[derive(Default)]
pub(super) struct RaceMenu {
    wanted: bool,
    open: Option<Open>,
}

struct Open {
    /// The races listed, in the menu's order.
    races: Vec<GlobalFormId>,
    /// What the list sliders walk.
    choices: Vec<Choices>,
    face: bool,
    /// The figure's heading away from the camera (radians).
    turn: f32,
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

    /// The figure's turn away from where the player looks.
    pub(super) fn race_menu_turn(&self) -> f32 {
        self.race_menu.open.as_ref().map_or(0.0, |o| o.turn)
    }

    /// The mouse dragged `dx` pixels over the menu.
    pub(super) fn turn_figure(&mut self, dx: f64) {
        if let Some(open) = self.race_menu.open.as_mut() {
            open.turn = (open.turn + dx as f32 * TURN_PER_PIXEL) % std::f32::consts::TAU;
        }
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
        // The window reads one movie a frame: the request waits for this one.
        if self.race_menu.wanted && !ui.wants_input() && ui.race_sex().is_some() {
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
            // TODO(unverified): that the original lists them by name.
            races.sort_by(|a, b| a.1.name.cmp(&b.1.name));
            let look = rt.player_look();
            let choices = rt.character_choices();
            let tints = rt.tint_choices();
            let info = RaceSexInfo {
                weight: rt.player_weight(),
                choices: sliders(&choices, &tints, &rt.face_choices(), rt.preset_choice()),
                face_texts: (names.setting_texts(world, &TEXT_SETTINGS).into_iter())
                    .zip(TEXT_SETTINGS)
                    .map(|(text, name)| text.unwrap_or_else(|| name.to_owned()))
                    .collect(),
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
                    choices,
                    face: true,
                    turn: 0.0,
                });
            }
        }
        let events = ui.take_race_sex_events();
        let Some(open) = self.race_menu.open.as_mut() else {
            return;
        };
        for event in events {
            let was = rt.player_look();
            let mut relist = matches!(event, RaceSexEvent::Race(_) | RaceSexEvent::Female(_));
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
                RaceSexEvent::Weight(weight) => rt.set_player_weight(weight),
                RaceSexEvent::Choice(Control::Tint(n), at) => {
                    if let Some(&slot) = TINT_SLOTS.get(usize::from(n)) {
                        rt.choose_tint(slot, at);
                        // Another paint or dirt has other colors.
                        relist = matches!(slot, TintSlot::Paint | TintSlot::Dirt);
                    }
                }
                RaceSexEvent::Choice(Control::Face(n), at) => relist = rt.choose_face(n, at),
                // Every other slider goes where the preset puts it.
                RaceSexEvent::Choice(Control::Preset, at) => {
                    rt.choose_preset(at);
                    relist = true;
                }
                RaceSexEvent::Choice(control, at) => {
                    let feature = feature_of(control);
                    let list = (open.choices.iter()).find(|c| Some(c.feature) == feature);
                    if let Some((c, &form)) = list.and_then(|c| Some((c, c.forms.get(at)?))) {
                        rt.choose_feature(c.feature, form);
                    }
                }
                RaceSexEvent::Zoom(face) => open.face = face,
                RaceSexEvent::Done(name) => rt.set_player_name(&name),
                RaceSexEvent::Sound(_) => {}
            }
            if relist && ui.race_sex_open() {
                open.choices = rt.character_choices();
                if let Some(menu) = ui.race_sex() {
                    let tints = rt.tint_choices();
                    let (faces, preset) = (rt.face_choices(), rt.preset_choice());
                    let sliders = sliders(&open.choices, &tints, &faces, preset);
                    menu.set_choices(rt.player_weight(), sliders);
                }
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
        let at = feet + Vec3::Z * height * self.player_body.scale.max(0.5);
        let wall = (self.rig.world).camera_ray(at, ahead, distance + WALL_GAP);
        let distance = before_wall(distance, wall);
        Some(FlyCamera {
            position: at + ahead * distance,
            yaw: self.camera.yaw + std::f32::consts::PI,
            pitch: 0.0,
            // Its distances were chosen for this view.
            fov_y: sky_render::COMPOSED_FOV_Y,
            ..self.camera
        })
    }
}

/// The menu's slider for each kind of choice.
const CONTROLS: [(Feature, Control); 7] = [
    (Feature::Part(HeadPartType::Hair), Control::Hair),
    (Feature::HairColor, Control::HairColor),
    (Feature::Part(HeadPartType::FacialHair), Control::FacialHair),
    (Feature::Part(HeadPartType::Eyes), Control::Eyes),
    (Feature::Part(HeadPartType::Eyebrows), Control::Brows),
    (Feature::Part(HeadPartType::Scar), Control::Scar),
    (Feature::Complexion, Control::Complexion),
];

fn feature_of(control: Control) -> Option<Feature> {
    CONTROLS.iter().find(|c| c.1 == control).map(|c| c.0)
}

/// The sliders of the lists, then of the tints, of the face and of the
/// presets.
fn sliders(
    choices: &[Choices],
    tints: &[(TintSlot, usize, usize)],
    face: &[(u8, usize, usize)],
    (presets, preset): (usize, usize),
) -> Vec<Choice> {
    let control = |f| CONTROLS.iter().find(|c| c.0 == f).map(|c| c.1);
    let slider = |c: &Choices| {
        Some(Choice {
            control: control(c.feature)?,
            at: c.at,
            count: c.forms.len(),
        })
    };
    let tint = |&(slot, count, at): &(TintSlot, usize, usize)| {
        let n = TINT_SLOTS.iter().position(|&s| s == slot)?;
        Some(Choice {
            control: Control::Tint(u8::try_from(n).ok()?),
            at,
            count,
        })
    };
    let lists = choices.iter().filter_map(slider);
    let face = face.iter().map(|&(n, count, at)| Choice {
        control: Control::Face(n),
        at,
        count,
    });
    let tints = tints.iter().filter_map(tint);
    let preset = Choice {
        control: Control::Preset,
        at: preset,
        count: presets,
    };
    lists.chain(tints).chain(face).chain([preset]).collect()
}

/// `distance` cut short of a wall `hit` units away.
fn before_wall(distance: f32, hit: Option<f32>) -> f32 {
    hit.map_or(distance, |hit| distance.min((hit - WALL_GAP).max(0.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_stops_short_of_a_wall() {
        assert_eq!(before_wall(190.0, None), 190.0);
        assert_eq!(before_wall(190.0, Some(100.0)), 92.0);
        assert_eq!(before_wall(190.0, Some(2.0)), 0.0);
        assert_eq!(before_wall(55.0, Some(62.0)), 54.0);
    }
}
