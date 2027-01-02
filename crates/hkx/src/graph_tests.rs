//! Behavior files and graph runs on a small synthetic project.

use crate::behavior::{
    BehaviorGraph, Blender, BlenderChild, BoneSwitchChild, CharacterData, Clip, ClipMode,
    ClipTrigger, EventMode, Modifier, ModifierKind, Node, NodeKind, ProjectData, State,
    StateMachine, StateTag, Transition, Variable, VariableBinding, VariableType, blender_flags,
    clip_flags, transition_flags,
};
use crate::graph::{Assignment, ClipSample, Expr, Instance, MAX_CLIPS, Project, bone_weight};
use crate::writer_behavior::{write_behavior, write_character, write_project};

const IDLE: u32 = 0;
const WALK: u32 = 1;
const RUN: u32 = 2;
const RIGHT: u32 = 3;
const SIT_ENTER: u32 = 4;
const SIT_LOOP: u32 = 5;
const SIT_EXIT: u32 = 6;

fn character(sex: &str) -> CharacterData {
    CharacterData {
        name: "Man".into(),
        rig: "Rig\\skeleton.hkx".into(),
        behavior: "Behaviors\\Root.hkx".into(),
        animations: vec![
            format!("Animations\\{sex}\\Idle.hkx"),
            format!("Animations\\{sex}\\Walk.hkx"),
            format!("Animations\\{sex}\\Run.hkx"),
            "Animations\\WalkRight.hkx".into(),
            "Animations\\SitEnter.hkx".into(),
            "Animations\\SitLoop.hkx".into(),
            "Animations\\SitExit.hkx".into(),
        ],
        scale: 1.0,
        bone_weights: Vec::new(),
    }
}

fn node(class: &str, name: &str, kind: NodeKind) -> Node {
    Node {
        class: class.into(),
        name: name.into(),
        bindings: Vec::new(),
        kind,
    }
}

fn bind(member: &str, variable: i32) -> VariableBinding {
    VariableBinding {
        member: member.into(),
        variable,
        bit: -1,
        property: false,
    }
}

fn clip(name: &str, animation: &str, mode: ClipMode, triggers: Vec<ClipTrigger>) -> Node {
    node(
        "hkbClipGenerator",
        name,
        NodeKind::Clip(Clip {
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
    )
}

fn on(event: i32, to_state: i32) -> Transition {
    Transition {
        event,
        to_state,
        to_nested_state: 0,
        priority: 0,
        flags: transition_flags::DISABLE_CONDITION,
        condition: None,
        blend: None,
        self_transition: 0,
    }
}

fn state(id: i32, name: &str, generator: u32, transitions: Vec<Transition>) -> State {
    State {
        id,
        name: name.into(),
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

fn child(generator: u32, weight: f32) -> BlenderChild {
    BlenderChild {
        generator: Some(generator),
        weight,
        world_from_model_weight: 1.0,
        bone_weights: None,
        bindings: Vec::new(),
    }
}

// Events.
const MOVE_START: i32 = 0;
const MOVE_STOP: i32 = 1;
const SIT_ENTER_EV: i32 = 2;
const SIT_IDLE: i32 = 3;
const SIT_EXIT_EV: i32 = 4;
const SIT_DONE: i32 = 5;

/// A root state machine standing (idle), moving (a direction blend of a
/// speed blend of walk and run, and a right walk) and sitting (enter,
/// loop, exit, driven by clip triggers).
fn graph() -> BehaviorGraph {
    let real = |name: &str| Variable {
        name: name.into(),
        kind: VariableType::Real,
        initial: 0.0,
    };
    let mut root = node(
        "hkbStateMachine",
        "Root",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(
                    0,
                    "Stand",
                    1,
                    vec![Transition {
                        flags: 0,
                        condition: Some("Speed > 0 && !bSlow".into()),
                        blend: Some(0.5),
                        ..on(MOVE_START, 1)
                    }],
                ),
                state(1, "Move", 2, vec![on(MOVE_STOP, 0)]),
                state(2, "Sit", 6, vec![on(SIT_DONE, 0)]),
            ],
            wildcard: vec![Transition {
                flags: transition_flags::DISABLE_CONDITION
                    | transition_flags::TO_NESTED_STATE_ID_IS_VALID,
                to_nested_state: 0,
                ..on(SIT_ENTER_EV, 2)
            }],
            self_transition: 0,
            sync_variable: None,
        }),
    );
    root.bindings = vec![];
    let mut wrap = node(
        "BSCyclicBlendTransitionGenerator",
        "DirWrap",
        NodeKind::Wrapper {
            generator: Some(3),
            tag: None,
        },
    );
    wrap.bindings = vec![bind("fBlendParameter", 1)];
    let dir = node(
        "hkbBlenderGenerator",
        "Dir",
        NodeKind::Blender(Blender {
            blend_parameter: 0.0,
            min_cyclic: 0.0,
            max_cyclic: 1.0,
            sync_master: -1,
            flags: blender_flags::SYNC
                | blender_flags::PARAMETRIC_BLEND
                | blender_flags::IS_PARAMETRIC_BLEND_CYCLIC,
            children: vec![child(4, 0.0), child(5, 0.25)],
        }),
    );
    let mut fwd = node(
        "hkbBlenderGenerator",
        "Fwd",
        NodeKind::Blender(Blender {
            blend_parameter: 0.0,
            min_cyclic: 0.0,
            max_cyclic: 1.0,
            sync_master: -1,
            flags: blender_flags::SYNC | blender_flags::PARAMETRIC_BLEND,
            children: vec![child(8, 300.0), child(7, 80.0)],
        }),
    );
    fwd.bindings = vec![bind("blendParameter", 0)];
    let sit = node(
        "hkbStateMachine",
        "SitMachine",
        NodeKind::StateMachine(StateMachine {
            start_state: 1,
            states: vec![
                state(0, "SitEnter", 9, vec![on(SIT_IDLE, 1)]),
                state(1, "SitLoop", 10, vec![on(SIT_EXIT_EV, 2)]),
                state(2, "SitExit", 11, vec![]),
            ],
            wildcard: vec![],
            self_transition: 0,
            sync_variable: None,
        }),
    );
    let end = |event| ClipTrigger {
        local_time: 0.0,
        event,
        relative_to_end: true,
    };
    BehaviorGraph {
        character_properties: Vec::new(),
        name: "Root.hkb".into(),
        root: Some(0),
        variables: vec![
            real("Speed"),
            real("Direction"),
            Variable {
                name: "bSlow".into(),
                kind: VariableType::Bool,
                initial: 0.0,
            },
        ],
        events: [
            "moveStart",
            "moveStop",
            "sitEnter",
            "sitIdle",
            "sitExit",
            "sitDone",
        ]
        .map(String::from)
        .to_vec(),
        nodes: vec![
            root,
            clip(
                "Idle",
                "Animations\\male\\Idle.hkx",
                ClipMode::Looping,
                vec![],
            ),
            wrap,
            dir,
            fwd,
            clip(
                "Right",
                "Animations\\WalkRight.hkx",
                ClipMode::Looping,
                vec![],
            ),
            sit,
            clip(
                "Walk",
                "Animations\\male\\Walk.hkx",
                ClipMode::Looping,
                vec![],
            ),
            clip(
                "Run",
                "Animations\\male\\Run.hkx",
                ClipMode::Looping,
                vec![],
            ),
            clip(
                "SitEnter",
                "Animations\\SitEnter.hkx",
                ClipMode::SinglePlay,
                vec![end(SIT_IDLE)],
            ),
            clip(
                "SitLoop",
                "Animations\\SitLoop.hkx",
                ClipMode::Looping,
                vec![],
            ),
            clip(
                "SitExit",
                "Animations\\SitExit.hkx",
                ClipMode::SinglePlay,
                vec![end(SIT_DONE)],
            ),
        ],
    }
}

fn project(sex: &str) -> Project {
    let mut p = Project::new(
        character(sex),
        vec![("Behaviors\\Root.hkx".into(), graph())],
    );
    for (i, l) in [4.0, 1.0, 0.5, 1.0, 2.0, 3.0, 1.0].into_iter().enumerate() {
        p.set_length(i, l);
    }
    p
}

fn weight(clips: &[ClipSample], animation: u32) -> f32 {
    clips
        .iter()
        .filter(|c| c.animation == animation)
        .map(|c| c.weight)
        .sum()
}

fn time(clips: &[ClipSample], animation: u32) -> f32 {
    clips
        .iter()
        .find(|c| c.animation == animation)
        .unwrap()
        .time
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn behavior_files_round_trip() {
    let g = graph();
    let once = BehaviorGraph::parse(&write_behavior(&g)).unwrap();
    assert_eq!(once.name, g.name);
    assert_eq!(once.variables, g.variables);
    assert_eq!(once.events, g.events);
    assert_eq!(once.nodes.len(), g.nodes.len());
    // Nodes are numbered as found; the same graph reads the same again.
    let twice = BehaviorGraph::parse(&write_behavior(&once)).unwrap();
    assert_eq!(twice, once);
    let root = once.node(once.root.unwrap()).unwrap();
    let NodeKind::StateMachine(sm) = &root.kind else {
        panic!("root {root:?}");
    };
    assert_eq!(sm.states.len(), 3);
    let t = &sm.states[0].transitions[0];
    assert_eq!(
        (t.event, t.to_state, t.blend, t.condition.as_deref()),
        (0, 1, Some(0.5), Some("Speed > 0 && !bSlow"))
    );
    assert_eq!(
        sm.wildcard[0].flags & transition_flags::TO_NESTED_STATE_ID_IS_VALID,
        0x2000
    );
    let fwd = once.node(once.find("fwd").unwrap()).unwrap();
    assert_eq!(fwd.binding("blendParameter").unwrap().variable, 0);
    let NodeKind::Blender(b) = &fwd.kind else {
        panic!()
    };
    assert_eq!((b.flags, b.children[1].weight), (0x11, 80.0));
    let enter = once.node(once.find("SitEnter").unwrap()).unwrap();
    let NodeKind::Clip(c) = &enter.kind else {
        panic!()
    };
    assert_eq!(
        (c.mode, c.triggers[0].event, c.triggers[0].relative_to_end),
        (ClipMode::SinglePlay, 3, true)
    );
    assert_eq!(once.variable("SPEED"), Some(0));
    assert_eq!(once.event("sitdone"), Some(5));
}

#[test]
fn project_and_character_files_round_trip() {
    let p = ProjectData {
        characters: vec!["Characters\\Man.hkx".into()],
    };
    assert_eq!(ProjectData::parse(&write_project(&p)).unwrap(), p);
    let c = character("male");
    assert_eq!(CharacterData::parse(&write_character(&c)).unwrap(), c);
}

#[test]
fn hostile_behavior_files_fail_cleanly() {
    let bytes = write_behavior(&graph());
    for n in [0, 10, 64, bytes.len() / 2] {
        let _ = BehaviorGraph::parse(&bytes[..n]);
    }
    // Flipping bytes of the data never panics.
    for at in (200..bytes.len()).step_by(7) {
        let mut b = bytes.clone();
        b[at] ^= 0xA5;
        let _ = BehaviorGraph::parse(&b);
    }
    assert!(CharacterData::parse(&bytes).is_err());
}

#[test]
fn the_start_state_plays_its_clip_and_time_advances() {
    let p = project("male");
    let mut a = Instance::new(&p);
    let c = a.update(&p, 0.0).to_vec();
    assert_eq!(c.len(), 1);
    assert_eq!((c[0].animation, c[0].time, c[0].weight), (IDLE, 0.0, 1.0));
    a.update(&p, 1.5);
    assert!(approx(time(a.clips(), IDLE), 1.5));
    // Looping: 4 s idle.
    a.update(&p, 3.0);
    assert!(approx(time(a.clips(), IDLE), 0.5));
    assert_eq!(a.active_states(&p), ["Stand"]);
}

#[test]
fn a_condition_gates_an_event_and_the_blend_fades_in() {
    let p = project("male");
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    // Speed 0: the condition fails.
    assert!(a.send_named(&p, "moveStart"));
    a.update(&p, 0.1);
    assert_eq!(a.active_states(&p), ["Stand"]);
    a.set_named(&p, "Speed", 80.0);
    a.set_named(&p, "bSlow", 1.0);
    a.send_named(&p, "MOVESTART");
    a.update(&p, 0.1);
    assert_eq!(a.active_states(&p), ["Stand"]);
    a.set_named(&p, "bSlow", 0.0);
    a.send_named(&p, "moveStart");
    let c = a.update(&p, 0.1).to_vec();
    assert_eq!(a.active_states(&p), ["Move"]);
    // Fading over 0.5 s: the idle is still all there on the first update.
    assert!(approx(weight(&c, IDLE), 1.0), "{c:?}");
    assert!(a.fading());
    a.update(&p, 0.25);
    assert!(approx(weight(a.clips(), IDLE), 0.5), "{:?}", a.clips());
    assert!(approx(weight(a.clips(), WALK), 0.5));
    assert!(a.fading());
    a.update(&p, 0.25);
    assert!(approx(weight(a.clips(), WALK), 1.0));
    a.update(&p, 0.1);
    assert!(!a.fading());
    assert!(!a.send_named(&p, "noSuchEvent"));
}

#[test]
fn speed_and_direction_pick_and_synchronise_the_clips() {
    let p = project("male");
    let mut a = Instance::new(&p);
    a.set_named(&p, "Speed", 190.0);
    a.update(&p, 0.0);
    a.send_named(&p, "moveStart");
    a.update(&p, 0.0);
    a.update(&p, 1.0);
    // Half way from 80 to 300: half walk, half run.
    let c = a.clips().to_vec();
    assert!(
        approx(weight(&c, WALK), 0.5) && approx(weight(&c, RUN), 0.5),
        "{c:?}"
    );
    // Synchronised: both at the same phase of their cycles (walk 1 s,
    // run 0.5 s; the blend's rate is their mean, 1.5 cycles a second).
    let before = time(&c, WALK);
    assert!(approx(before, time(&c, RUN) * 2.0));
    a.update(&p, 1.0 / 3.0);
    let after = time(a.clips(), WALK);
    assert!(
        approx((after - before).rem_euclid(1.0), 0.5),
        "{before} {after}"
    );
    assert!(approx(after, time(a.clips(), RUN) * 2.0));
    // Below the slowest child: all walk; above the fastest: all run.
    a.set_named(&p, "Speed", 10.0);
    a.update(&p, 0.1);
    assert!(approx(weight(a.clips(), WALK), 1.0));
    a.set_named(&p, "Speed", 900.0);
    a.update(&p, 0.1);
    assert!(approx(weight(a.clips(), RUN), 1.0));
    // Direction: an eighth of a turn is half way to the right walk...
    a.set_named(&p, "Speed", 80.0);
    a.set_named(&p, "Direction", 0.125);
    a.update(&p, 0.1);
    assert!(approx(weight(a.clips(), RIGHT), 0.5) && approx(weight(a.clips(), WALK), 0.5));
    // ...and the blend wraps from the right walk (0.25) back to forward
    // (0 = 1): at 0.9 forward has (0.9 - 0.25) / 0.75 of it.
    a.set_named(&p, "Direction", 0.9);
    a.update(&p, 0.1);
    assert!(
        approx(weight(a.clips(), WALK), 0.65 / 0.75),
        "{:?}",
        a.clips()
    );
}

#[test]
fn clip_triggers_drive_a_furniture_sequence() {
    let p = project("male");
    let mut a = Instance::new(&p);
    a.update(&p, 0.5);
    a.send_named(&p, "sitEnter");
    a.update(&p, 0.0);
    // The wildcard asked for the nested enter state (not the start state).
    assert_eq!(a.active_states(&p), ["Sit", "SitEnter"]);
    assert_eq!(a.clips()[0].animation, SIT_ENTER);
    a.update(&p, 1.0);
    assert!(approx(time(a.clips(), SIT_ENTER), 1.0));
    // The enter clip (2 s) ends and holds; its trigger moves on next
    // update.
    a.update(&p, 1.5);
    assert!(approx(time(a.clips(), SIT_ENTER), 2.0));
    a.update(&p, 0.1);
    assert_eq!(a.active_states(&p), ["Sit", "SitLoop"]);
    assert_eq!(a.clips()[0].animation, SIT_LOOP);
    for _ in 0..10 {
        a.update(&p, 1.0);
        assert_eq!(a.active_states(&p), ["Sit", "SitLoop"]);
    }
    a.send_named(&p, "sitExit");
    a.update(&p, 0.5);
    assert_eq!(a.clips()[0].animation, SIT_EXIT);
    a.update(&p, 0.6);
    a.update(&p, 0.1);
    assert_eq!(a.active_states(&p), ["Stand"]);
    assert_eq!(a.clips()[0].animation, IDLE);
    // Entered again later, the idle starts over.
    assert!(approx(time(a.clips(), IDLE), 0.1));
}

#[test]
fn female_characters_play_their_own_animations() {
    let p = project("female");
    assert_eq!(p.animation("animations\\MALE\\idle.hkx"), Some(IDLE));
    let mut a = Instance::new(&p);
    let c = a.update(&p, 0.0);
    assert_eq!(c[0].animation, IDLE);
    assert_eq!(
        p.character.animations[IDLE as usize],
        "Animations\\female\\Idle.hkx"
    );
}

#[test]
fn expressions_parse_and_evaluate() {
    let var = |s: &str| match s {
        "a" => Some(0),
        "b" => Some(1),
        _ => None,
    };
    let vars = [2.0, 0.0];
    let eval = |s: &str| Expr::parse(s, &var).map(|e| e.eval(&vars));
    assert_eq!(eval("a == 2"), Some(1.0));
    assert_eq!(eval("a = 2"), Some(1.0));
    assert_eq!(eval("!b && (a >= 2)"), Some(1.0));
    assert_eq!(eval("( b ) || a < 1"), Some(0.0));
    assert_eq!(eval("a * 3 - 1 > 4.5"), Some(1.0));
    assert_eq!(eval("-a + 2"), Some(0.0));
    assert_eq!(eval("unknown == 0"), Some(1.0));
    assert_eq!(eval("TRUE && a != 1"), Some(1.0));
    for bad in ["", "a ==", "(a", "a b", "a # 2", "1..2"] {
        assert_eq!(eval(bad), None, "{bad}");
    }
}

#[test]
fn a_bad_condition_never_holds() {
    let mut g = graph();
    if let NodeKind::StateMachine(sm) = &mut g.nodes[0].kind {
        sm.states[0].transitions[0].condition = Some("Speed >".into());
    }
    let p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
    assert_eq!(p.bad_conditions, 1);
    let mut a = Instance::new(&p);
    a.set_named(&p, "Speed", 80.0);
    a.update(&p, 0.1);
    a.send_named(&p, "moveStart");
    a.update(&p, 0.1);
    assert_eq!(a.active_states(&p), ["Stand"]);
}

#[test]
fn references_play_the_other_graphs_root() {
    let mut top = graph();
    // The root's stand state plays a reference to a second graph whose
    // root is the run clip.
    top.nodes.push(node(
        "hkbBehaviorReferenceGenerator",
        "Ref",
        NodeKind::Reference {
            behavior: "Behaviors\\Other.HKX".into(),
        },
    ));
    let r = (top.nodes.len() - 1) as u32;
    if let NodeKind::StateMachine(sm) = &mut top.nodes[0].kind {
        sm.states[0].generator = Some(r);
    }
    let other = BehaviorGraph {
        name: "Other".into(),
        root: Some(0),
        variables: vec![],
        events: vec![],
        character_properties: vec![],
        nodes: vec![clip(
            "Run",
            "Animations\\male\\Run.hkx",
            ClipMode::Looping,
            vec![],
        )],
    };
    let p = Project::new(
        character("male"),
        vec![
            ("Behaviors\\Root.hkx".into(), top),
            ("behaviors/other.hkx".into(), other),
        ],
    );
    let mut a = Instance::new(&p);
    assert_eq!(a.update(&p, 0.0)[0].animation, RUN);
}

#[test]
fn an_additive_clip_takes_no_share_of_the_poses_weight() {
    use std::collections::HashMap;
    // The body build's blender: the idle, and over it a clip with no
    // root motion whose file says it is additive.
    let mut over = child(2, 1.0);
    over.world_from_model_weight = 0.0;
    let g = BehaviorGraph {
        name: "Root.hkb".into(),
        root: Some(0),
        variables: Vec::new(),
        events: Vec::new(),
        character_properties: Vec::new(),
        nodes: vec![
            sync_blender(vec![child(1, 1.0), over]),
            clip(
                "Idle",
                "Animations\\male\\Idle.hkx",
                ClipMode::Looping,
                Vec::new(),
            ),
            clip(
                "Body",
                "Animations\\SitLoop.hkx",
                ClipMode::Looping,
                Vec::new(),
            ),
        ],
    };
    let dir = "meshes/actors/man/";
    let additive = crate::writer::write_animations(
        &[],
        &[],
        &[crate::Binding {
            blend_hint: 1,
            ..crate::Binding::default()
        }],
    );
    let files: HashMap<String, Vec<u8>> = HashMap::from([
        (
            format!("{dir}man.hkx"),
            write_project(&ProjectData {
                characters: vec!["Characters\\Man.hkx".into()],
            }),
        ),
        (
            format!("{dir}characters/man.hkx"),
            write_character(&character("male")),
        ),
        (format!("{dir}behaviors/root.hkx"), write_behavior(&g)),
        (format!("{dir}animations/sitloop.hkx"), additive),
    ]);
    let read = |p: &str| files.get(p).cloned();
    let p = Project::load("meshes/actors/man/man.hkx", &read).unwrap();
    assert!(p.is_additive(SIT_LOOP));
    assert!(!p.is_additive(IDLE));
    let mut a = Instance::new(&p);
    let clips = a.update(&p, 0.1).to_vec();
    // The pose first, with all of the weight; the deltas after it, applied
    // at the weight the graph gave them.
    assert_eq!(clips[0].animation, IDLE);
    assert!(approx(weight(&clips, IDLE), 1.0), "{clips:?}");
    let body = clips.iter().find(|c| c.animation == SIT_LOOP).unwrap();
    assert!(approx(body.raw_weight, 1.0), "{clips:?}");
}

#[test]
fn a_project_loads_from_its_files() {
    use std::collections::HashMap;
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    let dir = "meshes/actors/man/";
    files.insert(
        format!("{dir}man.hkx"),
        write_project(&ProjectData {
            characters: vec!["Characters\\Man.hkx".into()],
        }),
    );
    files.insert(
        format!("{dir}characters/man.hkx"),
        write_character(&character("male")),
    );
    files.insert(format!("{dir}behaviors/root.hkx"), write_behavior(&graph()));
    files.insert(
        "meshes/animationdata/man.txt".into(),
        b"1\n1\nBehaviors\\Root.hkx\n1\nWalk\n3\n1\n0\n0\n0\n\nIdle\n4\n1\n0\n0\n1\nsitEnter:0.5\n"
            .to_vec(),
    );
    files.insert(
        "meshes/animationdata/boundanims/anims_man.txt".into(),
        b"3\n1.25\n1\n1.25 0 100 0\n1\n1.25 0 0 0 1\n\n4\n6\n1\n6 0 0 0\n1\n6 0 0 0 1\n".to_vec(),
    );
    let read = |p: &str| files.get(p).cloned();
    let p = Project::load("Meshes\\Actors\\Man\\MAN.hkx", &read).unwrap();
    // Shared: a second load while the first is held is the same project.
    let a = Project::load_shared("meshes/actors/man/man.hkx", &read).unwrap();
    let b = Project::load_shared("Meshes\\Actors\\Man\\MAN.hkx", &read).unwrap();
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    assert_eq!(a.graphs.len(), p.graphs.len());
    assert_eq!(p.graphs.len(), 1);
    assert_eq!(p.rig_path(), "meshes/actors/man/rig/skeleton.hkx");
    assert_eq!(
        p.animation_path(WALK).unwrap(),
        "meshes/actors/man/animations/male/walk.hkx"
    );
    assert_eq!(
        (p.length(WALK), p.length(IDLE), p.length(RUN)),
        (1.25, 6.0, 0.0)
    );
    assert!((p.motion(WALK).unwrap().speed() - 80.0).abs() < 1e-3);
    assert!(p.motion(RUN).is_none());
    // The idle's animation data trigger (an annotation) sends its event.
    let mut a = Instance::new(&p);
    a.update(&p, 0.4);
    a.update(&p, 0.2);
    a.update(&p, 0.0);
    assert_eq!(a.active_states(&p), ["Sit", "SitEnter"]);
    // A clip listed with no motion block is as long as its file, and a
    // block goes before the file.
    let seconds = |duration| {
        let still = crate::writer::EncodedAnimation::Interleaved {
            duration,
            tracks: 1,
            transforms: vec![crate::QsTransform::IDENTITY],
        };
        crate::writer::write_animations(&[], &[still], &[])
    };
    files.insert(format!("{dir}animations/male/idle.hkx"), seconds(6.5));
    files.insert(format!("{dir}animations/male/walk.hkx"), seconds(9.0));
    files.insert(
        "meshes/animationdata/boundanims/anims_man.txt".into(),
        b"3\n1.25\n1\n1.25 0 100 0\n1\n1.25 0 0 0 1\n".to_vec(),
    );
    let read = |p: &str| files.get(p).cloned();
    let p = Project::load("meshes/actors/man/man.hkx", &read).unwrap();
    assert_eq!((p.length(WALK), p.length(IDLE)), (1.25, 6.5));
    assert!(p.motion(IDLE).is_none());
    // Without animation data the lengths stay unknown.
    files.remove("meshes/animationdata/man.txt");
    let read = |p: &str| files.get(p).cloned();
    let p = Project::load("meshes/actors/man/man.hkx", &read).unwrap();
    assert_eq!(p.length(WALK), 0.0);
    assert!(Project::load("meshes/actors/nobody.hkx", &read).is_err());
}

/// A one-graph project of `nodes` (node 0 the root).
fn bare(nodes: Vec<Node>, variables: Vec<Variable>, events: Vec<String>) -> Project {
    let g = BehaviorGraph {
        name: "Root.hkb".into(),
        root: Some(0),
        variables,
        events,
        nodes,
        ..BehaviorGraph::default()
    };
    let mut p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
    for i in 0..7 {
        p.set_length(i, 1.0);
    }
    p
}

fn sync_blender(children: Vec<BlenderChild>) -> Node {
    node(
        "hkbBlenderGenerator",
        "Loop",
        NodeKind::Blender(Blender {
            blend_parameter: 0.0,
            min_cyclic: 0.0,
            max_cyclic: 1.0,
            sync_master: -1,
            flags: blender_flags::SYNC,
            children,
        }),
    )
}

#[test]
fn a_blender_cycle_through_itself_costs_a_bounded_update() {
    // A synchronised blender whose children are itself (and a clip):
    // measuring its cycle must not recurse k^depth times.
    let children = (0..6)
        .map(|_| child(0, 1.0))
        .chain([child(1, 1.0)])
        .collect();
    let p = bare(
        vec![
            sync_blender(children),
            clip(
                "Idle",
                "Animations\\male\\Idle.hkx",
                ClipMode::Looping,
                vec![],
            ),
        ],
        Vec::new(),
        Vec::new(),
    );
    let mut a = Instance::new(&p);
    let t = cpu_time::ThreadTime::now();
    for _ in 0..10 {
        a.update(&p, 0.1);
    }
    assert!(
        t.elapsed() < std::time::Duration::from_secs(2),
        "{:?}",
        t.elapsed()
    );
}

#[test]
fn a_clip_reached_twice_in_an_update_advances_once() {
    // A non-synchronised blender with the same clip twice.
    let p = bare(
        vec![
            node(
                "hkbBlenderGenerator",
                "Twice",
                NodeKind::Blender(Blender {
                    blend_parameter: 0.0,
                    min_cyclic: 0.0,
                    max_cyclic: 1.0,
                    sync_master: -1,
                    flags: 0,
                    children: vec![child(1, 1.0), child(1, 1.0)],
                }),
            ),
            clip(
                "Idle",
                "Animations\\male\\Idle.hkx",
                ClipMode::Looping,
                vec![],
            ),
        ],
        Vec::new(),
        Vec::new(),
    );
    let mut a = Instance::new(&p);
    a.update(&p, 0.0);
    a.update(&p, 0.25);
    assert!(approx(time(a.clips(), IDLE), 0.25), "{:?}", a.clips());
    assert!(approx(weight(a.clips(), IDLE), 1.0));
}

#[test]
fn a_mirrored_clip_and_its_plain_one_are_two_samples() {
    let plain = || {
        clip(
            "Idle",
            "Animations\\male\\Idle.hkx",
            ClipMode::Looping,
            vec![],
        )
    };
    let mut mirrored = plain();
    let NodeKind::Clip(c) = &mut mirrored.kind else {
        unreachable!("a clip");
    };
    c.flags |= clip_flags::MIRROR;
    let p = bare(
        vec![
            node(
                "hkbBlenderGenerator",
                "Sides",
                NodeKind::Blender(Blender {
                    blend_parameter: 0.0,
                    min_cyclic: 0.0,
                    max_cyclic: 1.0,
                    sync_master: -1,
                    flags: 0,
                    children: vec![child(1, 1.0), child(2, 1.0)],
                }),
            ),
            plain(),
            mirrored,
        ],
        Vec::new(),
        Vec::new(),
    );
    let mut a = Instance::new(&p);
    a.update(&p, 0.25);
    let sides: Vec<bool> = a.clips().iter().map(|c| c.mirrored).collect();
    assert_eq!(sides, [false, true], "{:?}", a.clips());
}

#[test]
fn triggers_of_a_synchronised_loop_fire_when_it_wraps() {
    // A synchronised blender over a 1 s loop with a trigger at 0.9 s that
    // moves the root machine on.
    let walk = clip(
        "Walk",
        "Animations\\male\\Walk.hkx",
        ClipMode::Looping,
        vec![ClipTrigger {
            local_time: 0.9,
            event: 0,
            relative_to_end: false,
        }],
    );
    let root = node(
        "hkbStateMachine",
        "Root",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(0, "Walk", 1, vec![on(0, 1)]),
                state(1, "Idle", 3, vec![]),
            ],
            wildcard: vec![],
            self_transition: 0,
            sync_variable: None,
        }),
    );
    let p = bare(
        vec![
            root,
            sync_blender(vec![child(2, 1.0)]),
            walk,
            clip(
                "Idle",
                "Animations\\male\\Idle.hkx",
                ClipMode::Looping,
                vec![],
            ),
        ],
        Vec::new(),
        vec!["step".into()],
    );
    let mut a = Instance::new(&p);
    // Short of the trigger, then over it into the next lap (0.5 to 0.2).
    a.update(&p, 0.0);
    a.update(&p, 0.5);
    a.update(&p, 0.0);
    assert_eq!(a.active_states(&p), ["Walk"]);
    a.update(&p, 0.7);
    a.update(&p, 0.0);
    assert_eq!(a.active_states(&p), ["Idle"], "{:?}", a.clips());
}

#[test]
fn a_synchronised_single_play_clip_holds_its_end_and_fires_end_triggers() {
    // The human attacks: a single-play clip in a synchronised (direction)
    // blender, with "attackStop" just before its end. Updates that step
    // over the end must not wrap the clip into a second swing.
    let swing = clip(
        "Swing",
        "Animations\\male\\Walk.hkx",
        ClipMode::SinglePlay,
        vec![ClipTrigger {
            local_time: -0.013,
            event: 0,
            relative_to_end: true,
        }],
    );
    let root = node(
        "hkbStateMachine",
        "Root",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(0, "Swing", 1, vec![on(0, 1)]),
                state(1, "Idle", 3, vec![]),
            ],
            wildcard: vec![],
            self_transition: 0,
            sync_variable: None,
        }),
    );
    let p = bare(
        vec![
            root,
            sync_blender(vec![child(2, 1.0)]),
            swing,
            clip(
                "Idle",
                "Animations\\male\\Idle.hkx",
                ClipMode::Looping,
                vec![],
            ),
        ],
        Vec::new(),
        vec!["attackStop".into()],
    );
    let mut a = Instance::new(&p);
    a.update(&p, 0.0);
    for _ in 0..19 {
        a.update(&p, 0.05);
    }
    // 0.95 s in: still swinging.
    assert_eq!(a.active_states(&p), ["Swing"]);
    assert!(time(a.clips(), WALK) > 0.9, "{:?}", a.clips());
    // 1.03 s: over the end (no update landed in the last 13 ms).
    a.update(&p, 0.08);
    assert!(approx(time(a.clips(), WALK), 1.0), "{:?}", a.clips());
    a.update(&p, 0.0);
    assert_eq!(a.active_states(&p), ["Idle"], "{:?}", a.clips());
}

#[test]
fn a_single_play_clip_behind_a_selector_holds_its_end_too() {
    // The unequip: a state machine (standing or sneaking) of a selector
    // (by weapon type) of single-play clips, in a synchronised blender;
    // "Unequip_Out" at the clip's end.
    let unequip = clip(
        "Unequip",
        "Animations\\male\\Walk.hkx",
        ClipMode::SinglePlay,
        vec![ClipTrigger {
            local_time: 0.0,
            event: 0,
            relative_to_end: true,
        }],
    );
    let root = node(
        "hkbStateMachine",
        "Root",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(0, "Unequip", 1, vec![on(0, 1)]),
                state(1, "Idle", 5, vec![]),
            ],
            wildcard: vec![],
            self_transition: 0,
            sync_variable: None,
        }),
    );
    let standing = node(
        "hkbStateMachine",
        "Standing",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![state(0, "Standing", 3, vec![])],
            wildcard: vec![],
            self_transition: 0,
            sync_variable: None,
        }),
    );
    let selector = node(
        "hkbManualSelectorGenerator",
        "Pick",
        NodeKind::Selector {
            generators: vec![Some(4), Some(4)],
            selected: 0,
        },
    );
    let p = bare(
        vec![
            root,
            sync_blender(vec![child(2, 1.0)]),
            standing,
            selector,
            unequip,
            clip(
                "Idle",
                "Animations\\male\\Idle.hkx",
                ClipMode::Looping,
                vec![],
            ),
        ],
        Vec::new(),
        vec!["Unequip_Out".into()],
    );
    let mut a = Instance::new(&p);
    a.update(&p, 0.0);
    for _ in 0..21 {
        a.update(&p, 0.05);
    }
    a.update(&p, 0.0);
    assert_eq!(a.active_states(&p), ["Idle"], "{:?}", a.clips());
}

#[test]
fn variable_and_event_ids_never_wrap() {
    let variables: Vec<Variable> = (0..70_000)
        .map(|i| Variable {
            name: format!("v{i}"),
            kind: VariableType::Real,
            initial: 0.0,
        })
        .collect();
    let events: Vec<String> = (0..70_000).map(|i| format!("e{i}")).collect();
    let p = bare(
        vec![clip(
            "Idle",
            "Animations\\male\\Idle.hkx",
            ClipMode::Looping,
            vec![],
        )],
        variables,
        events,
    );
    assert!(p.variables.len() < 65_536 && p.events.len() < 65_536);
    // Past the limit, names are not found rather than aliasing others.
    assert_eq!(p.variable("v0"), Some(0));
    assert_eq!(p.variable("v69999"), None);
    assert_eq!(p.event("e69999"), None);
    let mut a = Instance::new(&p);
    a.set_named(&p, "v69999", 5.0);
    assert_eq!(a.get(0), 0.0);
}

#[test]
fn a_fade_into_a_nested_state_takes_it() {
    // The wildcard into the sitting machine fades in over half a second:
    // its nested enter state is taken all the same, and events reach the
    // machine faded to.
    let mut g = graph();
    if let NodeKind::StateMachine(sm) = &mut g.nodes[0].kind {
        sm.wildcard[0].blend = Some(0.5);
    }
    let mut p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
    for (i, l) in [4.0, 1.0, 0.5, 1.0, 2.0, 3.0, 1.0].into_iter().enumerate() {
        p.set_length(i, l);
    }
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    a.send_named(&p, "sitEnter");
    a.update(&p, 0.1);
    a.update(&p, 0.1);
    assert_eq!(a.active_states(&p), ["Sit", "SitEnter"]);
    a.send_named(&p, "sitIdle");
    a.update(&p, 0.1);
    assert!(a.taken().contains(&p.event("sitIdle").unwrap()));
    assert_eq!(a.active_states(&p), ["Sit", "SitLoop"]);
    // An event no state takes is not taken.
    a.send_named(&p, "moveStop");
    a.update(&p, 0.1);
    assert!(a.taken().is_empty());
}

/// A graph standing idle with a wildcard on `pa_Kill` into a state that
/// plays a paired clip (third and first person, behind a wrapper and a
/// selector) whose triggers say when the victim dies. The victim's side
/// is a second clip of the same file elsewhere in the graph (vanilla's
/// `PairedNPC_...` beside `Paired_...`): its triggers count too.
#[test]
fn a_paired_event_names_its_paired_clip_and_triggers() {
    let paired = "..\\SharedKillMoves\\Human&Wolf\\Paired_Kill.hkx";
    let first = "_1stPerson\\Animations\\Paired_Kill.hkx";
    let mut character = character("male");
    character.animations.push(first.into());
    character.animations.push(paired.into());
    let at = |t: f32, event: i32| ClipTrigger {
        local_time: t,
        event,
        relative_to_end: false,
    };
    let mut machine = StateMachine {
        start_state: 0,
        states: vec![
            state(0, "Idle", 1, Vec::new()),
            state(1, "Kill", 2, Vec::new()),
        ],
        wildcard: vec![on(0, 1)],
        self_transition: 0,
        sync_variable: None,
    };
    machine.wildcard[0].flags |= transition_flags::IS_GLOBAL_WILDCARD;
    let g = BehaviorGraph {
        character_properties: Vec::new(),
        name: "Root".into(),
        root: Some(0),
        variables: Vec::new(),
        events: vec![
            "pa_Kill".into(),
            "2_KillActor".into(),
            "PairEnd".into(),
            "2_Decapitate".into(),
        ],
        nodes: vec![
            node("hkbStateMachine", "Root", NodeKind::StateMachine(machine)),
            clip(
                "Idle",
                "Animations\\male\\Idle.hkx",
                ClipMode::Looping,
                Vec::new(),
            ),
            node(
                "BSSynchronizedClipGenerator",
                "Sync",
                NodeKind::Wrapper {
                    generator: Some(3),
                    tag: None,
                },
            ),
            node(
                "hkbManualSelectorGenerator",
                "Sel",
                NodeKind::Selector {
                    generators: vec![Some(4), Some(5)],
                    selected: 0,
                },
            ),
            clip("KillFirst", first, ClipMode::SinglePlay, Vec::new()),
            clip(
                "Kill",
                paired,
                ClipMode::SinglePlay,
                vec![at(2.5, 2), at(1.25, 1)],
            ),
            // The victim's side: no state leads here by `pa_Kill`.
            clip(
                "KillVictim",
                paired,
                ClipMode::SinglePlay,
                vec![at(0.75, 3)],
            ),
        ],
    };
    let p = Project::new(character, vec![("Behaviors\\Root.hkx".into(), g)]);
    let kill = p.animation(paired).unwrap();
    assert_eq!(
        p.paired_clips("PA_KILL"),
        vec![kill, p.animation(first).unwrap()]
    );
    let c = p.paired("pa_Kill").unwrap();
    assert_eq!(c.animation, kill);
    assert_eq!(c.trigger("2_killactor"), Some(1.25));
    assert_eq!(c.trigger("PairEnd"), Some(2.5));
    assert_eq!(c.trigger("2_Decapitate"), Some(0.75));
    assert!(p.paired("pa_None").is_none());
    // The shared folder is a step up from the character's.
    let mut p = p;
    p.folder = "meshes/actors/character/".into();
    assert_eq!(
        p.animation_path(kill).unwrap(),
        "meshes/actors/sharedkillmoves/human&wolf/paired_kill.hkx"
    );
}

fn layer(generator: u32, bones: Vec<f32>) -> BlenderChild {
    BlenderChild {
        bone_weights: Some(bones),
        ..child(generator, 1.0)
    }
}

fn plain_blender(name: &str, children: Vec<BlenderChild>) -> Node {
    node(
        "hkbBlenderGenerator",
        name,
        NodeKind::Blender(Blender {
            blend_parameter: 0.0,
            min_cyclic: 0.0,
            max_cyclic: 1.0,
            sync_master: -1,
            flags: 0,
            children,
        }),
    )
}

/// A creature's idle: a body clip and a head clip, each over its own
/// bones (`boneWeights`), both play, each with its bone weights; a layer
/// nested in a layer plays with the product of both.
#[test]
fn bone_weighted_layers_play_together_with_their_bones() {
    let idle = clip(
        "Body",
        "Animations\\male\\Idle.hkx",
        ClipMode::Looping,
        vec![],
    );
    let walk = clip(
        "Head",
        "Animations\\male\\Walk.hkx",
        ClipMode::Looping,
        vec![],
    );
    let run = clip(
        "Tail",
        "Animations\\male\\Run.hkx",
        ClipMode::Looping,
        vec![],
    );
    let p = bare(
        vec![
            plain_blender(
                "Idle",
                vec![
                    layer(1, vec![1.0, 1.0, 0.0, 0.0]),
                    layer(2, vec![0.0, 0.0, 1.0, 1.0]),
                ],
            ),
            idle,
            // The head layer: its head clip, and a tail layer within it.
            plain_blender(
                "HeadAndTail",
                vec![child(3, 1.0), layer(4, vec![0.0, 0.0, 0.5, 0.5])],
            ),
            walk,
            run,
        ],
        Vec::new(),
        Vec::new(),
    );
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    let clips = a.clips().to_vec();
    let mask = |anim: u32| {
        let c = clips.iter().find(|c| c.animation == anim).expect("plays");
        c.mask.map(|m| p.bone_weights(m).to_vec())
    };
    assert_eq!(mask(IDLE), Some(vec![1.0, 1.0, 0.0, 0.0]));
    assert_eq!(mask(WALK), Some(vec![0.0, 0.0, 1.0, 1.0]));
    assert_eq!(mask(RUN), Some(vec![0.0, 0.0, 0.5, 0.5]));
    // The weights still sum to 1 over the clips.
    let total: f32 = clips.iter().map(|c| c.weight).sum();
    assert!(approx(total, 1.0), "{clips:?}");
    // Lists of unlike length: the product is as long as the longer one,
    // the missing weights being 1.
    for (outer, inner) in [
        (vec![1.0, 0.0], vec![0.5, 0.5, 0.5]),
        (vec![0.5, 0.5, 0.5], vec![1.0, 0.0]),
    ] {
        let p = bare(
            vec![
                plain_blender("Outer", vec![layer(1, outer)]),
                plain_blender("Inner", vec![layer(2, inner)]),
                clip(
                    "Body",
                    "Animations\\male\\Idle.hkx",
                    ClipMode::Looping,
                    vec![],
                ),
            ],
            Vec::new(),
            Vec::new(),
        );
        let mut a = Instance::new(&p);
        a.update(&p, 0.1);
        let mask = a.clips()[0].mask.expect("masked");
        assert_eq!(p.bone_weights(mask), [0.5, 0.0, 0.5]);
    }
    // An empty bone weight array weighs every bone.
    let p = bare(
        vec![
            plain_blender("Match", vec![layer(1, vec![])]),
            clip(
                "Body",
                "Animations\\male\\Idle.hkx",
                ClipMode::Looping,
                vec![],
            ),
        ],
        Vec::new(),
        Vec::new(),
    );
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    assert_eq!(a.clips()[0].mask, None);
}

#[test]
fn a_trigger_at_the_start_of_the_first_clip_fires_on_the_first_update() {
    // The ice wraith and the wisp start in an "Initialize" state whose
    // single-play clip says "InitializeStop" at time 0.
    let init = clip(
        "Initialize",
        "Animations\\male\\Walk.hkx",
        ClipMode::SinglePlay,
        vec![ClipTrigger {
            local_time: 0.0,
            event: 0,
            relative_to_end: false,
        }],
    );
    let root = node(
        "hkbStateMachine",
        "Root",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(0, "Initialize", 1, vec![on(0, 1)]),
                state(1, "Idle", 2, vec![]),
            ],
            wildcard: vec![],
            self_transition: 0,
            sync_variable: None,
        }),
    );
    let idle = clip(
        "Idle",
        "Animations\\male\\Idle.hkx",
        ClipMode::Looping,
        vec![],
    );
    let p = bare(
        vec![root, init, idle],
        Vec::new(),
        vec!["InitializeStop".into()],
    );
    let mut a = Instance::new(&p);
    a.update(&p, 0.0);
    assert_eq!(a.raised(), [0]);
    a.update(&p, 1.0 / 30.0);
    assert_eq!(a.active_states(&p), ["Idle"]);
}

/// One clip under several bone weights is one pose: past [`MAX_CLIPS`]
/// samples it is kept or dropped whole (some of its bones dropped would
/// snap to the NIF pose), and its samples come side by side.
#[test]
fn a_pose_under_several_bone_weights_is_kept_or_dropped_whole() {
    let others = ["Idle", "Run", "WalkRight", "SitEnter", "SitLoop", "SitExit"];
    let paths = [
        "Animations\\male\\Idle.hkx",
        "Animations\\male\\Run.hkx",
        "Animations\\WalkRight.hkx",
        "Animations\\SitEnter.hkx",
        "Animations\\SitLoop.hkx",
        "Animations\\SitExit.hkx",
    ];
    // 0: the root blend of the masked walk (1) and `singles` others.
    let project = |singles: usize, walk_weight: f32| {
        let mut nodes = vec![
            plain_blender("Root", Vec::new()),
            plain_blender(
                "Walk",
                vec![
                    layer(2, vec![1.0, 0.0, 0.0, 0.0]),
                    layer(3, vec![0.0, 1.0, 0.0, 0.0]),
                    layer(4, vec![0.0, 0.0, 1.0, 1.0]),
                ],
            ),
        ];
        for _ in 0..3 {
            nodes.push(clip(
                "Walk",
                "Animations\\male\\Walk.hkx",
                ClipMode::Looping,
                vec![],
            ));
        }
        let mut children = vec![child(1, walk_weight)];
        // Six animations, each again a little later: a pose apiece.
        for i in 0..singles {
            children.push(child(nodes.len() as u32, 1.0));
            let mut single = clip(others[i % 6], paths[i % 6], ClipMode::Looping, vec![]);
            if let NodeKind::Clip(c) = &mut single.kind {
                c.start_time = 0.01 * (i / 6) as f32;
            }
            nodes.push(single);
        }
        let NodeKind::Blender(b) = &mut nodes[0].kind else {
            unreachable!()
        };
        b.children = children;
        bare(nodes, Vec::new(), Vec::new())
    };
    let walks = |a: &Instance| -> Vec<usize> {
        a.clips()
            .iter()
            .enumerate()
            .filter(|(_, c)| c.animation == WALK)
            .map(|(i, _)| i)
            .collect()
    };
    // The light walk's three after all but two places: one sample too
    // many, the walk dropped whole.
    let p = project(MAX_CLIPS - 2, 0.5);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    assert_eq!(a.clips().len(), MAX_CLIPS - 2, "{:?}", a.clips());
    assert!(walks(&a).is_empty());
    // The heavy walk and others to the last place: all kept, the walk's
    // side by side and first.
    let p = project(MAX_CLIPS - 3, 90.0);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    assert_eq!(a.clips().len(), MAX_CLIPS, "{:?}", a.clips());
    assert_eq!(walks(&a), [0, 1, 2]);
    let total: f32 = a.clips().iter().map(|c| c.weight).sum();
    assert!(approx(total, 1.0));
}

/// A machine or a synchronised blend reached by several bone-weighted
/// layers in one update (the human graph's arm and body layers share its
/// locomotion) takes an event once and advances once.
#[test]
fn a_machine_and_a_blend_reached_by_several_layers_advance_once() {
    let looping = |name: &str, path: &str| clip(name, path, ClipMode::Looping, vec![]);
    let p = bare(
        vec![
            plain_blender(
                "Layers",
                vec![
                    layer(1, vec![1.0, 0.0]),
                    layer(1, vec![0.0, 1.0]),
                    layer(5, vec![1.0, 0.0]),
                    layer(5, vec![0.0, 1.0]),
                ],
            ),
            node(
                "hkbStateMachine",
                "Steps",
                NodeKind::StateMachine(StateMachine {
                    start_state: 0,
                    states: vec![
                        state(0, "A", 2, vec![on(MOVE_START, 1)]),
                        state(1, "B", 3, vec![on(MOVE_START, 2)]),
                        state(2, "C", 4, vec![]),
                    ],
                    wildcard: Vec::new(),
                    self_transition: 0,
                    sync_variable: None,
                }),
            ),
            looping("A", "Animations\\male\\Idle.hkx"),
            looping("B", "Animations\\male\\Walk.hkx"),
            looping("C", "Animations\\male\\Run.hkx"),
            sync_blender(vec![child(6, 1.0)]),
            looping("Right", "Animations\\WalkRight.hkx"),
        ],
        Vec::new(),
        vec!["moveStart".into()],
    );
    let mut a = Instance::new(&p);
    a.update(&p, 0.0);
    a.send_named(&p, "moveStart");
    a.update(&p, 0.25);
    assert_eq!(a.active_states(&p), ["B"]);
    assert!(weight(a.clips(), RUN) == 0.0, "{:?}", a.clips());
    assert!(approx(time(a.clips(), RIGHT), 0.25), "{:?}", a.clips());
}

// Modifiers.

fn var(name: &str, kind: VariableType, initial: f32) -> Variable {
    Variable {
        name: name.into(),
        kind,
        initial,
    }
}

fn modifier(class: &str, name: &str, kind: ModifierKind) -> Node {
    node(
        class,
        name,
        NodeKind::Modifier(Modifier { enable: true, kind }),
    )
}

fn expressions(list: &[&str]) -> Node {
    modifier(
        "hkbEvaluateExpressionModifier",
        "Expressions",
        ModifierKind::Expressions {
            expressions: list
                .iter()
                .map(|e| ((*e).to_owned(), EventMode::OnFalseToTrue))
                .collect(),
        },
    )
}

const SPEED: u16 = 0;
const MULT: u16 = 1;
const COUNT: u16 = 2;
const OK: u16 = 3;
const DAMPED: u16 = 4;

fn modifier_variables() -> Vec<Variable> {
    vec![
        var("Speed", VariableType::Real, 0.0),
        var("mult", VariableType::Real, 0.0),
        var("count", VariableType::Int32, 0.0),
        var("ok", VariableType::Bool, 0.0),
        var("damped", VariableType::Real, 0.0),
        var("flag", VariableType::Bool, 0.0),
        var("TimeStep", VariableType::Real, 0.0),
    ]
}

/// A walk clip whose speed is bound to `mult`, under a modifier
/// generator running the modifier nodes `modifiers` (node 1 is the
/// top).
fn with_modifiers(modifiers: Vec<Node>) -> Project {
    let mut walk = clip(
        "Walk",
        "Animations\\male\\Walk.hkx",
        ClipMode::Looping,
        vec![],
    );
    walk.bindings = vec![bind("playbackSpeed", i32::from(MULT))];
    let mut nodes = vec![
        node(
            "hkbModifierGenerator",
            "Mods",
            NodeKind::ModifierGenerator {
                modifier: Some(2),
                generator: Some(1),
            },
        ),
        walk,
    ];
    nodes.extend(modifiers);
    bare(nodes, modifier_variables(), Vec::new())
}

#[test]
fn expressions_call_functions_and_assign() {
    let var = |s: &str| match s {
        "a" => Some(0),
        "b" => Some(1),
        _ => None,
    };
    let vars = [2.0, -3.0];
    let eval = |s: &str| Expr::parse(s, &var).map(|e| e.eval(&vars));
    assert_eq!(eval("fabs(b)"), Some(3.0));
    assert_eq!(eval("clamp(b, 0, a)"), Some(0.0));
    assert_eq!(eval("clamp( a * 4 , 0 , 5 )"), Some(5.0));
    assert_eq!(eval("cond(a > 1, 10, 20)"), Some(10.0));
    assert_eq!(eval("cond ( b > 1, 10, cond(a == 2, 7, 8))"), Some(7.0));
    assert_eq!(eval("max(5, a) + min(5, a)"), Some(7.0));
    assert_eq!(eval("(a + 5) % 3"), Some(1.0));
    assert_eq!(eval("(a + 5) % 3 != 2"), Some(1.0));
    assert!((eval("sind(90)").unwrap() - 1.0).abs() < 1e-6);
    assert!((eval("cos(0)").unwrap() - 1.0).abs() < 1e-6);
    assert_eq!(eval("a / (b - b)"), Some(0.0));
    assert_eq!(eval("a % 0"), Some(0.0));
    // A reversed clamp range neither panics nor escapes its bound.
    assert_eq!(eval("clamp(1, 5, 2)"), Some(5.0));
    // Unknown functions, wrong arities and stray commas do not parse.
    for bad in [
        "foo(a)",
        "clamp(a, 1)",
        "fabs(a, b)",
        "a, b",
        "fabs(",
        "max(,)",
    ] {
        assert_eq!(eval(bad), None, "{bad}");
    }
    let assign = |s: &str| Assignment::parse(s, &var);
    let a = assign("b = fabs(a) * 2").unwrap();
    assert_eq!((a.var, a.expr.eval(&vars)), (1, 4.0));
    assert!(assign("  a=1").is_some());
    // A variable's name may start with a digit (the first person graphs'
    // `1stPRot`).
    let digit = |s: &str| (s == "1stPRot").then_some(0);
    assert!(Assignment::parse("1stPRot = sind( 90 ) * 2", &digit).is_some());
    // Comparisons, events and unknown names are no assignments.
    for no in [
        "a == 1",
        "a <= 1",
        "a != 1",
        "weaponDraw if (a == 1)",
        "SoundPlay.X if (1)",
        "nope = 1",
        "1a = 2",
        "= 3",
        "a = ",
    ] {
        assert!(assign(no).is_none(), "{no}");
    }
}

#[test]
fn an_expression_modifier_drives_variables_and_the_clip_bound_to_them() {
    let p = with_modifiers(vec![expressions(&[
        "mult = fabs(Speed / 50)",
        "count = Speed * 0.3 + 0.9",
        "ok = Speed > 20",
        "weaponDraw if (Speed > 1)",
        "mult2 = 3",
    ])]);
    let mut a = Instance::new(&p);
    a.set_named(&p, "Speed", 100.0);
    // The first update plays the clip at the speed `mult` starts with
    // (0); the modifier runs after the walk, for the next update.
    a.update(&p, 0.1);
    assert!(approx(time(a.clips(), WALK), 0.0), "{:?}", a.clips());
    let get = |a: &Instance, n: &str| a.get(p.variable(n).unwrap());
    assert!(approx(get(&a, "mult"), 2.0));
    // An integer variable truncates, a boolean one is 0 or 1.
    assert_eq!(get(&a, "count"), 30.0);
    assert_eq!(a.get(OK), 1.0);
    assert_eq!(get(&a, "ok"), 1.0);
    a.update(&p, 0.1);
    assert!(approx(time(a.clips(), WALK), 0.2), "{:?}", a.clips());
    a.update(&p, 0.1);
    assert!(approx(time(a.clips(), WALK), 0.4), "{:?}", a.clips());
    // The speed changes: the next update follows.
    a.set_named(&p, "Speed", 25.0);
    a.update(&p, 0.1);
    a.update(&p, 0.1);
    assert!(
        approx(time(a.clips(), WALK), 0.4 + 0.2 + 0.05),
        "{:?}",
        a.clips()
    );
    // `TimeStep` is the update's seconds.
    assert!(approx(get(&a, "TimeStep"), 0.1));
}

#[test]
fn a_clip_bound_speed_is_bounded() {
    let p = with_modifiers(vec![expressions(&["mult = Speed"])]);
    let mut a = Instance::new(&p);
    a.set_named(&p, "Speed", 1.0e9);
    a.update(&p, 0.0);
    a.update(&p, 1.0);
    // 16 times the authored speed at most, wrapped by the 1 s clip.
    let t = time(a.clips(), WALK);
    assert!((0.0..1.0).contains(&t), "{t}");
    a.set_named(&p, "Speed", -5.0);
    // The speed the last update left is still played once.
    a.update(&p, 0.2);
    let before = time(a.clips(), WALK);
    a.update(&p, 0.2);
    a.update(&p, 0.2);
    assert!(approx(time(a.clips(), WALK), before), "never backwards");
}

#[test]
fn a_modifier_list_runs_in_order_and_survives_a_cycle() {
    let list = |modifiers: Vec<Option<u32>>| {
        modifier("hkbModifierList", "List", ModifierKind::List { modifiers })
    };
    // Later assignments read what earlier ones wrote; one named twice
    // and the list naming itself still run once per update.
    let p = with_modifiers(vec![
        list(vec![Some(3), Some(4), Some(5), Some(5), Some(2)]),
        expressions(&["mult = 2"]),
        expressions(&["mult = mult * 3"]),
        expressions(&["count = count + 1"]),
    ]);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    assert!(approx(a.get(MULT), 6.0), "{}", a.get(MULT));
    a.update(&p, 0.1);
    assert!(approx(a.get(MULT), 6.0));
    assert_eq!(a.get(COUNT), 2.0, "once per update, not per path");
    // A disabled list runs nothing, and neither does a disabled leaf.
    let mut q = with_modifiers(vec![list(vec![Some(3)]), expressions(&["mult = 5"])]);
    let g = &mut q.graphs[0];
    if let NodeKind::Modifier(m) = &mut g.nodes[2].kind {
        m.enable = false;
    }
    let mut b = Instance::new(&q);
    b.update(&q, 0.1);
    assert_eq!(b.get(MULT), 0.0);
}

#[test]
fn an_event_driven_modifier_runs_between_its_events() {
    // Local events 0 and 1 turn it on and off.
    let driven = |by_default: bool| {
        modifier(
            "hkbEventDrivenModifier",
            "Driven",
            ModifierKind::EventDriven {
                modifier: Some(3),
                activate: 0,
                deactivate: 1,
                active_by_default: by_default,
            },
        )
    };
    let build = |by_default: bool| {
        let mut p = with_modifiers(vec![
            driven(by_default),
            expressions(&["count = count + 1"]),
        ]);
        // Local event ids need events in the graph.
        p.graphs[0].events = vec!["go".into(), "stop".into()];
        Project::new(
            character("male"),
            vec![("Behaviors\\Root.hkx".into(), p.graphs.remove(0))],
        )
    };
    let p = build(false);
    let mut a = Instance::new(&p);
    for _ in 0..3 {
        a.update(&p, 0.1);
    }
    assert_eq!(a.get(COUNT), 0.0, "off until the activating event");
    a.send_named(&p, "go");
    a.update(&p, 0.1);
    a.update(&p, 0.1);
    assert_eq!(a.get(COUNT), 2.0);
    a.send_named(&p, "stop");
    a.update(&p, 0.1);
    a.update(&p, 0.1);
    assert_eq!(a.get(COUNT), 2.0, "off again");
    // Active by default, then off.
    let q = build(true);
    let mut b = Instance::new(&q);
    b.update(&q, 0.1);
    b.update(&q, 0.1);
    assert_eq!(b.get(COUNT), 2.0);
    b.send_named(&q, "stop");
    b.update(&q, 0.1);
    assert_eq!(b.get(COUNT), 2.0);
}

#[test]
fn a_damping_modifier_follows_its_input_and_starts_over() {
    let mut damping = modifier(
        "hkbDampingModifier",
        "Damp",
        ModifierKind::Damping {
            kp: 0.5,
            ki: 0.0,
            kd: 0.0,
            scalar: true,
        },
    );
    damping.bindings = vec![
        bind("rawValue", i32::from(SPEED)),
        bind("dampedValue", i32::from(DAMPED)),
    ];
    let p = with_modifiers(vec![damping]);
    let mut a = Instance::new(&p);
    a.set(SPEED, 8.0);
    let mut seen = Vec::new();
    for _ in 0..4 {
        a.update(&p, 0.1);
        seen.push(a.get(DAMPED));
    }
    for (got, want) in seen.iter().zip([4.0, 6.0, 7.0, 7.5]) {
        assert!(approx(*got, want), "{seen:?}");
    }
    // An input that goes back is followed down too.
    a.set(SPEED, 0.0);
    a.update(&p, 0.1);
    assert!(approx(a.get(DAMPED), 3.75), "{}", a.get(DAMPED));
}

#[test]
fn a_pid_damper_with_huge_gains_stays_finite() {
    let mut damping = modifier(
        "hkbDampingModifier",
        "Damp",
        ModifierKind::Damping {
            kp: 1.0e30,
            ki: 1.0e30,
            kd: 1.0e30,
            scalar: true,
        },
    );
    damping.bindings = vec![
        bind("rawValue", i32::from(SPEED)),
        bind("dampedValue", i32::from(DAMPED)),
    ];
    let p = with_modifiers(vec![damping]);
    let mut a = Instance::new(&p);
    a.set(SPEED, 1.0e30);
    for _ in 0..50 {
        a.update(&p, 0.1);
    }
    assert!(a.get(DAMPED).is_finite());
}

#[test]
fn an_interpolating_modifier_moves_toward_its_target() {
    let mut interp = modifier(
        "BSInterpValueModifier",
        "Interp",
        ModifierKind::Interp {
            source: 0.0,
            target: 0.0,
            gain: 0.25,
        },
    );
    interp.bindings = vec![
        bind("source", i32::from(DAMPED)),
        bind("target", i32::from(SPEED)),
        bind("result", i32::from(DAMPED)),
    ];
    let p = with_modifiers(vec![interp]);
    let mut a = Instance::new(&p);
    a.set(SPEED, 8.0);
    a.update(&p, 1.0 / 60.0);
    assert!(approx(a.get(DAMPED), 2.0));
    a.update(&p, 1.0 / 60.0);
    assert!(approx(a.get(DAMPED), 3.5));
    // Half as many updates twice as long end up in the same place; none
    // that takes no time moves it.
    let mut b = Instance::new(&p);
    b.set(SPEED, 8.0);
    b.update(&p, 1.0 / 30.0);
    assert!(approx(b.get(DAMPED), 3.5), "{}", b.get(DAMPED));
    b.update(&p, 0.0);
    assert!(approx(b.get(DAMPED), 3.5));
}

/// A machine whose states `A` and `B` raise `left` as their modifiers
/// stop, and `C` nothing.
#[test]
fn a_deactivate_modifier_raises_its_event_once_its_state_is_left() {
    let clip = |n: &str| clip(n, "Animations\\male\\Idle.hkx", ClipMode::Looping, vec![]);
    let mg = || {
        node(
            "hkbModifierGenerator",
            "Gen",
            NodeKind::ModifierGenerator {
                modifier: Some(3),
                generator: Some(4),
            },
        )
    };
    let root = node(
        "hkbStateMachine",
        "Root",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(0, "A", 1, vec![on(0, 1), on(1, 2)]),
                state(1, "B", 2, vec![on(0, 2)]),
                state(2, "C", 4, vec![on(0, 0)]),
            ],
            wildcard: vec![],
            self_transition: 0,
            sync_variable: None,
        }),
    );
    let stop = modifier(
        "BSEventOnDeactivateModifier",
        "Stop",
        ModifierKind::OnDeactivate { event: 2 },
    );
    let p = bare(
        vec![root, mg(), mg(), stop, clip("Idle")],
        modifier_variables(),
        vec!["next".into(), "skip".into(), "left".into()],
    );
    let left = p.event("left").unwrap();
    let mut a = Instance::new(&p);
    let step = |a: &mut Instance, send: Option<&str>| {
        if let Some(e) = send {
            assert!(a.send_named(&p, e));
        }
        a.update(&p, 0.1);
        a.raised().contains(&left)
    };
    assert!(!step(&mut a, None) && !step(&mut a, None), "while it runs");
    // From `A` to `B`, whose modifier raises the same: not yet.
    assert!(!step(&mut a, Some("next")));
    assert!(step(&mut a, Some("next")), "left for `C`");
    assert!(!step(&mut a, None), "once");
}

#[test]
fn a_clip_under_a_blend_by_the_actor_s_speed_is_paced() {
    for (variable, paced) in [("Speed", true), ("mult", false)] {
        let mut blend = node(
            "hkbBlenderGenerator",
            "Blend",
            NodeKind::Blender(Blender {
                blend_parameter: 0.0,
                min_cyclic: 0.0,
                max_cyclic: 0.0,
                sync_master: -1,
                flags: 0,
                children: vec![child(1, 1.0)],
            }),
        );
        let index = modifier_variables()
            .iter()
            .position(|v| v.name == variable)
            .unwrap();
        blend.bindings = vec![bind("blendParameter", index as i32)];
        let p = bare(
            vec![
                blend,
                clip(
                    "Walk",
                    "Animations\\male\\Walk.hkx",
                    ClipMode::Looping,
                    vec![],
                ),
            ],
            modifier_variables(),
            Vec::new(),
        );
        let mut a = Instance::new(&p);
        a.update(&p, 0.1);
        assert_eq!(a.clips()[0].paced, paced, "{variable}");
    }
}

#[test]
fn an_is_active_modifier_sets_its_flag_while_its_state_plays() {
    // A machine with two states, each a clip under a modifier generator;
    // the first state's modifier sets `flag`, the second's inverts it.
    let flagged = |invert: bool| {
        let mut m = modifier(
            "BSIsActiveModifier",
            "Flag",
            ModifierKind::IsActive {
                invert: [invert, false, false, false, false],
            },
        );
        m.bindings = vec![bind("bIsActive0", 5)];
        m
    };
    let idle = clip(
        "Idle",
        "Animations\\male\\Idle.hkx",
        ClipMode::Looping,
        vec![],
    );
    let walk = clip(
        "Walk",
        "Animations\\male\\Walk.hkx",
        ClipMode::Looping,
        vec![],
    );
    let mg = |m: u32, g: u32| {
        node(
            "hkbModifierGenerator",
            "Gen",
            NodeKind::ModifierGenerator {
                modifier: Some(m),
                generator: Some(g),
            },
        )
    };
    let root = node(
        "hkbStateMachine",
        "Root",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(0, "A", 1, vec![on(0, 1)]),
                state(1, "B", 2, vec![on(1, 0)]),
            ],
            wildcard: vec![],
            self_transition: 0,
            sync_variable: None,
        }),
    );
    let mut p = bare(
        vec![
            root,
            mg(3, 5),
            mg(4, 6),
            flagged(false),
            flagged(true),
            idle,
            walk,
        ],
        modifier_variables(),
        vec!["toB".into(), "toA".into()],
    );
    p.set_length(0, 1.0);
    let flag = p.variable("flag").unwrap();
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    assert_eq!(a.get(flag), 1.0, "A's modifier runs");
    a.send_named(&p, "toB");
    a.update(&p, 0.1);
    a.update(&p, 0.1);
    // B's inverted flag holds it at 0 while it plays.
    assert_eq!(a.get(flag), 0.0, "{:?}", a.active_states(&p));
    a.send_named(&p, "toA");
    a.update(&p, 0.1);
    a.update(&p, 0.1);
    assert_eq!(a.get(flag), 1.0);
}

#[test]
fn a_modifier_stops_with_its_generator_and_its_state_starts_over() {
    // A damper under the second state: leaving the state drops its
    // state; coming back damps from the output variable's value again.
    let mut damping = modifier(
        "hkbDampingModifier",
        "Damp",
        ModifierKind::Damping {
            kp: 0.5,
            ki: 0.0,
            kd: 0.0,
            scalar: true,
        },
    );
    damping.bindings = vec![
        bind("rawValue", i32::from(SPEED)),
        bind("dampedValue", i32::from(DAMPED)),
    ];
    let mg = node(
        "hkbModifierGenerator",
        "Gen",
        NodeKind::ModifierGenerator {
            modifier: Some(3),
            generator: Some(5),
        },
    );
    let root = node(
        "hkbStateMachine",
        "Root",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(0, "A", 4, vec![on(0, 1)]),
                state(1, "B", 2, vec![on(1, 0)]),
            ],
            wildcard: vec![],
            self_transition: 0,
            sync_variable: None,
        }),
    );
    let idle = clip(
        "Idle",
        "Animations\\male\\Idle.hkx",
        ClipMode::Looping,
        vec![],
    );
    let walk = clip(
        "Walk",
        "Animations\\male\\Walk.hkx",
        ClipMode::Looping,
        vec![],
    );
    let p = bare(
        vec![root, walk.clone(), mg, damping, idle, walk],
        modifier_variables(),
        vec!["toB".into(), "toA".into()],
    );
    let mut a = Instance::new(&p);
    a.set(SPEED, 8.0);
    a.update(&p, 0.1);
    assert_eq!(a.get(DAMPED), 0.0, "state A: no modifier");
    a.send_named(&p, "toB");
    for _ in 0..3 {
        a.update(&p, 0.1);
    }
    let damped = a.get(DAMPED);
    assert!(damped > 3.0 && damped < 8.0, "{damped}");
    a.send_named(&p, "toA");
    for _ in 0..3 {
        a.update(&p, 0.1);
    }
    assert_eq!(a.get(DAMPED), damped, "held while off");
    // Back: the damper starts from the variable's value, not from the
    // PID terms it had.
    a.send_named(&p, "toB");
    a.update(&p, 0.1);
    a.update(&p, 0.1);
    let again = a.get(DAMPED);
    // Two runs (the state starts and plays in the same update).
    assert!(approx(again, damped + 0.75 * (8.0 - damped)), "{again}");
}

#[test]
fn modifier_files_round_trip_and_hostile_ones_fail_cleanly() {
    let mut damping = modifier(
        "hkbDampingModifier",
        "Damp",
        ModifierKind::Damping {
            kp: 0.2,
            ki: 0.015,
            kd: -0.1,
            scalar: true,
        },
    );
    damping.bindings = vec![
        bind("rawValue", i32::from(SPEED)),
        bind("dampedValue", i32::from(DAMPED)),
    ];
    let mut g = with_modifiers(vec![
        modifier(
            "hkbModifierList",
            "List",
            ModifierKind::List {
                modifiers: vec![Some(3), Some(4), Some(5), Some(6), Some(7), Some(8)],
            },
        ),
        expressions(&["mult = fabs(Speed/90)", "go if (Speed > 1)"]),
        modifier(
            "hkbEventDrivenModifier",
            "Driven",
            ModifierKind::EventDriven {
                modifier: Some(5),
                activate: 4,
                deactivate: 9,
                active_by_default: true,
            },
        ),
        damping,
        modifier(
            "BSIsActiveModifier",
            "Flag",
            ModifierKind::IsActive {
                invert: [false, true, false, false, true],
            },
        ),
        modifier(
            "BSInterpValueModifier",
            "Interp",
            ModifierKind::Interp {
                source: 1.0,
                target: 2.0,
                gain: 0.5,
            },
        ),
        modifier(
            "BSEventOnDeactivateModifier",
            "Stop",
            ModifierKind::OnDeactivate { event: 0 },
        ),
    ])
    .graphs
    .remove(0);
    g.events = vec!["go".into(); 1];
    let bytes = write_behavior(&g);
    let once = BehaviorGraph::parse(&bytes).unwrap();
    assert_eq!(once.nodes.len(), g.nodes.len());
    let twice = BehaviorGraph::parse(&write_behavior(&once)).unwrap();
    assert_eq!(twice, once);
    let kinds: Vec<_> = once
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            NodeKind::Modifier(m) => Some(m.kind.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(kinds.len(), 7);
    assert!(kinds.contains(&ModifierKind::OnDeactivate { event: 0 }));
    assert!(kinds.iter().any(|k| matches!(
        k,
        ModifierKind::Expressions { expressions }
            if expressions[0].0 == "mult = fabs(Speed/90)"
                && expressions[1].1 == EventMode::OnFalseToTrue
    )));
    assert!(kinds.iter().any(|k| matches!(
        k,
        ModifierKind::Damping { kp, kd, scalar: true, .. } if *kp == 0.2 && *kd == -0.1
    )));
    assert!(kinds.iter().any(|k| matches!(
        k,
        ModifierKind::IsActive { invert } if *invert == [false, true, false, false, true]
    )));
    assert!(kinds.iter().any(|k| matches!(
        k,
        ModifierKind::EventDriven {
            activate: 4,
            deactivate: 9,
            active_by_default: true,
            ..
        }
    )));
    assert!(matches!(
        once.node(0).map(|n| &n.kind),
        Some(NodeKind::ModifierGenerator {
            modifier: Some(_),
            generator: Some(_)
        })
    ));
    // Hostile bytes never panic, and a project built from what parses
    // runs.
    for at in (200..bytes.len()).step_by(5) {
        let mut b = bytes.clone();
        b[at] ^= 0x5A;
        if let Ok(g) = BehaviorGraph::parse(&b) {
            let p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
            let mut a = Instance::new(&p);
            a.update(&p, 0.1);
            a.update(&p, 0.1);
        }
    }
}

#[test]
fn a_hostile_expression_does_not_run_away() {
    // Deep nesting and a long list are bounded (the token cap and the
    // expression cap), not parsed forever.
    let deep = format!("mult = {}1{}", "(".repeat(300), ")".repeat(300));
    let list: Vec<String> = (0..2000).map(|_| "mult = 1".to_owned()).collect();
    let refs: Vec<&str> = std::iter::once(deep.as_str())
        .chain(list.iter().map(String::as_str))
        .collect();
    let p = with_modifiers(vec![expressions(&refs)]);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    assert_eq!(a.get(MULT), 1.0);
}

/// A blender whose children's weights total more than 1 scales them down
/// to total 1 (`weight`); `raw_weight` keeps what they were, which an
/// additive clip is applied at.
#[test]
fn clips_keep_their_weight_from_before_the_blenders_scaled_them() {
    let clip_of = |name: &str, path: &str| clip(name, path, ClipMode::Looping, vec![]);
    let p = bare(
        vec![
            plain_blender("Outer", vec![child(1, 1.0), child(2, 1.0)]),
            clip_of("Idle", "Animations\\male\\Idle.hkx"),
            // Under a second blender: a child of 0.5 (a total below 1).
            plain_blender("Inner", vec![child(3, 0.5)]),
            clip_of("Walk", "Animations\\male\\Walk.hkx"),
        ],
        Vec::new(),
        Vec::new(),
    );
    let mut a = Instance::new(&p);
    let clips = a.update(&p, 0.0).to_vec();
    // Halved by the outer blender (0.5 and 0.25), then normalised.
    assert!(approx(weight(&clips, IDLE), 2.0 / 3.0), "{clips:?}");
    assert!(approx(weight(&clips, WALK), 1.0 / 3.0), "{clips:?}");
    let raw = |animation| {
        clips
            .iter()
            .find(|c| c.animation == animation)
            .unwrap()
            .raw_weight
    };
    assert!(approx(raw(IDLE), 1.0), "{clips:?}");
    // The inner blender's total is below 1: no scaling, its child's 0.5.
    assert!(approx(raw(WALK), 0.5), "{clips:?}");
}

/// A walk with a trigger of event 0 at `at` (and, for `own`, one of event 1
/// at 0.1), for the synchronised blends of the footstep tests.
fn stepping(animation: &str, at: f32, own: bool) -> Node {
    let trigger = |local_time, event| ClipTrigger {
        local_time,
        event,
        relative_to_end: false,
    };
    let mut triggers = vec![trigger(at, 0)];
    if own {
        triggers.push(trigger(0.1, 1));
    }
    clip(animation, animation, ClipMode::Looping, triggers)
}

/// How often `event` is raised over `seconds` of updates.
fn times_raised(a: &mut Instance, p: &Project, event: &str, seconds: f32) -> usize {
    let e = p.event(event).unwrap();
    (0..(seconds / 0.05) as usize)
        .map(|_| {
            a.update(p, 0.05);
            a.raised().iter().filter(|&&r| r == e).count()
        })
        .sum()
}

#[test]
fn a_synchronised_blend_raises_the_leaders_copy_of_a_shared_event() {
    // Two gaits whose foot falls at different times of the same cycle (the
    // human's forward and forward-right walks do): one footfall, not two.
    // What only the lighter clip has is still raised.
    let p = bare(
        vec![
            sync_blender(vec![child(1, 0.2), child(2, 1.0)]),
            stepping("Animations\\male\\Walk.hkx", 0.6, true),
            stepping("Animations\\male\\Idle.hkx", 0.3, false),
        ],
        Vec::new(),
        vec!["FootLeft".into(), "own".into()],
    );
    for (event, n) in [("FootLeft", 4), ("own", 4)] {
        let mut a = Instance::new(&p);
        a.update(&p, 0.0);
        // Four laps of the blend's cycle (both 1 s long).
        assert_eq!(times_raised(&mut a, &p, event, 4.0), n, "{event}");
    }
}

#[test]
fn a_clip_joining_a_synchronised_cycle_raises_nothing_it_missed() {
    // A direction blend's child gaining weight half way through a step
    // cycle does not raise the foot events of the cycle's first half (on
    // rough ground the direction moved every frame, and each clip that
    // came back raised them all again).
    let mut second = child(2, 0.0);
    second.bindings = vec![bind("weight", 0)];
    let p = bare(
        vec![
            sync_blender(vec![child(1, 1.0), second]),
            stepping("Animations\\male\\Walk.hkx", 0.8, false),
            stepping("Animations\\male\\Idle.hkx", 0.8, true),
        ],
        vec![Variable {
            name: "w".into(),
            kind: VariableType::Real,
            initial: 0.0,
        }],
        vec!["FootLeft".into(), "own".into()],
    );
    let own = p.event("own").unwrap();
    let mut a = Instance::new(&p);
    a.update(&p, 0.0);
    for _ in 0..10 {
        a.update(&p, 0.05);
    }
    a.set_named(&p, "w", 0.5);
    a.update(&p, 0.05);
    assert!(!a.raised().contains(&own), "{:?}", a.raised());
    // It comes in the next lap.
    assert_eq!(times_raised(&mut a, &p, "own", 1.0), 1);
}

/// Idle and an attack machine (a swing, then its outro). The attack fades
/// out into idle over a second.
fn attack_and_outro(machine: u8, effect: u8) -> Project {
    let (attack, next, stop) = (0, 1, 2);
    let outer = node(
        "hkbStateMachine",
        "Root",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(
                    0,
                    "Idle",
                    2,
                    vec![Transition {
                        self_transition: effect,
                        ..on(attack, 1)
                    }],
                ),
                state(
                    1,
                    "Attack",
                    1,
                    vec![Transition {
                        blend: Some(1.0),
                        ..on(stop, 0)
                    }],
                ),
            ],
            wildcard: Vec::new(),
            self_transition: 0,
            sync_variable: None,
        }),
    );
    let inner = node(
        "hkbStateMachine",
        "AttackBehavior",
        NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states: vec![
                state(0, "Swing", 2, vec![on(next, 1)]),
                state(1, "Outro", 2, Vec::new()),
            ],
            wildcard: Vec::new(),
            self_transition: machine,
            sync_variable: None,
        }),
    );
    let g = BehaviorGraph {
        character_properties: Vec::new(),
        name: "Root".into(),
        root: Some(0),
        variables: Vec::new(),
        events: ["attack", "next", "stop"].map(String::from).to_vec(),
        nodes: vec![
            outer,
            inner,
            clip(
                "Idle",
                "Animations\\Idle.hkx",
                ClipMode::Looping,
                Vec::new(),
            ),
        ],
    };
    Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)])
}

/// The states after an attack into its outro, a stop, and another attack
/// while the machine still fades out.
fn attack_again(machine: u8, effect: u8) -> Vec<String> {
    let p = attack_and_outro(machine, effect);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    for event in ["attack", "next", "stop"] {
        a.send_named(&p, event);
        a.update(&p, 0.1);
    }
    a.send_named(&p, "attack");
    a.update(&p, 0.1);
    a.update(&p, 0.1);
    a.active_states(&p)
}

/// A machine entered again while it fades out goes by the self transition
/// modes of the transition's effect and then of the machine: the vanilla
/// attack machines (force to the start state) swing again, others keep
/// what they were playing.
#[test]
fn a_machine_entered_while_fading_out_starts_over_when_told_to() {
    assert_eq!(attack_again(2, 0), ["Attack", "Swing"]);
    assert_eq!(attack_again(0, 0), ["Attack", "Outro"]);
    // No transition leads from the outro back to the swing.
    assert_eq!(attack_again(1, 0), ["Attack", "Outro"]);
    // The effect's own mode comes first.
    assert_eq!(attack_again(0, 2), ["Attack", "Swing"]);
    assert_eq!(attack_again(2, 1), ["Attack", "Outro"]);
}

/// A transition naming the state of a machine that is still fading out
/// takes it there, and the clip played once in it starts over.
#[test]
fn a_machine_entered_while_fading_out_takes_the_nested_state_and_replays_its_clip() {
    let p = attack_and_outro(0, 0);
    let mut g = p.graphs[0].clone();
    if let NodeKind::StateMachine(sm) = &mut g.nodes[0].kind {
        let t = &mut sm.states[0].transitions[0];
        t.flags |= transition_flags::TO_NESTED_STATE_ID_IS_VALID;
        t.to_nested_state = 0;
    }
    if let NodeKind::Clip(c) = &mut g.nodes[2].kind {
        c.mode = ClipMode::SinglePlay;
    }
    let mut p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
    p.set_length(0, 10.0);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    for event in ["attack", "next", "stop"] {
        a.send_named(&p, event);
        a.update(&p, 0.1);
    }
    a.send_named(&p, "attack");
    a.update(&p, 0.1);
    assert_eq!(a.active_states(&p), ["Attack", "Swing"]);
    let newest = a.clips().iter().map(|c| c.time).fold(f32::MAX, f32::min);
    assert!(newest <= 0.1 + 1e-4, "{:?}", a.clips());
}

/// An event both levels take, the outer one back into the state it is
/// already in (an idle's enter clip ending): the nested machine takes its
/// own transition instead of starting over.
#[test]
fn a_transition_to_the_current_state_leaves_the_nested_machine_to_its_own() {
    let p = attack_and_outro(2, 0);
    let mut g = p.graphs[0].clone();
    if let NodeKind::StateMachine(sm) = &mut g.nodes[0].kind {
        sm.wildcard = vec![Transition {
            flags: transition_flags::ALLOW_SELF_TRANSITION_BY_TRANSITION_FROM_ANY_STATE
                | transition_flags::TO_NESTED_STATE_ID_IS_VALID,
            to_nested_state: 0,
            ..on(1, 1)
        }];
    }
    let p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    for event in ["attack", "next"] {
        a.send_named(&p, event);
        a.update(&p, 0.1);
    }
    a.update(&p, 0.1);
    assert_eq!(a.active_states(&p), ["Attack", "Outro"]);
}

/// What the current states would take is told apart from what only a
/// state fading out would.
#[test]
fn would_take_asks_the_current_states_only() {
    let p = attack_and_outro(0, 0);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    assert!(a.would_take(&p, "attack"));
    assert!(!a.would_take(&p, "next"));
    assert!(!a.would_take(&p, "noSuchEvent"));
    a.send_named(&p, "attack");
    a.update(&p, 0.1);
    assert!(a.would_take(&p, "next"));
    a.send_named(&p, "stop");
    a.update(&p, 0.1);
    assert!(a.would_take(&p, "attack"));
    // The swing fades out: its events are no longer asked for.
    assert!(!a.would_take(&p, "next"));
}

/// The sit machine is only reached through `Sit`; a global wildcard in it
/// takes the graph there from standing.
#[test]
fn a_global_wildcard_enters_a_machine_the_graph_is_not_in() {
    let mut g = graph();
    let NodeKind::StateMachine(sit) = &mut g.nodes[6].kind else {
        panic!("the sit machine");
    };
    sit.wildcard.push(Transition {
        flags: transition_flags::DISABLE_CONDITION | transition_flags::IS_GLOBAL_WILDCARD,
        ..on(SIT_EXIT_EV, 2)
    });
    let p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    assert!(!a.would_take(&p, "sitExit"));
    // Without a global wildcard nothing is entered.
    assert!(!a.enter_global(&p, "moveStop"));
    assert!(a.enter_global(&p, "sitExit"));
    a.update(&p, 0.1);
    assert_eq!(a.active_states(&p), ["Sit", "SitExit"]);
}

/// Forced through a global wildcard, the machine below goes to the nested
/// state it names (the vanilla `FurnitureState` idles), and its condition
/// counts.
#[test]
fn a_global_wildcard_keeps_its_nested_state_and_its_condition() {
    let entered = |condition: &str, nested| {
        let mut g = attack_and_outro(0, 0).graphs[0].clone();
        if let NodeKind::StateMachine(sm) = &mut g.nodes[0].kind {
            sm.wildcard = vec![Transition {
                flags: transition_flags::IS_GLOBAL_WILDCARD
                    | transition_flags::TO_NESTED_STATE_ID_IS_VALID,
                condition: Some(condition.into()),
                to_nested_state: nested,
                ..on(1, 1)
            }];
        }
        let p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
        let mut a = Instance::new(&p);
        a.update(&p, 0.1);
        let took = a.enter_global(&p, "next");
        a.update(&p, 0.1);
        (took, a.active_states(&p).join(" "))
    };
    assert_eq!(entered("1 == 1", 1), (true, "Attack Outro".into()));
    // A nested state that is not there leaves the machine to its start.
    assert_eq!(entered("1 == 1", 9), (true, "Attack Swing".into()));
    assert_eq!(entered("1 == 0", 1), (false, "Idle".into()));
}

/// A global wildcard to the state its machine is in is refused unless it
/// allows that (the vanilla `FurnitureState` idles do not, the drinking
/// ones do), nested state or not. A machine that only fades out is not
/// one the graph is in.
#[test]
fn a_global_wildcard_to_the_current_state_needs_its_flag() {
    let entered = |machine: usize, extra: u16, events: &[&str]| {
        let mut g = attack_and_outro(0, 0).graphs[0].clone();
        if let NodeKind::StateMachine(sm) = &mut g.nodes[machine].kind {
            sm.wildcard = vec![Transition {
                flags: transition_flags::IS_GLOBAL_WILDCARD | extra,
                to_nested_state: 1,
                ..on(1, 1 - machine as i32)
            }];
        }
        let p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
        let mut a = Instance::new(&p);
        a.update(&p, 0.1);
        for e in events {
            a.send_named(&p, e);
            a.update(&p, 0.1);
        }
        let took = a.enter_global(&p, "next");
        a.update(&p, 0.1);
        (took, a.active_states(&p).join(" "))
    };
    let nested = transition_flags::TO_NESTED_STATE_ID_IS_VALID;
    let same = transition_flags::ALLOW_SELF_TRANSITION_BY_TRANSITION_FROM_ANY_STATE;
    let swing = "Attack Swing".to_string();
    assert_eq!(entered(0, nested, &["attack"]), (false, swing.clone()));
    let outro = "Attack Outro".to_string();
    assert_eq!(entered(0, nested | same, &["attack"]), (true, outro));
    // The machine below: in it, then fading out of it.
    assert_eq!(entered(1, 0, &["attack"]), (false, swing.clone()));
    assert_eq!(entered(1, 0, &["attack", "stop"]), (true, swing));
}

/// An event refused so ends there: another machine with a global wildcard
/// for it is not entered, in whatever order they come (the vanilla
/// `IdleExecutionGuardIdleEnterInstant` sent twice, which made the guard
/// kneel at the block).
#[test]
fn a_refused_global_wildcard_enters_no_other_machine() {
    let global = |to| Transition {
        flags: transition_flags::IS_GLOBAL_WILDCARD,
        ..on(1, to)
    };
    // The machine of "Attack" goes to its state `to`; "Idle" holds a copy
    // that goes to the other.
    let refused = |to| {
        let mut g = attack_and_outro(0, 0).graphs[0].clone();
        let mut copy = g.nodes[1].clone();
        for (n, to) in [(&mut g.nodes[1], to), (&mut copy, 1 - to)] {
            if let NodeKind::StateMachine(sm) = &mut n.kind {
                sm.wildcard = vec![global(to)];
            }
        }
        g.nodes.push(copy);
        if let NodeKind::StateMachine(sm) = &mut g.nodes[0].kind {
            sm.states[0].generator = Some(3);
        }
        let p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
        let mut a = Instance::new(&p);
        a.update(&p, 0.1);
        if to == 0 {
            a.send_named(&p, "attack");
            a.update(&p, 0.1);
        }
        let before = a.active_states(&p);
        let took = a.enter_global(&p, "next");
        a.update(&p, 0.1);
        (!took && a.active_states(&p) == before, before.join(" "))
    };
    // In the later machine, then in the earlier one.
    assert_eq!(refused(0), (true, "Attack Swing".into()));
    assert_eq!(refused(1), (true, "Idle Swing".into()));
}

#[test]
fn a_blend_position_that_is_no_number_does_not_stop_the_update() {
    let idle = "Animations\\male\\Idle.hkx";
    let update = |weights: Vec<f32>| {
        let mut blend = sync_blender(weights.into_iter().map(|w| child(1, w)).collect());
        if let NodeKind::Blender(b) = &mut blend.kind {
            b.flags = blender_flags::PARAMETRIC_BLEND;
        }
        let p = bare(
            vec![blend, clip("Idle", idle, ClipMode::Looping, vec![])],
            vec![],
            vec![],
        );
        Instance::new(&p).update(&p, 0.1);
    };
    update(vec![f32::NAN, 1.0]);
    // Past 20 children a sort checks that its order is a total one.
    for n in 21..120u16 {
        update(
            (0..n)
                .map(|i| {
                    if i * 7 % 3 == 0 {
                        f32::NAN
                    } else {
                        f32::from(i * 37 % 101)
                    }
                })
                .collect(),
        );
    }
}

/// A locomotion machine in sync mode on the sneak variable starts in the
/// state it holds; on any other variable, or another machine, it starts in
/// its start state.
#[test]
fn a_machine_in_sync_with_the_sneak_starts_in_its_state() {
    let sneak = crate::graph::SNEAK_SYNC;
    let locomotion = "MT_LocomotionType_Behavior";
    for (name, machine, expect) in [
        (sneak, locomotion, "SitExit"),
        ("iOther", locomotion, "SitLoop"),
        (sneak, "MagicCastingRootBehavior", "SitLoop"),
    ] {
        let mut g = graph();
        // The way in names no nested state.
        let NodeKind::StateMachine(root) = &mut g.nodes[0].kind else {
            panic!("the root machine");
        };
        root.wildcard[0].flags = transition_flags::DISABLE_CONDITION;
        g.variables.push(Variable {
            name: name.into(),
            kind: VariableType::Int32,
            initial: 0.0,
        });
        let variable = i32::try_from(g.variables.len() - 1).unwrap();
        g.nodes[6].name = machine.into();
        let NodeKind::StateMachine(sit) = &mut g.nodes[6].kind else {
            panic!("the sit machine");
        };
        sit.sync_variable = Some(variable);
        let p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
        let mut a = Instance::new(&p);
        a.update(&p, 0.0);
        a.set_named(&p, name, 2.0);
        a.send_named(&p, "sitEnter");
        a.update(&p, 0.0);
        assert!(
            a.active_states(&p).iter().any(|s| s == expect),
            "{name}: {:?}",
            a.active_states(&p)
        );
    }
}

#[test]
fn a_held_user_controlled_clip_stands_at_its_time_fraction() {
    for (fraction, at) in [
        (1.0, 4.0),
        (0.25, 1.0),
        (0.0, 0.0),
        (9.0, 4.0),
        (-1.0, 0.0),
        (f32::NAN, 0.0),
    ] {
        let mut frame = clip(
            "Held",
            "Animations\\idle.hkx",
            ClipMode::UserControlled,
            Vec::new(),
        );
        let NodeKind::Clip(c) = &mut frame.kind else {
            unreachable!()
        };
        c.time_fraction = fraction;
        let mut g = graph();
        g.root = Some(g.nodes.len() as u32);
        g.nodes.push(frame);
        let mut p = Project::new(character("male"), vec![("Behaviors\\Root.hkx".into(), g)]);
        p.set_length(IDLE as usize, 4.0);
        let mut a = Instance::new(&p);
        a.hold_user_controlled();
        for _ in 0..3 {
            let clips = a.update(&p, 0.5);
            assert_eq!(clips[0].time, at, "fraction {fraction}");
        }
    }
}

/// A bone switch: the child plays on the bones its bound property lists
/// in the character's file, the default generator on the others. The
/// graph's own list is a placeholder of one entry.
#[test]
fn a_bone_switch_plays_its_child_on_the_character_s_bones() {
    let looping = |name: &str, animation: &str| clip(name, animation, ClipMode::Looping, vec![]);
    let bound = |member: &str, variable| VariableBinding {
        property: true,
        ..bind(member, variable)
    };
    let switch = |member: &str| {
        node(
            "BSBoneSwitchGenerator",
            "Switch",
            NodeKind::BoneSwitch {
                generator: Some(1),
                children: vec![BoneSwitchChild {
                    generator: Some(2),
                    bone_weights: Some(vec![1.0]),
                    bindings: vec![bound(member, 0)],
                }],
            },
        )
    };
    let graph = BehaviorGraph {
        name: "g".into(),
        root: Some(0),
        character_properties: vec!["Arms".into()],
        nodes: vec![
            switch("spBoneWeight"),
            looping("Legs", "Animations\\male\\Walk.hkx"),
            looping("Guard", "Animations\\male\\Idle.hkx"),
        ],
        ..BehaviorGraph::default()
    };
    let owner = CharacterData {
        bone_weights: vec![("Arms".into(), vec![0.0, 1.0, 0.0])],
        ..character("male")
    };
    // Both files round trip: the names, the lists and the switch.
    let read = CharacterData::parse(&write_character(&owner)).unwrap();
    assert_eq!(read, owner);
    let g = BehaviorGraph::parse(&write_behavior(&graph)).unwrap();
    assert_eq!(g.character_properties, graph.character_properties);
    let p = Project::new(read, vec![("Behaviors\\Root.hkx".into(), g)]);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    let bones = |a: &Instance, anim| {
        let c = a
            .clips()
            .iter()
            .find(|c| c.animation == anim)
            .expect("plays");
        p.bone_weights(c.mask.expect("masked")).to_vec()
    };
    assert_eq!(bones(&a, IDLE)[..3], [0.0, 1.0, 0.0]);
    assert_eq!(bones(&a, WALK)[..3], [1.0, 0.0, 1.0]);
    // A bone past the character's list is the child's, so the default
    // has none there.
    assert_eq!(bone_weight(&bones(&a, WALK), 98), 0.0);
    // A property the character lacks: the default alone, unmasked (the
    // placeholder would hand the child the whole body).
    let p = Project::new(
        character("male"),
        vec![("Behaviors\\Root.hkx".into(), graph)],
    );
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    assert_eq!(a.clips().len(), 1, "{:?}", a.clips());
    assert_eq!((a.clips()[0].animation, a.clips()[0].mask), (WALK, None));
}

/// A blender's child may bind its bone weights the same way: the
/// character's list, not the graph's, unless that one is empty.
#[test]
fn a_blend_s_bound_bone_weights_are_the_character_s() {
    let graph = BehaviorGraph {
        name: "g".into(),
        root: Some(0),
        character_properties: vec!["Saddle".into(), "Head".into()],
        nodes: vec![
            plain_blender(
                "Blend",
                vec![
                    BlenderChild {
                        bindings: vec![VariableBinding {
                            property: true,
                            ..bind("boneWeights", 0)
                        }],
                        ..layer(1, vec![1.0; 2])
                    },
                    BlenderChild {
                        bindings: vec![VariableBinding {
                            property: true,
                            ..bind("boneWeights", 1)
                        }],
                        ..layer(2, vec![0.0, 1.0])
                    },
                ],
            ),
            clip("A", "Animations\\male\\Idle.hkx", ClipMode::Looping, vec![]),
            clip("B", "Animations\\male\\Walk.hkx", ClipMode::Looping, vec![]),
        ],
        ..BehaviorGraph::default()
    };
    let owner = CharacterData {
        bone_weights: vec![("saddle".into(), vec![0.0; 2]), ("Head".into(), vec![])],
        ..character("male")
    };
    let p = Project::new(owner, vec![("Behaviors\\Root.hkx".into(), graph)]);
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    let bones = |anim| {
        let c = a
            .clips()
            .iter()
            .find(|c| c.animation == anim)
            .expect("plays");
        p.bone_weights(c.mask.expect("masked")).to_vec()
    };
    assert_eq!(bones(IDLE), [0.0, 0.0]);
    assert_eq!(bones(WALK), [0.0, 1.0]);
}

/// Both halves of a switch raise their clips' events; one they share
/// (the footsteps of the same stride) is sent once.
#[test]
fn the_halves_of_a_bone_switch_send_a_shared_event_once() {
    let at = |event| {
        vec![ClipTrigger {
            local_time: 0.0,
            event,
            relative_to_end: false,
        }]
    };
    let walk = |name: &str, animation: &str, events: [i32; 2]| {
        let mut triggers = at(events[0]);
        triggers.extend(at(events[1]));
        clip(name, animation, ClipMode::Looping, triggers)
    };
    let p = bare(
        vec![
            node(
                "BSBoneSwitchGenerator",
                "Switch",
                NodeKind::BoneSwitch {
                    generator: Some(1),
                    children: vec![BoneSwitchChild {
                        generator: Some(2),
                        bone_weights: Some(vec![0.0, 1.0]),
                        bindings: Vec::new(),
                    }],
                },
            ),
            walk("Legs", "Animations\\male\\Walk.hkx", [0, 1]),
            walk("Arms", "Animations\\male\\Run.hkx", [0, 2]),
        ],
        Vec::new(),
        vec!["Foot".into(), "LegsOnly".into(), "ArmsOnly".into()],
    );
    let mut a = Instance::new(&p);
    a.update(&p, 0.1);
    let mut raised = a.raised().to_vec();
    raised.sort_unstable();
    assert_eq!(raised, [0, 1, 2]);
}

/// A switch that plays itself, with weights that are no numbers and a
/// binding to no property: an update stays bounded.
#[test]
fn a_hostile_bone_switch_costs_a_bounded_update() {
    let part = |bones: Vec<f32>, variable| BoneSwitchChild {
        generator: Some(0),
        bone_weights: Some(bones),
        bindings: vec![VariableBinding {
            property: true,
            ..bind("spBoneWeight", variable)
        }],
    };
    let owner = CharacterData {
        bone_weights: vec![("Bad".into(), vec![f32::NAN, 1e30, -1.0])],
        ..character("male")
    };
    let graph = BehaviorGraph {
        name: "g".into(),
        root: Some(0),
        character_properties: vec!["Bad".into()],
        nodes: vec![node(
            "BSBoneSwitchGenerator",
            "Switch",
            NodeKind::BoneSwitch {
                generator: Some(0),
                children: vec![part(vec![1.0], 0), part(vec![1.0], 99), part(vec![], -1)],
            },
        )],
        ..BehaviorGraph::default()
    };
    let p = Project::new(owner, vec![("Behaviors\\Root.hkx".into(), graph)]);
    let mut a = Instance::new(&p);
    for _ in 0..3 {
        assert!(a.update(&p, 0.1).is_empty());
    }
}

fn tagged(name: &str, state: i32, priority: i32, clip: u32) -> Node {
    node(
        "BSiStateTaggingGenerator",
        name,
        NodeKind::Wrapper {
            generator: Some(clip),
            tag: Some(StateTag { state, priority }),
        },
    )
}

#[test]
fn the_tag_of_greatest_priority_playing_is_the_state() {
    let idle = clip(
        "Idle",
        "Animations\\male\\Idle.hkx",
        ClipMode::Looping,
        vec![],
    );
    // The lower priority walked first and last: the order is not it.
    let p = bare(
        vec![
            sync_blender(vec![child(1, 1.0), child(2, 1.0), child(3, 1.0)]),
            tagged("Swing", 12, 8, 4),
            tagged("Guard", 4, 15, 4),
            tagged("Ready", 6, 2, 4),
            idle,
        ],
        Vec::new(),
        Vec::new(),
    );
    let mut a = Instance::new(&p);
    assert_eq!(a.state(), 0, "nothing has played");
    a.update(&p, 0.1);
    assert_eq!(a.state(), 4);
    // It survives the files, and is gone with the node.
    let g = BehaviorGraph::parse(&write_behavior(&p.graphs[0])).unwrap();
    let tags: Vec<_> = (g.nodes.iter())
        .filter_map(|n| match n.kind {
            NodeKind::Wrapper { tag, .. } => tag,
            _ => None,
        })
        .collect();
    assert_eq!(tags.len(), 3);
    assert!(tags.contains(&StateTag {
        state: 4,
        priority: 15
    }));
    let gone = bare(
        vec![clip(
            "Idle",
            "Animations\\male\\Idle.hkx",
            ClipMode::Looping,
            vec![],
        )],
        Vec::new(),
        Vec::new(),
    );
    a.update(&gone, 0.1);
    assert_eq!(a.state(), 0);
}

/// A graph at rest: the start states' model sequences, what follows their
/// `end`, and nothing from a state playing only a clip.
#[test]
fn a_graph_at_rest_names_the_sequences_of_its_start_states() {
    let seq = |name: &str| {
        let kind = NodeKind::Sequence {
            sequence: name.into(),
        };
        node("BGSGamebryoSequenceGenerator", name, kind)
    };
    let machine = |states| {
        let kind = NodeKind::StateMachine(StateMachine {
            start_state: 0,
            states,
            wildcard: Vec::new(),
            self_transition: 0,
            sync_variable: None,
        });
        node("hkbStateMachine", "Root", kind)
    };
    let graph = |nodes| BehaviorGraph {
        name: "g".into(),
        root: Some(0),
        events: vec!["end".into(), "Spin".into()],
        nodes,
        ..BehaviorGraph::default()
    };
    let rest = |g: BehaviorGraph| {
        let g = BehaviorGraph::parse(&write_behavior(&g)).unwrap();
        Project::new(character("Male"), vec![("Behaviors\\Root.hkx".into(), g)]).rest_sequences()
    };
    // Waiting for `Spin`, in a state that plays a clip: nothing.
    let wheel = graph(vec![
        machine(vec![
            state(0, "Idle", 1, vec![on(1, 1)]),
            state(1, "Spinning", 2, Vec::new()),
        ]),
        clip(
            "Still",
            "Animations\\Idle.hkx",
            ClipMode::Looping,
            Vec::new(),
        ),
        seq("Sparks"),
    ]);
    assert_eq!(rest(wheel), [Vec::<String>::new()]);
    // An intro that ends in a blend of two: both play, after the intro.
    let intro = graph(vec![
        machine(vec![
            state(
                0,
                "Intro",
                1,
                vec![Transition {
                    blend: Some(0.5),
                    ..on(0, 1)
                }],
            ),
            state(1, "Loop", 2, vec![on(1, 0)]),
        ]),
        seq("mIntro"),
        node(
            "hkbBlenderGenerator",
            "Both",
            NodeKind::Blender(Blender {
                blend_parameter: 0.0,
                min_cyclic: 0.0,
                max_cyclic: 1.0,
                sync_master: -1,
                flags: 0,
                children: vec![child(3, 1.0), child(4, 1.0), child(5, 0.0)],
            }),
        ),
        seq("Waiting"),
        seq("UVanim"),
        seq("Silent"),
    ]);
    let stages = rest(intro);
    assert_eq!(stages, [vec!["mIntro"], vec!["Waiting", "UVanim"]]);
}

/// The grindstone's shape: a clip and a sequence blended, the sequence
/// with no weight.
#[test]
fn a_sequence_blended_with_a_clip_at_no_weight_plays() {
    let blend = node(
        "hkbBlenderGenerator",
        "Blend00",
        NodeKind::Blender(Blender {
            blend_parameter: 1.0,
            min_cyclic: 0.0,
            max_cyclic: 1.0,
            sync_master: -1,
            flags: 8,
            children: vec![child(1, 1.0), child(2, 0.0)],
        }),
    );
    let spin = clip(
        "Spin",
        "Animations\\male\\Idle.hkx",
        ClipMode::Looping,
        Vec::new(),
    );
    let seq = NodeKind::Sequence {
        sequence: "Sparks".into(),
    };
    let seq = node("BGSGamebryoSequenceGenerator", "Sparks", seq);
    let p = bare(vec![blend, spin, seq], Vec::new(), Vec::new());
    let played = |asked: bool| {
        let mut i = Instance::new(&p);
        if asked {
            i.play_weightless_sequences();
        }
        i.update(&p, 0.1);
        assert_eq!(i.clips().len(), 1);
        i.sequences(&p)
    };
    assert_eq!(played(true), ["Sparks"]);
    assert!(played(false).is_empty());
}

#[test]
fn an_event_s_text_is_read_and_comes_with_it_when_raised() {
    let mut g = graph();
    let root = g.root.unwrap() as usize;
    let NodeKind::StateMachine(sm) = &mut g.nodes[root].kind else {
        panic!("root");
    };
    let event = MOVE_STOP;
    sm.states[1].enter_events = vec![event, event];
    sm.states[1].enter_payloads = vec![(event, "AnimObjectAxe".into())];
    sm.states[1].exit_events = vec![event];
    let back = BehaviorGraph::parse(&write_behavior(&g)).unwrap();
    let NodeKind::StateMachine(read) = &back.node(back.root.unwrap()).unwrap().kind else {
        panic!("root");
    };
    let moving = &read.states[1];
    // Both events of that id have the one text written.
    assert_eq!(
        moving.enter_payloads[0],
        (event, "AnimObjectAxe".to_owned())
    );
    assert!(moving.exit_payloads.is_empty());

    let mut p = Project::new(character(""), vec![("Behaviors\\Root.hkx".into(), back)]);
    (0..7).for_each(|i| p.set_length(i, 1.0));
    let mut run = Instance::new(&p);
    run.update(&p, 0.0);
    assert!(run.payloads().is_empty());
    run.set_named(&p, "Speed", 100.0);
    assert!(run.send_named(&p, "moveStart"));
    run.update(&p, 0.1);
    let told: Vec<&str> = run.payloads().iter().map(|x| x.1.as_str()).collect();
    assert_eq!(told.first(), Some(&"AnimObjectAxe"));
    run.update(&p, 0.1);
    assert!(run.payloads().is_empty(), "told once");
}

#[test]
fn a_loops_end_trigger_does_not_fire_as_it_starts() {
    let walk = clip(
        "Walk",
        "Animations\\male\\Walk.hkx",
        ClipMode::Looping,
        vec![ClipTrigger {
            local_time: 0.0,
            event: 0,
            relative_to_end: true,
        }],
    );
    let p = bare(vec![walk], Vec::new(), vec!["FootDown".into()]);
    let mut a = Instance::new(&p);
    a.update(&p, 0.0);
    assert!(a.raised().is_empty(), "{:?}", a.raised());
    // A whole lap on, it does.
    let raised = (0..600).any(|_| {
        a.update(&p, 1.0 / 30.0);
        a.raised() == [0]
    });
    assert!(raised);
}
