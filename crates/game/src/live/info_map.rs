//! Reading the navmesh info map (`NAVI`) for long walks
//! ([`sky_ai::infomap`]).

use std::collections::HashSet;

use glam::Vec3;
use sky_ai::infomap::InfoMap;
use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::navmesh::Navi;
use sky_world::World;

/// The one `NAVI` record of the masters (xEdit: every plugin that changes
/// navmeshes overrides it with its own entries).
const NAVI: GlobalFormId = GlobalFormId(0x0001_2FB4);

/// What the plugins' `NAVI` records say, a later plugin's entry for a
/// navmesh replacing an earlier one's. A record that does not decode adds
/// nothing.
pub fn read(world: &World<'_>) -> InfoMap {
    let mut map = InfoMap::default();
    let order = world.load_order();
    let _ = world.with_record_versions(NAVI, |info, body| {
        let Ok(navi) = Navi::decode(body, false) else {
            return;
        };
        let resolve = |raw: u32| order.resolve(info.plugin, raw).ok();
        for n in &navi.infos {
            let space = n.cell.cell.unwrap_or(n.cell.worldspace);
            let (Some(mesh), Some(space)) = (resolve(n.navmesh.raw()), resolve(space.raw())) else {
                continue;
            };
            // Sets: a list's length is the file's to say.
            let preferred: HashSet<_> = n.preferred_merges.iter().map(|f| f.raw()).collect();
            let (mut links, mut seen) = (Vec::new(), HashSet::new());
            for f in n.merged_to.iter().chain(&n.preferred_merges) {
                let road = preferred.contains(&f.raw());
                if let Some(other) = resolve(f.raw())
                    && seen.insert((other, road))
                {
                    links.push((other, road));
                }
            }
            map.insert(mesh, space, Vec3::from(n.position), links);
        }
    });
    map
}
