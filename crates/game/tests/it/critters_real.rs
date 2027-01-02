//! The critters by Riverwood's bridge: they appear, a caught one gives its
//! ingredient, and visits leave no references behind.

use glam::Vec3;
use sky_loadorder::GlobalFormId;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// The moths and butterflies the spawners there make.
const CRITTERS: [u32; 4] = [0x2221E, 0x22219, 0xB97AF, 0xC2D3F];
const BRIDGE: Vec3 = Vec3::new(21700.0, -37500.0, 200.0);

fn id(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

/// The references made at play that the runtime still keeps, and the
/// enabled critters among them.
fn made(r: &mut Headless) -> (usize, Vec<GlobalFormId>) {
    let rt = r.session.runtime_mut().expect("a runtime");
    let made: Vec<_> = (rt.snapshot().refs.iter())
        .map(|s| s.id)
        .filter(|i| i.plugin_index() == sky_runtime::CREATED_PLUGIN)
        .collect();
    let critters = (made.iter().copied())
        .filter(|&i| {
            rt.base_of(i).is_some_and(|b| CRITTERS.map(id).contains(&b)) && !rt.is_disabled(i)
        })
        .collect();
    (made.len(), critters)
}

fn carried(r: &mut Headless) -> u32 {
    let rt = r.session.runtime_mut().expect("a runtime");
    let player = rt.player();
    (rt.snapshot().inventories.iter())
        .filter(|i| i.holder == player)
        .flat_map(|i| i.items.iter().map(|i| i.1))
        .sum()
}

#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn the_insects_by_the_riverwood_bridge_appear_are_caught_and_do_not_pile_up() {
    let Some(mut r) = start(Place::Spot("Tamriel", BRIDGE), |c| {
        let log = std::env::temp_dir().join("critters_scripts.log");
        c.scripts = Some(sky_game::boot::GameLog::new(Some(&log)).expect("log"));
    }) else {
        return;
    };
    r.console("set gamehour to 10");
    r.console("fw 81a");
    r.wait(1800);
    let (first, critters) = made(&mut r);
    eprintln!("{first} made references, {} critters shown", critters.len());
    assert!(!critters.is_empty(), "no moth or butterfly appears");

    // They fly: `TranslateTo` moves them.
    let places = |r: &mut Headless| -> Vec<Option<[f32; 3]>> {
        let rt = r.session.runtime_mut().expect("a runtime");
        critters.iter().map(|&i| rt.position(i)).collect()
    };
    let was = places(&mut r);
    r.wait(900);
    let moved = (was.iter().zip(places(&mut r)))
        .filter(|(a, b)| b.is_some() && **a != *b)
        .count();
    eprintln!("{moved} of {} moved", critters.len());
    assert!(moved > 0, "no critter moves");
    let critters = made(&mut r).1;

    let before = carried(&mut r);
    let rt = r.session.runtime_mut().expect("a runtime");
    let (caught, player) = (critters[0], rt.player());
    rt.activate(caught, Some(player));
    r.wait(180);
    assert!(carried(&mut r) > before, "the caught one gave nothing");
    let rt = r.session.runtime_mut().expect("a runtime");
    assert!(
        rt.position(caught).is_none(),
        "the caught one is still kept"
    );

    let mut counts = Vec::new();
    for _ in 0..4 {
        r.console("coc QASmoke");
        r.wait(900);
        let away = made(&mut r).0;
        r.console("coc Riverwood");
        r.console("set gamehour to 10");
        r.wait(900);
        counts.push((away, made(&mut r).0));
    }
    eprintln!("made references kept (away, back): {counts:?}");
    assert!(counts[3].1 <= counts[1].1 + 5, "{counts:?}");
}
