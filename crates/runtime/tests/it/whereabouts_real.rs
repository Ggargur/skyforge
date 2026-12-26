//! "Where is someone" in the vanilla game (#514, #448). Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it whereabouts_real:: -- --ignored --nocapture`.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

use crate::natives_census::{ARCHIVES, Archives, MASTERS};

const PLAYER: GlobalFormId = GlobalFormId(0x14);
const MQ101: GlobalFormId = GlobalFormId(0x0003_372B);
const MQ103: GlobalFormId = GlobalFormId(0x000D_0800);
const MQ105: GlobalFormId = GlobalFormId(0x0002_42BA);
const C01: GlobalFormId = GlobalFormId(0x0006_E803);
const HELGEN_KEEP: GlobalFormId = GlobalFormId(0x0005_DE24);
const BARROW: GlobalFormId = GlobalFormId(0x0003_71DD);
const HIGH_HROTHGAR: GlobalFormId = GlobalFormId(0x0008_7764);
const KEEP_A: GlobalFormId = GlobalFormId(0x0002_0167);
const KEEP_B: GlobalFormId = GlobalFormId(0x0004_E1E2);
const TEACH: GlobalFormId = GlobalFormId(0x0002_F5BE);
const DELPHINE: GlobalFormId = GlobalFormId(0x0001_3485);
const BLADE_PIECE: GlobalFormId = GlobalFormId(0x0006_E807);
const DUSTMANS_CAIRN: GlobalFormId = GlobalFormId(0x0001_9173);

fn frames(rt: &mut Runtime, n: usize) {
    for _ in 0..n {
        rt.advance_time(Duration::from_millis(100), false, 0.0);
        rt.run_ops(200_000);
    }
}

/// Lets `scene` go on for `seconds`, its packages arriving at once, and
/// gives its phase.
fn walk(rt: &mut Runtime, scene: GlobalFormId, seconds: usize) -> Option<u32> {
    for _ in 0..seconds * 10 {
        frames(rt, 1);
        for (actor, _) in rt.scene_packages() {
            rt.scene_package_arrived(actor);
        }
    }
    rt.scene_phase(scene)
}

fn game() -> Option<(Runtime, MemoryLog)> {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = sky_vfs::Vfs::builder()
        .archives(ARCHIVES.iter().map(|n| dir.join(n)).filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world, Archives(vfs), log.clone());
    let begun = Instant::now();
    rt.start_new_game().expect("startup");
    eprintln!("new game: {:?}", begun.elapsed());
    frames(&mut rt, 10);
    Some((rt, log))
}

fn put(rt: &mut Runtime, actor: GlobalFormId, cell: GlobalFormId) {
    if actor == PLAYER {
        rt.set_player_cell(Some(cell));
    } else {
        assert!(rt.set_reference_location(actor, [0.0; 3], [0.0; 3], cell));
    }
}

#[test]
#[ignore]
fn the_keep_scenes_wait_for_the_player_and_the_guide_in_the_keep() {
    // Alias 1 of MQ101 is Hadvar, alias 12 Ralof.
    for (path, scene, alias) in [(1, KEEP_A, 1), (2, KEEP_B, 12)] {
        let Some((mut rt, _)) = game() else {
            return;
        };
        assert!(rt.start_quest(MQ101));
        frames(&mut rt, 5);
        assert!(rt.vm_mut().set_variable(
            form_handle(MQ101),
            "MQ101QuestScript",
            "::FactionPath_var",
            Value::Int(path),
        ));
        assert!(rt.set_stage(MQ101, 250));
        let guide = rt.alias_ref(MQ101, alias).expect("guide");
        assert_eq!(walk(&mut rt, scene, 90), Some(0), "side {path}: outside");
        put(&mut rt, PLAYER, HELGEN_KEEP);
        assert_eq!(walk(&mut rt, scene, 90), Some(0), "side {path}: no guide");
        put(&mut rt, guide, HELGEN_KEEP);
        // Ralof's scene also waits for his 3D, which a host's shown cell
        // gives.
        rt.cell_shown(HELGEN_KEEP);
        assert!(walk(&mut rt, scene, 90) > Some(0), "side {path}: both in");
        eprintln!("side {path}: phase {:?}", rt.scene_phase(scene));
    }
}

#[test]
#[ignore]
fn arngeir_teaches_once_he_and_the_player_are_in_high_hrothgar() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    assert!(rt.start_quest(MQ105));
    frames(&mut rt, 10);
    assert!(rt.set_stage(MQ105, 30));
    frames(&mut rt, 10);
    rt.start_scene(TEACH, true);
    assert!(rt.set_stage(MQ105, 50));
    let arngeir = rt.alias_ref(MQ105, 33).expect("Arngeir");
    put(&mut rt, PLAYER, BARROW);
    put(&mut rt, arngeir, HIGH_HROTHGAR);
    // Phase 5 waits for the player to talk to him again (stage 55).
    walk(&mut rt, TEACH, 120);
    assert!(rt.set_stage(MQ105, 55));
    assert_eq!(walk(&mut rt, TEACH, 300), Some(7), "the player elsewhere");
    put(&mut rt, PLAYER, HIGH_HROTHGAR);
    assert!(walk(&mut rt, TEACH, 90) > Some(7), "both in");
}

#[test]
#[ignore]
fn stage_180_in_the_barrow_brings_delphine_to_dragonsreach() {
    let mut cells = Vec::new();
    for in_barrow in [false, true] {
        let Some((mut rt, _)) = game() else {
            return;
        };
        assert!(rt.start_quest(MQ103));
        frames(&mut rt, 5);
        if in_barrow {
            put(&mut rt, PLAYER, BARROW);
        }
        assert!(rt.set_stage(MQ103, 180));
        frames(&mut rt, 20);
        cells.push(rt.parent_cell(DELPHINE).expect("Delphine's cell"));
    }
    eprintln!("Delphine: {cells:?}");
    assert_ne!(cells[0], cells[1]);
}

#[test]
#[ignore]
fn proving_honor_starts_with_the_blade_piece_in_dustmans_cairn() {
    let Some((mut rt, log)) = game() else {
        return;
    };
    let piece = ObjRef::new(form_handle(BLADE_PIECE), "ObjectReference");
    let id = rt.vm_mut().call_method(piece, "GetEditorLocation", vec![]);
    frames(&mut rt, 1);
    match rt.vm_mut().take_result(id) {
        Some(Value::Object(o)) => assert_eq!(o.handle, form_handle(DUSTMANS_CAIRN)),
        other => panic!("{other:?}, {}", log.text()),
    }
    let begun = Instant::now();
    assert!(rt.start_quest(C01), "{:?}", rt.refused_quests());
    frames(&mut rt, 1);
    eprintln!("first start of C01: {:?}", begun.elapsed());
}

/// A looping line (#279): in `MQ105`'s trial, after a push with one word
/// only, Arngeir says so again and again while the phantom stands, with
/// the pause the action names (2 to 4 seconds) between.
#[test]
#[ignore]
fn arngeir_repeats_his_line_while_the_phantom_stands() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    assert!(rt.start_quest(MQ105));
    frames(&mut rt, 10);
    put(&mut rt, PLAYER, HIGH_HROTHGAR);
    assert!(rt.set_stage(MQ105, 5));
    assert!(rt.set_stage(MQ105, 80));
    // Tenths of a second at which topic 000C39FA was said.
    let mut said = Vec::new();
    for t in 0..400 {
        frames(&mut rt, 1);
        for (actor, _) in rt.scene_packages() {
            rt.scene_package_arrived(actor);
        }
        // The first phantom's wait: a push of one word counted.
        if rt.scene_phase(GlobalFormId(0x0002_F2D4)) == Some(6) {
            assert!(rt.vm_mut().set_variable(
                form_handle(MQ105),
                "MQ105QuestScript",
                "bPushTrialWeakHit",
                Value::Bool(true),
            ));
        }
        for s in rt.take_say_requests() {
            if s.lines.iter().any(|l| l.topic == GlobalFormId(0x000C_39FA)) {
                said.push(t);
            }
            rt.say_finished(s.id);
        }
        // His first wait only: the scene comes round again.
        if said.len() >= 2 && rt.scene_phase(GlobalFormId(0x0002_F2D4)) != Some(6) {
            break;
        }
    }
    // Borri's "Look at player" actions (no topic) keep his head on the
    // player (action flag "Headtrack Player").
    let borri = rt.alias_ref(MQ105, 34).expect("Borri");
    assert!(
        rt.scene_looks().contains(&(borri, PLAYER)),
        "{:?}",
        rt.scene_looks()
    );
    eprintln!("said at {said:?}");
    assert!(said.len() >= 2, "{said:?}");
    assert!(said.windows(2).all(|w| w[1] - w[0] >= 20), "{said:?}");
}
