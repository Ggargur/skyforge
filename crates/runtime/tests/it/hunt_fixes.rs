//! Fixes of the second bug hunt (#696): crime state that outlived its
//! reason, and leveled items seen as one thing and taken as another.

/// K2: resisting arrest ends when the bounty does.
mod resisting {
    use crate::common;

    use common::social::*;
    use common::*;
    use sky_loadorder::GlobalFormId;
    use sky_runtime::crime::CrimeKind;
    use sky_world::perk_fixture as px;

    #[test]
    fn guards_stop_attacking_on_sight_once_every_witness_is_dead() {
        let over = world_of(vec![
            ("Social.esm", common::social::plugin()),
            ("Perks.esp", px::perk_plugin()),
        ]);
        let (mut rt, _) = runtime_over(over);
        rt.start_new_game().expect("startup");
        let faction = GlobalFormId::new(1, px::CRIME_FACTION);
        rt.set_crime_faction(gid(GUARD), Some(faction));
        rt.set_crime_faction(gid(PAL), Some(faction));
        assert!(rt.add_to_faction(gid(GUARD), GlobalFormId::new(1, px::GUARD_FACTION)));
        let (player, guard, pal) = (rt.player(), gid(GUARD), gid(PAL));
        rt.commit_crime(CrimeKind::Assault, pal, &[guard]);
        rt.resist_arrest(guard);
        assert!(rt.resists_arrest(faction));
        assert!(rt.kill(guard, Some(player)));
        assert_eq!(rt.crime_gold(faction).total(), 0, "last witness killed");
        assert!(
            !rt.resists_arrest(faction),
            "with no bounty left the player is not resisting arrest any more"
        );
    }
}

/// K5: a room owned by a faction the player then joins.
mod membership {
    use crate::common;

    use common::*;
    use sky_esp::testutil::{group, record, sub, tes4, zstr};
    use sky_loadorder::GlobalFormId;
    use sky_world::perk_fixture as px;

    fn owned_plugin(rank: Option<i32>) -> Vec<u8> {
        // The perk plugin is the second master: its faction is 01xxxxxx.
        let faction = 0x0100_0000 | px::CRIME_FACTION;
        let body = [
            sub(b"EDID", &zstr("GuildHall")),
            sub(b"DATA", &[1, 0]),
            sub(b"XOWN", &faction.to_le_bytes()),
            rank.map_or_else(Vec::new, |r| sub(b"XRNK", &r.to_le_bytes())),
        ]
        .concat();
        let cell = record(b"CELL", 0, 0x0200_0900, &body);
        let mut f = tes4(0, 0, &["Social.esm", "Perks.esp"], None);
        f.extend(group(
            *b"CELL",
            0,
            &group([0; 4], 2, &group([0; 4], 3, &cell)),
        ));
        f
    }

    #[test]
    fn a_guild_hall_is_no_trespass_once_the_player_joins() {
        let over = world_of(vec![
            ("Social.esm", common::social::plugin()),
            ("Perks.esp", px::perk_plugin()),
            ("Owned.esp", owned_plugin(None)),
        ]);
        let (mut rt, _) = runtime_over(over);
        rt.start_new_game().expect("startup");
        let room = GlobalFormId::new(2, 0x900);
        let player = rt.player();
        assert!(rt.private_cell(room), "a stranger's guild hall");
        assert!(rt.add_to_faction(player, GlobalFormId::new(1, px::CRIME_FACTION)));
        assert!(!rt.private_cell(room), "a member is no trespasser");
    }

    #[test]
    fn a_room_that_asks_a_rank_stays_private_to_one_below_it() {
        let over = world_of(vec![
            ("Social.esm", common::social::plugin()),
            ("Perks.esp", px::perk_plugin()),
            ("Owned.esp", owned_plugin(Some(2))),
        ]);
        let (mut rt, _) = runtime_over(over);
        rt.start_new_game().expect("startup");
        let room = GlobalFormId::new(2, 0x900);
        let (player, guild) = (rt.player(), GlobalFormId::new(1, px::CRIME_FACTION));
        assert!(rt.add_to_faction(player, guild));
        assert!(rt.private_cell(room), "a member of rank 0");
    }
}

/// B1, B2: a persistent leveled item lying in a room of no zone.
mod leveled_items {
    use crate::common;

    use std::sync::Arc;
    use std::time::Duration;

    use common::{game_scripts, library, world_of};
    use sky_esp::testutil::{group, record, sub, tes4, zstr};
    use sky_loadorder::GlobalFormId;
    use sky_papyrus::{MemoryLog, MemorySource};
    use sky_runtime::Runtime;
    use sky_world::World;
    use sky_world::leveling_fixture::*;

    const PERSISTENT: u32 = 0x400;

    fn room() -> GlobalFormId {
        GlobalFormId::new(1, 0x900)
    }

    fn lying() -> GlobalFormId {
        GlobalFormId::new(1, 0xA00)
    }

    /// `Loot.esp`: a persistent `REFR` of [`LOOT_LOW`] with `XLIB`
    /// [`LOOT_LIST`] (low from level 1, high from level 20).
    fn loot_plugin() -> Vec<u8> {
        let mut f = tes4(0, 0, &["Leveling.esm"], None);
        let placed = record(
            b"REFR",
            PERSISTENT,
            0x0100_0A00,
            &[
                sub(b"NAME", &LOOT_LOW.to_le_bytes()),
                sub(b"XLIB", &LOOT_LIST.to_le_bytes()),
                sub(b"DATA", &[0u8; 24]),
            ]
            .concat(),
        );
        let label = 0x0100_0900u32.to_le_bytes();
        let mut cell = record(
            b"CELL",
            0,
            0x0100_0900,
            &[sub(b"EDID", &zstr("LootRoom")), sub(b"DATA", &[1, 0])].concat(),
        );
        cell.extend(group(label, 6, &group(label, 8, &placed)));
        let subblock = group(0i32.to_le_bytes(), 3, &cell);
        f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
        f
    }

    fn world() -> Arc<World<'static>> {
        world_of(vec![
            ("Leveling.esm", leveling_plugin()),
            ("Loot.esp", loot_plugin()),
        ])
    }

    fn fresh(world: Arc<World<'static>>) -> Runtime {
        let mut src = MemorySource::default();
        for s in library().iter().chain(game_scripts().iter()) {
            src.insert(s.name(), s.build());
        }
        Runtime::new(world, src, MemoryLog::default())
    }

    fn started(world: Arc<World<'static>>) -> Runtime {
        let mut rt = fresh(world);
        rt.start_new_game().expect("startup");
        rt.run_ops(1_000_000);
        rt.take_messages();
        rt
    }

    fn pass(rt: &mut Runtime, hours: f64) {
        rt.advance_time(Duration::from_millis(16), false, hours);
    }

    #[test]
    fn after_a_cell_reset_the_item_seen_is_the_item_picked_up() {
        let w = world();
        let mut rt = started(w.clone());
        rt.set_player_level(1);
        rt.cell_shown(room());
        w.cell_assembled(room());
        rt.reference_loaded(lying());
        let first = rt.base_of(lying());
        assert_eq!(first, Some(lid(LOOT_LOW)));
        assert_eq!(w.placed_roll(lying()).and_then(|r| r.item), first);
        rt.cell_hidden(room(), &[lying()]);
        rt.set_player_level(20);
        pass(&mut rt, f64::from(HOURS) + 1.0);
        w.cell_assembled(room());
        pass(&mut rt, 0.0);
        rt.cell_shown(room());
        // What the assembled cell draws, and what picking it up gives.
        let drawn = w.placed_roll(lying()).and_then(|r| r.item);
        assert_eq!(drawn, rt.base_of(lying()), "drawn is not what is taken");
    }

    #[test]
    fn a_load_does_not_leave_an_item_at_the_left_games_level() {
        let w = world();
        // The game being played: level 20, and the world follows it.
        let mut old = started(w.clone());
        old.set_player_level(20);
        pass(&mut old, 0.0);
        // A save of a level 1 game that never saw the item.
        let mut other = started(world());
        other.set_player_level(1);
        let save = other.snapshot();
        // As `saves.rs`: restore, then warm the references of the loaded
        // cells on a runtime not yet handed the world.
        let mut loaded = fresh(w.clone());
        loaded.restore(&save);
        loaded.is_disabled(lying());
        old.detach_leveling();
        loaded.attach_leveling();
        w.cell_assembled(room());
        loaded.cell_shown(room());
        let drawn = w.placed_roll(lying()).and_then(|r| r.item);
        assert_eq!(drawn, Some(lid(LOOT_LOW)), "rolled at the loaded level");
        assert_eq!(drawn, loaded.base_of(lying()), "drawn is not what is taken");
    }
}
