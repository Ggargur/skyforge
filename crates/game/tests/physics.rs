//! Movement values and collision layers read from a synthetic plugin.

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::physics::{character_layers, game_setting_f32, movement};
use sky_physics::Movement;
use sky_world::testutil::world_of;

fn coll(id: u32, edid: &str, index: u32, collides: &[u32]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"BNAM", &index.to_le_bytes()));
    if !collides.is_empty() {
        let d: Vec<u8> = collides.iter().flat_map(|c| c.to_le_bytes()).collect();
        b.extend(sub(b"CNAM", &d));
    }
    record(b"COLL", 0, id, &b)
}

fn movt(id: u32, forward_walk: f32, forward_run: f32) -> Vec<u8> {
    let mut sped = Vec::new();
    for i in 0..11 {
        let v = match i {
            4 => forward_walk,
            5 => forward_run,
            _ => 1.0,
        };
        sped.extend(v.to_le_bytes());
    }
    let mut b = sub(b"EDID", &zstr("MT"));
    b.extend(sub(b"SPED", &sped));
    record(b"MOVT", 0, id, &b)
}

fn gmst(id: u32, edid: &str, v: f32) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"DATA", &v.to_le_bytes()));
    record(b"GMST", 0, id, &b)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 6, &[], None);
    let mut c = coll(0x900, "L_CHARCONTROLLER", 30, &[0x901, 0x902]);
    c.extend(coll(0x901, "L_STATIC", 1, &[]));
    c.extend(coll(0x902, "L_TERRAIN", 13, &[]));
    c.extend(coll(0x903, "L_TRIGGER", 12, &[]));
    f.extend(group(*b"COLL", 0, &c));
    let mut m = movt(0x0003_580D, 90.0, 400.0);
    m.extend(movt(0x0003_4D9C, 550.0, 560.0));
    f.extend(group(*b"MOVT", 0, &m));
    f.extend(group(
        *b"GMST",
        0,
        &[
            gmst(0x800, "fOther", 1.0),
            gmst(0x801, "fJumpHeightMin", 80.0),
        ]
        .concat(),
    ));
    f
}

#[test]
fn reads_the_character_controller_row() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let m = character_layers(&w).unwrap();
    assert!(m.contains(1) && m.contains(13));
    assert!(!m.contains(12) && !m.contains(30));
}

#[test]
fn reads_speeds_and_jump_height() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    assert_eq!(game_setting_f32(&w, "fJumpHeightMin"), Some(80.0));
    assert_eq!(
        movement(&w),
        Movement {
            walk: 90.0,
            run: 400.0,
            sprint: 560.0,
            jump_height: 80.0
        }
    );
}

#[test]
fn falls_back_to_vanilla_values() {
    let f = tes4(1, 0, &[], None);
    let w = world_of(vec![("Skyrim.esm", f)]).unwrap();
    assert!(character_layers(&w).is_none());
    assert_eq!(movement(&w), Movement::default());
}
