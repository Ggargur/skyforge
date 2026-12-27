//! People a quest alias or a scene sends (issue #514): an actor given a
//! package that way is taken into the AI's books wherever the player is,
//! even one of a cell never read, so that he is where it sends him. The
//! census ([`super::Census`]) knows the persistent ones by their own
//! packages only.
//!
//! Only who entered or left an alias since the last frame is looked at (all
//! of them once after a load). He is read on the people's worker and taken
//! in a few a frame, as one of a cell's people: nothing is told to the
//! runtime, and so none of it is saved, until he is in a shown cell. One no
//! alias and no scene gives a package any more, and whom the runtime was
//! never told of, is forgotten: he is at home, as his record has him.

use std::collections::{HashSet, VecDeque};

use sky_ai::GameTime;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_world::World;

use super::{Away, LiveAi, People, Whereabouts};
use crate::ai::CellActor;
use crate::scripts::ScriptHost;
use crate::travel::SpaceKey;

/// Actors taken in a frame at most: the places of their packages are read
/// on it.
const TAKEN_PER_FRAME: usize = 4;

/// See the module docs.
#[derive(Debug, Default)]
pub(super) struct Sent {
    /// Who has a package of an alias or a scene: kept whatever is shown.
    pub(super) followed: HashSet<GlobalFormId>,
    /// Asked of the worker and not answered.
    reading: HashSet<GlobalFormId>,
    /// Read and not taken in yet.
    read: VecDeque<CellActor>,
    /// To be asked for, this frame's.
    wanted: Vec<GlobalFormId>,
    /// Spaces whose doors were asked for.
    doors: HashSet<SpaceKey>,
    /// A save was loaded: everyone in an alias is to be looked at.
    resync: bool,
}

impl Sent {
    /// Nothing followed: the next frame looks at everyone in an alias.
    pub(super) fn after_a_load() -> Sent {
        Sent {
            resync: true,
            ..Sent::default()
        }
    }

    /// Actors still to be read or taken in.
    pub(super) fn pending(&self) -> usize {
        self.reading.len() + self.read.len()
    }
}

impl LiveAi {
    /// Follows the aliases that changed since the last frame.
    pub(super) fn follow_aliases(&mut self, world: &World<'_>, host: Option<&mut ScriptHost>) {
        let Some(rt) = host.and_then(ScriptHost::runtime_mut) else {
            return;
        };
        let mut changed = rt.take_alias_package_changes();
        if std::mem::take(&mut self.sent.resync) {
            changed.extend(rt.alias_holders());
            changed.sort_unstable();
            changed.dedup();
        }
        let player = rt.player();
        for actor in changed.into_iter().filter(|&a| a != player) {
            self.sync_alias(world, rt, actor);
            if rt.alias_packages(actor).is_empty() {
                self.release_sent(rt, actor);
            } else {
                self.follow_sent(actor);
            }
        }
    }

    /// `actor` has a package of an alias or a scene: he is kept, and read
    /// when nothing is known of him.
    pub(super) fn follow_sent(&mut self, actor: GlobalFormId) {
        self.sent.followed.insert(actor);
        if !self.known.contains_key(&actor)
            && self.driver.ai.actor(actor).is_none()
            && self.driver.combat.summoner(actor).is_none()
            && self.sent.reading.insert(actor)
        {
            self.sent.wanted.push(actor);
        }
    }

    /// No alias gives `actor` a package: unless a scene still does, one the
    /// runtime was never told of, and whom no shown cell lists, goes home.
    pub(super) fn release_sent(&mut self, rt: &Runtime, actor: GlobalFormId) {
        if !self.sent.followed.contains(&actor) || rt.scene_packages().iter().any(|s| s.0 == actor)
        {
            return;
        }
        self.sent.followed.remove(&actor);
        self.sent.reading.remove(&actor);
        if self.unseen.contains(&actor) && !self.people.values().any(|l| l.contains(&actor)) {
            self.unseen.remove(&actor);
            self.away.remove(&actor);
            self.forget_known(actor);
        }
    }

    /// Where the runtime has `id`, just read or just moved, away. One an
    /// alias or a scene gives a package may have been on his way when the
    /// game was saved (a [`super::Trip`] is not), or moved by a script:
    /// short of his package's place he sets out again, his package not
    /// chosen yet.
    pub(super) fn found_away(
        &self,
        rt: &Runtime,
        id: GlobalFormId,
        space: SpaceKey,
        time: &GameTime,
    ) -> Away {
        let mut w = self.away_from_runtime(rt, id, space, time);
        let sent = (self.known.get(&id)).filter(|_| self.sent.followed.contains(&id));
        if let Some((_, Some(place))) = sent.and_then(|k| Self::chosen(k, id, Some(rt), time)) {
            let reach = place.radius + self.cfg.load_snap;
            if place.space != space || w.at.distance(place.at) > reach {
                w.package = None;
            }
        }
        w
    }

    /// Asks the people's worker for those this frame found, in one read.
    pub(super) fn ask_sent(&mut self) {
        if self.sent.wanted.is_empty() {
            return;
        }
        let named = std::mem::take(&mut self.sent.wanted).into();
        self.ask_named(Whereabouts {
            named,
            ..Whereabouts::default()
        });
    }

    /// Asks for the doors toward those of `spaces` not read yet: an alias's
    /// or a scene's place may be in one no actor's own package names.
    pub(super) fn ask_doors(&mut self, spaces: impl Iterator<Item = SpaceKey>) {
        let doors: Vec<SpaceKey> = spaces
            .filter(|&s| !self.graph.has(s) && self.sent.doors.insert(s))
            .collect();
        if !doors.is_empty() {
            self.ask_named(Whereabouts {
                doors: doors.into(),
                ..Whereabouts::default()
            });
        }
    }

    fn ask_named(&mut self, at: Whereabouts) {
        // No cell: the worker reads what `at` names.
        let _ = self.people_requests.send((GlobalFormId(0), at));
    }

    /// A read of those named arrived.
    pub(super) fn sent_read(&mut self, named: &[GlobalFormId], people: Option<People>) {
        for id in named {
            // (One released since, or asked before a load, is skipped when
            // taken.)
            self.sent.reading.remove(id);
        }
        if let Some(p) = people {
            self.keep_doors(p.read.doors);
            self.sent.read.extend(p.read.actors);
        }
    }

    /// Takes in the next of those read.
    pub(super) fn add_sent(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        time: &GameTime,
    ) {
        // Not while cells are read: one may stand in such a cell, without
        // its floor yet.
        let Some(h) = host.filter(|_| self.pending.is_empty()) else {
            return;
        };
        for _ in 0..TAKEN_PER_FRAME {
            let Some(a) = self.sent.read.pop_front() else {
                return;
            };
            if self.sent.followed.contains(&a.spec.reference) {
                // Not put where the player looks: from home, he comes in
                // as any who changes package does.
                self.take_in(world, &a, h, time, true);
            }
        }
    }
}
