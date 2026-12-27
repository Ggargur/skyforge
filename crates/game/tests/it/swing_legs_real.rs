//! The legs under a normal swing on the move (issue #602), on the vanilla
//! third person graph; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it swing_legs_real:: -- --ignored --nocapture`
//!
//! The swing is a full-body blend of standing, walking and running attack
//! clips, placed by the way the actor goes and by `SpeedDamped`, which the
//! graph moves only in a few states, the attack states among them. So a
//! sword's swing starts its legs at the speed the last one left (none before
//! the first) and reaches the running clip some tenths of a second later, while
//! the body already runs. TODO(unverified): whether the original's engine
//! also writes `SpeedDamped`; no source says, so this engine does not.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use glam::{Vec2, Vec3};
use sky_game::animation::vfs_projects;
use sky_game::combat::Swing;
use sky_game::player_graph::{Hands, PlayerAct, PlayerFrame, PlayerGraph};
use sky_hkx::AnimationContainer;
use sky_hkx::graph::Project;
use sky_render::anim::{Layer, PoseScratch, Rig};
use sky_render::skin::Skeleton;
use sky_vfs::Vfs;

/// A foot this low (units over the root) is taken to be on the ground.
const ON_GROUND: f32 = 8.0;

/// The third person body, posed by a graph's clips as the renderer does.
struct Legs {
    v: Arc<Vfs>,
    nif: Skeleton,
    rig: Option<Rig>,
    clips: HashMap<u32, Arc<AnimationContainer>>,
    scratch: PoseScratch,
}

impl Legs {
    fn read(&self, path: &str) -> Arc<AnimationContainer> {
        let bytes = self.v.read(path).expect(path);
        Arc::new(AnimationContainer::parse(&bytes).expect(path))
    }

    /// Where the left and right feet are, in the body's own space (+y
    /// ahead, +x to its right).
    fn feet(&mut self, g: &PlayerGraph) -> [Vec3; 2] {
        let a = g.animator();
        let project = a.project();
        let posed: Vec<_> = (a.clips().iter())
            .filter(|c| !project.is_additive(c.animation))
            .map(|c| {
                let clip = match self.clips.get(&c.animation) {
                    Some(clip) => Arc::clone(clip),
                    None => {
                        let path = project.animation_path(c.animation).expect("path");
                        let clip = self.read(&path);
                        self.clips.insert(c.animation, Arc::clone(&clip));
                        clip
                    }
                };
                (clip, *c)
            })
            .collect();
        if self.rig.is_none() {
            let rig = self.read(&project.rig_path());
            let first = Arc::clone(&posed.first().expect("a clip").0);
            self.rig = Some(Rig::new(&self.nif, rig, first, "pelvis").expect("rig binds"));
        }
        let layers: Vec<_> = (posed.iter())
            .map(|(clip, c)| Layer {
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
        ["npc l foot [lft ]", "npc r foot [rft ]"]
            .map(|n| world[self.nif.index[n]].transform_point3(Vec3::ZERO))
    }
}

/// The file name of the heaviest clip the graph plays.
fn heaviest(g: &PlayerGraph) -> String {
    let clip = g
        .clips()
        .iter()
        .max_by(|a, b| a.weight.total_cmp(&b.weight));
    clip.and_then(|c| g.animator().project().animation_path(c.animation))
        .and_then(|p| p.rsplit('/').next().map(str::to_ascii_lowercase))
        .unwrap_or_default()
}

/// A sword drawn, gone `speed` units a second `turn` of a circle clockwise
/// from where the player faces, at `hz` steps a second.
struct Run {
    g: PlayerGraph,
    f: PlayerFrame,
    turn: f32,
    speed: f32,
    hz: f32,
}

impl Run {
    fn new(p: &Arc<Project>, turn: f32, speed: f32, hz: f32) -> Run {
        let mut run = Run {
            g: PlayerGraph::new(Arc::clone(p)),
            f: PlayerFrame {
                grounded: true,
                yaw: std::f32::consts::FRAC_PI_2,
                drawn: Some(Hands { right: 1, left: 0 }),
                ..PlayerFrame::default()
            },
            turn,
            speed: 0.0,
            hz,
        };
        for _ in 0..(2.0 * hz) as usize {
            run.step();
        }
        run.speed = speed;
        for _ in 0..(2.0 * hz) as usize {
            run.step();
        }
        run
    }

    fn step(&mut self) {
        let heading = self.f.yaw - self.turn * std::f32::consts::TAU;
        let way = Vec3::new(heading.cos(), heading.sin(), 0.0);
        self.f.feet += way * self.speed / self.hz;
        self.f.speed = self.speed;
        self.g.update(&self.f, 1.0 / self.hz);
    }

    fn swing(&mut self) {
        self.g.act(PlayerAct::Attack {
            swing: Swing::Right,
            power: false,
        });
        self.step();
    }

    fn damped(&self) -> f32 {
        let v = self.g.animator().variable("SpeedDamped");
        v.expect("SpeedDamped")
    }

    /// Steps `seconds` of the swing; how fast the lower foot moves over
    /// the ground on average while it is down (units a second).
    fn slide(&mut self, legs: &mut Legs, seconds: f32) -> f32 {
        let a = self.turn * std::f32::consts::TAU;
        let body = Vec2::new(a.sin(), a.cos()) * self.speed;
        let mut was = legs.feet(&self.g);
        let (mut sum, mut n) = (0.0, 0);
        for _ in 0..(seconds * self.hz) as usize {
            self.step();
            let now = legs.feet(&self.g);
            let low = usize::from(now[1].z < now[0].z);
            if now[low].z < ON_GROUND {
                sum += (body + (now[low] - was[low]).truncate() * self.hz).length();
                n += 1;
            }
            was = now;
        }
        assert!(n > 0, "no foot came down");
        sum / n as f32
    }
}

fn vanilla() -> Option<(Arc<Project>, Legs)> {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    let sources = sky_game::load::Sources::from_data(&data, None, None).expect("sources");
    let v = Arc::new(sources.build_vfs().expect("vfs"));
    let load = vfs_projects(Arc::clone(&v));
    let p = load("meshes/actors/character/defaultmale.hkx").expect("the male project");
    let nif = v
        .read("meshes/actors/character/character assets/skeleton.nif")
        .expect("skeleton");
    let legs = Legs {
        nif: Skeleton::from_nif_bytes(&nif).expect("skeleton"),
        v,
        rig: None,
        clips: HashMap::new(),
        scratch: PoseScratch::default(),
    };
    Some((p, legs))
}

/// Each way has its own running swing, and once the damped speed has
/// caught up the planted foot goes back against the way the body goes. The
/// opposite way's clip would leave it near twice the body's speed. What is
/// left is the clips' own slide.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_swing_on_the_move_steps_the_way_the_player_goes() {
    let Some((p, mut legs)) = vanilla() else {
        return;
    };
    // The turn, the speed the attack stance runs at (`NPC_Attacking_MT`)
    // and the clip.
    let ways = [
        (0.0, 288.0, "1hm_runfwdattackright.hkx"),
        (0.25, 288.0, "1hm_runrightattackrt.hkx"),
        (0.5, 205.0, "1hm_runbwdattackright.hkx"),
        (0.75, 288.0, "1hm_runleftattackright.hkx"),
    ];
    for hz in [60.0, 144.0] {
        for (turn, speed, clip) in ways {
            let mut run = Run::new(&p, turn, speed, hz);
            run.swing();
            for _ in 0..(0.5 * hz) as usize {
                run.step();
            }
            assert_eq!(heaviest(&run.g), clip, "at {hz}");
            let slide = run.slide(&mut legs, 0.5);
            println!("{clip} at {hz}: the planted foot slides {slide:.0} of {speed}");
            assert!(slide < 0.6 * speed, "{clip} at {hz}: {slide}");
        }
    }
}

/// The data's own ramp: the first swing begins on the standing clip while
/// the body runs, and the next begins on the running one.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_swing_starts_its_legs_at_the_speed_the_last_one_left() {
    let Some((p, mut legs)) = vanilla() else {
        return;
    };
    for hz in [60.0, 144.0] {
        let mut run = Run::new(&p, 0.0, 288.0, hz);
        assert_eq!(run.damped(), 0.0, "at {hz}");
        run.swing();
        assert_eq!(heaviest(&run.g), "1hm_attackright.hkx", "at {hz}");
        let first = run.slide(&mut legs, 0.3);
        assert_eq!(heaviest(&run.g), "1hm_runfwdattackright.hkx", "at {hz}");
        // The swing ends and the player runs on.
        for _ in 0..(3.0 * hz) as usize {
            run.step();
        }
        assert!(run.damped() > 280.0, "at {hz}: {}", run.damped());
        run.swing();
        assert_eq!(heaviest(&run.g), "1hm_runfwdattackright.hkx", "at {hz}");
        let next = run.slide(&mut legs, 0.3);
        println!("at {hz}: the first 0.3 s slide {first:.0}, of a second swing {next:.0}");
        assert!(next < first, "at {hz}: {next} {first}");
    }
}
