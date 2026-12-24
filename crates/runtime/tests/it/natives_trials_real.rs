//! Quests that call a native the census put first, and the places where the
//! invulnerable and ghost flags must be lifted, over the vanilla masters,
//! each with the native and without it. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it natives_trials_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, NativeResult, ObjRef, Value};
use sky_records::RecordView;
use sky_runtime::magic::Cast;
use sky_runtime::{Runtime, form_handle};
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
        self.seconds(20);
    }

    /// Lets the scripts and the effects run.
    fn seconds(&mut self, seconds: u32) {
        for _ in 0..seconds * 30 {
            self.rt
                .advance_time(std::time::Duration::from_millis(33), false, 0.0);
            self.rt.tick_magic(0.033);
            self.rt.run_ops(100_000);
        }
    }

    /// `Spell.Cast(source, target)`.
    fn cast(&mut self, spell: GlobalFormId, source: GlobalFormId, target: GlobalFormId) {
        let this = ObjRef::new(form_handle(spell), "Spell");
        let on = |id| Value::Object(ObjRef::new(form_handle(id), "Actor"));
        self.rt
            .vm_mut()
            .call_method(this, "Cast", vec![on(source), on(target)]);
    }

    /// Whether `actor` loses health to the player's damage.
    fn hurts(&mut self, actor: GlobalFormId) -> bool {
        let before = self.rt.actor_value(actor, "Health").expect("health");
        let player = self.rt.player();
        self.rt.damage_health(actor, Some(player), 50.0);
        let after = self.rt.actor_value(actor, "Health").expect("health");
        println!("health {before} -> {after}");
        after < before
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

/// March of the Dead: the ash spawn at the Bulwark are invulnerable by their
/// record until the first hit on one of them.
#[test]
#[ignore]
fn the_ash_spawn_can_be_killed_once_struck() {
    let Some(dir) = data() else { return };
    let natives = [("Actor", "GetLeveledActorBase")];
    both(&dir, &natives, |g| {
        let q = g.quest("DLC2RR01");
        g.start(q.0);
        let spawn = GlobalFormId::new(4, 0x01A565);
        assert!(!g.hurts(spawn), "unharmed before the first hit");
        g.call(q.0, "DLC2RR01QuestScript", "ToggleInvulnerable");
        g.hurts(spawn)
    });
}

/// The Throat of the World: Alduin is invulnerable while he may fly, and
/// Dragonrend takes that from him for as long as it lasts.
#[test]
#[ignore]
fn alduin_is_hurt_under_dragonrend_only() {
    let Some(dir) = data() else { return };
    let mut g = game(&dir, &[]);
    let alduin = GlobalFormId::new(0, 0x04424B);
    let player = g.rt.player();
    g.rt.ensure_abilities(alduin);
    g.seconds(3);
    assert!(!g.hurts(alduin), "unharmed in the air");
    // The shout's spell is aimed: the game flies it to him.
    let dragonrend = g.rt.magic_item(GlobalFormId::new(0, 0x028345));
    let dragonrend = dragonrend.expect("VoiceDragonrend3");
    let applied = g.rt.apply_magic(Cast {
        item: &dragonrend,
        target: alduin,
        caster: Some(player),
        seconds: None,
        splash: false,
    });
    println!("applied {applied:?}");
    for e in g.rt.active_effects(alduin) {
        println!("after: {e:?}");
    }
    g.seconds(3);
    println!(
        "dragonrend {:?} invulnerable {}",
        g.rt.actor_value(alduin, "dragonrend"),
        g.rt.is_invulnerable(alduin)
    );
    for e in g.rt.active_effects(alduin) {
        println!("later: {e:?}");
    }
    assert!(g.hurts(alduin), "hurt under Dragonrend");
    g.seconds(60);
    assert!(!g.hurts(alduin), "unharmed again after it");
}

/// Durnehviir is held on the ground when he is summoned, and flies once the
/// wait is over: his quest asks `CanFlyHere` (Alduin outdoors stands in).
#[test]
#[ignore]
fn a_summoned_dragon_may_fly_after_the_wait() {
    let Some(dir) = data() else { return };
    let natives = [("Actor", "CanFlyHere")];
    both(&dir, &natives, |g| {
        let quest = g.quest("DLC1VQDragon").0;
        g.start(quest);
        let dragon = GlobalFormId::new(0, 0x04424B);
        let script = || ObjRef::new(form_handle(quest), "DLC1VQDragonScript");
        let on = Value::Object(ObjRef::new(form_handle(dragon), "Actor"));
        let vm = g.rt.vm_mut();
        vm.call_method(script(), "InitializeSummon", vec![on]);
        g.seconds(1);
        assert!(!g.rt.allowed_to_fly(dragon), "held on the ground");
        g.call(quest, "DLC1VQDragonScript", "EndSummonWait");
        g.rt.allowed_to_fly(dragon)
    });
}

/// Turning into a Vampire Lord shields the player for the change of race
/// only, and this engine has no change of race yet.
#[test]
#[ignore]
fn a_failed_vampire_lord_change_leaves_no_shield() {
    let Some(dir) = data() else { return };
    let natives = [("Actor", "SetRace")];
    both(&dir, &natives, |g| {
        let player = g.rt.player();
        let change = GlobalFormId::new(2, 0x00283B);
        g.cast(change, player, player);
        g.seconds(30);
        let ghost = g.rt.is_ghost(player);
        let invulnerable = g.rt.is_invulnerable(player);
        println!("Vampire Lord: ghost {ghost}, invulnerable {invulnerable}");
        !ghost && !invulnerable && g.hurts(player)
    });
}

/// `MQ106`: the script waits for the player to see Alduin before stage 70.
#[test]
#[ignore = "needs the game: set SKYRIM_DATA"]
fn the_dragon_rising_waits_for_the_player_to_see_alduin() {
    let Some(dir) = data() else {
        return;
    };
    let without: &[(&str, &str)] = &[("Form", "RegisterForSingleLOSGain")];
    for (without, reached) in [(&[][..], true), (without, false)] {
        let mut g = game(&dir, without);
        // The host is there before the scripts ask.
        assert!(g.rt.sight_asks(4).is_empty());
        let quest = g.quest("MQ106");
        g.start(quest.0);
        g.call(quest.0, "QF_MQ106_00032926", "Fragment_45");
        assert!(!stage_done(&g.rt, quest.0, 70), "not seen yet");
        let asks = g.rt.sight_asks(4);
        println!("asked {asks:?}");
        for (viewer, target) in asks {
            g.rt.sight_result(viewer, target, Some(true));
        }
        g.run();
        assert_eq!(stage_done(&g.rt, quest.0, 70), reached);
    }
}

fn stage_done(rt: &Runtime, quest: GlobalFormId, stage: u16) -> bool {
    rt.quest(quest)
        .is_some_and(|q| q.stages_done.contains(&stage))
}

/// A reference whose base carries `script`, or which carries it itself.
fn scripted(world: &World<'_>, script: &str) -> GlobalFormId {
    let has = |id| {
        world
            .with_record(id, |_, body| {
                body.data()
                    .windows(script.len())
                    .any(|w| w == script.as_bytes())
            })
            .is_some_and(|found| found.unwrap_or(false))
    };
    let bases: Vec<GlobalFormId> = world
        .ids_with_signature(*b"ACTI")
        .into_iter()
        .filter(|&id| has(id))
        .collect();
    let order = world.load_order();
    let base = |id| {
        let found = world.with_record(id, |info, body| {
            let r = sky_records::world::Refr::decode(body, false).ok()?;
            r.0.base?.resolve(order, info.plugin).ok()
        });
        found.and_then(Result::ok).flatten()
    };
    let mut refs = world.ids_with_signature(*b"REFR").into_iter();
    refs.find(|&id| has(id) || base(id).is_some_and(|b| bases.contains(&b)))
        .unwrap_or_else(|| panic!("no {script}"))
}

/// `function` of `script` on one of its references, with the player by it:
/// the shake it brings, within ten seconds.
fn shake_of(g: &mut Game, script: &str, function: &str) -> Option<(f32, f32)> {
    let at = scripted(&g.world, script);
    let me = g.rt.player();
    let place = g.rt.position(at).expect("placed");
    let cell = g.rt.parent_cell(at).expect("in a cell");
    g.rt.set_player_cell(Some(cell));
    g.rt.set_reference_placement(me, place, [0.0; 3]);
    let this = ObjRef::new(form_handle(at), script);
    let player = Value::Object(ObjRef::new(form_handle(me), "Actor"));
    let args = if function == "OnActivate" {
        vec![player]
    } else {
        vec![]
    };
    g.rt.vm_mut().call_method(this, function, args);
    for _ in 0..300 {
        g.rt.advance_time(std::time::Duration::from_millis(33), false, 0.0);
        g.rt.run_ops(100_000);
        if let Some(s) = g.rt.camera_shake() {
            println!("{script}.{function}: {s:?}");
            return Some((s.strength, s.left));
        }
    }
    None
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_masters_shake_the_camera() {
    let dir = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let calls = [
        ("dunUstengravRumbleScript", "OnActivate"),
        ("HelgenHallCollapseScript", "TriggerCollapse"),
    ];
    for (script, function) in calls {
        let mut g = game(&dir, &[("Game", "ShakeCamera")]);
        assert_eq!(shake_of(&mut g, script, function), None);
        let mut g = game(&dir, &[]);
        let shake = shake_of(&mut g, script, function);
        assert!(shake.is_some_and(|s| s.0 > 0.0), "{script}: {shake:?}");
    }
}
