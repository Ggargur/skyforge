//! What a swing or an arrow that met the world shows: the impact of the
//! weapon's set for the material (`crate::impacts`), its sound and spray,
//! and the shove a loose thing gets. TODO(unverified): no decal is laid on
//! what is met. The masters give one only to the flesh impacts.

use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_records::sound::ImpactOrientation;
use sky_runtime::Runtime;
use std::sync::Arc;

use crate::audio::{AudioOut, GameAudio, Ground, MATERIAL_WATER};
use crate::combat::world_blow::WorldBlow;
use crate::hit_effects::{HitEffects, HitSpot};
use crate::impacts::{Impacts, Striker};

#[allow(clippy::too_many_arguments)]
pub(super) fn world_blow_effects<A: AudioOut>(
    blows: &[WorldBlow],
    rt: &Runtime,
    impacts: &mut Impacts,
    fx: &mut HitEffects,
    world: &mut CollisionWorld,
    worldspace: Option<GlobalFormId>,
    mut audio: Option<&mut GameAudio<A>>,
) {
    for b in blows {
        let material = match b.ground {
            Ground::Havok(id) => impacts.havok_material(id),
            Ground::Land => worldspace.and_then(|w| impacts.land_material(w, b.at)),
            Ground::Water => Some(MATERIAL_WATER),
            Ground::Unknown => None,
        };
        // An item enchanted at play strikes as its base.
        let weapon = b.weapon.map(|f| rt.base_item(f));
        let striker = match weapon {
            Some(w) if b.bash => Striker::Bash(w),
            Some(w) => Striker::Weapon(w),
            None => Striker::Unarmed,
        };
        let impact =
            material.and_then(|m| impacts.on_material(striker, rt.actor_race(b.attacker), m));
        if let Some(impact) = impact {
            fx.met_world(impact.id);
            if let (Some(a), Some(sound)) = (audio.as_deref_mut(), impact.sound) {
                a.play_at(sound, b.at);
            }
            let spray = match &impact.model {
                Some(m) => fx.spray_of(m),
                None => Arc::from([]),
            };
            if b.attacker == rt.player() {
                eprintln!("impact: {} ({} spray systems)", impact.edid, spray.len());
            }
            let normal = match impact.data.orientation {
                ImpactOrientation::ProjectileVector => -b.dir,
                ImpactOrientation::ProjectileReflection => {
                    b.dir - b.normal * 2.0 * b.dir.dot(b.normal)
                }
                _ => b.normal,
            };
            fx.spawn(&HitSpot {
                at: b.at + b.normal,
                normal,
                spray,
                decal: None,
                surfaces: Vec::new(),
                duration: impact.data.duration,
            });
        }
        if let Some(hit) = b.hit {
            world.shove(hit.collider, b.dir, b.speed, b.mass, hit.point);
        }
    }
}
