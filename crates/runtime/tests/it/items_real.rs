//! Items over the vanilla masters: the boss chest of Embershard Mine,
//! stealing in the Bannered Mare, and Hulda's room rent taking the
//! player's gold. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it items_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ObjRef, ScriptSource, Value};
use sky_runtime::{DialogueLine, Runtime, form_handle};
use sky_vfs::Vfs;
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

/// `Gold001`.
const GOLD: u32 = 0xF;

struct VfsScripts(Arc<Vfs>);

impl ScriptSource for VfsScripts {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
        self.0.read(&path).ok().map(|d| d.into_owned())
    }
}

fn data() -> Option<PathBuf> {
    let dir = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if dir.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    dir
}

fn open() -> Option<(Arc<World<'static>>, Arc<Vfs>)> {
    let dir = data()?;
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = Vfs::builder()
        .archives(
            [
                "Skyrim - Misc.bsa",
                "Update.bsa",
                "Dawnguard.bsa",
                "Dragonborn.bsa",
            ]
            .iter()
            .map(|n| dir.join(n))
            .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs");
    Some((world, Arc::new(vfs)))
}

fn runtime(world: &Arc<World<'static>>, vfs: &Arc<Vfs>) -> Runtime {
    Runtime::new(world.clone(), VfsScripts(vfs.clone()), MemoryLog::default())
}

/// A new game, its startup run for two seconds.
fn new_game(world: &Arc<World<'static>>, vfs: &Arc<Vfs>) -> Runtime {
    let mut rt = runtime(world, vfs);
    rt.start_new_game().expect("startup");
    for _ in 0..120 {
        rt.advance_time(
            Duration::from_secs_f64(1.0 / 60.0),
            false,
            1.0 / 60.0 / 3600.0 * 20.0,
        );
        rt.run_ops(200_000);
    }
    rt
}

fn edid(world: &World<'_>, id: GlobalFormId) -> String {
    world
        .with_record(id, |_, body| {
            Subrecords::new(body.data())
                .filter_map(Result::ok)
                .find(|s| s.signature.0 == *b"EDID")
                .map(|s| sky_records::field::text(s.data).into_owned())
        })
        .and_then(Result::ok)
        .flatten()
        .unwrap_or_default()
}

/// The placed references of the interior `cell`, with their bases.
fn refs(world: &World<'_>, rt: &Runtime, cell: &str) -> Vec<(GlobalFormId, GlobalFormId)> {
    let cell = world.interior_id(cell).expect("cell");
    world
        .cell_refs(cell)
        .expect("refs")
        .into_iter()
        .filter_map(|r| Some((r, rt.base_of(r)?)))
        .collect()
}

fn names(world: &World<'_>, items: &[(GlobalFormId, u32)]) -> Vec<String> {
    items
        .iter()
        .map(|(f, n)| format!("{n} {}", edid(world, *f)))
        .collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_embershard_boss_chest_rolls_its_leveled_lists_per_game() {
    let Some((world, vfs)) = open() else { return };
    let fill = |seed: u64| {
        let mut rt = runtime(&world, &vfs);
        rt.set_item_seed(seed);
        let cell = world
            .interior_edids()
            .find(|e| e.to_ascii_lowercase().starts_with("embershard"))
            .expect("Embershard Mine")
            .to_string();
        let chest = refs(&world, &rt, &cell)
            .into_iter()
            .find(|(_, b)| edid(&world, *b).contains("Boss"))
            .map(|(r, _)| r)
            .expect("boss chest");
        assert!(!rt.is_filled(chest));
        rt.fill_inventory(chest);
        assert!(rt.is_filled(chest));
        let mut items: Vec<_> = rt.inventory(chest).items.into_iter().collect();
        items.sort();
        eprintln!("{cell}, chest {:08x}", chest.0);
        (chest, items)
    };
    let (_, a) = fill(7);
    let (_, b) = fill(7);
    let (_, c) = fill(8);
    eprintln!("{:?}", names(&world, &a));
    eprintln!("another game: {:?}", names(&world, &c));
    assert!(!a.is_empty(), "the boss chest is empty");
    assert_eq!(a, b, "the same game rolls the same");
    let gold = GlobalFormId::new(0, GOLD);
    assert!(a.iter().any(|(f, _)| *f == gold), "a boss chest holds gold");
    // Every item rolled is an item, no leveled list left over.
    for (f, _) in &a {
        assert!(
            world.item_info(*f).is_some(),
            "{} is no item",
            edid(&world, *f)
        );
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn taking_an_owned_item_in_the_bannered_mare_is_theft() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let all = refs(&world, &rt, "WhiterunBanneredMare");
    let (item, owner) = all
        .iter()
        .filter(|(_, b)| world.item_info(*b).is_some_and(|i| i.value > 0))
        .filter(|&&(r, _)| !rt.is_disabled(r))
        .map(|&(r, _)| r)
        .collect::<Vec<_>>()
        .into_iter()
        .find_map(|r| Some((r, rt.stolen_from(r, me)?)))
        .expect("an owned item");
    let hulda = all
        .iter()
        .find(|(_, b)| edid(&world, *b) == "Hulda")
        .map(|(r, _)| *r)
        .expect("Hulda");
    eprintln!(
        "taking {} ({:08x}), owned by {}",
        edid(&world, rt.base_of(item).unwrap()),
        item.0,
        edid(&world, owner)
    );
    let p = rt.pick_up(item, me).expect("picked up");
    assert_eq!(p.owner, Some(owner));
    assert_eq!(p.stolen, p.count);
    assert!(rt.is_held(item));
    assert!(rt.inventory(me).stolen_count(p.form) >= p.count);
    let value = world.item_info(p.form).unwrap().value as f32 * p.count as f32;
    let (faction, gold) = rt
        .report_theft(owner, value, &[hulda])
        .expect("a crime faction");
    eprintln!("bounty {gold} with {}", edid(&world, faction));
    assert_eq!(edid(&world, faction), "CrimeFactionWhiterun");
    assert!(gold > 0);
    // Unseen, it is no crime.
    let next = all
        .iter()
        .filter(|&&(r, b)| r != item && !rt.is_disabled(r) && world.item_info(b).is_some())
        .map(|&(r, _)| r)
        .collect::<Vec<_>>()
        .into_iter()
        .find_map(|r| Some((r, rt.stolen_from(r, me)?)));
    if let Some((r, owner)) = next {
        rt.pick_up(r, me).expect("picked up");
        assert_eq!(rt.report_theft(owner, 10.0, &[]), None);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn what_the_player_drops_in_the_bannered_mare_is_not_the_inns() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let all = refs(&world, &rt, "WhiterunBanneredMare");
    let item = all
        .iter()
        .filter(|(_, b)| world.item_info(*b).is_some_and(|i| i.value > 0))
        .filter(|&&(r, _)| !rt.is_disabled(r))
        .map(|&(r, _)| r)
        .collect::<Vec<_>>()
        .into_iter()
        .find(|&r| rt.stolen_from(r, me).is_some())
        .expect("an owned item");
    // A script gives it to the player: no theft.
    let player = ObjRef::new(form_handle(me), "Actor");
    let item_ref = Value::Object(ObjRef::new(form_handle(item), "ObjectReference"));
    rt.vm_mut().call_method(
        player,
        "AddItem",
        vec![item_ref, Value::Int(1), Value::Bool(true)],
    );
    rt.run_ops(1_000_000);
    assert!(rt.is_held(item), "AddItem took the reference");
    let form = rt.base_of(item).unwrap();
    assert_eq!(rt.inventory(me).stolen_count(form), 0);
    // Dropped in the inn and taken again: still the player's, not the
    // inn's, so there is no owner to report a theft to, whoever looks.
    assert_eq!(rt.drop_item(me, form, 1), Some(item));
    assert_eq!(rt.stolen_from(item, me), None);
    let p = rt.pick_up(item, me).expect("picked up");
    assert_eq!((p.owner, p.stolen), (None, 0));
    assert_eq!(rt.inventory(me).stolen_count(form), 0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn renting_a_room_from_hulda_takes_the_rent() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let gold = GlobalFormId::new(0, GOLD);
    rt.add_item(me, gold, 100);
    let hulda = refs(&world, &rt, "WhiterunBanneredMare")
        .into_iter()
        .find(|(_, b)| edid(&world, *b) == "Hulda")
        .map(|(r, _)| r)
        .expect("Hulda");
    let topic = world
        .topics_with_infos()
        .into_iter()
        .find(|t| edid(&world, *t) == "RentRoomTopic")
        .expect("RentRoomTopic");
    let mut paid = None;
    for &info in world.topic_infos(topic) {
        let line = DialogueLine {
            to: None,
            info,
            topic,
            speaker: hulda,
            responses: Vec::new(),
            goodbye: false,
            force_subtitle: false,
            output: None,
        };
        rt.dialogue_line_ended(&line);
        for _ in 0..10 {
            rt.run_ops(1_000_000);
        }
        let left = rt.item_count(me, gold);
        if left != 100 {
            paid = Some((info, 100 - left));
            break;
        }
    }
    let (info, rent) = paid.expect("no fragment took the rent");
    eprintln!("{:08x} took {rent} gold", info.0);
    // `RoomRentalCost` is 10 on a new game.
    assert_eq!(rent, 10);
}
