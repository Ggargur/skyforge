//! What the actors around the player say unasked and what scenes ask of
//! them: the ambient lines ([`sky_runtime::ambient`]) get the actors near
//! the player a few times a second, and the packages playing scenes give
//! their actors are put first in the AI's lists (and taken away) with the
//! actor's arrival told back ([`sky_runtime::scenes`]).
//!
//! The lines themselves are said by the scripted-line path of
//! [`talk`](super::talk), with voice, lips and subtitle.

use std::collections::BTreeSet;

use glam::Vec3;
use sky_ai::Activity;
use sky_ai::ProcedureKind;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::ambient::{MAX_ACTORS, Nearby};
use sky_world::World;

use super::Session;
use super::talk::SUBTITLE_RANGE;
use crate::adapt::EYE_HEIGHT;
use crate::ai::AiDriver;
use crate::audio::AudioOut;

/// Seconds between looks at who is near (4 Hz).
const LOOK_EVERY: f32 = 0.25;

/// The nearest `cap` of `actors` within `radius` of `player`, nearest
/// first, with where they stand. A NaN position is nobody's neighbour.
pub fn nearest(
    actors: impl IntoIterator<Item = (GlobalFormId, Vec3)>,
    player: Vec3,
    radius: f32,
    cap: usize,
) -> Vec<(GlobalFormId, f32, Vec3)> {
    let mut near: Vec<(GlobalFormId, f32, Vec3)> = actors
        .into_iter()
        .map(|(id, at)| (id, at.distance(player), at))
        .filter(|(_, d, _)| *d <= radius)
        .collect();
    near.sort_by(|a, b| a.1.total_cmp(&b.1));
    near.truncate(cap);
    near
}

/// What to do to the actors' scene packages: the ones to give (the scene
/// wants one the actor does not have) and the ones to take away (the actor
/// has one no scene wants).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PackageDiff {
    pub give: Vec<(GlobalFormId, GlobalFormId)>,
    pub take: Vec<GlobalFormId>,
}

/// `wanted`: the scenes' (actor, package) pairs. `held`: the actors that
/// were given one. `has`: the scene package an actor has now.
pub fn package_diff(
    wanted: &[(GlobalFormId, GlobalFormId)],
    held: &BTreeSet<GlobalFormId>,
    mut has: impl FnMut(GlobalFormId) -> Option<GlobalFormId>,
) -> PackageDiff {
    let mut d = PackageDiff::default();
    for &(actor, package) in wanted {
        if has(actor) != Some(package) {
            d.give.push((actor, package));
        }
    }
    d.take = held
        .iter()
        .copied()
        .filter(|a| !wanted.iter().any(|(w, _)| w == a))
        .collect();
    d
}

/// Whether an actor in `activity` has got to where its package sends it.
pub fn arrived(activity: Option<Activity>) -> bool {
    matches!(
        activity,
        Some(Activity::Idling | Activity::Sleeping | Activity::Standing | Activity::Using(_))
    )
}

impl<A: AudioOut> Session<A> {
    /// The ambient lines and the scenes' packages, after the AI moved.
    /// Does nothing without a runtime or AI.
    pub(super) fn update_scene_host(&mut self, dt: f32) {
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        self.scene_held = give_packages(rt, &mut ai.driver, &self.world, &self.scene_held);
        self.ambient_clock += dt.clamp(0.0, 5.0);
        if self.ambient_clock < LOOK_EVERY {
            return;
        }
        let elapsed = std::mem::take(&mut self.ambient_clock);
        // The dead player hears nothing; the timers do not run.
        if self.turn.is_dead() {
            return;
        }
        let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        let player = rt.player();
        let near = nearest(
            ai.driver
                .ai
                .actors()
                .iter()
                .map(|a| (a.reference, a.feet())),
            feet,
            SUBTITLE_RANGE,
            MAX_ACTORS,
        );
        let list: Vec<Nearby> = near
            .into_iter()
            .map(|(actor, distance, at)| Nearby {
                actor,
                distance,
                at: at.to_array(),
                sees_player: rt.detects(actor, player),
                mood: ai.driver.combat.mood(rt, actor),
                overrides: ai
                    .driver
                    .ai
                    .actor(actor)
                    .and_then(|a| a.choice())
                    .map_or_else(Default::default, |c| c.allow.interrupts),
            })
            .collect();
        rt.ambient_update(elapsed, &list);
    }
}

/// Puts the scenes' packages first in their actors' lists, takes away the
/// ones no scene wants, and tells the scenes who arrived. Returns the
/// actors that now have one.
fn give_packages(
    rt: &mut Runtime,
    driver: &mut AiDriver,
    world: &World<'_>,
    held: &BTreeSet<GlobalFormId>,
) -> BTreeSet<GlobalFormId> {
    let wanted = rt.scene_packages();
    if wanted.is_empty() && held.is_empty() {
        return BTreeSet::new();
    }
    let player = rt.player();
    let perched: BTreeSet<GlobalFormId> = wanted
        .iter()
        .map(|&(actor, _)| actor)
        .filter(|&actor| driver.on_perch(actor))
        .collect();
    let diff = package_diff(&wanted, held, |a| driver.ai_of(a, player).scene_package(a));
    for actor in diff.take {
        driver.ai_of(actor, player).set_scene_package(actor, None);
    }
    for (actor, id) in diff.give {
        if let Some(mut p) = crate::ai::load_package(world, id) {
            // What an `Activate` acts on may be an alias of the scene's
            // quest. TODO: the other procedures' aliases (#514).
            if p.procedure == ProcedureKind::Activate
                && let Some(quest) = rt.scene_package_quest(actor)
            {
                p.bind_aliases(&|a| rt.alias_ref(quest, u32::try_from(a).ok()?));
            }
            driver
                .ai_of(actor, player)
                .set_scene_package(actor, Some(p));
        }
    }
    let mut now = BTreeSet::new();
    for (actor, id) in wanted {
        // An actor not loaded has none; the scene waits and gives up.
        let ai = driver.ai_of(actor, player);
        if ai.scene_package(actor) == Some(id) {
            now.insert(actor);
            // Only what the scene's own package makes it do counts, but for
            // a dragon on a perch: the package that takes it off counts as
            // reached when it is given. A hover is not reported as reached,
            // so the scene would else stand until its wait ran out.
            // TODO(unverified): when the game takes a hover for done.
            if arrived(ai.scene_package_activity(actor)) || perched.contains(&actor) {
                rt.scene_package_arrived(actor);
            }
        }
    }
    now
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gid(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    #[test]
    fn the_nearest_actors_in_range_come_first_and_few() {
        let at = |x: f32| Vec3::new(x, 0.0, 0.0);
        let list = nearest(
            [
                (gid(1), at(900.0)),
                (gid(2), at(100.0)),
                (gid(3), at(5000.0)),
                (gid(4), at(500.0)),
                (gid(5), Vec3::NAN),
            ],
            Vec3::ZERO,
            1500.0,
            2,
        );
        assert_eq!(
            list,
            vec![(gid(2), 100.0, at(100.0)), (gid(4), 500.0, at(500.0))]
        );
    }

    #[test]
    fn packages_are_given_once_and_taken_when_no_scene_wants_them() {
        let wanted = [(gid(1), gid(10)), (gid(2), gid(20))];
        let held = BTreeSet::from([gid(2), gid(3)]);
        // Actor 2 has its package; actor 1 has none; actor 3 has one no
        // scene wants any more.
        let d = package_diff(&wanted, &held, |a| (a == gid(2)).then_some(gid(20)));
        assert_eq!(d.give, vec![(gid(1), gid(10))]);
        assert_eq!(d.take, vec![gid(3)]);
        // A scene moving an actor to another package gives it again.
        let d = package_diff(&wanted, &held, |a| (a == gid(2)).then_some(gid(99)));
        assert_eq!(d.give, vec![(gid(1), gid(10)), (gid(2), gid(20))]);
        // Nothing wanted, nothing held, nothing to do.
        assert_eq!(
            package_diff(&[], &BTreeSet::new(), |_| None),
            PackageDiff::default()
        );
    }

    #[test]
    fn arrival_is_standing_where_the_package_sends_it() {
        assert!(!arrived(None));
        assert!(!arrived(Some(Activity::Starting)));
        assert!(!arrived(Some(Activity::Going)));
        assert!(arrived(Some(Activity::Idling)));
        assert!(arrived(Some(Activity::Standing)));
        assert!(arrived(Some(Activity::Sleeping)));
    }
}
