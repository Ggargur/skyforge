//! Natives the critter scripts need to appear:
//! `Game.FindRandomReferenceOfAnyTypeInList` (the plant a moth sits on) and
//! `ObjectReference.SetScale`.
//!
//! The search covers the placed references of the cells around the point in
//! the player's space (the function names no space), by where they are now
//! (CK wiki "FindRandomReferenceOfAnyTypeInList - Game": a random one within
//! the radius, none if none was found). TODO(unverified): the original's
//! way of choosing, and references made at play, which are not searched.
//!
//! `SetScale` is kept for references made in game only, and shows when the
//! reference is next shown. TODO(unverified): placed ones.

use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};
use sky_records::RecordView;
use sky_records::world::Refr;
use sky_world::CellSpace;

use crate::conditions::CREATED_PLUGIN;
use crate::natives::{float, form_arg, lock, this_ref};
use crate::runtime::Runtime;
use crate::state::State;

/// Cells whose reference bases are kept; the map starts over past it.
const CELLS_KEPT: usize = 128;
/// The widest search, game units. The port's bound.
const MAX_RADIUS: f32 = 8192.0;
const CELL_SIZE: f32 = 4096.0;

/// The largest scale kept; the CK's reference scale field goes no further.
/// TODO(unverified): what the original does past it.
pub const MAX_SCALE: f32 = 10.0;

/// A cell's placed objects with their bases.
pub(crate) type CellBases = Arc<Vec<(GlobalFormId, GlobalFormId)>>;

impl State {
    fn cell_bases(&mut self, cell: GlobalFormId) -> CellBases {
        if let Some(c) = self.cell_bases.get(&cell) {
            return c.clone();
        }
        let world = self.world.clone();
        let order = world.load_order();
        let list = (world.cell_refs(cell).unwrap_or_default().into_iter())
            .filter_map(|id| {
                let base = world.with_record(id, |info, body| {
                    if info.signature.0 != *b"REFR" {
                        return None;
                    }
                    let r = Refr::decode(body, false).ok()?.0;
                    r.base?.resolve(order, info.plugin).ok()
                })?;
                Some((base.ok()??, id))
            })
            .collect();
        if self.cell_bases.len() >= CELLS_KEPT {
            self.cell_bases.clear();
        }
        let list: CellBases = Arc::new(list);
        self.cell_bases.insert(cell, list.clone());
        list
    }

    /// The enabled placed references of one of `bases` within `radius` of
    /// `at`.
    fn refs_near(
        &mut self,
        bases: &[GlobalFormId],
        at: [f32; 3],
        radius: f32,
    ) -> Vec<GlobalFormId> {
        let sound = at.iter().all(|v| v.is_finite() && v.abs() < 1e7) && radius > 0.0;
        let player = self.player;
        let Some(here) = (self.reference(player)).and_then(|r| r.cell) else {
            return Vec::new();
        };
        if !sound {
            return Vec::new();
        }
        let radius = radius.min(MAX_RADIUS);
        let cells = match self.world.cell_space(here) {
            Some(CellSpace::Exterior { world, .. }) => {
                let (x0, y0) = sky_world::grid_of(at[0] - radius, at[1] - radius);
                let (x1, y1) = sky_world::grid_of(at[0] + radius, at[1] + radius);
                let span = (2.0 * radius / CELL_SIZE) as i32 + 1;
                (x0..=x1.min(x0 + span))
                    .flat_map(|x| (y0..=y1.min(y0 + span)).map(move |y| (x, y)))
                    .filter_map(|(x, y)| self.world.exterior_id(world, x, y))
                    .collect()
            }
            _ => vec![here],
        };
        let mut found = Vec::new();
        for cell in cells {
            for &(base, id) in self.cell_bases(cell).iter() {
                if !bases.contains(&base) || self.is_disabled(id) {
                    continue;
                }
                let near = self.reference(id).is_some_and(|r| {
                    let d: f32 = (0..3).map(|i| (r.position[i] - at[i]).powi(2)).sum();
                    d <= radius * radius
                });
                if near {
                    found.push(id);
                }
            }
        }
        found
    }
}

pub(crate) fn find_random_of_any(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let Some(bases) = form_arg(c, 0).and_then(|l| st.form_list(l)) else {
        return Ok(Value::None);
    };
    let at = [float(c, 1, 0.0), float(c, 2, 0.0), float(c, 3, 0.0)];
    let found = st.refs_near(&bases, at, float(c, 4, 0.0));
    if found.is_empty() {
        return Ok(Value::None);
    }
    let i = st.next_random() % found.len() as u64;
    Ok(st.form_value(found[i as usize]))
}

/// A scale a save may hold.
pub fn check_scale(scale: f32) -> bool {
    scale > 0.0 && scale <= MAX_SCALE
}

pub(crate) fn set_scale(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let scale = float(c, 0, 1.0);
    if id.plugin_index() == CREATED_PLUGIN
        && check_scale(scale)
        && (st.scales.len() < crate::MAX_DELETING || st.scales.contains_key(&id))
    {
        st.scales.insert(id, scale);
        st.note_changed(id);
    }
    Ok(Value::None)
}

impl Runtime {
    /// The scale `SetScale` gave the reference `id`, 1 without one.
    pub fn scale_of(&self, id: GlobalFormId) -> f32 {
        lock(&self.shared).scales.get(&id).copied().unwrap_or(1.0)
    }
}
