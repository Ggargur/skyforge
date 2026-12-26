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
//!
//! # Persist locations
//!
//! A temporary actor whose reference names a persist location stays
//! persistent while the player is in it (CK wiki "Reference", Persist
//! Location, <https://ck.uesp.net/wiki/Reference>): the census lists him
//! too, and he is read only while the player's location is that one or
//! one inside it (a location's `PNAM` names the one it is part of). He
//! then stands at his place at once, however near the player is. When
//! the player leaves it, one the runtime was never told of is forgotten;
//! one it was told of stays where the runtime has him, as any visitor.
//! TODO(unverified): that the original counts the locations inside, runs
//! the packages of one so kept whose cell was never loaded, and shows him
//! at once.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::Vec3;
use sky_ai::{ActorSpec, GameTime};
use sky_loadorder::GlobalFormId;
use sky_physics::PlayerConfig;
use sky_world::PersistentActor;
use sky_world::World;

use super::{Away, LiveAi, cell_at, space_now, spread_point, still};
use crate::ai::{CellActor, CellAi, Place, Places, RefCache, space_of_cell};
use crate::scripts::{CellKey, ScriptHost};
use crate::travel::SpaceKey;

/// For each cell, the persistent actors a package sends there from
/// another one, and those that persist with a location.
#[derive(Debug, Clone, Default)]
pub struct Census {
    cells: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    /// The temporary ones, each with its persist location.
    persisting: HashMap<GlobalFormId, Vec<(GlobalFormId, GlobalFormId)>>,
}

/// Where the player is, for a read of a cell's people: the location and
/// those it is part of ([`World::location_chain`]), and, when the cell's
/// people were asked for before he came here, where he was then.
#[derive(Debug, Clone, Default)]
pub struct Whereabouts {
    pub here: Arc<[GlobalFormId]>,
    pub was: Option<Arc<[GlobalFormId]>>,
    /// Actors asked for by name ([`super::sent`]), and spaces whose doors
    /// are: with any of either, no cell's people are read.
    pub named: Arc<[GlobalFormId]>,
    pub doors: Arc<[SpaceKey]>,
}

impl Whereabouts {
    /// Whether one of persist location `location` is to be read: the
    /// player is in it, and was not when last asked.
    fn wants(&self, location: GlobalFormId) -> bool {
        self.here.contains(&location) && !self.was.as_ref().is_some_and(|w| w.contains(&location))
    }
}

/// The people read for a cell: the actors, and the persist location of
/// each temporary one.
#[derive(Debug, Clone)]
pub struct People {
    pub read: CellAi,
    pub persisting: Vec<(GlobalFormId, GlobalFormId)>,
}

impl Census {
    /// Reads the packages of every persistent actor and of every one with
    /// a persist location: once, on a worker. Those placed dead are left
    /// where they lie.
    pub fn read(world: &World<'_>) -> Census {
        let mut census = Census::default();
        let mut refs = RefCache::default();
        for a in world.persistent_actors() {
            for cell in sent_to(world, &mut refs, &a) {
                census.cells.entry(cell).or_default().push(a.reference);
            }
        }
        for (a, location) in world.persist_location_actors() {
            for cell in sent_to(world, &mut refs, &a) {
                let list = census.persisting.entry(cell).or_default();
                list.push((a.reference, location));
            }
        }
        census
    }

    /// The persistent ones sent into `cell`, in FormID order.
    pub fn of(&self, cell: GlobalFormId) -> &[GlobalFormId] {
        self.cells.get(&cell).map_or(&[], Vec::as_slice)
    }

    /// Those with a persist location sent into `cell`, each with it, in
    /// FormID order.
    pub fn persisting(&self, cell: GlobalFormId) -> &[(GlobalFormId, GlobalFormId)] {
        self.persisting.get(&cell).map_or(&[], Vec::as_slice)
    }

    /// The cells listed.
    pub fn cells(&self) -> impl Iterator<Item = GlobalFormId> + '_ {
        let persisting = self.persisting.keys();
        self.cells
            .keys()
            .chain(persisting.filter(|c| !self.cells.contains_key(c)))
            .copied()
    }
}

/// The cells, not its own, a package of `a` sends it to.
fn sent_to(world: &World<'_>, refs: &mut RefCache, a: &PersistentActor) -> Vec<GlobalFormId> {
    let mut cells = Vec::new();
    if a.starts_dead || !Vec3::from(a.position).is_finite() {
        return cells;
    }
    let home = world.reference_home_cell(a.reference);
    let spec = ActorSpec {
        reference: a.reference,
        packages: refs.actor_packages(world, a.base, a.reference),
        feet: Vec3::from(a.position),
        yaw: 0.0,
        editor_cell: home,
        cell: home,
        capsule: PlayerConfig::default(),
        modes: Default::default(),
    };
    let places: Vec<Place> = (spec.packages.iter())
        .flat_map(|p| Places::of(world, refs, &spec, p).all().collect::<Vec<_>>())
        .collect();
    for place in places {
        if !place.at.is_finite() {
            continue;
        }
        let Some(cell) = cell_at(world, place.space, place.at) else {
            continue;
        };
        if Some(cell) != home && !cells.contains(&cell) {
            cells.push(cell);
        }
    }
    cells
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
        people: People,
        host: Option<&mut ScriptHost>,
        time: &GameTime,
    ) {
        let People { read, persisting } = people;
        self.keep_doors(read.doors);
        let Some(h) = host else {
            return;
        };
        let persisting: HashMap<_, _> = persisting.into_iter().collect();
        let mut listed = self.people.remove(&cell).unwrap_or_default();
        for a in read.actors {
            let id = a.spec.reference;
            let location = persisting.get(&id).copied();
            // (A read of before the player left it.)
            if location.is_some_and(|l| !self.locations.contains(&l)) {
                continue;
            }
            if !listed.contains(&id) {
                listed.push(id);
            }
            if self.take_in(world, &a, h, time, false)
                && let Some(l) = location
            {
                self.persisting.insert(id, l);
            }
        }
        self.people.insert(cell, listed);
        self.dirty = true;
    }

    /// Takes in `a`, read from elsewhere, unless known: where the runtime
    /// has him if it was told of him, else at the place of his package of
    /// now, in the AI's books only. With `watched`, one sent where the
    /// player looks, or disabled, is left at home instead: his turn
    /// offstage takes him there. Whether he was taken in.
    pub(super) fn take_in(
        &mut self,
        world: &World<'_>,
        a: &CellActor,
        h: &mut ScriptHost,
        time: &GameTime,
        watched: bool,
    ) -> bool {
        let id = a.spec.reference;
        if self.known.contains_key(&id)
            || self.driver.ai.actor(id).is_some()
            || self.driver.combat.summoner(id).is_some()
        {
            return false;
        }
        self.learn(a);
        self.dirty = true;
        let Some(rt) = h.runtime() else {
            return false;
        };
        self.sync_alias(world, rt, id);
        self.sync_scene(world, rt, id);
        let Some(space) = space_now(world, rt, id) else {
            return false;
        };
        let moved = rt.moved_actor(id).is_some()
            || rt
                .placement(id)
                .is_some_and(|p| Vec3::from(p.position).distance(a.spec.feet) > 1.0);
        // Dead where he was placed: he lies there, sent nowhere.
        if !moved && rt.is_dead(id) {
            self.forget_known(id);
            return false;
        }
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
                return true;
            }
            // Else where the runtime has it.
            let w = self.away_from_runtime(rt, id, space, time);
            h.set_away(id, w.out);
            self.away.insert(id, w);
            return true;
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
            Some((_, Some(place)))
                if watched
                    && (still(rt, id)
                        || (self.here == Some(place.space) && self.in_view(place.at))) =>
            {
                record
            }
            Some((package, Some(place))) => self.put_unseen(world, id, record, place, package),
            other => Away {
                package: other.map(|c| c.0),
                ..record
            },
        };
        self.away.insert(id, w);
        self.unseen.insert(id);
        true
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

    /// The player came to the cell he stands in: when his location
    /// changed, those of the shown `cells` who persist with where he now
    /// is are asked for, and those of where he left, never told of to the
    /// runtime, are forgotten.
    pub(super) fn follow_location(
        &mut self,
        world: &World<'_>,
        player: Vec3,
        cells: &[(GlobalFormId, CellKey)],
    ) {
        let cell = self.here.and_then(|s| cell_at(world, s, player));
        if cell == self.player_at {
            return;
        }
        self.player_at = cell;
        let here: Arc<[GlobalFormId]> = cell
            .map(|c| world.location_chain(c))
            .unwrap_or_default()
            .into();
        if here == self.locations {
            return;
        }
        let was = std::mem::replace(&mut self.locations, here);
        let left: Vec<GlobalFormId> = (self.persisting.iter())
            .filter(|(id, l)| !self.locations.contains(l) && !self.sent.followed.contains(id))
            .map(|(&id, _)| id)
            .collect();
        for id in left {
            if self.unseen.remove(&id) {
                self.away.remove(&id);
                self.forget_known(id);
            }
        }
        // Those shown already; a cell that comes now is asked about whole.
        let shown: Vec<GlobalFormId> = (self.active.keys())
            .filter(|c| cells.iter().any(|(n, _)| n == *c))
            .copied()
            .collect();
        for cell in shown {
            self.ask_people(cell, Some(was.clone()));
        }
    }

    pub(super) fn ask_people(&mut self, cell: GlobalFormId, was: Option<Arc<[GlobalFormId]>>) {
        *self.asked_people.entry(cell).or_default() += 1;
        let here = self.locations.clone();
        let at = Whereabouts {
            here,
            was,
            ..Whereabouts::default()
        };
        let _ = self.people_requests.send((cell, at));
    }

    /// `cell` is shown no longer: those only it listed, never told of to
    /// the runtime, are forgotten.
    pub(super) fn drop_people(&mut self, cell: GlobalFormId) {
        self.asked_people.remove(&cell);
        let Some(gone) = self.people.remove(&cell) else {
            return;
        };
        let kept: HashSet<GlobalFormId> = self.people.values().flatten().copied().collect();
        for id in gone {
            if !kept.contains(&id)
                && !self.sent.followed.contains(&id)
                && self.unseen.remove(&id)
            {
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

/// The work for the people of `cell`: its census, read for a player
/// `at` there, with the doors from where they are and go.
pub(super) fn read_people(
    world: &World<'_>,
    census: &Census,
    cell: GlobalFormId,
    at: &Whereabouts,
    capsule: PlayerConfig,
) -> Option<People> {
    if !at.named.is_empty() || !at.doors.is_empty() {
        return Some(People {
            read: CellAi::read_people(world, cell, &at.named, capsule),
            persisting: Vec::new(),
        });
    }
    let persisting: Vec<_> = (census.persisting(cell).iter())
        .filter(|(_, l)| at.wants(*l))
        .copied()
        .collect();
    // The persistent ones are asked for once, when the cell comes.
    let mut ids = match at.was {
        None => census.of(cell).to_vec(),
        Some(_) => Vec::new(),
    };
    ids.extend(persisting.iter().map(|p| p.0));
    (!ids.is_empty()).then(|| People {
        read: CellAi::read_people(world, cell, &ids, capsule),
        persisting,
    })
}

/// The spaces of `c`'s actors and of their places.
pub(super) fn spaces_of(world: &World<'_>, c: &CellAi) -> Vec<SpaceKey> {
    let mut out = Vec::new();
    out.extend(space_of_cell(world, c.cell));
    let places = c.actors.iter().flat_map(|a| {
        let own = a.places.iter().flat_map(Places::all).map(|p| p.space);
        a.home.into_iter().chain(own)
    });
    for s in places {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_wants_those_of_the_locations_the_player_came_into() {
        let id = |n| GlobalFormId(n);
        let (city, hold, house) = (id(1), id(2), id(3));
        let at = |here: &[GlobalFormId], was: Option<&[GlobalFormId]>| Whereabouts {
            here: here.into(),
            was: was.map(Into::into),
            ..Whereabouts::default()
        };
        // A cell that comes: all of where he is.
        let first = at(&[house, city, hold], None);
        assert!(first.wants(house) && first.wants(city) && first.wants(hold));
        assert!(!at(&[hold], None).wants(city));
        // Out of a house into the city: those of the city were read.
        let out = at(&[city, hold], Some(&[house, city, hold]));
        assert!(!out.wants(city) && !out.wants(house));
        // And in: the house's are new.
        let into = at(&[house, city, hold], Some(&[city, hold]));
        assert!(into.wants(house) && !into.wants(city));
    }
}
