//! The law in jail ([`sky_game::crime::Law::serve`]): arriving in the
//! cell, serving the sentence by sleeping, escaping, and a load in the
//! middle. A synthetic world (the door fixture and a faction whose jail
//! marker is the town's inn door, as vanilla's markers link into their
//! jails); no game data.

use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::combat::Combat;
use sky_game::crime::{ESCAPE_AFTER, Law, LawEvent, Notice};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_world::World;
use sky_world::item_fixture::{CUIRASS, SWORD, items_plugin};
use sky_world::testutil::{self as fx, doors_plugin, world_of};

const FACTION: u32 = 0x0200_0B00;
const CHEST: u32 = 0x0200_0C01;
/// The prisoners' clothes and the outfit that holds them.
const CLOTHES: u32 = 0x0200_0B10;
const OUTFIT: u32 = 0x0200_0B11;
/// Factions of a modded jail: its marker leads out to the town, and to
/// a door that is gone.
const OUTDOORS: u32 = 0x0200_0B20;
const NOWHERE: u32 = 0x0200_0B21;
/// The marker of [`NOWHERE`], in a cell of its own.
const GHOST_MARKER: u32 = 0x0200_0D01;
const MARKERS: u32 = 0x0200_0D00;
const DT: f32 = 1.0 / 60.0;

/// `Watch.esp`: the faction, its prisoners' outfit, over `Doors.esm`
/// (the jail) and `Items.esm` (the gear).
fn plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Doors.esm", "Items.esm"], None);
    f.extend(group(
        *b"FACT",
        0,
        &sky_world::perk_fixture::crime_faction_dressed(
            FACTION,
            "CrimeFactionWatch",
            0,
            Some(fx::TOWN_INN_DOOR),
            None,
            Some(CHEST),
            Some(OUTFIT),
        ),
    ));
    for (id, name, marker) in [
        (OUTDOORS, "CrimeFactionOutdoors", fx::INN_FRONT_DOOR),
        (NOWHERE, "CrimeFactionNowhere", GHOST_MARKER),
    ] {
        f.extend(group(
            *b"FACT",
            0,
            &sky_world::perk_fixture::crime_faction_with(
                id,
                name,
                0,
                Some(marker),
                None,
                Some(CHEST),
            ),
        ));
    }
    // A marker whose link names a door that was deleted.
    let marker = record(
        b"REFR",
        0,
        GHOST_MARKER,
        &[
            sub(b"NAME", &fx::LOAD_DOOR_BASE.to_le_bytes()),
            sub(
                b"XTEL",
                &fx::xtel(fx::GHOST_DOOR, ([0.0; 3], [0.0; 3]), 0, None),
            ),
            sub(b"DATA", &[0u8; 24]),
        ]
        .concat(),
    );
    let mut cell = record(
        b"CELL",
        0,
        MARKERS,
        &[sub(b"EDID", &zstr("Markers")), sub(b"DATA", &[1, 0])].concat(),
    );
    let label = MARKERS.to_le_bytes();
    cell.extend(group(label, 6, &group(label, 9, &marker)));
    f.extend(group(
        *b"CELL",
        0,
        &group([0; 4], 2, &group([0; 4], 3, &cell)),
    ));
    let mut bod2 = (1u32 << 2).to_le_bytes().to_vec();
    bod2.extend(1u32.to_le_bytes());
    let mut data = 5u32.to_le_bytes().to_vec();
    data.extend(2.0f32.to_le_bytes());
    f.extend(group(
        *b"ARMO",
        0,
        &record(
            b"ARMO",
            0,
            CLOTHES,
            &[
                sub(b"EDID", &zstr("PrisonerClothes")),
                sub(b"BOD2", &bod2),
                sub(b"DATA", &data),
                sub(b"DNAM", &0i32.to_le_bytes()),
            ]
            .concat(),
        ),
    ));
    f.extend(group(
        *b"OTFT",
        0,
        &record(
            b"OTFT",
            0,
            OUTFIT,
            &[
                sub(b"EDID", &zstr("PrisonerOutfit")),
                sub(b"INAM", &CLOTHES.to_le_bytes()),
            ]
            .concat(),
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
    let world = world_of(vec![
        ("Doors.esm", doors_plugin()),
        ("Items.esm", items_plugin()),
        ("Watch.esp", plugin()),
    ])
    .expect("world");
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
        faction: GlobalFormId::new(2, FACTION & 0xFF_FFFF),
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

/// The player in its iron armor, with an iron sword in its right hand,
/// and a bounty of 150, is jailed (`Items.esm`'s gear).
fn armed(j: &mut Jail) -> (GlobalFormId, GlobalFormId) {
    let (armor, sword) = (GlobalFormId::new(1, CUIRASS), GlobalFormId::new(1, SWORD));
    let me = j.rt.player();
    j.rt.add_item(me, armor, 1);
    j.rt.add_item(me, sword, 1);
    assert!(j.rt.set_equipped(me, armor, true));
    assert!(j.rt.set_hand(me, sky_runtime::magic::HAND_RIGHT, Some(sword)));
    j.rt.mod_crime_gold(j.faction, 150, true);
    j.rt.send_player_to_jail(j.faction, true, true);
    (armor, sword)
}

/// Whether the player wears `item`.
fn worn(j: &Jail, item: GlobalFormId) -> bool {
    j.rt.inventory(j.rt.player()).equipped.contains(&item)
}

fn clothes() -> GlobalFormId {
    GlobalFormId::new(2, CLOTHES & 0xFF_FFFF)
}

#[test]
fn jailed_the_player_is_stripped_and_dressed_in_the_factions_outfit() {
    let mut j = jail();
    let (armor, sword) = armed(&mut j);
    let me = j.rt.player();
    let chest = GlobalFormId::new(2, CHEST & 0xFF_FFFF);
    // The gear is in the evidence chest, the clothes on the player.
    assert_eq!(j.rt.item_count(me, armor), 0);
    assert_eq!(j.rt.item_count(me, sword), 0);
    assert_eq!(j.rt.item_count(chest, armor), 1);
    assert_eq!(j.rt.item_count(me, clothes()), 1);
    assert!(worn(&j, clothes()));
    assert!(!worn(&j, armor));
    assert_eq!(j.rt.hands_of(me), [None, None]);
    // Still wearing them in the cell, awake.
    j.frame(None, false);
    j.frame(Some(j.cell), false);
    assert!(worn(&j, clothes()));
}

#[test]
fn released_the_clothes_go_and_the_gear_is_worn_again() {
    let mut j = jail();
    let (armor, sword) = armed(&mut j);
    let me = j.rt.player();
    // Two days for 150, while serving them.
    assert_eq!(j.rt.days_in_jail(), 2);
    j.frame(None, false);
    j.frame(Some(j.cell), false);
    let events = j.frame(Some(j.cell), true);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, LawEvent::Released { .. }))
    );
    assert_eq!(j.rt.item_count(me, clothes()), 0);
    assert_eq!(j.rt.item_count(me, armor), 1);
    assert!(worn(&j, armor));
    assert_eq!(j.rt.item_count(me, sword), 1);
    assert_eq!(j.rt.hands_of(me), [None, Some(sword)]);
    // `GetDaysInJail` is 0 once out (CK wiki).
    assert_eq!(j.rt.days_in_jail(), 0);
}

#[test]
fn an_escape_keeps_the_clothes_on_and_leaves_the_jail() {
    let mut j = jail();
    let (armor, _) = armed(&mut j);
    let me = j.rt.player();
    j.frame(None, false);
    j.frame(Some(j.cell), false);
    for _ in 0..((ESCAPE_AFTER + 0.5) / DT) as usize {
        j.frame(None, false);
    }
    assert!(j.rt.sentence().is_none());
    // Out in the prisoner's clothes, the gear still in the chest.
    assert!(worn(&j, clothes()));
    assert_eq!(j.rt.item_count(me, armor), 0);
    assert_eq!(j.rt.days_in_jail(), 0);
}

#[test]
fn the_clothes_and_gear_survive_a_save_in_the_cell() {
    let mut j = jail();
    let (armor, sword) = armed(&mut j);
    j.frame(None, false);
    j.frame(Some(j.cell), false);
    let snap = j.rt.snapshot();
    let sentence = snap.crime.sentence.as_ref().expect("serving");
    assert_eq!(sentence.outfit, [(clothes(), 1)]);
    assert_eq!(sentence.worn, [sword, armor]);
    assert_eq!(sentence.hands, [None, Some(sword)]);
    let mut loaded = jail();
    loaded.rt.restore(&snap);
    loaded.law.loaded(&mut loaded.rt);
    let me = loaded.rt.player();
    loaded.frame(Some(loaded.cell), false);
    loaded.frame(Some(loaded.cell), true);
    assert_eq!(loaded.rt.item_count(me, clothes()), 0);
    assert!(worn(&loaded, armor));
    assert_eq!(loaded.rt.hands_of(me), [None, Some(sword)]);
    assert_eq!(loaded.rt.days_in_jail(), 0);
}

#[test]
fn serving_at_once_still_wears_the_gear_again() {
    // A jail that is not real: taken and given back in one go.
    let mut j = jail();
    let (armor, sword) = (GlobalFormId::new(1, CUIRASS), GlobalFormId::new(1, SWORD));
    let me = j.rt.player();
    j.rt.add_item(me, armor, 1);
    j.rt.add_item(me, sword, 1);
    j.rt.set_equipped(me, armor, true);
    j.rt.set_hand(me, sky_runtime::magic::HAND_RIGHT, Some(sword));
    j.rt.mod_crime_gold(j.faction, 150, true);
    j.rt.send_player_to_jail(j.faction, true, false);
    assert!(j.rt.sentence().is_none());
    assert!(worn(&j, armor));
    assert_eq!(j.rt.hands_of(me), [None, Some(sword)]);
    assert_eq!(j.rt.item_count(me, clothes()), 0);
    assert_eq!(j.rt.days_in_jail(), 0);
}

#[test]
fn a_jail_that_leads_outdoors_or_nowhere_serves_the_sentence_at_once() {
    // A modded jail marker's link leads to an exterior, or to a door that
    // is gone: the player could never be in the cell, so it could neither
    // serve nor escape. The sentence is served as one at a jail with no
    // link, and nothing waits for a cell.
    for faction in [OUTDOORS, NOWHERE] {
        let mut j = jail();
        let faction = GlobalFormId::new(2, faction & 0xFF_FFFF);
        j.rt.mod_crime_gold(faction, 150, true);
        j.rt.send_player_to_jail(faction, true, true);
        assert!(j.rt.sentence().is_none(), "{faction:?}");
        assert_eq!(j.rt.jail_destination(), None);
        assert_eq!(j.rt.crime_gold(faction).total(), 0);
        assert_eq!(j.rt.days_in_jail(), 0);
        let events = j.frame(None, false);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, LawEvent::Released { days: 2, .. })),
            "{faction:?}: {events:?}"
        );
        assert!(!events.iter().any(|e| matches!(e, LawEvent::Jail { .. })));
    }
}
