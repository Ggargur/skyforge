use sky_conditions::{Against, Param};
use sky_nif::{Key, KeyGroup, KeyTangents, KeyType};
use sky_records::condition::{Operator, RunOn};

use super::*;

fn id(n: u32) -> GlobalFormId {
    GlobalFormId::new(0, n)
}

fn cond(function: u16, p: [Param; 2], op: Operator, value: f32) -> Cond {
    Cond {
        function,
        operator: Some(op),
        or: false,
        against: Against::Float(value),
        params: p,
        run_on: RunOn::Subject,
        reference: None,
        param3: -1,
        swap_subject_target: false,
        link_keyword: None,
    }
}

fn shot(name: &str, action: u32, flags: u32, min: f32, max: f32) -> Arc<Shot> {
    Arc::new(Shot {
        name: name.into(),
        action,
        target: 2,
        flags,
        rate: 0.5,
        min,
        max,
        path: Some(Arc::new(CamPath {
            rest: Vec3::new(100.0, -50.0, 0.0),
            ..CamPath::default()
        })),
        ..Shot::default()
    })
}

fn node(n: u32, conditions: Vec<Cond>, shots: &[&Arc<Shot>]) -> Node {
    Node {
        edid: String::new(),
        id: id(n),
        conditions,
        shots: shots.iter().map(|&s| Arc::clone(s)).collect(),
    }
}

struct Nothing;
impl Queries for Nothing {}

fn pick(tree: &CameraTree, first_person: bool, free: f32, graph: Option<f32>) -> Option<String> {
    let mut inner = Nothing;
    let graph = move |_: &str| graph;
    let ray = move |_: Vec3, dir: Vec3, _: f32| (dir.x > 0.5).then_some(free);
    let mut q = CameraQueries {
        inner: &mut inner,
        killer: id(1),
        victim: id(2),
        killer_at: (Vec3::ZERO, 0.0),
        victim_at: (Vec3::X * 80.0, std::f32::consts::PI),
        first_person,
        graph: &graph,
        ray: &ray,
        rng: &mut Rng::new(1),
    };
    let who = Subjects {
        subject: Some(id(1)),
        target: Some(id(2)),
    };
    Some(tree.pick(who, &mut q)?[0].name.clone())
}

/// The masters' shape: a paired node, its first person leaf, a leaf that
/// needs room in front and one that always passes.
#[test]
fn the_first_leaf_that_passes_and_a_question_without_answer_fails() {
    use Operator::{Equal, GreaterOrEqual};
    let none = [Param::None, Param::None];
    let graph = [Param::String("Is3rdPKillOnly".into()), Param::None];
    let fp = shot("first", 0, FIRST_PERSON, 0.0, 1.0);
    let front = shot("front", 0, 0, 0.0, 1.0);
    let last = shot("failsafe", 0, 0, 0.0, 1.0);
    // Listed out of order: the previous links order them.
    let tree = CameraTree::from_nodes(vec![
        (
            node(10, vec![cond(313, none.clone(), Equal, 1.0)], &[]),
            id(0),
            id(0),
        ),
        (node(13, vec![], &[&last]), id(10), id(12)),
        (
            node(
                12,
                vec![cond(518, none.clone(), GreaterOrEqual, 150.0)],
                &[&front],
            ),
            id(10),
            id(11),
        ),
        (
            node(
                11,
                vec![
                    cond(391, none.clone(), Equal, 1.0),
                    cond(675, graph, Equal, 0.0),
                ],
                &[&fp],
            ),
            id(10),
            id(0),
        ),
    ]);
    let name = |f, free, g| pick(&tree, f, free, g);
    assert_eq!(name(true, 500.0, Some(0.0)).as_deref(), Some("first"));
    assert_eq!(name(true, 500.0, None).as_deref(), Some("front"));
    assert_eq!(name(true, 500.0, Some(1.0)).as_deref(), Some("front"));
    assert_eq!(name(false, 500.0, Some(0.0)).as_deref(), Some("front"));
    assert_eq!(name(false, 100.0, None).as_deref(), Some("failsafe"));
}

#[test]
fn a_tree_that_loops_ends() {
    let tree = CameraTree::from_nodes(vec![
        (node(10, vec![], &[]), id(0), id(0)),
        (node(11, vec![], &[]), id(10), id(0)),
        (node(10, vec![], &[]), id(11), id(0)),
    ]);
    assert_eq!(pick(&tree, false, 0.0, None), None);
    assert_eq!(pick(&CameraTree::default(), false, 0.0, None), None);
}

#[test]
fn shots_change_at_the_blow_and_at_their_longest_and_give_the_view_back() {
    let shots = [
        shot("shoot", 0, 0, 0.25, 6.0),
        shot("slow", ACTION_HIT, 0, 1.0, 1.0),
        shot("end", ACTION_HIT, 0, 2.0, 5.0),
    ];
    let mut p = Playback::new(&shots).expect("shots");
    assert_eq!((p.shot().name.as_str(), p.rate()), ("shoot", 0.5));
    p.advance(2.0, false);
    assert_eq!(p.shot().name, "shoot");
    p.advance(0.1, true);
    assert_eq!(p.shot().name, "slow");
    p.advance(0.9, true);
    assert_eq!(p.shot().name, "slow");
    p.advance(0.2, true);
    assert_eq!(p.shot().name, "end");
    p.advance(1.0, true);
    assert!(!p.done(true), "not before the shortest time");
    p.advance(1.0, true);
    assert!(p.done(true) && !p.done(false));
    p.advance(3.0, true);
    assert!(p.done(false), "the last shot's longest");
    assert!(Playback::new(&[]).is_none());
}

#[test]
fn the_camera_stands_in_the_killers_frame_and_stops_at_walls() {
    let p = Playback::new(&[shot("s", 0, 0, 0.0, 1.0)]).expect("shot");
    assert!(p.takes_view());
    let attacker = (Vec3::ZERO, std::f32::consts::FRAC_PI_2);
    let victim = (Vec3::new(0.0, 80.0, 0.0), -std::f32::consts::FRAC_PI_2);
    let (at, look) = p.view(attacker, victim, &|_, _, _| None).expect("a view");
    // Facing +y: its right is +x, behind it -y.
    let up = Vec3::Z * ORIGIN_HEIGHT;
    assert!(
        at.distance(Vec3::new(100.0, -50.0, 0.0) + up) < 0.01,
        "{at}"
    );
    assert!(look.distance(victim.0 + up) < 0.01, "{look}");
    let (near, _) = p
        .view(attacker, victim, &|_, _, _| Some(80.0))
        .expect("a view");
    assert!((near.distance(look) - (80.0 - WALL_GAP)).abs() < 0.01);
    // A wall on the camera's side, nearer than a body: it goes up and
    // over rather than into the one it looks at.
    let side = (at - look).normalize();
    let walled = |_: Vec3, dir: Vec3, _: f32| (dir.dot(side) > 0.99).then_some(12.0);
    let (over, _) = p.view(attacker, victim, &walled).expect("a view");
    assert!(over.distance(look) >= MIN_DISTANCE, "{over}");
    assert!(over.z > look.z + 20.0, "{over}");
    // Shut in all round, it takes the most room there is.
    let shut = |_: Vec3, dir: Vec3, _: f32| Some(if dir.z > 0.9 { 30.0 } else { 12.0 });
    let (most, _) = p.view(attacker, victim, &shut).expect("a view");
    assert!(
        (most.distance(look) - (30.0 - WALL_GAP)).abs() < 0.01,
        "{most}"
    );
    let fp = Playback::new(&[shot("1st", 0, FIRST_PERSON, 0.0, 1.0)]).expect("shot");
    assert!(!fp.takes_view());
}

#[test]
fn a_models_keys_move_the_camera() {
    let key = |time, x: f32| Key {
        time,
        value: [x, 0.0, 0.0],
        tangents: KeyTangents::None,
    };
    let path = CamPath {
        keys: KeyGroup {
            interpolation: KeyType::Linear,
            keys: vec![key(0.0, 10.0), key(2.0, 30.0)],
        },
        rest: Vec3::ONE,
        fov_y: None,
    };
    assert_eq!(path.at(1.0).x, 20.0);
    assert_eq!(path.at(1e30).x, 30.0);
    assert!(path.at(f32::NAN).is_finite());
    assert_eq!(CamPath::default().at(1.0), Vec3::ZERO);
}

/// The two face each other, a wall to the killer's left: the area is that
/// of the actor asked about, so the victim's right is the walled one.
#[test]
fn the_free_area_is_that_of_the_actor_asked_about() {
    let ray = |_: Vec3, dir: Vec3, _: f32| (dir.y > 0.5).then_some(40.0);
    let mut q = CameraQueries {
        inner: &mut Nothing,
        killer: id(1),
        victim: id(2),
        killer_at: (Vec3::ZERO, 0.0),
        victim_at: (Vec3::X * 80.0, std::f32::consts::PI),
        first_person: false,
        graph: &|_| None,
        ray: &ray,
        rng: &mut Rng::new(1),
    };
    assert_eq!(q.vats_area_free(id(1), Side::Left), Some(40.0));
    assert_eq!(q.vats_area_free(id(1), Side::Right), Some(AREA_REACH));
    assert_eq!(q.vats_area_free(id(2), Side::Right), Some(40.0));
    assert_eq!(q.vats_area_free(id(2), Side::Left), Some(AREA_REACH));
    assert_eq!(q.vats_area_free(id(3), Side::Left), None);
}

/// A mod's model may put the camera on, or next to, what it looks at:
/// no panic, walled or not.
#[test]
fn a_camera_at_what_it_looks_at_does_not_panic() {
    for off in [0.0, 1e-6, 0.5, 1e30, f32::NAN] {
        let mut s = (*shot("s", 0, 0, 0.0, 1.0)).clone();
        s.location = 2;
        s.path = Some(Arc::new(CamPath {
            rest: Vec3::new(0.0, off, 0.0),
            ..CamPath::default()
        }));
        let p = Playback::new(&[Arc::new(s)]).expect("shot");
        let at = |ray: &dyn Fn(Vec3, Vec3, f32) -> Option<f32>| {
            p.view((Vec3::ZERO, 0.0), (Vec3::X * 80.0, 0.0), ray)
        };
        for hit in [None, Some(0.0), Some(f32::NAN)] {
            if let Some((eye, _)) = at(&|_, _, _| hit) {
                assert!(eye.is_finite(), "{off}");
            }
        }
    }
}

/// The look is at the posed torso of the target, between the two by the
/// shot's percent, and the camera stays where it was: a torso out of all
/// reach of its actor is not believed.
#[test]
fn a_posed_torso_turns_the_look_and_not_the_camera() {
    let p = Playback::new(&[shot("a", 0, 0, 1.0, 5.0)]).expect("shot");
    let stand = |x: f32, torso: Option<Vec3>| Stand {
        feet: Vec3::X * x,
        yaw: 0.0,
        torso,
    };
    let view = |torso| {
        let (killer, victim) = (stand(0.0, None), stand(80.0, torso));
        p.view(killer, victim, &|_, _, _| None).expect("a view")
    };
    let (at, look) = view(None);
    let down = Vec3::new(90.0, 10.0, 12.0);
    assert_eq!(view(Some(down)), (at, down));
    for bad in [Vec3::splat(f32::NAN), Vec3::splat(1e30), Vec3::X * 2000.0] {
        assert_eq!(view(Some(bad)), (at, look), "{bad}");
    }
}
