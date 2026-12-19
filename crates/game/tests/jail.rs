//! The law in jail ([`sky_game::crime::Law::serve`]): arriving in the
//! cell, serving the sentence by sleeping, escaping, and a load in the
//! middle. A synthetic world (the door fixture and a faction whose jail
//! marker is the town's inn door, as vanilla's markers link into their
//! jails); no game data.

use std::sync::Arc;

use sky_esp::testutil::{group, tes4};
use sky_game::combat::Combat;
use sky_game::crime::{ESCAPE_AFTER, Law, LawEvent, Notice};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_world::World;
use sky_world::testutil::{self as fx, doors_plugin, world_of};

const FACTION: u32 = 0x0100_0B00;
const CHEST: u32 = 0x0100_0C01;
const DT: f32 = 1.0 / 60.0;

fn plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Doors.esm"], None);
    f.extend(group(
        *b"FACT",
        0,
        &sky_world::perk_fixture::crime_faction_with(
            FACTION,
            "CrimeFactionWatch",
            0,
            Some(fx::TOWN_INN_DOOR),
            None,
            Some(CHEST),
        ),
    ));
    f
}

struct Jail {
    world: Arc<World<'static>>,
    rt: Runtime,
    law: Law,
    combat: Combat,
    faction: GlobalFormId,
    /// The cell the inn door leads to: the jail.
    cell: GlobalFormId,
}

fn jail() -> Jail {
    let world =
        world_of(vec![("Doors.esm", doors_plugin()), ("Watch.esp", plugin())]).expect("world");
    let mut rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        MemoryLog::default(),
    );
    rt.start_new_game().expect("startup");
    let cell = world
        .reference_cell(fx::gid(fx::INN_FRONT_DOOR))
        .expect("the inn");
    Jail {
        world,
        rt,
        law: Law::default(),
        combat: Combat::default(),
        faction: GlobalFormId::new(1, FACTION & 0xFF_FFFF),
        cell,
    }
}

impl Jail {
    /// The player has a bounty of 150 and a potion, and is jailed.
    fn jailed(&mut self) -> GlobalFormId {
        let potion = GlobalFormId::new(0, 0x3EADD);
        let me = self.rt.player();
        self.rt.add_item(me, potion, 2);
        self.rt.mod_crime_gold(self.faction, 150, true);
        self.rt.send_player_to_jail(self.faction, true, true);
        potion
    }

    /// One frame in `cell`, asleep or not; the law's events.
    fn frame(&mut self, cell: Option<GlobalFormId>, asleep: bool) -> Vec<LawEvent> {
        self.law.serve(&mut self.rt, cell, asleep, DT);
        self.law.update(&mut self.rt, &mut self.combat, cell, DT)
    }
}

#[test]
fn the_cell_is_the_first_interior_the_player_arrives_in() {
    let mut j = jail();
    j.jailed();
    let events = j.frame(None, false);
    assert!(events.iter().any(|e| matches!(e, LawEvent::Jail { .. })));
    // Still outside while the door fades: no cell yet.
    j.frame(None, false);
    assert_eq!(j.rt.sentence().expect("serving").cell, None);
    j.frame(Some(j.cell), false);
    assert_eq!(j.rt.sentence().expect("serving").cell, Some(j.cell));
    let _ = &j.world;
}

#[test]
fn the_interior_it_was_arrested_in_is_not_the_cell() {
    let mut j = jail();
    j.jailed();
    assert_eq!(j.rt.jail_destination(), Some(j.cell));
    // Arrested in another interior: the frame the sentence begins in and
    // the fade of the door are spent there, and it is no cell.
    let arrest = GlobalFormId::new(0, 0x1234);
    for _ in 0..((ESCAPE_AFTER + 1.0) / DT) as usize {
        j.frame(Some(arrest), false);
    }
    assert_eq!(j.rt.sentence().expect("serving").cell, None);
    // In the jail, however long, it is served and not escaped.
    j.frame(Some(j.cell), false);
    assert_eq!(j.rt.sentence().expect("serving").cell, Some(j.cell));
    assert_eq!(j.rt.jail_destination(), None);
    for _ in 0..((ESCAPE_AFTER + 1.0) / DT) as usize {
        j.frame(Some(j.cell), false);
    }
    assert!(j.rt.sentence().is_some());
    assert_eq!(j.rt.crime_gold(j.faction).total(), 0);
}

#[test]
fn arrested_in_the_jails_own_interior_the_cell_is_known_at_once() {
    let mut j = jail();
    j.jailed();
    j.frame(Some(j.cell), false);
    assert_eq!(j.rt.sentence().expect("serving").cell, Some(j.cell));
}

#[test]
fn sleeping_in_the_cell_serves_the_sentence() {
    let mut j = jail();
    let potion = j.jailed();
    j.frame(None, false);
    j.frame(Some(j.cell), false);
    // Awake in the cell: nothing happens, however long.
    for _ in 0..300 {
        assert!(
            !j.frame(Some(j.cell), false)
                .iter()
                .any(|e| matches!(e, LawEvent::Released { .. }))
        );
    }
    assert!(j.rt.sentence().is_some());
    assert_eq!(j.rt.item_count(j.rt.player(), potion), 0);
    // On the bed: released, two days for 150, things back.
    let events = j.frame(Some(j.cell), true);
    let released = events
        .iter()
        .find_map(|e| match e {
            LawEvent::Released {
                days,
                lost,
                release,
                ..
            } => Some((*days, lost.len(), *release)),
            _ => None,
        })
        .expect("released");
    assert_eq!((released.0, released.1), (2, 6));
    assert_eq!(
        released.2.expect("the marker").destination,
        fx::gid(fx::TOWN_INN_DOOR)
    );
    assert!(j.rt.sentence().is_none());
    assert_eq!(j.rt.item_count(j.rt.player(), potion), 2);
    assert_eq!(j.rt.crime_gold(j.faction).total(), 0);
}

#[test]
fn leaving_the_cell_for_a_second_is_an_escape_with_the_escape_gold() {
    let mut j = jail();
    let potion = j.jailed();
    j.frame(None, false);
    j.frame(Some(j.cell), false);
    // A blink out of the cell (a frame of a space being entered) is none.
    for _ in 0..10 {
        j.frame(None, false);
    }
    j.frame(Some(j.cell), false);
    assert!(j.rt.sentence().is_some());
    let mut notices = Vec::new();
    for _ in 0..((ESCAPE_AFTER + 0.5) / DT) as usize {
        for e in j.frame(None, false) {
            if let LawEvent::Notice(n) = e {
                notices.push(n);
            }
        }
    }
    assert!(j.rt.sentence().is_none());
    // The 150 is owed again, with the 100 of the escape.
    assert_eq!(j.rt.crime_gold(j.faction).total(), 250);
    assert_eq!(
        notices,
        [Notice::BountyAdded {
            faction: j.faction,
            gold: 100
        }]
    );
    assert_eq!(j.rt.item_count(j.rt.player(), potion), 0);
    // Nothing is served once it is out.
    assert!(j.frame(None, true).is_empty() || j.rt.sentence().is_none());
}

#[test]
fn a_loaded_game_in_the_cell_goes_on_serving_and_one_outside_has_escaped() {
    let mut j = jail();
    j.jailed();
    j.frame(None, false);
    j.frame(Some(j.cell), false);
    let snap = j.rt.snapshot();
    // Loaded in the cell: still held, and the bed serves it.
    let mut loaded = jail();
    loaded.rt.restore(&snap);
    loaded.law.loaded(&mut loaded.rt);
    assert_eq!(loaded.rt.sentence().expect("kept").cell, Some(loaded.cell));
    loaded.frame(Some(loaded.cell), false);
    assert!(loaded.rt.sentence().is_some());
    let events = loaded.frame(Some(loaded.cell), true);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, LawEvent::Released { .. }))
    );
    // Loaded outside the cell: it is no longer held.
    let mut outside = jail();
    outside.rt.restore(&snap);
    outside.law.loaded(&mut outside.rt);
    for _ in 0..((ESCAPE_AFTER + 0.5) / DT) as usize {
        outside.frame(None, false);
    }
    assert!(outside.rt.sentence().is_none());
    assert_eq!(outside.rt.crime_gold(outside.faction).total(), 250);
}
