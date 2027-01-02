//! `LCTN` lists merged over every version of the record: an `RC..` list
//! removes entries of earlier versions only.
use crate::common;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_runtime::{LocationEnablePoint, UniqueActor};

const LOC: u32 = 0x800;
const TYPE: u32 = 0x810;
const A: u32 = 0xA01;
const B: u32 = 0xA02;
const C: u32 = 0xA03;
const X: u32 = 0xA04;
const N1: u32 = 0xB01;
const N2: u32 = 0xB02;
const N3: u32 = 0xB03;
const E1: u32 = 0xC01;
const E2: u32 = 0xC02;
const PARENT: u32 = 0x801;

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// `LCSR`/`ACSR` entries: (ref type, reference, cell, grid).
fn specials(refs: &[u32]) -> Vec<u8> {
    refs.iter()
        .flat_map(|&r| [words(&[TYPE, r, 0x900]), vec![0; 4]].concat())
        .collect()
}

/// `LCPR`/`ACPR` entries: (reference, cell, grid).
fn persistents(refs: &[u32]) -> Vec<u8> {
    refs.iter()
        .flat_map(|&r| [words(&[r, 0x900]), vec![0; 4]].concat())
        .collect()
}

/// `LCUN`/`ACUN` entries: (npc, actor, location).
fn uniques(npcs: &[u32]) -> Vec<u8> {
    npcs.iter()
        .flat_map(|&n| words(&[n, n + 0x100, LOC]))
        .collect()
}

/// `LCEP`/`ACEP` entries: (reference, parent, flags).
fn enable_points(refs: &[(u32, u8)]) -> Vec<u8> {
    refs.iter()
        .flat_map(|&(r, f)| [words(&[r, PARENT]), vec![f, 0, 0, 0]].concat())
        .collect()
}

fn version(masters: &[&str], subs: &[Vec<u8>]) -> Vec<u8> {
    let mut f = tes4(1, 0, masters, None);
    let mut body = sub(b"EDID", &zstr("Loc"));
    for s in subs {
        body.extend(s.clone());
    }
    f.extend(group(*b"LCTN", 0, &record(b"LCTN", 0, LOC, &body)));
    f
}

fn runtime() -> sky_runtime::Runtime {
    // Defining plugin; an override that removes and adds; one that adds
    // back what was removed.
    let base = version(
        &[],
        &[
            sub(b"LCSR", &specials(&[A, B])),
            sub(b"LCPR", &persistents(&[A, B])),
            sub(b"LCUN", &uniques(&[N1, N2])),
            sub(b"LCEP", &enable_points(&[(E1, 1)])),
            sub(b"PNAM", &words(&[PARENT])),
        ],
    );
    let second = version(
        &["Base.esm"],
        &[
            // X is added and removed in the same version: it stays, as
            // RC.. only reaches entries of earlier versions.
            sub(b"RCSR", &words(&[A, X])),
            sub(b"ACSR", &specials(&[C, X])),
            sub(b"RCPR", &words(&[A, X])),
            sub(b"ACPR", &persistents(&[C, X])),
            sub(b"RCUN", &words(&[N1, N3])),
            sub(b"ACUN", &uniques(&[N3])),
            sub(b"ACEP", &enable_points(&[(E2, 2)])),
        ],
    );
    let third = version(
        &["Base.esm"],
        &[
            sub(b"ACSR", &specials(&[A])),
            sub(b"ACPR", &persistents(&[A])),
            sub(b"ACUN", &uniques(&[N1])),
        ],
    );
    let world = world_of(vec![
        ("Base.esm", base),
        ("Second.esm", second),
        ("Third.esm", third),
    ]);
    runtime_over(world).0
}

fn g(local: u32) -> GlobalFormId {
    gid(local)
}

#[test]
fn rc_lists_remove_only_entries_of_earlier_versions() {
    let rt = runtime();
    let lists = rt.location_lists(g(LOC)).expect("a location");
    // A is removed by the second version and added back by the third; X
    // is added and removed by the second, so it stays.
    assert_eq!(
        lists.special,
        [
            (g(TYPE), g(B)),
            (g(TYPE), g(C)),
            (g(TYPE), g(X)),
            (g(TYPE), g(A)),
        ]
    );
    assert_eq!(lists.persistent, [g(B), g(C), g(X), g(A)]);
    let npcs: Vec<_> = lists.unique.iter().map(|u| u.npc).collect();
    assert_eq!(npcs, [g(N2), g(N3), g(N1)]);
    assert_eq!(
        lists.unique[0],
        UniqueActor {
            npc: g(N2),
            actor: Some(g(N2 + 0x100)),
            location: Some(g(LOC)),
        }
    );
    // There is no removed list for enable points: they accumulate.
    assert_eq!(
        lists.enable_points,
        [
            LocationEnablePoint {
                reference: g(E1),
                parent: Some(g(PARENT)),
                flags: 1
            },
            LocationEnablePoint {
                reference: g(E2),
                parent: Some(g(PARENT)),
                flags: 2
            },
        ]
    );
    assert_eq!(lists.parent, Some(g(PARENT)));
}

#[test]
fn location_lists_of_a_non_location_is_none() {
    let rt = runtime();
    assert!(rt.location_lists(g(0x7777)).is_none());
}
