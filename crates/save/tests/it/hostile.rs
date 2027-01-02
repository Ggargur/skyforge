//! Corrupt and hostile save files: errors, never panics or huge
//! allocations, and whatever decodes restores safely.

use crate::common;

use std::time::Duration;

use common::*;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use sky_save::{Error, SaveGame};

fn sample() -> Vec<u8> {
    let (mut rt, _) = runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.set_stage(gid(START_QUEST), 10);
    let lever = ObjRef::new(form_handle(gid(LEVER)), "LeverScript");
    let id = rt
        .vm_mut()
        .call_method(lever, "RegisterForUpdate", vec![Value::Float(1.0)]);
    rt.run_ops(10_000);
    rt.vm_mut().take_result(id);
    rt.vm_mut()
        .call_static("Utility", "Wait", vec![Value::Float(2.0)])
        .expect("link");
    rt.run_ops(10_000);
    let save = SaveGame {
        runtime: rt.snapshot(),
        ..Default::default()
    };
    sky_save::write(&save, world().load_order())
}

fn crc(data: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(data);
    c.sum()
}

/// The save's pieces: everything up to the body, and the raw body.
fn parts(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let h = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    let at = 24 + h;
    let raw = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) as usize;
    let body = lz4_flex::block::decompress(&bytes[at + 20..], raw).expect("body");
    (bytes[..at].to_vec(), body)
}

/// Re-wraps a body uncompressed with a valid checksum, so mutations reach
/// the section decoders.
fn wrap(head: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = head.to_vec();
    out[12..16].copy_from_slice(&0u32.to_le_bytes());
    out.extend((body.len() as u64).to_le_bytes());
    out.extend((body.len() as u64).to_le_bytes());
    out.extend(crc(body).to_le_bytes());
    out.extend(body);
    out
}

/// Decodes `bytes` and, if that works, restores and runs the result.
fn try_load(bytes: &[u8]) {
    let w = world();
    if let Ok((save, _)) = sky_save::read(bytes, w.load_order()) {
        let (mut rt, _) = runtime_over(w);
        rt.restore(&save.runtime);
        rt.advance_time(Duration::from_secs(3), false, 1.0);
        rt.run_ops(200_000);
        let _ = rt.snapshot();
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

#[test]
fn the_sample_loads() {
    let bytes = sample();
    let (head, body) = parts(&bytes);
    // Uncompressed bodies read too.
    let plain = wrap(&head, &body);
    let a = sky_save::read(&bytes, world().load_order()).expect("lz4");
    let b = sky_save::read(&plain, world().load_order()).expect("plain");
    assert_eq!(a.0, b.0);
}

#[test]
fn every_truncation_is_an_error() {
    let bytes = sample();
    for n in 0..bytes.len() {
        assert!(
            sky_save::read(&bytes[..n], world().load_order()).is_err(),
            "{n}"
        );
    }
}

#[test]
fn wrong_magic_version_and_checksums_are_refused() {
    let bytes = sample();
    let w = world();
    let order = w.load_order();
    let mut b = bytes.clone();
    b[0] = b'X';
    assert_eq!(sky_save::read(&b, order).unwrap_err(), Error::NotASave);
    let mut b = bytes.clone();
    b[8..12].copy_from_slice(&99u32.to_le_bytes());
    assert!(matches!(
        sky_save::read(&b, order),
        Err(Error::TooNew { found: 99, .. })
    ));
    let mut b = bytes.clone();
    b[30] ^= 0x40;
    assert_eq!(
        sky_save::read(&b, order).unwrap_err(),
        Error::Checksum("header")
    );
    let mut b = bytes.clone();
    let last = b.len() - 1;
    b[last] ^= 1;
    assert_eq!(
        sky_save::read(&b, order).unwrap_err(),
        Error::Checksum("body")
    );
}

#[test]
fn huge_declared_sizes_are_refused_before_allocating() {
    let bytes = sample();
    let (head, body) = parts(&bytes);
    let w = world();
    // A header length of 4 GiB.
    let mut b = bytes.clone();
    b[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        sky_save::read(&b, w.load_order()),
        Err(Error::TooLarge { .. })
    ));
    // A body claiming 2^60 bytes, compressed or not.
    let at = head.len();
    let mut b = bytes.clone();
    b[at..at + 8].copy_from_slice(&(1u64 << 60).to_le_bytes());
    assert!(matches!(
        sky_save::read(&b, w.load_order()),
        Err(Error::TooLarge { .. })
    ));
    // A tiny body claiming 400 MiB uncompressed: within the cap, but not
    // what LZ4 can make of so few bytes.
    let mut b = bytes.clone();
    b[at..at + 8].copy_from_slice(&(400u64 << 20).to_le_bytes());
    assert!(sky_save::read(&b, w.load_order()).is_err());
    // A list claiming 2^62 entries inside the body.
    let mut evil = vec![0u8]; // no strings
    evil.extend(b"RUNT");
    evil.push(1);
    let payload = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x3F];
    evil.push(payload.len() as u8);
    evil.extend(payload);
    assert!(sky_save::read(&wrap(&head, &evil), w.load_order()).is_err());
    let _ = body;
}

/// A valid body (string table, then sections) holding only `vm` as the
/// `PVM_` section, LZ4-compressed under `head`.
fn evil_vm(head: &[u8], vm: &[u8]) -> Vec<u8> {
    fn leb(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }
    let mut body = vec![0u8]; // no strings
    body.extend(b"PVM_");
    leb(&mut body, 1);
    leb(&mut body, vm.len() as u64);
    body.extend(vm);
    let stored = lz4_flex::block::compress(&body);
    let mut out = head.to_vec();
    out.extend((body.len() as u64).to_le_bytes());
    out.extend((stored.len() as u64).to_le_bytes());
    out.extend(crc(&stored).to_le_bytes());
    out.extend(stored);
    out
}

/// LEB128 of `n` followed by `filler` zero bytes.
fn count_then_zeros(prefix: &[u8], n: u64, filler: usize) -> Vec<u8> {
    let mut v = prefix.to_vec();
    let mut n = n;
    loop {
        let b = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            v.push(b);
            break;
        }
        v.push(b | 0x80);
    }
    v.resize(v.len() + filler, 0);
    v
}

#[test]
fn counts_of_large_elements_never_reserve_more_than_the_budget() {
    // The reviewer's file: no arrays, objects or instances, then a stack
    // count equal to the bytes left, which are zeros LZ4 squeezes 255x.
    // Each stack is hundreds of bytes in memory: reserving them all
    // aborted the process.
    let (head, _) = parts(&sample());
    let filler = 96 << 20;
    let vm = count_then_zeros(&[0, 0, 0], filler as u64, filler);
    let file = evil_vm(&head, &vm);
    assert!(file.len() < 1 << 20, "{}", file.len());
    let err = sky_save::read(&file, world().load_order()).unwrap_err();
    assert!(matches!(err, Error::TooLarge { .. }), "{err:?}");
    // One array of 96 Mi one-byte values: small on disk, gigabytes decoded.
    let vm = count_then_zeros(&[1], filler as u64, filler);
    let err = sky_save::read(&evil_vm(&head, &vm), world().load_order()).unwrap_err();
    assert!(matches!(err, Error::TooLarge { .. }), "{err:?}");
}

#[test]
fn the_body_cap_is_far_above_a_real_save_but_bounded() {
    // A vanilla body is under 3 MiB raw.
    const { assert!(sky_save::MAX_BODY <= 128 << 20) };
    const { assert!(sky_save::MAX_BODY >= 32 << 20) };
}

#[test]
fn random_corruption_of_the_body_never_panics() {
    let bytes = sample();
    let (head, body) = parts(&bytes);
    let mut r = Rng(0xDEAD_BEEF_1234_5678);
    for round in 0..1500 {
        let mut b = body.clone();
        let flips = 1 + r.next() % 6;
        for _ in 0..flips {
            let i = (r.next() as usize) % b.len();
            b[i] = match r.next() % 4 {
                0 => b[i] ^ (1 << (r.next() % 8)),
                1 => 0,
                2 => 0xFF,
                _ => r.next() as u8,
            };
        }
        if round % 7 == 0 {
            let cut = (r.next() as usize) % b.len();
            b.truncate(cut);
        }
        try_load(&wrap(&head, &b));
    }
}

#[test]
fn random_corruption_of_the_compressed_file_never_panics() {
    let bytes = sample();
    let mut r = Rng(0x0BAD_CAFE_0000_0001);
    let h = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    let body_at = 24 + h + 20;
    for _ in 0..500 {
        let mut b = bytes.clone();
        let i = body_at + (r.next() as usize) % (b.len() - body_at);
        b[i] ^= 1 << (r.next() % 8);
        // Fix the checksum so the decompressor sees the damage.
        let c = crc(&b[body_at..]);
        b[body_at - 4..body_at].copy_from_slice(&c.to_le_bytes());
        try_load(&b);
    }
}

/// Actor values a hostile `AVAL` gives: more names than an actor keeps,
/// or numbers that are not finite, are refused.
#[test]
fn hostile_actor_values_are_refused() {
    use sky_runtime::ActorValuesSnapshot;
    use sky_runtime::actor_values::{AvState, MAX_VALUES};
    let order = world();
    let with = |values: Vec<(String, AvState)>, bleedout_default: f32| {
        let mut save = SaveGame::default();
        save.runtime.actor_values = vec![ActorValuesSnapshot {
            id: gid(LEVER),
            values,
            bleeding_out: false,
            bleedout_default,
            no_bleedout_recovery: false,
            stamina_wait: 2.5,
        }];
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let ok = vec![("health".to_owned(), AvState::of(50.0))];
    assert!(with(ok.clone(), 0.1).is_ok());
    let many = (0..=MAX_VALUES)
        .map(|i| (format!("v{i}"), AvState::of(1.0)))
        .collect();
    assert!(matches!(with(many, 0.0), Err(Error::Corrupt(_))));
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let v = vec![(
            "health".to_owned(),
            AvState {
                damage: bad,
                ..AvState::of(50.0)
            },
        )];
        assert!(matches!(with(v, 0.0), Err(Error::Corrupt(_))), "{bad}");
        assert!(
            matches!(with(ok.clone(), bad), Err(Error::Corrupt(_))),
            "{bad}"
        );
    }
}

/// Inventories a hostile `INVT` gives: a count of none or far too many,
/// an item listed twice, an equipped item that is not carried, a holder
/// listed twice and too many stacks are refused.
#[test]
fn hostile_inventories_are_refused() {
    use sky_runtime::InventorySnapshot;
    use sky_runtime::inventory::{MAX_COUNT, MAX_STACKS};
    let order = world();
    let with = |inventories: Vec<InventorySnapshot>| {
        let mut save = SaveGame::default();
        save.runtime.inventories = inventories;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let inv = |items: Vec<(u32, u32)>, equipped: Vec<u32>| InventorySnapshot {
        holder: gid(LEVER),
        items: items.into_iter().map(|(f, c)| (gid(f), c)).collect(),
        equipped: equipped.into_iter().map(gid).collect(),
        stolen: Vec::new(),
        hands: [None; 2],
    };
    let ok = with(vec![inv(vec![(0x900, 2), (0x901, MAX_COUNT)], vec![0x901])]).expect("fine");
    assert_eq!(ok.0.runtime.inventories.len(), 1);
    // The hands go through (version 3).
    let held = InventorySnapshot {
        hands: [Some(gid(0x901)), Some(gid(0x900))],
        ..inv(vec![(0x900, 1), (0x901, 1)], vec![0x900, 0x901])
    };
    let back = with(vec![held.clone()]).expect("hands");
    assert_eq!(back.0.runtime.inventories[0].hands, held.hands);
    for (what, bad) in [
        ("no count", inv(vec![(0x900, 0)], vec![])),
        ("too many", inv(vec![(0x900, MAX_COUNT + 1)], vec![])),
        ("twice", inv(vec![(0x900, 1), (0x900, 1)], vec![])),
        ("not carried", inv(vec![(0x900, 1)], vec![0x901])),
        (
            "too many stacks",
            inv(
                (0..=MAX_STACKS as u32).map(|i| (0x1000 + i, 1)).collect(),
                vec![],
            ),
        ),
    ] {
        assert!(matches!(with(vec![bad]), Err(Error::Corrupt(_))), "{what}");
    }
    let two = vec![inv(vec![(0x900, 1)], vec![]), inv(vec![(0x901, 1)], vec![])];
    assert!(
        matches!(with(two), Err(Error::Corrupt(_))),
        "a holder twice"
    );
    // An inventory with nothing in it is dropped, not an error.
    let empty = with(vec![inv(vec![], vec![])]).expect("empty");
    assert!(empty.0.runtime.inventories.is_empty());
    // Stolen counts: more than carried, none, or of what is not carried.
    let stolen = |s: Vec<(u32, u32)>| InventorySnapshot {
        stolen: s.into_iter().map(|(f, c)| (gid(f), c)).collect(),
        ..inv(vec![(0x900, 2)], vec![])
    };
    assert!(with(vec![stolen(vec![(0x900, 2)])]).is_ok());
    for (what, bad) in [
        ("more than carried", stolen(vec![(0x900, 3)])),
        ("none", stolen(vec![(0x900, 0)])),
        ("not carried", stolen(vec![(0x901, 1)])),
        ("twice", stolen(vec![(0x900, 1), (0x900, 1)])),
    ] {
        assert!(matches!(with(vec![bad]), Err(Error::Corrupt(_))), "{what}");
    }
}

fn copy(quality: u16, used: f32) -> sky_runtime::ItemCopy {
    sky_runtime::ItemCopy { quality, used }
}

/// Item state a hostile `INVT` gives: an empty stack, more stolen than
/// in it, a stack or held reference listed twice are refused.
#[test]
fn hostile_item_state_is_refused() {
    use sky_runtime::ItemsSnapshot;
    let order = world();
    let with = |items: ItemsSnapshot| {
        let mut save = SaveGame::default();
        save.runtime.items = items;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let good = ItemsSnapshot {
        filled: vec![gid(LEVER)],
        seed: 7,
        held: vec![(gid(0x900), gid(LEVER))],
        stacks: vec![(gid(0x901), 5, 2)],
        dropped: vec![(gid(0x901), vec![copy(3, 40.0)])],
        taken: vec![(gid(LEVER), gid(0x902))],
    };
    assert_eq!(with(good.clone()).expect("fine").0.runtime.items, good);
    for (what, bad) in [
        (
            "empty stack",
            ItemsSnapshot {
                stacks: vec![(gid(0x901), 0, 0)],
                ..good.clone()
            },
        ),
        (
            "more stolen",
            ItemsSnapshot {
                stacks: vec![(gid(0x901), 2, 3)],
                ..good.clone()
            },
        ),
        (
            "stack twice",
            ItemsSnapshot {
                stacks: vec![(gid(0x901), 1, 0), (gid(0x901), 2, 0)],
                ..good.clone()
            },
        ),
        (
            "charge not a number",
            ItemsSnapshot {
                dropped: vec![(gid(0x901), vec![copy(0, f32::NAN)])],
                ..good.clone()
            },
        ),
        (
            "a charge below nothing",
            ItemsSnapshot {
                dropped: vec![(gid(0x901), vec![copy(0, -1.0)])],
                ..good.clone()
            },
        ),
        (
            "dropped twice",
            ItemsSnapshot {
                dropped: vec![(gid(0x901), vec![copy(0, 1.0)]); 2],
                ..good.clone()
            },
        ),
        (
            "taken twice",
            ItemsSnapshot {
                taken: vec![(gid(LEVER), gid(0x902)); 2],
                ..good.clone()
            },
        ),
        (
            "too much taken from one",
            ItemsSnapshot {
                taken: (0..65).map(|n| (gid(LEVER), gid(0x900 + n))).collect(),
                ..good.clone()
            },
        ),
        (
            "held twice",
            ItemsSnapshot {
                held: vec![(gid(0x900), gid(LEVER)), (gid(0x900), gid(LEVER))],
                ..good.clone()
            },
        ),
    ] {
        assert!(matches!(with(bad), Err(Error::Corrupt(_))), "{what}");
    }
}

/// A hostile `DLOG` with an hour that is not finite is refused.
#[test]
fn hostile_dialogue_hours_are_refused() {
    let order = world();
    let with = |at: f64| {
        let mut save = SaveGame::default();
        save.runtime.dialogue_said = vec![(gid(LEVER), at)];
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    assert!(with(12.5).is_ok());
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(with(bad), Err(Error::Corrupt(_))), "{bad}");
    }
    // Who said what: a finite hour, no entry twice.
    let by = |entries: Vec<(u32, f64)>, all: Vec<u32>| {
        let mut save = SaveGame::default();
        let said = entries.iter().map(|&(i, u)| (gid(i), gid(MARKER), u));
        save.runtime.dialogue_said_by = said.collect();
        save.runtime.dialogue_said_by_all = all.into_iter().map(gid).collect();
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    assert!(by(vec![(LEVER, f64::MAX)], vec![LEVER]).is_ok());
    for bad in [
        by(vec![(LEVER, f64::NAN)], vec![]),
        by(vec![(LEVER, 1.0), (LEVER, 2.0)], vec![]),
        by(vec![], vec![LEVER, LEVER]),
    ] {
        assert!(matches!(bad, Err(Error::Corrupt(_))));
    }
    // A speaker is in one exclusive branch.
    let mut save = SaveGame::default();
    save.runtime.dialogue_entered = vec![(gid(MARKER), gid(LEVER)); 2];
    let bytes = sky_save::write(&save, order.load_order());
    let read = sky_save::read(&bytes, order.load_order());
    assert!(matches!(read, Err(Error::Corrupt(_))));
}

/// Effects a hostile `MAGI` gives: numbers that are not finite, a
/// negative time, an id of none, used twice or past the last one given,
/// too many effects on an actor, an actor listed twice and a negative
/// charge are refused.
#[test]
fn hostile_magic_is_refused() {
    use sky_runtime::magic::{ActiveEffect, MAX_EFFECTS, MagicSnapshot};
    let order = world();
    let with = |magic: MagicSnapshot| {
        let mut save = SaveGame::default();
        save.runtime.magic = magic;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let effect = |id: u32| ActiveEffect {
        id,
        effect: gid(0x900),
        source: gid(0x901),
        index: 0,
        caster: Some(gid(LEVER)),
        magnitude: 5.0,
        duration: Some(10.0),
        elapsed: 1.0,
        concentration: false,
    };
    let on = |list: Vec<ActiveEffect>| MagicSnapshot {
        next_id: 1000,
        effects: vec![(gid(LEVER), list)],
        ..Default::default()
    };
    let ok = with(on(vec![effect(1), effect(2)])).expect("fine");
    assert_eq!(ok.0.runtime.magic, on(vec![effect(1), effect(2)]));
    // The effects that came from a dual cast come back, those that are not
    // listed do not, and one named twice is refused.
    let dual = |ids: Vec<u32>| MagicSnapshot {
        dual_effects: ids,
        ..on(vec![effect(1), effect(2)])
    };
    let ok = with(dual(vec![2, 77])).expect("fine");
    assert_eq!(ok.0.runtime.magic.dual_effects, vec![2]);
    assert!(matches!(with(dual(vec![2, 2])), Err(Error::Corrupt(_))));
    let change = |f: &dyn Fn(&mut ActiveEffect)| {
        let mut e = effect(1);
        f(&mut e);
        on(vec![e])
    };
    for (what, bad) in [
        ("magnitude", change(&|e| e.magnitude = f32::NAN)),
        ("duration", change(&|e| e.duration = Some(f32::INFINITY))),
        ("negative duration", change(&|e| e.duration = Some(-1.0))),
        ("time", change(&|e| e.elapsed = f32::NAN)),
        ("negative time", change(&|e| e.elapsed = -0.5)),
        ("no id", change(&|e| e.id = 0)),
        ("an id twice", on(vec![effect(1), effect(1)])),
        ("an id past the last", change(&|e| e.id = 1001)),
        (
            "too many",
            on((1..=MAX_EFFECTS as u32 + 1).map(effect).collect()),
        ),
        (
            "an actor twice",
            MagicSnapshot {
                next_id: 9,
                effects: vec![(gid(LEVER), vec![effect(1)]), (gid(LEVER), vec![effect(2)])],
                ..Default::default()
            },
        ),
        (
            "a negative charge",
            MagicSnapshot {
                charges: vec![(gid(LEVER), gid(0x900), -1.0)],
                ..Default::default()
            },
        ),
        (
            "a charge that is no number",
            MagicSnapshot {
                charges: vec![(gid(LEVER), gid(0x900), f32::NAN)],
                ..Default::default()
            },
        ),
        (
            "a weapon charged twice",
            MagicSnapshot {
                charges: vec![(gid(LEVER), gid(0x900), 1.0), (gid(LEVER), gid(0x900), 2.0)],
                ..Default::default()
            },
        ),
        (
            "hands twice",
            MagicSnapshot {
                hands: vec![
                    (gid(LEVER), [Some(gid(0x900)), None]),
                    (gid(LEVER), [None, Some(gid(0x900))]),
                ],
                ..Default::default()
            },
        ),
    ] {
        assert!(matches!(with(bad), Err(Error::Corrupt(_))), "{what}");
    }
    // An actor with no effects is dropped, not an error; and what does
    // decode restores safely into a game where none of it is magic.
    let empty = with(on(vec![])).expect("empty");
    assert!(empty.0.runtime.magic.effects.is_empty());
    let (mut rt, _) = runtime();
    rt.restore(&ok.0.runtime);
    assert!(rt.active_effects(gid(LEVER)).is_empty());
}

/// A hostile `CRIM`: a bounty past the most there can be, a faction
/// listed twice and more witnesses than a crime can have are refused;
/// a crime nobody saw is dropped.
#[test]
fn hostile_crime_is_refused() {
    use sky_runtime::crime::{CrimeRecord, CrimeSnapshot, MAX_BOUNTY, MAX_WITNESSES};
    let order = world();
    let with = |crime: CrimeSnapshot| {
        let mut save = SaveGame::default();
        save.runtime.crime = crime;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let crime = |witnesses: Vec<sky_loadorder::GlobalFormId>| CrimeRecord {
        faction: gid(0x900),
        gold: 40,
        violent: true,
        witnesses,
    };
    let fine = CrimeSnapshot {
        bounties: vec![(gid(0x900), 40, 5)],
        infamy: vec![(gid(0x900), 1040, 5)],
        crimes: vec![crime(vec![gid(LEVER)])],
        resisting: vec![gid(0x900)],
        assaulted: vec![gid(LEVER)],
        sentence: Some(sky_runtime::crime::Sentence {
            faction: gid(0x900),
            bounty: sky_runtime::crime::Bounty {
                violent: 40,
                nonviolent: 5,
            },
            days: 1,
            cell: Some(gid(0x901)),
            release: None,
            chest: Some(gid(0x902)),
            taken: vec![(gid(0x903), 2)],
            worn: vec![gid(0x903)],
            hands: [Some(gid(0x903)), None],
            outfit: vec![(gid(0x904), 1)],
        }),
        days_in_jail: 4,
        publics: vec![(gid(0x900), true)],
    };
    let ok = with(fine.clone()).expect("fine");
    assert_eq!(ok.0.runtime.crime, fine);
    // Nobody saw it, or it is worth nothing: not a crime to keep.
    let dropped = with(CrimeSnapshot {
        crimes: vec![crime(Vec::new())],
        ..Default::default()
    })
    .expect("loads");
    assert!(dropped.0.runtime.crime.crimes.is_empty());
    for (what, bad) in [
        (
            "a bounty too large",
            CrimeSnapshot {
                bounties: vec![(gid(0x900), MAX_BOUNTY + 1, 0)],
                ..Default::default()
            },
        ),
        (
            "an infamy too large",
            CrimeSnapshot {
                infamy: vec![(gid(0x900), 0, u32::MAX)],
                ..Default::default()
            },
        ),
        (
            "a faction twice",
            CrimeSnapshot {
                bounties: vec![(gid(0x900), 1, 0), (gid(0x900), 2, 0)],
                ..Default::default()
            },
        ),
        (
            "a crime's gold too large",
            CrimeSnapshot {
                crimes: vec![CrimeRecord {
                    gold: MAX_BOUNTY + 1,
                    ..crime(vec![gid(LEVER)])
                }],
                ..Default::default()
            },
        ),
        (
            "a cell made public twice",
            CrimeSnapshot {
                publics: vec![(gid(0x900), true), (gid(0x900), false)],
                ..Default::default()
            },
        ),
        (
            "too many witnesses",
            CrimeSnapshot {
                crimes: vec![crime(
                    (0..=MAX_WITNESSES as u32)
                        .map(|i| gid(0x1000 + i))
                        .collect(),
                )],
                ..Default::default()
            },
        ),
    ] {
        assert!(matches!(with(bad), Err(Error::Corrupt(_))), "{what}");
    }
    // A sentence of no days, of years, or with an item twice.
    for (what, change) in [
        ("no days", 0),
        ("years", 1),
        ("an item twice", 2),
        ("a bounty too large", 3),
        ("a thing worn twice", 4),
        ("an empty stack of jail clothes", 5),
        ("more jail clothes than there can be", 6),
        ("a hoard of worn things", 7),
        ("a thing worn that was never taken", 8),
        ("a hand holding what was not worn", 9),
    ] {
        let mut bad = fine.clone();
        let s = bad.sentence.as_mut().expect("a sentence");
        match change {
            0 => s.days = 0,
            1 => s.days = 100_000,
            2 => s.taken.push(s.taken[0]),
            3 => s.bounty.violent = MAX_BOUNTY + 1,
            4 => s.worn.push(s.worn[0]),
            5 => s.outfit[0].1 = 0,
            6 => {
                s.outfit = (0..=sky_runtime::crime::MAX_OUTFIT as u32)
                    .map(|i| (gid(0x2000 + i), 1))
                    .collect()
            }
            8 => s.worn.push(gid(0x905)),
            9 => s.hands[1] = Some(gid(0x906)),
            _ => {
                s.worn = (0..=sky_runtime::crime::MAX_TAKEN as u32)
                    .map(|i| gid(0x3000 + i))
                    .collect()
            }
        }
        assert!(matches!(with(bad), Err(Error::Corrupt(_))), "{what}");
    }
    // Days in jail past a sentence.
    let mut bad = fine.clone();
    bad.days_in_jail = 100_000;
    assert!(matches!(with(bad), Err(Error::Corrupt(_))), "days in jail");
}

/// A hostile `BRTR`: a day or experience that is not a number, a chest
/// or skill twice and more chests than there can be are refused.
#[test]
fn hostile_barter_is_refused() {
    use sky_runtime::barter::{BarterSnapshot, MAX_RESTOCKS};
    let order = world();
    let with = |barter: BarterSnapshot| {
        let mut save = SaveGame::default();
        save.runtime.barter = barter;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let fine = BarterSnapshot {
        restocked: vec![(gid(LEVER), 2.5)],
        skill_xp: vec![("speechcraft".into(), 12.0)],
    };
    assert_eq!(with(fine.clone()).expect("fine").0.runtime.barter, fine);
    for (what, bad) in [
        (
            "a day that is not a number",
            BarterSnapshot {
                restocked: vec![(gid(LEVER), f64::NAN)],
                ..Default::default()
            },
        ),
        (
            "a chest twice",
            BarterSnapshot {
                restocked: vec![(gid(LEVER), 1.0), (gid(LEVER), 2.0)],
                ..Default::default()
            },
        ),
        (
            "too many chests",
            BarterSnapshot {
                restocked: (0..=MAX_RESTOCKS as u32)
                    .map(|i| (gid(0x1000 + i), 1.0))
                    .collect(),
                ..Default::default()
            },
        ),
        (
            "negative experience",
            BarterSnapshot {
                skill_xp: vec![("speechcraft".into(), -1.0)],
                ..Default::default()
            },
        ),
        (
            "a skill twice",
            BarterSnapshot {
                skill_xp: vec![("a".into(), 1.0), ("a".into(), 2.0)],
                ..Default::default()
            },
        ),
    ] {
        assert!(matches!(with(bad), Err(Error::Corrupt(_))), "{what}");
    }
}

/// A hostile `PROG`: a level of 0 or past the cap, experience that is
/// not a number or below 0, and more perk points than there can be are
/// refused.
#[test]
fn hostile_progression_is_refused() {
    use sky_runtime::progression::{MAX_LEVEL, MAX_PERK_POINTS, ProgressionSnapshot};
    let order = world();
    let with = |p: ProgressionSnapshot| {
        let mut save = SaveGame::default();
        save.runtime.progression = p;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let mut fine = ProgressionSnapshot {
        level: 7,
        xp: 12.5,
        perk_points: 2,
        ..Default::default()
    };
    fine.locks.zones.insert(gid(LEVER), 9);
    fine.locks.references.insert(gid(LEVER), 6);
    fine.trained = 5;
    fine.legendary[4] = 2;
    assert_eq!(
        with(fine.clone()).expect("fine").0.runtime.progression,
        fine
    );
    for (what, bad) in [
        (
            "level 0",
            ProgressionSnapshot {
                level: 0,
                ..fine.clone()
            },
        ),
        (
            "past the last level",
            ProgressionSnapshot {
                level: MAX_LEVEL + 1,
                ..fine.clone()
            },
        ),
        (
            "experience of no number",
            ProgressionSnapshot {
                xp: f32::NAN,
                ..fine.clone()
            },
        ),
        (
            "negative experience",
            ProgressionSnapshot {
                xp: -1.0,
                ..fine.clone()
            },
        ),
        (
            "too many perk points",
            ProgressionSnapshot {
                perk_points: MAX_PERK_POINTS + 1,
                ..fine.clone()
            },
        ),
        (
            "more trainings than any level allows",
            ProgressionSnapshot {
                trained: 101,
                ..fine.clone()
            },
        ),
        (
            "a skill made legendary too often",
            ProgressionSnapshot {
                legendary: [101; 18],
                ..fine.clone()
            },
        ),
    ] {
        assert!(matches!(with(bad), Err(Error::Corrupt(_))), "{what}");
    }
}

/// A hostile `RSET`: an hour that is not a number or is negative, a cell
/// twice and more cells than there can be are refused.
#[test]
fn hostile_resets_are_refused() {
    use sky_runtime::cell_resets::ResetSnapshot;
    use sky_runtime::progression::MAX_LOCKS;
    let order = world();
    let with = |resets: ResetSnapshot| {
        let mut save = SaveGame::default();
        save.runtime.resets = resets;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let fine = ResetSnapshot {
        left: vec![(gid(LEVER), 2.5, true), (gid(0x900), 0.0, false)],
        events: vec![gid(LEVER), gid(0x900)],
        flagged: vec![(gid(LEVER), true), (gid(0x900), false)],
    };
    // Read back in cell order.
    let mut sorted = fine.clone();
    sorted.left.sort_by_key(|c| c.0);
    sorted.events.sort_unstable();
    sorted.flagged.sort_by_key(|c| c.0);
    assert_eq!(with(fine).expect("fine").0.runtime.resets, sorted);
    for (what, bad) in [
        (
            "an hour that is not a number",
            ResetSnapshot {
                left: vec![(gid(LEVER), f64::NAN, false)],
                ..Default::default()
            },
        ),
        (
            "an infinite hour",
            ResetSnapshot {
                left: vec![(gid(LEVER), f64::INFINITY, false)],
                ..Default::default()
            },
        ),
        (
            "a negative hour",
            ResetSnapshot {
                left: vec![(gid(LEVER), -1.0, false)],
                ..Default::default()
            },
        ),
        (
            "a cell twice",
            ResetSnapshot {
                left: vec![(gid(LEVER), 1.0, false), (gid(LEVER), 2.0, true)],
                ..Default::default()
            },
        ),
        (
            "a cell flagged twice",
            ResetSnapshot {
                flagged: vec![(gid(LEVER), false), (gid(LEVER), true)],
                ..Default::default()
            },
        ),
        (
            "a reference waiting twice",
            ResetSnapshot {
                events: vec![gid(LEVER), gid(LEVER)],
                ..Default::default()
            },
        ),
    ] {
        assert!(matches!(with(bad), Err(Error::Corrupt(_))), "{what}");
    }
    // The count is the check's own: the writer lists them all.
    let many = ResetSnapshot {
        left: (0..=MAX_LOCKS as u32)
            .map(|i| (gid(0x1000 + i), 1.0, false))
            .collect(),
        ..Default::default()
    };
    assert!(many.check().is_err());
    assert!(matches!(with(many), Err(Error::Corrupt(_))), "the decoder");
}

/// A hostile `THIF`: a pick past whole or of no number, a day that is
/// not a number, a lock or a victim twice are refused.
#[test]
fn hostile_thievery_is_refused() {
    use sky_runtime::lockpicking::LockpickSnapshot;
    use sky_runtime::pickpocket::PickpocketSnapshot;
    let order = world();
    let with = |lock: LockpickSnapshot, pick: PickpocketSnapshot| {
        let mut save = SaveGame::default();
        save.runtime.lockpicking = lock;
        save.runtime.pickpocket = pick;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let lock = LockpickSnapshot {
        health: 0.75,
        picked: vec![gid(LEVER)],
    };
    let pick = PickpocketSnapshot {
        caught: vec![(gid(LEVER), 2.0)],
    };
    let back = with(lock.clone(), pick.clone()).expect("fine").0.runtime;
    assert_eq!(back.lockpicking, lock);
    assert_eq!(back.pickpocket, pick);
    let bad_lock = |health: f32, picked: Vec<_>| LockpickSnapshot { health, picked };
    let bad_pick = |caught: Vec<_>| PickpocketSnapshot { caught };
    for (what, l, p) in [
        ("a pick past whole", bad_lock(1.5, vec![]), pick.clone()),
        (
            "a pick of no number",
            bad_lock(f32::NAN, vec![]),
            pick.clone(),
        ),
        (
            "a lock twice",
            bad_lock(1.0, vec![gid(LEVER), gid(LEVER)]),
            pick.clone(),
        ),
        (
            "a day that is not a number",
            lock.clone(),
            bad_pick(vec![(gid(LEVER), f64::INFINITY)]),
        ),
        (
            "a victim twice",
            lock.clone(),
            bad_pick(vec![(gid(LEVER), 1.0), (gid(LEVER), 2.0)]),
        ),
    ] {
        assert!(matches!(with(l, p), Err(Error::Corrupt(_))), "{what}");
    }
}

/// A hostile `CRFT`: a made form whose id is not a made one, an id
/// twice, a cost that is not a number, more effects known than an
/// ingredient has, a quality of 0, an item made from a made form are
/// refused.
#[test]
fn hostile_crafting_is_refused() {
    use sky_runtime::CREATED_PLUGIN;
    use sky_runtime::crafting::*;
    let order = world();
    let with = |c: CraftingSnapshot| {
        let mut save = SaveGame::default();
        save.runtime.crafting = c;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let made = |n: u32| sky_loadorder::GlobalFormId::new(CREATED_PLUGIN, n);
    let ench = |id, cost| CreatedEnchantment {
        id,
        weapon: false,
        effects: vec![CreatedEffect {
            effect: gid(LEVER),
            magnitude: 5.0,
            area: 0,
            duration: 0,
        }],
        cost,
        charge: 0,
    };
    let item = |id, base| CreatedItem {
        id,
        base,
        enchantment: made(1),
        charge: 0,
        name: String::new(),
        value: 1,
    };
    let fine = CraftingSnapshot {
        enchantments: vec![ench(made(1), 0.0)],
        items: vec![item(made(2), gid(LEVER))],
        tempered: vec![(gid(LEVER), gid(LEVER), vec![1])],
        ..Default::default()
    };
    assert_eq!(with(fine.clone()).expect("fine").0.runtime.crafting, fine);
    for (what, bad) in [
        (
            "not a made id",
            CraftingSnapshot {
                enchantments: vec![ench(gid(LEVER), 0.0)],
                ..Default::default()
            },
        ),
        (
            "an id twice",
            CraftingSnapshot {
                enchantments: vec![ench(made(1), 0.0), ench(made(1), 1.0)],
                ..Default::default()
            },
        ),
        (
            "a cost of no number",
            CraftingSnapshot {
                enchantments: vec![ench(made(1), f32::NAN)],
                ..Default::default()
            },
        ),
        (
            "five effects known",
            CraftingSnapshot {
                known_effects: vec![(gid(LEVER), 0x1F)],
                ..Default::default()
            },
        ),
        (
            "quality 0",
            CraftingSnapshot {
                tempered: vec![(gid(LEVER), gid(LEVER), vec![0])],
                ..Default::default()
            },
        ),
        (
            "a stack's copies twice",
            CraftingSnapshot {
                copies: vec![(gid(LEVER), gid(LEVER), vec![copy(1, 0.0)]); 2],
                ..Default::default()
            },
        ),
        (
            "a copy's charge of no number",
            CraftingSnapshot {
                copies: vec![(gid(LEVER), gid(LEVER), vec![copy(0, f32::INFINITY)])],
                ..Default::default()
            },
        ),
        (
            "an item made from itself",
            CraftingSnapshot {
                enchantments: vec![ench(made(1), 0.0)],
                items: vec![item(made(2), made(2))],
                ..Default::default()
            },
        ),
        (
            "two items made from each other",
            CraftingSnapshot {
                enchantments: vec![ench(made(1), 0.0)],
                items: vec![item(made(2), made(3)), item(made(3), made(2))],
                ..Default::default()
            },
        ),
    ] {
        assert!(matches!(with(bad), Err(Error::Corrupt(_))), "{what}");
    }
}

/// A hostile `BOOK`: a book listed twice is refused.
#[test]
fn hostile_books_are_refused() {
    use sky_runtime::books::BooksSnapshot;
    let order = world();
    let with = |read: Vec<_>| {
        let mut save = SaveGame::default();
        save.runtime.books = BooksSnapshot { read };
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let back = with(vec![gid(LEVER)]).expect("fine").0.runtime;
    assert_eq!(back.books.read, vec![gid(LEVER)]);
    assert!(matches!(
        with(vec![gid(LEVER), gid(LEVER)]),
        Err(Error::Corrupt(_))
    ));
}

/// A hostile `OWNR`: a reference given two owners is refused, and the
/// owner of one given by script comes back.
#[test]
fn hostile_owners_are_refused() {
    use sky_runtime::owners::{OwnerSnapshot, RefOwner};
    let order = world();
    let with = |refs: Vec<RefOwner>| {
        let mut save = SaveGame::default();
        save.runtime.owners = OwnerSnapshot { refs };
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let one = RefOwner {
        id: gid(LEVER),
        owner: Some(gid(MARKER)),
        rank: Some(1),
    };
    let back = with(vec![one]).expect("fine").0.runtime;
    assert_eq!(back.owners.refs, vec![one]);
    assert!(matches!(with(vec![one, one]), Err(Error::Corrupt(_))));
}

#[test]
fn hostile_player_markers_are_refused() {
    let order = world();
    let with = |position| {
        let marker = sky_runtime::PlayerMarker {
            space: gid(MARKER),
            position,
        };
        let mut save = SaveGame::default();
        save.runtime.player_marker = Some(marker);
        let bytes = sky_save::write(&save, order.load_order());
        let loaded = sky_save::read(&bytes, order.load_order());
        loaded.map(|(s, _)| (s.runtime.player_marker, marker))
    };
    let (back, marker) = with([1.0, -2.0e6, 3.0]).expect("fine");
    assert_eq!(back, Some(marker));
    for bad in [f32::NAN, f32::INFINITY, 1e30] {
        assert!(matches!(with([0.0, bad, 0.0]), Err(Error::Corrupt(_))));
    }
}

/// What the game keeps outside the runtime, for the tests below: an
/// actor sitting, a body in flight and a corpse.
fn world_state() -> sky_save::WorldState {
    use glam::{Quat, Vec3};
    use sky_ai::ActorMemory;
    use sky_ai::ProcedureKind;
    use sky_ai::furniture::{MarkerUse, Seat};
    use sky_ai::procedure::{Patrol, Phase, Procedure, Then};
    use sky_physics::{BodyState, Gait, RagdollBodyState, RagdollState};
    let seat = Seat {
        furniture: gid(LEVER),
        marker: 2,
    };
    let mut walking = Procedure::new(ProcedureKind::Patrol);
    walking.phase = Phase::Going {
        goal: Vec3::new(1.0, 2.0, 3.0),
        gait: Gait::Run,
        tolerance: 48.0,
        then: Then::Patrolled(gid(MARKER)),
    };
    walking.patrol = Some(Patrol {
        trail: vec![gid(MARKER), gid(BARE_LEVER)],
        back: true,
    });
    walking.last = Some(seat);
    walking.tries = 2;
    let mut sitting = Procedure::new(ProcedureKind::Other("Guard".into()));
    sitting.phase = Phase::Using {
        seat,
        kind: MarkerUse::Lean,
        left: Some(12.5),
    };
    sitting.seek_again = true;
    sky_save::WorldState {
        ai: vec![
            ActorMemory {
                reference: gid(BOSS),
                package: gid(START_QUEST),
                seed: 77,
                procedure: walking,
                yaw: 1.5,
                rng: 0xDEAD_BEEF,
                evaluate_in: 0.25,
                side: None,
                unseated: false,
                told: false,
                branch: None,
            },
            ActorMemory {
                reference: gid(CHILD),
                package: gid(START_QUEST),
                seed: 1,
                procedure: sitting,
                yaw: -0.5,
                rng: 3,
                evaluate_in: 0.5,
                side: Some(sky_ai::furniture::Side::Right),
                unseated: false,
                told: false,
                branch: None,
            },
        ],
        bodies: vec![BodyState {
            key: gid(LEVER).0,
            part: 1,
            position: Vec3::new(10.0, 20.0, 30.0),
            rotation: Quat::from_rotation_z(0.5),
            velocity: Vec3::new(0.0, 0.0, -300.0),
            spin: Vec3::new(1.0, 0.0, 0.0),
            asleep: false,
        }],
        ragdolls: vec![RagdollState {
            key: gid(BOSS).0,
            bodies: vec![RagdollBodyState {
                node: 4,
                position: Vec3::new(5.0, 6.0, 7.0),
                rotation: Quat::from_rotation_x(1.0),
                velocity: Vec3::ZERO,
                spin: Vec3::ZERO,
            }],
            asleep: true,
        }],
        summons: vec![sky_save::SummonState {
            creature: GlobalFormId::new(sky_runtime::CREATED_PLUGIN, 0x42),
            caster: gid(BOSS),
            left: 31.5,
        }],
        runes: vec![sky_save::RuneState {
            caster: gid(BOSS),
            spell: gid(LEVER),
            dual: true,
            at: [1.0, 2.0, 3.0],
            normal: [0.0, 0.0, 1.0],
        }],
        flights: vec![sky_ai::FlightMemory {
            reference: gid(BOSS),
            state: sky_ai::FlierState {
                yaw: 1.25,
                pitch: 0.1,
                speed: 1800.0,
                phase: sky_ai::Phase::Flying,
                time: 4.5,
                turning: -0.25,
            },
            order: sky_ai::flight::Order::Circle {
                centre: Vec3::new(100.0, 200.0, 3000.0),
                radius: 2200.0,
                clockwise: true,
            },
            source: sky_ai::flight::Source::Combat,
        }],
    }
}

#[test]
fn the_game_s_own_state_round_trips() {
    let order = world();
    let mut save = SaveGame {
        world: world_state(),
        ..Default::default()
    };
    // One who activated furniture and has no marker of it yet.
    let mut ordered = save.world.ai[0].clone();
    ordered.reference = gid(LEVER);
    ordered.procedure.order_furniture(gid(BARE_LEVER));
    ordered.procedure.ordered = Some(sky_ai::procedure::Ordered {
        furniture: gid(BARE_LEVER),
        sat: true,
    });
    save.world.ai.push(ordered);
    // Read back in reference order.
    save.world.ai.sort_by_key(|m| m.reference);
    let bytes = sky_save::write(&save, order.load_order());
    let (back, report) = sky_save::read(&bytes, order.load_order()).expect("read");
    assert_eq!(report, sky_save::ReadReport::default());
    assert_eq!(back.world, save.world);
}

#[test]
fn hostile_game_state_is_refused() {
    let order = world();
    let with = |f: &dyn Fn(&mut sky_save::WorldState)| {
        let mut save = SaveGame {
            world: world_state(),
            ..Default::default()
        };
        f(&mut save.world);
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let corrupt = |f: &dyn Fn(&mut sky_save::WorldState)| {
        let r = with(f);
        assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
    };
    corrupt(&|w| w.ai[0].yaw = f32::NAN);
    corrupt(&|w| {
        let a = w.ai[0].clone();
        w.ai.push(a);
    });
    corrupt(&|w| {
        if let Some(p) = w.ai[0].procedure.patrol.as_mut() {
            p.trail = vec![gid(MARKER); sky_ai::procedure::PATROL_TRAIL + 1];
        }
    });
    corrupt(&|w| w.bodies[0].velocity.x = f32::INFINITY);
    corrupt(&|w| w.bodies[0].part = 0x7f);
    corrupt(&|w| w.bodies[0].rotation = glam::Quat::from_xyzw(0.0, 0.0, 0.0, 0.0));
    corrupt(&|w| {
        let b = w.bodies[0];
        w.bodies.push(b);
    });
    corrupt(&|w| w.ragdolls[0].bodies[0].position.z = f32::NAN);
    corrupt(&|w| {
        let r = w.ragdolls[0].clone();
        w.ragdolls.push(r);
    });
    corrupt(&|w| {
        let b = w.ragdolls[0].bodies[0];
        w.ragdolls[0].bodies = vec![b; sky_save::MAX_RAGDOLL_BODIES + 1];
    });
    // A summon: not finite or negative time (one too long is written as
    // the longest, see the round trip test), a creature of the
    // load order (a record, not made at play), one that summoned itself,
    // one listed twice, too many.
    corrupt(&|w| w.summons[0].left = f32::NAN);
    corrupt(&|w| w.summons[0].left = -1.0);
    corrupt(&|w| w.summons[0].creature = gid(LEVER));
    corrupt(&|w| w.summons[0].caster = w.summons[0].creature);
    corrupt(&|w| {
        let s = w.summons[0];
        w.summons.push(s);
    });
    corrupt(&|w| {
        let s = w.summons[0];
        w.summons = (0..=sky_save::MAX_SUMMONS as u32)
            .map(|n| sky_save::SummonState {
                creature: GlobalFormId::new(sky_runtime::CREATED_PLUGIN, 0x100 + n),
                ..s
            })
            .collect();
    });
}

/// Flights: a phase, speed or time that is not one a flier has, a place
/// that is not finite, an actor flying twice, too many flights.
#[test]
fn a_hostile_flight_is_refused() {
    let order = world();
    let corrupt = |f: &dyn Fn(&mut sky_save::WorldState)| {
        let mut w = world_state();
        f(&mut w);
        let save = SaveGame {
            world: w,
            ..Default::default()
        };
        let bytes = sky_save::write(&save, order.load_order());
        assert!(
            sky_save::read(&bytes, order.load_order()).is_err(),
            "a hostile flight was taken"
        );
    };
    corrupt(&|w| w.flights[0].state.speed = f32::NAN);
    corrupt(&|w| w.flights[0].state.speed = -1.0);
    corrupt(&|w| w.flights[0].state.speed = 1.0e9);
    corrupt(&|w| w.flights[0].state.time = 1.0e9);
    corrupt(&|w| w.flights[0].state.yaw = f32::INFINITY);
    corrupt(&|w| {
        w.flights[0].order = sky_ai::flight::Order::Hover {
            at: glam::Vec3::new(f32::NAN, 0.0, 0.0),
        }
    });
    corrupt(&|w| {
        w.flights[0].order = sky_ai::flight::Order::FlyTo {
            goal: glam::Vec3::new(1.0e12, 0.0, 0.0),
        }
    });
    corrupt(&|w| {
        w.flights[0].order = sky_ai::flight::Order::Circle {
            centre: glam::Vec3::ZERO,
            radius: -5.0,
            clockwise: false,
        }
    });
    corrupt(&|w| {
        w.flights[0].order = sky_ai::flight::Order::Land {
            at: glam::Vec3::ZERO,
            heading: 1.0e9,
        }
    });
    corrupt(&|w| {
        w.flights[0].order = sky_ai::flight::Order::Land {
            at: glam::Vec3::ZERO,
            heading: f32::NAN,
        }
    });
    corrupt(&|w| {
        let f = w.flights[0];
        w.flights.push(f);
    });
    corrupt(&|w| {
        let f = w.flights[0];
        w.flights = (0..=sky_ai::flight::MAX_FLIGHTS as u32)
            .map(|n| sky_ai::FlightMemory {
                reference: gid(0x1000 + n),
                ..f
            })
            .collect();
    });
}

#[test]
fn a_cart_tied_twice_or_nowhere_is_refused() {
    use sky_runtime::tether::{MAX_TETHERS, Tether, Trail};
    let order = world();
    let trail = Trail {
        hitch: [0.0; 2],
        carry: 0.0,
        front: [0.0; 2],
        back: [0.0; 2],
        spin: [0.0; 2],
    };
    let tie = |cart: u32, trail: Trail| {
        let t = Tether {
            horse: gid(MARKER),
            held: false,
            trail: Some(trail),
        };
        (gid(cart), t)
    };
    let nan = Trail {
        front: [f32::NAN, 0.0],
        ..trail
    };
    let many = (0..=MAX_TETHERS as u32).map(|n| tie(0x1000 + n, trail));
    for tethers in [
        vec![tie(0x900, trail), tie(0x900, trail)],
        vec![tie(0x900, nan)],
        many.collect(),
    ] {
        let mut save = SaveGame::default();
        save.runtime.tethers = tethers;
        let bytes = sky_save::write(&save, order.load_order());
        let r = sky_save::read(&bytes, order.load_order());
        assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
    }
}

#[test]
fn riders_twice_on_themselves_or_too_many_are_refused() {
    use sky_runtime::vehicle::MAX_RIDERS;
    let order = world();
    let ride = |rider: u32| (gid(rider), gid(MARKER));
    for riders in [
        vec![ride(0x900), ride(0x900)],
        vec![(gid(0x900), gid(0x900))],
        (0..=MAX_RIDERS as u32).map(|n| ride(0x1000 + n)).collect(),
    ] {
        let mut save = SaveGame::default();
        save.runtime.riders = riders;
        let bytes = sky_save::write(&save, order.load_order());
        let r = sky_save::read(&bytes, order.load_order());
        assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
    }
}

#[test]
fn cart_idles_twice_too_long_or_too_many_are_refused() {
    use sky_runtime::vehicle::{MAX_CART_IDLE, MAX_RIDERS};
    let order = world();
    let idle = |rider: u32| (gid(rider), "IdleCartDriverIdle".to_owned());
    for idles in [
        vec![idle(0x900), idle(0x900)],
        vec![(gid(0x900), "x".repeat(MAX_CART_IDLE + 1))],
        (0..=MAX_RIDERS as u32).map(|n| idle(0x1000 + n)).collect(),
    ] {
        let mut save = SaveGame::default();
        save.runtime.cart_idles = idles;
        let bytes = sky_save::write(&save, order.load_order());
        let r = sky_save::read(&bytes, order.load_order());
        assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
    }
}

#[test]
fn every_section_listed_twice_is_refused() {
    let order = world();
    let mut save = SaveGame {
        world: world_state(),
        ..Default::default()
    };
    save.player = Some(sky_save::PlayerState {
        space: sky_save::Space::Interior(gid(0x900)),
        position: [0.0; 3],
        yaw: 0.0,
        pitch: 0.0,
        flying: false,
        drawn: false,
        third_person: false,
    });
    let names: Vec<&str> = std::iter::once("PLYR")
        .chain(["PVM_", "RUNT"])
        .chain(
            sky_save::OPTIONAL_SECTIONS
                .iter()
                .map(|t| std::str::from_utf8(t).expect("tag")),
        )
        .collect();
    for name in names {
        let tag: [u8; 4] = name.as_bytes().try_into().expect("four bytes");
        let bytes = if sky_save::OPTIONAL_SECTIONS.contains(&tag) {
            sky_save::write_with_section_copies(&save, &["Test.esm"], &[(tag, 2)])
        } else {
            sky_save::write_with_doubled(&save, &["Test.esm"], tag)
        };
        let r = sky_save::read(&bytes, order.load_order());
        assert!(
            matches!(&r, Err(Error::Corrupt(m)) if m.contains(name)),
            "{name}: {r:?}"
        );
    }
}

/// A save listing many waits on sounds: each wait finds its play by
/// instance, so restoring stays linear (a scan per wait took minutes on a
/// file of a few MiB).
#[test]
fn many_sound_waits_restore_in_linear_time() {
    const N: i32 = 200_000;
    let w = world();
    let mut save = SaveGame::default();
    save.runtime.sound_waiting = (0..N).map(|i| (i, i as u64 + 1)).collect();
    // Listed backwards; the reader sorts them.
    save.runtime.sound_plays = (0..N)
        .rev()
        .map(|instance| sky_runtime::SoundPlay {
            instance,
            sound: gid(MARKER),
            source: None,
        })
        .collect();
    let bytes = sky_save::write(&save, w.load_order());
    let (back, _) = sky_save::read(&bytes, w.load_order()).expect("read");
    assert_eq!(back.runtime.sound_plays.len(), N as usize);
    let (mut rt, _) = runtime_over(w);
    let t = cpu_time::ThreadTime::now();
    rt.restore(&back.runtime);
    let took = t.elapsed();
    // A marker is not a sound: every wait returns at once.
    assert!(rt.take_sound_requests().is_empty());
    assert!(took < Duration::from_secs(5), "restore took {took:?}");
}

/// Shouts (`SHOU`) round trip; a save without the section has none; an
/// actor with two voice slots or two recoveries, or a recovery that is
/// not a time, is refused.
#[test]
fn shouts_round_trip_and_a_hostile_shou_is_refused() {
    let order = world();
    let mut save = SaveGame::default();
    save.runtime.shouts = sky_runtime::shouts::ShoutSnapshot {
        known: vec![gid(MARKER_BASE), gid(LEVER_BASE)],
        unlocked: vec![gid(MARKER_BASE)],
        equipped: vec![(gid(BOSS), gid(KEYWORD))],
        recovery: vec![(gid(BOSS), 4.5)],
    };
    let bytes = sky_save::write(&save, order.load_order());
    let (back, _) = sky_save::read(&bytes, order.load_order()).expect("reads");
    assert_eq!(back.runtime.shouts, save.runtime.shouts);

    let old = sky_save::write_without(&save, &["Test.esm"], &[*b"SHOU"]);
    let (back, report) = sky_save::read(&old, order.load_order()).expect("an older save");
    assert_eq!(back.runtime.shouts, Default::default());
    assert!(report.unknown_sections.is_empty());

    let refused = |shouts: sky_runtime::shouts::ShoutSnapshot| {
        let mut s = SaveGame::default();
        s.runtime.shouts = shouts;
        let bytes = sky_save::write(&s, order.load_order());
        let r = sky_save::read(&bytes, order.load_order());
        assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
    };
    refused(sky_runtime::shouts::ShoutSnapshot {
        equipped: vec![(gid(BOSS), gid(KEYWORD)), (gid(BOSS), gid(GLOB))],
        ..Default::default()
    });
    refused(sky_runtime::shouts::ShoutSnapshot {
        recovery: vec![(gid(BOSS), 1.0), (gid(BOSS), 2.0)],
        ..Default::default()
    });
    refused(sky_runtime::shouts::ShoutSnapshot {
        recovery: vec![(gid(BOSS), f32::NAN)],
        ..Default::default()
    });
}

/// Powers used (`PWRS`) round trip; a save without the section has every
/// power ready; one listed twice or at no hour is refused.
#[test]
fn powers_used_round_trip_and_a_hostile_pwrs_is_refused() {
    let order = world();
    let mut save = SaveGame::default();
    save.runtime.powers_used = vec![(gid(KEYWORD), 30.5)];
    let bytes = sky_save::write(&save, order.load_order());
    let (back, _) = sky_save::read(&bytes, order.load_order()).expect("reads");
    assert_eq!(back.runtime.powers_used, save.runtime.powers_used);

    let old = sky_save::write_without(&save, &["Test.esm"], &[*b"PWRS"]);
    let (back, _) = sky_save::read(&old, order.load_order()).expect("an older save");
    assert!(back.runtime.powers_used.is_empty());

    for bad in [
        vec![(gid(KEYWORD), 1.0), (gid(KEYWORD), 2.0)],
        vec![(gid(KEYWORD), f64::NAN)],
        vec![(gid(KEYWORD), -1.0)],
    ] {
        save.runtime.powers_used = bad;
        let bytes = sky_save::write(&save, order.load_order());
        let r = sky_save::read(&bytes, order.load_order());
        assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
    }
}

/// A hostile `SPCH`: an actor twice in a list is refused (a list is
/// read in any order, so the duplicate is what shows).
#[test]
fn hostile_speech_marks_are_refused() {
    use sky_runtime::speech::SpeechSnapshot;
    let order = world();
    let with = |s: SpeechSnapshot| {
        let mut save = SaveGame::default();
        save.runtime.speech = s;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let fine = SpeechSnapshot {
        bribed: vec![gid(LEVER)],
        intimidated: vec![gid(LEVER)],
    };
    let back = with(fine.clone()).expect("fine").0.runtime;
    assert_eq!(back.speech, fine);
    for (what, s) in [
        (
            "a bribed actor twice",
            SpeechSnapshot {
                bribed: vec![gid(LEVER), gid(LEVER)],
                intimidated: vec![],
            },
        ),
        (
            "an intimidated actor twice",
            SpeechSnapshot {
                bribed: vec![],
                intimidated: vec![gid(LEVER), gid(LEVER)],
            },
        ),
    ] {
        assert!(s.check().is_err(), "{what}");
        assert!(matches!(with(s), Err(Error::Corrupt(_))), "{what}");
    }
}

/// A hostile `SCNE`: a scene twice, a phase or an action out of range,
/// actions out of order and timers that are not seconds are refused.
#[test]
fn hostile_scenes_are_refused() {
    use sky_runtime::scenes::{MAX_ACTIONS, MAX_HELD, MAX_PHASES, PlayingSnapshot, SceneSnapshot};
    let order = world();
    let with = |s: SceneSnapshot| {
        let mut save = SaveGame::default();
        save.runtime.scenes = s;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let fine = PlayingSnapshot {
        scene: gid(LEVER),
        began: true,
        phase: 1,
        begun: true,
        done: vec![0, 4],
        timers: vec![(2, 3.0)],
        after: Vec::new(),
        without: vec![2],
        asked: vec![(5, false)],
    };
    let one = |p: PlayingSnapshot| SceneSnapshot {
        playing: vec![p],
        ..Default::default()
    };
    let back = with(one(fine.clone())).expect("fine").0.runtime;
    assert_eq!(back.scenes, one(fine.clone()));
    let bad = [
        (
            "too many fragments waited for",
            PlayingSnapshot {
                after: vec![1; MAX_HELD + 1],
                ..fine.clone()
            },
        ),
        (
            "a phase past the limit",
            PlayingSnapshot {
                phase: MAX_PHASES as u32,
                ..fine.clone()
            },
        ),
        (
            "actions out of order",
            PlayingSnapshot {
                done: vec![4, 0],
                ..fine.clone()
            },
        ),
        (
            "an action twice",
            PlayingSnapshot {
                done: vec![4, 4],
                ..fine.clone()
            },
        ),
        (
            "an action past the limit",
            PlayingSnapshot {
                done: vec![MAX_ACTIONS as u32],
                ..fine.clone()
            },
        ),
        (
            "a timer that is not a number",
            PlayingSnapshot {
                timers: vec![(2, f32::NAN)],
                ..fine.clone()
            },
        ),
        (
            "a negative timer",
            PlayingSnapshot {
                timers: vec![(2, -1.0)],
                ..fine.clone()
            },
        ),
        (
            "a huge timer",
            PlayingSnapshot {
                timers: vec![(2, 1e12)],
                ..fine.clone()
            },
        ),
        (
            "answers out of order",
            PlayingSnapshot {
                asked: vec![(5, true), (3, false)],
                ..fine.clone()
            },
        ),
        (
            "an answer past the limit",
            PlayingSnapshot {
                asked: vec![(MAX_ACTIONS as u32, true)],
                ..fine.clone()
            },
        ),
        (
            "an action done and asked",
            PlayingSnapshot {
                asked: vec![(4, true)],
                ..fine.clone()
            },
        ),
        (
            "an action done and on a timer",
            PlayingSnapshot {
                timers: vec![(4, 1.0)],
                ..fine.clone()
            },
        ),
    ];
    for (what, p) in bad {
        let s = one(p);
        assert!(s.check().is_err(), "{what}");
        assert!(matches!(with(s), Err(Error::Corrupt(_))), "{what}");
    }
    let twice = SceneSnapshot {
        playing: vec![fine.clone(), fine.clone()],
        ..Default::default()
    };
    assert!(matches!(with(twice), Err(Error::Corrupt(_))));
    let waiting = SceneSnapshot {
        starting: vec![fine.scene, fine.scene],
        ..Default::default()
    };
    assert!(matches!(with(waiting), Err(Error::Corrupt(_))));
}

/// A hostile `STMG`: entries twice or out of order, a start time that is
/// not a number, a round with a quest twice and too many entries are
/// refused.
#[test]
fn hostile_story_memory_is_refused() {
    use sky_runtime::story::{MAX_SAVED, StoryEvent, StorySnapshot};
    let order = world();
    let with = |s: StorySnapshot| {
        let mut save = SaveGame::default();
        save.runtime.story = s;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let (a, b) = (gid(LEVER), gid(CHILD));
    let (lo, hi) = (a.min(b), a.max(b));
    let fine = StorySnapshot {
        started: vec![(lo, 1.0), (hi, 2.0)],
        rounds: vec![(lo, vec![lo, hi])],
        events: vec![(lo, StoryEvent::new(*b"ADIA"))],
    };
    assert_eq!(with(fine.clone()).expect("fine").0.runtime.story, fine);
    // Out of order: what a plugin order that changed does; read in order.
    let mut s = fine.clone();
    s.started = vec![(hi, 2.0), (lo, 1.0)];
    s.rounds[0].1 = vec![hi, lo];
    s.events = vec![
        (hi, StoryEvent::new(*b"ADIA")),
        (lo, StoryEvent::new(*b"ADIA")),
    ];
    assert!(s.check().is_err());
    let back = with(s).expect("sorted on a read").0.runtime.story;
    assert_eq!(back.started, fine.started);
    assert_eq!(back.rounds, fine.rounds);
    assert_eq!(
        back.events.iter().map(|e| e.0).collect::<Vec<_>>(),
        [lo, hi]
    );
    let mut bad = Vec::new();
    let mut s = fine.clone();
    s.started = vec![(lo, 1.0), (lo, 2.0)];
    bad.push(("a start twice", s));
    let mut s = fine.clone();
    s.started[0].1 = f64::INFINITY;
    bad.push(("a start time that is not a number", s));
    let mut s = fine.clone();
    s.rounds[0].1 = vec![lo, lo];
    bad.push(("a quest twice in a round", s));
    let mut s = fine.clone();
    s.events = (0..=MAX_SAVED as u32)
        .map(|i| {
            (
                sky_loadorder::GlobalFormId::new(0, i + 1),
                StoryEvent::new(*b"ADIA"),
            )
        })
        .collect();
    bad.push(("too many events", s));
    for (what, s) in bad {
        assert!(s.check().is_err(), "{what}");
        assert!(matches!(with(s), Err(Error::Corrupt(_))), "{what}");
    }
}

/// A quest's journal log with an entry twice or with too many entries is
/// refused.
#[test]
fn a_hostile_quest_log_is_refused() {
    let order = world();
    let with = |log: Vec<(u16, u16)>| {
        let mut save = SaveGame::default();
        let quest = sky_runtime::quest::QuestState {
            log,
            ..Default::default()
        };
        save.runtime.quests = vec![(gid(LEVER), quest)];
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let fine = vec![(10, 0), (0, 1), (10, 1)];
    assert_eq!(
        with(fine.clone()).expect("fine").0.runtime.quests[0].1.log,
        fine
    );
    let many = (0..=sky_runtime::quest::MAX_LOG as u16)
        .map(|i| (i, 0))
        .collect();
    for bad in [vec![(10, 0), (10, 0)], many] {
        assert!(matches!(with(bad), Err(Error::Corrupt(_))));
    }
}

/// `PIDL`: an actor's part in an idle played together comes back, and a
/// list the game could not have written is refused.
#[test]
fn held_idles_round_trip_and_hostile_ones_are_refused() {
    use sky_runtime::scene_idles::{HeldIdle, MAX_HELD_IDLES, MAX_IDLE_EVENT};
    let order = world();
    let part = |actor, event: &str| HeldIdle {
        actor,
        leader: gid(BOSS),
        event: event.into(),
    };
    let with = |held_idles: Vec<HeldIdle>| {
        let mut save = SaveGame::default();
        save.runtime.held_idles = held_idles;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let fine = vec![part(gid(LEVER), "IdleWave"), part(gid(BOSS), "IdleWave")];
    let back = with(fine.clone()).expect("fine").0.runtime;
    assert_eq!(back.held_idles.len(), 2);
    assert!(fine.iter().all(|p| back.held_idles.contains(p)));

    let long = "x".repeat(MAX_IDLE_EVENT + 1);
    let many = (0..=MAX_HELD_IDLES as u32)
        .map(|i| part(gid(0x900 + i), "IdleWave"))
        .collect();
    for hostile in [
        vec![part(gid(LEVER), "a"), part(gid(LEVER), "b")],
        vec![part(gid(LEVER), &long)],
        many,
    ] {
        let r = with(hostile);
        assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
    }
}

/// `ANRG`: the scripts' animation events come back, and a list the game
/// could not have written is refused.
#[test]
fn animation_registrations_round_trip_and_hostile_ones_are_refused() {
    use sky_runtime::AnimationRegistration;
    use sky_runtime::anim_events::MAX_ANIMATION_REGISTRATIONS;
    let order = world();
    let one = |event: &str| AnimationRegistration {
        owner: sky_runtime::form_handle(gid(LEVER)),
        script: "LeverScript".into(),
        sender: gid(BOSS),
        event: event.into(),
    };
    let with = |anim_registrations: Vec<AnimationRegistration>| {
        let mut save = SaveGame::default();
        save.runtime.anim_registrations = anim_registrations;
        let bytes = sky_save::write(&save, order.load_order());
        sky_save::read(&bytes, order.load_order())
    };
    let fine = vec![one("FlightLanding"), one("TowerLandImpact")];
    assert_eq!(
        with(fine.clone())
            .expect("fine")
            .0
            .runtime
            .anim_registrations,
        fine
    );
    // A name too long to read is not written.
    let long = "x".repeat(600);
    let back = with(vec![one(&long)]).expect("skipped").0.runtime;
    assert!(back.anim_registrations.is_empty());
    let many = (0..=MAX_ANIMATION_REGISTRATIONS)
        .map(|i| one(&format!("e{i}")))
        .collect();
    for hostile in [vec![one("a"), one("A")], many] {
        let r = with(hostile);
        assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
    }
}
