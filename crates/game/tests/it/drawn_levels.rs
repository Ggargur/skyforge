//! An interior prefetched at one player level and entered at another:
//! the body drawn and the actor the runtime has are the same one.
//!
//! No game data and no GPU: a synthetic plugin and a [`RecordingScene`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::boot::GameLog;
use sky_game::doors::Destination;
use sky_game::scripts::{FrameInput, HostConfig, ScriptHost};
use sky_game::setup::{InteriorData, assemble_interior};
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_game::travel::{SpaceKey, Travel, TravelConfig, Trip};
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_runtime::Runtime;
use sky_world::World;
use sky_world::testutil::{gid, world_of};

const RACE_LOW: u32 = 0x800;
const RACE_HIGH: u32 = 0x801;
const NPC_LOW: u32 = 0x810;
const NPC_HIGH: u32 = 0x811;
const LIST: u32 = 0x820;
const LEVELED: u32 = 0x830;
const HALL: u32 = 0x900;
const DEN: u32 = 0x901;
const BEAST: u32 = 0xA00;
/// The level from which the list gives the other race.
const AT: u16 = 10;

/// An actor of a leveled list of two races, in [`DEN`].
fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let race = |id: u32, skeleton: &str| {
        let body = [
            sub(b"EDID", &zstr(skeleton)),
            sub(b"MNAM", &[]),
            sub(b"ANAM", &zstr(skeleton)),
        ]
        .concat();
        record(b"RACE", 0, id, &body)
    };
    f.extend(group(
        *b"RACE",
        0,
        &[race(RACE_LOW, "low.nif"), race(RACE_HIGH, "high.nif")].concat(),
    ));
    // `ACBS`: the flags, and the template flags at 18.
    let acbs = |template: u8| {
        let mut d = vec![0u8; 24];
        d[18] = template;
        sub(b"ACBS", &d)
    };
    let npc = |id: u32, extra: &[Vec<u8>]| record(b"NPC_", 0, id, &extra.concat());
    let of_race = |race: u32| [acbs(0), sub(b"RNAM", &race.to_le_bytes())];
    f.extend(group(
        *b"NPC_",
        0,
        &[
            npc(NPC_LOW, &of_race(RACE_LOW)),
            npc(NPC_HIGH, &of_race(RACE_HIGH)),
            // "Use Traits" from the list.
            npc(LEVELED, &[acbs(1), sub(b"TPLT", &LIST.to_le_bytes())]),
        ]
        .concat(),
    ));
    let entry = |level: u16, form: u32| {
        let mut d = level.to_le_bytes().to_vec();
        d.extend([0, 0]);
        d.extend(form.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.extend([0, 0]);
        sub(b"LVLO", &d)
    };
    let list = [
        sub(b"LVLD", &[0]),
        sub(b"LVLF", &[0]),
        entry(1, NPC_LOW),
        entry(AT, NPC_HIGH),
    ]
    .concat();
    f.extend(group(*b"LVLN", 0, &record(b"LVLN", 0, LIST, &list)));
    let cell = |id: u32, refs: &[u8]| {
        let mut v = record(b"CELL", 0, id, &sub(b"DATA", &[1, 0]));
        if !refs.is_empty() {
            let label = id.to_le_bytes();
            v.extend(group(label, 6, &group(label, 9, refs)));
        }
        v
    };
    let beast = [
        sub(b"NAME", &LEVELED.to_le_bytes()),
        sub(b"DATA", &[0u8; 24]),
    ]
    .concat();
    let cells = [
        cell(HALL, &[]),
        cell(DEN, &record(b"ACHR", 0, BEAST, &beast)),
    ]
    .concat();
    let subblock = group(0i32.to_le_bytes(), 3, &cells);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

fn assemble(world: &World<'_>, cell: u32) -> InteriorData {
    assemble_interior(world, gid(cell), WaterOptions::default()).expect("cell")
}

struct Game {
    world: Arc<World<'static>>,
    host: ScriptHost,
    scene: RecordingScene,
    travel: Travel,
    now: Instant,
}

impl Game {
    /// In [`HALL`], at level 1.
    fn new() -> Game {
        let world = world_of(vec![("Drawn.esm", plugin())]).expect("world");
        let mut rt = Runtime::new(
            world.clone(),
            MemorySource::default(),
            GameLog::new(None).expect("log"),
        );
        rt.start_new_game().expect("new game");
        let mut host = ScriptHost::new(HostConfig::default());
        host.set_runtime(rt);
        let travel = Travel::in_interior(
            world.clone(),
            TravelConfig::default(),
            assemble(&world, HALL),
        );
        Game {
            world,
            host,
            scene: RecordingScene::default(),
            travel,
            now: Instant::now(),
        }
    }

    fn frame(&mut self) {
        self.now += Duration::from_millis(16);
        self.travel.update(
            &mut self.scene,
            Some(&mut self.host),
            Vec3::ZERO,
            Vec3::X,
            0.016,
            self.now,
        );
        let input = FrameInput {
            dt: Duration::from_millis(16),
            clock: SkyClock::new(8.0, 20.0),
            player: Vec3::ZERO,
            yaw: 0.0,
        };
        self.host.frame(&mut self.scene, &input);
    }

    /// Prefetches [`DEN`] and waits for it.
    fn stage(&mut self) {
        let den = gid(DEN);
        self.travel
            .want(Destination::Interior { cell: den }, self.now);
        let key = SpaceKey::Interior(den);
        for _ in 0..1000 {
            self.frame();
            if self.travel.staged().contains(&(key, true)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("the den was not staged");
    }

    fn level_up(&mut self) {
        self.host
            .runtime_mut()
            .expect("runtime")
            .set_player_level(AT);
    }

    fn enter(&mut self) {
        let trip = self.travel.travel_to(
            Destination::Interior { cell: gid(DEN) },
            [0.0; 3],
            [0.0; 3],
            &mut self.scene,
            Some(&mut self.host),
            self.now,
        );
        if let Trip::Arrived(_) = trip {
            return;
        }
        assert_eq!(trip, Trip::Waiting);
        // The assets never load here: the swap comes after the cold cap.
        for _ in 0..1000 {
            self.frame();
            if !self.travel.is_waiting() {
                break;
            }
        }
        assert_eq!(self.travel.current(), SpaceKey::Interior(gid(DEN)));
    }

    /// The skeleton the actor of the current cell was drawn with.
    fn drawn_skeleton(&self) -> String {
        let refs = &self.travel.interior().expect("interior").refs;
        let r = refs.iter().find(|r| r.id == gid(BEAST)).expect("beast");
        let draw = r.draw.as_ref().expect("drawn");
        draw.actor.as_ref().expect("actor").skeleton.clone()
    }

    fn race(&mut self) -> Option<GlobalFormId> {
        let rt = self.host.runtime_mut().expect("runtime");
        rt.actor_race(gid(BEAST))
    }
}

#[test]
fn a_level_up_beside_a_prefetched_door_keeps_the_drawn_actor() {
    let mut g = Game::new();
    g.stage();
    assert_eq!(g.world.leveling().kept(gid(BEAST)), None, "only looked at");
    g.level_up();
    g.enter();
    // Before any load job ran: the AI reads the cell at once.
    let skeleton = g.drawn_skeleton();
    assert!(skeleton.ends_with("low.nif"), "{skeleton}");
    assert_eq!(g.race(), Some(gid(RACE_LOW)));
    assert_eq!(g.world.leveling().kept(gid(BEAST)), Some(1));
    for _ in 0..10 {
        g.frame();
    }
    assert_eq!(g.race(), Some(gid(RACE_LOW)));
}

#[test]
fn a_cell_assembled_after_the_level_up_has_the_new_level() {
    let mut g = Game::new();
    g.level_up();
    g.stage();
    g.enter();
    let skeleton = g.drawn_skeleton();
    assert!(skeleton.ends_with("high.nif"), "{skeleton}");
    assert_eq!(g.race(), Some(gid(RACE_HIGH)));
}

#[test]
fn spaces_of_a_game_left_behind_are_not_shown_again() {
    let mut g = Game::new();
    g.stage();
    g.travel.discard_staged();
    assert_eq!(g.travel.staged(), []);
    g.stage();
    g.enter();
    // The hall, left after the discard, is not kept.
    assert_eq!(g.travel.staged(), []);
}
