//! The map markers of a worldspace: its persistent references with a
//! `XMRK` (not deleted ones), and its parents' where it shares their
//! coordinates (Whiterun's city shows Skyrim's markers).
//!
//! An index is built once per worldspace, from the same pass over the
//! persistent references the grid map takes, on the thread that loads the
//! space's first exterior cell; the frame thread reads it with
//! [`World::map_markers_ready`]. A marker stays at its record's position:
//! one a script moved (`MoveTo`, `SetPosition`) is still found and shown
//! there.
//!
//! "Use Map Data" ([`PARENT_USE_MAP`]) alone is not enough: many children
//! that have it are elsewhere (Blackreach, the Soul Cairn, Sovngarde,
//! Apocrypha). Their `WRLD` `ONAM` places them on the parent's world map
//! with a scale or offsets, which are not applied, so the parent's markers
//! are taken only where `ONAM` leaves coordinates as they are.
//! `DLC01Boneyard`, a place entered from the Soul Cairn, has an identity
//! `ONAM` too; it lacks the "Small World" flag every such vanilla child
//! that lies in Skyrim has, so that is asked for as well.
//!
//! TODO(unverified): that this is what the game does. `ONAM` with a scale
//! or offsets may be meant to carry the parent's markers over, transformed.
//! `DLC1DarkfallPassageWorld` passes both tests (its coordinates are those
//! of Darkfall Cave's surroundings), so the places above it can be found
//! from inside.

use std::collections::HashMap;
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_records::land::WRLD_SMALL_WORLD;
use sky_records::world::MapMarkerData;

use crate::exterior::PARENT_USE_MAP;
use crate::scene::decode_placed;
use crate::{World, Worldspace, grid_of};

/// Markers kept per worldspace (vanilla Skyrim has 347; mods add some
/// hundreds).
pub const MAX_MARKERS: usize = 8192;
/// The largest radius kept, game units.
pub const MAX_RADIUS: f32 = 100_000.0;
/// Parents followed.
const MAX_PARENTS: usize = 8;

/// The base of an interior's north marker.
const NORTH_MARKER: u32 = 0x3;

/// `ONAM` of a space whose coordinates are its parent's.
const SAME_COORDINATES: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

/// Whether `w` shows its parent's markers: `PNAM` has "Use Map Data",
/// `DATA` "Small World", and `ONAM` (if any) is [`SAME_COORDINATES`].
fn shares_markers(w: &Worldspace) -> bool {
    w.parent_flags & PARENT_USE_MAP != 0
        && w.flags & WRLD_SMALL_WORLD != 0
        && w.map_offset.is_none_or(|o| o == SAME_COORDINATES)
}

/// One map marker, as the records place it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapMarker {
    /// The `REFR`.
    pub id: GlobalFormId,
    /// `FNAM` bits.
    pub flags: u8,
    /// `TNAM` type.
    pub kind: u8,
    /// `XRDS`, clamped to [`MAX_RADIUS`].
    pub radius: Option<f32>,
    pub position: [f32; 3],
}

impl MapMarker {
    pub fn new(id: GlobalFormId, m: MapMarkerData, position: [f32; 3]) -> MapMarker {
        MapMarker {
            id,
            flags: m.flags,
            kind: m.kind,
            radius: m.radius.map(|r| r.min(MAX_RADIUS)),
            position,
        }
    }
}

/// The markers of a worldspace, by the grid cell they stand in.
#[derive(Debug, Default)]
pub struct MapMarkers {
    list: Vec<MapMarker>,
    grid: HashMap<(i32, i32), Vec<u32>>,
    max_radius: f32,
}

impl MapMarkers {
    /// Markers at a position that is not finite are dropped, as is what
    /// is past [`MAX_MARKERS`].
    pub fn new(markers: impl IntoIterator<Item = MapMarker>) -> MapMarkers {
        let mut out = MapMarkers::default();
        for m in markers {
            if out.list.len() >= MAX_MARKERS {
                break;
            }
            if !m.position.iter().all(|v| v.is_finite()) {
                continue;
            }
            let i = out.list.len() as u32;
            out.grid
                .entry(grid_of(m.position[0], m.position[1]))
                .or_default()
                .push(i);
            out.max_radius = out.max_radius.max(m.radius.unwrap_or(0.0));
            out.list.push(m);
        }
        out
    }

    pub fn all(&self) -> &[MapMarker] {
        &self.list
    }

    /// The largest `XRDS` of any marker.
    pub fn max_radius(&self) -> f32 {
        self.max_radius
    }

    /// The markers of the grid cells within `range` of `at` (x, y): all
    /// that are that near, and some a little farther.
    pub fn near(&self, at: [f32; 2], range: f32) -> impl Iterator<Item = &MapMarker> {
        let range = if range.is_finite() {
            range.clamp(0.0, MAX_RADIUS)
        } else {
            0.0
        };
        let (x0, y0) = grid_of(at[0] - range, at[1] - range);
        let (x1, y1) = grid_of(at[0] + range, at[1] + range);
        // A position far outside any world would walk many empty cells.
        let side = 2 * (MAX_RADIUS / crate::CELL_SIZE) as i32 + 2;
        let (x1, y1) = (
            x1.min(x0.saturating_add(side)),
            y1.min(y0.saturating_add(side)),
        );
        (x0..=x1)
            .flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
            .filter_map(|g| self.grid.get(&g))
            .flatten()
            .map(|&i| &self.list[i as usize])
    }
}

impl World<'_> {
    /// The worldspace whose world map `id` shows: its parent's (and so on
    /// up) while the two share their coordinates, as for the markers.
    pub fn map_worldspace(&self, id: GlobalFormId) -> crate::Result<Worldspace> {
        let mut ws = self.worldspace(id)?;
        for _ in 0..MAX_PARENTS {
            let Some(parent) = ws.parent.filter(|_| shares_markers(&ws)) else {
                break;
            };
            let Ok(p) = self.worldspace(parent) else {
                break;
            };
            ws = p;
        }
        Ok(ws)
    }

    /// The heading of the interior `cell`'s `NorthMarker` (the hardcoded
    /// static 0x3 of `Skyrim.esm`): radians clockwise from +Y, 0 without
    /// one. Reads the cell's references, so not for the frame thread.
    ///
    /// Vanilla: 333 of 759 interiors have one, none two. North is the
    /// marker's +Y: of 435 doors from those cells outdoors, the turn
    /// between the two sides of 342 agrees with it within 15°.
    pub fn cell_north(&self, cell: GlobalFormId) -> f32 {
        let mut refs = self.cell_refs(cell).unwrap_or_default().into_iter();
        refs.find_map(|id| {
                self.with_record(id, |_, body| {
                    let p = decode_placed(body).ok()?;
                    let turn = p.placement?.rotation[2];
                    (p.base?.raw() == NORTH_MARKER && turn.is_finite()).then_some(turn)
                })?
                .ok()?
            })
            .unwrap_or(0.0)
    }

    /// The map markers `world` shows: its own and, while the space
    /// `shares_markers`, its parents'. Built once per worldspace; this
    /// reads records, so not for the frame thread
    /// ([`World::map_markers_ready`]).
    pub fn map_markers(&self, world: GlobalFormId) -> Arc<MapMarkers> {
        let Some(p) = self.persistent.get(&world) else {
            return Arc::default();
        };
        Arc::clone(p.markers.get_or_init(|| {
            let mut all = self.persistent_built(world).markers.clone();
            let mut seen = vec![world];
            let mut up = self.worldspace(world).ok();
            for _ in 0..MAX_PARENTS {
                let Some(parent) = up
                    .as_ref()
                    .and_then(|w| w.parent.filter(|_| shares_markers(w)))
                else {
                    break;
                };
                if seen.contains(&parent) {
                    break;
                }
                seen.push(parent);
                all.extend_from_slice(&self.persistent_built(parent).markers);
                up = self.worldspace(parent).ok();
            }
            Arc::new(MapMarkers::new(all))
        }))
    }

    /// The index of [`World::map_markers`], if it is built.
    pub fn map_markers_ready(&self, world: GlobalFormId) -> Option<&Arc<MapMarkers>> {
        self.persistent.get(&world)?.markers.get()
    }
}

#[cfg(test)]
mod tests {
    use super::MapMarkers;
    use crate::marker_fixture::*;

    fn ids(m: &MapMarkers) -> Vec<u32> {
        let mut ids: Vec<u32> = m.all().iter().map(|m| m.id.local_id()).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn a_worldspace_lists_its_markers_with_their_data() {
        let w = marker_world().unwrap();
        assert!(w.map_markers_ready(gid(SKYRIM)).is_none());
        let m = w.map_markers(gid(SKYRIM));
        assert_eq!(ids(&m), [TOWN, CAVE, CITY, RUIN]);
        assert!(w.map_markers_ready(gid(SKYRIM)).is_some());
        let town = m.all().iter().find(|m| m.id == gid(TOWN)).unwrap();
        assert_eq!((town.flags, town.kind, town.radius), (1, 2, Some(1000.0)));
        assert_eq!(town.position, TOWN_AT);
        let cave = m.all().iter().find(|m| m.id == gid(CAVE)).unwrap();
        assert_eq!((cave.flags, cave.radius), (0, None));
        assert_eq!(m.max_radius(), 2000.0);
    }

    #[test]
    fn a_child_that_uses_map_data_shows_the_parents_markers_too() {
        let w = marker_world().unwrap();
        assert_eq!(
            ids(&w.map_markers(gid(CITY_WORLD))),
            [TOWN, CAVE, CITY, RUIN, INNER]
        );
        assert!(w.map_markers(gid(CAVE_WORLD)).all().is_empty());
    }

    #[test]
    fn a_child_elsewhere_does_not_show_the_parents_markers() {
        let w = marker_world().unwrap();
        for child in [OFFSET_WORLD, APART_WORLD] {
            assert!(w.map_markers(gid(child)).all().is_empty(), "{child:x}");
        }
    }

    #[test]
    fn a_marker_a_plugin_deletes_is_not_listed() {
        let w = marker_world_without_town().unwrap();
        assert_eq!(ids(&w.map_markers(gid(SKYRIM))), [CAVE, CITY, RUIN]);
    }

    #[test]
    fn loading_the_first_cell_of_a_space_builds_its_markers() {
        let w = marker_world().unwrap();
        w.exterior(gid(CITY_WORLD), 0, 0).unwrap().unwrap();
        assert!(w.map_markers_ready(gid(CITY_WORLD)).is_some());
    }

    #[test]
    fn near_finds_by_grid_cell_and_takes_any_position() {
        let w = marker_world().unwrap();
        let m = w.map_markers(gid(SKYRIM));
        let near: Vec<u32> = m
            .near([10_000.0, 10_000.0], 500.0)
            .map(|m| m.id.local_id())
            .collect();
        assert!(near.contains(&TOWN) && near.contains(&RUIN));
        assert!(!near.contains(&CITY) && !near.contains(&CAVE));
        assert_eq!(m.near([1e30, -1e30], f32::INFINITY).count(), 0);
        assert_eq!(m.near([f32::NAN, 0.0], 100.0).count(), 0);
    }
}
