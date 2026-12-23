//! `Message.Show` in the game's own scripts, both answers. Needs
//! `SKYRIM_DATA`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ScriptSource};
use sky_runtime::{Question, Runtime};
use sky_vfs::Vfs;
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];
const SKYRIM: u32 = 0;
const DAWNGUARD: u32 = 2;

struct VfsScripts(Vfs);

impl ScriptSource for VfsScripts {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
        self.0.read(&path).ok().map(|d| d.into_owned())
    }
}

fn booted() -> Option<Runtime> {
    let dir = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = Vfs::builder()
        .archives([dir.join("Skyrim - Misc.bsa")])
        .build()
        .expect("vfs");
    let mut rt = Runtime::new(world, VfsScripts(vfs), MemoryLog::default());
    rt.start_new_game().expect("startup");
    run(&mut rt);
    Some(rt)
}

fn run(rt: &mut Runtime) {
    for _ in 0..600 {
        rt.advance_time(std::time::Duration::from_millis(16), false, 0.0);
        rt.update(std::time::Duration::from_millis(16));
    }
}

/// The player activates `target`; the one box asked, if any.
fn activate(rt: &mut Runtime, target: GlobalFormId) -> Option<Question> {
    rt.reference_loaded(target);
    run(rt);
    let player = rt.player();
    rt.activate(target, Some(player));
    run(rt);
    let mut asked = rt.take_questions();
    assert!(asked.len() <= 1, "{asked:?}");
    asked.pop()
}

fn answer(rt: &mut Runtime, q: &Question, position: usize) {
    assert!(rt.answer_message(q.ticket, Some(position)));
    run(rt);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guardian_stone_gives_its_sign_only_when_accepted() {
    let Some(mut rt) = booted() else { return };
    let lord = GlobalFormId::new(SKYRIM, 0x0E0F22);
    let before = rt.actor_spells(rt.player());

    let q = activate(&mut rt, lord).expect("the stone asks");
    assert_eq!(q.buttons, [0, 1]);
    answer(&mut rt, &q, 1);
    assert_eq!(rt.actor_spells(rt.player()), before, "declined");

    let q = activate(&mut rt, lord).expect("asks again");
    answer(&mut rt, &q, 0);
    let after = rt.actor_spells(rt.player());
    assert_eq!(after.len(), before.len() + 1, "{before:?} {after:?}");
}

/// Only the gems the player holds have buttons, and the script tells them
/// apart by their place among all six.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_hidden_button_keeps_the_others_numbers() {
    let Some(mut rt) = booted() else { return };
    let socket = GlobalFormId::new(DAWNGUARD, 0x0198A3);
    let player = rt.player();
    let gem = |local| GlobalFormId::new(DAWNGUARD, local);
    let (blue, green, orange) = (gem(0x019ABB), gem(0x019ABC), gem(0x019ABD));
    rt.add_item(player, green, 1);
    rt.add_item(player, orange, 1);

    let q = activate(&mut rt, socket).expect("the socket asks");
    assert_eq!(q.buttons, [1, 2, 5]);
    answer(&mut rt, &q, 2);
    let held = |rt: &Runtime| [blue, green, orange].map(|g| rt.item_count(player, g));
    assert_eq!(held(&rt), [0, 1, 1], "cancelled");

    let q = activate(&mut rt, socket).expect("asks again");
    answer(&mut rt, &q, 0);
    assert_eq!(held(&rt), [0, 0, 1], "the green gem is in the socket");
}

/// `DA05SindingScript`, on a quest alias: the dead werewolf asks whether
/// to take its skin; 0 takes it and sets stage 65.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_quest_takes_the_choice_made_over_sinding() {
    let Some(mut rt) = booted() else { return };
    let quest = by_edid(&rt, "DA05");
    assert!(rt.set_stage(quest, 60));
    run(&mut rt);
    let done = |rt: &mut Runtime| rt.quest(quest).expect("DA05").stages_done.contains(&65);
    let held: Vec<_> = (0..100).filter_map(|a| rt.alias_ref(quest, a)).collect();
    for &r in &held {
        rt.kill_outright(r, None);
    }
    let (sinding, q) = held
        .into_iter()
        .find_map(|r| Some((r, activate(&mut rt, r)?)))
        .expect("the body asks");
    assert_eq!(q.buttons.len(), 2);
    let items = |rt: &Runtime| rt.inventory(rt.player()).items.values().sum::<u32>();
    let before = items(&rt);
    answer(&mut rt, &q, 1);
    assert!(!done(&mut rt), "declined");
    assert_eq!(items(&rt), before);
    let q = activate(&mut rt, sinding).expect("asks again");
    answer(&mut rt, &q, 0);
    assert!(done(&mut rt));
    assert_eq!(items(&rt), before + 1);
}

fn by_edid(rt: &Runtime, edid: &str) -> GlobalFormId {
    let world = rt.world();
    let want = format!("{edid}\0");
    *world
        .ids_with_signature(*b"QUST")
        .iter()
        .find(|&&id| {
            world
                .with_record(id, |_, body| {
                    body.data()
                        .get(6..)
                        .is_some_and(|d| d.starts_with(want.as_bytes()))
                })
                .is_some_and(|r| r.is_ok_and(|b| b))
        })
        .expect("the quest")
}
