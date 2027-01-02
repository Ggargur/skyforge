//! What "find matching" takes of several, and the match conditions of a
//! specific reference.

use std::collections::BTreeSet;

use sky_esp::testutil::{group, record, sub, tes4, zstr};

use crate::common::*;

const BASE: u32 = 0x802;
const QUEST: u32 = 0xD00;
const REFS: [u32; 3] = [0xA01, 0xA02, 0xA03];

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let stat = record(b"STAT", 0, BASE, &sub(b"EDID", &zstr("Thing")));
    f.extend(group(*b"STAT", 0, &stat));
    // `GetIsID`.
    let is_thing = ctda(0, 1.0, 72, BASE, 0);
    // A specific reference whose condition fails (optional), then one of
    // three that match.
    let quest = [
        sub(b"EDID", &zstr("PickQuest")),
        sub(b"DNAM", &dnam(0)),
        sub(b"ALST", &u32s(0)),
        sub(b"ALID", &zstr("Forced")),
        sub(b"FNAM", &u32s(0x2)),
        sub(b"ALFR", &u32s(REFS[0])),
        ctda(0, 0.0, 72, BASE, 0),
        sub(b"ALED", &[]),
        sub(b"ALST", &u32s(1)),
        sub(b"ALID", &zstr("Any")),
        sub(b"FNAM", &u32s(0)),
        is_thing,
        sub(b"ALED", &[]),
    ]
    .concat();
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &quest)));
    let refs: Vec<u8> = REFS
        .iter()
        .flat_map(|&r| placed(b"REFR", r, 0x400, BASE, [0.0; 3], None, None))
        .collect();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &sub(b"EDID", &zstr("Cell")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

#[test]
fn find_matching_takes_any_of_those_that_match() {
    let (mut rt, _log) = runtime_over(world_of(vec![("Pick.esm", plugin())]));
    let mut taken = BTreeSet::new();
    for _ in 0..40 {
        assert!(rt.start_quest(gid(QUEST)));
        assert_eq!(rt.alias_ref(gid(QUEST), 0), None, "its condition fails");
        taken.extend(rt.alias_ref(gid(QUEST), 1));
        rt.stop_quest(gid(QUEST));
        rt.run_ops(1_000);
    }
    assert_eq!(taken, REFS.iter().map(|&r| gid(r)).collect());
}
