//! Game settings (`GMST`): the float ones, read by name.
//!
//! The settings are scanned once per call, so callers read the names
//! they need together and keep the values.

use crate::World;

/// The float settings `names` (editor ids, case-insensitive), in order;
/// None for a name the load order does not set.
pub fn float_settings(world: &World<'_>, names: &[&str]) -> Vec<Option<f32>> {
    let mut out = vec![None; names.len()];
    for id in world.ids_with_signature(*b"GMST") {
        let Some(Ok(rec)) = world.record(id) else {
            continue;
        };
        let Ok(subs) = rec.subrecords() else {
            continue;
        };
        let mut at = None;
        let mut data = None;
        for s in subs.flatten() {
            match &s.signature.0 {
                b"EDID" => {
                    let edid = s.data.split(|&c| c == 0).next().unwrap_or_default();
                    at = names
                        .iter()
                        .position(|n| n.as_bytes().eq_ignore_ascii_case(edid));
                }
                b"DATA" => data = s.data.get(..4).and_then(|b| <[u8; 4]>::try_from(b).ok()),
                _ => {}
            }
        }
        if let (Some(i), Some(d)) = (at, data) {
            out[i] = Some(f32::from_le_bytes(d));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use sky_esp::testutil::{group, record, sub, tes4, zstr};

    use super::*;
    use crate::testutil::world_of;

    fn gmst(id: u32, name: &str, v: f32) -> Vec<u8> {
        let mut body = sub(b"EDID", &zstr(name));
        body.extend(sub(b"DATA", &v.to_le_bytes()));
        record(b"GMST", 0, id, &body)
    }

    #[test]
    fn reads_float_settings_by_name() {
        let mut f = tes4(1, 2, &[], None);
        let mut g = gmst(0x800, "fBlockMax", 0.7);
        g.extend(gmst(0x801, "fBleedoutDefault", 0.15));
        f.extend(group(*b"GMST", 0, &g));
        let world = world_of(vec![("Test.esm", f)]).expect("world");
        assert_eq!(
            float_settings(&world, &["fbleedoutdefault", "fBlockMax", "fNone"]),
            [Some(0.15), Some(0.7), None]
        );
    }
}
