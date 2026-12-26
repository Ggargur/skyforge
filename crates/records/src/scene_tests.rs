//! Synthetic `SCEN` records laid out like the vanilla ones.

use sky_esp::Record;

use super::*;
use crate::scene::*;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec(sig: &[u8; 4], form_id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    let body = subs.concat();
    let mut v = sig.to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(form_id.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    v
}

fn body(bytes: &[u8]) -> &'static RecordBody<'static> {
    let bytes: &'static [u8] = Vec::leak(bytes.to_vec());
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

fn zs(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn u(x: u32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

/// `GetStage == 20` on the quest `quest`.
fn ctda(function: u16, value: f32) -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[4..8].copy_from_slice(&value.to_le_bytes());
    d[8..10].copy_from_slice(&function.to_le_bytes());
    d[28..32].copy_from_slice(&(-1i32).to_le_bytes());
    d
}

/// Two phases (the second with both kinds of conditions), two actors, a
/// dialogue, a package and a timer, the way the masters store them.
fn scene() -> Vec<Vec<u8>> {
    let phase = |name: &str, start: &[Vec<u8>], done: &[Vec<u8>]| {
        let mut v = vec![sub(b"HNAM", &[]), sub(b"NAM0", &zs(name))];
        v.extend(start.iter().map(|c| sub(b"CTDA", c)));
        v.push(sub(b"NEXT", &[]));
        v.extend(done.iter().map(|c| sub(b"CTDA", c)));
        v.push(sub(b"NEXT", &[]));
        v.push(sub(b"WNAM", &u(200)));
        v.push(sub(b"HNAM", &[]));
        v
    };
    let mut s = vec![
        sub(b"EDID", &zs("TestScene")),
        sub(
            b"FNAM",
            &u(SCENE_BEGIN_ON_QUEST_START | SCENE_STOP_QUEST_ON_END),
        ),
    ];
    s.extend(phase("", &[], &[]));
    s.extend(phase(
        "Second",
        &[ctda(59, 1.0)],
        &[ctda(58, 2.0), ctda(59, 3.0)],
    ));
    for (alias, flags) in [(6u32, 1u32), (9, 0)] {
        s.push(sub(b"ALID", &u(alias)));
        s.push(sub(b"LNAM", &u(flags)));
        s.push(sub(b"DNAM", &u(0x1a)));
    }
    // A dialogue in phase 0.
    s.extend([
        sub(b"ANAM", &0u16.to_le_bytes()),
        sub(b"NAM0", &zs("")),
        sub(b"ALID", &u(6)),
        sub(b"INAM", &u(1)),
        sub(b"SNAM", &u(0)),
        sub(b"ENAM", &u(0)),
        sub(b"DATA", &u(0x0200_6DD6)),
        sub(b"HTID", &u(0xFFFF_FFFF)),
        sub(b"DMAX", &10.0f32.to_le_bytes()),
        sub(b"DMIN", &1.0f32.to_le_bytes()),
        sub(b"ANAM", &[]),
    ]);
    // A package for the second actor over both phases.
    s.extend([
        sub(b"ANAM", &1u16.to_le_bytes()),
        sub(b"NAM0", &zs("Wait")),
        sub(b"ALID", &u(9)),
        sub(b"INAM", &u(2)),
        sub(b"SNAM", &u(0)),
        sub(b"ENAM", &u(1)),
        sub(b"PNAM", &u(0x0200_C30B)),
        sub(b"PNAM", &u(0x0200_C30C)),
        sub(b"ANAM", &[]),
    ]);
    // A timer of 2.5 seconds in phase 1.
    s.extend([
        sub(b"ANAM", &2u16.to_le_bytes()),
        sub(b"NAM0", &zs("")),
        sub(b"ALID", &u(0)),
        sub(b"INAM", &u(3)),
        sub(b"SNAM", &u(1)),
        sub(b"ENAM", &u(1)),
        sub(b"SNAM", &2.5f32.to_le_bytes()),
        sub(b"ANAM", &[]),
    ]);
    s.extend([
        sub(b"SCHR", &[0; 20]),
        sub(b"QNAM", &u(0x0200_6E52)),
        sub(b"NEXT", &[]),
        sub(b"SCHR", &[0; 20]),
        sub(b"QNAM", &u(0x0200_6E52)),
        sub(b"PNAM", &u(0x0200_6E52)),
        sub(b"INAM", &u(3)),
        sub(b"VNAM", &[3; 16]),
        sub(b"CTDA", &ctda(58, 1.0)),
    ]);
    s
}

#[test]
fn a_scene_reads_its_phases_actors_actions_and_conditions() {
    let b = body(&rec(b"SCEN", 0x26E53, &scene()));
    let s = Scen::decode(b, false).expect("scene");
    assert_eq!(s.edid, "TestScene");
    assert!(s.begins_on_quest_start() && s.stops_quest_on_end());
    assert_eq!((s.actions[0].loop_min, s.actions[0].loop_max), (1.0, 10.0));
    assert_eq!(s.quest, Some(FormRef(0x0200_6E52)));
    assert_eq!(s.phases.len(), 2);
    assert_eq!(s.phases[1].name, "Second");
    assert_eq!(
        (
            s.phases[0].start_conditions.len(),
            s.phases[0].completion_conditions.len()
        ),
        (0, 0)
    );
    assert_eq!(
        (
            s.phases[1].start_conditions.len(),
            s.phases[1].completion_conditions.len()
        ),
        (1, 2)
    );
    assert_eq!(
        s.actors,
        [
            SceneActor {
                alias: 6,
                flags: 1,
                behaviour: 0x1a
            },
            SceneActor {
                alias: 9,
                flags: 0,
                behaviour: 0x1a
            },
        ]
    );
    assert_eq!(s.actions.len(), 3);
    let (d, p, t) = (&s.actions[0], &s.actions[1], &s.actions[2]);
    assert_eq!((d.kind, d.alias, d.index), (ACTION_DIALOGUE, 6, 1));
    assert_eq!(d.topic, Some(FormRef(0x0200_6DD6)));
    assert_eq!((d.start_phase, d.end_phase, d.target_alias), (0, 0, -1));
    assert_eq!(
        (p.kind, p.alias, p.start_phase, p.end_phase),
        (ACTION_PACKAGE, 9, 0, 1)
    );
    assert_eq!(p.name, "Wait");
    assert_eq!(p.packages, [FormRef(0x0200_C30B), FormRef(0x0200_C30C)]);
    assert_eq!(
        (t.kind, t.alias, t.start_phase, t.end_phase),
        (ACTION_TIMER, 0, 1, 1)
    );
    assert_eq!(t.seconds, Some(2.5));
    assert_eq!(d.seconds, None);
    // The scene's own condition is after the actions.
    assert_eq!(s.conditions.len(), 1);
    // Everything was understood.
    assert!(s.unknown.is_empty(), "{:?}", s.unknown);
}

#[test]
fn a_scene_without_phases_actors_or_actions_is_empty() {
    let b = body(&rec(
        b"SCEN",
        1,
        &[sub(b"EDID", &zs("Bare")), sub(b"FNAM", &u(0))],
    ));
    let s = Scen::decode(b, false).expect("scene");
    assert!(s.phases.is_empty() && s.actors.is_empty() && s.actions.is_empty());
    assert_eq!(s.quest, None);
}

#[test]
fn a_scene_cut_short_or_with_stray_markers_decodes_without_panicking() {
    // An action never ended, a phase marker out of place, a field in the
    // wrong size: each is an error or a quiet skip, never a panic.
    let a = rec(
        b"SCEN",
        2,
        &[sub(b"ANAM", &1u16.to_le_bytes()), sub(b"PNAM", &u(5))],
    );
    let s = Scen::decode(body(&a), false).expect("scene");
    assert_eq!(s.actions.len(), 1);
    let stray = rec(
        b"SCEN",
        3,
        &[sub(b"HNAM", &[]), sub(b"CTDA", &[0; 32]), sub(b"HNAM", &[])],
    );
    assert!(Scen::decode(body(&stray), false).is_ok());
    let bad = rec(b"SCEN", 4, &[sub(b"ANAM", &[1])]);
    assert!(Scen::decode(body(&bad), false).is_err());
    let orphan = rec(b"SCEN", 5, &[sub(b"CIS2", &zs("x"))]);
    let _ = Scen::decode(body(&orphan), false);
}

#[test]
fn flag_four_is_show_all_text_and_starts_nothing() {
    // The most common flags of the masters: 4 alone is not a start flag.
    for (flags, begins, text) in [(4u32, false, true), (7, true, true), (1, true, false)] {
        let b = body(&rec(
            b"SCEN",
            1,
            &[sub(b"EDID", &zs("Flags")), sub(b"FNAM", &u(flags))],
        ));
        let s = Scen::decode(b, false).expect("scene");
        assert_eq!(
            (s.begins_on_quest_start(), s.shows_all_text()),
            (begins, text)
        );
    }
}

#[test]
fn an_action_that_faces_its_target_has_the_flag() {
    let a = SceneAction {
        flags: ACTION_FACE_TARGET,
        ..Default::default()
    };
    assert!(a.faces_target());
    assert!(!SceneAction::default().faces_target());
}
