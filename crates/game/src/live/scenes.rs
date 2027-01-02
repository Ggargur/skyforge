//! The packages scenes give their actors, known to where an actor goes:
//! the session puts them first in the running actor's list
//! (`session/scene_host.rs`), and here they are tried before the alias
//! and own packages wherever a place is chosen, so that one in another
//! space leads through the load doors, on screen and off. Nothing is
//! saved: the runtime has who directs whom.

use sky_ai::ProcedureKind;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_world::World;

use super::{Aliased, LiveAi, still};
use crate::ai::{Places, RefCache, load_package};
use crate::scripts::ScriptHost;

/// A package a scene gives an actor, as it was read.
#[derive(Debug, Clone)]
pub(super) struct Directed {
    pub(super) given: Aliased,
    /// The aliases it names, and what they held then.
    bound: Vec<(u32, Option<GlobalFormId>)>,
}

impl LiveAi {
    /// Follows the scenes' packages, and tells a scene that its actor got
    /// there offstage (a running one is told of by the session).
    pub(super) fn follow_scenes(&mut self, world: &World<'_>, host: Option<&mut ScriptHost>) {
        let Some(rt) = host.and_then(ScriptHost::runtime_mut) else {
            return;
        };
        let wanted = rt.scene_packages();
        for actor in std::mem::take(&mut self.directed) {
            if !wanted.iter().any(|w| w.0 == actor) {
                if let Some(k) = self.known.get_mut(&actor) {
                    k.scene = None;
                    self.toward_for = None;
                }
                if rt.alias_packages(actor).is_empty() {
                    self.release_sent(rt, actor);
                }
            }
        }
        for (actor, package) in wanted {
            // Asked for once: one who cannot be read (dead, or made at
            // play) is not asked for again on every frame.
            if actor != rt.player() && !self.sent.followed.contains(&actor) {
                self.follow_sent(actor);
            }
            // Released with its scene, read or not.
            if !self.known.contains_key(&actor) {
                self.directed.push(actor);
            }
            self.direct(world, rt, actor, package);
            if self.got_there_offstage(rt, actor) {
                rt.scene_package_arrived(actor);
            }
        }
    }

    /// [`LiveAi::direct`] for one actor just read, before its package is
    /// chosen.
    pub(super) fn sync_scene(&mut self, world: &World<'_>, rt: &Runtime, actor: GlobalFormId) {
        let wanted = rt.scene_packages();
        if let Some(&(_, package)) = wanted.iter().find(|w| w.0 == actor) {
            self.direct(world, rt, actor, package);
        }
    }

    /// Keeps the package a scene gives `actor`, bound to its quest's
    /// aliases, with its places; read again when an alias changes.
    fn direct(&mut self, world: &World<'_>, rt: &Runtime, actor: GlobalFormId, id: GlobalFormId) {
        let Some(k) = self.known.get_mut(&actor) else {
            return;
        };
        let Some(quest) = rt.scene_package_quest(actor, id) else {
            return;
        };
        self.directed.push(actor);
        let same = k.scene.as_ref().is_some_and(|s| {
            s.given.package.id == id
                && s.given.quest == quest
                && s.bound.iter().all(|&(a, r)| rt.alias_ref(quest, a) == r)
        });
        if same {
            return;
        }
        k.scene = load_package(world, id).map(|mut package| {
            let aliases = package.aliases().into_iter();
            let bound = aliases
                .filter_map(|a| u32::try_from(a).ok())
                .map(|a| (a, rt.alias_ref(quest, a)))
                .collect();
            package.bind_aliases(&|a| rt.alias_ref(quest, u32::try_from(a).ok()?));
            let places = Places::of(world, &mut RefCache::default(), &k.spec, &package);
            Directed {
                given: Aliased {
                    quest,
                    package,
                    places,
                },
                bound,
            }
        });
        // A place in another space: how far it is is found anew.
        self.toward_for = None;
    }

    /// Whether `actor`, not running, stands at the place its scene's
    /// travel package sends it to.
    fn got_there_offstage(&self, rt: &Runtime, actor: GlobalFormId) -> bool {
        let travels = || {
            let k = self.known.get(&actor)?;
            let given = &k.scene.as_ref()?.given;
            (given.package.procedure == ProcedureKind::Travel).then_some(())?;
            let p = &given.package;
            // One with a greeting or an act still to give is not done by
            // being there (CK wiki "ForceGreet (Procedure)"): who is not
            // running gives neither. At Kynesgrove the innkeeper, already
            // on the road, would be told arrived while the cells load, and
            // the scene would end before she spoke.
            (p.greet.is_none() && p.act.is_none()).then_some(())?;
            rt.scene_package_passes(Some(given.quest), actor, p.id, &p.conditions)
                .then_some(())?;
            let place = given.places.at(&given.package, given.package.location)?;
            let w = self.away.get(&actor)?;
            let reach = place.radius + self.cfg.load_snap;
            (w.space == place.space && w.at.distance(place.at) <= reach).then_some(())
        };
        !self.trips.contains_key(&actor)
            && self.driver.ai.actor(actor).is_none()
            && !still(rt, actor)
            && travels().is_some()
    }
}
