//! Movement values and collision layers read from a synthetic plugin.

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::physics::{character_layers, collision_layers, game_setting_f32, movement};
use sky_physics::{LayerMask, Layers, Movement, Speeds};
use sky_world::testutil::world_of;

/// A `COLL` record; `flags` is its `GNAM` (bit 0: trigger volume).
fn coll(id: u32, edid: &str, index: u32, collides: &[u32], flags: Option<u32>) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"BNAM", &index.to_le_bytes()));
    if let Some(f) = flags {
        b.extend(sub(b"GNAM", &f.to_le_bytes()));
    }
    if !collides.is_empty() {
        let d: Vec<u8> = collides.iter().flat_map(|c| c.to_le_bytes()).collect();
        b.extend(sub(b"CNAM", &d));
    }
    record(b"COLL", 0, id, &b)
}

/// A `MOVT` whose `SPED` starts with `speeds`: left walk and run, right
/// walk and run, forward walk and run, back walk and run.
fn movt(id: u32, speeds: [f32; 8]) -> Vec<u8> {
    let mut sped = Vec::new();
    for v in speeds.into_iter().chain([3.0, 3.0, 3.0]) {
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
    let mut c = coll(0x900, "L_CHARCONTROLLER", 30, &[0x901, 0x902, 0x903], None);
    c.extend(coll(0x901, "L_STATIC", 1, &[], Some(0)));
    c.extend(coll(0x902, "L_TERRAIN", 13, &[], Some(0)));
    c.extend(coll(0x903, "L_TRIGGER", 12, &[], Some(1)));
    // A trigger layer the character does not collide with.
    c.extend(coll(0x904, "L_ACTORZONE", 22, &[], Some(1)));
    f.extend(group(*b"COLL", 0, &c));
    let mut m = movt(
        0x0003_580D,
        [10.0, 20.0, 11.0, 21.0, 90.0, 400.0, 50.0, 200.0],
    );
    // The sprinting type has no sideways speeds.
    m.extend(movt(
        0x0003_4D9C,
        [0.0, 0.0, 0.0, 0.0, 550.0, 560.0, 260.0, 270.0],
    ));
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
    assert!(m.contains(1) && m.contains(13) && m.contains(12));
    assert!(!m.contains(22) && !m.contains(30));
}

#[test]
fn reads_the_trigger_layers_from_the_gnam_flags() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let l = collision_layers(&w).unwrap();
    // Layer 12 is a trigger the character collides with; 22 is a trigger
    // it ignores; 1 and 13 are solid.
    assert_eq!(l.trigger, LayerMask::of(&[12]));
    assert!(l.character.contains(12));
    // Without GNAM flags anywhere the vanilla trigger layers apply.
    let mut f = tes4(1, 1, &[], None);
    f.extend(group(
        *b"COLL",
        0,
        &coll(0x900, "L_CHARCONTROLLER", 30, &[], None),
    ));
    let w = world_of(vec![("Skyrim.esm", f)]).unwrap();
    assert_eq!(
        collision_layers(&w),
        Some(Layers::new(character_layers(&w).unwrap()))
    );
}

#[test]
fn reads_speeds_and_jump_height() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    assert_eq!(game_setting_f32(&w, "fJumpHeightMin"), Some(80.0));
    assert_eq!(
        movement(&w),
        Movement {
            walk: Speeds {
                forward: 90.0,
                back: 50.0,
                left: 10.0,
                right: 11.0
            },
            run: Speeds {
                forward: 400.0,
                back: 200.0,
                left: 20.0,
                right: 21.0
            },
            // No sideways speeds in the sprinting type: the run's.
            sprint: Speeds {
                forward: 560.0,
                back: 270.0,
                left: 20.0,
                right: 21.0
            },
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
