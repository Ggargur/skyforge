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
            sub(b"QSTA", &[2, 0, 0, 0, 1, 0, 0, 0]),
            sub(b"CTDA", &[0u8; 32]),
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
    assert_eq!(q.stages[1].log_entries[0].conditions.len(), 1);
    assert!(q.stages[1].log_entries[1].completes_quest());
    assert_eq!(q.stages[1].log_entries[1].next_quest, Some(FormRef(0x0D63)));
    assert!(q.stages[2].is_shut_down());
    assert!(q.stages[2].log_entries.is_empty());

    assert_eq!(q.objectives.len(), 1);
    assert_eq!(q.objectives[0].index, 10);
    assert_eq!(q.objectives[0].flags, 1);
    let targets = &q.objectives[0].targets;
    assert_eq!(targets.len(), 2);
    assert_eq!(
        (targets[0].alias, targets[0].flags),
        (2, TARGET_IGNORES_LOCKS)
    );
    assert_eq!(
        (targets[0].conditions.len(), targets[1].conditions.len()),
        (1, 0)
    );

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

fn ctda(kind: u8, function: u16, p1: u32, run_on: u32, p3: i32) -> Vec<u8> {
    let mut d = vec![kind, 0, 0, 0];
    d.extend(1.0f32.to_le_bytes());
    d.extend(function.to_le_bytes());
    d.extend([0, 0]);
    d.extend(p1.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    d.extend(run_on.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    d.extend(p3.to_le_bytes());
    d
}

#[test]
fn log_entry_and_alias_conditions_and_fill_types() {
    let indx = |stage: u16| {
        let mut v = stage.to_le_bytes().to_vec();
        v.extend([0, 0]);
        v
    };
    let i32s = |x: i32| x.to_le_bytes().to_vec();
    let mut alca = (-2i16).to_le_bytes().to_vec();
    alca.extend(0x8000u16.to_le_bytes());
    let bytes = rec(
        b"QUST",
        0x0D70,
        &[
            sub(b"EDID", &zs("Fills")),
            // Dialogue conditions before the stages stay unknown.
            sub(b"CTDA", &ctda(0, 72, 0x14, 0, -1)),
            sub(b"INDX", &indx(10)),
            sub(b"QSDT", &[0]),
            sub(b"CTDA", &ctda(0x01, 58, 0xD70, 0, -1)),
            sub(b"CTDA", &ctda(0, 629, 0xD70, 0, -1)),
            sub(b"CIS2", &zs("::Var")),
            sub(b"CNAM", &zs("first")),
            sub(b"QSDT", &[LOG_FAIL_QUEST]),
            sub(b"ALST", &u32s(0)),
            sub(b"ALID", &zs("Matching")),
            sub(
                b"FNAM",
                &u32s(ALIAS_MATCHING_IN_LOADED_AREA | ALIAS_MATCHING_CLOSEST),
            ),
            sub(b"ALFI", &i32s(3)),
            sub(b"CTDA", &ctda(0, 71, 0x99, 0, -1)),
            sub(b"KSIZ", &u32s(0)),
            sub(b"ALED", &[]),
            sub(b"ALLS", &u32s(1)),
            sub(b"ALID", &zs("Place")),
            sub(b"FNAM", &u32s(0)),
            sub(b"ALFA", &i32s(0)),
            sub(b"KNAM", &u32s(0x55)),
            sub(b"ALED", &[]),
            sub(b"ALST", &u32s(2)),
            sub(b"ALID", &zs("Boss")),
            sub(b"FNAM", &u32s(0)),
            sub(b"ALFA", &i32s(1)),
            sub(b"ALRT", &u32s(0x66)),
            sub(b"ALED", &[]),
            sub(b"ALST", &u32s(3)),
            sub(b"ALID", &zs("Other")),
            sub(b"FNAM", &u32s(0)),
            sub(b"ALEQ", &u32s(0x0D71)),
            sub(b"ALEA", &i32s(4)),
            sub(b"ALED", &[]),
            sub(b"ALST", &u32s(4)),
            sub(b"ALID", &zs("Made")),
            sub(b"FNAM", &u32s(0)),
            sub(b"ALCO", &u32s(0x77)),
            sub(b"ALCA", &alca),
            sub(b"ALCL", &u32s(4)),
            sub(b"ALED", &[]),
            sub(b"ALST", &u32s(5)),
            sub(b"ALID", &zs("Near")),
            sub(b"FNAM", &u32s(0)),
            sub(b"ALNA", &i32s(2)),
            sub(b"ALNT", &u32s(0)),
            sub(b"ALED", &[]),
            sub(b"ALLS", &u32s(6)),
            sub(b"ALID", &zs("Evented")),
            sub(b"FNAM", &u32s(0)),
            sub(b"ALFE", b"LCLD"),
            sub(b"ALFD", &u32s(0x314C)),
            sub(b"ALED", &[]),
        ],
    );
    let b = body(&bytes);
    let q = Qust::decode(b, false).unwrap();
    let entries = &q.stages[0].log_entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].conditions.len(), 2);
    assert!(entries[0].conditions[0].is_or());
    assert_eq!(entries[0].conditions[0].function_name(), Some("GetStage"));
    assert_eq!(
        entries[0].conditions[1].cis2_str().as_deref(),
        Some("::Var")
    );
    assert!(entries[1].conditions.is_empty());
    assert!(entries[1].fails_quest());

    let a = &q.aliases;
    assert_eq!(a.len(), 7);
    assert!(a[0].matching_in_loaded_area() && a[0].matching_closest());
    assert_eq!(a[0].force_into, Some(3));
    assert_eq!(a[0].conditions.len(), 1);
    assert_eq!(a[0].fill(), AliasFillType::FindMatching);
    assert_eq!(
        a[1].fill(),
        AliasFillType::RefAliasLocation {
            alias: 0,
            keyword: Some(FormRef(0x55))
        }
    );
    assert_eq!(
        a[2].fill(),
        AliasFillType::LocationAliasRef {
            alias: 1,
            ref_type: Some(FormRef(0x66))
        }
    );
    assert_eq!(
        a[3].fill(),
        AliasFillType::External {
            quest: FormRef(0x0D71),
            alias: 4
        }
    );
    assert_eq!(
        a[4].fill(),
        AliasFillType::Create {
            object: FormRef(0x77),
            at_alias: -2,
            inside: true,
            level: Some(4)
        }
    );
    assert_eq!(
        a[5].fill(),
        AliasFillType::NearAlias {
            alias: 2,
            near_type: Some(0)
        }
    );
    assert_eq!(
        a[6].fill(),
        AliasFillType::FromEvent {
            event: u32::from_le_bytes(*b"LCLD"),
            data: Some(0x314C)
        }
    );
    assert_eq!(q.subrecords_raw(), b.data());
}

#[test]
fn simple_fills_keep_their_types() {
    let b = body(&quest_record());
    let q = Qust::decode(b, false).unwrap();
    assert_eq!(
        q.aliases[0].fill(),
        AliasFillType::Specific(FormRef(0x1234))
    );
    // A location alias without a fill subrecord finds a matching location.
    assert_eq!(q.aliases[1].fill(), AliasFillType::FindMatching);
    assert_eq!(
        q.aliases[2].fill(),
        AliasFillType::UniqueActor(FormRef(0x5678))
    );
}

#[test]
fn dialogue_conditions_end_at_next_and_aliases_list_factions_and_packages() {
    let mut first = [0u8; 32];
    first[8..10].copy_from_slice(&72u16.to_le_bytes());
    let mut event = [0u8; 32];
    event[8..10].copy_from_slice(&58u16.to_le_bytes());
    let bytes = rec(
        b"QUST",
        0x0D70,
        &[
            sub(b"EDID", &zs("Talky")),
            sub(b"CTDA", &first),
            sub(b"NEXT", &[]),
            sub(b"CTDA", &event),
            sub(b"ALST", &u32s(0)),
            sub(b"ALID", &zs("Innkeeper")),
            sub(b"ALFC", &u32s(0x0AAA)),
            sub(b"ALFC", &u32s(0x0BBB)),
            sub(b"ALPC", &u32s(0x0CCC)),
            sub(b"ALPC", &u32s(0x0DDD)),
            sub(b"COCT", &u32s(1)),
            sub(b"CNTO", &[u32s(0x0EEE), u32s(3)].concat()),
            sub(b"ALSP", &u32s(0x0EEE)),
            sub(b"ALED", &[]),
        ],
    );
    let b = body(&bytes);
    let q = Qust::decode(b, false).unwrap();
    // The conditions after `NEXT` are the story manager's.
    assert_eq!(q.dialogue_conditions.len(), 1);
    assert_eq!(q.dialogue_conditions[0].function, 72);
    assert_eq!(q.aliases[0].factions, [FormRef(0x0AAA), FormRef(0x0BBB)]);
    assert_eq!(q.aliases[0].packages, [FormRef(0x0CCC), FormRef(0x0DDD)]);
    assert_eq!(q.aliases[0].items, [(FormRef(0x0EEE), 3)]);
    assert_eq!(emit_subrecords(&q.subrecords), b.data());
}
