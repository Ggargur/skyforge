//! Synthetic `DIAL`, `INFO`, `DLBR` and `VTYP` records.

use sky_esp::Record;

use super::*;
use crate::dialogue::*;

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

fn trdt(emotion: u32, value: u32, number: u8, sound: u32) -> Vec<u8> {
    let mut d = emotion.to_le_bytes().to_vec();
    d.extend(value.to_le_bytes());
    d.extend([0; 4]);
    d.extend([number, 0, 0, 0]);
    d.extend(sound.to_le_bytes());
    d.extend([1, 0, 0, 0]);
    sub(b"TRDT", &d)
}

fn ctda(function: u16, value: f32, param1: u32) -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[4..8].copy_from_slice(&value.to_le_bytes());
    d[8..10].copy_from_slice(&function.to_le_bytes());
    d[12..16].copy_from_slice(&param1.to_le_bytes());
    d[28..32].copy_from_slice(&(-1i32).to_le_bytes());
    sub(b"CTDA", &d)
}

#[test]
fn dial_fields_and_defaults() {
    let mut data = vec![1u8, CATEGORY_MISC];
    data.extend(79u16.to_le_bytes());
    let bytes = rec(
        b"DIAL",
        0x100,
        &[
            sub(b"EDID", &zs("WhiterunHello")),
            sub(b"FULL", &zs("Hello there")),
            sub(b"PNAM", &60.0f32.to_le_bytes()),
            sub(b"BNAM", &0x300u32.to_le_bytes()),
            sub(b"QNAM", &0x200u32.to_le_bytes()),
            sub(b"DATA", &data),
            sub(b"SNAM", b"HELO"),
            sub(b"TIFC", &3u32.to_le_bytes()),
        ],
    );
    let b = body(&bytes);
    let d = Dial::decode(b, false).expect("dial");
    assert_eq!(d.edid, "WhiterunHello");
    assert_eq!(d.full, Some(LString::Inline("Hello there".into())));
    assert_eq!(d.priority(), 60.0);
    assert_eq!(d.branch, Some(FormRef(0x300)));
    assert_eq!(d.quest, Some(FormRef(0x200)));
    assert_eq!(d.subtype(), SUBTYPE_HELLO);
    assert_eq!(d.category(), CATEGORY_MISC);
    assert!(d.data.unwrap().do_all_before_repeating);
    assert_eq!(d.info_count, Some(3));
    assert!(d.unknown.is_empty());
    assert_eq!(emit_subrecords(&d.subrecords), b.data());

    let bare = rec(b"DIAL", 0x101, &[sub(b"EDID", &zs("Bare"))]);
    let d = Dial::decode(body(&bare), false).expect("dial");
    assert_eq!(d.priority(), 50.0);
    assert_eq!(d.subtype(), SUBTYPE_CUSTOM);
}

#[test]
fn info_responses_conditions_and_flags() {
    let mut enam = (INFO_SAY_ONCE | INFO_GOODBYE).to_le_bytes().to_vec();
    enam.extend(5460u16.to_le_bytes());
    let bytes = rec(
        b"INFO",
        0x400,
        &[
            sub(b"ENAM", &enam),
            sub(b"PNAM", &0x3FFu32.to_le_bytes()),
            sub(b"CNAM", &[0]),
            sub(b"TCLT", &0x101u32.to_le_bytes()),
            sub(b"TCLT", &0x102u32.to_le_bytes()),
            trdt(1, 50, 1, 0),
            sub(b"NAM1", &zs("Welcome to the inn.")),
            sub(b"NAM2", &zs("cheerful")),
            sub(b"NAM3", &[]),
            trdt(0, 0, 2, 0),
            sub(b"NAM1", &zs("Need a room?")),
            sub(b"NAM2", &[]),
            sub(b"NAM3", &[]),
            ctda(72, 1.0, 0x500),
            sub(b"RNAM", &zs("Ask about rooms")),
            sub(b"ANAM", &0x500u32.to_le_bytes()),
        ],
    );
    let b = body(&bytes);
    let i = Info::decode(b, false).expect("info");
    assert!(i.is_say_once() && i.is_goodbye() && !i.is_random());
    assert_eq!(i.reset_hours(), 2.0);
    assert_eq!(i.previous, Some(FormRef(0x3FF)));
    assert_eq!(i.links, vec![FormRef(0x101), FormRef(0x102)]);
    assert_eq!(i.responses.len(), 2);
    let r = &i.responses[0];
    assert_eq!((r.emotion_type, r.emotion_value, r.number), (1, 50, 1));
    assert!(r.use_emotion_animation);
    assert_eq!(r.text, Some(LString::Inline("Welcome to the inn.".into())));
    assert_eq!(r.notes, "cheerful");
    assert_eq!(i.responses[1].number, 2);
    assert_eq!(i.conditions.len(), 1);
    assert_eq!(i.conditions[0].function, 72);
    assert_eq!(i.prompt, Some(LString::Inline("Ask about rooms".into())));
    assert_eq!(i.speaker, Some(FormRef(0x500)));
    assert!(i.unknown.is_empty());
    assert_eq!(emit_subrecords(&i.subrecords), b.data());
}

/// The older layout: `DATA` in place of `ENAM`, its reset time in days.
#[test]
fn info_of_the_older_layout_keeps_its_flags_and_reset_time_in_data() {
    let data = |days: f32| {
        let mut d = 7u16.to_le_bytes().to_vec();
        d.extend((INFO_RANDOM | INFO_GOODBYE).to_le_bytes());
        d.extend(days.to_le_bytes());
        d
    };
    let decode = |d: &[u8]| {
        let bytes = rec(b"INFO", 0x403, &[sub(b"DATA", d)]);
        let i = Info::decode(body(&bytes), false).expect("info");
        (i.flags, i.reset_hours())
    };
    let flags = INFO_RANDOM | INFO_GOODBYE;
    assert_eq!(decode(&data(0.5)), (flags, 12.0));
    for none in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::MAX] {
        assert_eq!(decode(&data(none)), (flags, 0.0), "{none}");
    }
    // Another size is not this layout: kept raw.
    assert_eq!(decode(&[7; 4]), (0, 0.0));
}

#[test]
fn info_text_uses_ilstrings_when_localized() {
    let bytes = rec(
        b"INFO",
        0x401,
        &[trdt(0, 0, 1, 0), sub(b"NAM1", &7u32.to_le_bytes())],
    );
    let i = Info::decode(body(&bytes), true).expect("info");
    assert_eq!(
        i.responses[0].text,
        Some(LString::Id {
            id: 7,
            table: StringTable::IlStrings
        })
    );
}

#[test]
fn info_rejects_short_trdt() {
    let bytes = rec(b"INFO", 0x402, &[sub(b"TRDT", &[0; 20])]);
    assert!(Info::decode(body(&bytes), false).is_err());
}

#[test]
fn dlbr_and_vtyp() {
    let bytes = rec(
        b"DLBR",
        0x300,
        &[
            sub(b"EDID", &zs("InnBranch")),
            sub(b"QNAM", &0x200u32.to_le_bytes()),
            sub(b"TNAM", &0u32.to_le_bytes()),
            sub(b"DNAM", &(BRANCH_TOP_LEVEL | BRANCH_BLOCKING).to_le_bytes()),
            sub(b"SNAM", &0x100u32.to_le_bytes()),
        ],
    );
    let b = Dlbr::decode(body(&bytes), false).expect("dlbr");
    assert!(b.is_top_level() && b.is_blocking() && !b.is_exclusive());
    assert_eq!(b.start, Some(FormRef(0x100)));
    assert_eq!(b.quest, Some(FormRef(0x200)));

    let bytes = rec(
        b"VTYP",
        0x600,
        &[
            sub(b"EDID", &zs("FemaleEvenToned")),
            sub(b"DNAM", &[VOICE_FEMALE | VOICE_ALLOW_DEFAULT_DIALOG]),
        ],
    );
    let v = Vtyp::decode(body(&bytes), false).expect("vtyp");
    assert_eq!(v.edid, "FemaleEvenToned");
    assert!(v.is_female());
}

#[test]
fn typed_decodes_dialogue_records() {
    let bytes = rec(b"VTYP", 0x601, &[sub(b"EDID", &zs("MaleNord"))]);
    assert!(matches!(
        decode(body(&bytes), false).expect("decode"),
        Some(Typed::Vtyp(_))
    ));
}
