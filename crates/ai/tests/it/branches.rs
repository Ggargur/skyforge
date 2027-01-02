//! A package's branches are asked again while it runs.

use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;
use sky_ai::navmesh::NavWorld;
use sky_ai::package::{Choice, ProcTree, Target, TreeBranch};
use sky_ai::procedure::{Allow, Order, Phase};
use sky_ai::{
    Activity, Ai, AiConfig, AiEvent, AiHost, Frame, GameTime, Location, Package, PackageLocation,
    ProcedureKind,
};
use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;

use super::actors::{floor_mesh, floor_nav, gid, schedule, spec};

const PLAYER: u32 = 0x14;
const GOAL: u32 = 0x100;
const ACTOR: u32 = 0x50;

/// The player's place, and whether he is near enough for the branch.
struct Host {
    refs: HashMap<GlobalFormId, Vec3>,
    near: bool,
    /// The player is in another space.
    apart: bool,
}

impl AiHost for Host {
    fn shares_space(&mut self, _: GlobalFormId, r: GlobalFormId) -> bool {
        !(self.apart && r == gid(PLAYER))
    }

    fn conditions_pass(&mut self, _: GlobalFormId, _: &Package) -> bool {
        true
    }
    fn position_of(&mut self, r: GlobalFormId) -> Option<Vec3> {
        self.refs.get(&r).copied()
    }
    fn linked_reference(
        &mut self,
        _: GlobalFormId,
        _: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        None
    }
    fn branch_conditions_pass(&mut self, _: GlobalFormId, _: GlobalFormId, _: &[Cond]) -> bool {
        self.near
    }
}

/// A condition for the host to answer.
fn condition() -> Cond {
    Cond {
        function: 639,
        operator: None,
        or: false,
        swap_subject_target: false,
        against: sky_conditions::Against::Float(1.0),
        params: [sky_conditions::Param::None, sky_conditions::Param::None],
        run_on: sky_records::condition::RunOn::Subject,
        reference: None,
        param3: 0,
        link_keyword: None,
    }
}

/// `EscortPlayerWhenNear`: `Stacked[Escort if the player is near, Travel]`.
fn guide() -> Package {
    let choice = |procedure| Choice {
        procedure,
        location: Some(PackageLocation {
            place: Location::NearReference(gid(GOAL)),
            radius: 100.0,
        }),
        target: Some(Target::Reference(gid(PLAYER))),
        allow: Allow {
            escort_wait: Some(300),
            ..Allow::default()
        },
    };
    let cond = condition();
    let tree = ProcTree::build(
        &[
            (
                TreeBranch::Composite {
                    kind: "Stacked",
                    children: 2,
                },
                Vec::new(),
            ),
            (TreeBranch::Procedure("Escort"), vec![cond]),
            (TreeBranch::Procedure("Travel"), Vec::new()),
        ],
        vec![choice(ProcedureKind::Escort), choice(ProcedureKind::Travel)],
    )
    .expect("a tree");
    Package {
        id: gid(0x200),
        edid: "Guide".into(),
        procedure: ProcedureKind::Travel,
        schedule: schedule(-1, 0),
        conditions: Vec::new(),
        location: None,
        target: None,
        gait: sky_physics::Gait::Walk,
        allow: Allow::default(),
        tree: Some(Arc::new(tree)),
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }
}

struct Sim {
    ai: Ai,
    host: Host,
    events: Vec<AiEvent>,
    nav: NavWorld,
}

impl Sim {
    fn new() -> Sim {
        let mut ai = Ai::new(AiConfig::default());
        let mut s = spec(Vec3::new(500.0, 1500.0, 0.0));
        s.reference = gid(ACTOR);
        s.packages = vec![guide()];
        ai.add(s);
        let host = Host {
            refs: HashMap::from([
                (gid(GOAL), Vec3::new(2500.0, 1500.0, 0.0)),
                (gid(PLAYER), Vec3::new(2900.0, 100.0, 0.0)),
            ]),
            near: false,
            apart: false,
        };
        Sim {
            ai,
            host,
            events: Vec::new(),
            nav: floor_nav(),
        }
    }

    fn run(&mut self, seconds: f32) {
        for _ in 0..(seconds * 60.0) as u32 {
            let (events, _) = self.ai.tick(
                Frame {
                    dt: 1.0 / 60.0,
                    time: GameTime::from_days_since_start(0.5),
                    nav: &self.nav,
                    collision: None,
                    player: Vec3::new(1500.0, 1500.0, 0.0),
                    ground_ready: &|_| true,
                },
                &mut self.host,
            );
            self.events.extend(events);
        }
    }

    fn kind(&self) -> ProcedureKind {
        self.ai.actors()[0].procedure_kind().expect("runs").clone()
    }

    fn x(&self) -> f32 {
        self.ai.actors()[0].feet().x
    }

    /// The player at `behind` units behind the actor.
    fn behind(&mut self, behind: f32) {
        let at = self.ai.actors()[0].feet() - Vec3::X * behind;
        self.host.refs.insert(gid(PLAYER), at);
    }

    fn ends(&self) -> usize {
        let end = |e: &&AiEvent| matches!(e, AiEvent::End { .. });
        self.events.iter().filter(end).count()
    }
}

/// The guide who started without the player waits once he is near, and
/// travels on when the player is far again: no package event is repeated.
#[test]
fn a_branch_is_taken_as_its_condition_turns() {
    let mut s = Sim::new();
    s.run(3.0);
    assert_eq!(s.kind(), ProcedureKind::Travel);
    let started = s.events.len();
    // The player catches up and falls behind, within the branch's radius.
    s.host.near = true;
    s.behind(400.0);
    s.run(2.0);
    assert_eq!(s.kind(), ProcedureKind::Escort);
    let at = s.x();
    s.run(3.0);
    assert!((s.x() - at).abs() < 1.0, "he waits: {at} -> {}", s.x());
    // Past the radius: he goes on.
    s.host.near = false;
    s.run(3.0);
    assert_eq!(s.kind(), ProcedureKind::Travel);
    assert!(s.x() > at + 100.0, "{at} -> {}", s.x());
    assert_eq!(s.events.len(), started, "{:?}", s.events);
}

/// The escort waits at the package's distance.
#[test]
fn an_escort_waits_at_its_package_s_distance() {
    let mut s = Sim::new();
    s.host.near = true;
    s.behind(200.0);
    s.run(3.0);
    let at = s.x();
    assert!(at > 600.0, "goes while he is near: {at}");
    // Farther than 300 and nearer than the old constant of 512.
    s.behind(350.0);
    s.run(1.0);
    let held = s.x();
    s.run(2.0);
    assert!((s.x() - held).abs() < 1.0, "waits: {held} -> {}", s.x());
}

/// Escorted one gone to another space: its coordinates there are far, and
/// the escort waits.
#[test]
fn an_escort_still_waits_for_one_in_another_space() {
    let mut s = Sim::new();
    s.host.near = true;
    s.behind(200.0);
    s.run(3.0);
    s.host.apart = true;
    s.host
        .refs
        .insert(gid(PLAYER), Vec3::new(-30_000.0, 0.0, 0.0));
    s.run(1.0);
    let held = s.x();
    s.run(3.0);
    assert!((s.x() - held).abs() < 1.0, "waits: {held} -> {}", s.x());
}

/// An end already told is told no second time: not when another branch
/// runs and the package is then taken, nor after a load.
#[test]
fn a_package_that_told_its_end_does_not_tell_it_again() {
    for load in [false, true] {
        let mut s = Sim::new();
        s.run(40.0);
        assert_eq!(s.ends(), 1, "arrived: {:?}", s.events);
        s.host.near = true;
        s.behind(100.0);
        s.run(2.0);
        assert_eq!(s.kind(), ProcedureKind::Escort);
        if load {
            let memories = s.ai.memories();
            let events = std::mem::take(&mut s.events);
            let near = s.host.near;
            let mut back = Sim::new();
            back.host.near = near;
            back.host.refs = s.host.refs.clone();
            back.ai.restore(memories);
            back.events = events;
            s = back;
            s.run(2.0);
            assert_eq!(s.kind(), ProcedureKind::Escort);
        }
        assert!(s.ai.set_scene_package(gid(ACTOR), Some(guide_again())));
        s.run(2.0);
        assert_eq!(s.ends(), 1, "load {load}: {:?}", s.events);
    }
}

/// Another package over the guide's.
fn guide_again() -> Package {
    Package {
        id: gid(0x201),
        tree: None,
        procedure: ProcedureKind::Wait,
        ..guide()
    }
}

/// A travel that found no way from where it was looks again once a script
/// moves its actor.
#[test]
fn a_travel_that_stood_short_looks_again_after_a_teleport() {
    let mut s = Sim::new();
    // Off the navmesh: no way from there.
    s.ai.teleport(gid(ACTOR), Vec3::new(-2000.0, 1500.0, 0.0));
    s.run(3.0);
    assert_eq!(s.ai.actors()[0].activity(), Some(Activity::Going));
    s.ai.teleport(gid(ACTOR), Vec3::new(500.0, 1500.0, 0.0));
    s.run(3.0);
    assert!(s.x() > 700.0, "{}", s.x());
}

/// Asked again, a `Random` branch stays with the child it runs while that
/// one can run, and a tree with no branch to run keeps what runs.
#[test]
fn a_random_branch_keeps_its_child() {
    let choice = |k| Choice {
        procedure: k,
        location: None,
        target: None,
        allow: Allow::default(),
    };
    let cond = |function| Cond {
        function,
        ..condition()
    };
    let tree = ProcTree::build(
        &[
            (
                TreeBranch::Composite {
                    kind: "Random",
                    children: 3,
                },
                Vec::new(),
            ),
            (TreeBranch::Procedure("Sit"), vec![cond(1)]),
            (TreeBranch::Procedure("Sandbox"), vec![cond(2)]),
            (TreeBranch::Procedure("Sleep"), vec![cond(3)]),
        ],
        [
            ProcedureKind::Sit,
            ProcedureKind::Sandbox,
            ProcedureKind::Sleep,
        ]
        .map(choice)
        .to_vec(),
    )
    .expect("a tree");
    let package = Package {
        tree: Some(Arc::new(tree)),
        ..guide()
    };
    let passing = |open: &'static [u16]| move |c: &[Cond]| open.contains(&c[0].function);
    let running = package.resolve(&mut passing(&[2, 3]), 0);
    assert_eq!(running.procedure, ProcedureKind::Sandbox);
    // Another child opens before it: the seed would pick that one now.
    let again = package.resolve_again(&mut passing(&[1, 2, 3]), 0, &running);
    assert_eq!(again, None);
    assert_eq!(package.resolve_again(&mut passing(&[]), 0, &running), None);
    let other = package.resolve_again(&mut passing(&[3]), 0, &running);
    assert_eq!(other.map(|c| c.procedure), Some(ProcedureKind::Sleep));
}

/// CK wiki "Escort (Procedure)": it completes when the escorting actor
/// reaches the destination, and the package tells its end then, once.
#[test]
fn an_escort_that_arrives_tells_its_package_s_end_once() {
    let mut s = Sim::new();
    s.host.near = true;
    s.host
        .refs
        .insert(gid(PLAYER), Vec3::new(600.0, 1500.0, 0.0));
    // The player walks behind him all the way.
    let mut ends_on_the_way = 0;
    for _ in 0..40 {
        s.behind(100.0);
        s.run(1.0);
        if s.x() < 2350.0 {
            ends_on_the_way = s.ends();
        }
    }
    assert!((s.x() - 2500.0).abs() < 110.0, "arrives: {}", s.x());
    assert_eq!(ends_on_the_way, 0, "{:?}", s.events);
    assert_eq!(s.ends(), 1, "{:?}", s.events);
    let memory = s.ai.memories().remove(0);
    assert!(memory.told);
    // A save after the end does not tell it again.
    let mut after = Sim::new();
    after.ai.restore(vec![memory]);
    after.host.near = true;
    after.behind(100.0);
    after.run(3.0);
    assert_eq!(after.ends(), 0, "{:?}", after.events);
}

/// One that fights by its place has not arrived yet: the fight may take it
/// away from there. It goes back when the fight is over, and tells its end
/// then.
#[test]
fn an_escort_that_fights_by_its_place_arrives_after_the_fight() {
    let mut s = Sim::new();
    s.host.near = true;
    s.ai.teleport(gid(ACTOR), Vec3::new(2300.0, 1500.0, 0.0));
    s.behind(100.0);
    s.run(0.1);
    assert_eq!(s.kind(), ProcedureKind::Escort);
    // The fight leads over its place and on.
    let chase = Order::Go {
        goal: Vec3::new(2900.0, 1500.0, 0.0),
        gait: sky_physics::Gait::Run,
        tolerance: 48.0,
        face: None,
    };
    s.ai.set_combat(gid(ACTOR), Some(chase));
    s.behind(100.0);
    s.run(5.0);
    assert!(s.x() > 2700.0, "{}", s.x());
    assert_eq!(s.ai.actors()[0].activity(), Some(Activity::Going));
    assert_eq!(s.ends(), 0, "{:?}", s.events);
    s.ai.set_combat(gid(ACTOR), None);
    for _ in 0..10 {
        s.behind(100.0);
        s.run(1.0);
    }
    assert!((s.x() - 2500.0).abs() < 110.0, "goes back: {}", s.x());
    assert_eq!(s.ends(), 1, "{:?}", s.events);
}

/// A save made before escorts told their end holds one that stands at its
/// place with the end untold: loaded, it tells it, once.
#[test]
fn an_escort_that_had_arrived_in_an_old_save_tells_its_end() {
    let mut s = Sim::new();
    s.host.near = true;
    s.ai.teleport(gid(ACTOR), Vec3::new(2480.0, 1500.0, 0.0));
    s.behind(100.0);
    s.run(1.0);
    let mut memory = s.ai.memories().remove(0);
    assert_eq!(memory.procedure.phase, Phase::Standing);
    memory.told = false;
    memory.branch = None;
    let mut after = Sim::new();
    after.host.near = true;
    after
        .ai
        .teleport(gid(ACTOR), Vec3::new(2480.0, 1500.0, 0.0));
    after.behind(100.0);
    after.ai.restore(vec![memory]);
    after.run(3.0);
    assert_eq!(after.ends(), 1, "{:?}", after.events);
}

/// One taken away on the way is not done, as with a travel.
#[test]
fn an_escort_taken_away_on_the_way_tells_no_end() {
    let mut s = Sim::new();
    s.host.near = true;
    s.host
        .refs
        .insert(gid(PLAYER), Vec3::new(600.0, 1500.0, 0.0));
    s.run(3.0);
    assert_eq!(s.kind(), ProcedureKind::Escort);
    assert!(s.ai.set_alias_packages(gid(ACTOR), vec![still()]));
    s.run(3.0);
    assert!(
        s.events.iter().any(|e| matches!(e, AiEvent::Change { .. })),
        "{:?}",
        s.events
    );
    assert_eq!(s.ends(), 0, "{:?}", s.events);
}

fn still() -> Package {
    Package {
        id: gid(0x201),
        edid: "Still".into(),
        procedure: ProcedureKind::Wait,
        tree: None,
        ..guide()
    }
}

/// A way that is not there yet (the navmesh of a far cell is not loaded)
/// is walked as far as the floor leads and asked for again there. Until it
/// is found the actor is still on its way:
/// no end is told, and a scene that waits for the package goes on
/// waiting.
#[test]
fn a_travel_whose_way_is_not_loaded_asks_again() {
    for near in [false, true] {
        let mut s = Sim::new();
        s.host.near = near;
        // Past the floor's end, 3000.
        s.host
            .refs
            .insert(gid(GOAL), Vec3::new(5000.0, 1500.0, 0.0));
        s.behind(100.0);
        for _ in 0..12 {
            s.behind(100.0);
            s.run(1.0);
            let doing = s.ai.actors()[0].activity();
            assert_ne!(doing, Some(Activity::Standing), "near {near}");
            assert_ne!(doing, Some(Activity::Idling), "near {near}");
        }
        assert!(s.x() > 1000.0 && s.x() <= 3000.0, "no way yet: {}", s.x());
        assert_eq!(s.ends(), 0, "{:?}", s.events);
        // The cells beyond load.
        let mut nav = NavWorld::new();
        nav.add(Arc::new(floor_mesh(1, Vec3::ZERO, 60, |_, _| false)));
        s.nav = nav;
        for _ in 0..90 {
            s.behind(100.0);
            s.run(1.0);
        }
        assert!((s.x() - 5000.0).abs() < 110.0, "arrives: {}", s.x());
        assert_eq!(s.ends(), 1, "{:?}", s.events);
    }
}

/// A save made before a travel asked again holds one that gave up short of
/// its place: loaded, it sets out.
#[test]
fn a_load_takes_up_a_travel_that_had_given_up() {
    let mut s = Sim::new();
    s.run(1.0);
    let mut memory = s.ai.memories().remove(0);
    memory.procedure.phase = Phase::Standing;
    let mut after = Sim::new();
    after.ai.restore(vec![memory]);
    after.run(5.0);
    assert!(after.x() > 700.0, "{}", after.x());
}

/// A tree of `kind` over `choices`, each a procedure that runs when the
/// host says so, or always.
fn tree_of(kind: &str, choices: &[(Choice, bool)]) -> Package {
    let root = TreeBranch::Composite {
        kind,
        children: choices.len() as u32,
    };
    let mut branches = vec![(root, Vec::new())];
    for (c, conditioned) in choices {
        let name = match c.procedure {
            ProcedureKind::Escort => "Escort",
            _ => "Travel",
        };
        let conds = if *conditioned {
            vec![condition()]
        } else {
            Vec::new()
        };
        branches.push((TreeBranch::Procedure(name), conds));
    }
    let choices = choices.iter().map(|c| c.0.clone()).collect();
    let mut package = guide();
    package.tree = ProcTree::build(&branches, choices).map(Arc::new);
    package
}

fn to(procedure: ProcedureKind, place: u32) -> Choice {
    Choice {
        procedure,
        location: Some(PackageLocation {
            place: Location::NearReference(gid(place)),
            radius: 100.0,
        }),
        target: Some(Target::Reference(gid(PLAYER))),
        allow: Allow::default(),
    }
}

/// A guide running `package`, with two places to go.
fn running(package: Package, near: bool) -> Sim {
    let mut s = Sim::new();
    s.ai = Ai::new(AiConfig::default());
    let mut actor = spec(Vec3::new(500.0, 1500.0, 0.0));
    actor.reference = gid(ACTOR);
    actor.packages = vec![package];
    s.ai.add(actor);
    s.host.near = near;
    s.host
        .refs
        .insert(gid(GOAL + 1), Vec3::new(500.0, 2900.0, 0.0));
    s
}

fn place_of(s: &Sim) -> Option<Location> {
    let choice = s.ai.actors()[0].choice()?;
    Some(choice.location?.place)
}

/// A load takes the branch that ran: a `Random` one keeps its child though
/// more of its children can run now than when it was picked.
#[test]
fn a_load_keeps_a_random_branch_s_child() {
    let package = || {
        tree_of(
            "Random",
            &[
                (to(ProcedureKind::Travel, GOAL + 2), true),
                (to(ProcedureKind::Travel, GOAL), false),
                (to(ProcedureKind::Travel, GOAL + 1), false),
            ],
        )
    };
    let mut s = running(package(), false);
    s.run(2.0);
    let ran = place_of(&s);
    let memory = s.ai.memories().remove(0);
    // Whatever the seed: the first of the three now runs too.
    for seed in 0..3 {
        let mut after = running(package(), true);
        after
            .host
            .refs
            .insert(gid(GOAL + 2), Vec3::new(100.0, 100.0, 0.0));
        let mut m = memory.clone();
        m.seed = seed;
        after.ai.restore(vec![m]);
        after.run(2.0);
        assert_eq!(place_of(&after), ran, "seed {seed}");
    }
}

/// One with no branch able to run after the load goes on with what it did,
/// from a save that says which and from an older one.
#[test]
fn a_load_with_no_branch_to_run_goes_on_with_what_ran() {
    let package = || {
        tree_of(
            "Stacked",
            &[
                (to(ProcedureKind::Escort, GOAL + 1), true),
                (to(ProcedureKind::Travel, GOAL), true),
            ],
        )
    };
    let mut s = running(package(), true);
    s.behind(100.0);
    s.run(2.0);
    assert_eq!(s.kind(), ProcedureKind::Escort);
    let memory = s.ai.memories().remove(0);
    assert_eq!(memory.branch, Some(0));
    for branch in [memory.branch, None] {
        let mut after = running(package(), false);
        let mut m = memory.clone();
        m.branch = branch;
        after.ai.restore(vec![m]);
        after.run(2.0);
        assert_eq!(after.kind(), ProcedureKind::Escort, "{branch:?}");
        assert_eq!(place_of(&after), place_of(&s), "{branch:?}");
    }
}

/// A save made while a travel waits to ask again sets out from it once the
/// way is there, and tells its end once.
#[test]
fn a_travel_saved_while_it_waits_goes_on_after_the_load() {
    let mut s = Sim::new();
    s.host
        .refs
        .insert(gid(GOAL), Vec3::new(5000.0, 1500.0, 0.0));
    // Walked to where the floor ends, it waits.
    s.run(60.0);
    let memory = s.ai.memories().remove(0);
    assert!(
        matches!(memory.procedure.phase, Phase::Idle { .. }),
        "{memory:?}"
    );
    let mut after = Sim::new();
    after
        .host
        .refs
        .insert(gid(GOAL), Vec3::new(5000.0, 1500.0, 0.0));
    after.ai.restore(vec![memory]);
    let mut nav = NavWorld::new();
    nav.add(Arc::new(floor_mesh(1, Vec3::ZERO, 60, |_, _| false)));
    after.nav = nav;
    after.run(90.0);
    assert!((after.x() - 5000.0).abs() < 110.0, "{}", after.x());
    assert_eq!(after.ends(), 1, "{:?}", after.events);
}
