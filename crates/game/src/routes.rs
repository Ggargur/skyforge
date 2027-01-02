//! The door graph between spaces (interiors and worldspaces), for actors
//! going somewhere in another space: which load doors lead where
//! ([`SpaceGraph`]), the way from one space to another through them
//! ([`SpaceGraph::route`]) and how many doors each space is from a place
//! ([`SpaceGraph::depths`]).
//!
//! A space's doors are read from its references' `XTEL`
//! ([`read_space_doors`]): an interior's own references, a worldspace's
//! persistent ones (load doors are persistent references). A door read in
//! one space also gives the way back: its partner stands where it lets
//! out. So a space whose doors were never read is still reached and left
//! through the doors of the spaces around it, and one comes through to
//! where the far door's partner lets out (its own `XTEL`, read with it).
//! Two doors linked to each other are one way, however far in each lets
//! out: an automatic door lets out hundreds of units from the door it
//! pairs with (Helgen's cave mouth, about 700 units).
//!
//! Unverified: the original's low-process travel follows the navmesh
//! info map (`NAVI`) and its path costs; here a way is the fewest doors,
//! and a leg within a space is a straight line. When several doors lead to
//! the same space it takes the nearest one, but into the space of the goal
//! it counts the walk on the far side too ([`walk_by`], the rule for actors
//! on screen as well): Helgen's keep has two front doors into two halves of
//! one cell, and the nearer one can let out in the wrong half.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_records::{RecordView, Refr};
use sky_world::World;

use crate::ai::space_of_cell;
use crate::travel::SpaceKey;

/// Most doors a way goes through.
pub const MAX_HOPS: usize = 6;

/// A load door of a space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Door {
    /// Where it stands (for a door known from its partner: where the
    /// partner lets out, in front of it).
    pub at: Vec3,
    /// The space it leads to.
    pub to: SpaceKey,
    /// Where it lets out there.
    pub arrival: Vec3,
    /// This door, when known.
    pub reference: Option<GlobalFormId>,
    /// The door it is linked to (`XTEL`), when known.
    pub partner: Option<GlobalFormId>,
    /// Where the linked door lets out in this door's space, when it has a
    /// link back: where one coming through from the other side lands.
    pub back: Option<Vec3>,
}

/// One stretch of a way: within `space` from `from` to `to`; `door`: it
/// ends at a door into the next leg's space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leg {
    pub space: SpaceKey,
    pub from: Vec3,
    pub to: Vec3,
    pub door: bool,
}

/// How many doors each known space is from a place's space
/// ([`SpaceGraph::depths`]). Kept as a byte a space: a way is wanted for
/// a hundred places and more, each over hundreds of spaces, and a map of
/// its own for each took 10 to 15 ms of one frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Depths {
    index: Arc<HashMap<SpaceKey, u32>>,
    of: Vec<u8>,
}

/// [`Depths`]' byte for a space the search did not reach.
const FAR: u8 = u8::MAX;

impl Depths {
    /// The doors from `space`; None past [`MAX_HOPS`] or unknown.
    pub fn get(&self, space: SpaceKey) -> Option<u8> {
        let i = *self.index.get(&space)? as usize;
        self.of.get(i).copied().filter(|&d| d != FAR)
    }

    /// The spaces reached, with their depths.
    pub fn iter(&self) -> impl Iterator<Item = (SpaceKey, u8)> + '_ {
        self.index.keys().filter_map(|&s| Some((s, self.get(s)?)))
    }
}

impl<const N: usize> From<[(SpaceKey, u8); N]> for Depths {
    fn from(of: [(SpaceKey, u8); N]) -> Depths {
        Depths {
            index: Arc::new(of.iter().zip(0..).map(|(&(s, _), i)| (s, i)).collect()),
            of: of.iter().map(|&(_, d)| d).collect(),
        }
    }
}

/// The known load doors. See the module docs.
#[derive(Debug, Clone, Default)]
pub struct SpaceGraph {
    own: HashMap<SpaceKey, Vec<Door>>,
    /// Doors of other spaces into each space: (their space, door).
    into: HashMap<SpaceKey, Vec<(SpaceKey, Door)>>,
    /// The spaces one door from each (either way): what the searches
    /// walk (a worldspace has thousands of doors but few neighbours
    /// that differ), as indices into `index`.
    next: Vec<HashSet<u32>>,
    /// Every space a door leads from or to, numbered as it was met.
    index: Arc<HashMap<SpaceKey, u32>>,
    spaces: Vec<SpaceKey>,
    version: u64,
}

impl SpaceGraph {
    pub fn new() -> SpaceGraph {
        SpaceGraph::default()
    }

    /// Bumped whenever doors are added.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Whether `space`'s own doors were read.
    pub fn has(&self, space: SpaceKey) -> bool {
        self.own.contains_key(&space)
    }

    /// Spaces whose doors were read.
    pub fn len(&self) -> usize {
        self.own.len()
    }

    pub fn is_empty(&self) -> bool {
        self.own.is_empty()
    }

    /// Sets the doors read in `space` (once: later reads are the same).
    pub fn add(&mut self, space: SpaceKey, doors: Vec<Door>) {
        if self.own.contains_key(&space) {
            return;
        }
        for d in &doors {
            self.into.entry(d.to).or_default().push((space, *d));
            let (from, to) = (self.number(space), self.number(d.to));
            self.next[from as usize].insert(to);
            self.next[to as usize].insert(from);
        }
        self.own.insert(space, doors);
        self.version += 1;
    }

    fn number(&mut self, space: SpaceKey) -> u32 {
        if let Some(&i) = self.index.get(&space) {
            return i;
        }
        let i = self.spaces.len() as u32;
        // Cloned when depths still hold it: once a new space.
        Arc::make_mut(&mut self.index).insert(space, i);
        self.spaces.push(space);
        self.next.push(HashSet::new());
        i
    }

    /// The spaces one door from `space`.
    fn neighbours(&self, space: SpaceKey) -> impl Iterator<Item = SpaceKey> + '_ {
        let of = self.index.get(&space).map(|&i| &self.next[i as usize]);
        of.into_iter()
            .flatten()
            .map(|&i| self.spaces[i as usize])
    }

    /// The ways out of `space`: its own doors, and the partners of the
    /// doors leading into it.
    pub fn exits(&self, space: SpaceKey) -> Vec<Door> {
        self.exits_where(space, |_| true)
    }

    /// [`SpaceGraph::exits`] into `to` only.
    pub fn exits_to(&self, space: SpaceKey, to: SpaceKey) -> Vec<Door> {
        self.exits_where(space, |s| s == to)
    }

    fn exits_where(&self, space: SpaceKey, keep: impl Fn(SpaceKey) -> bool) -> Vec<Door> {
        let mut out: Vec<Door> = self
            .own
            .get(&space)
            .into_iter()
            .flatten()
            .filter(|d| keep(d.to))
            .copied()
            .collect();
        for (from, d) in self.into.get(&space).into_iter().flatten() {
            if !keep(*from) {
                continue;
            }
            // Known already from this side: the partner of one of its own
            // doors, or one that lets out by it. An automatic door lets
            // out far from the door it pairs with, and taken as a second
            // way it would put the walker inside the other's doorway.
            if out.iter().any(|o| {
                o.reference.is_some() && o.reference == d.partner
                    || o.to == *from && o.at.distance(d.arrival) < 256.0
            }) {
                continue;
            }
            out.push(Door {
                at: d.arrival,
                to: *from,
                // With no link back read, the far door's own spot.
                arrival: d.back.unwrap_or(d.at),
                reference: d.partner,
                partner: d.reference,
                back: Some(d.arrival),
            });
        }
        out
    }

    /// The fewest-doors way from `from` in `from_space` to `goal` in
    /// `to_space` (at most [`MAX_HOPS`] doors); None when the known doors
    /// do not join them.
    pub fn route(
        &self,
        from_space: SpaceKey,
        from: Vec3,
        to_space: SpaceKey,
        goal: Vec3,
    ) -> Option<Vec<Leg>> {
        let mut prev: HashMap<SpaceKey, SpaceKey> = HashMap::new();
        let mut seen = HashSet::from([from_space]);
        let mut queue = VecDeque::from([(from_space, 0usize)]);
        while let Some((s, hops)) = queue.pop_front() {
            if s == to_space || hops >= MAX_HOPS {
                continue;
            }
            for t in self.neighbours(s) {
                if seen.insert(t) {
                    prev.insert(t, s);
                    queue.push_back((t, hops + 1));
                }
            }
        }
        if from_space != to_space && !prev.contains_key(&to_space) {
            return None;
        }
        let mut chain = vec![to_space];
        let mut s = to_space;
        while s != from_space {
            s = *prev.get(&s)?;
            chain.push(s);
        }
        chain.reverse();
        let mut legs = Vec::with_capacity(chain.len());
        let mut at = from;
        for hop in chain.windows(2) {
            let (here, next) = (hop[0], hop[1]);
            let last = next == to_space;
            let on = last.then_some(goal);
            let cost = |d: &Door| walk_by(Some(at), d.at, d.arrival, on);
            let doors = self.exits_to(here, next).into_iter();
            let door = doors.min_by(|a, b| cost(a).total_cmp(&cost(b)))?;
            legs.push(Leg {
                space: here,
                from: at,
                to: door.at,
                door: true,
            });
            at = door.arrival;
        }
        legs.push(Leg {
            space: to_space,
            from: at,
            to: goal,
            door: false,
        });
        Some(legs)
    }

    /// How many doors each known space is from `target` (itself 0), up to
    /// [`MAX_HOPS`].
    pub fn depths(&self, target: SpaceKey) -> Depths {
        let Some(&start) = self.index.get(&target) else {
            // A place no known door touches: 0 doors from itself.
            return Depths::from([(target, 0)]);
        };
        let mut of = vec![FAR; self.spaces.len()];
        of[start as usize] = 0;
        let mut queue = VecDeque::from([start]);
        while let Some(s) = queue.pop_front() {
            let d = of[s as usize];
            if usize::from(d) >= MAX_HOPS {
                continue;
            }
            for &t in &self.next[s as usize] {
                if of[t as usize] == FAR {
                    of[t as usize] = d + 1;
                    queue.push_back(t);
                }
            }
        }
        Depths {
            index: self.index.clone(),
            of,
        }
    }
}

/// How far a way through a load door is, to pick among several: from
/// `from` to the `door`, and from its `arrival` to `goal`, both in straight
/// lines; a side with no point counts nothing.
pub fn walk_by(from: Option<Vec3>, door: Vec3, arrival: Vec3, goal: Option<Vec3>) -> f32 {
    from.map_or(0.0, |f| f.distance(door)) + goal.map_or(0.0, |g| arrival.distance(g))
}

/// The load doors placed in `space` (see the module docs), read from
/// their references only.
pub fn read_space_doors(world: &World<'_>, space: SpaceKey) -> Vec<Door> {
    let cells = match space {
        SpaceKey::Interior(c) => vec![c],
        SpaceKey::Exterior(ws) => world.persistent_cells(ws),
    };
    let mut out = Vec::new();
    for cell in cells {
        for id in world.cell_refs(cell).unwrap_or_default() {
            if let Some(d) = read_door(world, id) {
                out.push(d);
            }
        }
    }
    out
}

/// A load door's record: where it stands, the door it is linked to and
/// where it lets out there.
fn read_link(world: &World<'_>, id: GlobalFormId) -> Option<(Vec3, GlobalFormId, Vec3)> {
    world
        .with_record(id, |info, body| {
            if &info.signature.0 != b"REFR" {
                return None;
            }
            let p = Refr::decode(body, false).ok()?.0;
            let t = p.teleport?;
            let partner = world
                .load_order()
                .resolve(info.plugin, t.destination.raw())
                .ok()?;
            Some((
                Vec3::from(p.placement?.position),
                partner,
                Vec3::from(t.position),
            ))
        })?
        .ok()
        .flatten()
}

/// A reference that is a load door: where it stands and leads.
fn read_door(world: &World<'_>, id: GlobalFormId) -> Option<Door> {
    let (at, partner, arrival) = read_link(world, id)?;
    let to = space_of_cell(world, world.reference_cell(partner)?)?;
    let back = read_link(world, partner).filter(|l| l.1 == id).map(|l| l.2);
    Some(Door {
        at,
        to,
        arrival,
        reference: Some(id),
        partner: Some(partner),
        back,
    })
}

/// Reads the doors of the spaces around `places` into `graph` (on the
/// cell reader's worker): each place's space, the spaces its doors lead
/// to, and so on up to [`MAX_HOPS`] doors deep through interiors, and
/// through worldspaces only to the spaces a worldspace's doors lead to
/// (a worldspace's interiors are reached from it without reading them).
/// `budget` bounds the spaces read.
pub fn explore(
    world: &World<'_>,
    graph: &mut SpaceGraph,
    places: impl IntoIterator<Item = SpaceKey>,
    budget: usize,
) -> Vec<(SpaceKey, Vec<Door>)> {
    let mut read = Vec::new();
    let mut queue: VecDeque<(SpaceKey, usize)> = places.into_iter().map(|s| (s, 0)).collect();
    let mut seen: HashSet<SpaceKey> = queue.iter().map(|q| q.0).collect();
    while let Some((s, depth)) = queue.pop_front() {
        if read.len() >= budget {
            break;
        }
        if !graph.has(s) {
            let doors = read_space_doors(world, s);
            graph.add(s, doors.clone());
            read.push((s, doors));
        }
        if depth >= MAX_HOPS {
            continue;
        }
        let worldspace = matches!(s, SpaceKey::Exterior(_));
        for d in graph.exits(s) {
            // Through a worldspace, only on to other worldspaces.
            if worldspace && matches!(d.to, SpaceKey::Interior(_)) {
                continue;
            }
            if seen.insert(d.to) {
                queue.push_back((d.to, depth + 1));
            }
        }
    }
    read
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(n: u32) -> SpaceKey {
        SpaceKey::Interior(GlobalFormId::new(0, n))
    }
    fn ext(n: u32) -> SpaceKey {
        SpaceKey::Exterior(GlobalFormId::new(0, n))
    }
    fn door(at: f32, to: SpaceKey, arrival: f32) -> Door {
        Door {
            at: Vec3::new(at, 0.0, 0.0),
            to,
            arrival: Vec3::new(arrival, 0.0, 0.0),
            reference: None,
            partner: None,
            back: None,
        }
    }

    /// An inn (1) and a hall (2) in a town (worldspace 10), the town's
    /// gate to the wilds (worldspace 20) and a cave (3) in the wilds.
    fn graph() -> SpaceGraph {
        let mut g = SpaceGraph::new();
        g.add(int(1), vec![door(0.0, ext(10), 100.0)]);
        g.add(
            ext(10),
            vec![
                door(110.0, int(1), 10.0),
                door(500.0, int(2), 0.0),
                door(900.0, ext(20), 5000.0),
            ],
        );
        // The wilds and the hall were never read; the cave was.
        g.add(int(3), vec![door(0.0, ext(20), 7000.0)]);
        g
    }

    #[test]
    fn a_way_goes_through_the_fewest_doors_and_back() {
        let g = graph();
        // Inn to the cave: inn door, town gate, then the wilds to the
        // cave's door (known only from the cave's side).
        let legs = g
            .route(
                int(1),
                Vec3::new(50.0, 0.0, 0.0),
                int(3),
                Vec3::new(30.0, 0.0, 0.0),
            )
            .expect("a way");
        let spaces: Vec<SpaceKey> = legs.iter().map(|l| l.space).collect();
        assert_eq!(spaces, [int(1), ext(10), ext(20), int(3)]);
        assert_eq!(legs[0].to.x, 0.0);
        assert_eq!(legs[1].from.x, 100.0);
        assert_eq!(legs[1].to.x, 900.0);
        assert_eq!(legs[2].from.x, 5000.0);
        // The cave's door stands where its partner lets out.
        assert_eq!(legs[2].to.x, 7000.0);
        assert_eq!(legs[3].from.x, 0.0);
        assert_eq!(legs[3].to.x, 30.0);
        assert!(legs[..3].iter().all(|l| l.door) && !legs[3].door);
        // Back from the hall (never read) to the inn.
        let back = g
            .route(int(2), Vec3::ZERO, int(1), Vec3::ZERO)
            .expect("back");
        assert_eq!(
            back.iter().map(|l| l.space).collect::<Vec<_>>(),
            [int(2), ext(10), int(1)]
        );
        // Within one space: one leg.
        assert_eq!(
            g.route(ext(10), Vec3::ZERO, ext(10), Vec3::X)
                .map(|l| l.len()),
            Some(1)
        );
        // Not joined.
        assert!(g.route(int(1), Vec3::ZERO, int(99), Vec3::ZERO).is_none());
    }

    #[test]
    fn of_two_doors_into_the_goals_space_the_shorter_walk_is_taken() {
        let mut g = SpaceGraph::new();
        g.add(
            ext(10),
            vec![door(100.0, int(1), 3000.0), door(600.0, int(1), 0.0)],
        );
        let way = |goal: f32| {
            let goal = Vec3::new(goal, 0.0, 0.0);
            let legs = g.route(ext(10), Vec3::ZERO, int(1), goal).expect("a way");
            legs[0].to.x
        };
        // The farther door lets out by the goal.
        assert_eq!(way(100.0), 600.0);
        assert_eq!(way(2900.0), 100.0);
    }

    #[test]
    fn a_pair_of_doors_is_one_way_however_far_in_each_lets_out() {
        // As Helgen's cave mouth: each side's door lets out some 700
        // units in from the door of the other side.
        let id = |n| Some(GlobalFormId::new(0, n));
        let pair = |mut d: Door, own, other| {
            (d.reference, d.partner) = (id(own), id(other));
            d
        };
        let mut g = SpaceGraph::new();
        g.add(int(1), vec![pair(door(0.0, ext(10), 9300.0), 1, 2)]);
        g.add(ext(10), vec![pair(door(10_000.0, int(1), 700.0), 2, 1)]);
        let exits = g.exits(int(1));
        assert_eq!(exits.len(), 1, "{exits:?}");
        let goal = Vec3::new(9000.0, 0.0, 0.0);
        let legs = g
            .route(int(1), Vec3::new(600.0, 0.0, 0.0), ext(10), goal)
            .expect("a way");
        assert_eq!((legs[0].to.x, legs[1].from.x), (0.0, 9300.0));
        // With only the far side's doors read, one still lands where the
        // door's partner lets out, not at the far door.
        let mut far = SpaceGraph::new();
        let mut outer = pair(door(10_000.0, int(1), 700.0), 2, 1);
        outer.back = Some(Vec3::new(9300.0, 0.0, 0.0));
        far.add(ext(10), vec![outer]);
        let exits = far.exits(int(1));
        assert_eq!((exits[0].at.x, exits[0].arrival.x), (700.0, 9300.0));
    }

    #[test]
    fn depths_count_doors_from_the_place_through_worldspaces() {
        let d = graph().depths(int(3));
        assert_eq!(d.get(int(3)), Some(0));
        assert_eq!(d.get(ext(20)), Some(1));
        assert_eq!(d.get(ext(10)), Some(2));
        assert_eq!(d.get(int(1)), Some(3));
        assert_eq!(d.get(int(2)), Some(3));
        // A space no door touches is 0 doors from itself alone.
        let alone = graph().depths(int(999));
        assert_eq!(alone.get(int(999)), Some(0));
        assert_eq!(alone.get(int(3)), None);
    }
}
