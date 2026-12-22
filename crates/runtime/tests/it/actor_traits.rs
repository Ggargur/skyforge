//! Who a templated actor is: the race and sex of the NPC its template
//! chain gives for "Use Traits", not the base's placeholders (#305).

use crate::common::{placed, world_of};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;

const PLACEHOLDER: u32 = 0x0100_0001;
const REAL: u32 = 0x0100_0002;
const LIST: u32 = 0x0100_0003;
const TEMPLATE: u32 = 0x0100_0004;
const LEVELED: u32 = 0x0100_0005;
const PLAIN: u32 = 0x0100_0006;
const LEVELED_REF: u32 = 0x0100_0007;
const PLAIN_REF: u32 = 0x0100_0008;
const CELL: u32 = 0x0100_0009;

fn npc(id: u32, female: bool, template: Option<u32>) -> Vec<u8> {
    // `ACBS`: the flags, then at 18 the template flags ("Use Traits").
    let mut acbs = [0u8; 24];
    acbs[0] = u8::from(female);
    acbs[18] = u8::from(template.is_some());
    let mut body = sub(b"ACBS", &acbs);
    body.extend(sub(b"RNAM", &PLACEHOLDER.to_le_bytes()));
    if id == TEMPLATE {
        body = sub(b"ACBS", &acbs);
        body.extend(sub(b"RNAM", &REAL.to_le_bytes()));
    }
    if let Some(t) = template {
        body.extend(sub(b"TPLT", &t.to_le_bytes()));
    }
    record(b"NPC_", 0, id, &body)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let mut races = record(b"RACE", 0, PLACEHOLDER, &sub(b"EDID", &zstr("FoxRace")));
    races.extend(record(b"RACE", 0, REAL, &sub(b"EDID", &zstr("TrollRace"))));
    f.extend(group(*b"RACE", 0, &races));
    let mut entry = [0u8; 12];
    entry[0] = 1;
    entry[4..8].copy_from_slice(&TEMPLATE.to_le_bytes());
    entry[8] = 1;
    let mut list = sub(b"LVLD", &[0]);
    list.extend(sub(b"LVLF", &[0]));
    list.extend(sub(b"LVLO", &entry));
    f.extend(group(*b"LVLN", 0, &record(b"LVLN", 0, LIST, &list)));
    let mut npcs = npc(TEMPLATE, true, None);
    npcs.extend(npc(LEVELED, false, Some(LIST)));
    npcs.extend(npc(PLAIN, false, None));
    f.extend(group(*b"NPC_", 0, &npcs));
    let refs = [
        placed(b"ACHR", LEVELED_REF, 0x400, LEVELED, [0.0; 3], None, None),
        placed(
            b"ACHR",
            PLAIN_REF,
            0x400,
            PLAIN,
            [50.0, 0.0, 0.0],
            None,
            None,
        ),
    ]
    .concat();
    let label = CELL.to_le_bytes();
    let mut contents = record(b"CELL", 0, CELL, &sub(b"EDID", &zstr("Den")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

#[test]
fn a_leveled_actor_has_the_race_of_its_template() {
    let world = world_of(vec![
        ("Test.esm", tes4(1, 0, &[], None)),
        ("Traits.esp", plugin()),
    ]);
    let rt = Runtime::new(world, MemorySource::default(), MemoryLog::default());
    let id = |f: u32| GlobalFormId::new(1, f & 0x00FF_FFFF);
    // Asked twice: the second answer is the kept one.
    for _ in 0..2 {
        assert_eq!(rt.actor_race(id(LEVELED_REF)), Some(id(REAL)));
        assert_eq!(rt.actor_race(id(PLAIN_REF)), Some(id(PLACEHOLDER)));
    }
}
