//! The player's own graph on the vanilla human project, and a vanilla
//! script that listens to the player's animation events; never run in
//! CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it player_graph_real:: -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use sky_ai::AiConfig;
use sky_ai::furniture::{MarkerUse, Side};
use sky_esp::Subrecords;
use sky_game::ai::AiDriver;
use sky_game::animation::{Animator, vfs_projects};
use sky_game::combat::Swing;
use sky_game::player_graph::{CastPose, Hands, PlayerAct, PlayerFrame, PlayerGraph};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ScriptSource};
use sky_runtime::{AnimationGraph, Message, Runtime};
use sky_vfs::Vfs;
use sky_world::World;

const DT: f32 = 1.0 / 30.0;

fn data() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

fn vfs(data: &std::path::Path) -> Arc<Vfs> {
    Arc::new(
        Vfs::builder()
            .archives(
                [
                    "Skyrim - Meshes0.bsa",
                    "Skyrim - Meshes1.bsa",
                    "Skyrim - Animations.bsa",
                    "Skyrim - Misc.bsa",
                    "Update.bsa",
                ]
                .iter()
                .map(|n| data.join(n))
                .filter(|p| p.exists()),
            )
            .build()
            .expect("vfs"),
    )
}

fn male() -> Option<(Arc<sky_hkx::graph::Project>, Arc<Vfs>)> {
    let v = vfs(&data()?);
    let p = vfs_projects(Arc::clone(&v))("meshes/actors/character/defaultmale.hkx")
        .expect("the male project");
    Some((p, v))
}

/// The file names of the clips the graph plays, heaviest first.
fn playing(g: &PlayerGraph) -> Vec<String> {
    g.clips()
        .iter()
        .map(|c| {
            g.project()
                .animation_path(c.animation)
                .unwrap_or_default()
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
        })
        .collect()
}

/// Runs `seconds` of the player going `speed` units/s forward (along
/// `yaw`), as `f` says otherwise; returns the frame it ended with.
fn go(g: &mut PlayerGraph, f: &mut PlayerFrame, speed: f32, seconds: f32) -> Vec<String> {
    let forward = Vec3::new(f.yaw.cos(), f.yaw.sin(), 0.0);
    let mut raised = Vec::new();
    for _ in 0..(seconds / DT) as usize {
        f.feet += forward * speed * DT;
        f.speed = speed;
        g.update(f, DT);
        raised.extend(g.raised_events().map(str::to_owned));
    }
    raised
}

fn any(clips: &[String], what: &str) -> bool {
    clips.iter().any(|c| c.contains(what))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_s_graph_walks_runs_sprints_jumps_draws_and_attacks() {
    let Some((p, _)) = male() else { return };
    let mut g = PlayerGraph::new(p);
    let mut f = PlayerFrame {
        grounded: true,
        yaw: std::f32::consts::FRAC_PI_2,
        ..PlayerFrame::default()
    };
    go(&mut g, &mut f, 0.0, 1.0);
    println!("standing: {:?}", playing(&g));
    assert!(any(&playing(&g), "idle"), "{:?}", g.states());

    let raised = go(&mut g, &mut f, 80.0, 2.0);
    println!("walking: {:?}", playing(&g));
    assert!(
        any(&playing(&g), "walk"),
        "{:?} {:?}",
        playing(&g),
        g.states()
    );
    let feet: Vec<&String> = raised.iter().filter(|e| e.starts_with("Foot")).collect();
    println!("walking for 2 s raised {feet:?}");
    assert!(
        feet.len() >= 2,
        "the walk raises its foot events: {raised:?}"
    );

    go(&mut g, &mut f, 370.0, 2.0);
    println!("running: {:?}", playing(&g));
    assert!(
        any(&playing(&g), "run"),
        "{:?} {:?}",
        playing(&g),
        g.states()
    );

    f.sprinting = true;
    go(&mut g, &mut f, 500.0, 2.0);
    println!("sprinting: {:?}", playing(&g));
    assert!(
        any(&playing(&g), "sprint"),
        "{:?} {:?}",
        playing(&g),
        g.states()
    );
    f.sprinting = false;

    go(&mut g, &mut f, 0.0, 1.5);
    g.act(PlayerAct::Jump);
    f.grounded = false;
    go(&mut g, &mut f, 0.0, 0.5);
    println!("jumping: {:?}", playing(&g));
    assert!(
        any(&playing(&g), "jump"),
        "{:?} {:?}",
        playing(&g),
        g.states()
    );
    f.grounded = true;
    go(&mut g, &mut f, 0.0, 1.5);
    println!("landed: {:?}", playing(&g));
    assert!(!any(&playing(&g), "jumpfall"), "{:?}", g.states());

    // A sword drawn (the graph's 2).
    f.drawn = Some(Hands { right: 2, left: 0 });
    let raised = go(&mut g, &mut f, 0.0, 2.0);
    println!("drawn: {:?}", playing(&g));
    assert!(
        raised.iter().any(|e| e.eq_ignore_ascii_case("weaponDraw")),
        "drawing raises weaponDraw: {raised:?}"
    );
    assert!(
        any(&playing(&g), "1hm"),
        "{:?} {:?}",
        playing(&g),
        g.states()
    );

    g.act(PlayerAct::Attack {
        swing: Swing::Right,
        power: false,
    });
    let raised = go(&mut g, &mut f, 0.0, 0.4);
    println!("attacking: {:?}", playing(&g));
    assert!(
        any(&playing(&g), "attack"),
        "{:?} {:?}",
        playing(&g),
        g.states()
    );
    go(&mut g, &mut f, 0.0, 1.5);
    println!("attack raised {raised:?}");

    // A power attack moving forward lunges.
    go(&mut g, &mut f, 80.0, 1.0);
    g.act(PlayerAct::Attack {
        swing: Swing::Right,
        power: true,
    });
    g.take_root_motion();
    let mut lunge = 0.0;
    let mut clips = Vec::new();
    let mut clip_total = 0.0;
    for _ in 0..(2.0 / DT) as usize {
        g.update(&f, DT);
        lunge += g.take_root_motion().at.y;
        if clips.is_empty() && any(&playing(&g), "power") {
            clips = playing(&g);
            clip_total = g
                .clips()
                .iter()
                .filter_map(|c| g.project().motion(c.animation))
                .map(|m| sky_game::root_motion::total(m).at.y)
                .fold(0.0, f32::max);
        }
    }
    println!(
        "power attack: {clips:?}, lunged {lunge:.1} units forward of the clip's {clip_total:.1}"
    );
    assert!(any(&clips, "power"), "{:?}", g.states());
    assert!(lunge > 20.0, "a forward power attack lunges: {lunge}");
    assert!(
        (lunge - clip_total).abs() < 0.05 * clip_total,
        "the lunge is the clip's root motion, once: {lunge} of {clip_total}"
    );

    f.drawn = None;
    go(&mut g, &mut f, 0.0, 2.0);
    println!("sheathed: {:?}", playing(&g));
    assert!(!any(&playing(&g), "1hm_"), "{:?}", g.states());
}

/// A shout's `shoutStart` (owed by the fights, sent to the player's
/// graph) starts the player's inhale; the project knows `shoutRelease`.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_s_graph_starts_a_shout() {
    let Some((p, _)) = male() else { return };
    let mut g = PlayerGraph::new(p);
    let mut f = PlayerFrame {
        grounded: true,
        ..PlayerFrame::default()
    };
    go(&mut g, &mut f, 0.0, 1.0);
    assert!(g.send_event("shoutStart"), "the project knows shoutStart");
    go(&mut g, &mut f, 0.0, 0.3);
    println!("shouting: {:?}", playing(&g));
    assert!(
        any(&playing(&g), "shout_inhale"),
        "{:?} {:?}",
        playing(&g),
        g.states()
    );
    assert!(
        g.send_event("shoutRelease"),
        "the project knows shoutRelease"
    );
}

struct VfsScripts(Arc<Vfs>);

impl ScriptSource for VfsScripts {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
        self.0.read(&path).ok().map(|d| d.into_owned())
    }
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

/// `ResourceFurnitureScript` (a woodchopping block) registers for the
/// player's `AddToInventory` when it is used, and gives firewood when
/// the player's chopping clip raises it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_woodchopping_block_gives_firewood_on_the_player_s_chop_events() {
    let Some(dir) = data() else { return };
    let world = Arc::new(World::open(&dir, &["Skyrim.esm", "Update.esm"]).expect("world"));
    let v = vfs(&dir);
    let project = vfs_projects(Arc::clone(&v))("meshes/actors/character/defaultmale.hkx")
        .expect("the male project");
    let blocks: Vec<GlobalFormId> = world
        .ids_with_signature(*b"FURN")
        .into_iter()
        .filter(|&f| edid(&world, f).eq_ignore_ascii_case("WoodChoppingBlock"))
        .collect();
    assert!(!blocks.is_empty(), "no WoodChoppingBlock");
    let mut rt = Runtime::new(
        Arc::clone(&world),
        VfsScripts(Arc::clone(&v)),
        MemoryLog::default(),
    );
    rt.start_new_game().expect("startup");
    let step = |rt: &mut Runtime| {
        for _ in 0..10 {
            rt.advance_time(Duration::from_secs_f64(1.0 / 60.0), false, 0.0);
            rt.run_ops(500_000);
        }
    };
    step(&mut rt);
    let block = world
        .ids_with_signature(*b"REFR")
        .into_iter()
        .find(|&r| rt.base_of(r).is_some_and(|b| blocks.contains(&b)))
        .expect("a placed woodchopping block");
    println!("block {:08x}", block.0);
    let me = rt.player();
    // The player's graph is loaded, with its events.
    rt.set_animation_graph(
        me,
        Some(Arc::new(AnimationGraph::new(
            project.events.iter().map(String::as_str),
        ))),
    );
    let firewood = sky_game::player::find_item(&world, "Firewood01").expect("Firewood01");
    for axe in ["Axe01", "DLC2RR03NoStoneAxe"] {
        if let Some(a) = sky_game::player::find_item(&world, axe) {
            rt.add_item(me, a, 1);
        }
    }
    rt.reference_loaded(block);
    step(&mut rt);
    let before = rt.item_count(me, firewood);
    rt.activate(block, Some(me));
    step(&mut rt);
    assert!(
        rt.wants_animation_events(me),
        "the block's script did not register for the player's events: {:?}",
        rt.take_messages()
    );
    // The chopping clip's annotations, a few chops.
    for _ in 0..3 {
        rt.animation_events(me, ["SoundPlay.NPCHumanWoodChop", "AddToInventory"]);
        step(&mut rt);
    }
    let after = rt.item_count(me, firewood);
    for m in rt.take_messages() {
        if let Message::Trace { text, .. } = m {
            println!("trace: {text}");
        }
    }
    println!("firewood: {before} -> {after}");
    assert!(after > before, "no firewood for the chops");
    // Getting up ends the registration.
    rt.animation_events(me, ["IdleFurnitureExit"]);
    step(&mut rt);
    let n = rt.item_count(me, firewood);
    rt.animation_events(me, ["AddToInventory"]);
    step(&mut rt);
    println!("after getting up: {}", rt.item_count(me, firewood));
    assert_eq!(
        rt.item_count(me, firewood),
        n,
        "still registered after getting up"
    );
}

/// The player on a woodchopping block: the idle tree's enter idle for the
/// block's keywords plays through the player's own graph, whose chopping
/// clip raises `AddToInventory` (what `ResourceFurnitureScript` gives
/// firewood for), and the exit takes it out again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_s_graph_chops_wood_on_a_woodchopping_block() {
    use sky_ai::furniture::{MarkerUse, Side};
    use sky_game::animation::PoseEvents;
    use sky_game::idles::{FurnitureAsk, IdleTree, project_behavior};
    let Some((project, _)) = male() else { return };
    let dir = data().expect("data");
    let world = World::open(&dir, &["Skyrim.esm", "Update.esm"]).expect("world");
    let tree = IdleTree::read(&world);
    let block = world
        .ids_with_signature(*b"FURN")
        .into_iter()
        .find(|&f| edid(&world, f).eq_ignore_ascii_case("WoodChoppingBlock"))
        .expect("WoodChoppingBlock");
    let keywords = sky_game::furniture::FurnitureRecord::read(&world, block)
        .expect("a FURN")
        .keywords;
    let behavior = project_behavior(&project);
    let mut picked = None;
    'find: for anim_type in [1u16, 4, 2] {
        for side in [Side::Front, Side::Left, Side::Right, Side::Behind] {
            let ask = FurnitureAsk {
                actor_keywords: Vec::new(),
                actor: GlobalFormId::new(0, 0x14),
                furniture: block,
                keywords: keywords.clone(),
                anim_type,
                entry: side.bit(),
                child: false,
            };
            if let Some(e) = tree.furniture_events(&behavior, &ask) {
                picked = Some((anim_type, side, e));
                break 'find;
            }
        }
    }
    let (anim_type, side, (enter, exit)) = picked.expect("the idle tree's woodchopping idles");
    println!("type {anim_type} {side:?}: {enter} / {exit}");
    let mut g = PlayerGraph::new(Arc::clone(&project));
    let pose = (
        MarkerUse::from_animation_type(anim_type).expect("use"),
        side,
        false,
    );
    let mut f = PlayerFrame {
        grounded: true,
        ..PlayerFrame::default()
    };
    for _ in 0..10 {
        g.update(&f, DT);
    }
    g.set_pose_events(Some(PoseEvents {
        quick_exit: None,
        enter,
        exit,
        instant: None,
    }));
    f.pose = Some(pose);
    let mut raised = Vec::new();
    for _ in 0..(20.0 / DT) as usize {
        g.update(&f, DT);
        raised.extend(g.raised_events().map(str::to_owned));
    }
    println!("states: {:?}", g.states());
    println!("raised: {raised:?}");
    let chops = raised.iter().filter(|e| *e == "AddToInventory").count();
    assert!(chops > 0, "no AddToInventory in 20 s: {raised:?}");
    // The axe and the split logs ([`sky_game::anim_objects`]).
    let held: Vec<&str> = g.held().drawn().collect();
    assert!(
        held.contains(&"AnimObjectAxe") && held.contains(&"AnimObjectChopWoodLeft"),
        "{held:?}"
    );
    // Getting up.
    f.pose = None;
    let mut up = Vec::new();
    for _ in 0..(8.0 / DT) as usize {
        g.update(&f, DT);
        up.extend(g.raised_events().map(str::to_owned));
    }
    println!("getting up: {up:?}");
    assert!(!g.busy(), "still getting up after 8 s");
    assert!(g.held().is_empty(), "{:?}", g.held());
}

/// One way of leaving the ground and coming back.
struct Hop {
    name: &'static str,
    /// Speed before leaving the ground, and in the air and after.
    before: f32,
    after: f32,
    /// Seconds off the ground.
    air: f32,
    /// The jump key, or off a ledge.
    key: bool,
    sprinting: bool,
    sneaking: bool,
    drawn: bool,
}

const fn hop(name: &'static str, before: f32, after: f32, air: f32) -> Hop {
    Hop {
        name,
        before,
        after,
        air,
        key: true,
        sprinting: false,
        sneaking: false,
        drawn: false,
    }
}

fn hops() -> Vec<Hop> {
    let mut all = vec![
        hop("running jump", 370.0, 370.0, 0.8),
        hop("walking jump", 80.0, 80.0, 0.8),
        hop("standing jump, moving in the air", 0.0, 370.0, 0.8),
        hop("short hop", 370.0, 370.0, 0.15),
        hop("standing short hop, then moving", 0.0, 370.0, 0.15),
        hop("jump just over the threshold", 370.0, 370.0, 0.3),
        hop("long jump", 370.0, 370.0, 1.6),
    ];
    for (name, air) in [("running off a ledge", 0.8), ("walking down a step", 0.15)] {
        all.push(Hop {
            key: false,
            ..hop(name, 370.0, 370.0, air)
        });
    }
    all.push(Hop {
        sprinting: true,
        ..hop("sprinting jump", 500.0, 500.0, 0.8)
    });
    all.push(Hop {
        sneaking: true,
        ..hop("sneaking jump", 100.0, 100.0, 0.8)
    });
    all.push(Hop {
        drawn: true,
        ..hop("running jump, sword drawn", 370.0, 370.0, 0.8)
    });
    all.push(Hop {
        drawn: true,
        ..hop("short hop, sword drawn", 370.0, 370.0, 0.15)
    });
    all.push(Hop {
        drawn: true,
        sneaking: true,
        ..hop("sneaking jump, sword drawn", 100.0, 100.0, 0.8)
    });
    all
}

/// Runs `h` on `g`; `Err` says what the heaviest clip was when it was
/// not a walk, run or sprint clip from half a second after the landing on.
fn land(g: &mut PlayerGraph, h: &Hop) -> Result<(), String> {
    let mut f = PlayerFrame {
        grounded: true,
        yaw: std::f32::consts::FRAC_PI_2,
        drawn: h.drawn.then_some(Hands { right: 1, left: 0 }),
        ..PlayerFrame::default()
    };
    go(g, &mut f, 0.0, 2.0);
    // Crouched with the weapon already out, as a player does.
    f.sneaking = h.sneaking;
    go(g, &mut f, 0.0, 1.0);
    f.sprinting = h.sprinting;
    go(g, &mut f, h.before, 2.0);
    let armed = g.states().iter().any(|s| s == "Weap_Readied_State");
    assert_eq!(armed, h.drawn, "{}: {:?}", h.name, g.states());
    if h.key {
        g.act(PlayerAct::Jump);
    }
    f.grounded = false;
    go(g, &mut f, h.after, h.air);
    f.grounded = true;
    go(g, &mut f, h.after, 0.5);
    for k in 0..60 {
        go(g, &mut f, h.after, DT * 1.01);
        if armed && !g.states().iter().any(|s| s == "Weap_Readied_State") {
            return Err(format!("the weapon is put away: {:?}", g.states()));
        }
        let clip = playing(g).first().cloned().unwrap_or_default();
        if !["walk", "run", "sprint"].iter().any(|w| clip.contains(w)) {
            return Err(format!(
                "{:.2} s after landing: {:?} {:?}",
                0.5 + k as f32 * DT,
                playing(g),
                g.states()
            ));
        }
    }
    Ok(())
}

/// After a landing while moving the player's graph walks or runs again,
/// third person and first.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_s_graph_walks_on_after_landing() {
    let Some((third, v)) = male() else { return };
    let first = vfs_projects(Arc::clone(&v))(sky_world::actors::FIRST_PERSON_BEHAVIOR)
        .expect("the first person project");
    let mut failed = Vec::new();
    for h in hops() {
        for (view, mut g) in [
            ("third", PlayerGraph::new(Arc::clone(&third))),
            ("first", PlayerGraph::first_person(Arc::clone(&first))),
        ] {
            match land(&mut g, &h) {
                Ok(()) => println!("{view} {}: ok {:?}", h.name, playing(&g)),
                Err(e) => {
                    println!("{view} {}: FAILED {e}", h.name);
                    failed.push(format!("{view} {}: {e}", h.name));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Sitting down with the weapon just put away (as the session does it):
/// fully drawn, still being drawn, put away a moment before, in the air,
/// sneaking or sprinting. The graph gets onto the chair all the same, and
/// getting up lets go in the clip's time.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_sits_and_gets_up_with_a_weapon_just_put_away() {
    let Some((p, v)) = male() else { return };
    let first = vfs_projects(v)(sky_world::actors::FIRST_PERSON_BEHAVIOR)
        .expect("the first person project");
    let sit = Some((MarkerUse::Sit, Side::Front, false));
    let sword = Some(Hands { right: 1, left: 0 });
    let spell = Some(Hands { right: 9, left: 0 });
    let fists = Some(Hands { right: 0, left: 0 });
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum How {
        Stand,
        Air,
        Sneak,
        Sprint,
        // A bow drawn, or a spell held, as the session lets go of it.
        Bow,
        Cast,
    }
    let mut failed = Vec::new();
    for first_person in [false, true] {
        for (drawn, drawing, before, how) in [
            (None, 0.0, 0.0, How::Stand),
            (sword, 2.0, 0.0, How::Stand),
            (sword, 0.1, 0.0, How::Stand),
            (sword, 0.5, 0.0, How::Stand),
            (spell, 2.0, 0.0, How::Stand),
            (spell, 0.3, 0.0, How::Stand),
            (fists, 2.0, 0.0, How::Stand),
            (fists, 0.3, 0.0, How::Stand),
            (sword, 2.0, 0.1, How::Stand),
            (sword, 2.0, 0.6, How::Stand),
            (None, 0.0, 0.0, How::Air),
            (sword, 2.0, 0.0, How::Air),
            (None, 0.0, 0.0, How::Sneak),
            (sword, 2.0, 0.0, How::Sneak),
            (None, 0.0, 0.0, How::Sprint),
            (Some(Hands { right: 7, left: 7 }), 2.0, 0.0, How::Bow),
            (spell, 2.0, 0.0, How::Cast),
        ] {
            let name = format!("{drawn:?} for {drawing}, away {before}, {how:?}, {first_person}");
            let mut g = if first_person {
                PlayerGraph::first_person(Arc::clone(&first))
            } else {
                PlayerGraph::new(Arc::clone(&p))
            };
            let mut f = PlayerFrame {
                grounded: true,
                ..PlayerFrame::default()
            };
            go(&mut g, &mut f, 0.0, 1.0);
            f.drawn = drawn;
            go(&mut g, &mut f, 0.0, drawing);
            match how {
                How::Stand => {}
                How::Air => {
                    g.act(PlayerAct::Jump);
                    f.grounded = false;
                    go(&mut g, &mut f, 0.0, 0.2);
                    f.grounded = true;
                }
                How::Sneak => {
                    f.sneaking = true;
                    go(&mut g, &mut f, 0.0, 1.0);
                }
                How::Sprint => {
                    f.sprinting = true;
                    go(&mut g, &mut f, 400.0, 1.0);
                }
                How::Bow => {
                    g.act(PlayerAct::BowDraw { crossbow: false });
                    go(&mut g, &mut f, 0.0, 2.0);
                    g.act(PlayerAct::BowRelease);
                }
                How::Cast => {
                    let cast = |on| PlayerAct::Cast { right: true, on };
                    g.act(cast(true));
                    go(&mut g, &mut f, 0.0, 2.0);
                    g.act(cast(false));
                }
            }
            if before > 0.0 {
                f.drawn = None;
                go(&mut g, &mut f, 0.0, before);
            }
            f.drawn = None;
            f.sneaking = false;
            f.sprinting = false;
            f.pose = sit;
            go(&mut g, &mut f, 0.0, 6.0);
            let seated = playing(&g);
            f.pose = None;
            let mut held = 0.0;
            loop {
                g.update(&f, DT);
                if !g.busy() || held > 30.0 {
                    break;
                }
                held += DT;
            }
            println!("{name}: seated {seated:?}, held {held:.2} s");
            if !any(&seated, "chair") || !(0.3..4.0).contains(&held) {
                failed.push(name);
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The graph is told the player sneaks or sprints for as long as it does,
/// so that the state machines it enters meanwhile hear it (issue #295).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn sneaking_and_sprinting_survive_starting_to_move_and_drawing() {
    let Some((p, _)) = male() else { return };
    let standing = || PlayerFrame {
        grounded: true,
        ..PlayerFrame::default()
    };
    let mut wrong = Vec::new();
    let mut check = |what: String, g: &PlayerGraph, clip: &str| {
        println!("{what}: {:?}", playing(g));
        if !any(&playing(g), clip) {
            wrong.push(format!("{what}: {:?}", playing(g)));
        }
    };
    let sword = Some(Hands { right: 1, left: 0 });
    for drawn in [None, sword] {
        for speed in [80.0, 370.0] {
            let mut g = PlayerGraph::new(Arc::clone(&p));
            let mut f = PlayerFrame {
                drawn,
                ..standing()
            };
            go(&mut g, &mut f, 0.0, 2.0);
            f.sneaking = true;
            go(&mut g, &mut f, 0.0, 2.0);
            go(&mut g, &mut f, speed, 1.0);
            check(format!("sneak {drawn:?} at {speed}"), &g, "sneak");
            f.sneaking = false;
            go(&mut g, &mut f, speed, 1.0);
            let gait = if speed > 100.0 { "run" } else { "walk" };
            check(format!("stood up {drawn:?} at {speed}"), &g, gait);
        }
        for into_the_run in [0.2, 0.4] {
            let mut g = PlayerGraph::new(Arc::clone(&p));
            let mut f = PlayerFrame {
                drawn,
                ..standing()
            };
            go(&mut g, &mut f, 0.0, 2.0);
            go(&mut g, &mut f, 370.0, into_the_run);
            f.sprinting = true;
            go(&mut g, &mut f, 500.0, 2.0);
            let what = format!("sprint {into_the_run} s into a run, {drawn:?}");
            check(what, &g, "sprint");
        }
    }
    // Drawing and crouching on one frame.
    let mut g = PlayerGraph::new(Arc::clone(&p));
    let mut f = standing();
    go(&mut g, &mut f, 0.0, 2.0);
    f.sneaking = true;
    f.drawn = sword;
    go(&mut g, &mut f, 0.0, 3.0);
    check("draw and crouch".into(), &g, "sneak1hm");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The heaviest the clips named `what` get over `seconds` more.
fn heaviest(g: &mut PlayerGraph, f: &mut PlayerFrame, speed: f32, seconds: f32, what: &str) -> f32 {
    let mut most = 0.0f32;
    for _ in 0..(seconds / DT) as usize {
        go(g, f, speed, DT * 1.5);
        let clips = playing(g);
        let sum = g
            .clips()
            .iter()
            .zip(&clips)
            .filter(|(_, n)| n.contains(what))
            .map(|(c, _)| c.weight)
            .sum();
        most = most.max(sum);
    }
    most
}

/// What the player does while it sneaks, sprints, walks or runs shows,
/// though the graph is told the stance and the movement all the while, and
/// the stance is back afterwards: in both views.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn acts_show_while_sneaking_and_sprinting_in_both_views() {
    let Some((third, v)) = male() else { return };
    let first = vfs_projects(v)(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("first person");
    let hit = |swing, power| PlayerAct::Attack { swing, power };
    let cast = |on| PlayerAct::Cast { right: true, on };
    let block = PlayerAct::Block;
    let (sword, shield, torch) = ((1, 0), (1, 10), (1, 11));
    let (great, axe) = ((5, 5), (6, 6));
    // The hands, what comes before, the act (none: it is staggered) and the
    // clip it shows, what ends it.
    let bow = PlayerAct::BowDraw { crossbow: false };
    let mut cases = vec![
        (sword, None, None, "stagger", None),
        (sword, None, Some(hit(Swing::Right, false)), "attack", None),
        (sword, None, Some(hit(Swing::Right, true)), "attack", None),
        (great, None, Some(hit(Swing::Right, false)), "attack", None),
        ((7, 7), None, Some(bow), "bow_", Some(PlayerAct::BowRelease)),
        ((9, 9), None, Some(cast(true)), "mrh_", Some(cast(false))),
    ];
    for hands in [sword, shield, torch, great, axe] {
        cases.push((
            hands,
            None,
            Some(block(true)),
            "blockidle",
            Some(block(false)),
        ));
        let bash = PlayerAct::Bash;
        cases.push((
            hands,
            Some(block(true)),
            Some(bash),
            "bash",
            Some(block(false)),
        ));
        // The block is up again after its bash.
        cases.push((
            hands,
            Some(bash),
            Some(block(true)),
            "blockidle",
            Some(block(false)),
        ));
    }
    let mut wrong = Vec::new();
    for (view, project) in [("first", &first), ("third", &third)] {
        for &((right, left), before, act, clip, end) in &cases {
            for (stance, speed) in [
                ("sneak", 0.0f32),
                ("sneak", 80.0),
                ("sprint", 500.0),
                ("walk", 80.0),
                ("run", 370.0),
            ] {
                // The graph takes no `attackPowerStart_Sprint`, told the
                // stance again or not (issue #324).
                let power = matches!(act, Some(PlayerAct::Attack { power: true, .. }));
                if power && stance == "sprint" {
                    continue;
                }
                let mut g = match view {
                    "first" => PlayerGraph::first_person(Arc::clone(project)),
                    _ => PlayerGraph::new(Arc::clone(project)),
                };
                let mut f = PlayerFrame {
                    grounded: true,
                    drawn: Some(Hands { right, left }),
                    ..PlayerFrame::default()
                };
                go(&mut g, &mut f, 0.0, 2.0);
                f.sneaking = stance == "sneak";
                go(&mut g, &mut f, speed.min(370.0), 1.0);
                f.sprinting = stance == "sprint";
                go(&mut g, &mut f, speed, 1.0);
                if let Some(b) = before {
                    g.act(b);
                    go(&mut g, &mut f, speed, 0.5);
                }
                match act {
                    Some(a) => g.act(a),
                    None => {
                        g.send_event("staggerStart");
                    }
                }
                // The fight holds the spell; on the move, first person
                // charges in its walking arms.
                if clip == "mrh_" {
                    f.casting[1] = Some(CastPose {
                        start: "MRh_SpellAimedStart",
                        dual: false,
                        stream: false,
                        charged: false,
                    });
                }
                let shown = heaviest(&mut g, &mut f, speed, 1.5, clip);
                let during = playing(&g);
                if let Some(e) = end {
                    g.act(e);
                    f.casting = Default::default();
                }
                go(&mut g, &mut f, speed, 3.0);
                let what = format!("{view} person {stance} {speed} {right}/{left} {act:?}");
                println!("{what}: {shown:.2} {during:?}, then {:?}", playing(&g));
                // A cast is an arm laid over the pose.
                let least = if clip == "mrh_" { 0.2 } else { 0.45 };
                if shown < least {
                    wrong.push(format!("{what}: {clip} at {shown:.2}: {during:?}"));
                }
                if stance == "sneak" && !any(&playing(&g), "sneak") {
                    wrong.push(format!("{what}: no sneak after: {:?}", playing(&g)));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A save loaded with the block up (or after dying behind it), whose button
/// is never let go: the block is down in both views, and sneaking off
/// crouches.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_takes_the_block_down_in_both_views() {
    let Some((third, v)) = male() else { return };
    let first = vfs_projects(v)(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("first person");
    let mut driver = AiDriver::new(AiConfig::default());
    driver.set_player_graph(Some(PlayerGraph::new(third)));
    driver.set_view_graph(Some(PlayerGraph::first_person(first)));
    let mut f = PlayerFrame {
        grounded: true,
        drawn: Some(Hands { right: 1, left: 10 }),
        ..PlayerFrame::default()
    };
    let walk = |d: &mut AiDriver, f: &mut PlayerFrame, speed: f32, seconds: f32| {
        for _ in 0..(seconds / DT) as usize {
            f.feet += Vec3::X * speed * DT;
            f.speed = speed;
            d.animate_player(f, DT, GlobalFormId::new(0, 7));
        }
        [d.player_graph(), d.view_graph()].map(|g| playing(g.expect("a graph")))
    };
    walk(&mut driver, &mut f, 0.0, 2.0);
    driver.player_act(PlayerAct::Block(true));
    for clips in walk(&mut driver, &mut f, 0.0, 1.0) {
        assert!(any(&clips, "blockidle"), "{clips:?}");
    }
    driver.forget_fights();
    for clips in walk(&mut driver, &mut f, 0.0, 1.0) {
        assert!(!any(&clips, "blockidle"), "{clips:?}");
    }
    f.sneaking = true;
    walk(&mut driver, &mut f, 0.0, 1.0);
    for clips in walk(&mut driver, &mut f, 80.0, 1.0) {
        assert!(any(&clips, "sneak"), "{clips:?}");
    }
}

/// Another game loaded while the hands are bound off the cart, or in the
/// frame that binds them: the player of that game has them free.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_lets_go_of_bound_hands() {
    let Some((third, _)) = male() else { return };
    let mut driver = AiDriver::new(AiConfig::default());
    driver.set_player_graph(Some(PlayerGraph::new(third)));
    let f = PlayerFrame {
        grounded: true,
        ..PlayerFrame::default()
    };
    let me = GlobalFormId::new(0, 0x14);
    let stand = |d: &mut AiDriver, seconds: f32| {
        for _ in 0..(seconds / DT) as usize {
            d.animate_player(&f, DT, GlobalFormId::new(0, 7));
        }
        playing(d.player_graph().expect("a graph"))
    };
    let bound = "offsetboundstanding.hkx";
    for event in ["OffsetBoundStandingStart", "OffsetBoundStandingCartStart"] {
        stand(&mut driver, 1.0);
        driver.send_to_graph(me, me, event);
        let clips = stand(&mut driver, 1.0);
        assert!(any(&clips, bound), "{event}: {clips:?}");
        driver.forget_fights();
        let clips = stand(&mut driver, 1.0);
        assert!(!any(&clips, bound), "{event}: {clips:?}");

        driver.send_to_graph(me, me, event);
        driver.forget_fights();
        let clips = stand(&mut driver, 1.0);
        assert!(!any(&clips, bound), "{event}, not taken yet: {clips:?}");
    }
}

/// The graph of an NPC that sneaks plays the sneaking clips, standing and
/// walking.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sneaking_npc_s_graph_crouches() {
    let Some((p, _)) = male() else { return };
    let mut g = Animator::new(p, 0.0);
    let mut feet = Vec3::ZERO;
    let mut go = |g: &mut Animator, speed: f32| -> Vec<String> {
        for _ in 0..60 {
            feet.x += speed * DT;
            g.update(feet, 0.0, speed, None, DT);
        }
        g.clips()
            .iter()
            .filter_map(|c| g.project().animation_path(c.animation))
            .map(|p| p.to_ascii_lowercase())
            .collect()
    };
    go(&mut g, 0.0);
    g.set_sneaking(true);
    let still = go(&mut g, 0.0);
    assert!(any(&still, "sneak"), "{still:?}");
    let walking = go(&mut g, 80.0);
    assert!(any(&walking, "sneakwalk"), "{walking:?}");
    g.set_sneaking(false);
    let up = go(&mut g, 80.0);
    assert!(!any(&up, "sneak"), "{up:?}");
}

/// How much of the clips playing walk, run or sprint.
fn gait(g: &PlayerGraph) -> f32 {
    // By what each clip holds of the root: under a bone switch one half
    // has the legs and the root, the other none.
    let p = g.animator().project();
    let root = |c: &sky_hkx::graph::ClipSample| {
        c.mask
            .map_or(1.0, |m| sky_hkx::graph::bone_weight(p.bone_weights(m), 0))
    };
    let all: f32 = g.clips().iter().map(|c| c.weight * root(c)).sum();
    let legs: f32 = (g.clips().iter().zip(playing(g)))
        .filter(|(_, n)| ["walk", "run", "sprint"].iter().any(|w| n.contains(w)))
        .map(|(c, _)| c.weight * root(c))
        .sum();
    legs / all.max(1e-6)
}

/// The hands, the act (none: the weapons put away) and what ends it
/// (none: they are drawn again).
type OnTheMove = ((u8, u8), Option<PlayerAct>, Option<PlayerAct>);

/// A player that keeps moving walks on after what it did: the graph's
/// cast, block and draw states end in standing ones, which hear nothing of
/// a movement that started before them (issue #344).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_walks_on_after_what_it_did_on_the_move() {
    let Some((third, v)) = male() else { return };
    let first = vfs_projects(v)(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("first person");
    let cast = |right, on| PlayerAct::Cast { right, on };
    let hit = |power| PlayerAct::Attack {
        swing: Swing::Right,
        power,
    };
    let block = PlayerAct::Block;
    let bow = PlayerAct::BowDraw { crossbow: false };
    let cases: [OnTheMove; 11] = [
        ((9, 9), Some(cast(true, true)), Some(cast(true, false))),
        ((9, 9), Some(cast(false, true)), Some(cast(false, false))),
        ((0, 0), Some(hit(false)), None),
        ((0, 0), Some(hit(true)), None),
        ((1, 0), Some(hit(true)), None),
        ((1, 0), Some(block(true)), Some(block(false))),
        ((1, 11), Some(block(true)), Some(block(false))),
        ((7, 7), Some(bow), Some(PlayerAct::BowRelease)),
        ((7, 7), Some(bow), Some(PlayerAct::BowCancel)),
        ((1, 0), None, None),
        ((1, 11), None, None),
    ];
    let mut wrong = Vec::new();
    for (view, project) in [("first", &first), ("third", &third)] {
        for ((right, left), act, end) in cases {
            for (stance, speed) in [
                ("walk", 80.0),
                ("run", 370.0),
                ("sneak", 80.0),
                ("sprint", 500.0),
            ] {
                let mut g = match view {
                    "first" => PlayerGraph::first_person(Arc::clone(project)),
                    _ => PlayerGraph::new(Arc::clone(project)),
                };
                let hands = Some(Hands { right, left });
                let mut f = PlayerFrame {
                    grounded: true,
                    drawn: hands,
                    ..PlayerFrame::default()
                };
                go(&mut g, &mut f, 0.0, 2.0);
                f.sneaking = stance == "sneak";
                go(&mut g, &mut f, speed, 1.0);
                f.sprinting = stance == "sprint";
                go(&mut g, &mut f, speed, 1.0);
                match act {
                    Some(a) => g.act(a),
                    None => f.drawn = None,
                }
                go(&mut g, &mut f, speed, 1.0);
                match end {
                    Some(e) => g.act(e),
                    None => f.drawn = hands,
                }
                let raised = go(&mut g, &mut f, speed, 3.0);
                // The feet step on: the walk is not started over each frame.
                let steps = raised.iter().filter(|e| e.starts_with("Foot")).count();
                let weight = gait(&g);
                if weight < 0.4 || steps < 2 || (stance == "sneak" && !any(&playing(&g), "sneak")) {
                    wrong.push(format!(
                        "{view} person {stance} {right}/{left} {act:?}: {:?}",
                        playing(&g)
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of them: {wrong:#?}", wrong.len());
}

/// Telling the movement again does not cut an attack made on the move: it
/// still raises its hit and its end.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_attack_on_the_move_still_hits_and_ends() {
    let Some((third, v)) = male() else { return };
    let first = vfs_projects(v)(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("first person");
    let mut wrong = Vec::new();
    for (view, project) in [("first", &first), ("third", &third)] {
        for (right, power) in [(0, false), (0, true), (1, false), (1, true), (5, false)] {
            for speed in [80.0, 370.0] {
                let mut g = match view {
                    "first" => PlayerGraph::first_person(Arc::clone(project)),
                    _ => PlayerGraph::new(Arc::clone(project)),
                };
                let mut f = PlayerFrame {
                    grounded: true,
                    drawn: Some(Hands { right, left: 0 }),
                    ..PlayerFrame::default()
                };
                go(&mut g, &mut f, 0.0, 2.0);
                go(&mut g, &mut f, speed, 2.0);
                g.act(PlayerAct::Attack {
                    swing: Swing::Right,
                    power,
                });
                let raised = go(&mut g, &mut f, speed, 3.0);
                for e in ["HitFrame", "attackStop"] {
                    if !raised.iter().any(|r| r.eq_ignore_ascii_case(e)) {
                        wrong.push(format!(
                            "{view} {right} {power} {speed}: no {e}: {raised:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The movement told again is not owed: when an attack is taken in the
/// same update instead, it does not take the graph out of the block that
/// follows.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_block_after_two_attacks_on_the_move_keeps_its_pose() {
    let Some((third, v)) = male() else { return };
    let first = vfs_projects(v)(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("first person");
    let hit = PlayerAct::Attack {
        swing: Swing::Right,
        power: false,
    };
    let mut lost = Vec::new();
    for (view, project) in [("first", &first), ("third", &third)] {
        // The second attack around the first one's end, frame by frame.
        for gap in 25..60 {
            let mut g = match view {
                "first" => PlayerGraph::first_person(Arc::clone(project)),
                _ => PlayerGraph::new(Arc::clone(project)),
            };
            let mut f = PlayerFrame {
                grounded: true,
                drawn: Some(Hands { right: 1, left: 0 }),
                ..PlayerFrame::default()
            };
            go(&mut g, &mut f, 0.0, 2.0);
            go(&mut g, &mut f, 80.0, 2.0);
            g.act(hit);
            for _ in 0..gap {
                go(&mut g, &mut f, 80.0, DT);
            }
            g.act(hit);
            go(&mut g, &mut f, 80.0, 0.5);
            g.act(PlayerAct::Block(true));
            go(&mut g, &mut f, 80.0, 2.0);
            if !any(&playing(&g), "blockidle") {
                lost.push(format!("{view} person, {gap} frames: {:?}", playing(&g)));
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

/// A draw the graph is not told the end of stays drawn: a bow tap and a
/// crossbow let go early end with `attackStop`.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_draw_let_go_early_ends_in_the_graph_only_when_told() {
    let Some((p, _)) = male() else { return };
    for (hand, crossbow) in [(7, false), (12, true)] {
        for told in [false, true] {
            let mut g = PlayerGraph::new(Arc::clone(&p));
            let mut f = PlayerFrame {
                grounded: true,
                drawn: Some(Hands {
                    right: hand,
                    left: 0,
                }),
                ..PlayerFrame::default()
            };
            go(&mut g, &mut f, 0.0, 2.0);
            g.act(PlayerAct::BowDraw { crossbow });
            go(&mut g, &mut f, 0.0, 0.1);
            if told {
                g.act(PlayerAct::BowCancel);
            }
            go(&mut g, &mut f, 0.0, 4.0);
            let after = playing(&g);
            println!("crossbow {crossbow}, told {told}: {after:?}");
            assert_eq!(any(&after, "idledrawn"), !told, "{after:?}");
        }
    }
}

/// An NPC's shout that goes: the dragon's, the draugr's and the human
/// graphs exhale, and every graph is out of the shout in the end.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_npc_s_shout_exhales_and_ends_in_its_graph() {
    let Some(data) = data() else { return };
    let load = vfs_projects(vfs(&data));
    let exhale = sky_game::combat::shout::exhale_event(3);
    for path in [
        "meshes/actors/dragon/dragonproject.hkx",
        "meshes/actors/draugr/draugrproject.hkx",
        "meshes/actors/character/defaultmale.hkx",
    ] {
        let mut a = Animator::new(load(path).expect(path), 0.0);
        let run = |a: &mut Animator, seconds: f32, what: &str| {
            (0..(seconds / DT) as usize).fold(false, |seen, _| {
                a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
                let clips = a.clips().iter();
                let mut names = clips.filter_map(|c| a.project().animation_path(c.animation));
                seen | names.any(|n| n.to_ascii_lowercase().contains(what))
            })
        };
        run(&mut a, 1.0, "");
        a.send_event("shoutStart");
        assert!(run(&mut a, 2.0, "inhale"), "{path}");
        sky_game::combat::shout::send_owed(&mut a, exhale, false);
        assert!(run(&mut a, 6.0, "exhale"), "{path}");
        assert!(!run(&mut a, 0.5, "hale"), "{path}: {:?}", a.states());
    }
}

/// With a sword in the left hand only, the left attack's event swings
/// that hand; the right's swings the fist.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_left_hand_weapon_alone_is_swung_by_the_left_attack() {
    let Some((third, v)) = male() else { return };
    let first = vfs_projects(v)(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("first person");
    for mut g in [PlayerGraph::new(third), PlayerGraph::first_person(first)] {
        let mut f = PlayerFrame {
            grounded: true,
            drawn: Some(Hands { right: 0, left: 2 }),
            ..PlayerFrame::default()
        };
        go(&mut g, &mut f, 0.0, 2.0);
        g.act(PlayerAct::Attack {
            swing: Swing::Left,
            power: false,
        });
        let mut raised = go(&mut g, &mut f, 0.0, 0.4);
        let clips = playing(&g);
        raised.extend(go(&mut g, &mut f, 0.0, 1.5));
        println!("left: {clips:?} raised {raised:?}");
        let heard =
            |raised: &[String], event: &str| raised.iter().any(|e| e.eq_ignore_ascii_case(event));
        assert!(heard(&raised, "weaponLeftSwing"), "{raised:?}");
        assert!(!heard(&raised, "weaponSwing"), "{raised:?}");
        g.act(PlayerAct::Attack {
            swing: Swing::Right,
            power: false,
        });
        let raised = go(&mut g, &mut f, 0.0, 2.0);
        println!("right: raised {raised:?}");
        assert!(heard(&raised, "weaponSwing"), "{raised:?}");
    }
}

/// A shout's exhale in the player's graphs, third and first person, and
/// in an NPC's: by the words said, weapons away and out. And what a load
/// ends: an inhale, a charge.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_shout_exhales_by_its_words_and_weapon_and_a_load_ends_it() {
    let Some((third, v)) = male() else { return };
    let first = vfs_projects(v)(sky_world::actors::FIRST_PERSON_BEHAVIOR).expect("first person");
    let sword = Some(Hands { right: 1, left: 0 });
    for (p, fp) in [(third, false), (first, true)] {
        for drawn in [None, sword] {
            for words in 1..=3 {
                let mut g = if fp {
                    PlayerGraph::first_person(Arc::clone(&p))
                } else {
                    PlayerGraph::new(Arc::clone(&p))
                };
                let mut f = PlayerFrame {
                    grounded: true,
                    drawn,
                    ..PlayerFrame::default()
                };
                go(&mut g, &mut f, 0.0, 2.0);
                g.send_owed("shoutStart");
                // A tap: the exhale is told before the graph has updated.
                let tap = words == 1;
                if !tap {
                    go(&mut g, &mut f, 0.0, 0.5);
                }
                g.send_owed(sky_game::combat::shout::exhale_event(words));
                go(&mut g, &mut f, 0.0, 0.4);
                let clips = playing(&g);
                println!("fp {fp}, drawn {drawn:?}, {words} words: {clips:?}");
                assert!(any(&clips, "shout_exhale"), "{clips:?}");
                assert_eq!(any(&clips, "medium"), words == 2, "{clips:?}");
                assert_eq!(any(&clips, "long"), words == 3, "{clips:?}");
                go(&mut g, &mut f, 0.0, 6.0);
                let clips = playing(&g);
                assert!(!any(&clips, "shout_"), "{clips:?}");
            }
        }
        // Broken off (a push, a load), the inhale ends.
        let mut g = PlayerGraph::new(Arc::clone(&p));
        let mut f = PlayerFrame {
            grounded: true,
            ..PlayerFrame::default()
        };
        go(&mut g, &mut f, 0.0, 2.0);
        // Before the graph has updated since `shoutStart`, or after.
        for inhaled in [0.0, 0.5] {
            g.send_owed("shoutStart");
            go(&mut g, &mut f, 0.0, inhaled);
            g.send_owed("shoutStop");
            go(&mut g, &mut f, 0.0, 1.0);
            assert!(!any(&playing(&g), "shout_"), "{:?}", playing(&g));
        }
        // Another cast's event does not take the waiting exhale's place.
        g.send_owed("shoutStart");
        g.send_owed(sky_game::combat::shout::exhale_event(1));
        g.send_owed("attackStop");
        go(&mut g, &mut f, 0.0, 0.4);
        assert!(any(&playing(&g), "shout_exhale"), "{:?}", playing(&g));
    }
}

/// The clips the graph plays in the sprint, jump, landing, stagger and
/// shout inhale with `drawn` in the hands.
fn clips_with(p: &Arc<sky_hkx::graph::Project>, drawn: Option<Hands>) -> [Vec<String>; 5] {
    let mut f = PlayerFrame {
        grounded: true,
        yaw: std::f32::consts::FRAC_PI_2,
        drawn,
        ..PlayerFrame::default()
    };
    let start = |f: &mut PlayerFrame| {
        let mut g = PlayerGraph::new(Arc::clone(p));
        go(&mut g, f, 0.0, 3.0);
        g
    };
    let mut g = start(&mut f);
    go(&mut g, &mut f, 370.0, 1.0);
    f.sprinting = true;
    go(&mut g, &mut f, 500.0, 2.0);
    let sprint = playing(&g);
    f.sprinting = false;

    // Every clip that plays over the frames, not only the last one's.
    let seen = |g: &mut PlayerGraph, f: &mut PlayerFrame, seconds: f32| {
        let mut all = Vec::new();
        for _ in 0..(seconds / DT) as usize {
            go(g, f, 0.0, DT * 1.5);
            all.extend(playing(g));
        }
        all.sort();
        all.dedup();
        all
    };
    let mut g = start(&mut f);
    g.act(PlayerAct::Jump);
    f.grounded = false;
    let jump = seen(&mut g, &mut f, 1.5);
    f.grounded = true;
    let land = seen(&mut g, &mut f, 0.5);

    let mut g = start(&mut f);
    g.send_event("staggerStart");
    go(&mut g, &mut f, 0.0, 0.3);
    let stagger = playing(&g);

    let mut g = start(&mut f);
    g.send_event("shoutStart");
    go(&mut g, &mut f, 0.0, 0.3);
    let shout = playing(&g);
    [sprint, jump, land, stagger, shout]
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn what_is_in_the_hands_picks_the_sprint_and_shout_clips() {
    let Some((p, v)) = male() else { return };
    // The view model's sprint goes by the same.
    let path = "meshes/actors/character/_1stperson/firstperson.hkx";
    let mut g = PlayerGraph::first_person(vfs_projects(v)(path).expect("first person"));
    let mut f = PlayerFrame {
        grounded: true,
        drawn: Some(Hands { right: 5, left: 0 }),
        ..PlayerFrame::default()
    };
    go(&mut g, &mut f, 0.0, 3.0);
    go(&mut g, &mut f, 370.0, 1.0);
    f.sprinting = true;
    go(&mut g, &mut f, 500.0, 2.0);
    let s = playing(&g);
    println!("first person greatsword sprint {s:?}");
    assert!(any(&s, "2hm_sprint"), "{s:?}");
    let hands = |right, left| Some(Hands { right, left });
    // (hands, the sprint's clips, the inhale's, the stagger's).
    let cases = [
        ("sheathed", None, "mt_sprintforward.", "mt_shout_inhale", ""),
        (
            "fists",
            hands(0, 0),
            "mt_sprintforward.",
            "mt_shout_inhale",
            "",
        ),
        (
            "sword",
            hands(2, 0),
            "mt_sprintforwardsword",
            "1hm_shout_inhale",
            "1hm",
        ),
        (
            "greatsword",
            hands(5, 0),
            "2hm_sprintforwardsword",
            "1hm_shout_inhale",
            "2hm",
        ),
        ("bow", hands(7, 0), "bow_sprint", "1hm_shout_inhale", "bow"),
        (
            "spells",
            hands(9, 9),
            "magic_sprintforward",
            "1hm_shout_inhale",
            "",
        ),
    ];
    for (name, drawn, sprint, inhale, stagger) in cases {
        let [s, jump, land, hit, shout] = clips_with(&p, drawn);
        println!(
            "{name}: sprint {s:?}\n  jump {jump:?}\n  land {land:?}\n  stagger {hit:?}\n  shout {shout:?}"
        );
        assert!(any(&s, sprint), "{name} sprints with {s:?}");
        assert!(any(&shout, inhale), "{name} inhales with {shout:?}");
        assert!(any(&hit, stagger), "{name} staggers with {hit:?}");
        // These are the same clips whatever is in the hands.
        assert!(any(&jump, "mt_jump"), "{name} jumps with {jump:?}");
        assert!(any(&land, "mt_jumpland"), "{name} lands with {land:?}");
        // A two-handed weapon or a bow takes the left arm too.
        // (An empty left hand beside a sword stays unarmed.)
        if matches!(name, "greatsword" | "bow") {
            assert!(
                !any(&s, "mt_sprintforward."),
                "{name}: the left arm is unarmed: {s:?}"
            );
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_sprint_follows_a_change_of_hands_and_a_sheathe_on_the_move() {
    let Some((p, _)) = male() else { return };
    let mut g = PlayerGraph::new(p);
    let mut f = PlayerFrame {
        grounded: true,
        drawn: Some(Hands { right: 5, left: 0 }),
        ..PlayerFrame::default()
    };
    go(&mut g, &mut f, 0.0, 3.0);
    f.sprinting = true;
    go(&mut g, &mut f, 500.0, 2.0);
    // A sword for the greatsword: the left arm is empty again.
    f.drawn = Some(Hands { right: 2, left: 0 });
    go(&mut g, &mut f, 500.0, 3.0);
    let s = playing(&g);
    assert!(any(&s, "mt_sprintforwardsword"), "{s:?}");
    assert!(any(&s, "mt_sprintforward."), "{s:?}");
    assert!(!any(&s, "2hm"), "{s:?}");
    f.drawn = None;
    go(&mut g, &mut f, 500.0, 3.0);
    let s = playing(&g);
    assert!(any(&s, "mt_sprintforward."), "{s:?}");
    assert!(!any(&s, "sword"), "{s:?}");
}

/// How high the head of the third person body the clips pose is above its
/// root: the clips blended on the skeleton, as the renderer does.
struct Poser {
    v: Arc<Vfs>,
    nif: sky_render::skin::Skeleton,
    rig: Option<sky_render::anim::Rig>,
    clips: std::collections::HashMap<String, Arc<sky_hkx::AnimationContainer>>,
    scratch: sky_render::anim::PoseScratch,
}

impl Poser {
    fn new(v: Arc<Vfs>) -> Poser {
        Poser::of(v, "meshes/actors/character/character assets/skeleton.nif")
    }

    fn of(v: Arc<Vfs>, skeleton: &str) -> Poser {
        let nif = v.read(skeleton).expect("nif");
        Poser {
            nif: sky_render::skin::Skeleton::from_nif_bytes(&nif).expect("skeleton"),
            v,
            rig: None,
            clips: Default::default(),
            scratch: Default::default(),
        }
    }

    fn head(&mut self, g: &sky_game::animation::Animator) -> f32 {
        self.height(g, "npc head [head]")
    }

    /// How high the posed node `node` stands over the feet.
    fn height(&mut self, g: &sky_game::animation::Animator, node: &str) -> f32 {
        let v = Arc::clone(&self.v);
        let read = |p: &str| {
            let bytes = v.read(p).unwrap_or_else(|_| panic!("{p}"));
            Arc::new(sky_hkx::AnimationContainer::parse(&bytes).expect("hkx"))
        };
        let project = g.project();
        let clips: Vec<_> = g
            .clips()
            .iter()
            .filter(|c| !project.is_additive(c.animation))
            .map(|c| {
                let path = project.animation_path(c.animation).expect("path");
                let clip = self
                    .clips
                    .entry(path.clone())
                    .or_insert_with(|| read(&path));
                (Arc::clone(clip), *c)
            })
            .collect();
        if self.rig.is_none() {
            let rig = read(&project.rig_path());
            let first = Arc::clone(&clips.first().expect("a clip").0);
            let rig = sky_render::anim::Rig::new(&self.nif, rig, first, "pelvis");
            self.rig = Some(rig.expect("rig binds"));
        }
        let layers: Vec<_> = clips
            .iter()
            .map(|(clip, c)| sky_render::anim::Layer {
                clip,
                time: c.time,
                weight: c.weight,
                raw_weight: c.raw_weight,
                bones: c.mask.map(|m| project.bone_weights(m)),
            })
            .collect();
        let mut world = Vec::new();
        let rig = self.rig.as_ref().expect("rig");
        rig.blend(&self.nif, &layers, &mut self.scratch, &mut world);
        world[self.nif.index[node]].transform_point3(Vec3::ZERO).z
    }
}

/// Above this the head is on the way up: standing it is at 120 (110 with a
/// sword out), sneaking between 80 and 93 (102 with bare hands or spells).
const CROUCHED: f32 = 105.0;

/// Issue #452: a sneaking body never shows a standing pose as it starts or
/// stops walking, turns back, or draws: the graph's locomotion and idle
/// machines start in the sneaking state they are in sync with
/// (`iIsInSneak`), rather than standing and blending down.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sneaking_body_never_shows_a_standing_pose() {
    let Some((p, v)) = male() else { return };
    let mut poser = Poser::new(v);
    let steps = [
        ("starts", 80.0, 1.0),
        ("stops", 0.0, 1.0),
        ("goes back", 80.0, -1.0),
        ("turns", 80.0, 1.0),
        ("runs", 370.0, 1.0),
        ("stops again", 0.0, 1.0),
    ];
    let mut wrong = Vec::new();
    let mut check = |what: String, heads: Vec<f32>| {
        let top = heads.iter().copied().fold(0.0, f32::max);
        if top > CROUCHED {
            wrong.push(format!("{what}: {heads:.0?}"));
        }
    };
    for (right, left) in [None, Some((1, 0)), Some((0, 0)), Some((9, 9))]
        .into_iter()
        .map(|h| h.unwrap_or((255, 255)))
    {
        let drawn = (right != 255).then_some(Hands { right, left });
        let mut g = PlayerGraph::new(Arc::clone(&p));
        let mut f = PlayerFrame {
            grounded: true,
            drawn,
            ..PlayerFrame::default()
        };
        go(&mut g, &mut f, 0.0, 2.0);
        f.sneaking = true;
        go(&mut g, &mut f, 0.0, 2.0);
        for (what, speed, way) in steps {
            let heads = (0..45).map(|_| {
                f.feet += Vec3::X * way * speed * DT;
                f.speed = speed;
                g.update(&f, DT);
                poser.head(g.animator())
            });
            check(format!("player {drawn:?} {what}"), heads.collect());
        }
        // Down from a step, moving and standing: what it shows once on
        // the ground again (the fall itself is the jump's own pose).
        for speed in [80.0, 0.0] {
            f.grounded = false;
            go(&mut g, &mut f, speed, 0.5);
            f.grounded = true;
            let heads = (0..45).map(|_| {
                f.feet += Vec3::X * speed * DT;
                f.speed = speed;
                g.update(&f, DT);
                poser.head(g.animator())
            });
            check(
                format!("player {drawn:?} landed at {speed}"),
                heads.skip(2).collect(),
            );
        }
    }
    // An NPC's graph, as the AI drives it.
    let mut g = Animator::new(p, 0.0);
    let mut feet = Vec3::ZERO;
    for _ in 0..60 {
        g.update(feet, 0.0, 0.0, None, DT);
    }
    g.set_sneaking(true);
    for _ in 0..60 {
        g.update(feet, 0.0, 0.0, None, DT);
    }
    for (what, speed, way) in steps {
        let heads = (0..45).map(|_| {
            feet += Vec3::X * way * speed * DT;
            g.update(feet, 0.0, speed, None, DT);
            poser.head(&g)
        });
        check(format!("npc {what}"), heads.collect());
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Deep water takes both graphs into their swimming state, from standing
/// and from a fall; the clips follow the way it swims; out of the water it
/// walks again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_s_graphs_swim_and_leave_the_water_walking() {
    let Some((p, v)) = male() else { return };
    let first = vfs_projects(v)("meshes/actors/character/_1stperson/firstperson.hkx")
        .expect("the first person project");
    let third = PlayerGraph::new(Arc::clone(&p));
    for (view, mut g) in [
        ("third", third),
        ("first", PlayerGraph::first_person(first)),
    ] {
        let mut f = PlayerFrame {
            grounded: true,
            yaw: std::f32::consts::FRAC_PI_2,
            ..PlayerFrame::default()
        };
        go(&mut g, &mut f, 370.0, 1.0);
        // Falling in.
        f.grounded = false;
        go(&mut g, &mut f, 100.0, 1.0);
        (f.grounded, f.swimming) = (true, true);
        let treading = go(&mut g, &mut f, 0.0, 6.0);
        assert_eq!(playing(&g), ["swimidle.hkx"], "{view}: {:?}", g.states());
        let strokes = go(&mut g, &mut f, 370.0, 6.0);
        // The clips name the sounds; the third person's graph is heard.
        if view == "third" {
            for (what, raised) in [("Tread", treading), ("Swim", strokes)] {
                let event = format!("SoundPlay.FSTSwim{what}");
                assert!(
                    raised
                        .iter()
                        .any(|e| sky_game::ai::heard_as(e, true).eq_ignore_ascii_case(&event)),
                    "{event}: {raised:?}"
                );
            }
        }
        let want = if view == "third" {
            "swimforward"
        } else {
            "swimidle"
        };
        assert!(any(&playing(&g), want), "{view}: {:?}", playing(&g));
        assert!(
            g.states().iter().any(|s| s == "SwimLocomotion"),
            "{view}: {:?}",
            g.states()
        );
        f.swimming = false;
        go(&mut g, &mut f, 370.0, 2.0);
        assert!(!any(&playing(&g), "swim"), "{view}: {:?}", playing(&g));
        assert!(any(&playing(&g), "run"), "{view}: {:?}", playing(&g));
    }
}

/// However long the jump into the water was, both graphs swim: the event
/// that comes on the frame the jump's state gives way to the fall's is
/// lost, and the player swam and then walked in the falling pose.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_jump_into_the_water_swims_whenever_it_ends() {
    let Some((p, v)) = male() else { return };
    let first = vfs_projects(v)("meshes/actors/character/_1stperson/firstperson.hkx")
        .expect("the first person project");
    let mut wrong = Vec::new();
    for (view, start) in [
        ("third", PlayerGraph::new(p)),
        ("first", PlayerGraph::first_person(first)),
    ] {
        for speed in [0.0, 300.0] {
            // A long swim, and one of a single frame.
            for (frames, swim) in (1..30u8).flat_map(|n| [(n, 2.0), (n, DT)]) {
                let mut g = start.clone();
                let mut f = PlayerFrame {
                    grounded: true,
                    yaw: std::f32::consts::FRAC_PI_2,
                    ..PlayerFrame::default()
                };
                go(&mut g, &mut f, speed, 2.0);
                g.act(PlayerAct::Jump);
                f.grounded = false;
                go(&mut g, &mut f, speed, (f32::from(frames) + 0.5) * DT);
                (f.grounded, f.swimming) = (true, true);
                go(&mut g, &mut f, speed, swim);
                let swam = swim < 1.0 || any(&playing(&g), "swim");
                f.swimming = false;
                go(&mut g, &mut f, speed, 2.0);
                let left = playing(&g);
                if !swam || any(&left, "swim") || any(&left, "jump") {
                    wrong.push(format!(
                        "{view} at {speed}, {frames} frames, {swim}: {left:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Issue #525, point 16: the first person graph takes its camera node
/// down with the crouch, which the view follows, and brings it back up
/// standing. Under a raised guard it poses the standing node, which is why
/// a sneaker's eye is held down ([`sky_game::player_body::sneaking_eye_drop`]).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_first_person_camera_node_goes_down_in_a_crouch() {
    let Some((_, v)) = male() else { return };
    let p = vfs_projects(Arc::clone(&v))(sky_world::actors::FIRST_PERSON_BEHAVIOR)
        .expect("the first person project");
    let mut poser = Poser::of(v, sky_world::actors::FIRST_PERSON_SKELETON);
    let mut height =
        |g: &PlayerGraph| poser.height(g.animator(), sky_game::player_body::CAMERA_NODE);
    for (what, hands) in [
        ("away", None),
        ("fists", Some(Hands { right: 0, left: 0 })),
        ("sword and shield", Some(Hands { right: 1, left: 10 })),
        ("bow", Some(Hands { right: 7, left: 7 })),
        ("spell", Some(Hands { right: 9, left: 0 })),
    ] {
        let mut g = PlayerGraph::first_person(Arc::clone(&p));
        let mut f = PlayerFrame {
            grounded: true,
            drawn: hands,
            ..PlayerFrame::default()
        };
        go(&mut g, &mut f, 0.0, 3.0);
        let standing = height(&g);
        f.sneaking = true;
        go(&mut g, &mut f, 0.0, 1.5);
        let crouched = height(&g);
        go(&mut g, &mut f, 100.0, 1.0);
        let walking = height(&g);
        go(&mut g, &mut f, 0.0, 1.0);
        f.sneaking = false;
        go(&mut g, &mut f, 0.0, 2.0);
        let up = height(&g);
        println!("{what}: {standing} {crouched} {walking} {up}");
        assert!((119.0..125.0).contains(&standing), "{what}: {standing}");
        for low in [crouched, walking] {
            assert!((low - 86.4).abs() < 2.0, "{what}: {low}");
        }
        assert!((up - standing).abs() < 1.0, "{what}: {up}");
    }
    let mut g = PlayerGraph::first_person(p);
    let mut f = PlayerFrame {
        grounded: true,
        sneaking: true,
        drawn: Some(Hands { right: 1, left: 10 }),
        ..PlayerFrame::default()
    };
    go(&mut g, &mut f, 0.0, 3.0);
    g.act(PlayerAct::Block(true));
    go(&mut g, &mut f, 0.0, 1.0);
    let guarding = height(&g);
    assert!(guarding > 119.0, "{guarding}: {:?}", g.states());
}

/// Whirlwind Sprint's events play its clips, weapons away or out and
/// sneaking, and the clips' root motion goes as far as UESP's 50, 75 and
/// 100 feet at 20 units each.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_players_graph_plays_the_whirlwind_sprint_and_its_clips_give_the_way() {
    let Some((project, _vfs)) = male() else {
        return;
    };
    for (words, far) in [(1, 1000.0), (2, 1500.0), (3, 2000.0)] {
        let curve = sky_game::combat::shout::sprint_curve(&project, words);
        let last = curve.last().copied().expect("root motion");
        assert!((last.0 - 0.566667).abs() < 0.01, "{last:?}");
        assert!((last.1 - far).abs() < 0.1, "{words}: {last:?}");
    }
    let events = [
        "ShoutSprintMediumStart",
        "ShoutSprintLongStart",
        "ShoutSprintLongestStart",
    ];
    for (event, clip) in events.iter().zip(["medium", "long", "longest"]) {
        for (drawn, sneaking) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut g = PlayerGraph::new(Arc::clone(&project));
            let mut f = PlayerFrame {
                sneaking,
                drawn: drawn.then(Hands::default),
                grounded: true,
                ..PlayerFrame::default()
            };
            go(&mut g, &mut f, 0.0, 2.0);
            g.send_owed("shoutStart");
            g.send_owed(event);
            go(&mut g, &mut f, 0.0, 0.2);
            let now = playing(&g);
            let want = format!("whirlwindsprint_{clip}.hkx");
            assert!(
                now.iter().any(|c| c.ends_with(&want)),
                "{event} drawn {drawn} sneaking {sneaking}: {now:?} {:?}",
                g.states()
            );
        }
    }
}

/// A stagger takes both graphs out of the water's state for good, so a
/// swimmer is told of none; one that reels when it goes in swims.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_stagger_ends_in_the_water_and_none_starts_there() {
    let Some((p, v)) = male() else { return };
    let first = vfs_projects(v)("meshes/actors/character/_1stperson/firstperson.hkx")
        .expect("the first person project");
    for (view, start) in [
        ("third", PlayerGraph::new(p)),
        ("first", PlayerGraph::first_person(first)),
    ] {
        for swims_first in [false, true] {
            let mut g = start.clone();
            let mut f = PlayerFrame {
                grounded: true,
                ..PlayerFrame::default()
            };
            f.swimming = swims_first;
            go(&mut g, &mut f, 0.0, 2.0);
            g.act(PlayerAct::Stagger { magnitude: None });
            go(&mut g, &mut f, 0.0, 0.3);
            assert!(any(&playing(&g), "stagger"), "{view}: {:?}", playing(&g));
            f.swimming = true;
            go(&mut g, &mut f, 0.0, 4.0);
            let swims = any(&playing(&g), "swim");
            assert_eq!(swims, !swims_first, "{view}: {:?}", playing(&g));
        }
    }
}
