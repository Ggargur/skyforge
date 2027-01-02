//! The animator on a small graph shaped like the human one.

use super::*;
use crate::player_furniture::{PlayerFurniture, PlayerSeat, Rise};
use crate::player_graph::{PlayerAct, PlayerFrame, PlayerGraph};
use sky_ai::furniture::{Marker, Seat};
use sky_hkx::behavior::{
    BehaviorGraph, CharacterData, Clip, ClipMode, ClipTrigger, Node, NodeKind, State, StateMachine,
    Transition, Variable, VariableType, transition_flags,
};
use sky_loadorder::GlobalFormId;

const IDLE: u32 = 0;
const WALK: u32 = 1;
const TURN: u32 = 2;
const SIT: u32 = 3;
const EXIT: u32 = 4;
const ENTER: u32 = 5;
const GET_UP: u32 = 6;

const EVENTS: [&str; 23] = [
    "moveStart",
    "moveStop",
    "turnLeft",
    "turnRight",
    "turnStop",
    "IdleChairFrontEnter",
    "IdleChairFrontExit",
    "IdleBedLeftEnterStart",
    "IdleFurnitureExit",
    "IdleCounterStart",
    "IdleChairExitStart",
    "IdleChairEnterInstant",
    "SitDown",
    "attackStart",
    // No state takes it.
    "bashStart",
    "RagdollInstant",
    "GetUpStart",
    "GetUpExit",
    "JumpStandingStart",
    "JumpDirectionalStart",
    "JumpLand",
    "JumpLandDirectional",
    "staggerStart",
];

fn event(name: &str) -> i32 {
    EVENTS.iter().position(|e| *e == name).unwrap() as i32
}

fn clip(animation: &str, mode: ClipMode, triggers: Vec<ClipTrigger>) -> Node {
    Node {
        class: "hkbClipGenerator".into(),
        name: animation.into(),
        bindings: Vec::new(),
        kind: NodeKind::Clip(Clip {
            animation: animation.into(),
            mode,
            playback_speed: 1.0,
            crop_start: 0.0,
            crop_end: 0.0,
            start_time: 0.0,
            enforced_duration: 0.0,
            time_fraction: 0.0,
            flags: 0,
            triggers,
            payloads: Vec::new(),
        }),
    }
}

fn looping(animation: &str) -> Node {
    clip(animation, ClipMode::Looping, Vec::new())
}

fn on(name: &str, to_state: i32) -> Transition {
    Transition {
        event: event(name),
        to_state,
        to_nested_state: 0,
        priority: 0,
        flags: transition_flags::DISABLE_CONDITION,
        condition: None,
        blend: None,
        self_transition: 0,
    }
}

fn state(id: i32, generator: u32, transitions: Vec<Transition>) -> State {
    State {
        id,
        name: format!("S{id}"),
        generator: Some(generator),
        transitions,
        enter_events: Vec::new(),
        exit_events: Vec::new(),
        enter_payloads: Vec::new(),
        exit_payloads: Vec::new(),
        probability: 1.0,
        enable: true,
    }
}

fn machine(name: &str, states: Vec<State>, wildcard: Vec<Transition>) -> Node {
    Node {
        class: "hkbStateMachine".into(),
        name: name.into(),
        bindings: Vec::new(),
        kind: NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states,
            wildcard,
            self_transition: 0,
            sync_variable: None,
        }),
    }
}

/// Shaped like the human graph: a root machine with the locomotion
/// machine (standing, moving, turning) as its default state, and the
/// furniture states (sitting, then a one-second exit clip that raises
/// `IdleFurnitureExit` as it ends, which fades back to the default).
fn project() -> Arc<Project> {
    project_where(true)
}

/// [`project`], with a seated state that takes the exit event or (like a
/// bed's getting-in states) does not.
fn project_where(seated_takes_exit: bool) -> Arc<Project> {
    project_walking_at(seated_takes_exit, 1.0)
}

/// [`project_where`] whose walk clip plays `rate` times as fast as it
/// was authored.
fn project_walking_at(seated_takes_exit: bool, rate: f32) -> Arc<Project> {
    project_built(seated_takes_exit, rate, |_, _| {})
}

/// [`project_walking_at`] with the graph or the character changed.
fn project_built(
    seated_takes_exit: bool,
    rate: f32,
    change: impl FnOnce(&mut BehaviorGraph, &mut CharacterData),
) -> Arc<Project> {
    let seated = if seated_takes_exit {
        vec![on("IdleChairFrontExit", 4)]
    } else {
        vec![]
    };
    let root = machine(
        "Root",
        vec![
            state(0, 1, vec![]),
            state(3, 5, seated),
            // Leaning on a counter (drawn with the turn clip here).
            state(5, 4, vec![on("IdleChairExitStart", 4)]),
            state(
                4,
                6,
                vec![Transition {
                    blend: Some(0.2),
                    ..on("IdleFurnitureExit", 0)
                }],
            ),
            // Sitting down: a one-second clip, then seated.
            state(6, 7, vec![on("SitDown", 3)]),
            // The ragdoll (drawn with the idle) and the get-up, a clip that
            // raises `GetUpExit` as it ends.
            state(7, 2, vec![on("GetUpStart", 8)]),
            state(
                8,
                8,
                vec![Transition {
                    blend: Some(0.2),
                    ..on("GetUpExit", 0)
                }],
            ),
            // In the air (drawn with the turn clip): landing goes back to
            // the standing machine.
            state(9, 4, vec![on("JumpLand", 0), on("JumpLandDirectional", 0)]),
        ],
        vec![
            on("JumpStandingStart", 9),
            on("JumpDirectionalStart", 9),
            on("RagdollInstant", 7),
            on("IdleChairFrontEnter", 6),
            on("IdleCounterStart", 5),
            on("IdleChairEnterInstant", 3),
            // An attack: drawn with the enter clip here.
            on("attackStart", 6),
        ],
    );
    let locomotion = machine(
        "Locomotion",
        vec![
            state(
                0,
                2,
                vec![on("moveStart", 1), on("turnLeft", 2), on("turnRight", 2)],
            ),
            state(1, 3, vec![on("moveStop", 0)]),
            state(2, 4, vec![on("turnStop", 0), on("moveStart", 1)]),
        ],
        vec![],
    );
    let real = |name: &str, initial| Variable {
        name: name.into(),
        kind: VariableType::Real,
        initial,
    };
    let mut graph = BehaviorGraph {
        character_properties: Vec::new(),
        name: "Root.hkb".into(),
        root: Some(0),
        variables: vec![
            real("Speed", 0.0),
            real("SpeedSampled", 0.0),
            real("Direction", 0.0),
            real("TurnDelta", 0.0),
            real("i1stPerson", 1.0),
            real("iGetUpType", 0.0),
        ],
        events: EVENTS.map(String::from).to_vec(),
        nodes: vec![
            root,
            locomotion,
            looping("Animations\\male\\Idle.hkx"),
            {
                let mut walk = looping("Animations\\male\\Walk.hkx");
                if let NodeKind::Clip(c) = &mut walk.kind {
                    c.playback_speed = rate;
                }
                walk
            },
            looping("Animations\\male\\Turn.hkx"),
            looping("Animations\\male\\Sit.hkx"),
            clip(
                "Animations\\male\\Exit.hkx",
                ClipMode::SinglePlay,
                vec![ClipTrigger {
                    local_time: 0.0,
                    event: event("IdleFurnitureExit"),
                    relative_to_end: true,
                }],
            ),
            clip(
                "Animations\\male\\Enter.hkx",
                ClipMode::SinglePlay,
                vec![ClipTrigger {
                    local_time: 0.0,
                    event: event("SitDown"),
                    relative_to_end: true,
                }],
            ),
            clip(
                "Animations\\male\\GetUp.hkx",
                ClipMode::SinglePlay,
                vec![ClipTrigger {
                    local_time: 0.0,
                    event: event("GetUpExit"),
                    relative_to_end: true,
                }],
            ),
        ],
    };
    let mut character = CharacterData {
        bone_weights: Vec::new(),
        name: "Man".into(),
        rig: "Rig\\skeleton.hkx".into(),
        behavior: "Behaviors\\Root.hkx".into(),
        animations: ["Idle", "Walk", "Turn", "Sit", "Exit", "Enter", "GetUp"]
            .map(|n| format!("Animations\\male\\{n}.hkx"))
            .to_vec(),
        scale: 1.0,
    };
    change(&mut graph, &mut character);
    let mut p = Project::new(character, vec![("Behaviors\\Root.hkx".into(), graph)]);
    for i in 0..7 {
        p.set_length(i, 1.0);
    }
    Arc::new(p)
}

/// [`project`] whose enter clip steps 60 units back and whose exit clip
/// 50 forward, each over its second.
fn project_with_root_motion() -> Arc<Project> {
    let mut p = (*project()).clone();
    let steps = |y: f32| sky_hkx::animdata::Motion {
        duration: 1.0,
        translations: vec![(1.0, [0.0, y, 0.0])],
        rotations: Vec::new(),
    };
    p.set_motion(ENTER as usize, steps(-60.0));
    p.set_motion(EXIT as usize, steps(50.0));
    Arc::new(p)
}

/// [`project`] with a cart state, whose exit clip asks for the bound arms
/// before its end and is left by `CartExit`, and the default state under a
/// machine of the arms, as the human graph has them.
fn project_with_a_cart() -> Arc<Project> {
    project_built(true, 1.0, |g, c| {
        let first = g.events.len() as i32;
        let events = [
            "OffsetBoundStandingStart",
            "EnterCart",
            "CartExit",
            "OffsetStop",
        ];
        g.events.extend(events.map(String::from));
        let [bound, enter, leave, stop] = [0, 1, 2, 3].map(|n| first + n);
        let to = |event, to_state| Transition {
            event,
            ..on("moveStart", to_state)
        };
        let [arms, bound_clip, exit] = [0, 1, 2].map(|n| g.nodes.len() as u32 + n);
        let free = state(0, 1, vec![]);
        let mut tied = state(1, bound_clip, vec![]);
        tied.name = "LeftOffsetBoundStanding".into();
        let arms_of = vec![to(bound, 1), to(stop, 0)];
        g.nodes.push(machine("Arms", vec![free, tied], arms_of));
        g.nodes.push(looping("Animations\\male\\Bound.hkx"));
        g.nodes.push(clip(
            "Animations\\male\\CartExit.hkx",
            ClipMode::SinglePlay,
            vec![ClipTrigger {
                local_time: -0.5,
                event: bound,
                relative_to_end: true,
            }],
        ));
        if let NodeKind::StateMachine(root) = &mut g.nodes[0].kind {
            root.states[0].generator = Some(arms);
            let mut cart = state(10, exit, vec![to(leave, 0)]);
            cart.name = "Cart_State".into();
            root.states.push(cart);
            root.wildcard.push(to(enter, 10));
        }
        for name in ["Bound", "CartExit"] {
            c.animations.push(format!("Animations\\male\\{name}.hkx"));
        }
    })
}

/// The human graph's cart exit clips ask for the bound hands while the arm
/// machines do not run: the offset is taken once the cart is left.
#[test]
fn the_bound_arms_a_cart_exit_asks_for_are_taken_after_the_cart() {
    let mut p = (*project_with_a_cart()).clone();
    for i in 7..9 {
        p.set_length(i, 1.0);
    }
    let mut a = Animator::new(Arc::new(p), 0.0);
    let run = |a: &mut Animator, n| {
        for _ in 0..n {
            a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        }
    };
    let tied = |a: &Animator| a.clips().iter().any(|c| c.animation == 7);
    run(&mut a, 2);
    assert!(a.send_event("EnterCart"));
    run(&mut a, 15);
    assert!(!tied(&a), "{:?}", a.states());
    assert!(a.send_event("CartExit"));
    run(&mut a, 3);
    assert!(tied(&a), "{:?}", a.states());

    // A load lets go of them.
    a.free_arms();
    run(&mut a, 2);
    assert!(!tied(&a), "{:?}", a.states());
    // And leaves behind what was asked, or is about to be.
    for before in [15, 2] {
        a.send_event("EnterCart");
        run(&mut a, before);
        a.free_arms();
        run(&mut a, 15 - before);
        a.send_event("CartExit");
        run(&mut a, 3);
        assert!(!tied(&a), "{before}: {:?}", a.states());
    }
    // A cart of the game loaded binds them again.
    a.send_event("EnterCart");
    run(&mut a, 15);
    a.send_event("CartExit");
    run(&mut a, 3);
    assert!(tied(&a), "{:?}", a.states());
}

fn top(a: &Animator) -> u32 {
    a.clips().first().expect("a clip plays").animation
}

/// Holds `pose` until the enter clip is over.
fn sit_through_the_enter(a: &mut Animator, pose: Option<Pose>) {
    let mut t = 0.0;
    while top(a) != SIT {
        a.update(Vec3::ZERO, 0.0, 0.0, pose, DT);
        t += DT;
        assert!(t < 3.0, "never sat: {:?}", a.states());
    }
}

const DT: f32 = 0.1;

#[test]
fn walks_while_moving_and_stands_when_stopped() {
    let p = project();
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    assert_eq!(top(&a), IDLE);
    let mut feet = Vec3::ZERO;
    // Facing +y (yaw π/2), walking forward at 80 units/s.
    let yaw = std::f32::consts::FRAC_PI_2;
    for _ in 0..5 {
        feet.y += 80.0 * DT;
        a.update(feet, yaw, 80.0, None, DT);
    }
    assert_eq!(top(&a), WALK);
    assert_eq!(a.instance.get(p.variable("Speed").unwrap()), 80.0);
    assert!(a.instance.get(p.variable("Direction").unwrap()).abs() < 1e-4);
    // Sidestepping right (toward +x): a quarter turn clockwise.
    for _ in 0..3 {
        feet.x += 80.0 * DT;
        a.update(feet, yaw, 80.0, None, DT);
    }
    let d = a.instance.get(p.variable("Direction").unwrap());
    assert!((d - 0.25).abs() < 1e-4, "{d}");
    // Slowing down: still walking until the stop speed.
    a.update(feet, yaw, 6.0, None, DT);
    assert_eq!(top(&a), WALK);
    a.update(feet, yaw, 0.0, None, DT);
    assert_eq!(top(&a), IDLE);
    // Not the first-person branch.
    assert_eq!(a.instance.get(p.variable("i1stPerson").unwrap()), 0.0);
}

#[test]
fn turning_in_place_plays_the_turn() {
    let p = project();
    let mut a = Animator::new(p, 0.0);
    let mut yaw = 0.0;
    a.update(Vec3::ZERO, yaw, 0.0, None, DT);
    // Clockwise (right) at 2 rad/s.
    for _ in 0..3 {
        yaw -= 0.2;
        a.update(Vec3::ZERO, yaw, 0.0, None, DT);
    }
    assert_eq!(top(&a), TURN);
    assert_eq!(a.turning, -1);
    let delta = a.instance.get(a.project.variable("TurnDelta").unwrap());
    assert!((delta - (-2.0f32).to_degrees()).abs() < 0.1, "{delta}");
    a.update(Vec3::ZERO, yaw, 0.0, None, DT);
    assert_eq!(top(&a), IDLE);
}

#[test]
fn furniture_poses_send_enter_and_exit() {
    let p = project();
    let mut a = Animator::new(p, 0.0);
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    // Walked up to the marker: the enter clip, then seated.
    a.update(Vec3::X * -40.0, 0.0, 0.0, None, DT);
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert_eq!(top(&a), ENTER);
    sit_through_the_enter(&mut a, chair);
    assert_eq!(top(&a), SIT);
    // Held: no movement starts while seated, whatever the speed says.
    a.update(Vec3::ZERO, 0.0, 50.0, chair, DT);
    assert_eq!(top(&a), SIT);
    assert!(!a.busy());
    // Getting up: the exit clip plays, and the actor is busy until it
    // ends.
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    assert_eq!(top(&a), EXIT);
    assert!(a.busy());
    let mut t = 0.0;
    while a.busy() {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        t += DT;
        assert!(t < 3.0, "never got up: {:?}", a.states());
    }
    assert!(t > 0.8, "{t}");
    for _ in 0..3 {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    assert_eq!(top(&a), IDLE);
    // An idle marker has no events.
    assert_eq!(furniture_events(MarkerUse::Stand, Side::Front, false), None);
    assert_eq!(
        furniture_events(MarkerUse::Sleep, Side::Right, true),
        Some(("IdleBedRollRightEnterStart", "IdleBedExitStart"))
    );
}

/// The clip that holds the pose is told to the AI once, when it is the
/// one clip playing and the actor is not getting off; a new pose tells it
/// again, standing or a lean marker never does. (An enter clip that moves
/// the root keeps the actor busy and is not told either, see
/// `enter_and_exit_clips_place_the_actor_by_their_root_motion`.)
#[test]
fn the_clip_that_holds_the_pose_is_told_once() {
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    let mut a = Animator::new(project(), 0.0);
    assert_eq!(a.new_hold_clip(), None, "standing");
    a.update(Vec3::X * -40.0, 0.0, 0.0, None, DT);
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert_eq!(top(&a), ENTER);
    sit_through_the_enter(&mut a, chair);
    assert_eq!(a.new_hold_clip(), Some(SIT));
    assert_eq!(a.new_hold_clip(), None, "told");
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert_eq!(a.new_hold_clip(), None, "told");
    // Getting up, and sitting down again: told again.
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    assert_eq!(a.new_hold_clip(), None, "getting up");
    while a.busy() {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    for _ in 0..12 {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    a.update(Vec3::X * -40.0, 0.0, 0.0, None, DT);
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    sit_through_the_enter(&mut a, chair);
    assert_eq!(a.new_hold_clip(), Some(SIT));
    // Its enter clip moves the root: nothing is told until it is over.
    let mut c = Animator::new(project_with_root_motion(), 0.0);
    c.update(Vec3::X * -40.0, 0.0, 0.0, None, DT);
    c.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert!(c.busy());
    assert_eq!(c.new_hold_clip(), None, "getting on");
    sit_through_the_enter(&mut c, chair);
    c.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert_eq!(c.new_hold_clip(), Some(SIT));
    // A lean marker holds no seat.
    let mut b = Animator::new(project(), 0.0);
    b.update(
        Vec3::ZERO,
        0.0,
        0.0,
        Some((MarkerUse::Lean, Side::Front, false)),
        DT,
    );
    assert_eq!(b.new_hold_clip(), None);
}

/// Issue #271: the enter clip is told as it starts, once, and the marker's
/// height found from it moves what is drawn at once; the exit that follows
/// starts from that height.
#[test]
fn the_enter_clip_is_told_as_it_starts_and_the_root_height_follows() {
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    let mut a = Animator::new(project_with_root_motion(), 0.0);
    assert_eq!(a.new_enter_clip(), None, "standing");
    a.update(Vec3::X * -40.0, 0.0, 0.0, None, DT);
    a.update(Vec3::Z * 98.0, 0.0, 0.0, chair, DT);
    assert_eq!(a.new_enter_clip(), Some(ENTER));
    assert_eq!(a.new_enter_clip(), None, "told");
    a.set_root_height(f32::NAN);
    assert_eq!(a.placement().expect("placed").0.z, 98.0);
    a.set_root_height(3.0);
    assert_eq!(a.placement().expect("placed").0.z, 3.0);
    sit_through_the_enter(&mut a, chair);
    a.update(Vec3::Z * 3.0, 0.0, 0.0, chair, DT);
    a.update(Vec3::Z * 3.0, 0.0, 0.0, None, DT);
    assert_eq!(a.new_enter_clip(), None, "getting up");
    assert_eq!(a.placement().expect("placed").0.z, 3.0);
}

/// Issue #140: the idle tree's events for the marker replace the table:
/// a counter lean marker (a "sit" marker) leans on the counter instead of
/// sitting down on nothing, and gets up with the counter's exit.
#[test]
fn chosen_furniture_events_replace_the_table() {
    let p = project();
    let mut a = Animator::new(p, 0.0);
    let counter = Some((MarkerUse::Sit, Side::Behind, false));
    a.set_pose_events(Some(PoseEvents {
        quick_exit: None,
        enter: "IdleCounterStart".to_owned(),
        exit: "IdleChairExitStart".to_owned(),
        instant: None,
    }));
    a.update(Vec3::ZERO, 0.0, 0.0, counter, DT);
    assert_eq!(top(&a), TURN, "{:?}", a.states());
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    assert_eq!(top(&a), EXIT, "{:?}", a.states());
    assert!(a.busy());
    // Events not taken by the next pose: the table again.
    let mut t = 0.0;
    while a.busy() {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        t += DT;
        assert!(t < 3.0);
    }
    // Once the fade back is over (on the marker still: at once).
    for _ in 0..4 {
        a.update(
            Vec3::ZERO,
            0.0,
            0.0,
            Some((MarkerUse::Sit, Side::Front, false)),
            DT,
        );
    }
    assert_eq!(top(&a), SIT);
}

/// An exit event nothing takes, with the graph out of the furniture
/// states (another event took it: here to the drawn weapon's), ends soon,
/// and the graph is left as it is, not started over unarmed.
#[test]
fn an_exit_nothing_takes_ends_once_the_weapon_is_out() {
    let p = project_built(false, 1.0, |g, _| {
        let NodeKind::StateMachine(root) = &mut g.nodes[0].kind else {
            panic!("the root machine");
        };
        let mut readied = state(10, 4, vec![]);
        readied.name = RAISED[0].0.into();
        root.states.push(readied);
        root.wildcard.push(on("bashStart", 10));
    });
    let mut a = Animator::new(p, 0.0);
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    sit_through_the_enter(&mut a, chair);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    assert!(a.busy());
    a.send_event("bashStart");
    let mut t = 0.0;
    while a.busy() {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        t += DT;
        assert!(t < 2.0, "{:?}", a.states());
    }
    assert!(
        a.states().iter().any(|s| s == RAISED[0].0),
        "{:?}",
        a.states()
    );
}

/// A quick exit the pose's state does not take (a coffin's) leaves by the
/// plain one; one it takes is the one played.
#[test]
fn a_quick_exit_nothing_takes_leaves_by_the_plain_one() {
    for taken in [false, true] {
        let p = project_built(true, 1.0, |g, _| {
            let NodeKind::StateMachine(root) = &mut g.nodes[0].kind else {
                panic!("the root machine");
            };
            let seated = root.states.iter_mut().find(|s| s.id == 3);
            if taken {
                let seated = seated.expect("the seated state");
                seated.transitions.push(on("bashStart", 0));
            }
        });
        let mut a = Animator::new(p, 0.0);
        a.set_pose_events(Some(PoseEvents {
            enter: "IdleChairFrontEnter".into(),
            exit: "IdleChairFrontExit".into(),
            quick_exit: Some("bashStart".into()),
            instant: None,
        }));
        let chair = Some((MarkerUse::Sit, Side::Front, false));
        sit_through_the_enter(&mut a, chair);
        a.hurry();
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        assert_eq!(top(&a) == EXIT, !taken, "{:?}", a.states());
    }
}

/// An exit that was taken and then cut off ends too.
#[test]
fn an_exit_cut_off_ends_once_the_weapon_is_out() {
    let p = project_built(true, 1.0, |g, _| {
        let NodeKind::StateMachine(root) = &mut g.nodes[0].kind else {
            panic!("the root machine");
        };
        let mut readied = state(10, 4, vec![]);
        readied.name = RAISED[0].0.into();
        root.states.push(readied);
        root.wildcard.push(on("bashStart", 10));
    });
    let mut a = Animator::new(p, 0.0);
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    sit_through_the_enter(&mut a, chair);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    assert_eq!(top(&a), EXIT);
    a.send_event("bashStart");
    let mut t = 0.0;
    while a.busy() {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        t += DT;
        assert!(t < 2.0, "{:?}", a.states());
    }
}

/// A pose asked while the actor gets up waits until the graph has faded
/// out of the furniture states: a state machine still fading out is not
/// entered afresh, so the real counter machine, entered again then,
/// resumed in its exit state and stayed there.
#[test]
fn a_pose_asked_while_getting_up_waits_for_the_fade() {
    let p = project();
    let mut a = Animator::new(p, 0.0);
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    assert_eq!(top(&a), EXIT);
    let mut t = 0.0;
    // Still on the marker: it sits at once.
    while top(&a) != SIT {
        a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
        t += DT;
        assert!(t < 3.0, "never sat again: {:?}", a.states());
    }
    // The rest of the exit clip (1 s) and the fade back (0.2 s) first.
    assert!(t > 1.1, "{t}");
    assert_eq!(a.pose(), chair);
}

#[test]
fn walking_off_after_getting_up_starts_the_walk() {
    // The AI moves the actor on from the moment it is up (and even
    // before, when it does not wait): the move start reaches the
    // locomotion machine once it runs again, though the first one comes
    // while the graph still fades back to it.
    for wait in [true, false] {
        let p = project();
        let mut a = Animator::new(p, 0.0);
        let chair = Some((MarkerUse::Sit, Side::Front, false));
        a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
        a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
        let mut feet = Vec3::ZERO;
        let mut walked = None;
        for i in 0..40 {
            let speed = if wait && a.busy() { 0.0 } else { 80.0 };
            feet.x += speed * DT;
            a.update(feet, 0.0, speed, None, DT);
            if top(&a) == WALK {
                walked = Some(i);
                break;
            }
        }
        let walked = walked.unwrap_or_else(|| panic!("never walked: {:?}", a.states()));
        // The exit (1 s) and the fade back (0.2 s), then the walk.
        assert!((10..=16).contains(&walked), "{walked}");
    }
}

#[test]
fn a_graph_that_never_gets_up_starts_over_standing() {
    let p = project_where(false);
    let mut a = Animator::new(p, 0.0);
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    sit_through_the_enter(&mut a, chair);
    let mut t = 0.0;
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    while a.busy() {
        assert_eq!(top(&a), SIT);
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        t += DT;
        assert!(t < EXIT_TIMEOUT * 3.0, "never let go: {:?}", a.states());
    }
    assert!(t > EXIT_TIMEOUT, "{t}");
    // Standing again, and walking off.
    assert_eq!(top(&a), IDLE);
    let mut feet = Vec3::ZERO;
    for _ in 0..5 {
        feet.x += 80.0 * DT;
        a.update(feet, 0.0, 80.0, None, DT);
    }
    assert_eq!(top(&a), WALK);
}

#[test]
fn actors_start_apart_in_their_idle() {
    let p = project();
    let a = Animator::new(Arc::clone(&p), 0.0);
    let b = Animator::new(p, 0.4);
    assert!((b.clips()[0].time - a.clips()[0].time - 0.4).abs() < 1e-4);
    assert_eq!(a.mix().clips(), a.clips());
}

#[test]
fn angles_wrap() {
    use std::f32::consts::PI;
    assert!((wrap_pi(3.0 * PI / 2.0) + PI / 2.0).abs() < 1e-5);
    assert!((wrap_pi(-3.0 * PI / 2.0) - PI / 2.0).abs() < 1e-5);
    assert!(wrap_pi(0.1) - 0.1 < 1e-6);
}

#[test]
fn a_far_actor_plays_the_skipped_seconds_when_due() {
    let p = project();
    let mut near = Animator::new(Arc::clone(&p), 0.0);
    let mut far = Animator::new(p, 0.0);
    for i in 0..8 {
        near.advance(Vec3::ZERO, 0.0, 0.0, None, DT, true);
        far.advance(Vec3::ZERO, 0.0, 0.0, None, DT, i % 4 == 3);
    }
    assert!((near.clips()[0].time - far.clips()[0].time).abs() < 1e-4);
    // Skipped updates leave the clips where they were.
    let before = far.clips()[0].time;
    far.advance(Vec3::ZERO, 0.0, 0.0, None, DT, false);
    assert_eq!(far.clips()[0].time, before);
}

/// An actor that walked up to a chair sits down by the enter clip's root
/// motion: drawn where the clip has it (ending on the marker) and held
/// until it is seated; getting up, the exit clip moves it from the
/// marker, and it stands where the clip ends.
#[test]
fn enter_and_exit_clips_place_the_actor_by_their_root_motion() {
    let p = project_with_root_motion();
    let mut a = Animator::new(p, 0.0);
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    let marker = Vec3::new(100.0, 0.0, 0.0);
    // Facing +x, it walked to the entry, 40 units before the marker.
    a.update(Vec3::new(60.0, 0.0, 0.0), 0.0, 0.0, None, DT);
    assert_eq!(a.placement(), None);
    a.update(marker, 0.0, 0.0, chair, DT);
    assert_eq!(top(&a), ENTER);
    assert!(a.busy());
    // The clip steps 60 back to end on the marker: it starts 60 in front.
    let (at, yaw) = a.placement().expect("placed");
    assert!(
        (at - Vec3::new(160.0 - 6.0, 0.0, 0.0)).length() < 1.0,
        "{at}"
    );
    assert_eq!(yaw, 0.0);
    for _ in 0..4 {
        a.update(marker, 0.0, 0.0, chair, DT);
    }
    let (at, _) = a.placement().expect("placed");
    assert!((at - Vec3::new(130.0, 0.0, 0.0)).length() < 1.0, "{at}");
    sit_through_the_enter(&mut a, chair);
    a.update(marker, 0.0, 0.0, chair, DT);
    assert!(!a.busy());
    assert_eq!(a.placement(), None);
    // Getting up: the AI has it back at the entry, but it is drawn from
    // the marker by the exit clip, 50 forward.
    let entry = Vec3::new(60.0, 0.0, 0.0);
    a.update(entry, 0.0, 0.0, None, DT);
    assert_eq!(top(&a), EXIT);
    for _ in 0..5 {
        a.update(entry, 0.0, 0.0, None, DT);
    }
    let (at, _) = a.placement().expect("placed");
    assert!((at - Vec3::new(130.0, 0.0, 0.0)).length() < 6.0, "{at}");
    let mut t = 0.0;
    while a.busy() {
        a.update(entry, 0.0, 0.0, None, DT);
        t += DT;
        assert!(t < 3.0, "never got up: {:?}", a.states());
    }
    let (at, yaw) = a.take_landing().expect("stands where the clip ended");
    assert!((at - Vec3::new(150.0, 0.0, 0.0)).length() < 1.0, "{at}");
    assert_eq!(yaw, 0.0);
    assert_eq!(a.take_landing(), None);
    assert_eq!(a.placement(), None);
}

/// An actor already on the marker (it loaded there) is seated at once by
/// the instant event; one that walked up plays the enter clip.
#[test]
fn an_actor_already_on_the_marker_enters_at_once() {
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    let p = project_with_root_motion();
    // Its first update.
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert_eq!(top(&a), SIT, "{:?}", a.states());
    assert!(!a.busy());
    assert_eq!(a.placement(), None);
    // Standing on the marker before it took it.
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert_eq!(top(&a), SIT);
    // The idle tree's instant event, when it names one.
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    a.set_pose_events(Some(PoseEvents {
        quick_exit: None,
        enter: "IdleChairFrontEnter".into(),
        exit: "IdleChairFrontExit".into(),
        instant: Some("IdleChairEnterInstant".into()),
    }));
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert_eq!(top(&a), SIT);
    // Walked up from its entry.
    let mut a = Animator::new(p, 0.0);
    a.update(Vec3::X * -40.0, 0.0, 0.0, None, DT);
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert_eq!(top(&a), ENTER);
}

/// The vanilla human graph has the `...EnterInstant` events, but no state
/// takes them from standing: an actor loaded on its chair is sent the
/// enter event instead, and sits.
#[test]
fn an_instant_event_no_state_takes_falls_back_to_the_enter() {
    let mut p = (*project()).clone();
    let mut graph = p.graphs[0].clone();
    let NodeKind::StateMachine(root) = &mut graph.nodes[0].kind else {
        unreachable!()
    };
    let instant = event("IdleChairEnterInstant");
    root.wildcard.retain(|t| t.event != instant);
    p = Project::new(
        p.character.clone(),
        vec![("Behaviors\\Root.hkx".into(), graph)],
    );
    for i in 0..6 {
        p.set_length(i, 1.0);
    }
    let p = Arc::new(p);
    assert!(p.event("IdleChairEnterInstant").is_some());
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    let mut a = Animator::new(p, 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert_eq!(top(&a), ENTER, "{:?}", a.states());
    sit_through_the_enter(&mut a, chair);
}

/// Owed gait events run out while the actor is posed: one created on its
/// chair does not send its first `turnStop` when it stands, seconds later.
#[test]
fn owed_gait_events_run_out_while_posed() {
    let chair = Some((MarkerUse::Sit, Side::Front, false));
    let mut a = Animator::new(project(), 0.0);
    assert!(!a.gait.is_empty());
    for _ in 0..((GAIT_WINDOW / DT) as usize + 2) {
        a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    }
    assert!(a.gait.is_empty(), "{:?}", a.gait);
}

/// Issue #346: the horse's graph has no chair events. A walking actor
/// that gets to such a marker stands: posed, it is told nothing more, and
/// its walk would go on at a speed of 0.
#[test]
fn a_walking_actor_stands_on_a_marker_its_graph_cannot_take() {
    let mut a = Animator::new(project(), 0.0);
    let mut feet = Vec3::ZERO;
    walk(&mut a, &mut feet, Vec3::X * 8.0, 80.0, 5);
    assert_eq!(top(&a), WALK);
    a.set_pose_events(Some(PoseEvents {
        quick_exit: None,
        enter: "NoSuchEnter".to_owned(),
        exit: "NoSuchExit".to_owned(),
        instant: None,
    }));
    let seat = Some((MarkerUse::Sit, Side::Left, false));
    for _ in 0..5 {
        a.update(feet, 0.0, 0.0, seat, DT);
    }
    assert_eq!(top(&a), IDLE, "{:?}", a.states());
}

/// The creatures' sampled speed variables get the speed too.
#[test]
fn every_speed_variable_gets_the_speed() {
    let mut p = (*project()).clone();
    let mut graph = p.graphs[0].clone();
    for name in ["SampledSpeed", "HorseSpeedSampled"] {
        graph.variables.push(Variable {
            name: name.into(),
            kind: VariableType::Real,
            initial: 0.0,
        });
    }
    p = Project::new(
        p.character.clone(),
        vec![("Behaviors\\Root.hkx".into(), graph)],
    );
    let p = Arc::new(p);
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    a.update(Vec3::X * 9.0, 0.0, 90.0, None, DT);
    for name in SPEED_VARIABLES {
        assert_eq!(a.instance.get(p.variable(name).unwrap()), 90.0, "{name}");
    }
}

/// [`project`] whose moving state is a machine of a walk (state 0, the
/// walk clip) and another gait (state 1, the turn clip here) that
/// `leave` (an event) leaves for the walk and `enter` enters, starting in
/// `start`, from the variable `start_from` when given.
fn project_with_gaits(
    leave: &str,
    enter: &str,
    start: i32,
    start_from: Option<&str>,
) -> Arc<Project> {
    let mut p = (*project()).clone();
    let mut graph = p.graphs[0].clone();
    let mut named = |name: &str| match graph.events.iter().position(|e| e == name) {
        Some(i) => i as i32,
        None => {
            graph.events.push(name.into());
            (graph.events.len() - 1) as i32
        }
    };
    let (leave, enter) = (named(leave), named(enter));
    let mut forward = machine(
        "Forward",
        vec![
            state(
                0,
                3,
                vec![Transition {
                    event: enter,
                    ..on("moveStop", 1)
                }],
            ),
            state(
                1,
                4,
                vec![Transition {
                    event: leave,
                    ..on("moveStop", 0)
                }],
            ),
        ],
        vec![],
    );
    if let NodeKind::StateMachine(m) = &mut forward.kind {
        m.start_state = start;
    }
    if let Some(v) = start_from {
        graph.variables.push(Variable {
            name: v.into(),
            kind: VariableType::Int32,
            initial: start as f32,
        });
        forward.bindings.push(sky_hkx::behavior::VariableBinding {
            member: "startStateId".into(),
            variable: (graph.variables.len() - 1) as i32,
            bit: -1,
            property: false,
        });
    }
    graph.nodes.push(forward);
    let at = (graph.nodes.len() - 1) as u32;
    let NodeKind::StateMachine(m) = &mut graph.nodes[1].kind else {
        unreachable!()
    };
    m.states[1].generator = Some(at);
    p = Project::new(
        p.character.clone(),
        vec![("Behaviors\\Root.hkx".into(), graph)],
    );
    for i in 0..6 {
        p.set_length(i, 1.0);
    }
    Arc::new(p)
}

/// Moves `a` along `step` per update at `speed` for `n` updates.
fn walk(a: &mut Animator, feet: &mut Vec3, step: Vec3, speed: f32, n: usize) {
    for _ in 0..n {
        *feet += step;
        a.update(*feet, 0.0, speed, None, DT);
    }
}

#[test]
fn an_actor_that_starts_moving_walks_where_the_graph_starts_in_its_sprint() {
    // Like the horse's: the moving state starts in its sprint and leaves
    // it on `SprintStop`.
    let p = project_with_gaits("SprintStop", "SprintStart", 1, None);
    let mut a = Animator::new(p, 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    let mut feet = Vec3::ZERO;
    walk(&mut a, &mut feet, Vec3::X * 3.0, 90.0, 10);
    assert_eq!(top(&a), WALK, "{:?}", a.states());
}

#[test]
fn a_walking_actor_walks_and_a_running_one_runs() {
    // Like the falmer's: the moving state starts in its run, `walkStart`
    // and `runStart` switch.
    let p = project_with_gaits("walkStart", "runStart", 1, Some("iStateRunWalk"));
    let mut a = Animator::new(p, 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    let mut feet = Vec3::ZERO;
    walk(&mut a, &mut feet, Vec3::X * 3.0, 90.0, 10);
    assert_eq!(top(&a), WALK, "{:?}", a.states());
    walk(&mut a, &mut feet, Vec3::X * 10.0, 300.0, 10);
    assert_eq!(top(&a), TURN, "{:?}", a.states());
    walk(&mut a, &mut feet, Vec3::X * 3.0, 90.0, 10);
    assert_eq!(top(&a), WALK, "{:?}", a.states());
}

#[test]
fn an_actor_moving_forward_starts_in_the_forward_walk() {
    // Like the dragon's: the moving machine starts from
    // `iDirectionForward` in its backward (0) or forward (1) walk.
    let p = project_with_gaits(
        "moveStartForward",
        "moveStartBack",
        0,
        Some("iDirectionForward"),
    );
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    let mut feet = Vec3::ZERO;
    // Facing +x, moving +x: forward (state 1 holds the forward walk here
    // as the "other gait").
    walk(&mut a, &mut feet, Vec3::X * 3.0, 90.0, 5);
    assert_eq!(top(&a), TURN, "{:?}", a.states());
    let mut a = Animator::new(p, 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    let mut feet = Vec3::ZERO;
    walk(&mut a, &mut feet, Vec3::X * -3.0, 90.0, 5);
    assert_eq!(top(&a), WALK, "{:?}", a.states());
}

#[test]
fn an_actor_standing_still_from_the_start_leaves_a_turn_the_graph_starts_in() {
    // Like the netch's: the standing machine starts from `iSyncTurnState`
    // (0) in its turn, which only `turnStop` leaves.
    let mut p = (*project()).clone();
    let mut graph = p.graphs[0].clone();
    let NodeKind::StateMachine(m) = &mut graph.nodes[1].kind else {
        unreachable!()
    };
    m.start_state = 2;
    p = Project::new(
        p.character.clone(),
        vec![("Behaviors\\Root.hkx".into(), graph)],
    );
    for i in 0..6 {
        p.set_length(i, 1.0);
    }
    let mut a = Animator::new(Arc::new(p), 0.0);
    for _ in 0..5 {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    assert_eq!(top(&a), IDLE, "{:?}", a.states());
}

#[test]
fn an_attack_s_clips_move_the_actor_by_their_root_motion() {
    let p = project_with_root_motion();
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    for _ in 0..3 {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    assert_eq!(a.take_root_motion(), Offset::ZERO, "standing: no motion");
    assert!(a.send_event("attackStart"));
    let mut y = 0.0;
    for _ in 0..30 {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        y += a.take_root_motion().at.y;
    }
    // The "attack" clip steps 60 units back over its second, once.
    assert!((y + 60.0).abs() < 1.0, "{y}");
    assert_eq!(top(&a), SIT, "{:?}", a.states());
    // Not an attack: no root motion followed.
    assert!(!is_attack_event("attackRelease") && !is_attack_event("bowAttackStart"));
    assert!(is_attack_event("attackPowerStartForward") && is_attack_event("bashStart"));
    assert!(is_attack_event("attackStart_Bite") && !is_attack_event("attackStop"));
}

#[test]
fn a_refused_attack_moves_nobody_and_leaves_one_under_way_be() {
    let p = project_with_root_motion();
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    let moved = |a: &mut Animator, n: usize| {
        let mut y = 0.0;
        for _ in 0..n {
            a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
            y += a.take_root_motion().at.y;
        }
        y
    };
    // Refused from standing: a clip that starts later is not its own.
    assert!(a.send_event("bashStart"));
    assert_eq!(moved(&mut a, 1), 0.0);
    assert!(a.attack_refused());
    assert!(a.send_event("IdleChairFrontEnter"));
    assert_eq!(moved(&mut a, 30), 0.0);
    // Refused during a lunge: the lunge goes on.
    let mut b = Animator::new(p, 0.0);
    assert!(b.send_event("attackStart"));
    let first = moved(&mut b, 5);
    assert!(b.send_event("bashStart"));
    let y = first + moved(&mut b, 30);
    assert!((y + 60.0).abs() < 1.0, "{y}");
}

/// The clips' root motion of [`project_with_root_motion`] on `project`.
fn with_root_motion(project: Arc<Project>) -> Arc<Project> {
    let mut p = (*project).clone();
    let steps = |y: f32| sky_hkx::animdata::Motion {
        duration: 1.0,
        translations: vec![(1.0, [0.0, y, 0.0])],
        rotations: Vec::new(),
    };
    p.set_motion(ENTER as usize, steps(-60.0));
    p.set_motion(EXIT as usize, steps(50.0));
    Arc::new(p)
}

/// How far the clips move the actor over `n` updates.
fn moved(a: &mut Animator, n: usize) -> f32 {
    let mut y = 0.0;
    for _ in 0..n {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        y += a.take_root_motion().at.y;
    }
    y
}

#[test]
fn a_stagger_ends_the_lunge_of_the_attack_it_cuts() {
    let p = project_built(true, 1.0, |g, _| {
        let NodeKind::StateMachine(root) = &mut g.nodes[0].kind else {
            panic!("the root machine");
        };
        // The stagger plays the exit clip, which moves 50 units.
        root.states.push(state(10, 6, vec![]));
        root.wildcard.push(on("staggerStart", 10));
    });
    let mut a = Animator::new(with_root_motion(p), 0.0);
    assert!(a.send_event("attackStart"));
    let attack = moved(&mut a, 3);
    assert!(attack < -5.0, "{attack}");
    assert!(a.send_event("staggerStart"));
    assert_eq!(moved(&mut a, 30), 0.0);
}

/// Under a bone switch the half that holds the root moves the actor, all
/// of its way: the other half's clip moves nobody.
#[test]
fn an_attack_under_a_bone_switch_lunges_by_the_half_with_the_root() {
    use sky_hkx::behavior::{BoneSwitchChild, VariableBinding};
    let p = project_built(true, 1.0, |g, c| {
        c.bone_weights = vec![("Arms".into(), vec![0.0, 1.0])];
        g.character_properties = vec!["Arms".into()];
        let switch = g.nodes.len() as u32;
        g.nodes.push(Node {
            class: "BSBoneSwitchGenerator".into(),
            name: "Switch".into(),
            bindings: Vec::new(),
            kind: NodeKind::BoneSwitch {
                generator: Some(7),
                children: vec![BoneSwitchChild {
                    generator: Some(6),
                    bone_weights: Some(vec![1.0]),
                    bindings: vec![VariableBinding {
                        member: "spBoneWeight".into(),
                        variable: 0,
                        bit: -1,
                        property: true,
                    }],
                }],
            },
        });
        let NodeKind::StateMachine(root) = &mut g.nodes[0].kind else {
            panic!("the root machine");
        };
        root.states[4].generator = Some(switch);
    });
    let mut a = Animator::new(with_root_motion(p), 0.0);
    assert!(a.send_event("attackStart"));
    let y = moved(&mut a, 30);
    assert!((y + 60.0).abs() < 1.0, "{y}");
}

#[test]
fn a_load_ends_a_lunge() {
    let mut a = Animator::new(project_with_root_motion(), 0.0);
    a.send_event("attackStart");
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    // What a load calls on every graph.
    a.stop_lunge();
    assert_eq!(a.take_root_motion(), Offset::ZERO);
    for _ in 0..30 {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        assert_eq!(a.take_root_motion(), Offset::ZERO);
    }
}

#[test]
fn getting_up_from_a_ragdoll_plays_the_clip_and_holds_the_actor_until_it_ends() {
    let p = project();
    let mut a = Animator::new(Arc::clone(&p), 0.0);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    assert!(!a.busy());
    assert!(a.get_up());
    // Held from the moment it begins; the normal get-up type is set.
    assert!(a.busy());
    assert_eq!(a.instance.get(p.variable("iGetUpType").unwrap()), 1.0);
    // The ragdoll state first, then (an update later) the clip.
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    assert!(a.busy());
    let mut t = 0.0;
    while top(&a) != GET_UP {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        t += DT;
        assert!(t < 1.0, "never got up: {:?}", a.states());
    }
    // A walking speed asked for meanwhile moves nothing: it is held.
    a.update(Vec3::X * 8.0, 0.0, 80.0, None, DT);
    assert!(a.busy());
    assert_ne!(top(&a), WALK);
    // The clip ends, raising GetUpExit, and the actor is free to walk.
    while a.busy() {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        t += DT;
        assert!(t < 3.0, "held for ever: {:?}", a.states());
    }
    assert!(t >= 0.9, "the clip is a second long: {t}");
    for _ in 0..5 {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    assert_eq!(top(&a), IDLE);
}

#[test]
fn a_graph_without_the_ragdoll_events_just_stands_the_actor_up() {
    let mut p = (*project()).clone();
    // A creature's graph: nothing named for a ragdoll.
    let graph = p.graphs[0].clone();
    let events = graph
        .events
        .iter()
        .map(|e| {
            if e == "RagdollInstant" {
                "NotARagdoll".to_owned()
            } else {
                e.clone()
            }
        })
        .collect();
    p = Project::new(
        p.character.clone(),
        vec![(
            "Behaviors\\Root.hkx".into(),
            BehaviorGraph { events, ..graph },
        )],
    );
    let mut a = Animator::new(Arc::new(p), 0.0);
    assert!(!a.get_up());
    assert!(!a.busy());
}

#[test]
fn a_get_up_that_never_ends_lets_go_after_its_timeout() {
    // The clip loops: it never raises the exit event.
    let mut p = (*project()).clone();
    let mut graph = p.graphs[0].clone();
    if let NodeKind::Clip(c) = &mut graph.nodes[8].kind {
        c.triggers.clear();
    }
    p = Project::new(
        p.character.clone(),
        vec![("Behaviors\\Root.hkx".into(), graph)],
    );
    let mut a = Animator::new(Arc::new(p), 0.0);
    assert!(a.get_up());
    let mut t = 0.0;
    while a.busy() {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
        t += DT;
        assert!(t < GET_UP_TIMEOUT + 1.0, "never let go");
    }
    assert!(t >= GET_UP_TIMEOUT - DT, "{t}");
}

/// [`project`] whose walk clip moves its root `speed` units forward each
/// second.
fn project_with_walk_pace(speed: f32) -> Arc<Project> {
    project_with_walk_pace_at(speed, 1.0)
}

/// [`project_with_walk_pace`] with the walk clip played at `rate` times
/// its authored speed (as a graph that paces its clips to the speed it
/// is asked for).
fn project_with_walk_pace_at(speed: f32, rate: f32) -> Arc<Project> {
    let mut p = (*project_walking_at(true, rate)).clone();
    p.set_motion(
        WALK as usize,
        sky_hkx::animdata::Motion {
            duration: 1.0,
            translations: vec![(1.0, [0.0, speed, 0.0])],
            rotations: Vec::new(),
        },
    );
    Arc::new(p)
}

/// Walks `a` at `speed` for `n` updates along +x.
fn stride(a: &mut Animator, n: usize, speed: f32) {
    for i in 0..n {
        a.update(Vec3::new(i as f32, 0.0, 0.0), 0.0, speed, None, DT);
    }
}

#[test]
fn a_walking_actor_has_the_pace_of_its_clip_s_root_motion() {
    // The walk clip moves 50 units a second, the AI asks for 80: the
    // feet move at 50.
    let mut a = Animator::new(project_with_walk_pace(50.0), 0.0);
    assert_eq!(a.pace(), None, "standing");
    stride(&mut a, 6, 80.0);
    assert_eq!(top(&a), WALK);
    let pace = a.pace().expect("a walking actor has a pace");
    assert!((pace - 50.0).abs() < 0.5, "{pace}");
    // The same graph at another pace.
    let mut b = Animator::new(project_with_walk_pace(130.0), 0.0);
    stride(&mut b, 6, 80.0);
    assert!((b.pace().unwrap() - 130.0).abs() < 0.5);
    // Stopped: none again.
    stride(&mut a, 2, 0.0);
    assert_eq!(a.pace(), None);
}

#[test]
fn the_pace_is_how_far_the_root_went_at_the_rate_the_graph_plays_the_clip() {
    // The clip moves 50 units a second as authored; the graph plays it at
    // 1.6 times that, and the feet move at 80 (the wolf's clips are
    // played faster than authored to match the speed asked of them).
    for (rate, want) in [(1.0, 50.0), (1.6, 80.0), (0.5, 25.0)] {
        let mut a = Animator::new(project_with_walk_pace_at(50.0, rate), 0.0);
        stride(&mut a, 20, 80.0);
        let pace = a.pace().expect("a walking actor has a pace");
        assert!((pace - want).abs() < want * 0.03, "rate {rate}: {pace}");
    }
    // Across the loop's wrap it does not jump.
    let mut a = Animator::new(project_with_walk_pace_at(50.0, 1.6), 0.0);
    for i in 0..90 {
        a.update(Vec3::new(i as f32, 0.0, 0.0), 0.0, 80.0, None, DT);
        if i > 10 {
            let pace = a.pace().unwrap();
            assert!((pace - 80.0).abs() < 3.0, "frame {i}: {pace}");
        }
    }
}

#[test]
fn the_pace_counts_a_step_back_or_to_the_side() {
    // Facing +x: the clip's root goes back, or right (+x in the clip's
    // own space), and the actor goes that way.
    for (root, way) in [
        ([0.0, -50.0, 0.0], Vec3::NEG_X),
        ([50.0, 0.0, 0.0], Vec3::NEG_Y),
        ([-50.0, 0.0, 0.0], Vec3::Y),
    ] {
        let mut p = (*project_walking_at(true, 1.0)).clone();
        p.set_motion(
            WALK as usize,
            sky_hkx::animdata::Motion {
                duration: 1.0,
                translations: vec![(1.0, root)],
                rotations: Vec::new(),
            },
        );
        let mut a = Animator::new(Arc::new(p), 0.0);
        for i in 0..90 {
            a.update(way * i as f32, 0.0, 80.0, None, DT);
        }
        let pace = a.pace().expect("a walking actor has a pace");
        assert!((pace - 50.0).abs() < 1.5, "{way:?}: {pace}");
    }
}

#[test]
fn a_graph_without_root_motion_data_leaves_the_actor_to_the_ai() {
    let mut a = Animator::new(project(), 0.0);
    stride(&mut a, 6, 80.0);
    assert_eq!(top(&a), WALK);
    assert_eq!(a.pace(), None);
}

#[test]
fn clips_that_never_move_the_actor_are_trusted_for_a_second_only() {
    // Walking in a clip whose root stays put (the storm atronach glides
    // in its idle): the pace is zero while the walk fades in, then the
    // AI's speed takes over.
    let mut a = Animator::new(project_with_walk_pace(0.0), 0.0);
    let mut paces = Vec::new();
    for i in 0..30 {
        a.update(Vec3::new(i as f32, 0.0, 0.0), 0.0, 80.0, None, DT);
        paces.push(a.pace());
    }
    assert_eq!(paces[3], Some(0.0));
    assert_eq!(paces[29], None, "{paces:?}");
    // It never flickers back.
    let first_none = paces.iter().position(Option::is_none).unwrap();
    assert!(paces[first_none..].iter().all(Option::is_none), "{paces:?}");
    // A clip that does move the root resets the wait.
    let mut b = Animator::new(project_with_walk_pace(60.0), 0.0);
    stride(&mut b, 30, 80.0);
    assert!(b.pace().is_some());
}

#[test]
fn a_pace_is_not_given_during_an_attack_or_furniture() {
    let mut a = Animator::new(project_with_walk_pace(50.0), 0.0);
    stride(&mut a, 6, 80.0);
    assert!(a.pace().is_some());
    // The attack's lunge moves the actor by its own root motion.
    assert!(a.send_event("attackStart"));
    a.update(Vec3::new(7.0, 0.0, 0.0), 0.0, 80.0, None, DT);
    assert_eq!(a.pace(), None);
    // And seated or getting up, none.
    let mut b = Animator::new(project_with_walk_pace(50.0), 0.0);
    stride(&mut b, 6, 80.0);
    b.update(
        Vec3::new(9.0, 0.0, 0.0),
        0.0,
        80.0,
        Some((MarkerUse::Sit, Side::Front, false)),
        DT,
    );
    assert_eq!(b.pace(), None);
}

#[test]
fn the_weapon_speed_variables_start_at_one() {
    // `leftWeaponSpeedMult` starts at 0 in some graphs: the clips bound
    // to it would not move.
    let graph = BehaviorGraph {
        character_properties: Vec::new(),
        name: "Root.hkb".into(),
        root: Some(0),
        variables: vec![
            Variable {
                name: "leftWeaponSpeedMult".into(),
                kind: VariableType::Real,
                initial: 0.0,
            },
            Variable {
                name: "weaponSpeedMult".into(),
                kind: VariableType::Real,
                initial: 0.0,
            },
        ],
        events: Vec::new(),
        nodes: vec![looping("Animations\\male\\Idle.hkx")],
    };
    let character = CharacterData {
        bone_weights: Vec::new(),
        name: "Man".into(),
        rig: "Rig\\skeleton.hkx".into(),
        behavior: "Behaviors\\Root.hkx".into(),
        animations: vec!["Animations\\male\\Idle.hkx".into()],
        scale: 1.0,
    };
    let p = Arc::new(Project::new(
        character,
        vec![("Behaviors\\Root.hkx".into(), graph)],
    ));
    let a = Animator::new(Arc::clone(&p), 0.0);
    assert_eq!(a.variable("leftWeaponSpeedMult"), Some(1.0));
    assert_eq!(a.variable("weaponSpeedMult"), Some(1.0));
    assert_eq!(a.variable("nothing"), None);
}

/// A player graph on the synthetic project, after `seconds` of `speed`
/// units/s along +x, as `f` says otherwise.
fn play(g: &mut PlayerGraph, f: &mut PlayerFrame, speed: f32, seconds: f32) {
    for _ in 0..(seconds / DT).ceil() as usize {
        f.feet.x += speed * DT;
        f.speed = speed;
        g.update(f, DT);
    }
}

/// A player that keeps moving through a jump walks once down, however
/// short the hop: the land state ends in the standing one, which was
/// never told the player moves.
#[test]
fn a_player_walks_on_after_landing() {
    for (name, air) in [("a long jump", 0.8), ("a hop shorter than the fall", DT)] {
        for before in [80.0, 0.0] {
            let mut g = PlayerGraph::new(project());
            let mut f = PlayerFrame {
                grounded: true,
                ..PlayerFrame::default()
            };
            play(&mut g, &mut f, before, 1.0);
            g.act(PlayerAct::Jump);
            f.grounded = false;
            play(&mut g, &mut f, 80.0, air);
            f.grounded = true;
            play(&mut g, &mut f, 80.0, 0.5);
            assert_eq!(
                top(g.animator()),
                WALK,
                "{name} from {before}: {:?}",
                g.states()
            );
            play(&mut g, &mut f, 80.0, 1.0);
            assert_eq!(top(g.animator()), WALK, "{name} from {before}: stays");
            play(&mut g, &mut f, 0.0, 1.0);
            assert_eq!(top(g.animator()), IDLE, "{name} from {before}: stops");
        }
    }
}

/// A graph that goes back to standing under a player that keeps moving
/// (as after an attack or a cast) is told the movement again.
#[test]
fn a_player_on_the_move_walks_on_when_its_graph_goes_back_to_standing() {
    let mut g = PlayerGraph::new(project());
    let mut f = PlayerFrame {
        grounded: true,
        ..PlayerFrame::default()
    };
    play(&mut g, &mut f, 80.0, 1.0);
    assert!(g.send_event("moveStop"));
    play(&mut g, &mut f, 80.0, DT);
    assert_eq!(top(g.animator()), IDLE, "{:?}", g.states());
    play(&mut g, &mut f, 80.0, 1.0);
    assert_eq!(top(g.animator()), WALK, "{:?}", g.states());
    // Standing still it is left alone.
    play(&mut g, &mut f, 0.0, 1.0);
    assert_eq!(top(g.animator()), IDLE, "{:?}", g.states());
}

/// A jump that never left the ground (a low ceiling) still ends.
#[test]
fn a_jump_that_never_left_the_ground_ends() {
    let mut g = PlayerGraph::new(project());
    let mut f = PlayerFrame {
        grounded: true,
        ..PlayerFrame::default()
    };
    play(&mut g, &mut f, 0.0, 1.0);
    g.act(PlayerAct::Jump);
    play(&mut g, &mut f, 0.0, 1.0);
    assert_eq!(top(g.animator()), IDLE, "{:?}", g.states());
}

/// The order of a frame: the player stands up while its movement is
/// taken, and only then is its graph advanced. Asked in between, the graph
/// has not heard of it and is not busy, which used to drop the hold at
/// once; asked after ([`PlayerFurniture::rise`]) it holds the player until
/// the exit clip ends, where the clip has it.
#[test]
fn the_player_is_held_until_its_exit_clip_ends() {
    let marker = Marker::new(Vec3::ZERO, 0.0, MarkerUse::Sit, Side::Front);
    let seat = PlayerSeat {
        seat: Seat {
            furniture: GlobalFormId::new(0, 1),
            marker: 0,
        },
        marker,
        pose: (MarkerUse::Sit, Side::Front, false),
        first_person: false,
    };
    let mut g = PlayerGraph::new(project_with_root_motion());
    let mut on = PlayerFurniture {
        seated: Some(seat),
        ..PlayerFurniture::default()
    };
    let mut f = PlayerFrame {
        grounded: true,
        pose: Some(seat.pose),
        ..PlayerFrame::default()
    };
    play(&mut g, &mut f, 0.0, 3.0);
    assert_eq!(on.rise(Some(&mut g)), None, "seated, not getting up");
    assert_eq!(on.stand_up(false), Some(seat));
    assert!(!g.busy(), "the graph has not heard yet");
    assert!(on.busy(), "held all the same");
    f.pose = None;
    let mut held = Vec::new();
    let end = loop {
        g.update(&f, DT);
        match on.rise(Some(&mut g)).expect("getting up") {
            Rise::Held(at, _) => held.push(at),
            Rise::Up { clip_end, .. } => break clip_end,
        }
        assert!(held.len() < 100, "never up: {:?}", g.states());
    };
    // The one second exit clip, which takes the root 50 forward.
    let seconds = held.len() as f32 * DT;
    assert!((0.9..1.3).contains(&seconds), "held {seconds} s");
    assert!(
        held.windows(2).all(|w| w[1].x >= w[0].x - 1e-3),
        "the player goes with the clip: {held:?}"
    );
    let end = end.expect("the clip has root motion");
    assert!((end - Vec3::new(50.0, 0.0, 0.0)).length() < 1.0, "{end}");
    assert!(!on.busy());
    // Taken again at once: the graph still fades out of the exit, and says
    // that it is not on the furniture yet.
    f.pose = Some(seat.pose);
    g.update(&f, DT);
    assert!(!g.animator().posed() && g.entering(), "{:?}", g.states());
    let waited = (0..100).take_while(|_| {
        g.update(&f, DT);
        g.entering()
    });
    assert!(waited.count() < 70, "never on it: {:?}", g.states());
    assert!(g.animator().posed());
}

/// A load or a door while getting up: the graph does not play the exit
/// where the player now is.
#[test]
fn a_player_moved_off_its_furniture_stands() {
    let mut g = PlayerGraph::new(project_with_root_motion());
    let mut f = PlayerFrame {
        grounded: true,
        pose: Some((MarkerUse::Sit, Side::Front, false)),
        ..PlayerFrame::default()
    };
    play(&mut g, &mut f, 0.0, 3.0);
    f.pose = None;
    play(&mut g, &mut f, 0.0, DT);
    assert!(g.busy());
    g.leave_furniture();
    assert!(!g.busy());
    assert_eq!(g.placement(), None);
    assert_eq!(g.take_landing(), None);
    play(&mut g, &mut f, 80.0, 0.3);
    assert_eq!(top(g.animator()), WALK);
}

/// An enter event only the ragdoll's state takes here: the graph does not
/// hear it from standing, as the human graph does not with a weapon out.
fn deaf_pose() -> PoseEvents {
    PoseEvents {
        enter: "GetUpStart".to_owned(),
        exit: "IdleFurnitureExit".to_owned(),
        quick_exit: None,
        instant: None,
    }
}

#[test]
fn an_insisting_graph_sends_the_enter_until_a_state_takes_it() {
    let pose = Some((MarkerUse::Sit, Side::Front, false));
    let step = |a: &mut Animator, pose| a.update(Vec3::ZERO, 0.0, 0.0, pose, DT);
    // Never taken: there is nothing to get out of.
    let mut a = Animator::new(project(), 0.0);
    a.insist_on_enter();
    a.set_pose_events(Some(deaf_pose()));
    for _ in 0..30 {
        step(&mut a, pose);
    }
    assert!(a.entering());
    step(&mut a, None);
    assert!(!a.busy() && !a.entering(), "{:?}", a.states());
    // Taken once the graph gets to a state that hears it.
    let mut a = Animator::new(project(), 0.0);
    a.insist_on_enter();
    a.set_pose_events(Some(deaf_pose()));
    step(&mut a, pose);
    assert!(a.send_event("RagdollInstant"));
    step(&mut a, pose);
    step(&mut a, pose);
    assert!(!a.entering(), "{:?}", a.states());
}

/// What the data file says may be anything: a placement that is not one
/// does not move the actor.
#[test]
fn root_motion_that_is_no_placement_is_left_out() {
    let pose = Some((MarkerUse::Sit, Side::Front, false));
    for bad in [f32::NAN, f32::INFINITY, 1e30, 1e6] {
        let mut p = (*project()).clone();
        p.set_motion(
            EXIT as usize,
            sky_hkx::animdata::Motion {
                duration: 1.0,
                translations: vec![(1.0, [0.0, bad, 0.0])],
                rotations: Vec::new(),
            },
        );
        let mut a = Animator::new(Arc::new(p), 0.0);
        for _ in 0..90 {
            a.update(Vec3::ZERO, 0.0, 0.0, pose, DT);
        }
        for _ in 0..90 {
            a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
            if let Some((at, yaw)) = a.placement() {
                assert!(
                    at.length() <= MAX_ROOT_OFFSET && yaw.is_finite(),
                    "{bad}: {at} {yaw}"
                );
            }
        }
        if let Some((at, _)) = a.take_landing() {
            assert!(at.length() <= MAX_ROOT_OFFSET, "{bad}: {at}");
        }
    }
}

/// The Tel Mithryn floats move the root about 2,100 units: an exit clip
/// that long is followed all the way.
#[test]
fn a_long_float_is_followed() {
    let pose = Some((MarkerUse::Sit, Side::Front, false));
    let mut p = (*project()).clone();
    p.set_motion(
        EXIT as usize,
        sky_hkx::animdata::Motion {
            duration: 1.0,
            translations: vec![(1.0, [0.0, 0.0, 2100.0])],
            rotations: Vec::new(),
        },
    );
    let mut a = Animator::new(Arc::new(p), 0.0);
    for _ in 0..90 {
        a.update(Vec3::ZERO, 0.0, 0.0, pose, DT);
    }
    for _ in 0..90 {
        a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    let (at, _) = a.take_landing().expect("landed");
    assert!((at.z - 2100.0).abs() < 1.0, "{at}");
}
