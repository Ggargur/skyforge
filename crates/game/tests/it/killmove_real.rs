//! Killmoves on the vanilla graphs: the pair the fight starts is the
//! pair both sides play (issue #451).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use glam::Vec3;
use sky_game::animation::{Animator, vfs_projects};
use sky_game::combat::killmove::{PAIR_SLACK, PAIR_STOP};
use sky_game::combat::{Gear, Phase, Swing};
use sky_game::idles::IdleTree;
use sky_game::player_graph::{Hands, PlayerFrame, PlayerGraph};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use sky_world::actors::{ActorRecords, EquippedWeapon, FIRST_PERSON_BEHAVIOR, Form};

use crate::combat_real::{DT, Fight, data_dir, fight};

const HUMAN: &str = "meshes/actors/character/defaultmale.hkx";

fn run(a: &mut Animator, seconds: f32) {
    for _ in 0..(seconds / DT) as usize {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
}

/// The human, werewolf, vampire lord and dragon graphs.
const PROJECTS: [(&str, &str); 4] = [
    ("0_master", HUMAN),
    (
        "werewolf",
        "meshes/actors/werewolfbeast/werewolfbeastproject.hkx",
    ),
    ("vampirelord", "meshes/actors/vampirelord/vampirelord.hkx"),
    ("dragon", "meshes/actors/dragon/dragonproject.hkx"),
];

/// The paired events the vanilla attack trees name, by graph.
fn paired_events(world: &sky_world::World<'_>) -> BTreeMap<&'static str, BTreeSet<String>> {
    let tree = IdleTree::read(world);
    let mut found = BTreeMap::<&str, BTreeSet<String>>::new();
    for action in [
        "ActionRightAttack",
        "ActionRightPowerAttack",
        "ActionLeftAttack",
        "ActionLeftPowerAttack",
        "ActionDualAttack",
        "ActionDualPowerAttack",
    ] {
        let Some(root) = tree.action(action) else {
            continue;
        };
        for top in tree.children(root) {
            let behavior = top.behavior.to_ascii_lowercase();
            let mut stack = vec![top];
            while let Some(n) = stack.pop() {
                if n.event.starts_with("pa_") {
                    // No paired attack is outside these four graphs.
                    let key = PROJECTS.iter().find(|p| behavior.contains(p.0));
                    let key = key.unwrap_or_else(|| panic!("{} of {behavior}", n.event)).0;
                    found.entry(key).or_default().insert(n.event.clone());
                }
                stack.extend(tree.children(n.id));
            }
        }
    }
    assert_eq!(found.len(), PROJECTS.len());
    found
}

/// Every paired event of the attack trees plays from rest, drawn,
/// swinging, staggered and blocking; a plain send leaves all but one or
/// two of them where they were, which held both and played nothing.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_paired_attack_plays_on_its_killer_s_graph() {
    let Some(data) = data_dir() else { return };
    let f = fight(&data);
    let source = vfs_projects(Arc::clone(&f.setup.vfs));
    let found = paired_events(&f.setup.world);
    let states: [&[&str]; 5] = [
        &[],
        &["weapEquip"],
        &["weapEquip", "attackStart"],
        &["staggerStart"],
        &["weapEquip", "blockStart"],
    ];
    for (key, events) in found {
        let path = PROJECTS.iter().find(|p| p.0 == key).expect("known").1;
        let project = source(path).expect("project");
        let mut plain = 0;
        for event in &events {
            let clip = *project.paired_clips(event).first().expect("a paired clip");
            for setup in states {
                let mut a = Animator::new(Arc::clone(&project), 0.0);
                a.set_variable("iRightHandType", 1.0);
                run(&mut a, 0.2);
                for &e in setup {
                    a.send_event(e);
                    run(&mut a, if e == "weapEquip" { 3.0 } else { 0.1 });
                }
                plain += usize::from(a.would_take(event));
                assert!(a.would_play(event), "{key} {event} after {setup:?}");
                a.play(event);
                run(&mut a, 0.6);
                assert!(
                    a.clips().iter().any(|c| c.animation == clip),
                    "{key} {event} after {setup:?}: {:?}",
                    a.states()
                );
            }
        }
        eprintln!(
            "{key}: {} paired events, a plain send takes {plain} of {}",
            events.len(),
            events.len() * states.len()
        );
    }
}

/// Whether a clip of a paired file plays.
fn paired_plays(a: &Animator) -> bool {
    a.clips().iter().any(|c| {
        a.project()
            .animation_path(c.animation)
            .is_some_and(|p| p.to_ascii_lowercase().contains("paired"))
    })
}

/// Every paired event of the four graphs leaves its pair: a killer's once
/// its clip has ended, and either side's when the pair breaks, at once or
/// before the graph has taken it. The human graphs then take an attack.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_pair_is_left_at_its_end_and_when_it_breaks() {
    let Some(data) = data_dir() else { return };
    let f = fight(&data);
    let source = vfs_projects(Arc::clone(&f.setup.vfs));
    let mut stuck = Vec::new();
    for (key, events) in paired_events(&f.setup.world) {
        let path = PROJECTS.iter().find(|p| p.0 == key).expect("known").1;
        let human = key == "0_master";
        let mut graphs = vec![("third", source(path).expect("project"))];
        if human {
            let first = source(FIRST_PERSON_BEHAVIOR).expect("first person");
            graphs.push(("first", first));
        }
        for ((view, project), event) in graphs
            .iter()
            .flat_map(|g| events.iter().map(move |e| (g, e)))
        {
            // The break's time (seconds after the start), or none.
            for (leads, broken) in [
                (true, None),
                (true, Some(0.6)),
                (true, Some(0.0)),
                (false, Some(0.6)),
                (false, Some(0.0)),
            ] {
                let mut a = if *view == "first" {
                    PlayerGraph::first_person(Arc::clone(project))
                        .animator()
                        .clone()
                } else {
                    Animator::new(Arc::clone(project), 0.0)
                };
                a.set_variable("iRightHandType", 1.0);
                run(&mut a, 0.2);
                if human {
                    a.send_event("weapEquip");
                    run(&mut a, 3.0);
                }
                a.play_pair(event, leads);
                if let Some(at) = broken {
                    run(&mut a, at);
                    a.stop_pair();
                    run(&mut a, 1.0);
                } else {
                    // To the end of its clip, and a second more.
                    let (mut last, mut still, mut t) = (Vec::new(), 0.0, 0.0);
                    while still < 1.0 && t < 40.0 {
                        run(&mut a, 0.1);
                        t += 0.1;
                        let now: Vec<_> = a.clips().iter().map(|c| c.time).collect();
                        still = if paired_plays(&a) && now != last {
                            0.0
                        } else {
                            still + 0.1
                        };
                        last = now;
                    }
                }
                let gone = !paired_plays(&a);
                // A weapon the pair put away is drawn again.
                run(&mut a, 2.0);
                let left = gone && (!human || a.would_take("attackStart"));
                if !left {
                    stuck.push(format!(
                        "{view} {event} leads {leads} broken {broken:?}: {:?}",
                        a.states()
                    ));
                }
            }
        }
    }
    assert!(stuck.is_empty(), "{}: {stuck:#?}", stuck.len());
}

/// The killer's graph stays on its clip until the victim dies, but for the
/// slack the fight allows, or the pair would count as broken: also the
/// werewolf's, whose clips name no kill and are left before their file ends.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn no_killer_leaves_its_pair_before_the_kill() {
    let Some(data) = data_dir() else { return };
    let f = fight(&data);
    let source = vfs_projects(Arc::clone(&f.setup.vfs));
    let assets = sky_game::live::AiAssets::from_vfs(Arc::clone(&f.setup.vfs));
    let pairings = assets.pairings.expect("pairings");
    let mut early = Vec::new();
    for (key, events) in paired_events(&f.setup.world) {
        let path = PROJECTS.iter().find(|p| p.0 == key).expect("known").1;
        let project = source(path).expect("project");
        for event in &events {
            let Some(pairing) = pairings.pairing(Some(&project), event) else {
                continue;
            };
            let mut a = Animator::new(Arc::clone(&project), 0.0);
            run(&mut a, 0.2);
            a.play_pair(event, true);
            run(&mut a, (pairing.kill_at - PAIR_SLACK).max(0.1));
            if !paired_plays(&a) {
                early.push(format!("{key} {event}: {}", pairing.kill_at));
            }
        }
    }
    assert!(early.is_empty(), "{early:#?}");
}

/// A weapon put away while the pair plays stays away after it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_weapon_put_away_in_a_pair_is_not_drawn_again() {
    let Some(data) = data_dir() else { return };
    let f = fight(&data);
    let project = vfs_projects(Arc::clone(&f.setup.vfs))(HUMAN).expect("human");
    for event in ["pa_KillMove1HMBackStab", "pa_KillMoveDLC02RipHeartOut"] {
        for away in [false, true] {
            let mut a = Animator::new(Arc::clone(&project), 0.0);
            a.set_variable("iRightHandType", 1.0);
            run(&mut a, 0.2);
            a.send_event("weapEquip");
            run(&mut a, 3.0);
            a.play_pair(event, true);
            run(&mut a, 0.5);
            if away {
                a.set_variable("iRightHandType", 0.0);
                a.send_event("Unequip");
            }
            run(&mut a, 12.0);
            let drawn = a.states().iter().any(|s| s == "Weap_Readied_State");
            assert_eq!(drawn, !away, "{event}: {:?}", a.states());
        }
    }
}

/// The player in front of Embershard's bandit, with its graphs, its
/// health at 1 so that a blow would kill.
struct Duel {
    f: Fight,
    third: PlayerGraph,
    /// The player's weapon is out.
    drawn: Option<Hands>,
}

const ME: GlobalFormId = GlobalFormId(0x14);

impl Duel {
    fn new(data: &std::path::Path, weapon: Option<&str>) -> Duel {
        let mut f = fight(data);
        let bandit = f.bandit.reference;
        if let Some(name) = weapon {
            let id = sky_game::player::find_item(&f.setup.world, name).expect(name);
            let Some(Form::Weapon(info)) = f.setup.world.as_ref().form(id) else {
                panic!("{name} is no weapon");
            };
            let gear = Gear {
                weapon: Some(EquippedWeapon { form: id, info }),
                ..Gear::default()
            };
            f.driver.combat.set_gear(bandit, gear);
        }
        let assets = sky_game::live::AiAssets::from_vfs(Arc::clone(&f.setup.vfs));
        f.driver
            .combat
            .set_pairings(assets.pairings.clone().expect("pairings"));
        let a = f.driver.ai.actor(bandit).expect("bandit");
        f.player = a.feet() + Vec3::new(a.yaw().cos(), a.yaw().sin(), 0.0) * 100.0;
        let source = vfs_projects(Arc::clone(&f.setup.vfs));
        let third = PlayerGraph::new(source(HUMAN).expect("human"));
        let view = PlayerGraph::first_person(source(FIRST_PERSON_BEHAVIOR).expect("first person"));
        f.driver.set_player_graph(Some(third));
        f.driver.set_view_graph(Some(view));
        f.tick();
        f.driver.combat.start(bandit, ME);
        let third = PlayerGraph::new(source(HUMAN).expect("human"));
        Duel {
            f,
            third,
            drawn: None,
        }
    }

    /// One frame as the host runs it.
    fn tick(&mut self) {
        self.f.tick();
        for event in self.f.driver.combat.take_player_paired() {
            self.f.driver.play_player_pair(&event);
        }
        let frame = PlayerFrame {
            feet: self.f.player,
            yaw: 0.0,
            speed: 0.0,
            grounded: true,
            sprinting: false,
            sneaking: false,
            swimming: false,
            drawn: self.drawn,
            pose: None,
            casting: Default::default(),
        };
        let base = GlobalFormId::new(0, 0x7);
        self.f.driver.animate_player(&frame, DT, base);
    }

    /// Fights until the bandit starts a killmove on the player.
    fn until_pair(&mut self) {
        for _ in 0..(120.0 / DT) as usize {
            let rt = &mut self.f.rt;
            if rt.is_dead(ME) {
                // Killed by an ordinary blow: once more.
                rt.vm_mut().call_method(
                    ObjRef::new(form_handle(ME), "Actor"),
                    "Resurrect",
                    Vec::<Value>::new(),
                );
                rt.run_ops(100_000);
                let bandit = self.f.bandit.reference;
                self.f.driver.combat.start(bandit, ME);
            }
            let health = self.f.rt.actor_value(ME, "Health").expect("health");
            self.f.rt.damage_actor_value(ME, "Health", health - 1.0);
            self.tick();
            if !self.f.driver.combat.killmoves().is_empty() {
                return;
            }
        }
        panic!("no killmove in two minutes");
    }

    fn seconds(&mut self, seconds: f32) {
        for _ in 0..(seconds / DT) as usize {
            self.tick();
        }
    }
}

/// The bandit's killmove on the player, with each kind of melee weapon:
/// its graph plays the pair, the player's body and arms play the
/// victim's side of the same file, and the player dies at its mark.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bandit_s_killmove_on_the_player_plays_on_both_sides() {
    let Some(data) = data_dir() else { return };
    for weapon in [
        "IronSword",
        "IronDagger",
        "IronWarAxe",
        "IronMace",
        "IronGreatsword",
        "IronBattleaxe",
    ] {
        let mut d = Duel::new(&data, Some(weapon));
        // The sword's with the player's own weapon out.
        d.drawn = (weapon == "IronSword").then_some(Hands { right: 1, left: 0 });
        d.seconds(3.0);
        d.until_pair();
        let k = d.f.driver.combat.killmoves()[0].clone();
        let (clip, file) = k.clip.clone().expect("the killer's clip");
        let looked = (k.pairing.kill_at / 2.0).min(0.6);
        d.seconds(looked);
        let driver = &d.f.driver;
        let bandit = driver.animator(d.f.bandit.reference).expect("graph");
        assert!(
            bandit.clips().iter().any(|c| c.animation == clip),
            "{weapon} {}: {:?}",
            k.event,
            bandit.states()
        );
        for graph in [driver.player_graph(), driver.view_graph()] {
            let g = graph.expect("graph");
            let plays = g.clips().iter().any(|c| {
                g.project()
                    .animation_path(c.animation)
                    .is_some_and(|p| p.to_ascii_lowercase().ends_with(&file))
            });
            assert!(plays, "{weapon} {}: {:?}", k.event, g.states());
            assert!(g.mix().support(), "the victim's side");
        }
        assert!(d.f.driver.combat.player_held().is_some(), "{weapon}");
        assert!(!d.f.rt.is_dead(ME), "not before the mark");
        d.seconds(k.pairing.kill_at - looked + 0.1);
        assert!(d.f.rt.is_dead(ME), "{weapon} {}", k.event);
        assert!(d.f.driver.combat.player_held().is_none());
        // The body does not turn to the killer's side once it is dead.
        for graph in [d.f.driver.player_graph(), d.f.driver.view_graph()] {
            let g = graph.expect("graph");
            let paired = g.clips().iter().any(|c| {
                g.project()
                    .animation_path(c.animation)
                    .is_some_and(|p| p.to_ascii_lowercase().contains("paired"))
            });
            assert!(!paired || g.mix().support(), "{weapon}");
        }
        eprintln!("{weapon}: {} {file} dies at {}", k.event, k.pairing.kill_at);
    }
}

/// A pair that breaks lets the player go at once, with no blow, and both
/// leave the clip: the killer staggered, dead, gone or its graph taken
/// elsewhere, and a load.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_broken_pair_lets_the_player_go() {
    let Some(data) = data_dir() else { return };
    for how in ["stagger", "death", "unload", "graph", "load"] {
        let mut d = Duel::new(&data, Some("IronSword"));
        d.until_pair();
        // Well again, so that no second pair starts at once.
        d.f.rt.restore_actor_value(ME, "Health", 1.0e4);
        d.seconds(0.7);
        assert!(d.f.driver.combat.player_held().is_some(), "{how}");
        let bandit = d.f.bandit.reference;
        match how {
            "stagger" => d.f.driver.combat.stagger_actor(bandit),
            "death" => {
                assert!(d.f.rt.kill_outright(bandit, None));
            }
            "unload" => {
                d.f.driver.combat.forget(bandit);
                assert!(d.f.driver.combat.player_held().is_none(), "at once");
                d.f.driver.remove_actor(bandit);
            }
            // What a script's idle does.
            "graph" => d.f.driver.send_to_graph(bandit, ME, PAIR_STOP),
            _ => d.f.driver.forget_fights(),
        }
        // A graph's clip fades out before it is gone.
        d.seconds(if how == "graph" { 0.3 } else { 0.1 });
        assert!(d.f.driver.combat.killmoves().is_empty(), "{how}");
        assert!(d.f.driver.combat.player_held().is_none(), "{how}");
        assert!(!d.f.rt.is_dead(ME), "{how}: no blow");
        d.seconds(0.5);
        let body = d.f.driver.player_graph().expect("body").states().join("/");
        let arms = d.f.driver.view_graph().expect("arms").states().join("/");
        for s in [&body, &arms] {
            assert!(!s.contains("KillMove"), "{how}: the player plays {s}");
        }
        // A dead or unloaded killer has no graph left to hear it.
        if how != "unload" && how != "death" && how != "load" {
            let a = d.f.driver.animator(bandit).expect("graph");
            let killer = a.states().join("/");
            assert!(!killer.contains("KillMove"), "{how}: {killer}");
        }
        if how == "stagger" {
            assert_ne!(
                d.f.driver.combat.fighter(bandit).map(|f| f.phase),
                Some(Phase::Paired)
            );
        }
    }
}

/// A killer dead before the pair's first step: nobody plays the pair, not
/// the player, who is let go and can fight on.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_pair_broken_before_its_first_step_is_not_played() {
    let Some(data) = data_dir() else { return };
    let mut d = Duel::new(&data, Some("IronSword"));
    d.drawn = Some(Hands { right: 1, left: 0 });
    d.seconds(3.0);
    d.until_pair();
    d.f.rt.restore_actor_value(ME, "Health", 1.0e4);
    assert!(d.f.rt.kill_outright(d.f.bandit.reference, None));
    for _ in 0..(2.5 / DT) as usize {
        d.tick();
        assert!(d.f.driver.combat.player_held().is_none());
        for graph in [d.f.driver.player_graph(), d.f.driver.view_graph()] {
            let g = graph.expect("graph");
            assert!(!paired_plays(g.animator()), "{:?}", g.states());
        }
    }
    assert!(!d.f.rt.is_dead(ME));
    for graph in [d.f.driver.player_graph(), d.f.driver.view_graph()] {
        assert!(graph.expect("graph").animator().would_take("attackStart"));
    }
}

/// A killer whose graph does not play the pair swings instead: here the
/// player's body plays a dragon's graph, which has no human killmove.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn no_killmove_starts_that_the_killer_s_graph_does_not_play() {
    let Some(data) = data_dir() else { return };
    let mut d = Duel::new(&data, None);
    let bandit = d.f.bandit.reference;
    let source = vfs_projects(Arc::clone(&d.f.setup.vfs));
    let dragon = source("meshes/actors/dragon/dragonproject.hkx").expect("dragon");
    for (project, pairs) in [(dragon, false), (Arc::clone(d.third.project()), true)] {
        let mut started = false;
        for _ in 0..40 {
            d.f.driver.combat.loaded();
            d.f.driver
                .set_player_graph(Some(PlayerGraph::new(Arc::clone(&project))));
            let hp = d.f.rt.actor_value(bandit, "Health").expect("health");
            d.f.rt.damage_actor_value(bandit, "Health", hp - 1.0);
            let at = d.f.driver.ai.actor(bandit).expect("bandit").feet();
            let feet = at - Vec3::X * 90.0;
            d.f.driver
                .player_swing(&mut d.f.rt, (feet, 0.0), Swing::Right, false, None);
            started = !d.f.driver.combat.killmoves().is_empty();
            if started {
                break;
            }
            if d.f.rt.is_dead(bandit) {
                d.f.rt.vm_mut().call_method(
                    ObjRef::new(form_handle(bandit), "Actor"),
                    "Resurrect",
                    Vec::<Value>::new(),
                );
                d.f.rt.run_ops(100_000);
            }
        }
        assert_eq!(started, pairs);
    }
}

/// The player's own killmove: its body and arms play the killer's side,
/// the bandit's graph the victim's, and the bandit dies at its mark.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_s_killmove_plays_on_both_sides() {
    let Some(data) = data_dir() else { return };
    let mut d = Duel::new(&data, None);
    let bandit = d.f.bandit.reference;
    d.f.driver.combat.loaded();
    d.drawn = Some(Hands { right: 1, left: 0 });
    let sword = sky_game::player::find_item(&d.f.setup.world, "IronSword").expect("sword");
    assert_eq!(d.f.rt.add_item(ME, sword, 1), 1);
    sky_game::inventory::equip(d.f.setup.world.as_ref(), &mut d.f.rt, ME, sword).expect("equips");
    d.seconds(3.0);
    for _ in 0..60 {
        if d.f.rt.is_dead(bandit) {
            d.f.rt.vm_mut().call_method(
                ObjRef::new(form_handle(bandit), "Actor"),
                "Resurrect",
                Vec::<Value>::new(),
            );
            d.f.rt.run_ops(100_000);
        }
        let hp = d.f.rt.actor_value(bandit, "Health").expect("health");
        d.f.rt.damage_actor_value(bandit, "Health", hp - 1.0);
        let at = d.f.driver.ai.actor(bandit).expect("bandit").feet();
        d.f.player = at - Vec3::X * 90.0;
        d.f.driver
            .player_swing(&mut d.f.rt, (d.f.player, 0.0), Swing::Right, false, None);
        if !d.f.driver.combat.killmoves().is_empty() {
            break;
        }
    }
    let k = d.f.driver.combat.killmoves()[0].clone();
    let (clip, file) = k.clip.clone().expect("the player's clip");
    let looked = (k.pairing.kill_at / 2.0).min(0.6);
    d.seconds(looked);
    let driver = &d.f.driver;
    let body = driver.player_graph().expect("body");
    assert!(
        body.clips().iter().any(|c| c.animation == clip),
        "{:?}",
        body.states()
    );
    for graph in [body, driver.view_graph().expect("arms")] {
        assert!(!graph.mix().support(), "the killer's side");
    }
    let victim = driver.animator(bandit).expect("graph");
    let plays = victim.clips().iter().any(|c| {
        victim
            .project()
            .animation_path(c.animation)
            .is_some_and(|p| p.to_ascii_lowercase().ends_with(&file))
    });
    assert!(plays, "{}: {:?}", k.event, victim.states());
    d.seconds(k.pairing.kill_at - looked + 0.1);
    assert!(d.f.rt.is_dead(bandit), "{}", k.event);
    // A load while the clip still plays, the killmove over, takes the
    // player's graphs out of it.
    let body = d.f.driver.player_graph().expect("body");
    assert!(paired_plays(body.animator()), "{}", k.event);
    d.f.driver.forget_fights();
    d.seconds(0.5);
    for graph in [d.f.driver.player_graph(), d.f.driver.view_graph()] {
        let g = graph.expect("graph");
        assert!(!paired_plays(g.animator()), "{:?}", g.states());
    }
}
