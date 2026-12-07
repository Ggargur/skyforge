//! The animator on a small graph shaped like the human one.

use super::*;
use sky_hkx::behavior::{
    BehaviorGraph, CharacterData, Clip, ClipMode, Node, NodeKind, State, StateMachine, Transition,
    Variable, VariableType, transition_flags,
};

const IDLE: u32 = 0;
const WALK: u32 = 1;
const TURN: u32 = 2;
const SIT: u32 = 3;

const EVENTS: [&str; 8] = [
    "moveStart",
    "moveStop",
    "turnLeft",
    "turnRight",
    "turnStop",
    "IdleChairFrontEnter",
    "IdleChairFrontExit",
    "IdleBedLeftEnterStart",
];

fn event(name: &str) -> i32 {
    EVENTS.iter().position(|e| *e == name).unwrap() as i32
}

fn clip(animation: &str) -> Node {
    Node {
        class: "hkbClipGenerator".into(),
        name: animation.into(),
        bindings: Vec::new(),
        kind: NodeKind::Clip(Clip {
            animation: animation.into(),
            mode: ClipMode::Looping,
            playback_speed: 1.0,
            crop_start: 0.0,
            crop_end: 0.0,
            start_time: 0.0,
            enforced_duration: 0.0,
            flags: 0,
            triggers: Vec::new(),
        }),
    }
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
        probability: 1.0,
        enable: true,
    }
}

/// Standing, moving, turning and sitting states with the human graph's
/// events and variables.
fn project() -> Arc<Project> {
    let root = Node {
        class: "hkbStateMachine".into(),
        name: "Root".into(),
        bindings: Vec::new(),
        kind: NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(
                    0,
                    1,
                    vec![on("moveStart", 1), on("turnLeft", 2), on("turnRight", 2)],
                ),
                state(1, 2, vec![on("moveStop", 0)]),
                state(2, 3, vec![on("turnStop", 0), on("moveStart", 1)]),
                state(3, 4, vec![on("IdleChairFrontExit", 0)]),
            ],
            wildcard: vec![on("IdleChairFrontEnter", 3)],
        }),
    };
    let real = |name: &str, initial| Variable {
        name: name.into(),
        kind: VariableType::Real,
        initial,
    };
    let graph = BehaviorGraph {
        name: "Root.hkb".into(),
        root: Some(0),
        variables: vec![
            real("Speed", 0.0),
            real("SpeedSampled", 0.0),
            real("Direction", 0.0),
            real("TurnDelta", 0.0),
            real("i1stPerson", 1.0),
        ],
        events: EVENTS.map(String::from).to_vec(),
        nodes: vec![
            root,
            clip("Animations\\male\\Idle.hkx"),
            clip("Animations\\male\\Walk.hkx"),
            clip("Animations\\male\\Turn.hkx"),
            clip("Animations\\male\\Sit.hkx"),
        ],
    };
    let character = CharacterData {
        name: "Man".into(),
        rig: "Rig\\skeleton.hkx".into(),
        behavior: "Behaviors\\Root.hkx".into(),
        animations: ["Idle", "Walk", "Turn", "Sit"]
            .map(|n| format!("Animations\\male\\{n}.hkx"))
            .to_vec(),
        scale: 1.0,
    };
    let mut p = Project::new(character, vec![("Behaviors\\Root.hkx".into(), graph)]);
    for i in 0..4 {
        p.set_length(i, 1.0);
    }
    Arc::new(p)
}

fn top(a: &Animator) -> u32 {
    a.clips().first().expect("a clip plays").animation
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
    a.update(Vec3::ZERO, 0.0, 0.0, chair, DT);
    assert_eq!(top(&a), SIT);
    // Held: no movement starts while seated, whatever the speed says.
    a.update(Vec3::ZERO, 0.0, 50.0, chair, DT);
    assert_eq!(top(&a), SIT);
    a.update(Vec3::ZERO, 0.0, 0.0, None, DT);
    assert_eq!(top(&a), IDLE);
    // An idle marker has no events.
    assert_eq!(furniture_events(MarkerUse::Stand, Side::Front, false), None);
    assert_eq!(
        furniture_events(MarkerUse::Sleep, Side::Right, true),
        Some(("IdleBedRollRightEnterStart", "IdleBedExitStart"))
    );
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
