//! Activate parents (`XAPR`, `XAPD`): activating a reference activates
//! the references that name it as their parent, which is how a lever
//! opens its gate.
//!
//! After the Creation Kit wiki's "Reference" page, Activate Parents tab (read
//! as an excerpt of a web search): activating any parent activates the
//! child, the parent being the activator; a delay is in seconds; "Parent
//! Activate Only" keeps the player and other direct activators off, but
//! not scripts.
//!
//! Not done: a child with a delay is left alone (TODO, issue #478: the
//! wait has to be saved), and so is one placed in another cell than its
//! parent.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_records::{RecordView, Refr};
use sky_world::World;

/// The children of each parent placed in one cell.
type Children = HashMap<GlobalFormId, Vec<GlobalFormId>>;
/// Read from the records as first asked for; nothing of a game is in it.
pub(crate) type Cells = HashMap<GlobalFormId, Arc<Children>>;

/// The parents `id` waits for (with their delays) and whether only they
/// activate it.
fn read(world: &World<'_>, id: GlobalFormId) -> Option<(Vec<(GlobalFormId, f32)>, bool)> {
    world
        .with_record(id, |info, body| {
            let r = Refr::decode(body, false).ok()?.0;
            let order = world.load_order();
            let parents = (r.activate_parents.iter())
                .filter_map(|&(f, delay)| Some((f.resolve(order, info.plugin).ok()?, delay)))
                .collect();
            (info.signature.0 == *b"REFR").then_some((parents, r.parent_activate_only))
        })?
        .ok()?
}

/// Whether only its activate parents (and scripts) activate `id`. Not so
/// while none of its parents is one followed here: it would have no way
/// left to be activated.
pub(crate) fn parent_only(world: &World<'_>, id: GlobalFormId) -> bool {
    let cell = world.reference_cell(id);
    read(world, id).is_some_and(|(parents, only)| {
        only && (parents.iter())
            .any(|&(p, delay)| delay <= 0.0 && world.reference_cell(p) == cell)
    })
}

/// What activating `parent` activates with no delay, and their own
/// children in turn: each once, as (child, its parent), nearest first.
pub(crate) fn children(
    cells: &mut Cells,
    world: &World<'_>,
    parent: GlobalFormId,
) -> Vec<(GlobalFormId, GlobalFormId)> {
    let mut out = Vec::new();
    let Some(cell) = world.reference_cell(parent) else {
        return out;
    };
    let of = cells.entry(cell).or_insert_with(|| {
        let mut map = Children::new();
        for id in world.cell_refs(cell).unwrap_or_default() {
            for (p, delay) in read(world, id).map(|r| r.0).unwrap_or_default() {
                if delay <= 0.0 {
                    map.entry(p).or_default().push(id);
                }
            }
        }
        Arc::new(map)
    });
    let mut seen = HashSet::from([parent]);
    let mut next = VecDeque::from([parent]);
    while let Some(p) = next.pop_front() {
        for &child in of.get(&p).into_iter().flatten() {
            if seen.insert(child) {
                out.push((child, p));
                next.push_back(child);
            }
        }
    }
    out
}
