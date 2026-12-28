//! The navmesh info map (`NAVI`) as a graph of navmeshes, for a walk that
//! goes beyond the loaded cells: which navmeshes lead where is known for
//! the whole world, so the walk heads for the way there and not only for
//! the nearest point to its goal.
//!
//! Each `NVMI` gives a navmesh's approximate place, the navmeshes it is
//! merged to and, among them, the preferred ones (xEdit's TES5
//! definitions; UESP "Skyrim Mod:Mod File Format/NAVI"). TODO(unverified):
//! that the original plans its long walks over these, and how it weighs
//! them: here the fewest units from place to place, a preferred merge
//! counting [`PREFERRED_COST`] of them.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use glam::Vec3;
use sky_loadorder::GlobalFormId;

use crate::navmesh::PREFERRED_COST;

#[derive(Debug, Clone)]
struct Node {
    /// The worldspace, or the interior cell.
    space: GlobalFormId,
    at: Vec3,
    /// The navmeshes merged to this one, and whether preferably.
    links: Vec<(GlobalFormId, bool)>,
}

/// The navmeshes of the world and what each leads to.
#[derive(Debug, Clone, Default)]
pub struct InfoMap {
    nodes: HashMap<GlobalFormId, Node>,
}

impl InfoMap {
    /// Adds what is known of `mesh`; a later plugin's replaces an earlier
    /// one's. One at no finite place is dropped.
    pub fn insert(
        &mut self,
        mesh: GlobalFormId,
        space: GlobalFormId,
        at: Vec3,
        links: Vec<(GlobalFormId, bool)>,
    ) {
        if at.is_finite() {
            self.nodes.insert(mesh, Node { space, at, links });
        } else {
            self.nodes.remove(&mesh);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The way from the navmesh `from` to the one of its space nearest
    /// `goal` among those it leads to: per navmesh on it, how far along it is and where the next
    /// one (at the end, the goal) lies.
    pub fn route(
        &self,
        from: GlobalFormId,
        goal: Vec3,
    ) -> Option<HashMap<GlobalFormId, (u32, Vec3)>> {
        let start = self.nodes.get(&from)?;
        let off = |n: &Node| n.at.distance_squared(goal);
        let (&target, last) = self
            .nodes
            .iter()
            .filter(|(_, n)| n.space == start.space)
            .min_by(|a, b| off(a.1).total_cmp(&off(b.1)).then(a.0.cmp(b.0)))?;
        let left = |at: Vec3| at.distance(last.at) * PREFERRED_COST;
        // Per navmesh: the least cost found and the one it came from.
        let mut best = HashMap::from([(from, (0.0f32, None))]);
        let mut open = BinaryHeap::from([Reverse((left(start.at).to_bits(), from))]);
        let mut done = std::collections::HashSet::new();
        // The nearest of those reached: when nothing leads to the target,
        // everything is searched and this is the nearest of the group.
        let (mut end, mut nearest) = (from, off(start));
        while let Some(Reverse((_, id))) = open.pop() {
            if !done.insert(id) {
                continue;
            }
            let (Some(node), Some(&(cost, _))) = (self.nodes.get(&id), best.get(&id)) else {
                continue;
            };
            if off(node) < nearest {
                (end, nearest) = (id, off(node));
            }
            if id == target {
                end = id;
                break;
            }
            for &(next, preferred) in &node.links {
                let Some(n) = self.nodes.get(&next) else {
                    continue;
                };
                let weight = if preferred { PREFERRED_COST } else { 1.0 };
                let through = cost + node.at.distance(n.at) * weight;
                if best.get(&next).is_none_or(|&(c, _)| through < c) {
                    best.insert(next, (through, Some(id)));
                    open.push(Reverse(((through + left(n.at)).to_bits(), next)));
                }
            }
        }
        best.get(&end)?;
        let mut chain = vec![end];
        // Bounded: costs from place to place could repeat only at nought.
        while let Some(&(_, Some(prev))) = chain.last().and_then(|id| best.get(id))
            && chain.len() <= best.len()
        {
            chain.push(prev);
        }
        chain.reverse();
        let ahead = chain
            .iter()
            .skip(1)
            .map(|id| self.nodes.get(id).map(|n| n.at));
        let ahead = ahead.chain(std::iter::once(Some(goal)));
        chain
            .iter()
            .zip(ahead)
            .enumerate()
            .map(|(i, (&id, next))| Some((id, (u32::try_from(i).ok()?, next?))))
            .collect()
    }
}
