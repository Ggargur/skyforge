//! The packages' interrupt flags over the real data: nobody in Helgen's
//! square who is told to be quiet speaks on its own, and Whiterun's
//! townsfolk still greet by day.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use sky_game::boot::{GameLog, boot};
use sky_loadorder::GlobalFormId;
use sky_records::package::interrupt;
use sky_records::{Pack, RecordView};
use sky_runtime::ambient::{Mood, Nearby};
use sky_vfs::Vfs;
use sky_world::World;

use crate::execution_real::lined_up;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

/// The `PKDT` interrupt flags of a package.
fn flags(world: &World<'_>, package: GlobalFormId) -> u16 {
    world
        .with_record(package, |_, body| {
            let p = Pack::decode(body, false).expect("PACK");
            p.general.expect("PKDT").interrupt_flags
        })
        .expect("record")
        .expect("body")
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_square_of_the_opening_is_not_greeted_or_chattered_in_against_its_packages() {
    let Some(data) = data_dir() else { return };
    let mut r = lined_up(&data);
    let world = sky_world::World::open(
        &data,
        &[
            "Skyrim.esm",
            "Update.esm",
            "Dawnguard.esm",
            "HearthFires.esm",
            "Dragonborn.esm",
        ],
    )
    .expect("world");
    // Twenty seconds in the square.
    let mut speaking = Vec::new();
    let mut quiet = BTreeSet::new();
    let quiet_bits = interrupt::HELLOS_TO_PLAYER | interrupt::IDLE_CHATTER;
    for _ in 0..1200 {
        r.step(&Default::default());
        let rt = r.session.runtime().expect("scripts");
        let player = glam::Vec3::from(rt.position(rt.player()).expect("placed"));
        // A line that starts: one being said may outlast its package.
        let now = rt.ambient_speaking();
        for &a in now.iter().filter(|a| !speaking.contains(*a)) {
            let package = rt.current_package(a);
            let may = package.map_or(quiet_bits, |p| flags(&world, p) & quiet_bits);
            assert!(may != 0, "{a:?} speaks in package {package:?}");
        }
        speaking = now;
        let ai = r.session.ai().expect("AI");
        for a in ai.driver.ai.actors().iter().map(|a| a.reference) {
            let near = rt
                .position(a)
                .is_some_and(|p| glam::Vec3::from(p).distance(player) < 500.0);
            let silent = rt
                .current_package(a)
                .is_some_and(|p| flags(&world, p) & quiet_bits == 0);
            if near && silent && !rt.is_dead(a) {
                quiet.insert(a);
            }
        }
    }
    eprintln!("{} near actors told to be quiet", quiet.len());
    assert!(quiet.len() >= 5, "{quiet:?}");
}

/// Twelve people of Whiterun and Riverwood at noon, each with the package
/// its schedule and conditions choose: those whose package allows hellos
/// greet the player, and that is nearly all of them.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_townsfolk_still_greet_by_day() {
    let Some(data) = data_dir() else { return };
    let world = Arc::new(
        World::open(
            &data,
            &[
                "Skyrim.esm",
                "Update.esm",
                "Dawnguard.esm",
                "HearthFires.esm",
                "Dragonborn.esm",
            ],
        )
        .expect("world"),
    );
    let archives = [
        "Skyrim - Misc.bsa",
        "Update.bsa",
        "Dawnguard.bsa",
        "Dragonborn.bsa",
    ];
    let vfs = Vfs::builder()
        .archives(archives.iter().map(|n| data.join(n)).filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let log = GameLog::new(None).expect("log");
    let mut rt = boot(Arc::clone(&world), Arc::new(vfs), log)
        .expect("startup")
        .runtime;
    for _ in 0..20 {
        rt.run_ops(1_000_000);
    }
    let g = |local| GlobalFormId::new(0, local);
    // `GameHour`.
    rt.set_global(g(0x38), 12.5);
    let noon = sky_ai::GameTime {
        month: 7,
        date: 17,
        weekday: 0,
        hour: 12.5,
    };
    let people = [
        ("Belethor", 0x1a672, 0x13ba1),
        ("Ysolda", 0x1a69a, 0x13bab),
        ("Nazeem", 0x1a6a4, 0x13bbf),
        ("Adrianne", 0x1a67c, 0x13bb9),
        ("Hulda", 0x1a66e, 0x13ba3),
        ("Heimskr", 0x1a682, 0x13bac),
        ("Carlotta", 0x1a675, 0x13b99),
        ("Arcadia", 0x1a66d, 0x13ba4),
        ("Alvor", 0x13482, 0x13475),
        ("Delphine", 0x13485, 0x13478),
        ("Lucan", 0x13487, 0x1347a),
        ("Gerdur", 0x13489, 0x1347c),
    ];
    let mut greeted = Vec::new();
    for (name, reference, base) in people {
        let (reference, base) = (g(reference), g(base));
        let package = sky_game::ai::actor_packages(&world, base, reference)
            .into_iter()
            .find(|p| p.scheduled(&noon) && rt.conditions_pass(reference, &p.conditions))
            .unwrap_or_else(|| panic!("{name} runs nothing at noon"));
        rt.package_changed(reference, None, Some(package.id));
        rt.ambient_update(
            0.25,
            &[Nearby {
                actor: reference,
                distance: 100.0,
                sees_player: true,
                mood: Mood::Calm,
                at: [0.0; 3],
                overrides: package.allow.interrupts,
            }],
        );
        let lines = rt.take_say_requests();
        let said = !lines.is_empty();
        for s in lines {
            rt.say_finished(s.id);
        }
        let allowed = flags(&world, package.id) & interrupt::HELLOS_TO_PLAYER != 0;
        eprintln!("{name}: {} allows {allowed} said {said}", package.edid);
        // Allowed, it may still have no line now.
        assert!(allowed || !said, "{name} greets in {}", package.edid);
        greeted.extend(said.then_some(name));
    }
    assert!(greeted.len() >= 8, "{greeted:?}");
}
