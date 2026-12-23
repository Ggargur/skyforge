//! Three quests that call a native the census put first, over the vanilla
//! masters, each with the native and without it. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it natives_trials_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, NativeResult, ObjRef, Value};
use sky_records::RecordView;
use sky_runtime::{Approach, Runtime, form_handle};
use sky_vfs::Vfs;
use sky_world::World;

use crate::natives_census::{ARCHIVES, Archives, MASTERS};

struct Game {
    world: Arc<World<'static>>,
    rt: Runtime,
}

/// A new game, run for a moment; `without` answers as an unbound native did.
fn game(dir: &std::path::Path, without: &[(&str, &str)]) -> Game {
    let world = Arc::new(World::open(dir, &MASTERS).expect("world"));
    let vfs = Vfs::builder()
        .archives(
            ARCHIVES
                .map(|n| dir.join(n))
                .into_iter()
                .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs");
    let mut rt = Runtime::new(world.clone(), Archives(vfs), MemoryLog::default());
    for &(class, name) in without {
        rt.vm_mut()
            .register_native(class, name, |_| NativeResult::Return(Value::None));
    }
    rt.start_new_game().expect("startup");
    let mut game = Game { world, rt };
    game.run();
    game
}

impl Game {
    fn run(&mut self) {
        for _ in 0..600 {
            self.rt
                .advance_time(std::time::Duration::from_millis(33), false, 0.0);
            self.rt.run_ops(100_000);
        }
    }

    /// The quest `edid`, and its alias ids by name.
    fn quest(&self, edid: &str) -> (GlobalFormId, Vec<(String, u32)>) {
        for id in self.world.ids_with_signature(*b"QUST") {
            let found = self.world.with_record(id, |_, body| {
                let q = sky_records::quest::Qust::decode(body, false).ok()?;
                let name = q.edid.to_string();
                let aliases = q.aliases.iter().map(|a| {
                    let name = a.name.to_string();
                    (name, a.id)
                });
                (name == edid).then(|| aliases.collect::<Vec<_>>())
            });
            if let Some(Ok(Some(aliases))) = found {
                return (id, aliases);
            }
        }
        panic!("no quest {edid}");
    }

    fn alias(
        &self,
        (quest, aliases): &(GlobalFormId, Vec<(String, u32)>),
        name: &str,
    ) -> Option<GlobalFormId> {
        let (_, id) = aliases.iter().find(|(n, _)| n == name).expect(name);
        self.rt.alias_ref(*quest, *id)
    }

    fn call(&mut self, quest: GlobalFormId, script: &str, function: &str) {
        let this = ObjRef::new(form_handle(quest), script);
        self.rt.vm_mut().call_method(this, function, Vec::new());
        self.run();
    }
}

fn data() -> Option<PathBuf> {
    let dir = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if dir.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    dir
}

impl Game {
    fn start(&mut self, quest: GlobalFormId) {
        assert!(self.rt.start_quest(quest), "starts");
        self.run();
    }

    /// The first form of type `sig` with this editor id.
    fn form(&self, sig: &[u8; 4], edid: &str) -> GlobalFormId {
        let named = |id: &GlobalFormId| {
            let found = self.world.with_record(*id, |_, body| {
                sky_esp::Subrecords::new(body.data()).flatten().any(|s| {
                    s.signature.0 == *b"EDID" && s.data.strip_suffix(&[0]) == Some(edid.as_bytes())
                })
            });
            matches!(found, Some(Ok(true)))
        };
        self.world
            .ids_with_signature(*sig)
            .into_iter()
            .find(named)
            .expect(edid)
    }
}

/// Run each trial without the natives, then with them.
fn both(dir: &std::path::Path, natives: &[(&str, &str)], trial: impl Fn(&mut Game) -> bool) {
    for (without, passes) in [(natives, false), (&[][..], true)] {
        let mut g = game(dir, without);
        assert_eq!(trial(&mut g), passes, "without {without:?}");
    }
}

/// The bandits come back to Orotheim: stage 10's fragment deletes the four
/// old raiders and places four new ones into their aliases.
#[test]
#[ignore]
fn talking_stone_places_new_raiders() {
    let Some(dir) = data() else { return };
    let natives = [("ObjectReference", "PlaceActorAtMe")];
    both(&dir, &natives, |g| {
        let q = g.quest("dunTalkingStoneQST");
        g.start(q.0);
        let names = ["Raider01", "Raider02", "Raider03", "Raider04"];
        let old = names.map(|n| g.alias(&q, n));
        assert!(g.rt.set_stage(q.0, 10));
        g.run();
        let new = names.map(|n| g.alias(&q, n));
        println!("Talking Stone: {old:?} -> {new:?}");
        new.iter().zip(&old).all(|(n, o)| n.is_some() && n != o)
    });
}

/// The party at the embassy: talking to Erikur starts his scene (stage 20).
#[test]
#[ignore]
fn the_embassy_party_sees_who_the_player_talks_to() {
    let Some(dir) = data() else { return };
    let natives = [("ObjectReference", "IsInDialogueWithPlayer")];
    both(&dir, &natives, |g| {
        let main = g.quest("MQ201");
        g.start(main.0);
        let q = g.quest("MQ201Party");
        g.start(q.0);
        // Sets it unless starting the quest did.
        g.rt.set_stage(q.0, 10);
        g.run();
        assert_eq!(g.rt.quest(q.0).expect("quest").stage, 10);
        let erikur = g.alias(&q, "Erikur").expect("Erikur");
        g.rt.dialogue_start(erikur);
        g.call(q.0, "MQ201PartyScript", "TryToStartErikurIntroScene");
        let stage = g.rt.quest(q.0).expect("quest").stage;
        println!("MQ201Party: stage 10 -> {stage} (Erikur {erikur:?})");
        stage == 20
    });
}

/// The last quest of the Companions: stage 200 raises the player's rank.
#[test]
#[ignore]
fn the_companions_raise_the_player_s_rank() {
    let Some(dir) = data() else { return };
    let natives = [("Actor", "ModFactionRank")];
    both(&dir, &natives, |g| {
        let q = g.quest("C03");
        let companions = g.form(b"FACT", "CompanionsFaction");
        let player = ObjRef::new(form_handle(g.rt.player()), "Actor");
        let faction = Value::Object(ObjRef::new(form_handle(companions), "Faction"));
        let ask = |g: &mut Game, name: &str| {
            let id =
                g.rt.vm_mut()
                    .call_method(player.clone(), name, vec![faction.clone()]);
            g.run();
            g.rt.vm_mut().take_result(id).expect("finished")
        };
        g.start(q.0);
        ask(g, "AddToFaction");
        let before = ask(g, "GetFactionRank").to_int();
        assert!(g.rt.set_stage(q.0, 200));
        g.run();
        let after = ask(g, "GetFactionRank").to_int();
        println!("C03: rank {before} -> {after}");
        after == before + 1
    });
}

/// Waking Nightmare: once the confrontation is over, Erandur is made
/// invulnerable while the player speaks to him.
#[test]
#[ignore]
fn erandur_takes_no_harm_after_the_confrontation() {
    let Some(dir) = data() else { return };
    let natives = [("ActorBase", "SetInvulnerable")];
    both(&dir, &natives, |g| {
        let q = g.quest("DA16");
        g.start(q.0);
        g.call(q.0, "QF_DA16_000242AF", "Fragment_122");
        let erandur = g.alias(&q, "ErandurAlias").expect("Erandur");
        let full = g.rt.actor_value(erandur, "Health").expect("health");
        g.rt.damage_health(erandur, None, full / 2.0);
        let left = g.rt.actor_value(erandur, "Health").expect("health");
        println!("DA16: Erandur {full} -> {left}");
        left == full
    });
}

/// Dead Men's Respite: the ghost of the bard is not to be spoken to until
/// the quest says so.
#[test]
#[ignore]
fn the_dead_bard_is_not_talked_to() {
    let Some(dir) = data() else { return };
    let natives = [("Actor", "AllowPCDialogue")];
    both(&dir, &natives, |g| {
        let q = g.quest("MS05_dunDeadMensRespiteQST");
        g.start(q.0);
        g.call(q.0, "QF_MS05_dunDeadMensRespiteQST_00016C8D", "Fragment_18");
        let bard = g.alias(&q, "Bard").expect("Bard");
        let approach = g.rt.approach(bard);
        println!("MS05: the bard: {approach:?}");
        approach.is_none()
    });
}
