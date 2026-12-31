//! The two of a killmove stay together (issue #659, point 2): in the
//! running game, what each body is posed as and where it is drawn is what
//! the paired file says, every frame.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use sky_ai::Order;
use sky_game::adapt::actor_key;
use sky_game::player::Act;
use sky_game::player_body::{PLAYER_KEY, PLAYER_REF};
use sky_game::session::Input;
use sky_hkx::graph::Project;
use sky_hkx::{AnimationContainer, paired};
use sky_loadorder::GlobalFormId;
use sky_render::ClipMix;
use sky_render::anim::{Layer, PoseScratch, Rig};
use sky_render::skin::Skeleton;
use sky_vfs::Vfs;
use winit::keyboard::KeyCode;

use crate::common::real::{Place, start};
use crate::common::{DT, Headless};

const CELL: &str = "WhiterunDrunkenHuntsman";
const ME: GlobalFormId = GlobalFormId(PLAYER_REF as u64);
const ELRINDIR: GlobalFormId = GlobalFormId(0x0001_A681);
const AHLAM: GlobalFormId = GlobalFormId(0x0001_A6A5);
const COM: &str = "npc com [com ]";
const HAND: &str = "npc r hand [rhnd]";

/// Who kills whom: the player, one person another, a person the player.
const WHO: [(GlobalFormId, GlobalFormId); 3] = [(ME, ELRINDIR), (AHLAM, ELRINDIR), (ELRINDIR, ME)];

/// What poses a body as the scene does.
struct Poser {
    vfs: Arc<Vfs>,
    files: HashMap<String, Arc<AnimationContainer>>,
    male: Skeleton,
    female: Skeleton,
}

impl Poser {
    fn new() -> Poser {
        let data = std::env::var_os("SKYRIM_DATA").expect("SKYRIM_DATA");
        let setup = sky_game::setup::load_cell(data.as_ref(), None, None, CELL).expect("cell");
        let nif = |path: &str| {
            let bytes = setup.vfs.read(path).expect(path);
            Skeleton::from_nif_bytes(&bytes).expect(path)
        };
        let male = nif("meshes/actors/character/character assets/skeleton.nif");
        let female = nif("meshes/actors/character/character assets female/skeleton_female.nif");
        Poser {
            vfs: setup.vfs,
            files: HashMap::new(),
            male,
            female,
        }
    }

    fn file(&mut self, path: &str) -> Arc<AnimationContainer> {
        let vfs = &self.vfs;
        let read = self.files.entry(path.to_owned()).or_insert_with(|| {
            let bytes = vfs.read(path).expect(path);
            Arc::new(AnimationContainer::parse(&bytes).expect(path))
        });
        Arc::clone(read)
    }

    /// The world places of the COM and the weapon hand of a body of
    /// `project` at `at`, posed by `clips` (file, time, weight, raw
    /// weight, mask).
    fn places(
        &mut self,
        project: &Project,
        clips: &[(String, f32, f32, f32, Option<u32>)],
        support: bool,
        at: Mat4,
    ) -> ([Vec3; 2], Vec<(String, Mat4)>) {
        let female = project.folder.to_ascii_lowercase().contains("female")
            || project
                .graph_paths
                .iter()
                .any(|p| p.to_ascii_lowercase().contains("female"));
        let rig_file = self.file(&project.rig_path());
        let files: Vec<_> = clips.iter().map(|c| self.file(&c.0)).collect();
        let layers: Vec<Layer<'_>> = (clips.iter().zip(&files))
            .map(|(c, f)| Layer {
                clip: f,
                time: c.1,
                weight: c.2,
                raw_weight: c.3,
                bones: c.4.map(|k| project.bone_weights(k)),
            })
            .collect();
        let nif = if female { &self.female } else { &self.male };
        let rig = Rig::new(nif, rig_file, Arc::clone(&files[0]), "pair").expect("rig");
        let mut world = Vec::new();
        rig.blend_side(
            nif,
            &layers,
            support,
            &mut PoseScratch::default(),
            &mut world,
        );
        let places =
            [COM, HAND].map(|n| at.transform_point3(world[nif.index[n]].w_axis.truncate()));
        let nodes = nif.index.iter().map(|(n, &i)| (n.clone(), world[i]));
        (places, nodes.collect())
    }
}

/// One side as drawn this frame: its places, its paired clip's time, its
/// side and where it is drawn.
struct Side {
    places: [Vec3; 2],
    nodes: Vec<(String, Mat4)>,
    time: Option<f32>,
    support: bool,
    at: Mat4,
}

fn project_of(r: &Headless, who: GlobalFormId) -> Arc<Project> {
    let driver = &r.session.ai().expect("actors").driver;
    match who {
        ME => Arc::clone(driver.player_graph().expect("body").project()),
        _ => Arc::clone(driver.animator(who).expect("graph").project()),
    }
}

fn key_of(who: GlobalFormId) -> String {
    match who {
        ME => PLAYER_KEY.to_owned(),
        _ => actor_key(who),
    }
}

fn drawn(r: &Headless, p: &mut Poser, who: GlobalFormId) -> Side {
    let project = project_of(r, who);
    let key = key_of(who);
    let (at, mix): (Mat4, Option<ClipMix>) = r.scene.motions[&key];
    let mix = mix.expect("posed by its graph");
    let mut time = None;
    let clips: Vec<_> = (mix.clips().iter())
        .map(|c| {
            let path = project.animation_path(c.animation).expect("a clip");
            if path.to_ascii_lowercase().contains("paired") {
                time = Some(c.time);
            }
            (path, c.time, c.weight, c.raw_weight, c.mask)
        })
        .collect();
    let (places, nodes) = p.places(&project, &clips, mix.support(), at);
    Side {
        places,
        nodes,
        time,
        support: mix.support(),
        at,
    }
}

fn feet(r: &Headless, who: GlobalFormId) -> Option<Vec3> {
    match who {
        ME => Some(r.feet()),
        _ => {
            let driver = &r.session.ai().expect("actors").driver;
            driver.ai.actor(who).map(|a| a.feet())
        }
    }
}

fn ragdoll(r: &Headless, who: GlobalFormId) -> Option<Vec3> {
    let places = r.session.collision().ragdoll_places(who.0)?;
    Some(places[0])
}

/// The most a pair strayed from its file, and what else went wrong.
#[derive(Debug, Default)]
struct Strayed {
    com: f32,
    hand: f32,
    time: f32,
    feet: [f32; 2],
    /// Seconds of the clip the victim was posed by the killer's side.
    wrong_side: f32,
    /// From the body's pelvis in the last posed frame to its ragdoll's
    /// first.
    jump: f32,
}

fn line_name(who: GlobalFormId) -> String {
    match who {
        ME => "player".to_owned(),
        _ => format!("{:x}", who.0),
    }
}

/// The console starts `killer`'s pair on `victim`, and it is followed
/// ([`follow`]).
fn pair(
    r: &mut Headless,
    p: &mut Poser,
    (killer, victim): (GlobalFormId, GlobalFormId),
    event: &str,
) -> Strayed {
    let (by, on) = (line_name(killer), line_name(victim));
    r.console(&format!("{by}.killmove {on} {event}"));
    r.step(&Default::default());
    follow(r, p)
}

/// The pair that just began: every frame until a second after the death,
/// both sides against the paired file placed where the killer stood when
/// it began.
fn follow(r: &mut Headless, p: &mut Poser) -> Strayed {
    let combat = &r.session.ai().expect("actors").driver.combat;
    let k = combat.killmoves().first().expect("a pair").clone();
    let (killer, victim, event) = (k.attacker, k.victim, k.event.as_str());
    assert!(k.aligned, "{event}");

    // The pair as the file has it, from the killer's place at the start.
    let projects = [killer, victim].map(|w| project_of(r, w));
    let files = projects.each_ref().map(|pr| {
        let clip = pr.paired_clips(event)[0];
        pr.animation_path(clip).expect("the paired file")
    });
    let began = [killer, victim].map(|w| drawn(r, p, w).at);
    let mut stood = [killer, victim].map(|w| feet(r, w).expect("there"));
    let file = p.file(&files[0]);
    let off = paired::support_offset(&file.animations[0], 0.0).expect("paired");
    let (size, turn, at) = began[0].to_scale_rotation_translation();
    let ahead = Mat4::from_scale_rotation_translation(size / size.x, turn, at);
    let victim_size = began[1].to_scale_rotation_translation().0;
    let placed = [
        began[0],
        ahead
            * Mat4::from_translation(Vec3::from(off.translation))
            * Mat4::from_rotation_z(off.yaw)
            * Mat4::from_scale(victim_size),
    ];

    let mut out = Strayed::default();
    let mut dead_for = 0;
    let mut posed_hips = Vec3::ZERO;
    let mut fell = false;
    for frame in 0..(20.0 / DT) as usize {
        // The player is put in its place on the step after the start.
        if frame == 1 {
            stood = [killer, victim].map(|w| feet(r, w).unwrap_or(stood[0]));
        }
        let dead = r.session.runtime().expect("scripts").is_dead(victim);
        dead_for += usize::from(dead);
        if let (false, Some(body)) = (fell, ragdoll(r, victim)) {
            fell = true;
            out.jump = body.distance(posed_hips);
        }
        let killing = drawn(r, p, killer);
        for (i, who) in [killer, victim].into_iter().enumerate() {
            if i == 1 && fell {
                continue;
            }
            let side = if i == 0 { &killing } else { &drawn(r, p, who) };
            // Nothing else moves either while its side plays.
            if let (Some(_), Some(f)) = (side.time, feet(r, who)) {
                out.feet[i] = out.feet[i].max(f.distance(stood[i]));
            }
            if i == 1 {
                posed_hips = side.places[0];
                // What the drawn scene would answer for the pose it dies in.
                let key = key_of(who);
                for (n, m) in &side.nodes {
                    r.scene.model_nodes.insert((key.clone(), n.clone()), *m);
                }
            }
            let Some(t) = side.time else {
                continue;
            };
            if i == 1 {
                if !side.support {
                    out.wrong_side += DT;
                }
                if let Some(lead) = killing.time {
                    out.time = out.time.max((t - lead).abs());
                }
            }
            // Past the blend into the pair.
            if t < 0.3 {
                continue;
            }
            let clip = [(files[i].clone(), t, 1.0, 1.0, None)];
            let want = p.places(&projects[i], &clip, i == 1, placed[i]).0;
            out.com = out.com.max(side.places[0].distance(want[0]));
            if i == 0 {
                out.hand = out.hand.max(side.places[1].distance(want[1]));
            }
        }
        if dead_for as f32 * DT > 1.0 {
            break;
        }
        r.step(&Default::default());
    }
    assert!(dead_for > 0, "{event}: nobody died");
    if victim == ME {
        // On the ground.
        r.wait(240);
        let body = ragdoll(r, ME).expect("the body fell");
        let floor = r
            .session
            .collision()
            .fixed_ground_below(body + Vec3::Z * 8.0, 512.0);
        let height = body.z - floor.expect("a floor");
        assert!((0.0..30.0).contains(&height), "{event}: hips {height} up");
    }
    out
}

/// Within 3 units at the COM and 5 at the weapon hand, the two clips on
/// one time, nobody moved, and the body falls from where it lay.
fn together(s: &Strayed) -> bool {
    s.com <= 3.0
        && s.hand <= 5.0
        && s.time <= 1.5 * DT
        && s.feet[0].max(s.feet[1]) <= 1.5
        && s.wrong_side == 0.0
        && s.jump <= 5.0
}

/// The interior with Elrindir made the player's foe.
fn fighting() -> Option<(Headless, Poser)> {
    let mut r = start(Place::Cell(CELL), |c| c.third_person = true)?;
    let p = Poser::new();
    r.wait(120);
    for line in [
        "player.additem 00012eb7 1",
        "player.equipitem 00012eb7",
        "player.setav health 10000",
    ] {
        r.console(line);
    }
    r.quicksave();
    Some((r, p))
}

/// The save of [`fighting`], Elrindir the player's foe again.
fn again(r: &mut Headless) {
    r.quickload();
    r.wait(60);
    let ai = r.session.ai_mut().expect("actors");
    ai.driver.combat.start(ELRINDIR, ME);
}

/// Puts the player well off Elrindir and waits until he walks at it.
fn until_he_comes(r: &mut Headless) {
    r.console("player.moveto 1a681 -330 -90 0");
    r.until("his walk", 60, |s, _| {
        let ai = &s.ai().expect("actors").driver.ai;
        matches!(ai.combat(ELRINDIR), Some(Order::Go { .. }))
    });
}

fn paired(r: &Headless) -> Option<GlobalFormId> {
    let combat = &r.session.ai().expect("actors").driver.combat;
    let k = combat.killmoves().first().filter(|k| k.aligned);
    k.map(|k| k.victim)
}

/// A killer walking at its victim when its pair starts stands still in it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_walking_killer_stays_in_its_pair() {
    let Some((mut r, mut p)) = fighting() else {
        return;
    };
    again(&mut r);
    until_he_comes(&mut r);
    let s = pair(
        &mut r,
        &mut p,
        (ELRINDIR, ME),
        "pa_KillMove1HMRepeatStabDown",
    );
    eprintln!("walking: {s:?}");
    assert!(together(&s), "{s:?}");
}

/// The player's own blow: it swings at Elrindir as he comes at it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_s_blow_on_one_who_walks_keeps_the_two_together() {
    let Some((mut r, mut p)) = fighting() else {
        return;
    };
    for _ in 0..20 {
        again(&mut r);
        r.console("prid 1a681");
        r.console("setav health 1");
        until_he_comes(&mut r);
        for frame in 0..600 {
            let act = match frame % 30 {
                0 => Input::act(Act::Face),
                1 => Input::act(Act::Attack),
                _ => Input::default(),
            };
            r.step(&act);
            if paired(&r) == Some(ELRINDIR) {
                let s = follow(&mut r, &mut p);
                eprintln!("the player's blow: {s:?}");
                assert!(together(&s), "{s:?}");
                return;
            }
            if r.session.runtime().expect("scripts").is_dead(ELRINDIR) {
                break;
            }
        }
    }
    panic!("no killmove");
}

/// Elrindir's own blow, on the player walking at him.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_foe_s_blow_on_the_walking_player_keeps_the_two_together() {
    let Some((mut r, mut p)) = fighting() else {
        return;
    };
    for _ in 0..20 {
        again(&mut r);
        r.console("player.setav health 1");
        r.console("player.moveto 1a681 -200 -50 0");
        for frame in 0..900 {
            let walk = match frame % 60 {
                0 => Input::press(KeyCode::KeyW),
                20 => Input::release(KeyCode::KeyW),
                30 => Input::press(KeyCode::KeyS),
                50 => Input::release(KeyCode::KeyS),
                // The tree asks that the two face each other.
                f if f % 10 == 5 => Input::act(Act::Face),
                _ => Input::default(),
            };
            r.step(&walk);
            if paired(&r) == Some(ME) {
                let s = follow(&mut r, &mut p);
                eprintln!("his blow: {s:?}");
                assert!(together(&s), "{s:?}");
                return;
            }
            if r.session.is_dead() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    panic!("no killmove");
}

/// Every pair of `events`, by each of [`WHO`].
fn pairs(events: &[&str]) {
    let Some(mut r) = start(Place::Cell(CELL), |c| c.third_person = true) else {
        return;
    };
    let mut p = Poser::new();
    r.wait(120);
    r.quicksave();
    let mut bad = Vec::new();
    for &event in events {
        for who in WHO {
            r.quickload();
            r.wait(60);
            let s = pair(&mut r, &mut p, who, event);
            eprintln!("{event} {:x} on {:x}: {s:?}", who.0.0, who.1.0);
            if !together(&s) {
                bad.push(format!("{event} {:x} on {:x}: {s:?}", who.0.0, who.1.0));
            }
        }
    }
    assert!(bad.is_empty(), "{}: {bad:#?}", bad.len());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_one_handed_pairs_stay_together() {
    pairs(&[
        "pa_KillMove1HMRepeatStabDown",
        "pa_KillMoveShortB",
        "pa_KillMove1HMDecap",
    ]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_two_handed_pairs_stay_together() {
    pairs(&["pa_KillMove2HMStabA", "pa_KillMove2HWA"]);
}

/// On a hillside by Riverwood, some 14 degrees: whichever of the two
/// kills, uphill or down, the victim is set on the ground.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn on_a_slope_both_stand_on_the_ground() {
    const EMBRY: GlobalFormId = GlobalFormId(0x0003_550C);
    let Some(mut r) = start(Place::Grid("Tamriel", (5, -12)), |c| c.third_person = true) else {
        return;
    };
    r.wait(300);
    r.quicksave();
    let low = Vec3::new(21628.0, -46704.0, -95.7);
    let high = low + Vec3::X * 70.0 + Vec3::Z * 15.0;
    for (killer, victim) in [(ME, EMBRY), (EMBRY, ME)] {
        for (from, to) in [(low, high), (high, low)] {
            r.quickload();
            r.wait(60);
            let (mine, theirs) = match killer {
                ME => (from, to),
                _ => (to, from),
            };
            let o = mine - feet(&r, EMBRY).expect("Embry");
            r.console(&format!(
                "player.moveto 3550c {} {} {}",
                o.x,
                o.y,
                o.z + 20.0
            ));
            r.wait(90);
            let ai = &mut r.session.ai_mut().expect("actors").driver.ai;
            ai.teleport(EMBRY, theirs);
            r.wait(3);
            let (by, on) = (line_name(killer), line_name(victim));
            r.console(&format!("{by}.killmove {on} pa_KillMove1HMRepeatStabDown"));
            r.wait(30);
            for who in [killer, victim] {
                let at = feet(&r, who).expect("there");
                let collision = r.session.collision();
                let floor = collision.fixed_ground_below(at + Vec3::Z * 40.0, 200.0);
                let up = at.z - floor.expect("ground");
                assert!(up.abs() < 3.0, "{by} on {on}: {who:?} {up} off the ground");
            }
        }
    }
}

/// A killer on the land beside a walkway in Riverwood, its victim on the
/// walkway, some 20 units over the land: the victim is not set on the
/// land under it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_victim_on_a_walkway_is_not_set_on_the_land_under_it() {
    const EMBRY: GlobalFormId = GlobalFormId(0x0003_550C);
    let Some(mut r) = start(Place::Grid("Tamriel", (5, -12)), |c| c.third_person = true) else {
        return;
    };
    r.wait(300);
    let land = Vec3::new(21208.0, -45384.0, -148.4);
    let walkway = Vec3::new(21250.4, -45426.4, -146.2);
    let o = walkway - feet(&r, EMBRY).expect("Embry");
    r.console(&format!(
        "player.moveto 3550c {} {} {}",
        o.x,
        o.y,
        o.z + 10.0
    ));
    r.wait(60);
    let ai = &mut r.session.ai_mut().expect("actors").driver.ai;
    ai.teleport(EMBRY, land);
    r.wait(3);
    r.console("3550c.killmove player pa_KillMove1HMRepeatStabDown");
    r.wait(30);
    assert_eq!(paired(&r), Some(ME));
    let (killer, at) = (feet(&r, EMBRY).expect("there"), r.feet());
    let collision = r.session.collision();
    let below = |p: Vec3| collision.terrain_height(p, 35.0).expect("land");
    assert!((killer.z - below(killer)).abs() < 8.0, "on the land");
    let top = collision.fixed_ground_below(at + Vec3::Z * 40.0, 200.0);
    let top = top.expect("the walkway");
    assert!(top - below(at) > 15.0, "the land is well under it");
    assert!((at.z - top).abs() < 3.0, "{} off the walkway", at.z - top);
}

/// The hold lasts as long as a clip of the pair and no longer: after the
/// kill, after a pair that breaks and after a load over one.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_hold_ends_with_the_clip_and_a_load() {
    let Some(mut r) = start(Place::Cell(CELL), |_| {}) else {
        return;
    };
    r.wait(120);
    r.quicksave();
    // Held, and not by a furniture clip of its own (a load puts one of
    // them back getting into bed).
    let held = |r: &Headless, who| {
        let driver = &r.session.ai().expect("actors").driver;
        driver.ai.is_held(who) && !driver.animator(who).is_some_and(|a| a.busy())
    };
    for how in ["kill", "break", "load"] {
        r.quickload();
        r.wait(60);
        let (by, on) = (line_name(AHLAM), line_name(ELRINDIR));
        r.console(&format!("{by}.killmove {on} pa_KillMove1HMRepeatStabDown"));
        r.wait(30);
        assert!(held(&r, AHLAM) && held(&r, ELRINDIR), "{how}");
        match how {
            // The killer dies: the pair breaks and the victim lives.
            "break" => drop(r.console(&format!("{:x}.kill", AHLAM.0))),
            "load" => r.quickload(),
            _ => r.wait(240),
        }
        r.wait(90);
        assert!(how == "break" || !held(&r, AHLAM), "{how}: killer held");
        if how != "kill" {
            assert!(!held(&r, ELRINDIR), "{how}: the victim is still held");
        }
    }
}
