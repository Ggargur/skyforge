//! Who sees the bodies ([`sky_runtime::bodies`]), and the finder's look
//! around: it walks to the body and about it for a while, then goes back
//! to its package. A look is one for each [`super::scene_host`] pass, four
//! a second, and only while there is a body nobody found.
//!
//! TODO(unverified): how far and how widely the original's actors see a
//! corpse, how long they search and where (all the numbers here).

use glam::{Vec2, Vec3};
use sky_ai::Activity;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_runtime::Runtime;
use sky_runtime::ambient::{Mood, Nearby};

use crate::ai::AiDriver;
use crate::sight::Looked;

/// How far a body is seen (game units).
const SEEN: f32 = 1000.0;
/// Seconds the finder looks around.
const SEARCH: f32 = 20.0;
/// How far from the body it walks.
const AROUND: f32 = 150.0;

/// One looking around a body. Not saved: a load has it go on with its
/// package.
#[derive(Debug, Clone, Copy)]
pub(super) struct Search {
    actor: GlobalFormId,
    at: Vec3,
    left: f32,
    step: u8,
}

/// Lets `elapsed` seconds pass: the searches go on, and one body may be
/// found by one of `near`.
pub(super) fn update(
    searches: &mut Vec<Search>,
    rt: &mut Runtime,
    driver: &mut AiDriver,
    near: &[Nearby],
    elapsed: f32,
    world: &CollisionWorld,
) {
    searches.retain_mut(|s| {
        s.left -= elapsed;
        let calm = !rt.is_dead(s.actor) && driver.combat.mood(rt, s.actor) == Mood::Calm;
        if s.left <= 0.0 || !calm || driver.ai.actor(s.actor).is_none() {
            driver.ai.detour(s.actor, None);
            return false;
        }
        if !driver.ai.on_detour(s.actor) {
            let turn = f32::from(s.step) * 2.1;
            let aside = Vec3::new(turn.cos(), turn.sin(), 0.0) * AROUND;
            driver.ai.detour(s.actor, Some(s.at + aside));
            s.step = s.step.wrapping_add(1);
        }
        true
    });
    let cone = (driver.combat.config.detection.view_cone * 0.5).cos();
    for (body, killer) in rt.unfound_bodies() {
        let Some(at) = rt.position(body).map(Vec3::from) else {
            continue;
        };
        let finder = near.iter().find(|n| {
            let Some(a) = driver.ai.actor(n.actor) else {
                return false;
            };
            let to = at - a.feet();
            let (sin, cos) = a.yaw().sin_cos();
            n.actor != body
                && Some(n.actor) != killer
                && n.mood == Mood::Calm
                && !rt.is_dead(n.actor)
                // A sleeper sees nothing.
                && a.activity() != Some(Activity::Sleeping)
                && rt.distance(n.actor, body).is_some_and(|d| d <= SEEN)
                && to.truncate().normalize_or_zero().dot(Vec2::new(cos, sin)) >= cone
                && Looked::actor(at, 40.0).seen_from(
                    a.feet() + Vec3::Z * 110.0,
                    Some(world),
                    |_| true,
                )
        });
        let Some(finder) = finder.map(|n| n.actor) else {
            continue;
        };
        // A scene's actor and a follower stay at what they do.
        let free = driver.ai.scene_package(finder).is_none() && !rt.is_player_teammate(finder);
        if rt.body_found(finder, body) && free {
            searches.retain(|s| s.actor != finder);
            searches.push(Search {
                actor: finder,
                at,
                left: SEARCH,
                step: 0,
            });
            driver.ai.detour(finder, Some(at));
        }
        return;
    }
}
