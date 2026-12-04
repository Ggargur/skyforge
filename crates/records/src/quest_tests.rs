//! Synthetic `QUST` records and the generic VMAD lookup.

use sky_esp::Record;

use super::*;
use crate::quest::*;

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

fn u32s(x: u32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

fn vmad_one_script(name: &str) -> Vec<u8> {
    let mut d = 5i16.to_le_bytes().to_vec();
    d.extend(2i16.to_le_bytes());
    d.extend(1u16.to_le_bytes());
    d.extend((name.len() as u16).to_le_bytes());
    d.extend(name.as_bytes());
    d.push(0);
    d.extend(0u16.to_le_bytes());
    d
}

fn quest_record() -> Vec<u8> {
    let mut dnam = (QUEST_START_GAME_ENABLED | QUEST_RUN_ONCE)
        .to_le_bytes()
        .to_vec();
    dnam.extend([50, 0]);
    dnam.extend(0u32.to_le_bytes());
    dnam.extend(2u32.to_le_bytes());
    let indx = |stage: u16, flags: u8| {
        let mut v = stage.to_le_bytes().to_vec();
        v.extend([flags, 0]);
        v
    };
    rec(
        b"QUST",
        0x0D62,
        &[
            sub(b"EDID", &zs("TestQuest")),
            sub(b"VMAD", &vmad_one_script("TestQuestScript")),
            sub(b"FULL", &zs("A Test")),
            sub(b"DNAM", &dnam),
            sub(b"INDX", &indx(0, STAGE_START_UP)),
            sub(b"QSDT", &[0]),
            sub(b"INDX", &indx(10, 0)),
            sub(b"QSDT", &[0]),
            sub(b"CTDA", &[0u8; 32]),
            sub(b"CNAM", &zs("log text")),
            sub(b"QSDT", &[LOG_COMPLETE_QUEST]),
            sub(b"NAM0", &u32s(0x0D63)),
            sub(b"INDX", &indx(200, STAGE_SHUT_DOWN)),
            sub(b"QOBJ", &10u16.to_le_bytes()),
            sub(b"FNAM", &u32s(1)),
            sub(b"NNAM", &zs("Do it")),
            sub(b"QSTA", &[0u8; 8]),
            sub(b"ANAM", &u32s(3)),
            sub(b"ALST", &u32s(0)),
            sub(b"ALID", &zs("Boss")),
            sub(b"FNAM", &u32s(ALIAS_OPTIONAL)),
            sub(b"ALFR", &u32s(0x1234)),
            sub(b"ALED", &[]),
            sub(b"ALLS", &u32s(1)),
            sub(b"ALID", &zs("Place")),
            sub(b"FNAM", &u32s(0)),
            sub(b"ALED", &[]),
            sub(b"ALST", &u32s(2)),
            sub(b"ALID", &zs("Unique")),
            sub(b"ALUA", &u32s(0x5678)),
            sub(b"ALED", &[]),
            sub(b"NNAM", &zs("description")),
        ],
    )
}

#[test]
fn quest_header_stages_objectives_and_aliases() {
    let b = body(&quest_record());
    let q = Qust::decode(b, false).unwrap();
    assert_eq!(q.edid, "TestQuest");
    let data = q.data.unwrap();
    assert!(data.start_game_enabled());
    assert!(data.run_once());
    assert!(!data.allow_repeated_stages());
    assert_eq!(data.priority, 50);
    assert_eq!(data.quest_type, 2);
    assert_eq!(
        q.vmad.as_ref().unwrap().scripts[0].name.as_str(),
        "TestQuestScript"
    );

    assert_eq!(q.stages.len(), 3);
    assert_eq!(q.stages[0].index, 0);
    assert!(q.stages[0].is_start_up());
    assert_eq!(q.stages[1].index, 10);
    assert_eq!(q.stages[1].log_entries.len(), 2);
    assert_eq!(q.stages[1].log_entries[0].conditions, 1);
    assert!(q.stages[1].log_entries[1].completes_quest());
    assert_eq!(q.stages[1].log_entries[1].next_quest, Some(FormRef(0x0D63)));
    assert!(q.stages[2].is_shut_down());
    assert!(q.stages[2].log_entries.is_empty());

    assert_eq!(q.objectives.len(), 1);
    assert_eq!(q.objectives[0].index, 10);
    assert_eq!(q.objectives[0].flags, 1);

    assert_eq!(q.aliases.len(), 3);
    let a = &q.aliases[0];
    assert_eq!(
        (a.kind, a.id, a.name.as_ref()),
        (AliasKind::Reference, 0, "Boss")
    );
    assert!(a.is_optional());
    assert_eq!(a.forced_ref, Some(FormRef(0x1234)));
    assert_eq!(q.aliases[1].kind, AliasKind::Location);
    assert_eq!(q.aliases[1].flags, Some(0));
    assert_eq!(q.aliases[2].unique_actor, Some(FormRef(0x5678)));

    assert_eq!(q.subrecords_raw(), b.data());
    // Also reachable through the generic decoder.
    assert!(matches!(decode(b, false).unwrap(), Some(Typed::Qust(_))));
}

#[test]
fn vmad_of_finds_scripts_on_any_record() {
    let b = body(&rec(
        b"REFR",
        0x900,
        &[
            sub(b"VMAD", &vmad_one_script("DoorScript")),
            sub(b"NAME", &u32s(0x10)),
        ],
    ));
    let v = vmad::vmad_of(b).unwrap().expect("vmad");
    assert_eq!(v.scripts[0].name.as_str(), "DoorScript");
    let none = body(&rec(b"REFR", 0x901, &[sub(b"NAME", &u32s(0x10))]));
    assert!(vmad::vmad_of(none).unwrap().is_none());
    let bad = body(&rec(b"REFR", 0x902, &[sub(b"VMAD", &[5, 0])]));
    assert!(vmad::vmad_of(bad).is_err());
}
