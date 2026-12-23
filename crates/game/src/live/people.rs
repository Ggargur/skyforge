//! People of places not visited (issue #337). A persistent reference stays
//! in memory when its cell is not loaded (Creation Kit wiki "Persistence
//! (Creation Kit)", read as a web search's excerpt only: the page refused
//! a direct read). TODO(unverified): that the original runs the packages
//! of persistent actors whose cell was never loaded, that it runs no
//! others', and how (here a package is chosen and its place taken).
//!
//! A [`Census`] of the load order's persistent actors lists, for each
//! cell, those a package of theirs sends there from another cell. When a
//! cell is shown they are read on the worker, and each stands where its
//! package of now has it, in the AI's own books only: the runtime (and so
//! a save) is told of one only once it comes into a shown cell, as of any
//! visitor. When the last cell that listed one goes, one never told of is
//! forgotten.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use sky_ai::{ActorSpec, GameTime};
use sky_loadorder::GlobalFormId;
use sky_physics::PlayerConfig;
use sky_world::World;

use super::{Away, LiveAi, cell_at, space_now, spread_point, still};
use crate::ai::{CellAi, Place, RefCache, actor_packages, place_of, space_of_cell};
use crate::scripts::ScriptHost;

/// For each cell, the persistent actors a package sends there from
/// another one.
#[derive(Debug, Clone, Default)]
pub struct Census {
    cells: HashMap<GlobalFormId, Vec<GlobalFormId>>,
}

impl Census {
    /// Reads every persistent actor's packages: once, on a worker. Those
    /// placed dead are left where they lie.
    pub fn read(world: &World<'_>) -> Census {
        let mut cells: HashMap<GlobalFormId, Vec<GlobalFormId>> = HashMap::new();
        let mut refs = RefCache::default();
        for a in world.persistent_actors() {
            if a.starts_dead || !Vec3::from(a.position).is_finite() {
                continue;
            }
            let home = world.reference_home_cell(a.reference);
            let spec = ActorSpec {
                reference: a.reference,
                packages: actor_packages(world, a.base, a.reference),
                feet: Vec3::from(a.position),
                yaw: 0.0,
                editor_cell: home,
                cell: home,
                capsule: PlayerConfig::default(),
                modes: Default::default(),
            };
            for p in &spec.packages {
                let Some(place) = place_of(world, &mut refs, &spec, p) else {
                    continue;
                };
                if !place.at.is_finite() {
                    continue;
                }
                let Some(cell) = cell_at(world, place.space, place.at) else {
                    continue;
                };
                if Some(cell) == home {
                    continue;
                }
                let list = cells.entry(cell).or_default();
                if list.last() != Some(&a.reference) {
                    list.push(a.reference);
                }
            }
        }
        Census { cells }
    }

    /// Those sent into `cell`, in FormID order.
    pub fn of(&self, cell: GlobalFormId) -> &[GlobalFormId] {
        self.cells.get(&cell).map_or(&[], Vec::as_slice)
    }

    /// The cells listed.
    pub fn cells(&self) -> impl Iterator<Item = GlobalFormId> + '_ {
        self.cells.keys().copied()
    }
}

impl LiveAi {
    /// Whether `place` is in a shown cell of the space shown.
    pub(super) fn place_shown(&self, world: &World<'_>, place: &Place) -> bool {
        self.here == Some(place.space)
            && cell_at(world, place.space, place.at).is_some_and(|c| self.active.contains_key(&c))
    }

    /// The people sent into the shown `cell` arrived: those not known yet
    /// are taken in (see the module docs).
    pub(super) fn add_people(
        &mut self,
        world: &World<'_>,
        cell: GlobalFormId,
        read: CellAi,
        host: Option<&mut ScriptHost>,
        time: &GameTime,
    ) {
        self.keep_doors(read.doors);
        let Some(h) = host else {
            return;
        };
        let mut listed = Vec::with_capacity(read.actors.len());
        for a in read.actors {
            let id = a.spec.reference;
            listed.push(id);
            if self.known.contains_key(&id)
                || self.driver.ai.actor(id).is_some()
                || self.driver.combat.summoner(id).is_some()
            {
                continue;
            }
            self.learn(&a);
            let Some(rt) = h.runtime() else {
                continue;
            };
            self.sync_alias(world, rt, id);
            let Some(space) = space_now(world, rt, id) else {
                continue;
            };
            let moved = rt.moved_actor(id).is_some()
                || rt
                    .placement(id)
                    .is_some_and(|p| Vec3::from(p.position).distance(a.spec.feet) > 1.0);
            let chosen = self
                .known
                .get(&id)
                .and_then(|k| Self::chosen(k, id, Some(rt), time));
            if moved {
                // Seen before a load, and home since: not loaded until now,
                // it has been where its package has it all along, as when
                // its own cell loads ([`LiveAi::add_cell`]).
                if let Some((package, Some(place))) = chosen
                    && Some(space) == a.home
                    && Some(space) != self.here
                    && place.space != space
                    && !still(rt, id)
                {
                    self.move_hidden(world, h, id, place, Some(package), a.spec.yaw);
                    continue;
                }
                // Else where the runtime has it.
                let w = self.away_from_runtime(rt, id, space, time);
                h.set_away(id, w.out);
                self.away.insert(id, w);
                continue;
            }
            let record = Away {
                out: false,
                space,
                at: a.spec.feet,
                yaw: a.spec.yaw,
                cell: a.spec.cell,
                target: a.spec.feet,
                package: None,
            };
            let w = match chosen {
                Some((package, Some(place))) => self.put_unseen(world, id, record, place, package),
                other => Away {
                    package: other.map(|c| c.0),
                    ..record
                },
            };
            self.away.insert(id, w);
            self.unseen.insert(id);
        }
        self.people.insert(cell, listed);
        self.dirty = true;
    }

    /// `was`, of an actor the runtime was not told of, at `place`: apart
    /// from the others sent there.
    pub(super) fn put_unseen(
        &self,
        world: &World<'_>,
        id: GlobalFormId,
        was: Away,
        place: Place,
        package: GlobalFormId,
    ) -> Away {
        let others = self
            .away
            .iter()
            .filter(|(o, w)| {
                **o != id && w.space == place.space && w.target.distance(place.at) < 1.0
            })
            .count();
        let at = spread_point(place.at, others, self.cfg.spread);
        let home = self.known.get(&id).and_then(|k| k.home);
        Away {
            out: home != Some(place.space),
            space: place.space,
            at,
            yaw: was.yaw,
            cell: cell_at(world, place.space, at).or(place.cell),
            target: place.at,
            package: Some(package),
        }
    }

    /// `cell` is shown no longer: those only it listed, never told of to
    /// the runtime, are forgotten.
    pub(super) fn drop_people(&mut self, cell: GlobalFormId) {
        self.asked_people.remove(&cell);
        self.held_people.retain(|p| p.0 != cell);
        let Some(gone) = self.people.remove(&cell) else {
            return;
        };
        let kept: HashSet<GlobalFormId> = self.people.values().flatten().copied().collect();
        for id in gone {
            if !kept.contains(&id) && self.unseen.remove(&id) {
                self.away.remove(&id);
                self.forget_known(id);
            }
        }
    }

    /// How many actors are only in the AI's books, the runtime not told.
    pub fn unseen(&self) -> usize {
        self.unseen.len()
    }

    /// Whether `actor` is one of them.
    pub fn is_unseen(&self, actor: GlobalFormId) -> bool {
        self.unseen.contains(&actor)
    }
}

/// The work for the people of `cell`: its census, read, with the doors
/// from where they are and go.
pub(super) fn read_people(
    world: &World<'_>,
    census: &Census,
    cell: GlobalFormId,
    capsule: PlayerConfig,
) -> Option<CellAi> {
    let ids = census.of(cell);
    (!ids.is_empty()).then(|| CellAi::read_people(world, cell, ids, capsule))
}

/// The spaces of `c`'s actors and of their places.
pub(super) fn spaces_of(world: &World<'_>, c: &CellAi) -> Vec<crate::travel::SpaceKey> {
    let mut out = Vec::new();
    out.extend(space_of_cell(world, c.cell));
    let places = c.actors.iter().flat_map(|a| {
        let own = a.places.iter().flatten().map(|p| p.space);
        a.home.into_iter().chain(own)
    });
    for s in places {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}
