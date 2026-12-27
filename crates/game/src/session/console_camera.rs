//! The console's free camera: `tfc` as the original's (UESP
//! "Skyrim:Console": the controls move the camera instead of the player;
//! `tfc 1` also stops the world) and `cam` (ours), which puts it at a
//! place or before a face. Only the picture moves: the player stands where
//! he is, what he aims, hears and activates from stays at his eye, and the
//! cells loaded are still those round him. Not saved: a load, or going to
//! another space, puts the camera back.

use glam::Vec3;
use sky_render::FlyCamera;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::fast_travel::is_a_place;
use crate::travel::SpaceKey;

type Reply = Result<String, String>;

/// `cam <ref> face`: how far before the face, in capsule radii, and at
/// least this far (ours).
const FACE_RADII: f32 = 3.0;
const FACE_AWAY: f32 = 40.0;

#[derive(Debug, Clone, Copy)]
pub(super) struct FreeCamera {
    pub(super) camera: FlyCamera,
    /// The space it was placed in.
    space: SpaceKey,
    /// The world stands still (`tfc 1`).
    pub(super) frozen: bool,
    /// Models still to come at the last frame drawn from here; None
    /// before one is.
    pub(super) pending: Option<usize>,
}

impl<A: AudioOut> Session<A> {
    /// The free camera, while it is out.
    pub(super) fn free_camera(&self) -> Option<FlyCamera> {
        let free = self.play.free_camera.as_ref()?;
        (free.space == self.travel.current()).then_some(free.camera)
    }

    /// One frame of the free camera: flown by the movement keys while no
    /// menu has them, and put away when the space it was in is left.
    pub(super) fn update_free_camera(&mut self, dt: f32) {
        let menu = self.menu_open();
        let here = self.travel.current();
        if let Some(free) = self.play.free_camera.as_mut() {
            if free.space != here {
                self.play.free_camera = None;
            } else if !menu {
                free.camera.update(&self.input, dt);
            }
        }
    }

    /// Takes the free camera to `position`, out if it was not.
    fn place_camera(&mut self, position: Vec3, yaw: f32, pitch: f32) {
        let limit = FlyCamera::PITCH_LIMIT;
        let frozen = self.play.free_camera.is_some_and(|f| f.frozen);
        self.play.free_camera = Some(FreeCamera {
            camera: FlyCamera {
                position,
                yaw,
                pitch: pitch.clamp(-limit, limit),
                ..self.camera
            },
            space: self.travel.current(),
            frozen,
            pending: None,
        });
    }

    /// `tfc [1]`.
    pub(super) fn console_tfc(&mut self, freeze: Option<&str>) -> Reply {
        let frozen = match freeze {
            None | Some("0") => false,
            Some("1") => true,
            Some(other) => return Err(format!("the flag is 0 or 1, not {other}")),
        };
        if self.free_camera().is_some() {
            self.play.free_camera = None;
            return Ok("camera back on the player".into());
        }
        let from = self.view_camera();
        self.place_camera(from.position, from.yaw, from.pitch);
        if let Some(free) = self.play.free_camera.as_mut() {
            free.frozen = frozen;
        }
        Ok(self.console_camera_line())
    }

    /// `cam`, `cam <x> <y> <z> <yaw> <pitch>`, `cam <ref> face`: angles
    /// as `player.setangle`'s.
    pub(super) fn console_cam(&mut self, args: &[String]) -> Reply {
        match args {
            [] => {}
            [word, face] if face.eq_ignore_ascii_case("face") => self.camera_to_face(word)?,
            [x, y, z, yaw, pitch] => {
                let mut v = [0.0f32; 5];
                for (v, word) in v.iter_mut().zip([x, y, z, yaw, pitch]) {
                    *v = (word.parse::<f32>().ok().filter(|v| v.is_finite()))
                        .ok_or_else(|| format!("{word} is not a number"))?;
                }
                let [x, y, z, heading, pitch] = v;
                if !is_a_place([x, y, z], [0.0; 3]) {
                    return Err("there is no place there".into());
                }
                let yaw = std::f32::consts::FRAC_PI_2 - heading.rem_euclid(360.0).to_radians();
                self.place_camera(Vec3::new(x, y, z), yaw, -pitch.to_radians());
            }
            _ => return Err("it is cam <x> <y> <z> <yaw> <pitch>, or cam <ref> face".into()),
        }
        Ok(self.console_camera_line())
    }

    /// Level before the face of the actor, looking back at it. The eyes
    /// are where its standing height has them: a seated or lying one's
    /// face is lower.
    fn camera_to_face(&mut self, word: &str) -> Result<(), String> {
        let r = self.console_ref(word)?;
        let (feet, yaw, capsule) = if r == self.rt()?.player() {
            let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
            (feet, self.camera.yaw, self.rig.player().config().clone())
        } else {
            let rt = self.rt()?;
            if !rt.is_shown(r) {
                return Err("it is disabled, deleted or taken".into());
            }
            if rt.is_dead(r) {
                return Err("it is dead: place the camera by cam <x> <y> <z>".into());
            }
            let actor = self.ai.as_ref().and_then(|ai| ai.driver.ai.actor(r));
            let actor = actor.ok_or("not an actor the AI runs here")?;
            (actor.feet(), actor.yaw(), actor.capsule().clone())
        };
        let eyes = feet + Vec3::Z * capsule.height * crate::combat::EYES;
        let away = (capsule.radius * FACE_RADII).max(FACE_AWAY);
        let at = eyes + Vec3::new(yaw.cos(), yaw.sin(), 0.0) * away;
        if !at.is_finite() {
            return Err("it is nowhere".into());
        }
        self.place_camera(at, yaw + std::f32::consts::PI, 0.0);
        Ok(())
    }

    /// `cam`'s answer, and `state`'s line while the camera is out.
    pub(super) fn console_camera_line(&self) -> String {
        let free = self.play.free_camera.as_ref();
        let Some(free) = free.filter(|f| f.space == self.travel.current()) else {
            return "camera on the player".into();
        };
        let c = free.camera;
        let heading = (std::f32::consts::FRAC_PI_2 - c.yaw)
            .to_degrees()
            .rem_euclid(360.0);
        let models = match free.pending {
            None => "not drawn yet".into(),
            Some(0) => "models in".into(),
            Some(n) => format!("{n} models to come"),
        };
        let frozen = if free.frozen {
            ", the world stopped"
        } else {
            ""
        };
        format!(
            "camera free at {:.1} {:.1} {:.1}, heading {heading:.0}, pitch {:.0}, {models}{frozen}",
            c.position.x,
            c.position.y,
            c.position.z,
            -c.pitch.to_degrees(),
        )
    }
}
