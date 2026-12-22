//! Which cell a reference is placed in, and what kind of cell that is.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use sky_loadorder::GlobalFormId;

use crate::Result;
use crate::index::{IdMap, World};

/// Where a cell is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellSpace {
    /// An interior cell.
    Interior,
    /// A cell of worldspace `world`: an exterior grid cell, or (`grid`
    /// None) the worldspace's persistent cell, whose references belong to
    /// the grid cell their position falls in.
    Exterior {
        world: GlobalFormId,
        grid: Option<(i32, i32)>,
    },
}

/// Child-group byte ranges `(start, end, cell)` of one plugin, sorted.
type PluginSpans = Vec<(u32, u32, GlobalFormId)>;

/// The load doors of a space, each with the door it leads to.
type Doors = Arc<Vec<(GlobalFormId, GlobalFormId)>>;

/// Lookup tables built on first use.
#[derive(Debug, Default)]
pub(crate) struct Lookups {
    spans: OnceLock<Vec<PluginSpans>>,
    spaces: OnceLock<IdMap<CellSpace>>,
    /// Each space's load doors, as read ([`World::door_ways`]).
    pub(crate) doors: Mutex<HashMap<GlobalFormId, Doors>>,
}

/// Record header flag of a deleted record.
const DELETED: u32 = 0x20;

impl World<'_> {
    /// Builds the tables behind [`World::reference_cell`] and
    /// [`World::cell_space`] now (they are otherwise built on first use;
    /// call this on a worker so the frame never pays for it).
    pub fn prepare_lookups(&self) {
        self.child_spans();
        self.spaces();
    }

    fn deleted(&self, id: GlobalFormId) -> bool {
        self.record(id)
            .and_then(Result::ok)
            .is_none_or(|r| r.flags() & DELETED != 0)
    }

    fn child_spans(&self) -> &[PluginSpans] {
        self.lookups.spans.get_or_init(|| {
            let mut out: Vec<PluginSpans> = vec![Vec::new(); self.plugins.len()];
            for (&cell, groups) in &self.children {
                for g in groups {
                    let Ok(group) = self.group_at(g.loc) else {
                        continue;
                    };
                    if let Some(v) = out.get_mut(g.loc.plugin as usize) {
                        let end = g.loc.offset.saturating_add(group.header.group_size);
                        v.push((g.loc.offset, end, cell));
                    }
                }
            }
            for v in &mut out {
                v.sort_unstable();
            }
            out
        })
    }

    /// The cell whose child group holds the winning record of reference
    /// `id` (so a reference a later plugin moved is in its new cell).
    /// `None` for a form that is not a placed reference in a cell, or a
    /// deleted one. The
    /// table behind it is built on the first call (one header read per
    /// cell child group).
    pub fn reference_cell(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        let loc = *self.records.get(&id)?;
        if self.deleted(id) {
            return None;
        }
        let spans = self.child_spans().get(loc.plugin as usize)?;
        let i = spans.partition_point(|&(s, _, _)| s <= loc.offset);
        let &(start, end, cell) = spans.get(i.checked_sub(1)?)?;
        (start..end).contains(&loc.offset).then_some(cell)
    }

    /// The cell `id` stands in by its record: [`World::reference_cell`],
    /// except that a reference of a worldspace's persistent cell stands
    /// in the grid cell its (winning) position falls in, when a plugin
    /// defines that cell. Cell resets and encounter zones follow it
    /// (TODO(unverified): the original's rule for where a persistent
    /// reference belongs for these).
    pub fn reference_home_cell(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        let cell = self.reference_cell(id)?;
        let Some(CellSpace::Exterior { world, grid: None }) = self.cell_space(cell) else {
            return Some(cell);
        };
        let at = self
            .with_record(id, |_, body| {
                crate::scene::decode_placed(body)
                    .ok()
                    .and_then(|p| p.placement)
                    .map(|p| crate::exterior::grid_of(p.position[0], p.position[1]))
            })
            .and_then(Result::ok)
            .flatten();
        Some(
            at.and_then(|(x, y)| self.exterior_id(world, x, y))
                .unwrap_or(cell),
        )
    }

    /// The references that stand in `cell`: [`World::cell_refs`], and for
    /// a grid cell of a worldspace the persistent references of its
    /// persistent cell that stand in it (they load with it).
    pub fn cell_residents(&self, cell: GlobalFormId) -> Vec<GlobalFormId> {
        let mut refs = self.cell_refs(cell).unwrap_or_default();
        if let Some(CellSpace::Exterior {
            world,
            grid: Some(g),
        }) = self.cell_space(cell)
            && let Some(standing) = self.persistent_built(world).by_grid.get(&g)
        {
            let own: std::collections::HashSet<GlobalFormId> = refs.iter().copied().collect();
            refs.extend(standing.iter().copied().filter(|r| !own.contains(r)));
        }
        refs
    }

    /// The persistent cell(s) of worldspace `world` (its load doors and
    /// other persistent references live there); empty for an unknown
    /// worldspace.
    pub fn persistent_cells(&self, world: GlobalFormId) -> Vec<GlobalFormId> {
        self.persistent
            .get(&world)
            .map(|p| p.cells.clone())
            .unwrap_or_default()
    }

    /// Whether `cell` is an interior or a cell of a worldspace. `None`
    /// when no plugin defines a `CELL` with that id, or it is deleted.
    pub fn cell_space(&self, cell: GlobalFormId) -> Option<CellSpace> {
        if self.deleted(cell) {
            return None;
        }
        if let Some(s) = self.spaces().get(&cell) {
            return Some(*s);
        }
        let rec = self.record(cell)?.ok()?;
        (rec.signature().0 == *b"CELL").then_some(CellSpace::Interior)
    }

    fn spaces(&self) -> &IdMap<CellSpace> {
        self.lookups.spaces.get_or_init(|| {
            let mut m: IdMap<CellSpace> = IdMap::default();
            for (&(world, x, y), &c) in &self.exteriors {
                m.insert(
                    c,
                    CellSpace::Exterior {
                        world,
                        grid: Some((x, y)),
                    },
                );
            }
            for (&world, p) in &self.persistent {
                for &c in &p.cells {
                    m.insert(c, CellSpace::Exterior { world, grid: None });
                }
            }
            m
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DoorLink;
    use crate::testutil::*;

    fn link(door: u32, at: ([f32; 3], [f32; 3])) -> DoorLink {
        DoorLink {
            door: gid(door),
            position: at.0,
            rotation: at.1,
        }
    }

    #[test]
    fn references_are_found_in_their_cell() {
        let w = doors_world().expect("world");
        assert_eq!(w.reference_cell(gid(INN_FRONT_DOOR)), Some(gid(INN)));
        assert_eq!(w.reference_cell(gid(INNKEEPER)), Some(gid(INN)));
        assert_eq!(w.reference_cell(gid(CELLAR_DOOR)), Some(gid(CELLAR)));
        assert_eq!(w.reference_cell(gid(TOWN_INN_DOOR)), Some(gid(TOWN_CELL)));
        assert_eq!(w.reference_cell(gid(TOWN_GATE)), Some(gid(TOWN_PERSISTENT)));
        // Base objects and cells are not placed in a cell.
        assert_eq!(w.reference_cell(gid(LOAD_DOOR_BASE)), None);
        assert_eq!(w.reference_cell(gid(INN)), None);
        assert_eq!(w.reference_cell(gid(0xFFF)), None);
    }

    #[test]
    fn cells_are_interiors_or_belong_to_a_worldspace() {
        let w = doors_world().expect("world");
        assert_eq!(w.cell_space(gid(INN)), Some(CellSpace::Interior));
        assert_eq!(w.cell_space(gid(CELLAR)), Some(CellSpace::Interior));
        assert_eq!(
            w.cell_space(gid(TOWN_CELL)),
            Some(CellSpace::Exterior {
                world: gid(TOWN),
                grid: Some(TOWN_GRID)
            })
        );
        assert_eq!(
            w.cell_space(gid(TOWN_PERSISTENT)),
            Some(CellSpace::Exterior {
                world: gid(TOWN),
                grid: None
            })
        );
        assert_eq!(w.cell_space(gid(INN_WALL)), None, "a reference is no cell");
        assert_eq!(w.cell_space(gid(0xFFF)), None);
    }

    #[test]
    fn interiors_assemble_by_id_with_their_door_links() {
        let w = doors_world().expect("world");
        let by_id = w.interior_cell(gid(INN)).expect("inn");
        let by_name = w.interior("inn").expect("inn");
        assert_eq!(by_id.edid, "Inn");
        assert_eq!(by_id.instances.len(), by_name.instances.len());
        let door = |id: u32| {
            by_id
                .instances
                .iter()
                .find(|i| i.reference == gid(id))
                .expect("door")
        };
        assert_eq!(
            door(INN_FRONT_DOOR).teleport,
            Some(link(TOWN_INN_DOOR, TOWN_ARRIVAL))
        );
        assert_eq!(
            door(INN_CELLAR_DOOR).teleport,
            Some(link(CELLAR_DOOR, CELLAR_ARRIVAL))
        );
        assert_eq!(door(INN_SWING_DOOR).teleport, None);
        assert!(w.interior_cell(gid(TOWN_INN_DOOR)).is_err());
        assert!(w.interior_cell(gid(0xFFF)).is_err());
    }

    #[test]
    fn exterior_doors_carry_their_link() {
        let w = doors_world().expect("world");
        let c = w
            .exterior(gid(TOWN), TOWN_GRID.0, TOWN_GRID.1)
            .expect("assemble")
            .expect("cell");
        let d = c
            .scene
            .instances
            .iter()
            .find(|i| i.reference == gid(TOWN_INN_DOOR))
            .expect("door");
        assert_eq!(d.teleport, Some(link(INN_FRONT_DOOR, INN_ARRIVAL)));
    }

    #[test]
    fn deleted_references_and_cells_are_nowhere() {
        let w = doors_world().expect("world");
        assert_eq!(w.reference_cell(gid(GHOST_DOOR)), None);
        assert_eq!(w.cell_space(gid(GONE_CELL)), None);
        // A live reference in a deleted cell still names its cell, which
        // is nowhere.
        assert_eq!(w.reference_cell(gid(GONE_DOOR)), Some(gid(GONE_CELL)));
    }

    #[test]
    fn a_malformed_exterior_cell_fails_to_assemble() {
        let w = doors_world().expect("world");
        assert!(w.exterior(gid(TOWN), BROKEN_GRID.0, BROKEN_GRID.1).is_err());
    }

    #[test]
    fn lookups_can_be_prepared_ahead() {
        let w = doors_world().expect("world");
        w.prepare_lookups();
        assert_eq!(w.reference_cell(gid(INN_FRONT_DOOR)), Some(gid(INN)));
    }
}
