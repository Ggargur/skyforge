//! Packages and navmeshes read from a synthetic plugin, and the AI glue's
//! answers from the records (no script runtime).

use glam::Vec3;
use sky_ai::package::TreeNode;
use sky_ai::{AiHost, Location, ProcedureKind, Target};
use sky_conditions::Param;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::ai::{GameHost, RefCache, load_navmesh, load_package};
use sky_physics::Gait;
use sky_records::FormRef;
use sky_records::condition::RunOn;
use sky_records::navmesh::{EdgeLink, NavTriangle, TRI_EDGE_LINK, encode_nvnm};
use sky_world::testutil::{gid, world_of};

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// `Sandbox` template: Travel then Sandbox; default location near the
/// editor location, radius 512.
fn template() -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr("Sandbox"));
    b.extend(sub(b"PKDT", &[0, 0, 0, 0, 19, 0, 2, 0, 0, 0, 0, 0]));
    b.extend(sub(b"PKCU", &u32s(&[1, 0, 10])));
    b.extend(sub(b"ANAM", &zstr("Location")));
    b.extend(sub(b"PLDT", &u32s(&[3, 0, 512])));
    b.extend(sub(b"UNAM", &[0]));
    b.extend(sub(b"XNAM", &[0x20]));
    b.extend(sub(b"ANAM", &zstr("Procedure")));
    b.extend(sub(b"CITC", &u32s(&[0])));
    b.extend(sub(b"PNAM", &zstr("Travel")));
    b.extend(sub(b"ANAM", &zstr("Procedure")));
    b.extend(sub(b"CITC", &u32s(&[0])));
    b.extend(sub(b"PNAM", &zstr("Sandbox")));
    // While it sandboxes, no idle chatter.
    b.extend(sub(
        b"PFO2",
        &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0],
    ));
    record(b"PACK", 0, 0x900, &b)
}

/// An instance of the template near reference 0x910, 22:00 for 8 hours,
/// running (preferred speed flag set, speed 2).
fn instance() -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr("InnkeeperSandbox"));
    b.extend(sub(b"PKDT", &[0, 0x20, 0, 0, 18, 0, 2, 0, 0, 0, 0, 0]));
    b.extend(sub(
        b"PSDT",
        &[0xff, 0xff, 0, 22, 0xff, 0, 0, 0, 0xe0, 1, 0, 0],
    ));
    b.extend(sub(b"PKCU", &u32s(&[1, 0x900, 10])));
    b.extend(sub(b"ANAM", &zstr("Location")));
    b.extend(sub(b"PLDT", &u32s(&[0, 0x910, 100])));
    b.extend(sub(b"ANAM", &zstr("SingleRef")));
    b.extend(sub(b"PTDA", &u32s(&[0, 0x911, 0])));
    b.extend(sub(b"UNAM", &[0]));
    b.extend(sub(b"UNAM", &[1]));
    b.extend(sub(b"XNAM", &[0x20]));
    record(b"PACK", 0, 0x901, &b)
}

/// A package with a condition (`GetIsID`).
fn conditional() -> Vec<u8> {
    let mut ctda = vec![0u8; 32];
    ctda[4..8].copy_from_slice(&1f32.to_le_bytes());
    ctda[8..10].copy_from_slice(&72u16.to_le_bytes());
    let mut b = sub(b"EDID", &zstr("Conditional"));
    b.extend(sub(b"PKDT", &[0, 0, 0, 0, 18, 0, 0, 0, 0, 0, 0, 0]));
    b.extend(sub(b"CTDA", &ctda));
    b.extend(sub(b"PKCU", &u32s(&[0, 0x900, 10])));
    record(b"PACK", 0, 0x902, &b)
}

/// A template shaped like vanilla's `CWPatrolAndGuardContestedHold`: a
/// `Simultaneous` root whose `Guard` reads a location near the linked
/// reference with keyword 0x960 (data input 17, set on the template, as
/// a value of the instance) and whose `Patrol` starts at the
/// `PathStart` target, the linked reference without a keyword (data
/// input 12, a value of the template only).
fn patrol_template() -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr("PatrolAndGuard"));
    b.extend(sub(b"PKDT", &[0, 0, 0, 0, 19, 0, 2, 0, 0, 0, 0, 0]));
    b.extend(sub(b"PKCU", &u32s(&[2, 0, 10])));
    b.extend(sub(b"ANAM", &zstr("SingleRef")));
    b.extend(sub(b"PTDA", &u32s(&[3, 0, 0])));
    b.extend(sub(b"ANAM", &zstr("Location")));
    b.extend(sub(b"PLDT", &u32s(&[6, 0x960, 1000])));
    b.extend(sub(b"UNAM", &[12]));
    b.extend(sub(b"UNAM", &[17]));
    b.extend(sub(b"XNAM", &[0x20]));
    b.extend(sub(b"ANAM", &zstr("Simultaneous")));
    b.extend(sub(b"CITC", &u32s(&[0])));
    b.extend(sub(b"PRCB", &u32s(&[2, 0])));
    b.extend(sub(b"ANAM", &zstr("Procedure")));
    b.extend(sub(b"CITC", &u32s(&[0])));
    b.extend(sub(b"PNAM", &zstr("Guard")));
    b.extend(sub(b"FNAM", &u32s(&[0])));
    b.extend(sub(b"PKC2", &[17]));
    b.extend(sub(b"ANAM", &zstr("Procedure")));
    b.extend(sub(b"CITC", &u32s(&[0])));
    b.extend(sub(b"PNAM", &zstr("Patrol")));
    b.extend(sub(b"FNAM", &u32s(&[0])));
    b.extend(sub(b"PKC2", &[12]));
    b.extend(sub(b"PKC2", &[255]));
    record(b"PACK", 0, 0x940, &b)
}

/// An instance of [`patrol_template`] that sets only the `Guard`'s
/// location (input 17), as vanilla's `CWPatrolAndGuardWhileHoldContested`.
fn patrol_instance() -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr("PatrolAndGuardWhileContested"));
    b.extend(sub(b"PKDT", &[0, 0, 0, 0, 18, 0, 2, 0, 0, 0, 0, 0]));
    b.extend(sub(b"PKCU", &u32s(&[1, 0x940, 10])));
    b.extend(sub(b"ANAM", &zstr("Location")));
    b.extend(sub(b"PLDT", &u32s(&[6, 0x960, 1000])));
    b.extend(sub(b"UNAM", &[17]));
    b.extend(sub(b"XNAM", &[0x20]));
    record(b"PACK", 0, 0x941, &b)
}

/// The sit template's tree: `Sit`, then `Sit` beside a `Wait` (its timer),
/// as vanilla's `SitTarget`; the instance sits at its linked reference
/// (vanilla's `WhiterunGuardhouseActivity`).
fn sit_package() -> Vec<u8> {
    let mut t = sub(b"EDID", &zstr("SitTarget"));
    t.extend(sub(b"PKDT", &[0, 0, 0, 0, 19, 0, 2, 0, 0, 0, 0, 0]));
    t.extend(sub(b"PKCU", &u32s(&[1, 0, 10])));
    t.extend(sub(b"ANAM", &zstr("SingleRef")));
    t.extend(sub(b"PTDA", &u32s(&[2, 0, 0])));
    t.extend(sub(b"UNAM", &[16]));
    t.extend(sub(b"XNAM", &[0x20]));
    for (name, inputs) in [
        ("Sequence", &[][..]),
        ("Sit", &[16u8][..]),
        ("Simultaneous", &[]),
        ("Sit", &[16]),
        ("Wait", &[3, 4]),
    ] {
        if name == "Sequence" || name == "Simultaneous" {
            t.extend(sub(b"ANAM", &zstr(name)));
            t.extend(sub(b"CITC", &u32s(&[0])));
            t.extend(sub(b"PRCB", &u32s(&[2, 0])));
            continue;
        }
        t.extend(sub(b"ANAM", &zstr("Procedure")));
        t.extend(sub(b"CITC", &u32s(&[0])));
        t.extend(sub(b"PNAM", &zstr(name)));
        t.extend(sub(b"FNAM", &u32s(&[1])));
        for &i in inputs {
            t.extend(sub(b"PKC2", &[i]));
        }
    }
    let mut i = sub(b"EDID", &zstr("GuardhouseActivity"));
    i.extend(sub(b"PKDT", &[0, 0, 0, 0, 18, 0, 2, 0, 0, 0, 0, 0]));
    i.extend(sub(b"PKCU", &u32s(&[1, 0x942, 10])));
    i.extend(sub(b"ANAM", &zstr("SingleRef")));
    i.extend(sub(b"PTDA", &u32s(&[3, 0, 0])));
    i.extend(sub(b"UNAM", &[16]));
    i.extend(sub(b"XNAM", &[0x20]));
    [record(b"PACK", 0, 0x942, &t), record(b"PACK", 0, 0x943, &i)].concat()
}

/// A one-procedure package reading a linked-reference target (and the
/// "no input" index 255), as a `Follow` or `Activate` template; and a
/// `Sequence[Activate, Wait]` (vanilla's `CarryAndKeepItem`).
fn target_packages() -> Vec<u8> {
    let one = |id: u32, procedure: &str| {
        let mut b = sub(b"EDID", &zstr(procedure));
        b.extend(sub(b"PKDT", &[0, 0, 0, 0, 19, 0, 2, 0, 0, 0, 0, 0]));
        b.extend(sub(b"PKCU", &u32s(&[1, 0, 10])));
        b.extend(sub(b"ANAM", &zstr("SingleRef")));
        b.extend(sub(b"PTDA", &u32s(&[3, 0, 0])));
        b.extend(sub(b"UNAM", &[16]));
        b.extend(sub(b"XNAM", &[0x20]));
        b.extend(sub(b"ANAM", &zstr("Procedure")));
        b.extend(sub(b"CITC", &u32s(&[0])));
        b.extend(sub(b"PNAM", &zstr(procedure)));
        b.extend(sub(b"FNAM", &u32s(&[1])));
        b.extend(sub(b"PKC2", &[16]));
        b.extend(sub(b"PKC2", &[255]));
        record(b"PACK", 0, id, &b)
    };
    let mut carry = sub(b"EDID", &zstr("CarryAndKeep"));
    carry.extend(sub(b"PKDT", &[0, 0, 0, 0, 19, 0, 2, 0, 0, 0, 0, 0]));
    carry.extend(sub(b"PKCU", &u32s(&[1, 0, 10])));
    carry.extend(sub(b"XNAM", &[0x20]));
    carry.extend(sub(b"ANAM", &zstr("Sequence")));
    carry.extend(sub(b"CITC", &u32s(&[0])));
    carry.extend(sub(b"PRCB", &u32s(&[2, 0])));
    for name in ["Activate", "Wait"] {
        carry.extend(sub(b"ANAM", &zstr("Procedure")));
        carry.extend(sub(b"CITC", &u32s(&[0])));
        carry.extend(sub(b"PNAM", &zstr(name)));
        carry.extend(sub(b"FNAM", &u32s(&[1])));
    }
    [
        one(0x944, "Follow"),
        one(0x945, "Patrol"),
        record(b"PACK", 0, 0x946, &carry),
    ]
    .concat()
}

/// A `CTDA`: `function` `== 1` with first parameter `p1` (`flags` 0x08: a
/// package input's index), run on `run_on` (6: the input `p3`).
fn ctda(flags: u8, function: u16, p1: u32, run_on: u32, p3: u32) -> Vec<u8> {
    let mut d = vec![flags, 0, 0, 0];
    d.extend(1f32.to_le_bytes());
    d.extend(u32::from(function).to_le_bytes());
    d.extend(u32s(&[p1, 0, run_on, 0, p3]));
    sub(b"CTDA", &d)
}

/// A tree whose first branch asks about the package's inputs: input 16
/// the linked reference, 17 the actor, 18 an alias, 19 a number.
fn asking_package() -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr("Asking"));
    b.extend(sub(b"PKDT", &[0, 0, 0, 0, 19, 0, 2, 0, 0, 0, 0, 0]));
    b.extend(sub(b"PKCU", &u32s(&[4, 0, 10])));
    for target in [[3, 0, 0], [6, 0, 0], [4, 7, 0]] {
        b.extend(sub(b"ANAM", &zstr("SingleRef")));
        b.extend(sub(b"PTDA", &u32s(&target)));
    }
    b.extend(sub(b"ANAM", &zstr("Int")));
    b.extend(sub(b"CNAM", &u32s(&[3])));
    for i in 16..20 {
        b.extend(sub(b"UNAM", &[i]));
    }
    b.extend(sub(b"XNAM", &[0x20]));
    b.extend(sub(b"ANAM", &zstr("Stacked")));
    b.extend(sub(b"CITC", &u32s(&[0])));
    b.extend(sub(b"PRCB", &u32s(&[2, 0])));
    b.extend(sub(b"ANAM", &zstr("Procedure")));
    b.extend(sub(b"CITC", &u32s(&[8])));
    b.extend(ctda(0x08, 650, 16, 6, 17));
    // `GetIsReference` of the alias input, and of the number.
    b.extend(ctda(0x08, 136, 18, 0, u32::MAX));
    b.extend(ctda(0x08, 136, 19, 0, u32::MAX));
    // `GetWithinDistance`: who and how far, both inputs.
    let mut near = ctda(0x08, 639, 18, 0, u32::MAX);
    near[22..26].copy_from_slice(&19u32.to_le_bytes());
    b.extend(near);
    b.extend(ctda(0, 353, 0, 6, 16));
    b.extend(ctda(0, 46, 0, 6, 18));
    b.extend(ctda(0, 612, 19, 0, u32::MAX));
    // Not one answered on an input: left as it is.
    b.extend(ctda(0, 45, 0, 6, 16));
    b.extend(sub(b"PNAM", &zstr("Patrol")));
    b.extend(sub(b"FNAM", &u32s(&[0])));
    b.extend(sub(b"PKC2", &[16]));
    b.extend(sub(b"ANAM", &zstr("Procedure")));
    b.extend(sub(b"CITC", &u32s(&[0])));
    b.extend(sub(b"PNAM", &zstr("Sandbox")));
    b.extend(sub(b"FNAM", &u32s(&[0])));
    record(b"PACK", 0, 0x947, &b)
}

#[test]
fn what_a_branch_asks_about_an_input_is_put_in_its_place() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let p = load_package(&w, gid(0x947)).expect("package");
    let tree = p.tree.expect("tree");
    let conditions = tree
        .nodes
        .iter()
        .find_map(|n| match n {
            TreeNode::Procedure { conditions, .. } if !conditions.is_empty() => Some(conditions),
            _ => None,
        })
        .expect("conditions");
    let [linked, leader, no_one, near, actor, dead, number, other] = &conditions[..] else {
        panic!("{conditions:?}");
    };
    assert_eq!(linked.run_on, RunOn::Subject);
    assert_eq!(linked.params[0], Param::Linked(None));
    assert_eq!(leader.params[0], Param::Alias(7));
    assert_eq!(no_one.params[0], Param::Packdata(19), "names nobody");
    assert_eq!(near.params, [Param::Alias(7), Param::Value(3.0)]);
    assert_eq!(
        (actor.run_on, actor.link_keyword),
        (RunOn::LinkedReference, None)
    );
    assert_eq!((dead.run_on, dead.param3), (RunOn::QuestAlias, 7));
    assert_eq!(number.params[0], Param::Value(3.0));
    assert_eq!(other.run_on, RunOn::PackageData);
}

/// A placed reference at `at`, linked to 0x911 without a keyword.
fn reference(id: u32, at: [f32; 3]) -> Vec<u8> {
    let mut b = sub(b"NAME", &u32s(&[0x7]));
    b.extend(sub(b"XLKR", &u32s(&[0, 0x911])));
    let mut data = Vec::new();
    for v in at.into_iter().chain([0.0; 3]) {
        data.extend(v.to_le_bytes());
    }
    b.extend(sub(b"DATA", &data));
    record(b"REFR", 0, id, &b)
}

fn navmesh() -> Vec<u8> {
    let nvnm = encode_nvnm(
        0x920,
        &[
            [0.0, 0.0, 0.0],
            [100.0, 0.0, 0.0],
            [100.0, 100.0, 0.0],
            [0.0, 100.0, 0.0],
        ],
        &[
            NavTriangle {
                vertices: [0, 1, 2],
                edges: [-1, -1, 1],
                flags: 0,
                cover: 0,
            },
            NavTriangle {
                vertices: [0, 2, 3],
                edges: [0, 0, -1],
                flags: TRI_EDGE_LINK << 1,
                cover: 0,
            },
        ],
        &[EdgeLink {
            kind: 0,
            navmesh: FormRef(0x931),
            triangle: 7,
        }],
    );
    record(b"NAVM", 0, 0x930, &sub(b"NVNM", &nvnm))
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 6, &[], None);
    f.extend(group(
        *b"PACK",
        0,
        &[
            template(),
            instance(),
            conditional(),
            patrol_template(),
            patrol_instance(),
            sit_package(),
            target_packages(),
            asking_package(),
        ]
        .concat(),
    ));
    // Loose references and navmesh: enough for record lookups by id.
    f.extend(group(
        *b"REFR",
        0,
        &[
            reference(0x910, [10.0, 20.0, 30.0]),
            reference(0x911, [1.0, 2.0, 3.0]),
        ]
        .concat(),
    ));
    f.extend(group(*b"NAVM", 0, &navmesh()));
    f
}

#[test]
fn a_package_takes_its_procedure_from_the_template_and_its_inputs_from_itself() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let p = load_package(&w, gid(0x901)).expect("package");
    assert_eq!(p.edid, "InnkeeperSandbox");
    assert_eq!(p.procedure, ProcedureKind::Sandbox);
    assert_eq!((p.schedule.hour, p.schedule.duration), (22, 480));
    let l = p.location.expect("location");
    assert_eq!(l.place, Location::NearReference(gid(0x910)));
    assert_eq!(l.radius, 100.0);
    assert_eq!(p.target, Some(Target::Reference(gid(0x911))));
    assert_eq!(p.gait, Gait::Run);
    let over = p.allow.interrupts;
    assert_eq!((over.set, over.clear), (0, 0x80));
    // The template alone: its own default input, any time.
    let t = load_package(&w, gid(0x900)).expect("template");
    assert_eq!(
        t.location.map(|l| (l.place, l.radius)),
        Some((Location::NearEditorLocation, 512.0))
    );
    assert_eq!(t.schedule.hour, -1);
    assert_eq!(t.gait, Gait::Walk);
    // Not a package.
    assert!(load_package(&w, gid(0x910)).is_none());
    assert!(load_package(&w, gid(0x999)).is_none());
}

/// Issue #81: ten Whiterun guards run `CWPatrolAndGuardWhileHoldContested`
/// because it is their only package and has no conditions. What it does
/// is the template's `Patrol`, from the `PathStart` input it reads (the
/// guard's linked reference: its post), not the first location value
/// (the `Guard` procedure's contested-hold link, which they lack).
#[test]
fn the_main_procedure_reads_its_own_data_inputs() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let p = load_package(&w, gid(0x941)).expect("package");
    assert_eq!(p.procedure, ProcedureKind::Patrol);
    assert_eq!(
        p.location.map(|l| l.place),
        Some(Location::NearLinkedReference(None))
    );
    assert_eq!(p.target, Some(Target::LinkedReference(None)));
    // The template on its own reads the same.
    let t = load_package(&w, gid(0x940)).expect("template");
    assert_eq!(
        t.location.map(|l| l.place),
        Some(Location::NearLinkedReference(None))
    );
}

/// The Whiterun guardhouse's two guards sit at their linked chairs (in
/// the guardhouse): the `Wait` beside the `Sit` only times it.
#[test]
fn a_wait_beside_another_procedure_is_not_the_main_one() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let p = load_package(&w, gid(0x943)).expect("package");
    assert_eq!(p.procedure, ProcedureKind::Sit);
    assert_eq!(p.target, Some(Target::LinkedReference(None)));
    assert_eq!(
        p.location.map(|l| l.place),
        Some(Location::NearLinkedReference(None))
    );
}

/// A target is the place only of procedures that happen there: a
/// `Follow` keeps its target and stays without a location; a `Patrol`
/// starts at it. A `Wait` that is a step of a `Sequence` is the main one.
#[test]
fn only_place_procedures_go_to_their_target() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let follow = load_package(&w, gid(0x944)).expect("follow");
    assert_eq!(follow.procedure, ProcedureKind::Follow);
    assert_eq!(follow.target, Some(Target::LinkedReference(None)));
    assert_eq!(follow.location, None);
    let patrol = load_package(&w, gid(0x945)).expect("patrol");
    assert_eq!(
        patrol.location.map(|l| l.place),
        Some(Location::NearLinkedReference(None))
    );
    let carry = load_package(&w, gid(0x946)).expect("carry");
    assert_eq!(carry.procedure, ProcedureKind::Wait);
}

#[test]
fn navmeshes_load_with_their_links_resolved() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let n = load_navmesh(&w, gid(0x930)).expect("navmesh");
    assert_eq!((n.vertices.len(), n.triangles.len()), (4, 2));
    assert_eq!(
        n.triangles[1].edges[1],
        sky_ai::Edge::Link {
            mesh: gid(0x931),
            triangle: 7
        }
    );
    assert!(load_navmesh(&w, gid(0x901)).is_none());
}

#[test]
fn without_scripts_the_records_answer_and_conditions_fail() {
    let w = world_of(vec![("Skyrim.esm", plugin())]).unwrap();
    let mut refs = RefCache::default();
    let mut host = GameHost {
        owners: None,
        world: &w,
        runtime: None,
        refs: &mut refs,
        ways: None,
        nav: None,
    };
    assert_eq!(
        host.position_of(gid(0x910)),
        Some(Vec3::new(10.0, 20.0, 30.0))
    );
    assert_eq!(host.position_of(gid(0x999)), None);
    assert_eq!(host.linked_reference(gid(0x910), None), Some(gid(0x911)));
    assert_eq!(host.linked_reference(gid(0x910), Some(gid(1))), None);
    let p = load_package(&w, gid(0x901)).expect("package");
    assert!(host.conditions_pass(gid(0x910), &p));
    let p = load_package(&w, gid(0x902)).expect("conditional package");
    assert_eq!(p.conditions.len(), 1);
    assert!(!host.conditions_pass(gid(0x910), &p));
}
