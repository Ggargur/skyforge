//! What the actors around the player say unasked and what scenes ask of
//! them: the ambient lines ([`sky_runtime::ambient`]) get the actors near
//! the player a few times a second, and the packages playing scenes give
//! their actors are put first in the AI's lists (and taken away) with the
//! actor's arrival told back ([`sky_runtime::scenes`]).
//!
//! The lines themselves are said by the scripted-line path of
//! [`talk`](super::talk), with voice, lips and subtitle.

use std::collections::{BTreeMap, BTreeSet};

use glam::Vec3;
use sky_ai::Activity;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::ambient::{MAX_ACTORS, Nearby};
use sky_runtime::remarks::Deed;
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

/// The actors given a scene's package.
pub(super) type Held = BTreeMap<GlobalFormId, Given>;

/// What an actor was given: the aliases its package names and what they
/// held when it was bound, and the updates since a scene last wanted it.
#[derive(Debug, Clone, Default)]
pub(super) struct Given {
    named: Vec<(u32, Option<GlobalFormId>)>,
    unwanted: u8,
}

/// Updates a package no scene wants stays with its actor. A phase that
/// ends with a script begins the next a frame or so later (CK wiki "Scenes
/// Tab"), and a package of the actor's own chosen in between would tell
/// its end as soon as the scene's next one takes its place: `MQ106`'s
/// Alduin would be gone for good. TODO(unverified): how the original
/// passes from one scene package to the next.
const KEPT: u8 = 2;

/// `wanted`: the scenes' (actor, package) pairs. `held`: the actors that
/// were given one. `has`: the scene package an actor has now.
pub fn package_diff<V>(
    wanted: &[(GlobalFormId, GlobalFormId)],
    held: &BTreeMap<GlobalFormId, V>,
    mut has: impl FnMut(GlobalFormId) -> Option<GlobalFormId>,
) -> PackageDiff {
    let mut d = PackageDiff::default();
    for &(actor, package) in wanted {
        if has(actor) != Some(package) {
            d.give.push((actor, package));
        }
    }
    d.take = held
        .keys()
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

/// The cosine of how far off the view's middle one aimed at may be
/// (10 degrees). TODO(unverified): the original's.
const AIM_COS: f32 = 0.985;

/// Who of `list` the view from `eye` along `forward` points at, the chest
/// taken as 90 units over the feet.
fn near_to_aim(list: &[Nearby], eye: Vec3, forward: Vec3) -> Option<GlobalFormId> {
    let off = |n: &Nearby| {
        let chest = Vec3::from(n.at) + Vec3::Z * 90.0;
        (chest - eye).normalize_or_zero().dot(forward)
    };
    list.iter()
        .filter(|n| off(n) >= AIM_COS)
        .max_by(|a, b| off(a).total_cmp(&off(b)))
        .map(|n| n.actor)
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
        super::bodies::update(
            &mut self.searches,
            rt,
            &mut ai.driver,
            &list,
            elapsed,
            &self.rig.world,
        );
        // A drawn bow that points at one of them.
        if ai.driver.combat.player_drawing() {
            let forward = self.camera.forward();
            let aimed = near_to_aim(&list, self.camera.position, forward);
            if let Some(actor) = aimed {
                rt.remark_on_player(Deed::Aim(actor));
            }
        }
    }
}

/// Puts the scenes' packages first in their actors' lists, takes away the
/// ones no scene wants, and tells the scenes who arrived. Returns the
/// actors that now have one.
fn give_packages(rt: &mut Runtime, driver: &mut AiDriver, world: &World<'_>, held: &Held) -> Held {
    let wanted = rt.scene_packages();
    if wanted.is_empty() && held.is_empty() {
        return Held::new();
    }
    let player = rt.player();
    let perched: BTreeSet<GlobalFormId> = wanted
        .iter()
        .map(|&(actor, _)| actor)
        .filter(|&actor| driver.on_perch(actor))
        .collect();
    let mut diff = package_diff(&wanted, held, |a| driver.ai_of(a, player).scene_package(a));
    // An alias a package names was filled or cleared since it was bound:
    // it is read and bound again.
    for &(actor, id) in &wanted {
        let changed = || {
            let Some(bound) = held.get(&actor) else {
                // Not known what it was bound to.
                return true;
            };
            // One wanted again is a new action's: it starts anew.
            bound.unwanted > 0
                || !bound.named.is_empty()
                    && rt
                        .scene_package_quest(actor, id)
                        .is_some_and(|q| bound.named.iter().any(|&(a, r)| rt.alias_ref(q, a) != r))
        };
        if !diff.give.contains(&(actor, id)) && changed() {
            diff.give.push((actor, id));
        }
    }
    let mut now = Held::new();
    let mut bound = BTreeMap::new();
    for actor in diff.take {
        match held.get(&actor) {
            Some(g) if g.unwanted < KEPT => {
                let mut g = g.clone();
                g.unwanted += 1;
                now.insert(actor, g);
            }
            _ => {
                driver.ai_of(actor, player).set_scene_package(actor, None);
            }
        }
    }
    for (actor, id) in diff.give {
        if let Some(mut p) = crate::ai::load_package(world, id) {
            // Its locations and targets may be aliases of its quest.
            if let Some(quest) = rt.scene_package_quest(actor, id) {
                let aliases = p.aliases().into_iter();
                let named: Vec<_> = aliases
                    .filter_map(|a| u32::try_from(a).ok())
                    .map(|a| (a, rt.alias_ref(quest, a)))
                    .collect();
                p.bind_aliases(&|a| rt.alias_ref(quest, u32::try_from(a).ok()?));
                bound.insert(actor, named);
            }
            let ai = driver.ai_of(actor, player);
            // The same one again after a gap is a new action's: it ends
            // and starts as any package does.
            if held.get(&actor).is_some_and(|g| g.unwanted > 0)
                && ai.scene_package(actor) == Some(id)
            {
                ai.set_scene_package(actor, None);
            }
            ai.set_scene_package(actor, Some(p));
        }
    }
    for (actor, id) in wanted {
        // An actor not loaded has none; the scene waits and gives up.
        let ai = driver.ai_of(actor, player);
        if ai.scene_package(actor) == Some(id) {
            let named = bound.remove(&actor);
            let named = named.or_else(|| held.get(&actor).map(|g| g.named.clone()));
            let named = named.unwrap_or_default();
            now.insert(actor, Given { named, unwanted: 0 });
            // Only what the scene's own package makes it do counts, but for
            // a dragon on a perch: the package that takes it off counts as
            // reached when it is given. A hover counts once the dragon
            // hangs over its place. TODO(unverified): when the game takes a
            // hover for done.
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
        let held = BTreeMap::from([(gid(2), ()), (gid(3), ())]);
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
            package_diff(&[], &Held::new(), |_| None),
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
