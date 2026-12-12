//! What a spell shows: the model of its casting art (`ARTO`, put on the
//! caster's hands while it charges or is held) and the colour and reach
//! of its lights (`LIGH`: the casting light of its effect, the light of
//! its projectile in flight). Read from the records once each.
//!
//! The art goes where the hands are: an NPC's in front of its chest, a
//! hand to each side; the player's in front of the camera, low, where
//! its first-person hands are. TODO(unverified): the original attaches
//! the art to the hand nodes of the skeleton; the effect shaders
//! (`EFSH`) and hit art are not drawn.

use std::collections::HashMap;

use glam::{Mat4, Quat, Vec3};
use sky_loadorder::GlobalFormId;
use sky_records::{Arto, RecordView};
use sky_world::World;

/// A light's colour (0..=1) and radius (units).
pub type SpellLight = (Vec3, f32);

/// The art and lights read so far.
#[derive(Debug, Default)]
pub struct SpellArt {
    models: HashMap<GlobalFormId, Option<String>>,
    lights: HashMap<GlobalFormId, Option<SpellLight>>,
}

/// Entries kept at most of each; past it nothing more is kept.
const MAX_ENTRIES: usize = 4096;

impl SpellArt {
    /// The model of the `ARTO` `id`, normalised.
    pub fn model(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<&str> {
        if !self.models.contains_key(&id) {
            let m = world
                .with_record(id, |info, body| {
                    if info.signature.0 != *b"ARTO" {
                        return None;
                    }
                    let a = Arto::decode(body, info.localized).ok()?;
                    a.model
                        .filter(|m| !m.is_empty())
                        .map(|m| sky_world::normalize_model_path(&m))
                })
                .and_then(Result::ok)
                .flatten();
            if self.models.len() >= MAX_ENTRIES {
                return None;
            }
            self.models.insert(id, m);
        }
        self.models.get(&id).and_then(|m| m.as_deref())
    }

    /// The colour and radius of the `LIGH` `id`.
    pub fn light(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<SpellLight> {
        if let Some(l) = self.lights.get(&id) {
            return *l;
        }
        let l = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"LIGH" {
                    return None;
                }
                let d = sky_records::Ligh::decode(body, false).ok()?.data?;
                let [r, g, b, _] = d.color.to_le_bytes();
                let color = Vec3::new(f32::from(r), f32::from(g), f32::from(b)) / 255.0;
                Some((color, d.radius as f32))
            })
            .and_then(Result::ok)
            .flatten()
            .filter(|(_, r)| r.is_finite() && *r > 0.0);
        if self.lights.len() < MAX_ENTRIES {
            self.lights.insert(id, l);
        }
        l
    }
}

/// Where an actor's hand art goes: in front of its chest, to its right
/// (`right`) or left, facing where it faces.
pub fn hand_transform(feet: Vec3, yaw: f32, height: f32, right: bool) -> Mat4 {
    let forward = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
    let side = Vec3::new(yaw.sin(), -yaw.cos(), 0.0) * if right { 1.0 } else { -1.0 };
    let at = feet + Vec3::Z * height * 0.6 + forward * 30.0 + side * 22.0;
    Mat4::from_rotation_translation(Quat::from_rotation_z(yaw), at)
}

/// Where the player's hand art goes in front of the camera at `eye`
/// looking along `forward`.
pub fn first_person_hand(eye: Vec3, forward: Vec3, right: bool) -> Mat4 {
    let f = forward.normalize_or(Vec3::X);
    let flat = Vec3::new(f.x, f.y, 0.0).normalize_or(Vec3::X);
    let side = Vec3::new(flat.y, -flat.x, 0.0) * if right { 1.0 } else { -1.0 };
    let at = eye + f * 45.0 + side * 20.0 - Vec3::Z * 22.0;
    Mat4::from_rotation_translation(Quat::from_rotation_z(flat.y.atan2(flat.x)), at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_are_in_front_and_to_their_side() {
        let m = hand_transform(Vec3::ZERO, 0.0, 128.0, true);
        let at = m.w_axis.truncate();
        assert!(at.x > 0.0, "in front: {at}");
        assert!(at.y < 0.0, "the right of one facing +x is -y: {at}");
        let left = hand_transform(Vec3::ZERO, 0.0, 128.0, false).w_axis;
        assert!(left.y > 0.0);
        let fp = first_person_hand(Vec3::new(0.0, 0.0, 120.0), Vec3::X, false).w_axis;
        assert!(fp.x > 0.0 && fp.y > 0.0 && fp.z < 120.0, "{fp}");
    }
}
