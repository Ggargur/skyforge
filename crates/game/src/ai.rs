//! Glue between the load order, the script runtime, the AI ([`sky_ai`])
//! and the renderer: packages and navmeshes read from records, the AI's
//! questions answered by the runtime (or the records, before scripts
//! run), package events sent to scripts, and moving actors handed to the
//! scene with their walk/run/idle blend.
//!
//! [`CellAi::read`] does the record work for one cell (its navmeshes and
//! the specs of its actors) and is `Send`, so it runs on the cell loader's
//! worker; [`AiDriver::add_cell`] only hands the result to the AI.
//!
//! TODO(unverified): without a script runtime a package with conditions
//! never runs (the conditions cannot be evaluated), so actors fall back to
//! their unconditional packages until scripts are up.

mod player_drive;
mod seated;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::{Mat4, Vec3};
use sky_ai::furniture::MarkerUse;
use sky_ai::package::{Choice, ProcTree, TreeBranch};
use sky_ai::{
    ActorSpec, Ai, AiConfig, AiEvent, AiHost, Frame, GameTime, Location, NavMeshData, NavWorld,
    Package, PackageLocation, ProcedureKind, Target, TickStats,
};
use sky_conditions::{Cond, Param};
use sky_hkx::graph::{ClipSample, Project};
use sky_loadorder::GlobalFormId;
use sky_physics::{CollisionWorld, PLAYER, PlayerConfig};
use sky_records::condition::RunOn;
use sky_records::package::{InterruptOverride, PackageSchedule};
use sky_records::{FormRef, Navm, Pack, RecordView};
use sky_render::{ActorRecipe, ClipMix};
use sky_runtime::{DefaultAction, PackagePhase, Runtime};
use sky_world::{ActorInstance, CellSpace, Transform, World};

use crate::adapt::{actor_key, actor_recipe, is_visible, model_matrix};
use crate::anim_objects;
use crate::animation::Animator;
use crate::audio::cues::{CueKind, sound_cue};
use crate::combat::RELEASE_EVENT;
use crate::combat::killmove;
use crate::combat::{PLAYER_HEIGHT, SIGHT_ASKS};
use crate::door_use::{DoorUse, InnerDoor, race_opens_doors};
use crate::flight::{AIR_MARKER, GROUND_REACH, MAX_PATROL_LEGS, Patrols, Route};
use crate::idles::{FurnitureAsk, IdleTree, project_behavior};
use crate::player_body::{PLAYER_KEY, VIEW_MODEL_KEY};
use crate::player_graph::{HAND_TORCH, PlayerAct, PlayerFrame, PlayerGraph};
use crate::root_motion::Offset;
use crate::routes::{Depths, walk_by};
use crate::sight::{Eye, Looked};
use crate::stream::grid_of;
use crate::travel::SpaceKey;

/// Longest `PKCU` template chain followed.
const MAX_TEMPLATE_DEPTH: usize = 4;

/// A schedule that allows any time (packages without `PSDT`).
const ANY_TIME: PackageSchedule = PackageSchedule {
    month: -1,
    day_of_week: -1,
    date: 0,
    hour: -1,
    minute: -1,
    unused: [0; 3],
    duration: 0,
};

/// A `PKC2` index that names no data input.
const NO_INPUT: u8 = 255;

/// One value of a `PACK`: the data input it fills, resolved.
#[derive(Debug, Clone, Copy)]
struct RawValue {
    index: Option<u8>,
    location: Option<sky_ai::PackageLocation>,
    target: Option<sky_ai::Target>,
    flag: Option<bool>,
    number: Option<f32>,
    topic: Option<sky_ai::GreetTopic>,
    /// The form a target selector names (`PTDA` "Object ID").
    object: Option<GlobalFormId>,
    /// The object type it names instead (`PTDA` "Object type").
    object_type: Option<u32>,
}

/// One branch of a procedure tree, owned.
#[derive(Debug, Clone)]
struct RawBranch {
    kind: String,
    children: u32,
    procedure: Option<String>,
    /// The data inputs (`PKC2`) the procedure reads.
    inputs: Vec<u8>,
    /// "Repeat when Complete" (`PRCB` flag 1, per xEdit).
    repeats: bool,
    conditions: Vec<Cond>,
    interrupts: InterruptOverride,
}

/// What one `PACK` record contributes, owned.
struct RawPackage {
    edid: String,
    flags: u32,
    preferred_speed: u8,
    schedule: Option<PackageSchedule>,
    combat_style: Option<GlobalFormId>,
    conditions: Vec<Cond>,
    template: Option<GlobalFormId>,
    values: Vec<RawValue>,
    branches: Vec<RawBranch>,
    /// Data input names (`UNAM`/`BNAM`).
    names: Vec<(u8, String)>,
}

fn read_raw(world: &World<'_>, id: GlobalFormId) -> Option<RawPackage> {
    world
        .with_record(id, |info, body| {
            if &info.signature.0 != b"PACK" {
                return None;
            }
            let p = Pack::decode(body, false).ok()?;
            let order = world.load_order();
            let resolve_ref = |r: FormRef| -> Option<GlobalFormId> {
                if r.is_null() {
                    None
                } else {
                    order.resolve(info.plugin, r.raw()).ok()
                }
            };
            let resolve = |raw: u32| resolve_ref(FormRef(raw));
            let values = p
                .inputs
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let (location, target) =
                        Package::inputs_of(std::iter::once(&v.value), &resolve);
                    RawValue {
                        index: p.input_indexes.get(i).copied(),
                        location,
                        target,
                        flag: match v.value {
                            sky_records::package::InputValue::Bool(b) => Some(b),
                            _ => None,
                        },
                        topic: match &v.value {
                            sky_records::package::InputValue::Other(s)
                                if &s.signature.0 == b"PDTO" =>
                            {
                                greet_topic(s.data, &resolve)
                            }
                            _ => None,
                        },
                        object: match v.value {
                            sky_records::package::InputValue::Target(t) if t.kind == 1 => {
                                resolve(t.target)
                            }
                            _ => None,
                        },
                        object_type: match v.value {
                            sky_records::package::InputValue::Target(t) if t.kind == 2 => {
                                Some(t.target)
                            }
                            _ => None,
                        },
                        number: match v.value {
                            sky_records::package::InputValue::Float(f) => Some(f),
                            sky_records::package::InputValue::Int(n) => Some(n as f32),
                            _ => None,
                        },
                    }
                })
                .collect();
            let g = p.general;
            Some(RawPackage {
                branches: p
                    .branches
                    .iter()
                    .map(|b| RawBranch {
                        kind: b.kind.to_string(),
                        children: b.root.map_or(0, |r| r.0),
                        procedure: b.procedure.as_deref().map(str::to_owned),
                        inputs: b.inputs.clone(),
                        repeats: b.root.is_some_and(|r| r.1 & 1 != 0),
                        interrupts: b.interrupts,
                        conditions: b
                            .conditions
                            .iter()
                            .map(|c| Cond::resolve(c, resolve_ref))
                            .collect(),
                    })
                    .collect(),
                names: p
                    .definitions
                    .iter()
                    .filter_map(|d| Some((d.index, d.name.as_deref()?.to_owned())))
                    .collect(),
                edid: p.edid.to_string(),
                flags: g.map_or(0, |g| g.flags),
                preferred_speed: g.map_or(0, |g| g.preferred_speed),
                schedule: p.schedule,
                combat_style: p.combat_style.and_then(resolve_ref),
                conditions: p
                    .conditions
                    .iter()
                    .map(|c| Cond::resolve(c, resolve_ref))
                    .collect(),
                template: p.template.and_then(|t| resolve_ref(t.template)),
                values,
            })
        })?
        .ok()
        .flatten()
}

/// The condition functions asked about an input that can be answered
/// once it is bound: `GetActorValue`, `GetDisabled`, `GetDead`,
/// `GetIsID`, `IsActor`, `IsLinkedTo`, `GetWithinDistance`. The others run on a package input
/// in the masters' branches stay unanswered.
const ON_INPUT: [u16; 7] = [14, 35, 46, 72, 353, 639, 650];

/// Puts what `c` asks about the package's own inputs (`chain`, instance
/// first) in its place, where the condition can be answered: the run-on
/// of an input naming a reference, the linked reference, the actor or an
/// alias; the input parameter of the functions that name one likewise; `GetNumericPackageData`'s value
/// (0 for an input without a number: CK wiki "GetNumericPackageData").
/// Inputs of other kinds (an object type, a list) are left as they are.
fn bind_inputs(c: &mut Cond, chain: &[&[RawValue]]) {
    let input = |i: i32| {
        let index = Some(u8::try_from(i).ok()?);
        chain
            .iter()
            .find_map(|values| values.iter().rev().find(|v| v.index == index))
    };
    if c.function == 612
        && let Param::Number(i) = c.params[0]
    {
        let value = input(i).and_then(|v| v.number.or(v.flag.map(f32::from)));
        c.params[0] = Param::Value(value.unwrap_or(0.0));
    }
    // `GetDistance` (1), `GetIsReference` (136), `GetWithinDistance`
    // (639) and `IsLinkedTo` (650) name an input.
    if matches!(c.function, 1 | 136 | 639 | 650)
        && let Param::Packdata(i) = c.params[0]
    {
        c.params[0] = match input(i).and_then(|v| v.target) {
            Some(Target::Reference(r)) => Param::Form(Some(r)),
            Some(Target::LinkedReference(kw)) => Param::Linked(kw),
            Some(Target::Alias(a)) => Param::Alias(a),
            _ => Param::Packdata(i),
        };
        // The distance of `GetWithinDistance` then names an input too.
        // TODO(unverified): xEdit types it a number; read off the
        // masters, where each such value is the index of a number input.
        if c.function == 639
            && !matches!(c.params[0], Param::Packdata(_))
            && let Param::Number(n) = c.params[1]
            && let Some(distance) = input(n).and_then(|v| v.number)
        {
            c.params[1] = Param::Value(distance);
        }
    }
    if c.run_on == RunOn::PackageData && ON_INPUT.contains(&c.function) {
        match input(c.param3).and_then(|v| v.target) {
            Some(Target::Reference(r)) => {
                c.run_on = RunOn::Reference;
                c.reference = Some(r);
            }
            Some(Target::LinkedReference(kw)) => {
                c.run_on = RunOn::LinkedReference;
                c.link_keyword = kw;
            }
            Some(Target::SelfRef) => c.run_on = RunOn::Subject,
            Some(Target::Alias(a)) => {
                c.run_on = RunOn::QuestAlias;
                c.param3 = a;
            }
            _ => {}
        }
    }
}

/// The location and target the main procedure reads (see
/// [`sky_ai::package`]): its data inputs looked up in `values` (later
/// values override earlier ones), else the first location and target
/// values of the instance, then of the templates (`chain`, instance
/// first).
fn place_and_target(
    main: Option<&str>,
    reads: &[u8],
    chain: &[&[RawValue]],
) -> (Option<sky_ai::PackageLocation>, Option<sky_ai::Target>) {
    let by_index = |index: u8| {
        chain
            .iter()
            .find_map(|values| values.iter().rev().find(|v| v.index == Some(index)))
    };
    let read: Vec<RawValue> = reads
        .iter()
        .filter(|&&i| i != NO_INPUT)
        .filter_map(|&i| by_index(i).copied())
        .collect();
    let location = read.iter().find_map(|v| v.location);
    let target = read.iter().find_map(|v| v.target);
    if location.is_some() || target.is_some() {
        let at_target = main.is_some_and(sky_ai::package::target_is_place);
        return (
            location.or_else(|| target.filter(|_| at_target).and_then(Package::location_at)),
            target,
        );
    }
    let first = |f: &dyn Fn(&RawValue) -> bool| {
        chain
            .iter()
            .find_map(|values| values.iter().find(|v| f(v)).copied())
    };
    (
        first(&|v| v.location.is_some()).and_then(|v| v.location),
        first(&|v| v.target.is_some()).and_then(|v| v.target),
    )
}

/// What the data inputs `reads` allow, by their names (`names`) and
/// values (`chain`, instance first): "Allow Sleeping", "Allow Idle
/// Markers", "Allow Sitting"/"Allow Furniture", "Allow Special
/// Furniture", "Repeatable?". Inputs
/// not read keep [`sky_ai::procedure::Allow`]'s defaults.
fn allow_of(
    reads: &[u8],
    names: &[(u8, String)],
    chain: &[&[RawValue]],
) -> sky_ai::procedure::Allow {
    let value_of = |i: u8| {
        chain
            .iter()
            .find_map(|values| values.iter().rev().find(|v| v.index == Some(i)))
    };
    let mut allow = sky_ai::procedure::Allow::default();
    for &i in reads.iter().filter(|&&i| i != NO_INPUT) {
        let Some((_, name)) = names.iter().find(|(n, _)| *n == i) else {
            continue;
        };
        let Some(value) = value_of(i).and_then(|v| v.flag) else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        if name.contains("delete") {
            continue;
        }
        // The templates spell one input with and without spaces
        // ("Allow Sitting", "AllowSitting", "RideHorseIfPossible").
        let joined = name.replace(' ', "");
        if joined.contains("ridehorse") {
            allow.ride = value;
            continue;
        }
        if joined.starts_with("allowsleeping") {
            allow.sleeping = value;
        } else if joined.starts_with("allowidlemarkers") {
            allow.idle_markers = value;
        } else if joined.starts_with("allowspecialfurniture") {
            allow.special = value;
        } else if joined.starts_with("allowsitting") || joined.starts_with("allowfurniture") {
            allow.furniture = value;
        } else if name.starts_with("repeatable") {
            allow.repeat = value;
        } else if name.starts_with("static pathing") {
            allow.static_path = value;
        }
    }
    // A follow's radii, in whole units within a cell. They are found by
    // name: the vanilla follow lists its minimum twice and no maximum.
    let radius = |wanted: &str| {
        let (i, _) = names
            .iter()
            .find(|(_, n)| n.to_ascii_lowercase().starts_with(wanted))?;
        let n = value_of(*i)?.number?;
        (0.0..=4096.0).contains(&n).then_some((*i, n as u16))
    };
    allow.follow = radius("min radius")
        .zip(radius("max radius"))
        .filter(|((i, near), (_, far))| reads.contains(i) && near <= far)
        .map(|((_, near), (_, far))| (near, far));
    allow
}

/// A `Patrol`'s "Start At Nearest?", the fourth input it reads (CK wiki
/// "Patrol (Procedure)", `StartAtNearestPoint`).
fn starts_at_nearest(reads: &[u8], chain: &[&[RawValue]]) -> bool {
    let Some(&index) = reads.get(3) else {
        return false;
    };
    chain
        .iter()
        .find_map(|values| values.iter().rev().find(|v| v.index == Some(index)))
        .and_then(|v| v.flag)
        .unwrap_or(false)
}

/// An `Escort`'s waiting distance, the fourth input it reads (CK wiki
/// "Escort (Procedure)", `EscortWaitDist`; "Distance to Wait for Player"
/// in `EscortPlayerWhenNear`), in whole units. None for a number that is
/// no distance.
fn escort_wait(reads: &[u8], chain: &[&[RawValue]]) -> Option<u16> {
    let index = *reads.get(3)?;
    let number = chain
        .iter()
        .find_map(|values| values.iter().rev().find(|v| v.index == Some(index)))?
        .number?;
    (1.0..=16384.0).contains(&number).then_some(number as u16)
}

/// A hover's "Height" (CK wiki "Hover (Procedure)", second input), in
/// whole units. None for a number that is no height.
fn hover_height(reads: &[u8], chain: &[&[RawValue]]) -> Option<u16> {
    let index = *reads.get(1)?;
    let number = chain
        .iter()
        .find_map(|values| values.iter().rev().find(|v| v.index == Some(index)))?
        .number?;
    (0.0..=16384.0).contains(&number).then_some(number as u16)
}

/// Which procedure is the `Shout` of a tree that hovers and shouts once
/// (the `ShoutFromHover` template): the flying is the hover's, the act the
/// shout's. The trees that shout more than once from a hover are not done.
fn hover_shout(procedures: &[&str]) -> Option<usize> {
    match procedures {
        [hover, shout]
            if hover.eq_ignore_ascii_case("Hover") && shout.eq_ignore_ascii_case("Shout") =>
        {
            Some(1)
        }
        _ => None,
    }
}

/// The package `id` ready to run: its schedule, conditions and inputs,
/// the procedure from its template chain (see [`sky_ai::package`]), and
/// the tree when a branch has conditions. None when `id` is not a
/// readable `PACK`.
pub fn load_package(world: &World<'_>, id: GlobalFormId) -> Option<Package> {
    let own = read_raw(world, id)?;
    let mut chain = vec![own.values.clone()];
    let mut branches = own.branches.clone();
    let mut names = own.names.clone();
    let mut next = own.template;
    for _ in 0..MAX_TEMPLATE_DEPTH {
        let Some(t) = next.filter(|&t| t != id) else {
            break;
        };
        let Some(raw) = read_raw(world, t) else {
            break;
        };
        chain.push(raw.values);
        if branches.is_empty() {
            branches = raw.branches;
        }
        if names.is_empty() {
            names = raw.names;
        }
        next = raw.template;
    }
    let chain_refs: Vec<&[RawValue]> = chain.iter().map(Vec::as_slice).collect();
    for c in branches.iter_mut().flat_map(|b| &mut b.conditions) {
        bind_inputs(c, &chain_refs);
    }
    let mut own_conditions = own.conditions;
    for c in &mut own_conditions {
        bind_inputs(c, &chain_refs);
    }
    let tree: Vec<TreeBranch<'_>> = branches
        .iter()
        .map(|b| match b.procedure.as_deref() {
            Some(name) => TreeBranch::Procedure(name),
            None => TreeBranch::Composite {
                kind: &b.kind,
                children: b.children,
            },
        })
        .collect();
    let timers = sky_ai::package::timers(&tree);
    let procedures: Vec<&RawBranch> = branches.iter().filter(|b| b.procedure.is_some()).collect();
    let choices: Vec<Choice> = procedures
        .iter()
        .map(|b| {
            let name = b.procedure.as_deref().unwrap_or_default();
            let (location, target) = place_and_target(Some(name), &b.inputs, &chain_refs);
            Choice {
                procedure: ProcedureKind::named(name),
                location,
                target,
                allow: sky_ai::procedure::Allow {
                    interrupts: b.interrupts,
                    nearest_start: name.eq_ignore_ascii_case("Patrol")
                        && starts_at_nearest(&b.inputs, &chain_refs),
                    escort_wait: name
                        .eq_ignore_ascii_case("Escort")
                        .then(|| escort_wait(&b.inputs, &chain_refs))
                        .flatten(),
                    hover_height: name
                        .eq_ignore_ascii_case("Hover")
                        .then(|| hover_height(&b.inputs, &chain_refs))
                        .flatten(),
                    ..allow_of(&b.inputs, &names, &chain_refs)
                },
            }
        })
        .collect();
    let names_of: Vec<&str> = procedures
        .iter()
        .filter_map(|b| b.procedure.as_deref())
        .collect();
    let main = sky_ai::package::main_procedure(&names_of, &timers);
    let main_choice = main.and_then(|i| choices.get(i)).cloned();
    let (location, target) = match &main_choice {
        Some(c) => (c.location, c.target),
        None => place_and_target(None, &[], &chain_refs),
    };
    let greet = greet(&branches, &chain_refs).map(Arc::new);
    // A `UseWeapon` sits beside the walk its template ends on.
    let uses = (procedures.iter()).position(|b| b.procedure.as_deref() == Some("UseWeapon"));
    let act = uses
        .or_else(|| hover_shout(&names_of))
        .or(main)
        .and_then(|i| procedures.get(i))
        .and_then(|b| {
            let repeat = branches.iter().any(|b| b.repeats);
            act_of(b.procedure.as_deref()?, &b.inputs, &chain_refs, repeat)
        })
        .or_else(|| say_of(&procedures, &chain_refs));
    let conditional = branches.iter().any(|b| !b.conditions.is_empty());
    let with_conditions: Vec<(TreeBranch<'_>, Vec<Cond>)> = if conditional {
        tree.iter()
            .zip(&branches)
            .map(|(t, b)| (*t, b.conditions.clone()))
            .collect()
    } else {
        Vec::new()
    };
    let tree = conditional
        .then(|| ProcTree::build(&with_conditions, choices))
        .flatten()
        .filter(ProcTree::has_conditions)
        .map(Arc::new);
    Some(Package {
        id,
        edid: own.edid,
        procedure: main_choice
            .as_ref()
            .map_or(ProcedureKind::Other(String::new()), |c| c.procedure.clone()),
        schedule: own.schedule.unwrap_or(ANY_TIME),
        conditions: own_conditions,
        location,
        target,
        gait: Package::gait_of(own.flags, own.preferred_speed),
        ignore_combat: own.flags & sky_ai::package::FLAG_IGNORE_COMBAT != 0,
        weapon_drawn: own.flags & sky_ai::package::FLAG_WEAPON_DRAWN != 0,
        combat_style: own.combat_style,
        default_list: false,
        greet,
        act,
        allow: main_choice.map(|c| c.allow).unwrap_or_default(),
        tree,
    })
}

/// The topic of a `PDTO` value: a topic, or a subtype's four letters
/// (xEdit's "Topic Data").
fn greet_topic(
    data: &[u8],
    resolve: &impl Fn(u32) -> Option<GlobalFormId>,
) -> Option<sky_ai::GreetTopic> {
    let value: [u8; 4] = data.get(4..8)?.try_into().ok()?;
    match u32::from_le_bytes(data.get(..4)?.try_into().ok()?) {
        0 => resolve(u32::from_le_bytes(value)).map(sky_ai::GreetTopic::Topic),
        1 => Some(sky_ai::GreetTopic::Subtype(value)),
        _ => None,
    }
}

/// Where the placed reference `id` is in its record.
pub(crate) fn placed_at(world: &World<'_>, id: GlobalFormId) -> Option<Vec3> {
    RefCache::default().get(world, id).map(|p| p.position)
}

/// The act of a package whose main procedure is `procedure`, reading the
/// data inputs `reads`, which the vanilla templates list in the order of
/// the CK wiki's procedure pages: of a `Shout`, location, shout, target and
/// `HoldWhenBlocked`; of a `UseMagic`, location, spell, target,
/// `HoldWhenBlocked`, the least and most of the cast time, the cool down
/// and the number of casts, and `DualCast`. Of a `UseWeapon`, the order of
/// its CK wiki page: location, weapon, target, `AlwaysHit`, `RepeatFire`,
/// `VolleyFire`, `CrouchReload`, `DoNoDamage`, `HoldWhenBlocked`, the least
/// and most pause, the volleys, the least and most shots,
/// `AllowCombatStart`, `AimWithoutFiring`, `AlwaysPowerAttack`. None
/// without a target and a shout, spell or weapon (a creature's own,
/// "Weapons: None", is not done).
///
/// TODO(unverified): `JustHeadtrack`, which only the flying dragons'
/// trees have, is not read; those are not done. A spell given as a type
/// ("Spells: Range Target", 4 of the masters' 74 `UseMagic` packages) is
/// not either.
fn act_of(
    procedure: &str,
    reads: &[u8],
    chain: &[&[RawValue]],
    repeat: bool,
) -> Option<sky_ai::Act> {
    let value = |n: usize| {
        let index = *reads.get(n)?;
        (chain.iter()).find_map(|values| values.iter().rev().find(|v| v.index == Some(index)))
    };
    let number = |n: usize| value(n).and_then(|v| v.number).unwrap_or(0.0);
    let deed = if procedure.eq_ignore_ascii_case("Shout") {
        sky_ai::Deed::Shout(value(1)?.object?)
    } else if procedure.eq_ignore_ascii_case("UseMagic") {
        sky_ai::Deed::Cast(sky_ai::Casts {
            spell: value(1)?.object?,
            time: (number(4), number(5)),
            cooldown: (number(6), number(7)),
            number: (number(8), number(9)),
            dual: value(10).and_then(|v| v.flag).unwrap_or(false),
            repeat,
        })
    } else if procedure.eq_ignore_ascii_case("UseWeapon") {
        let flag = |n: usize| value(n).and_then(|v| v.flag).unwrap_or(false);
        // Aimed and never loosed: one package of the masters, not done.
        if flag(15) {
            return None;
        }
        let asked = value(1)?;
        let arm = match (asked.object, asked.object_type) {
            (Some(form), _) => sky_ai::Arm::Form(form),
            (_, Some(11)) => sky_ai::Arm::Any,
            (_, Some(19)) => sky_ai::Arm::Melee,
            (_, Some(20)) => sky_ai::Arm::Ranged,
            _ => return None,
        };
        sky_ai::Deed::Weapon(sky_ai::Uses {
            arm,
            always_hit: flag(3),
            repeat: flag(4) || repeat,
            harmless: flag(7),
            pause: flag(5).then(|| (number(9), number(10))),
            volleys: number(11),
            shots: (number(12), number(13)),
            starts_fight: flag(14),
            power: flag(16),
        })
    } else {
        return None;
    };
    // Its `HoldWhenBlocked` is the ninth input it reads.
    let hold = if matches!(deed, sky_ai::Deed::Weapon(_)) {
        8
    } else {
        3
    };
    Some(sky_ai::Act {
        deed,
        target: value(2)?.target?,
        hold_when_blocked: value(hold).and_then(|v| v.flag).unwrap_or(false),
    })
}

/// The line of a package that only walks and says (CK wiki "Say
/// (Procedure)": topic, target, ...): the `Say` template's tree and those
/// made from it. None without a topic and a target.
///
/// TODO(unverified): that the line waits for the walk to the location.
/// `FinishSpeaking`, `LookAtTarget` (the head turns to the target either
/// way) and `ForceSubtitle` are not read, nor a topic named by subtype, a
/// target of "Self", or the trees that say among other things (the
/// children's games, the city guards' warnings, `SayToPlayer`).
fn say_of(procedures: &[&RawBranch], chain: &[&[RawValue]]) -> Option<sky_ai::Act> {
    let is = |b: &RawBranch, name: &str| {
        (b.procedure.as_deref()).is_some_and(|p| p.eq_ignore_ascii_case(name))
    };
    if !procedures.iter().all(|b| is(b, "Travel") || is(b, "Say")) {
        return None;
    }
    let reads = &procedures.iter().find(|b| is(b, "Say"))?.inputs;
    let value = |n: usize| {
        let index = *reads.get(n)?;
        (chain.iter()).find_map(|values| values.iter().rev().find(|v| v.index == Some(index)))
    };
    let sky_ai::GreetTopic::Topic(topic) = value(0)?.topic? else {
        return None;
    };
    Some(sky_ai::Act {
        deed: sky_ai::Deed::Say(topic),
        target: value(1)?.target?,
        hold_when_blocked: false,
    })
}

/// [`crate::force_greet::greet_of`] of a package's tree and values.
fn greet(branches: &[RawBranch], chain: &[&[RawValue]]) -> Option<sky_ai::Greet> {
    let value = |i: u8| {
        chain
            .iter()
            .find_map(|values| values.iter().rev().find(|v| v.index == Some(i)))
    };
    let nodes: Vec<_> = branches
        .iter()
        .map(|b| crate::force_greet::Node {
            children: b.children,
            procedure: b.procedure.as_deref(),
            inputs: &b.inputs,
            conditions: &b.conditions,
        })
        .collect();
    crate::force_greet::greet_of(&nodes, &|i| value(i)?.location, &|i| value(i)?.topic)
}

/// The packages of an actor placed as `reference` of base `base`, in
/// priority order ([`World::actor_packages`]; unreadable ones left out).
pub fn actor_packages(
    world: &World<'_>,
    base: GlobalFormId,
    reference: GlobalFormId,
) -> Vec<Package> {
    RefCache::default().actor_packages(world, base, reference)
}

/// The geometry of the `NAVM` `id`.
pub fn load_navmesh(world: &World<'_>, id: GlobalFormId) -> Option<NavMeshData> {
    world
        .with_record(id, |info, body| {
            let n = Navm::decode(body, false).ok()?;
            let g = n.geometry.as_ref()?;
            let order = world.load_order();
            // A mesh with non-finite vertices is not loaded.
            NavMeshData::from_geometry(id, g, |r: FormRef| {
                if r.is_null() {
                    None
                } else {
                    order.resolve(info.plugin, r.raw()).ok()
                }
            })
            .ok()
        })?
        .ok()
        .flatten()
}

/// Navmeshes of `cell`.
pub fn cell_navmeshes(world: &World<'_>, cell: GlobalFormId) -> Vec<Arc<NavMeshData>> {
    world
        .cell_navmeshes(cell)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| load_navmesh(world, id).map(Arc::new))
        .collect()
}

/// AI heading (radians counter-clockwise from +x) of a stored rotation
/// (heading clockwise from +y).
pub fn yaw_of(rotation: [f32; 3]) -> f32 {
    std::f32::consts::FRAC_PI_2 - rotation[2]
}

/// The draw transform of an actor at `feet` facing `yaw`, scaled.
pub fn actor_matrix(feet: Vec3, yaw: f32, scale: f32) -> Mat4 {
    model_matrix(&Transform {
        position: feet.to_array(),
        rotation: [0.0, 0.0, std::f32::consts::FRAC_PI_2 - yaw],
        scale,
    })
}

/// Seconds over which the actors' graphs are started apart (see
/// [`Animator::new`]).
const IDLE_SPREAD: f32 = 4.0;

/// Within this distance of the player the actors' graphs run every frame
/// (the renderer animates actors this near).
const FULL_ANIMATE_DISTANCE: f32 = sky_render::scene::ANIMATION_DISTANCE;
/// Farther, every this many frames.
const FAR_ANIMATE_EVERY: u64 = 4;

/// Footsteps are heard within this distance of the player.
pub const FOOTSTEP_DISTANCE: f32 = 2048.0;
/// Footsteps kept at most between [`AiDriver::take_footsteps`] calls.
const MAX_FOOTSTEPS: usize = 256;
/// Animation sounds kept at most between [`AiDriver::take_sounds`] calls.
const MAX_SOUNDS: usize = 256;
/// Animation events kept at most for the scripts between ticks.
const MAX_ANIMATION_EVENTS: usize = 1024;

/// A sound an actor's graph asked for ([`sound_cue`]), for whoever plays
/// it.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimSound {
    pub actor: GlobalFormId,
    pub kind: CueKind,
    /// The sound's editor id as the event has it, or the weapon's event.
    pub name: String,
}

/// Queues what `event` of `actor` asks to be heard, once per update
/// (`from`: where this update's sounds start). The swimmer's strokes go
/// the footsteps' way ([`swim_sound`]).
fn queue_sound(queue: &mut Vec<AnimSound>, from: usize, actor: GlobalFormId, event: &str) {
    let Some((kind, name)) = sound_cue(event) else {
        return;
    };
    let again = (queue[from..].iter()).any(|c| c.kind == kind && c.name == name);
    if !again && swim_sound(event).is_none() && queue.len() < MAX_SOUNDS {
        queue.push(AnimSound {
            actor,
            kind,
            name: name.to_owned(),
        });
    }
}

/// A foot event (`FootLeft`, `FootSprintRight`...) an actor's graph raised.
#[derive(Debug, Clone, PartialEq)]
pub struct Footstep {
    pub actor: GlobalFormId,
    /// The event name as the graph has it.
    pub event: String,
    pub feet: Vec3,
    /// Units per second.
    pub speed: f32,
    /// What the foot came down on (filled in by whoever can look).
    pub ground: crate::audio::Ground,
}

/// Queues `event` that `sender`'s graph raised for the scripts, once per
/// update (`from`: where this update's events start), as blended clips
/// raise the same trigger each.
fn queue_event(
    queue: &mut Vec<(Option<GlobalFormId>, String)>,
    from: usize,
    sender: Option<GlobalFormId>,
    event: &str,
) {
    let again = queue[from..].iter().any(|(_, e)| e == event);
    if !again && queue.len() < MAX_ANIMATION_EVENTS {
        queue.push((sender, event.to_owned()));
    }
}

/// The swim idle's triggers are a bare `SoundPlay` in the animation data;
/// its animation's annotations name the sound, `FSTSwimTread`.
pub fn heard_as(event: &str, swimming: bool) -> &str {
    if swimming && event.eq_ignore_ascii_case("SoundPlay") {
        "SoundPlay.FSTSwimTread"
    } else {
        event
    }
}

/// The sound a swim clip's annotation names, in `Skyrim.esm`: the
/// stroke's and the treading's (`SNDR` `FSTSwimSwim`, `FSTSwimTread`).
pub fn swim_sound(event: &str) -> Option<GlobalFormId> {
    let id = if event.eq_ignore_ascii_case("SoundPlay.FSTSwimSwim") {
        0x0004_E97C
    } else if event.eq_ignore_ascii_case("SoundPlay.FSTSwimTread") {
        0x0004_E97F
    } else {
        return None;
    };
    Some(GlobalFormId::new(0, id))
}

/// Whether a graph event is a footstep (the tags of the `FSTP` records).
pub fn is_foot_event(name: &str) -> bool {
    name.len() > 4 && name.as_bytes()[..4].eq_ignore_ascii_case(b"foot")
}

/// The space a cell is in: itself for an interior, its worldspace for
/// an exterior cell (grid or persistent). None for a form that is not a
/// cell.
pub fn space_of_cell(world: &World<'_>, cell: GlobalFormId) -> Option<SpaceKey> {
    Some(match world.cell_space(cell)? {
        CellSpace::Interior => SpaceKey::Interior(cell),
        CellSpace::Exterior { world, .. } => SpaceKey::Exterior(world),
    })
}

/// The cell `reference` stands in now: its interior, or the grid cell of
/// its worldspace under it (an actor's own cell may be the persistent
/// one).
fn cell_holding(world: &World<'_>, rt: &Runtime, reference: GlobalFormId) -> Option<GlobalFormId> {
    let cell = rt.parent_cell(reference)?;
    match space_of_cell(world, cell)? {
        SpaceKey::Interior(c) => Some(c),
        SpaceKey::Exterior(ws) => {
            let at = Vec3::from(rt.position(reference)?);
            let (x, y) = grid_of(at.truncate());
            world.exterior_id(ws, x, y)
        }
    }
}

/// The space a placed reference is in (its record's cell).
pub fn space_of_reference(world: &World<'_>, reference: GlobalFormId) -> Option<SpaceKey> {
    space_of_cell(world, world.reference_cell(reference)?)
}

/// Where a package sends its actor, read from the records: the space,
/// the point and the cell holding it (for an "in cell" location, or a
/// reference's cell; a persistent exterior reference's is the
/// worldspace's persistent cell).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub space: SpaceKey,
    pub at: Vec3,
    pub cell: Option<GlobalFormId>,
    /// The package location's radius.
    pub radius: f32,
}

/// Where a load door leads, for an actor heading out of its space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WayOut {
    /// Where the door stands.
    pub door: Vec3,
    /// The space it leads to.
    pub to: SpaceKey,
    /// Where it lets out there.
    pub arrival: Vec3,
    /// The door reference, when known (its door triangle on the navmesh
    /// is where actors walk to).
    pub reference: Option<GlobalFormId>,
}

impl WayOut {
    /// Where an actor walks to go through: the centre of the door's
    /// triangle on `nav` (the `NVNM` door list), else the door.
    pub fn approach(&self, nav: Option<&NavWorld>) -> Vec3 {
        self.reference
            .zip(nav)
            .and_then(|(r, n)| n.door_point(r, self.door))
            .filter(|p| p.distance(self.door) < 512.0)
            .unwrap_or(self.door)
    }
}

/// The space the AI runs in and its load doors: what turns a package
/// place in another space into a walk to the door toward it
/// ([`AiHost::way_to`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ways {
    pub here: Option<SpaceKey>,
    pub doors: Vec<WayOut>,
    /// For a place's space: how many doors each space is from it
    /// ([`crate::routes::SpaceGraph::depths`]). A door into a space
    /// nearer the place than this one leads toward it.
    pub toward: HashMap<SpaceKey, Depths>,
}

impl Ways {
    /// How many doors `from` is from `space` (unknown: as far as can be).
    fn depth(&self, space: SpaceKey, from: Option<SpaceKey>) -> u8 {
        from.and_then(|f| self.toward.get(&space)?.get(f))
            .unwrap_or(u8::MAX)
    }

    /// Whether a door to `to` leads toward `space`: into it, or into a
    /// space nearer it than this one.
    pub fn leads_toward(&self, to: SpaceKey, space: SpaceKey) -> bool {
        to == space || self.depth(space, Some(to)) < self.depth(space, self.here)
    }

    /// The door into `space` with the shortest walk from `from` to it and
    /// from where it lets out to `toward` ([`crate::routes::walk_by`]);
    /// with no door into it, a door into the space nearest it (fewest
    /// doors) that is nearer than this one, the nearest such door.
    pub fn door_to(
        &self,
        space: SpaceKey,
        from: Option<Vec3>,
        toward: Option<Vec3>,
    ) -> Option<&WayOut> {
        let walk = |w: &WayOut, on: Option<Vec3>| walk_by(from, w.door, w.arrival, on);
        let dist = |w: &&WayOut| walk(w, toward);
        let direct = self
            .doors
            .iter()
            .filter(|w| w.to == space)
            .min_by(|a, b| dist(a).total_cmp(&dist(b)));
        direct.or_else(|| {
            let here = self.depth(space, self.here);
            self.doors
                .iter()
                .map(|w| (self.depth(space, Some(w.to)), w))
                .filter(|(d, _)| *d < here)
                .min_by(|(a, x), (b, y)| {
                    a.cmp(b)
                        .then_with(|| walk(x, None).total_cmp(&walk(y, None)))
                })
                .map(|(_, w)| w)
        })
    }
}

/// One actor of a cell, read for the AI.
#[derive(Debug, Clone)]
pub struct CellActor {
    pub spec: ActorSpec,
    /// Draw scale.
    pub scale: f32,
    /// How it is drawn, for showing it in a cell its record is not in.
    pub recipe: Option<Arc<ActorRecipe>>,
    /// Its behavior project (filled by the caller, which reads files).
    pub project: Option<Arc<Project>>,
    /// Where each of its packages sends it (None: where it stands).
    pub places: Vec<Places>,
    /// The space its record is in.
    pub home: Option<SpaceKey>,
    /// Placed dead ("starts dead"): it runs only once the runtime has it
    /// alive (a resurrection); without a runtime, never.
    pub starts_dead: bool,
    /// What it fights with and wears ([`crate::combat`]).
    pub gear: crate::combat::Gear,
}

impl CellActor {
    /// An actor with no recipe or places, in no space (tests).
    pub fn bare(spec: ActorSpec, scale: f32) -> CellActor {
        CellActor {
            places: vec![Places::default(); spec.packages.len()],
            spec,
            scale,
            project: None,
            recipe: None,
            home: None,
            starts_dead: false,
            gear: crate::combat::Gear::default(),
        }
    }
}

/// The record work for one cell's AI (see the module docs).
#[derive(Debug, Clone)]
pub struct CellAi {
    pub cell: GlobalFormId,
    pub navmeshes: Vec<Arc<NavMeshData>>,
    /// Its placed runes ([`World::cell_projectiles`]).
    pub runes: Vec<GlobalFormId>,
    /// The cell's actors not initially disabled, the dead marked.
    pub actors: Vec<CellActor>,
    /// Its actors placed initially disabled, read like the others: a
    /// script or an enable parent may bring them in.
    pub disabled: Vec<CellActor>,
    /// Load doors of the spaces around the cell and its actors' places,
    /// newly read ([`crate::routes::explore`]). Filled by the caller (it
    /// reads other cells).
    pub doors: Vec<(SpaceKey, Vec<crate::routes::Door>)>,
    /// Its furniture and idle markers ([`crate::furniture`]). Filled by
    /// the caller (it reads models).
    pub furniture: Vec<sky_ai::furniture::Furniture>,
    /// Its inner doors, which actors open ([`crate::door_use`]). Filled
    /// by the caller (it has the cell's references).
    pub inner_doors: Vec<InnerDoor>,
}

impl CellAi {
    /// Reads `cell`'s navmeshes and its `actors` packages; `capsule` is the
    /// actors' controller at scale 1.
    pub fn read(
        world: &World<'_>,
        cell: GlobalFormId,
        actors: &[ActorInstance],
        capsule: PlayerConfig,
    ) -> CellAi {
        let mut reader = ActorReader::new(world, capsule);
        // The dead are kept (marked): a resurrection brings them back.
        let (enabled, disabled): (Vec<_>, Vec<_>) =
            actors.iter().partition(|a| is_visible(&a.flags));
        CellAi {
            cell,
            navmeshes: cell_navmeshes(world, cell),
            runes: world.cell_projectiles(cell).unwrap_or_default(),
            actors: enabled
                .into_iter()
                .map(|a| reader.read(a, Some(cell)))
                .collect(),
            disabled: disabled
                .into_iter()
                .map(|a| reader.read(a, Some(cell)))
                .collect(),
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
        }
    }

    /// Reads the actors `ids`, placed elsewhere, for [`crate::live::Census`]:
    /// `cell` is where they are sent, each keeps its record's cell.
    pub fn read_people(
        world: &World<'_>,
        cell: GlobalFormId,
        ids: &[GlobalFormId],
        capsule: PlayerConfig,
    ) -> CellAi {
        let mut reader = ActorReader::new(world, capsule);
        let actors = ids
            .iter()
            .filter_map(|&id| {
                let a = world.placed_actor(id)?;
                Some(reader.read(&a, world.reference_home_cell(id)))
            })
            .collect();
        CellAi {
            cell,
            navmeshes: Vec::new(),
            actors,
            disabled: Vec::new(),
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        }
    }

    /// Reads the actor `reference` of base `base` alone, for one that is
    /// not where its record has it: a placed one as its own cell lists
    /// it, or one made at play (no record: it has no home).
    pub fn read_actor(
        world: &World<'_>,
        reference: GlobalFormId,
        base: GlobalFormId,
        capsule: PlayerConfig,
    ) -> Option<CellActor> {
        let cell = world.reference_cell(reference);
        let actor = match cell {
            Some(_) => world.placed_actor(reference)?,
            None => ActorInstance {
                reference,
                base,
                appearance: Arc::new(world.actor_appearance(base, reference).ok()?),
                level: 1,
                transform: Default::default(),
                flags: Default::default(),
                ragdoll: Arc::from([]),
            },
        };
        Some(ActorReader::new(world, capsule).read(&actor, cell))
    }

    /// Keeps the actors `keep` accepts (e.g. the ones scripts have
    /// enabled: `!Runtime::is_disabled`, which also follows enable
    /// parents).
    pub fn retain(&mut self, mut keep: impl FnMut(GlobalFormId) -> bool) {
        self.actors.retain(|a| keep(a.spec.reference));
    }
}

/// The record work for actors, one at a time.
struct ActorReader<'a, 'w> {
    world: &'a World<'w>,
    capsule: PlayerConfig,
    speeds: crate::physics::RaceSpeeds,
    refs: RefCache,
}

impl<'a, 'w> ActorReader<'a, 'w> {
    fn new(world: &'a World<'w>, capsule: PlayerConfig) -> Self {
        ActorReader {
            world,
            capsule,
            speeds: crate::physics::RaceSpeeds::read(world),
            refs: RefCache::default(),
        }
    }

    /// `a`, whose record is in `cell` (None: made at play).
    fn read(&mut self, a: &ActorInstance, cell: Option<GlobalFormId>) -> CellActor {
        let world = self.world;
        let scale = a.transform.scale * a.appearance.height;
        let types = self
            .speeds
            .movement(world, a.appearance.race, self.capsule.movement);
        let spec = ActorSpec {
            reference: a.reference,
            packages: self.refs.actor_packages(world, a.base, a.reference),
            feet: Vec3::from(a.transform.position),
            yaw: yaw_of(a.transform.rotation),
            editor_cell: cell,
            cell,
            capsule: scaled_capsule(
                PlayerConfig {
                    movement: types.default,
                    ..self.capsule
                },
                scale,
            ),
            modes: types.modes,
        };
        let places = spec
            .packages
            .iter()
            .map(|p| Places::of(world, &mut self.refs, &spec, p))
            .collect();
        CellActor {
            scale,
            recipe: Some(Arc::new(actor_recipe(&a.appearance))),
            project: None,
            places,
            home: cell.and_then(|c| space_of_cell(world, c)),
            starts_dead: a.flags.starts_dead,
            gear: crate::combat::Gear::of(&a.appearance),
            spec,
        }
    }
}

/// The controller of an actor drawn at `scale`.
pub fn scaled_capsule(capsule: PlayerConfig, scale: f32) -> PlayerConfig {
    PlayerConfig {
        height: capsule.height * scale,
        radius: capsule.radius * scale,
        ..capsule
    }
}

/// Where a package sends its actor: where its main procedure reads its
/// location, and where each branch of its tree with another one does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Places {
    pub own: Option<Place>,
    pub branches: Vec<(PackageLocation, Option<Place>)>,
}

impl Places {
    pub fn of(world: &World<'_>, refs: &mut RefCache, spec: &ActorSpec, p: &Package) -> Places {
        let own = place_of(world, refs, spec, p.location, p.allow.nearest_start);
        let mut branches: Vec<(PackageLocation, Option<Place>)> = Vec::new();
        for c in p.tree.iter().flat_map(|t| &t.choices) {
            let Some(l) = c.location else {
                continue;
            };
            if p.location != Some(l) && !branches.iter().any(|b| b.0 == l) {
                let place = place_of(world, refs, spec, c.location, c.allow.nearest_start);
                branches.push((l, place));
            }
        }
        Places { own, branches }
    }

    /// The place of the branch of `package` that reads `location`.
    pub fn at(&self, package: &Package, location: Option<PackageLocation>) -> Option<Place> {
        if location == package.location {
            return self.own;
        }
        let l = location?;
        self.branches.iter().find(|b| b.0 == l)?.1
    }

    /// Every place the package may send its actor.
    pub fn all(&self) -> impl Iterator<Item = Place> + '_ {
        let branches = self.branches.iter().filter_map(|b| b.1);
        self.own.into_iter().chain(branches)
    }
}

/// Markers of a patrol's chain looked at for the nearest one.
const MAX_CHAIN: usize = 64;

/// The marker of the patrol chain from `start` nearest `spec`'s recorded
/// feet, among those in its own space; `start` when it is not there
/// itself.
fn nearest_marker(
    world: &World<'_>,
    refs: &mut RefCache,
    spec: &ActorSpec,
    start: GlobalFormId,
) -> GlobalFormId {
    let home = spec.editor_cell.and_then(|c| space_of_cell(world, c));
    if home.is_none() || space_of_reference(world, start) != home {
        return start;
    }
    let mut best = (f32::INFINITY, start);
    let mut seen = HashSet::new();
    let mut next = Some(start);
    while let Some(r) = next.filter(|&r| seen.len() < MAX_CHAIN && seen.insert(r)) {
        let Some(placed) = refs.get(world, r) else {
            break;
        };
        let d = placed.position.distance(spec.feet);
        next = placed.linked.iter().find(|l| l.0.is_none()).map(|l| l.1);
        if d < best.0 && space_of_reference(world, r) == home {
            best = (d, r);
        }
    }
    best.1
}

/// Where a package location sends the actor `spec`, from the records (see
/// [`Place`]); None for "near self" and packages without a location.
/// TODO(unverified): an "in cell" location in a cell that is not the
/// editor cell is the arrival point of a load door into it (else its
/// first placed reference).
///
/// A patrol that starts at the nearest point (`nearest`) has the marker
/// of its chain nearest the actor for its place, so that one recorded
/// along the chain is left where it is.
///
/// TODO(unverified): how the original places its actors at a first load.
/// Here one never moved, and farther from its branch's place than the
/// location's radius and a margin, is put there as its cell loads.
pub fn place_of(
    world: &World<'_>,
    refs: &mut RefCache,
    spec: &ActorSpec,
    location: Option<PackageLocation>,
    nearest: bool,
) -> Option<Place> {
    let location = location?;
    let radius = location.radius;
    let at_reference = |refs: &mut RefCache, r: GlobalFormId| {
        let r = if nearest {
            nearest_marker(world, refs, spec, r)
        } else {
            r
        };
        let cell = world.reference_cell(r);
        Some(Place {
            space: space_of_cell(world, cell?)?,
            at: refs.get(world, r)?.position,
            cell,
            radius,
        })
    };
    let in_cell = |refs: &mut RefCache, c: GlobalFormId| {
        let at = if spec.editor_cell == Some(c) {
            spec.feet
        } else {
            entry_point(world, refs, c)?
        };
        Some(Place {
            space: space_of_cell(world, c)?,
            at,
            cell: Some(c),
            radius,
        })
    };
    match location.place {
        Location::NearReference(r) => at_reference(refs, r),
        Location::NearLinkedReference(kw) => {
            let r = refs
                .get(world, spec.reference)?
                .linked
                .iter()
                .find(|(k, _)| *k == kw)
                .map(|(_, r)| *r)?;
            at_reference(refs, r)
        }
        Location::InCell(c) => in_cell(refs, c),
        Location::NearEditorLocation | Location::Alias(_) | Location::Other(_) => {
            in_cell(refs, spec.editor_cell?)
        }
        Location::NearSelf => None,
    }
}

/// Where an actor comes into `cell`: the arrival point of a load door
/// leading in, else the first placed reference's position.
fn entry_point(world: &World<'_>, refs: &mut RefCache, cell: GlobalFormId) -> Option<Vec3> {
    let ids = world.cell_refs(cell).ok()?;
    let mut first = None;
    for id in ids {
        let Some(p) = refs.get(world, id).cloned() else {
            continue;
        };
        first = first.or(Some(p.position));
        // A door here leads out; its partner's link lets out here.
        let back = p
            .teleport
            .and_then(|(partner, _)| refs.get(world, partner)?.teleport);
        if let Some((door, arrival)) = back
            && door == id
        {
            return Some(arrival);
        }
    }
    first
}

/// Positions, linked references and door links of placed references,
/// read from their records once (at most [`RefCache::LIMIT`] kept).
#[derive(Debug, Default)]
pub struct RefCache {
    refs: HashMap<GlobalFormId, Option<Placed>>,
    /// Packages read once, for one pass over many actors
    /// ([`RefCache::actor_packages`]).
    packages: HashMap<GlobalFormId, Option<Package>>,
}

#[derive(Debug, Clone)]
struct Placed {
    position: Vec3,
    linked: Vec<(Option<GlobalFormId>, GlobalFormId)>,
    /// `XTEL`: the linked door and where it lets out.
    teleport: Option<(GlobalFormId, Vec3)>,
    /// `XHOR`: the horse of a placed actor.
    horse: Option<GlobalFormId>,
}

impl RefCache {
    /// References kept: past it the cache starts over (the references
    /// packages name are few; a long session must not grow it forever).
    pub const LIMIT: usize = 4096;

    /// [`actor_packages`], each package decoded once: the default lists
    /// put the same ones under most actors.
    pub fn actor_packages(
        &mut self,
        world: &World<'_>,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Vec<Package> {
        let (ids, own) = world
            .actor_package_stack(base, reference)
            .unwrap_or_default();
        let read = &mut self.packages;
        ids.into_iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let one = read.entry(p).or_insert_with(|| load_package(world, p));
                let mut one = one.clone()?;
                one.default_list = i >= own;
                Some(one)
            })
            .collect()
    }

    /// References cached.
    pub fn len(&self) -> usize {
        self.refs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.refs.is_empty()
    }

    /// Forgets every reference (they are read again when asked).
    pub fn clear(&mut self) {
        self.refs.clear();
    }

    /// Forgets one reference (read again when asked).
    pub fn forget(&mut self, id: GlobalFormId) {
        self.refs.remove(&id);
    }

    fn get(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<&Placed> {
        if self.refs.len() >= Self::LIMIT && !self.refs.contains_key(&id) {
            self.refs.clear();
        }
        self.refs
            .entry(id)
            .or_insert_with(|| read_placed(world, id))
            .as_ref()
    }
}

fn read_placed(world: &World<'_>, id: GlobalFormId) -> Option<Placed> {
    world
        .with_record(id, |info, body| {
            let p = match &info.signature.0 {
                b"REFR" => sky_records::Refr::decode(body, false).ok()?.0,
                b"ACHR" => sky_records::Achr::decode(body, false).ok()?.0,
                _ => return None,
            };
            let order = world.load_order();
            let resolve = |r: FormRef| order.resolve(info.plugin, r.raw()).ok();
            Some(Placed {
                teleport: p
                    .teleport
                    .and_then(|t| Some((resolve(t.destination)?, Vec3::from(t.position)))),
                position: Vec3::from(p.placement?.position),
                horse: p.horse.and_then(resolve),
                linked: p
                    .linked_refs
                    .iter()
                    .filter_map(|(k, r)| {
                        Some((k.filter(|k| !k.is_null()).and_then(resolve), resolve(*r)?))
                    })
                    .collect(),
            })
        })?
        .ok()
        .flatten()
}

/// The packages quest aliases give each actor, each with its quest
/// ([`AiDriver::set_alias_packages`]).
pub type AliasPackages = HashMap<GlobalFormId, Vec<(GlobalFormId, Package)>>;

/// The AI's questions answered by the runtime when there is one, else by
/// the records.
pub struct GameHost<'a, 'w> {
    pub world: &'a World<'w>,
    pub runtime: Option<&'a Runtime>,
    pub refs: &'a mut RefCache,
    /// The space the actors are in and its doors; None: every place is
    /// taken to be in the actors' space.
    pub ways: Option<&'a Ways>,
    /// The loaded navmeshes: a load door is walked to at its door
    /// triangle ([`NavWorld::door_point`]).
    pub nav: Option<&'a NavWorld>,
    /// The quest whose alias gave each actor each of its alias packages.
    pub owners: Option<&'a AliasPackages>,
}

impl GameHost<'_, '_> {
    /// The space `reference` is in now ([`Runtime::parent_cell`], which
    /// follows it as it is moved; else its record's cell). The player is in
    /// the space the AI runs in.
    fn space_now(&self, reference: GlobalFormId) -> Option<SpaceKey> {
        let Some(rt) = self.runtime else {
            return space_of_reference(self.world, reference);
        };
        if reference == rt.player() {
            return self.ways.and_then(|w| w.here);
        }
        rt.parent_cell(reference)
            .and_then(|c| space_of_cell(self.world, c))
            .or_else(|| space_of_reference(self.world, reference))
    }

    /// The door toward `space` when it is not the actors' space: the
    /// point in front of it on the navmesh (its door triangle), else the
    /// door itself.
    fn way_out(
        &mut self,
        actor: GlobalFormId,
        space: Option<SpaceKey>,
        toward: Option<Vec3>,
    ) -> Option<Option<Vec3>> {
        let ways = self.ways?;
        let space = space?;
        if ways.here == Some(space) {
            return None;
        }
        let from = self.position_of(actor);
        let door = ways.door_to(space, from, toward);
        Some(door.map(|w| w.approach(self.nav)))
    }
}

impl GameHost<'_, '_> {
    /// The quest whose aliases the conditions of `actor`'s `package` name.
    fn owner(&self, actor: GlobalFormId, package: GlobalFormId) -> Option<GlobalFormId> {
        let given = self.owners.and_then(|o| o.get(&actor));
        given
            .and_then(|g| g.iter().find(|(_, p)| p.id == package))
            .map(|(q, _)| *q)
            .or_else(|| self.runtime?.scene_package_quest(actor, package))
    }
}

impl AiHost for GameHost<'_, '_> {
    fn draws_cart(&mut self, actor: GlobalFormId) -> bool {
        self.runtime.is_some_and(|rt| rt.draws_cart(actor))
    }

    fn may_use(&mut self, actor: GlobalFormId, reference: GlobalFormId) -> bool {
        self.runtime.is_none_or(|rt| rt.may_use(actor, reference))
    }

    fn has_keyword(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> bool {
        self.runtime
            .is_some_and(|rt| rt.actor_has_keyword(actor, keyword))
    }

    fn conditions_pass(&mut self, actor: GlobalFormId, package: &Package) -> bool {
        if package.conditions.is_empty() {
            return true;
        }
        let quest = self.owner(actor, package.id);
        self.runtime.is_some_and(|rt| {
            // A scene's package is asked once, as its action starts.
            rt.scene_package_passes(quest, actor, package.id, &package.conditions)
        })
    }

    fn position_of(&mut self, reference: GlobalFormId) -> Option<Vec3> {
        if let Some(p) = self.runtime.and_then(|rt| rt.position(reference)) {
            return Some(Vec3::from(p));
        }
        self.refs.get(self.world, reference).map(|p| p.position)
    }

    fn linked_reference(
        &mut self,
        actor: GlobalFormId,
        keyword: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        if let Some(rt) = self.runtime {
            return rt.linked_reference(actor, keyword);
        }
        self.refs
            .get(self.world, actor)?
            .linked
            .iter()
            .find(|(k, _)| *k == keyword)
            .map(|(_, r)| *r)
    }

    /// The reference, or the door toward it when it is in another space
    /// (None when no shown door leads there).
    fn way_to(&mut self, actor: GlobalFormId, reference: GlobalFormId) -> Option<Vec3> {
        let at = self.position_of(reference);
        match self.way_out(actor, self.space_now(reference), at) {
            Some(door) => door,
            None => at,
        }
    }

    /// A space that cannot be told is taken for the actor's.
    fn shares_space(&mut self, actor: GlobalFormId, reference: GlobalFormId) -> bool {
        let spaces = self.space_now(actor).zip(self.space_now(reference));
        spaces.is_none_or(|(a, b)| a == b)
    }

    fn way_into(&mut self, actor: GlobalFormId, cell: GlobalFormId) -> Option<Vec3> {
        self.way_out(actor, space_of_cell(self.world, cell), None)
            .flatten()
    }

    fn cell_here(&mut self, _actor: GlobalFormId, cell: GlobalFormId) -> bool {
        let here = self.ways.and_then(|w| w.here);
        here.is_none_or(|h| space_of_cell(self.world, cell) == Some(h))
    }

    fn branch_conditions_pass(
        &mut self,
        actor: GlobalFormId,
        package: GlobalFormId,
        conditions: &[Cond],
    ) -> bool {
        // Without scripts they cannot be evaluated: the branch does not
        // run (the package falls back to its main procedure).
        let quest = self.owner(actor, package);
        self.runtime
            .is_some_and(|rt| rt.package_conditions_pass(quest, actor, conditions))
    }
}

/// The actors the AI runs are sensed against the trigger volumes near them,
/// like the player: whoever `gone` accepts, or is no longer run, leaves
/// what it was in. The events come out of
/// [`CollisionWorld::take_trigger_events`].
///
/// TODO(unverified): that the dead still count, the disabled leave, and one
/// standing in a volume when its cell loads enters it.
pub fn sense_actors(ai: &Ai, world: &mut CollisionWorld, gone: impl Fn(GlobalFormId) -> bool) {
    let mut sensed = HashSet::new();
    for a in ai.actors() {
        if !gone(a.reference) {
            let c = a.capsule();
            world.sense_capsule(a.reference.0, a.feet(), c.radius, c.height);
            sensed.insert(a.reference.0);
        }
    }
    let left: Vec<u64> = world
        .occupants()
        .filter(|&o| o != PLAYER && !sensed.contains(&o))
        .collect();
    for o in left {
        world.leave_all(o);
    }
}

/// Sends package events to scripts ([`Runtime::package_event`]), in order.
/// Returns the handlers and fragments queued.
pub fn send_package_events(runtime: &mut Runtime, events: &[AiEvent]) -> usize {
    events
        .iter()
        .map(|e| match *e {
            // TODO(unverified): that a disabled reference is not
            // activated.
            AiEvent::Activate { actor, target } if !runtime.is_disabled(target) => {
                runtime.activate(target, Some(actor)).handlers
            }
            AiEvent::Activate { .. } => 0,
            AiEvent::End { actor, package } => {
                runtime.package_event(actor, PackagePhase::End, package)
            }
            AiEvent::Change { actor, package } => {
                runtime.package_event(actor, PackagePhase::Change, package)
            }
            AiEvent::Start { actor, package } => {
                runtime.package_event(actor, PackagePhase::Begin, package)
            }
        })
        .sum()
}

/// One frame of input for [`AiDriver::tick`].
pub struct AiFrame<'a, 'w> {
    pub world: &'a World<'w>,
    pub runtime: Option<&'a mut Runtime>,
    pub collision: Option<&'a mut CollisionWorld>,
    pub player: Vec3,
    /// Real seconds since the last frame.
    pub dt: f32,
    pub time: GameTime,
    /// Whether the collision under a point is resident.
    pub ground_ready: &'a dyn Fn(Vec3) -> bool,
    /// The space the actors are in and its load doors (see [`Ways`]).
    pub ways: Option<&'a Ways>,
}

/// The idle tree's events for `ask` in the graph of `project`, `keyed`
/// when the furniture has markers that ask a keyword. The executioner's
/// block has no idle to get up with for its victim: the graph is then
/// told to drop what it does. TODO(unverified): what the game plays then.
fn pose_events(
    tree: &IdleTree,
    project: &Project,
    ask: &FurnitureAsk,
    keyed: bool,
) -> Option<crate::animation::PoseEvents> {
    let behavior = project_behavior(project);
    let (enter, exit) = tree.furniture_events(&behavior, ask).or_else(|| {
        let enter = tree.enter_event(&behavior, ask).filter(|_| keyed)?;
        Some((enter, crate::animation::DROP_POSE.to_owned()))
    })?;
    let instant = tree
        .instant_event(&behavior, ask)
        .filter(|e| project.event(e).is_some());
    // People only: a creature's waking from its furniture (a draugr out
    // of its coffin) is its show. TODO(unverified): whether the original
    // hurries those too.
    let quick_exit = tree
        .quick_exit(&behavior, ask)
        .filter(|_| behavior.starts_with("actors/character/"))
        .filter(|e| project.event(e).is_some());
    // A graph without the event cannot play it.
    (project.event(&enter).is_some() && project.event(&exit).is_some()).then_some(
        crate::animation::PoseEvents {
            enter,
            exit,
            quick_exit,
            instant,
        },
    )
}

/// The AI of the loaded cells.
pub struct AiDriver {
    /// Who is at which bench, and what the benches are to be told.
    pub bench: crate::bench_use::BenchUse,
    /// The furniture the player is on or getting off
    /// ([`crate::player_furniture::PlayerFurniture::in_use`]).
    pub player_bench: Option<GlobalFormId>,
    pub ai: Ai,
    pub nav: NavWorld,
    refs: RefCache,
    /// See [`AiDriver::set_alias_packages`].
    aliases: AliasPackages,
    /// Navmeshes added by each cell.
    cells: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    /// The actors each cell's last read listed.
    read: HashMap<GlobalFormId, std::collections::HashSet<GlobalFormId>>,
    /// Draw scale of each actor.
    scales: HashMap<GlobalFormId, f32>,
    /// Each actor's draw key ([`actor_key`]), made once.
    keys: HashMap<GlobalFormId, String>,
    /// Those let go of with a weapon out and not run since: run again,
    /// they have it away ([`AiDriver::take_weapon_changes`]).
    let_go_armed: HashSet<GlobalFormId>,
    /// The behavior graphs of the actors that have one.
    animators: HashMap<GlobalFormId, Animator>,
    /// The actors whose graphs had them hold something when last
    /// animated, and the meshes of the `ANIO` records, read when first
    /// needed.
    holding: Vec<GlobalFormId>,
    anim_models: Option<anim_objects::Models>,
    /// Frames animated, for spreading the far actors' updates.
    animate_frame: u64,
    /// Actors removed since the last tick, for the runtime to forget.
    departed: Vec<GlobalFormId>,
    /// Foot events of the actors near the player, until taken.
    footsteps: Vec<Footstep>,
    /// The sounds the graphs asked for and nobody took yet.
    sounds: Vec<AnimSound>,
    /// The fights ([`crate::combat`]); they run when a runtime is given.
    pub combat: crate::combat::Combat,
    /// For tests: when some, what graphs are told (the player's acts and
    /// the events casts owe) is written down, graph or not. The game
    /// leaves it none.
    pub told: Option<Vec<String>>,
    /// The idle tree, read on the first tick: it picks the furniture
    /// animations ([`crate::idles`]).
    idles: Option<Arc<IdleTree>>,
    /// The loaded cells' inner doors and the ones actors opened.
    door_use: DoorUse,
    /// Which actors' races open doors, asked of the records when no
    /// runtime runs.
    opens_doors: HashMap<GlobalFormId, bool>,
    /// The actors the runtime was told sleep ([`AiDriver::tell_furniture`]).
    sleepers: HashSet<GlobalFormId>,
    /// What each actor sits on, as scripts were told.
    seats_told: crate::seats::Seats,
    /// The player's own graph, when it has one ([`crate::player_graph`]).
    player: Option<PlayerGraph>,
    /// The player's first person graph (the view model's), told what the
    /// third-person one is; its events and root motion are not used.
    view_graph: Option<PlayerGraph>,
    /// The graphs the runtime was told of (actors, and the player under
    /// its reference), by the project they play.
    graphs_told: HashMap<GlobalFormId, usize>,
    /// The events each project knows, for the runtime, by project.
    graph_events: HashMap<usize, (Arc<Project>, Arc<sky_runtime::AnimationGraph>)>,
    /// Animation events raised since the last tick that scripts wait on
    /// (`None`: the player's), in order.
    anim_events: Vec<(Option<GlobalFormId>, String)>,
    /// Those of the player's first person graph: they end its waits only.
    view_events: Vec<(Option<GlobalFormId>, String)>,
    /// The camera, for what a script asks of the player's sight.
    eye: Option<Eye>,
    /// The actors that fly ([`crate::flight`]).
    flights: crate::flight::Flights,
    /// The perches flown to this tick that are to open.
    opened: Vec<GlobalFormId>,
    /// How high the furniture clips hold the pelvis, to put the root of
    /// whoever uses a seat or bed where its clip puts the body on the
    /// marker ([`crate::pelvis`]); without it the standard heights stand.
    pelvis: Option<crate::pelvis::PelvisHeights>,
    /// Seconds to the next look at the flights kept for actors not run.
    flight_prune_in: f32,
    /// Fliers that left the AI in the air (dead, or thrown down), with
    /// the velocity they flew at, until the host gives it to their
    /// corpses ([`AiDriver::take_crashes`]).
    crashes: Vec<(GlobalFormId, Vec3)>,
    /// The riders of the last frame, and where they are drawn.
    rides: HashMap<GlobalFormId, Mat4>,
    /// Actors added since the last tick, whose horses are not read yet.
    unasked: Vec<GlobalFormId>,
    /// The player while its packages walk it ([`player_drive`]).
    driven: player_drive::Driven,
    /// The actors on a marker, and what their graphs and seats said
    /// ([`seated`]).
    sitting: HashMap<GlobalFormId, seated::Sitting>,
    seat_events: Vec<seated::SeatEvent>,
}

/// A rider put on its vehicle this frame.
#[derive(Debug, Clone, Copy)]
pub struct Ride {
    pub actor: GlobalFormId,
    pub feet: Vec3,
    pub yaw: f32,
    /// Model to world, tilted as the vehicle is.
    pub pose: Mat4,
}

/// The bone of the horse skeleton a rider sits at.
const SADDLE: &str = "SaddleBone";

/// The most crashes kept for the host.
const MAX_CRASHES: usize = 64;

/// A project's events for the runtime, made once per project.
fn graph_events(
    cache: &mut HashMap<usize, (Arc<Project>, Arc<sky_runtime::AnimationGraph>)>,
    p: &Arc<Project>,
) -> (usize, Arc<sky_runtime::AnimationGraph>) {
    let key = Arc::as_ptr(p) as usize;
    let (_, g) = cache.entry(key).or_insert_with(|| {
        let g = sky_runtime::AnimationGraph::new(p.events.iter().map(String::as_str));
        (Arc::clone(p), Arc::new(g))
    });
    (key, Arc::clone(g))
}

impl AiDriver {
    pub fn new(config: AiConfig) -> AiDriver {
        AiDriver {
            told: None,
            ai: Ai::new(config),
            nav: NavWorld::new(),
            refs: RefCache::default(),
            driven: player_drive::Driven::default(),
            sitting: HashMap::new(),
            seat_events: Vec::new(),
            aliases: AliasPackages::default(),
            cells: HashMap::new(),
            read: HashMap::new(),
            scales: HashMap::new(),
            keys: HashMap::new(),
            let_go_armed: HashSet::new(),
            animators: HashMap::new(),
            holding: Vec::new(),
            anim_models: None,
            animate_frame: 0,
            departed: Vec::new(),
            footsteps: Vec::new(),
            sounds: Vec::new(),
            combat: crate::combat::Combat::default(),
            idles: None,
            door_use: DoorUse::default(),
            opens_doors: HashMap::new(),
            sleepers: HashSet::new(),
            seats_told: Default::default(),
            player: None,
            view_graph: None,
            bench: Default::default(),
            player_bench: None,
            graphs_told: HashMap::new(),
            graph_events: HashMap::new(),
            anim_events: Vec::new(),
            view_events: Vec::new(),
            eye: None,
            flights: crate::flight::Flights::default(),
            opened: Vec::new(),
            pelvis: None,
            flight_prune_in: 0.0,
            crashes: Vec::new(),
            rides: HashMap::new(),
            unasked: Vec::new(),
        }
    }

    /// Measures the clips of seated and lying actors with `heights`, so
    /// that their roots go where the clips put the body on the marker
    /// ([`sky_ai::furniture::FurnitureSet::hold_height`]).
    pub fn set_pelvis_heights(&mut self, heights: Option<crate::pelvis::PelvisHeights>) {
        self.pelvis = heights;
    }

    /// Plays the player through `graph` (its third-person body), or not.
    pub fn set_player_graph(&mut self, graph: Option<PlayerGraph>) {
        if let (Some(g), Some(heights)) = (&graph, &self.pelvis) {
            heights.warm(g.project());
        }
        self.player = graph;
    }

    /// The player's graph, when it has one.
    pub fn player_graph(&self) -> Option<&PlayerGraph> {
        self.player.as_ref()
    }

    pub fn player_graph_mut(&mut self) -> Option<&mut PlayerGraph> {
        self.player.as_mut()
    }

    /// The player was moved off its furniture: its graphs stand
    /// ([`PlayerGraph::leave_furniture`]).
    pub fn player_leave_furniture(&mut self) {
        for g in self.player_graphs() {
            g.leave_furniture();
        }
    }

    /// The player seated on `seat`: once a clip holds it there, the
    /// marker's root goes where that clip puts the body on the seat, as
    /// for the actors ([`crate::pelvis`]); the marker then, `scale` the
    /// player's body's.
    pub fn player_hold_height(
        &mut self,
        seat: sky_ai::furniture::Seat,
        scale: f32,
    ) -> Option<sky_ai::furniture::Marker> {
        let kind = self.ai.furniture.marker(seat)?.kind;
        let g = self.player.as_mut()?;
        let heights = self.pelvis.as_ref()?;
        let pelvis = seated_pelvis(heights, g.animator_mut())?;
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let held = kind.held_height(pelvis) * scale;
        if let Some(z) = self.ai.furniture.held_root_z(seat, held) {
            g.animator_mut().set_root_height(z);
        }
        self.ai.furniture.hold_height(seat, held);
        self.ai.furniture.marker(seat).copied()
    }

    /// The riders of this frame: they are put where their vehicles are,
    /// and those no longer riding walk on. Returns the latter.
    pub fn set_rides(&mut self, rides: Vec<Ride>) -> Vec<GlobalFormId> {
        let off: Vec<GlobalFormId> = (self.rides.keys().copied())
            .filter(|r| !rides.iter().any(|n| n.actor == *r))
            .collect();
        for &r in &off {
            self.ai.ride(r, None);
        }
        self.rides.clear();
        for r in rides {
            self.ai.ride(r.actor, Some((r.feet, r.yaw)));
            self.rides.insert(r.actor, r.pose);
        }
        off
    }

    /// Where a rider of `horse` has its root, and faces: the skeleton's
    /// `SaddleBone` as the clip the horse plays has it now (the rider's
    /// clips hold its body at the root). None without the clip or bone.
    pub fn saddle(&self, horse: GlobalFormId) -> Option<(Vec3, f32)> {
        let a = self.ai.actor(horse)?;
        let anim = self.animators.get(&horse)?;
        let project = anim.project();
        let clip = anim
            .clips()
            .iter()
            .filter(|c| !project.is_additive(c.animation))
            .max_by(|a, b| a.weight.total_cmp(&b.weight))?;
        let bone = self.bone(project, clip.animation, clip.time, SADDLE)?;
        let scale = self.scales.get(&horse).copied().unwrap_or(1.0);
        let at = actor_matrix(a.feet(), a.yaw(), scale).transform_point3(bone.w_axis.truncate());
        at.is_finite().then(|| (at, a.yaw()))
    }

    /// Where the rider `actor` is drawn.
    pub fn ride_pose(&self, actor: GlobalFormId) -> Option<Mat4> {
        self.rides.get(&actor).copied()
    }

    /// Sends `event` to the graph of `actor` (`player`: its graphs).
    pub fn send_to_graph(&mut self, actor: GlobalFormId, player: GlobalFormId, event: &str) {
        if actor == player {
            for g in self.player_graphs() {
                g.send_event(event);
            }
        } else if let Some(a) = self.animators.get_mut(&actor) {
            a.send_event(event);
        }
    }

    /// `actor` has a torch in its left hand, its weapons out or away
    /// (`anew`: its graph has not been told yet), or `None`: no longer.
    pub fn hold_torch(&mut self, actor: GlobalFormId, torch: Option<(bool, bool)>) {
        let left = self.combat.left_hand(actor);
        let Some(a) = self.animators.get_mut(&actor) else {
            return;
        };
        match torch {
            Some((drawn, anew)) => {
                a.set_variable("iLeftHandType", f32::from(HAND_TORCH));
                // `torchForceEquip` (`IDLE`) sends it with the weapons
                // away; the root behavior takes it under `bIsInMT`.
                if anew && !drawn {
                    a.set_variable("bIsInMT", 1.0);
                    a.send_event("torchEquip");
                }
            }
            None => {
                if a.variable("iLeftHandType") == Some(f32::from(HAND_TORCH)) {
                    a.set_variable("iLeftHandType", f32::from(left));
                }
                a.send_event("torchUnequip");
            }
        }
    }

    /// Where a bone of `animation` is, from the root
    /// ([`crate::pelvis::PelvisHeights::bone`]).
    pub fn bone(&self, project: &Project, animation: u32, time: f32, name: &str) -> Option<Mat4> {
        self.pelvis.as_ref()?.bone(project, animation, time, name)
    }

    /// Where the camera bone is in the pose `clips` blend to
    /// ([`crate::pelvis::PelvisHeights::camera_bone`]).
    pub fn camera_bone(
        &self,
        project: &Project,
        clips: &[ClipSample],
        name: &str,
    ) -> Option<(Vec3, glam::Quat)> {
        self.pelvis.as_ref()?.camera_bone(project, clips, name)
    }

    /// How the bone `name` is turned at rest
    /// ([`crate::pelvis::PelvisHeights::rest`]).
    pub fn bone_rest(&self, project: &Project, name: &str) -> Option<glam::Quat> {
        self.pelvis.as_ref()?.rest(project, name)
    }

    /// Plays the first person view model through `graph`, or not.
    pub fn set_view_graph(&mut self, graph: Option<PlayerGraph>) {
        self.view_graph = graph;
    }

    /// The player's first person graph, when it has one.
    pub fn view_graph(&self) -> Option<&PlayerGraph> {
        self.view_graph.as_ref()
    }

    /// [`PlayerGraph::set_perk_booleans`] on both graphs.
    pub fn set_perk_booleans(&mut self, names: &[String]) {
        for g in self.player_graphs() {
            g.set_perk_booleans(names);
        }
    }

    /// The player's graphs: its own, then the view model's.
    fn player_graphs(&mut self) -> impl Iterator<Item = &mut PlayerGraph> {
        self.player.iter_mut().chain(self.view_graph.iter_mut())
    }

    /// Sends the graph events the fights owe ([`crate::combat::Combat::send_pending`]):
    /// the player's (`shoutStart`, its exhale) to its own graph.
    fn send_pending(&mut self, player: GlobalFormId) {
        if let Some(told) = &mut self.told {
            told.extend(self.combat.owed_events().map(str::to_owned));
        }
        for event in self.combat.take_owed_events(player) {
            // A hand's cast that ended by itself: as if its key was let go.
            let hand = RELEASE_EVENT.iter().position(|&e| e == event);
            if let Some(hand) = hand {
                self.player_act(PlayerAct::Cast {
                    right: hand == sky_runtime::magic::HAND_RIGHT,
                    on: false,
                });
                continue;
            }
            self.player_graph_owed(event);
        }
        // A stagger takes a graph out of its chair: the seat is let go.
        let staggered: Vec<GlobalFormId> = self.combat.staggering().collect();
        for r in staggered {
            if self.ai.knock_off(r)
                && let Some(a) = self.animators.get_mut(&r)
            {
                a.knocked_off();
            }
        }
        self.combat.send_pending(&mut self.animators);
    }

    /// Sends the player's graphs what a cast owes them
    /// ([`PlayerGraph::send_owed`]).
    pub fn player_graph_owed(&mut self, event: &'static str) {
        for g in self.player_graphs() {
            g.send_owed(event);
        }
    }

    /// The player (`player`, its reference) at `from` takes a marker of
    /// the furniture `furniture` ([`crate::player_furniture`]): the
    /// nearest free one, reserved for it; its graph is told the idles
    /// the idle tree picks for it. `None`: no marker to take, or the one
    /// to take is out of [`crate::player_furniture::SEAT_REACH`].
    pub fn player_take_seat(
        &mut self,
        player: GlobalFormId,
        furniture: GlobalFormId,
        from: Vec3,
    ) -> Option<crate::player_furniture::PlayerSeat> {
        use crate::player_furniture::{PlayerSeat, choose_marker};
        let set = &self.ai.furniture;
        let f = set.get(furniture)?;
        let index = choose_marker(f, from, |i| {
            set.user(sky_ai::furniture::Seat {
                furniture,
                marker: i,
            })
            .is_none_or(|u| u == player)
        })?;
        let mut seat = PlayerSeat::of(f, index)?;
        if !crate::player_furniture::within_reach(seat.marker.at, from) {
            return None;
        }
        // Kept out of `seat.marker`, which follows the set's own.
        seat.pose.1 = crate::player_furniture::entry_side(&seat.marker, from);
        let ask = FurnitureAsk {
            actor: player,
            furniture,
            keywords: f.keywords.clone(),
            actor_keywords: Vec::new(),
            anim_type: seat.pose.0.animation_type(),
            entry: seat.pose.1.bit(),
            child: false,
        };
        let keyed = f.markers.iter().any(|m| m.keyword.is_some());
        if !self.ai.furniture.reserve(seat.seat, player) {
            return None;
        }
        self.ai.furniture.set_side(seat.seat, player, seat.pose.1);
        self.combat.player_end_swing();
        if let (Some(tree), Some(g)) = (self.idles.as_deref(), self.player.as_mut()) {
            let events = pose_events(tree, g.project(), &ask, keyed);
            g.set_pose_events(events);
        }
        // A walk ending for it leaves the furniture alone.
        self.driven.taken = true;
        Some(seat)
    }

    /// The furniture with a free chair marker nearest `from` (within
    /// 2048 units), for `--sit 0`.
    pub fn nearest_chair(&self, player: GlobalFormId, from: Vec3) -> Option<GlobalFormId> {
        self.ai
            .furniture
            .nearest_free(
                player,
                from,
                crate::player_furniture::SEAT_REACH,
                from,
                None,
                |_, m| m.kind == MarkerUse::Sit,
            )
            .map(|s| s.furniture)
    }

    /// The player lets go of the marker it holds.
    pub fn player_leave_seat(&mut self, player: GlobalFormId) {
        self.ai.furniture.release(player);
    }

    /// Something the player did, for its graph.
    pub fn player_act(&mut self, act: PlayerAct) {
        if let Some(told) = &mut self.told {
            told.push(format!("{act:?}"));
        }
        for g in self.player_graphs() {
            g.act(act);
        }
    }

    /// The player's side of a killmove, or its break
    /// ([`killmove::PAIR_STOP`]), for both its graphs: the killer's tracks
    /// of the pair when it kills, the victim's when it is killed
    /// ([`crate::combat::Combat::take_player_paired`]).
    pub fn play_player_pair(&mut self, event: &str) {
        let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
        // One on a seat or at a bench is off it first: the pair has him
        // at its own place, and the graphs start afresh to play it.
        if self.ai.furniture.seat_of(me).is_some() {
            self.player_leave_seat(me);
            self.player_leave_furniture();
        }
        let file = (self.combat.killmoves().iter())
            .find(|k| k.victim == me)
            .map(|k| k.clip.as_ref().map(|c| c.1.clone()));
        for g in self.player.iter_mut().chain(self.view_graph.iter_mut()) {
            if event == killmove::PAIR_STOP {
                g.stop_pair();
            } else {
                g.play_pair(event, file.as_ref().map(Option::as_deref));
            }
        }
    }

    /// A save loaded ([`crate::combat::Combat::loaded`]). The player's graphs
    /// outlive the game left behind: a block still up in them (raised at the
    /// load, or when the player died) comes down, or they would not hear the
    /// stance again until the next one; so do a draw, a cast and a shout, and
    /// hands bound in the opening are let go.
    pub fn forget_fights(&mut self) {
        // What the load is about to forget, told below.
        let drawing = self.combat.player.draw.is_some();
        let casting =
            [false, true].map(|right| self.combat.player_casting(usize::from(right)).is_some());
        let shouting =
            self.combat.player_shouting().is_some() || self.combat.player_casting_power();
        // The pairs end with the game left behind: nothing of theirs
        // stays held, and every graph still playing one leaves it, also
        // that of a killer whose clip outlasts its killmove.
        for k in self.combat.killmoves() {
            self.ai.hold(k.attacker, false);
            self.ai.hold(k.victim, false);
        }
        for a in self.animators.values_mut() {
            a.stop_pair();
            a.stop_lunge();
        }
        for g in self.player_graphs() {
            g.stop_pair();
            g.stop_lunge();
            g.free_arms();
            g.drop_cast();
            g.drop_held();
        }
        self.combat.loaded();
        self.player_act(PlayerAct::Block(false));
        if drawing {
            self.player_act(PlayerAct::BowCancel);
        }
        for (right, _) in [false, true].into_iter().zip(casting).filter(|(_, up)| *up) {
            self.player_act(PlayerAct::Cast { right, on: false });
        }
        if shouting {
            if let Some(told) = &mut self.told {
                told.push("shoutStop".to_owned());
            }
            self.player_graph_owed("shoutStop");
        }
    }

    /// Advances the player's graph `dt` seconds for the player as in
    /// `frame`: its foot events become footsteps of `footstep_actor`
    /// ([`AiDriver::take_footsteps`]), and its events go to the scripts
    /// at the next tick. Returns how far an attack's clips moved it
    /// ([`PlayerGraph::take_root_motion`]); zero without a graph.
    pub fn animate_player(
        &mut self,
        frame: &PlayerFrame,
        dt: f32,
        footstep_actor: GlobalFormId,
    ) -> Offset {
        let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
        let mut frame = *frame;
        frame.casting = self.combat.player_cast_poses(me);
        let frame = &frame;
        if let Some(v) = self.view_graph.as_mut() {
            v.update(frame, dt);
            v.take_root_motion();
            for e in v.raised_events() {
                queue_event(&mut self.view_events, 0, None, e);
            }
        }
        let Some(g) = self.player.as_mut() else {
            return Offset::ZERO;
        };
        g.update(frame, dt);
        self.combat.player_power_heard(g);
        self.combat.player_stagger_heard(g);
        let first = self.footsteps.len();
        let told = self.anim_events.len();
        let heard = self.sounds.len();
        for e in g.raised_events() {
            queue_event(&mut self.anim_events, told, None, e);
            queue_sound(&mut self.sounds, heard, me, e);
            let e = heard_as(e, frame.swimming);
            // The swimmer's strokes go the same way ([`swim_sound`]).
            if !is_foot_event(e) && swim_sound(e).is_none() {
                continue;
            }
            let again = self.footsteps[first..].iter().any(|s| s.event == e);
            if !again && self.footsteps.len() < MAX_FOOTSTEPS {
                self.footsteps.push(Footstep {
                    actor: footstep_actor,
                    event: e.to_owned(),
                    feet: frame.feet,
                    speed: frame.speed,
                    ground: crate::audio::Ground::Unknown,
                });
            }
        }
        g.take_root_motion()
    }

    /// Tells the runtime which actors (and the player) have a graph and
    /// what it knows, passes on the events their graphs raised to the
    /// scripts waiting on them, and sends the graphs the events scripts
    /// asked for ([`crate::animation`], `sky_runtime::anim_events`).
    fn sync_animation_events(&mut self, rt: &mut Runtime) {
        let player = rt.player();
        let mut now: HashMap<GlobalFormId, &Arc<Project>> = self
            .animators
            .iter()
            .map(|(r, a)| (*r, a.project()))
            .collect();
        if let Some(g) = &self.player {
            now.insert(player, g.project());
        }
        let gone: Vec<GlobalFormId> = self
            .graphs_told
            .keys()
            .filter(|r| !now.contains_key(r))
            .copied()
            .collect();
        let dropped = !gone.is_empty();
        for r in gone {
            self.graphs_told.remove(&r);
            rt.set_animation_graph(r, None);
        }
        for (r, p) in now {
            let key = Arc::as_ptr(p) as usize;
            if self.graphs_told.get(&r) != Some(&key) {
                let (key, g) = graph_events(&mut self.graph_events, p);
                self.graphs_told.insert(r, key);
                rt.set_animation_graph(r, Some(g));
            }
        }
        if dropped {
            let used: HashSet<usize> = self.graphs_told.values().copied().collect();
            self.graph_events.retain(|k, _| used.contains(k));
        }
        // Before their events are passed on: a mill's user pushes from the
        // first of them.
        self.watch_benches(rt);
        // In the order raised, one sender's run of events at a time.
        let events = std::mem::take(&mut self.anim_events);
        let mut i = 0;
        while i < events.len() {
            let who = events[i].0;
            let end = events[i..]
                .iter()
                .position(|(w, _)| *w != who)
                .map_or(events.len(), |n| i + n);
            let r = who.unwrap_or(player);
            for (_, event) in &events[i..end] {
                self.bench.hear(r, event);
            }
            rt.animation_events(r, events[i..end].iter().map(|(_, e)| e.as_str()));
            i = end;
        }
        let view = std::mem::take(&mut self.view_events);
        rt.second_graph_events(player, view.iter().map(|(_, e)| e.as_str()));
        if self.view_graph.is_none() {
            rt.end_event_waits(player);
        }
        for req in rt.take_animation_requests() {
            let sky_runtime::AnimationRequest::Event { reference, event } = req;
            if reference == player {
                for g in self.player_graphs() {
                    g.play(&event);
                }
            } else if let Some(a) = self.animators.get_mut(&reference) {
                a.play(&event);
            }
        }
        // Only now: the requests above are all taken, an object's too.
        for perch in std::mem::take(&mut self.opened) {
            rt.send_to_graph(perch, "Open");
        }
    }

    /// Tells [`AiDriver::bench`] who is at what now.
    fn watch_benches(&mut self, rt: &Runtime) {
        let player = (rt.player(), self.player_bench, false);
        let (furniture, animators) = (&self.ai.furniture, &self.animators);
        let actors = self.ai.actors().iter().filter_map(|a| {
            let r = a.reference;
            let held = animators.get(&r)?.busy();
            let on = a.pose().and_then(|_| furniture.seat_of(r));
            (!rt.is_dead(r)).then_some((r, on.map(|s| s.furniture), held))
        });
        self.bench.update(actors.chain([player]));
    }

    /// Uses `idles` for the furniture animations instead of reading the
    /// world's on the first tick.
    pub fn set_idles(&mut self, idles: Arc<IdleTree>) {
        self.combat.set_idles(Arc::clone(&idles));
        self.idles = Some(idles);
    }

    /// Adds a cell read by [`CellAi::read`]. Adding a loaded cell again
    /// replaces its navmeshes and drops its actors the new read leaves
    /// out; the actors still in it keep running as they were (package,
    /// procedure, position).
    pub fn add_cell(&mut self, c: CellAi) {
        self.drop_navmeshes(c.cell);
        let ids = c.navmeshes.iter().map(|m| m.id).collect();
        for m in c.navmeshes {
            self.nav.add(m);
        }
        self.cells.insert(c.cell, ids);
        self.combat.set_placed_runes(c.cell, c.runes);
        self.ai.furniture.set_cell(c.cell, c.furniture);
        self.door_use.set_cell(c.cell, c.inner_doors);
        let keep: std::collections::HashSet<GlobalFormId> =
            c.actors.iter().map(|a| a.spec.reference).collect();
        // Only one the last read listed can be left out of this one: one
        // that walked in, or was made at play, was never in the records.
        let was = self.read.insert(c.cell, keep.clone()).unwrap_or_default();
        self.drop_actors(|a| {
            a.cell == Some(c.cell) && was.contains(&a.reference) && !keep.contains(&a.reference)
        });
        for a in c.actors {
            let (reference, weight) = (a.spec.reference, a.recipe.as_ref().map(|r| r.weight));
            self.add_actor(a.spec, a.scale, a.project, a.gear);
            // Its build, for the graph's body morph clips.
            if let (Some(w), Some(animator)) = (weight, self.animators.get_mut(&reference)) {
                animator.set_body_weight(w);
            }
        }
    }

    /// Runs `spec` drawn at `scale`, played through `project` when it has
    /// one ([`crate::animation`]), fighting with `gear`
    /// ([`crate::combat`]); an actor already running keeps its package,
    /// procedure, position and graph, and takes the new scale, capsule and
    /// gear.
    pub fn add_actor(
        &mut self,
        spec: ActorSpec,
        scale: f32,
        project: Option<Arc<Project>>,
        gear: crate::combat::Gear,
    ) {
        self.combat.set_gear(spec.reference, gear);
        let old = self.scales.insert(spec.reference, scale);
        let key = self
            .keys
            .entry(spec.reference)
            .or_insert_with(|| actor_key(spec.reference));
        match project {
            Some(p) => {
                let same = self
                    .animators
                    .get(&spec.reference)
                    .is_some_and(|a| Arc::ptr_eq(a.project(), &p));
                if !same {
                    let phase = sky_render::anim::phase(key, IDLE_SPREAD);
                    self.animators
                        .insert(spec.reference, Animator::new(p, phase));
                }
            }
            None => {
                self.animators.remove(&spec.reference);
            }
        }
        let reference = spec.reference;
        if self.ai.actor(reference).is_none() {
            let flies = spec.modes.flight.is_some();
            self.ai.add(spec);
            self.unasked.push(reference);
            self.give_alias_packages(reference);
            if flies {
                self.flights.added(&mut self.ai, reference);
            }
        } else if old != Some(scale) {
            self.ai.set_capsule(reference, spec.capsule);
        }
        // Held only while its animator gets it up or a killmove has it: a
        // new animator (or none) is not getting up from anything.
        let still = self.animators.get(&reference);
        let still = still.is_some_and(Animator::holds_still);
        self.ai
            .hold(reference, still || self.combat.in_pair(reference));
    }

    /// The quest whose alias gave `actor` its package `package`.
    pub fn package_quest(
        &self,
        actor: GlobalFormId,
        package: GlobalFormId,
    ) -> Option<GlobalFormId> {
        let given = self.aliases.get(&actor)?;
        given.iter().find(|(_, p)| p.id == package).map(|(q, _)| *q)
    }

    /// The packages `reference`'s quest aliases give it now, each with its
    /// quest: it runs them above its own, at once or when it is added.
    pub fn set_alias_packages(
        &mut self,
        reference: GlobalFormId,
        packages: Vec<(GlobalFormId, Package)>,
    ) {
        if packages.is_empty() {
            self.aliases.remove(&reference);
        } else {
            self.aliases.insert(reference, packages);
        }
        self.give_alias_packages(reference);
    }

    fn give_alias_packages(&mut self, reference: GlobalFormId) {
        let given = self.aliases.get(&reference).into_iter().flatten();
        let packages = given.map(|(_, p)| p.clone()).collect();
        self.ai.set_alias_packages(reference, packages);
    }

    /// Drops every cell and actor without telling the runtime (a save is
    /// loading: the new runtime keeps the packages it restored), and
    /// gives the AI the save's actor memories ([`Ai::restore`]): the
    /// cells read again take them.
    pub fn reset(&mut self, memories: Vec<sky_ai::ActorMemory>) {
        let cells: Vec<GlobalFormId> = self.cells.keys().copied().collect();
        for cell in cells {
            self.drop_navmeshes(cell);
            self.combat.set_placed_runes(cell, Vec::new());
            self.ai.furniture.remove_cell(cell);
            self.door_use.remove_cell(cell);
        }
        self.read.clear();
        let actors: Vec<GlobalFormId> = self.ai.actors().iter().map(|a| a.reference).collect();
        for r in actors {
            self.remove_actor(r);
            self.refs.forget(r);
        }
        self.aliases.clear();
        self.driven = player_drive::Driven::default();
        self.departed.clear();
        self.unasked.clear();
        self.footsteps.clear();
        self.sounds.clear();
        self.sleepers.clear();
        self.seats_told.loaded(&memories);
        self.flights.clear(&mut self.ai);
        self.opened.clear();
        self.crashes.clear();
        // The old game's benches went with their graphs.
        self.bench.clear();
        self.player_bench = None;
        // A new runtime: it is told of the graphs again.
        self.graphs_told.clear();
        self.anim_events.clear();
        self.view_events.clear();
        self.seat_events.clear();
        self.sitting.clear();
        // Who left the fight by being dropped here is the old game's: the
        // loaded one's combat targets stay.
        self.combat.forget_departed();
        self.ai.restore(memories);
    }

    /// Stops running `reference` (it left for another space): unlike a
    /// cell unload, the runtime keeps its package.
    pub fn remove_actor(&mut self, reference: GlobalFormId) {
        self.ai.remove(reference);
        self.scales.remove(&reference);
        self.keys.remove(&reference);
        if self.combat.fighter(reference).is_some_and(|f| f.drawn) {
            self.let_go_armed.insert(reference);
        }
        self.animators.remove(&reference);
        self.sitting.remove(&reference);
        self.seats_told.gone(reference);
        self.combat.forget(reference);
        // One that leaves in the air falls from it: its corpse gets the
        // speed it flew at ([`AiDriver::take_crashes`]).
        if let Some(v) = self.flights.forget(reference)
            && self.crashes.len() < MAX_CRASHES
        {
            self.crashes.push((reference, v));
        }
    }

    /// The fliers that left the AI in the air since the last call
    /// ([`AiDriver::remove_actor`]), with the velocity they flew at: the
    /// host gives it to those of them that died or were thrown down, so
    /// that the dragon crashes instead of dropping straight down.
    pub fn take_crashes(&mut self) -> Vec<(GlobalFormId, Vec3)> {
        std::mem::take(&mut self.crashes)
    }

    /// Orders `reference` to fly (see [`crate::flight`]); false when it
    /// is not run, or its race does not fly.
    pub fn fly(&mut self, reference: GlobalFormId, order: sky_ai::flight::Order) -> bool {
        self.flights.fly(&mut self.ai, reference, order)
    }

    /// The flights under way.
    pub fn flights(&self) -> &crate::flight::Flights {
        &self.flights
    }

    /// The flights, for a save (`FLYR`).
    pub fn flight_memories(&self) -> Vec<sky_ai::FlightMemory> {
        self.flights.memories()
    }

    /// Gives the flights of a loaded save: each is taken up when its
    /// actor is run again ([`crate::flight::Flights::restore`]). Call
    /// after [`AiDriver::reset`].
    pub fn restore_flights(&mut self, memories: Vec<sky_ai::FlightMemory>) {
        self.flights.restore(memories);
    }

    /// `reference` gets up from a ragdoll: its graph plays the get-up and
    /// the AI holds it still until that ends ([`Animator::get_up`]).
    /// False when it runs no such graph (it stands at once).
    pub fn get_up(&mut self, reference: GlobalFormId) -> bool {
        let Some(a) = self.animators.get_mut(&reference) else {
            return false;
        };
        let up = a.get_up();
        let still = a.holds_still() || self.combat.in_pair(reference);
        self.ai.hold(reference, still);
        up
    }

    /// Draw scale of a running actor.
    pub fn scale(&self, reference: GlobalFormId) -> Option<f32> {
        self.scales.get(&reference).copied()
    }

    /// Drops a cell's navmeshes and the actors in it, with their cached
    /// records; the runtime forgets the actors' packages on the next tick.
    /// The cached references their packages named stay (record data that
    /// does not change, bounded by the references packages name).
    pub fn remove_cell(&mut self, cell: GlobalFormId) {
        self.drop_navmeshes(cell);
        self.read.remove(&cell);
        self.combat.set_placed_runes(cell, Vec::new());
        self.ai.furniture.remove_cell(cell);
        self.door_use.remove_cell(cell);
        self.drop_actors(|a| a.cell == Some(cell));
    }

    fn drop_navmeshes(&mut self, cell: GlobalFormId) {
        if let Some(ids) = self.cells.remove(&cell) {
            for id in ids {
                self.nav.remove(id);
            }
        }
    }

    /// Removes the actors `gone` names: their scales and cached records
    /// go, and the runtime is told on the next tick.
    fn drop_actors(&mut self, mut gone: impl FnMut(&sky_ai::AiActor) -> bool) {
        let start = self.departed.len();
        let departed = &mut self.departed;
        self.ai.retain(|a| {
            let drop = gone(a);
            if drop {
                departed.push(a.reference);
            }
            !drop
        });
        for r in &self.departed[start..] {
            self.scales.remove(r);
            self.keys.remove(r);
            self.animators.remove(r);
            // Its cell unloaded: the flight is kept for when it is run.
            self.flights.park(*r);
            self.combat.forget(*r);
            self.refs.forget(*r);
        }
    }

    /// References cached for the AI.
    pub fn cached_refs(&self) -> usize {
        self.refs.len()
    }

    /// Whether an actor opened `door` and it has not closed since
    /// ([`crate::door_use`]).
    pub fn door_opened(&self, door: GlobalFormId) -> bool {
        self.door_use.opened(door)
    }

    pub fn has_cell(&self, cell: GlobalFormId) -> bool {
        self.cells.contains_key(&cell)
    }

    /// Runs one AI tick: script re-evaluation requests first, package
    /// events to scripts after.
    pub fn tick(&mut self, f: AiFrame<'_, '_>) -> (Vec<AiEvent>, TickStats) {
        let mut runtime = f.runtime;
        let mut collision = f.collision;
        if self.idles.is_none() {
            let tree = Arc::new(IdleTree::read(f.world));
            self.combat.set_idles(Arc::clone(&tree));
            self.idles = Some(tree);
        }
        let departed = std::mem::take(&mut self.departed);
        let ground = (f.ground_ready)(f.player);
        if let Some(rt) = runtime.as_deref_mut() {
            rt.forget_actor_packages(&departed);
            for a in rt.take_package_evaluations() {
                self.ai.evaluate_package(a);
                self.driven.ai.evaluate_package(a);
            }
            self.sync_stances(rt);
            rt.with_restrained(|r| self.ai.set_restrained(r));
            self.combat.sync_player(f.world, rt);
            self.combat.think(
                &mut self.ai,
                &mut self.animators,
                &self.scales,
                rt,
                f.player,
                (collision.as_deref(), &self.nav),
                f.dt,
            );
            self.combat.tell_casts(&mut self.animators, f.dt);
            self.combat.package_acts(
                &mut self.ai,
                &self.scales,
                rt,
                f.player,
                collision.as_deref(),
                f.dt,
            );
        }
        for r in std::mem::take(&mut self.unasked) {
            let horse = self.refs.get(f.world, r).and_then(|p| p.horse);
            self.ai.set_horse(r, horse);
        }
        let mut host = GameHost {
            world: f.world,
            runtime: runtime.as_deref(),
            refs: &mut self.refs,
            ways: f.ways,
            nav: Some(&self.nav),
            owners: Some(&self.aliases),
        };
        let (events, stats) = self.ai.tick(
            Frame {
                dt: f.dt,
                time: f.time,
                nav: &self.nav,
                collision: collision.as_deref_mut(),
                player: f.player,
                ground_ready: f.ground_ready,
            },
            &mut host,
        );
        self.walk_player(f.world, runtime.as_deref_mut(), f.ways, f.dt, f.time);
        if let Some(rt) = runtime.as_deref() {
            self.drive_flights(rt, collision.as_deref(), f.player, f.dt);
        }
        let opened = self.flights.step(
            f.dt,
            &mut self.ai,
            &mut self.animators,
            collision.as_deref_mut(),
        );
        self.opened = opened;
        self.use_doors(
            f.world,
            f.dt,
            f.player,
            runtime.as_deref_mut(),
            collision.as_deref_mut(),
        );
        self.animate(f.dt, f.player, runtime.as_deref());
        self.combat.hear_casts(&mut self.animators);
        if let Some(rt) = runtime.as_deref_mut() {
            self.sync_animation_events(rt);
        }
        if let Some(rt) = runtime {
            self.tell_furniture(rt);
            self.settle_seats(rt);
            send_package_events(rt, &events);
            self.seat_activators(rt);
            self.combat.resolve(
                &self.ai,
                &self.animators,
                &self.scales,
                rt,
                f.player,
                self.player.as_ref(),
                collision.as_deref(),
                f.dt,
            );
            // After all of the frame's harm. Without a shown space
            // (`ways`) there is no elsewhere.
            let shown = f.ways.is_some_and(|w| w.here.is_some());
            self.combat.report_murders(rt, |rt, victim| {
                shown
                    && !cell_holding(f.world, rt, victim)
                        .is_some_and(|c| self.cells.contains_key(&c))
            });
            if self.combat.take_player_chain() {
                self.tell_player_swing(rt);
            }
            self.send_pending(rt.player());
            // Not while the ground is loading: nothing would be in the way.
            if ground {
                self.answer_sight(f.world, rt, collision.as_deref(), f.player);
            }
        }
        (events, stats)
    }

    /// Puts those who activated furniture (a script's `Activate`, an
    /// `Activate` package) on it: its default processing. The dead and
    /// the disabled are not seated, and one in a cell not loaded is
    /// forgotten (TODO(unverified): what the original does for them).
    pub fn seat_activators(&mut self, rt: &mut Runtime) {
        for (actor, furniture) in rt.take_furniture_uses() {
            // What is no actor here (an activate parent) uses nothing.
            // Nor is a lever or a chain of the `AFNP` kind taken: the
            // idle tree picks no pull for a chain, which would leave him
            // sitting at it and MQ101's gates behind him (#514).
            if self.ai.actor(actor).is_none() || rt.player_stays_off(furniture) {
                continue;
            }
            let gone = rt.is_dead(actor) || rt.is_disabled(actor) || rt.is_disabled(furniture);
            if gone || !self.ai.use_furniture(actor, furniture) {
                eprintln!(
                    "furniture {:08x}: {:08x} activates it and cannot take it",
                    furniture.0, actor.0
                );
            }
        }
    }

    /// The camera the player looks through from now on.
    pub fn look_from(&mut self, eye: Eye) {
        self.eye = Some(eye);
    }

    /// Answers what scripts ask of who sees what ([`crate::sight`]).
    fn answer_sight(
        &mut self,
        world: &World<'_>,
        rt: &mut Runtime,
        collision: Option<&CollisionWorld>,
        player: Vec3,
    ) {
        for (viewer, target) in rt.sight_asks(SIGHT_ASKS) {
            let seen = self.sees(world, rt, collision, player, viewer, target);
            rt.sight_result(viewer, target, seen);
        }
    }

    /// Whether `viewer` sees `target` now; None when one of them is not
    /// loaded (a cell still being read is not a thing looked away from).
    /// A dead viewer and what is disabled see and are seen by nobody.
    fn sees(
        &self,
        world: &World<'_>,
        rt: &Runtime,
        collision: Option<&CollisionWorld>,
        player: Vec3,
        viewer: GlobalFormId,
        target: GlobalFormId,
    ) -> Option<bool> {
        let me = rt.player();
        if rt.is_dead(viewer) || rt.is_disabled(viewer) || rt.is_disabled(target) {
            return Some(false);
        }
        let looked = self.looked_at(world, rt, player, target)?;
        if viewer == me {
            // Without a camera told, from the player's own eyes all round.
            let from = self.eye.map_or(
                player + Vec3::Z * PLAYER_HEIGHT * crate::combat::EYES,
                |e| e.position,
            );
            let eye = self.eye;
            return Some(looked.seen_from(from, collision, |p| eye.is_none_or(|e| e.frames(p))));
        }
        let a = self.ai.actor(viewer)?;
        let (feet, yaw) = (a.feet(), a.yaw());
        let set = &self.combat.config.detection;
        let exterior = matches!(
            rt.parent_cell(viewer).and_then(|c| space_of_cell(world, c)),
            Some(SpaceKey::Exterior(_))
        );
        let from = feet + Vec3::Z * a.capsule().height * crate::combat::EYES;
        Some(looked.seen_from(from, collision, |p| {
            let to = p - feet;
            let off = (to.y.atan2(to.x) - yaw + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            to.length() < set.reach(exterior) && off.abs() <= set.view_cone * 0.5
        }))
    }

    /// The points of `target` to look at, when it is there.
    fn looked_at(
        &self,
        world: &World<'_>,
        rt: &Runtime,
        player: Vec3,
        target: GlobalFormId,
    ) -> Option<Looked> {
        if target == rt.player() {
            return Some(Looked::actor(player, PLAYER_HEIGHT));
        }
        if let Some(a) = self.ai.actor(target) {
            return Some(Looked::actor(a.feet(), a.capsule().height));
        }
        cell_holding(world, rt, target).filter(|c| self.cells.contains_key(c))?;
        let at = Vec3::from(rt.position(target)?);
        let bounds = rt
            .reference_base(target)
            .and_then(|base| {
                world.with_record(base, |_, body| {
                    sky_esp::Subrecords::new(body.data())
                        .filter_map(Result::ok)
                        .find(|s| &s.signature.0 == b"OBND")
                        .and_then(|s| sky_records::field::decode_bounds(s.data).ok())
                })
            })
            .and_then(Result::ok)
            .flatten()
            .unwrap_or_default();
        let corner = |c: [i16; 3]| Vec3::from(c.map(f32::from));
        Some(Looked::object(at, corner(bounds.min), corner(bounds.max)))
    }

    /// What the fliers do on their own ([`crate::flight::Flights::drive`]):
    /// the ones that died or were thrown down in the air leave their
    /// flight (and fall), the others fly their fight or their package.
    fn drive_flights(
        &mut self,
        rt: &Runtime,
        collision: Option<&CollisionWorld>,
        player: Vec3,
        dt: f32,
    ) {
        let fallen: Vec<GlobalFormId> = self
            .flights
            .flying()
            .filter(|&r| rt.is_dead(r) || rt.is_ragdolled(r))
            .collect();
        for r in fallen {
            self.remove_actor(r);
        }
        // Kept flights of actors that died or were disabled meanwhile
        // are dropped (once a second or so).
        if self.flights.waiting() > 0 && self.flight_prune_in <= 0.0 {
            self.flight_prune_in = 1.0;
            self.flights.prune(|r| rt.is_dead(r) || rt.is_disabled(r));
        }
        self.flight_prune_in -= dt;
        let me = rt.player();
        let ai = &self.ai;
        let combat = &self.combat;
        let foes: HashMap<GlobalFormId, Vec3> = self
            .flights
            .fliers()
            .filter_map(|r| {
                let t = combat.fighter(r)?.target?;
                if rt.is_dead(t) || rt.is_disabled(t) {
                    return None;
                }
                let at = if t == me { player } else { ai.actor(t)?.feet() };
                Some((r, at))
            })
            .collect();
        let patrols = Patrols {
            route: &|start| patrol_route(rt, start),
            high: &|p| {
                let w = collision?;
                if w.ground_below(p, AIR_MARKER).is_some() {
                    return Some(false);
                }
                w.ground_below(p, GROUND_REACH).map(|_| true)
            },
            opens: &|r| rt.graph_knows(r, "Open"),
            landing: &|r| {
                let marker = rt.forced_landing_marker(r)?;
                if !rt.same_space(marker, r) {
                    return None;
                }
                let p = rt.placement(marker)?;
                let (at, yaw) = (Vec3::from(p.position), yaw_of(p.angle));
                (at.is_finite() && yaw.is_finite()).then_some((at, yaw))
            },
            terrain: &|start, p| {
                let world = rt.world();
                let cell = world.reference_home_cell(start)?;
                match world.cell_space(cell)? {
                    CellSpace::Exterior { world: space, .. } => world.land_height(space, p.x, p.y),
                    CellSpace::Interior => None,
                }
            },
        };
        self.flights.drive(
            dt,
            &mut self.ai,
            &foes,
            &|r| combat.flight_style(r),
            &patrols,
            &|r| rt.allowed_to_fly(r) && !rt.is_restrained(r),
        );
    }

    /// Whether `actor` sits on a perch it flew to.
    pub(crate) fn on_perch(&self, actor: GlobalFormId) -> bool {
        self.flights.on_perch(actor)
    }

    /// Tells the AI which actors sneak, for the movement type: only those
    /// whose race has a sneaking type are asked (the people's has none
    /// the game's race records name). A swimming actor stays swimming.
    fn sync_stances(&mut self, rt: &Runtime) {
        let sneaking: Vec<(GlobalFormId, sky_ai::Stance)> = self
            .ai
            .actors()
            .iter()
            // A teammate sneaks with the player, with a sneaking movement
            // type or not; one that sneaks is asked until it stands.
            .filter(|a| {
                a.modes().sneak.is_some()
                    || a.stance() == sky_ai::Stance::Sneaking
                    || rt.is_player_teammate(a.reference)
            })
            .map(|a| {
                (
                    a.reference,
                    stance_for(a.stance(), rt.is_sneaking(a.reference)),
                )
            })
            .collect();
        for (r, stance) in sneaking {
            self.ai.set_stance(r, stance);
        }
    }

    /// Tells the runtime who is on furniture and how: `GetSleeping` in
    /// dialogue and perk conditions and Night Thief (those lying on a
    /// bed's or bedroll's marker), and the furniture functions
    /// (`GetSitting`, `IsFurnitureAnimType`, `IsFurnitureEntryType`) of
    /// the actors on a marker and of the player. An actor that got up or
    /// is no longer run is told as using none (#150, #147).
    ///
    /// Unverified: an actor on a marker always reads as in it
    /// (`GetSitting` 3): the enter and exit clips are played by the
    /// animator, which the AI does not wait for, so 2 and 4 are not told.
    pub fn tell_furniture(&mut self, rt: &mut Runtime) {
        use sky_conditions::FurnitureUse;
        let in_use = |kind: MarkerUse, side: sky_ai::furniture::Side| FurnitureUse {
            anim_type: kind.animation_type(),
            entry_type: u32::from(side.bit()) << sky_records::idle::ENTRY_TYPE_SHIFT,
            sitting: 3,
            quick: false,
        };
        let mut users: Vec<(GlobalFormId, FurnitureUse)> = self
            .ai
            .actors()
            .iter()
            // An idle marker is not furniture.
            .filter_map(|a| {
                let (kind, side, _) = a.pose()?;
                (kind != MarkerUse::Stand).then(|| (a.reference, in_use(kind, side)))
            })
            .collect();
        // The player, on the marker the driver reserved for it. Walked by
        // its packages it has one from the walk there on.
        let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
        let driven = self.driven.ai.actors().first();
        if driven.is_none_or(|a| a.pose().is_some())
            && let Some(seat) = self.ai.furniture.seat_of(me)
            && let (Some(m), Some(side)) =
                (self.ai.furniture.marker(seat), self.ai.furniture.side(seat))
            && m.kind != MarkerUse::Stand
        {
            users.push((me, in_use(m.kind, side)));
        }
        let now: HashSet<GlobalFormId> = users
            .iter()
            .filter(|(a, u)| *a != me && u.anim_type == MarkerUse::Sleep.animation_type())
            .map(|(a, _)| *a)
            .collect();
        for &a in self.sleepers.difference(&now) {
            rt.set_sleeping(a, false);
        }
        // Every tick, not only on a change: a loaded save starts the
        // runtime over.
        for &a in &now {
            rt.set_sleeping(a, true);
        }
        self.sleepers = now;
        rt.set_furniture_users(users);
        self.tell_seats(rt);
    }

    /// `OnSit` and `OnGetUp` of the actors the AI runs ([`crate::seats`]).
    /// The player's are the session's.
    fn tell_seats(&mut self, rt: &mut Runtime) {
        for a in self.ai.actors() {
            let idle = a.pose().is_none_or(|p| p.0 == MarkerUse::Stand);
            let on = a.using().filter(|_| !idle).map(|s| s.furniture);
            let (off, sat) = self.seats_told.report(a.reference, on);
            if let Some(f) = off {
                rt.actor_got_up(a.reference, f);
            }
            if let Some(f) = sat {
                rt.actor_sat(a.reference, f);
            }
        }
    }

    /// Opens the inner doors walking actors are about to go through and
    /// closes the ones they left ([`crate::door_use`]): through the
    /// runtime when it runs (the actor activates the door), else by the
    /// door's collision.
    fn use_doors(
        &mut self,
        world: &World<'_>,
        dt: f32,
        player: Vec3,
        mut runtime: Option<&mut Runtime>,
        mut collision: Option<&mut CollisionWorld>,
    ) {
        let mut walkers = Vec::new();
        let mut near = vec![player];
        for a in self.ai.actors() {
            near.push(a.feet());
            if !self.ai.is_held(a.reference)
                && a.pose().is_none()
                && let Some(next) = a.next_corner()
            {
                walkers.push((a.reference, a.feet(), next));
            }
        }
        // One whose race cannot open doors opens none.
        match runtime.as_deref() {
            Some(rt) => walkers.retain(|w| rt.actor_opens_doors(w.0)),
            None => walkers.retain(|w| {
                *self.opens_doors.entry(w.0).or_insert_with(|| {
                    let actor = world.placed_actor(w.0);
                    actor.is_none_or(|a| race_opens_doors(world, a.appearance.race))
                })
            }),
        }
        let work = {
            let rt = runtime.as_deref();
            self.door_use.step(
                &walkers,
                &near,
                &mut |d| {
                    let info = rt?.reference_info(d.reference)?;
                    // A blocked door would only send `OnActivate`.
                    Some((
                        matches!(info.open_state, 1 | 2),
                        info.locked || info.activation_blocked,
                    ))
                },
                dt,
            )
        };
        for (door, who) in work.open {
            match runtime.as_deref_mut() {
                Some(rt) => {
                    if rt.activate(door, Some(who)).action == DefaultAction::Opened {
                        self.door_use.opened_by(door, who);
                    } else {
                        self.door_use.refused(door);
                    }
                }
                None => {
                    if let Some(c) = collision.as_deref_mut() {
                        c.set_collision_enabled(door.0, false);
                    }
                    self.door_use.opened_by(door, who);
                }
            }
        }
        for (door, who) in work.close {
            match runtime.as_deref_mut() {
                Some(rt) => {
                    rt.activate(door, Some(who));
                }
                None => {
                    if let Some(c) = collision.as_deref_mut() {
                        c.set_collision_enabled(door.0, true);
                    }
                }
            }
        }
    }

    /// Advances the actors' graphs `dt` seconds from what the AI did:
    /// every frame near `player`, every [`FAR_ANIMATE_EVERY`] frames
    /// farther than [`FULL_ANIMATE_DISTANCE`] (the renderer keeps those
    /// actors' last pose anyway). An actor getting onto or up from
    /// furniture is held by the AI until its clip is over
    /// ([`Animator::busy`]), and stands where its exit clip left it
    /// ([`Animator::take_landing`]).
    fn animate(&mut self, dt: f32, player: Vec3, runtime: Option<&Runtime>) {
        self.animate_frame = self.animate_frame.wrapping_add(1);
        let mut held = Vec::new();
        let mut landed = Vec::new();
        let mut shoves = Vec::new();
        let mut turns = Vec::new();
        let mut paces = Vec::new();
        let mut holds = Vec::new();
        let mut seats = Vec::new();
        let mut over = Vec::new();
        let mut mults = Vec::new();
        self.holding.clear();
        for (i, a) in self.ai.actors().iter().enumerate() {
            if let Some(rt) = runtime {
                mults.push((a.reference, self.combat.move_mult(rt, a.reference)));
            }
            let Some(anim) = self.animators.get_mut(&a.reference) else {
                continue;
            };
            // Taking a furniture pose: the idle tree picks its animations.
            // An idle marker (stand) has none: a chair's events picked
            // earlier and not taken must not play there.
            if let Some(pose) = a.pose()
                && anim.pose() != Some(pose)
            {
                let tree = self.idles.as_deref().filter(|_| pose.0 != MarkerUse::Stand);
                let events = tree.and_then(|t| {
                    let seat = a.using()?;
                    let f = self.ai.furniture.get(seat.furniture)?;
                    let ask = FurnitureAsk {
                        actor: a.reference,
                        furniture: seat.furniture,
                        keywords: f.keywords.clone(),
                        actor_keywords: f
                            .markers
                            .iter()
                            .filter_map(|m| m.keyword)
                            .filter(|&k| {
                                runtime.is_some_and(|rt| rt.actor_has_keyword(a.reference, k))
                            })
                            .collect(),
                        anim_type: pose.0.animation_type(),
                        entry: pose.1.bit(),
                        child: runtime.is_some_and(|rt| is_child(rt, a.reference)),
                    };
                    let keyed = f.markers.iter().any(|m| m.keyword.is_some());
                    pose_events(t, anim.project(), &ask, keyed)
                });
                anim.set_pose_events(events);
            }
            let near = a.feet().distance(player) <= FULL_ANIMATE_DISTANCE;
            let due = near
                || (self.animate_frame + i as u64).is_multiple_of(FAR_ANIMATE_EVERY)
                || a.pose().is_some() != anim.posed();
            anim.set_sneaking(a.stance() == sky_ai::Stance::Sneaking);
            anim.set_mounted(a.mount().is_some());
            // The graph picks its clips by the speed the actor is asked to
            // move at; the clips' own pace then moves it
            // ([`Animator::pace`]).
            anim.advance(a.feet(), a.yaw(), a.drive_speed(), a.pose(), dt, due);
            if let (Some(rt), Some(tree)) = (runtime, self.idles.as_deref()) {
                let stands = a.pose().is_some_and(|p| p.0 == MarkerUse::Stand);
                let plays = near && stands && !rt.is_dead(a.reference);
                let at = a.using().filter(|_| plays).and_then(|s| {
                    let f = self.ai.furniture.get(s.furniture)?;
                    Some((s.furniture, f.list.as_ref()?, f.wait))
                });
                crate::marker_idles::step(anim, rt, tree, a.reference, at, dt);
            }
            // A lever's or a chain's clip leaves its user standing.
            if due && a.using().is_some() && anim.stood_up() {
                over.push(a.reference);
            }
            // The dead hold nothing, raised again or not.
            if !anim.held().is_empty() {
                if runtime.is_some_and(|rt| rt.is_dead(a.reference)) {
                    anim.drop_held();
                } else {
                    self.holding.push(a.reference);
                }
            }
            // An idle marker is not furniture.
            let on = a
                .pose()
                .filter(|p| p.0 != MarkerUse::Stand)
                .and_then(|_| a.using())
                .map(|s| s.furniture);
            seats.push((a.reference, on, due));
            // The clip that holds it on its seat or bed puts the body at
            // some height above the root: the root goes where that puts
            // the body on the marker.
            if due
                && let (Some(heights), Some(seat), Some((kind, ..))) =
                    (self.pelvis.as_ref(), a.using(), a.pose())
                && let Some(pelvis) = seated_pelvis(heights, anim)
            {
                let scale = self.scales.get(&a.reference).copied().unwrap_or(1.0);
                let held = kind.held_height(pelvis) * scale;
                if let Some(z) = self.ai.furniture.held_root_z(seat, held) {
                    anim.set_root_height(z);
                }
                holds.push((seat, held));
            }
            if due {
                paces.push((a.reference, anim.pace()));
            }
            // An attack's lunge moves the actor (in the frame it faces),
            // and a side or back attack turns it.
            let step = anim.take_root_motion();
            if step.at.truncate().length_squared() > 1e-6 {
                let to_world = glam::Quat::from_rotation_z(a.yaw() - std::f32::consts::FRAC_PI_2);
                shoves.push((a.reference, to_world * step.at));
            }
            if step.turn.is_finite() && step.turn != 0.0 && self.combat.swing_turns(a.reference) {
                turns.push((a.reference, a.yaw() + step.turn));
            }
            // Told to the scripts that wait, and to the bench it is at.
            let heard = on.is_some() || self.bench.at(a.reference);
            if due && runtime.is_some_and(|rt| heard || rt.wants_animation_events(a.reference)) {
                let told = self.anim_events.len();
                for e in anim.raised_events() {
                    queue_event(&mut self.anim_events, told, Some(a.reference), e);
                }
            }
            // What an updated graph raised is new, near or far.
            if due {
                let heard = self.sounds.len();
                for e in anim.raised_events() {
                    queue_sound(&mut self.sounds, heard, a.reference, e);
                }
            }
            // Near actors update every frame, so what they raised is new.
            if near && a.feet().distance(player) <= FOOTSTEP_DISTANCE {
                let first = self.footsteps.len();
                let stroke = |e: &&str| is_foot_event(e) || swim_sound(e).is_some();
                for e in anim.raised_events().filter(stroke) {
                    // Blended clips raise the same trigger each.
                    let again = self.footsteps[first..].iter().any(|s| s.event == e);
                    if !again && self.footsteps.len() < MAX_FOOTSTEPS {
                        self.footsteps.push(Footstep {
                            actor: a.reference,
                            event: e.to_owned(),
                            feet: a.feet(),
                            speed: a.speed(),
                            ground: crate::audio::Ground::Unknown,
                        });
                    }
                }
            }
            if let Some(at) = anim.take_landing() {
                landed.push((a.reference, at));
            }
            let still = anim.holds_still() || self.combat.in_pair(a.reference);
            if still != self.ai.is_held(a.reference) {
                held.push((a.reference, still));
            }
        }
        for (r, h) in held {
            self.ai.hold(r, h);
        }
        for r in over {
            self.ai.furniture_clip_over(r);
        }
        // With no scripts there is nobody to tell, and the list would grow.
        if runtime.is_some() {
            for (r, on, due) in seats {
                self.watch_seat(r, on, due, dt);
            }
        }
        for (seat, height) in holds {
            self.ai.hold_height(seat, height);
        }
        for (r, delta) in shoves {
            let delta = match runtime {
                Some(rt) => {
                    let player = (rt.player(), player);
                    self.combat
                        .stop_push(&self.ai, &self.scales, player, r, delta)
                }
                None => delta,
            };
            self.ai.shove(r, delta);
        }
        for (r, yaw) in turns {
            self.ai.set_yaw(r, yaw);
        }
        for (r, mult) in mults {
            self.ai.set_speed_mult(r, mult);
        }
        for (r, pace) in paces {
            self.ai.set_pace(r, pace);
        }
        // Up from furniture whose exit clip moved it: it stands where the
        // clip ended.
        for (r, (feet, yaw)) in landed {
            self.ai.teleport(r, feet);
            self.ai.set_yaw(r, yaw);
        }
    }

    /// The foot events raised near the player since the last call.
    pub fn take_footsteps(&mut self) -> Vec<Footstep> {
        std::mem::take(&mut self.footsteps)
    }

    /// The sounds the actors' graphs (the player's too) asked for since
    /// the last call.
    pub fn take_sounds(&mut self) -> Vec<AnimSound> {
        std::mem::take(&mut self.sounds)
    }

    /// Where the running actor `reference` stands.
    pub fn actor_feet(&self, reference: GlobalFormId) -> Option<Vec3> {
        let mut actors = self.ai.actors().iter();
        let a = actors.find(|a| a.reference == reference)?;
        self.animators.contains_key(&reference).then(|| a.feet())
    }

    /// The graph of a running actor.
    pub fn animator(&self, reference: GlobalFormId) -> Option<&Animator> {
        self.animators.get(&reference)
    }

    /// Weapons drawn or put away since the last call, by draw key: the
    /// weapon now in hand (0 melee, 1 ranged), or none.
    pub fn take_weapon_changes(&mut self) -> Vec<(&str, Option<u8>)> {
        // The scene keeps the weapon of one drawn again in hand: it is
        // told once that one runs, so a corpse or one thrown down, which
        // does not, keeps what it held.
        let keys = &self.keys;
        let mut out = Vec::new();
        self.let_go_armed.retain(|r| match keys.get(r) {
            Some(key) => {
                out.push((key.as_str(), None));
                false
            }
            None => true,
        });
        let changes = self.combat.take_weapon_changes();
        out.extend(
            changes
                .into_iter()
                .filter_map(|(r, hand)| Some((keys.get(&r)?.as_str(), hand))),
        );
        out
    }

    /// The player bashes whoever stands in front of it (see
    /// [`crate::combat::Combat::player_bash`]).
    pub fn player_bash(
        &mut self,
        rt: &mut Runtime,
        feet: Vec3,
        yaw: f32,
    ) -> Option<crate::combat::Blow> {
        let blow = self
            .combat
            .player_bash(&self.ai, &self.scales, rt, feet, yaw);
        self.send_pending(rt.player());
        blow
    }

    /// The player pressed an attack key with the hands of `swing` (see
    /// [`crate::combat::Combat::player_press`]): a swing that starts is
    /// told to its graphs; its hit comes with a later [`AiDriver::tick`].
    pub fn player_press(
        &mut self,
        rt: &mut Runtime,
        at: (Vec3, f32),
        swing: crate::combat::Swing,
        power: bool,
        collision: Option<&CollisionWorld>,
    ) -> crate::combat::swing::Press {
        let press = self.combat.player_press(
            &self.ai,
            &self.scales,
            rt,
            at,
            swing,
            power,
            self.player.as_ref().map(PlayerGraph::animator),
            collision,
        );
        // A combo's press inside its window also ends the swing before.
        if press == crate::combat::swing::Press::Started {
            self.tell_player_swing(rt);
        }
        self.send_pending(rt.player());
        press
    }

    /// The console's `killmove` ([`crate::combat::Combat::console_killmove`]):
    /// the pair starts and the attacker's graphs are told.
    pub(crate) fn console_killmove(
        &mut self,
        rt: &mut Runtime,
        (attacker, feet, yaw): (GlobalFormId, Vec3, f32),
        target: GlobalFormId,
        event: Option<&str>,
    ) -> Result<String, &'static str> {
        let me = rt.player();
        let graph = if attacker == me {
            self.player.as_ref().map(PlayerGraph::animator)
        } else {
            self.animators.get(&attacker)
        };
        let event = self.combat.console_killmove(
            &self.ai,
            rt,
            (attacker, feet, yaw),
            target,
            event,
            graph,
        )?;
        if attacker == me {
            self.play_player_pair(&event);
        } else {
            self.ai.set_yaw(attacker, yaw);
            if let Some(a) = self.animators.get_mut(&attacker) {
                a.play_pair(&event, true);
            }
        }
        Ok(event)
    }

    /// Tells the player's graphs of the swing that started.
    fn tell_player_swing(&mut self, rt: &Runtime) {
        let Some(s) = self.combat.player_swinging() else {
            return;
        };
        let act = if let Some(event) = s.sprint {
            PlayerAct::SprintAttack(event)
        } else if s.bash && s.power {
            PlayerAct::PowerBash
        } else if s.bash {
            PlayerAct::Bash
        } else {
            PlayerAct::Attack {
                swing: s.swing,
                power: s.power,
            }
        };
        let speeds = self.combat.swing_speeds(rt, rt.player());
        for g in self.player_graphs() {
            g.set_weapon_speeds(speeds);
            g.act(act);
        }
    }

    /// The player swings at whoever stands in front of it (see
    /// [`crate::combat::Combat::player_attack`]).
    pub fn player_attack(
        &mut self,
        rt: &mut Runtime,
        feet: Vec3,
        yaw: f32,
        power: bool,
    ) -> Option<crate::combat::Blow> {
        self.player_swing(rt, (feet, yaw), crate::combat::Swing::Right, power, None)
    }

    /// The player swings with the hands of `swing` (see
    /// [`crate::combat::Combat::player_swing`]).
    pub fn player_swing(
        &mut self,
        rt: &mut Runtime,
        at: (Vec3, f32),
        swing: crate::combat::Swing,
        power: bool,
        collision: Option<&CollisionWorld>,
    ) -> Option<crate::combat::Blow> {
        let blow = self.combat.player_swing(
            &self.ai,
            &self.scales,
            rt,
            at,
            swing,
            power,
            self.player.as_ref().map(PlayerGraph::animator),
            collision,
        );
        self.send_pending(rt.player());
        blow
    }

    /// The player lets go of the spell in `hand` (see
    /// [`crate::combat::Combat::player_cast_release`]).
    pub fn player_cast_release(
        &mut self,
        rt: &mut Runtime,
        collision: Option<&CollisionWorld>,
        feet: Vec3,
        from: Vec3,
        dir: Vec3,
        hand: usize,
    ) -> Result<crate::combat::CastReport, crate::combat::NoCast> {
        self.combat.player_cast_release(
            &self.ai,
            &self.scales,
            rt,
            collision,
            feet,
            from,
            dir,
            hand,
        )
    }

    /// The player lets go of the shout key (see
    /// [`crate::combat::Combat::player_shout_release`]).
    pub fn player_shout_release(
        &mut self,
        rt: &mut Runtime,
        collision: Option<&CollisionWorld>,
        feet: Vec3,
        from: Vec3,
        dir: Vec3,
    ) -> Result<crate::combat::shout::ShoutReport, sky_runtime::shouts::NoShout> {
        let r = self.combat.player_shout_release(
            &self.ai,
            &self.scales,
            rt,
            collision,
            feet,
            from,
            dir,
        );
        // Without a graph a power goes here and now.
        let graphed = self.player.is_some();
        self.combat
            .player_power_step(&self.ai, &self.scales, rt, feet, collision, graphed, 0.0);
        self.send_pending(rt.player());
        r
    }

    /// The draw key and meshes of everyone who holds something, the
    /// player's two bodies too, for `Scene::set_held_objects`.
    pub fn held_objects(&mut self, world: &World<'_>) -> Vec<(&str, Vec<String>)> {
        let npcs = self.holding.iter().filter_map(|r| {
            let held = self.animators.get(r)?.held();
            Some((self.keys.get(r)?.as_str(), held))
        });
        let third = self.player.as_ref().map(|g| (PLAYER_KEY, g.held()));
        let first = self.view_graph.as_ref().map(|g| (VIEW_MODEL_KEY, g.held()));
        let players = third.into_iter().chain(first);
        let mut out = Vec::new();
        for (key, held) in npcs.chain(players.filter(|(_, h)| !h.is_empty())) {
            let models = self
                .anim_models
                .get_or_insert_with(|| anim_objects::Models::read(world))
                .shown(held);
            if !models.is_empty() {
                out.push((key, models));
            }
        }
        out
    }

    /// Each actor's draw key, transform and the clips its graph plays
    /// (`None` without a graph), for `Scene::set_actor_motion`. An actor
    /// whose clip's root motion places it (getting on or off furniture)
    /// is drawn there ([`Animator::placement`]).
    pub fn motions(&self) -> impl Iterator<Item = (&str, Mat4, Option<ClipMix>)> + '_ {
        self.ai.actors().iter().filter_map(|a| {
            let scale = self.scales.get(&a.reference).copied().unwrap_or(1.0);
            let anim = self.animators.get(&a.reference);
            let (feet, yaw) = anim
                .and_then(Animator::placement)
                .unwrap_or((a.feet(), a.yaw()));
            let place = match self.rides.get(&a.reference) {
                Some(&ride) => ride * Mat4::from_scale(Vec3::splat(scale)),
                None => match a.mount().and_then(|h| self.saddle(h)) {
                    Some((seat, yaw)) => actor_matrix(seat, yaw, scale),
                    None => actor_matrix(feet, yaw, scale),
                },
            };
            Some((
                self.keys.get(&a.reference)?.as_str(),
                place,
                // A killmove's victim plays the second side of the pair,
                // also once dead and past the killmove.
                anim.map(|m| m.mix().with_support(m.plays_victim())),
            ))
        })
    }
}

/// The chain of linked references from the patrol marker `start`.
fn patrol_route(rt: &Runtime, start: GlobalFormId) -> Route {
    let mut route = Route::default();
    let mut seen = Vec::new();
    let mut next = Some(start);
    while let Some(marker) = next.filter(|_| seen.len() < MAX_PATROL_LEGS) {
        if seen.contains(&marker) {
            route.looped = marker == start;
            break;
        }
        seen.push(marker);
        let Some(at) = rt
            .position(marker)
            .map(Vec3::from)
            .filter(|p| p.is_finite())
        else {
            break;
        };
        // A leg is known by where it goes: two markers in one place are
        // one.
        if route.points.last() != Some(&at) {
            route.points.push(at);
        }
        next = rt.linked_reference(marker, None);
    }
    route
}

/// The pelvis height of the pose the graph is getting into or holds, when
/// its clips newly tell it: the end of the enter clip, then the clip that
/// holds the pose.
fn seated_pelvis(heights: &crate::pelvis::PelvisHeights, anim: &mut Animator) -> Option<f32> {
    let p = Arc::clone(anim.project());
    anim.new_enter_clip()
        .and_then(|c| heights.end_height(&p, c))
        .or_else(|| heights.height(&p, anim.new_hold_clip()?))
}

/// `IsChild`, as the runtime answers it.
fn is_child(rt: &Runtime, actor: GlobalFormId) -> bool {
    use sky_conditions::{Against, Param};
    use sky_records::condition::{Operator, RunOn};
    let cond = Cond {
        function: 365,
        operator: Some(Operator::Equal),
        or: false,
        swap_subject_target: false,
        against: Against::Float(1.0),
        params: [Param::None, Param::None],
        run_on: RunOn::Subject,
        reference: None,
        param3: -1,
        link_keyword: None,
    };
    rt.conditions_pass(actor, &[cond])
}

/// The load order's `iSandboxSleep*` settings, the CK wiki's defaults
/// where it sets none (the masters set none).
pub fn sleep_hours(world: &World<'_>) -> sky_ai::SleepHours {
    let get = |name: &str, or: f32| {
        crate::physics::game_setting_i32(world, name).map_or(or, |v| v as f32)
    };
    let d = sky_ai::SleepHours::default();
    sky_ai::SleepHours {
        start: (
            get("iSandboxSleepStartMin", d.start.0),
            get("iSandboxSleepStartMax", d.start.1),
        ),
        duration: (
            get("iSandboxSleepDurationMin", d.duration.0),
            get("iSandboxSleepDurationMax", d.duration.1),
        ),
    }
}

/// The stance an actor takes when the game says whether it sneaks: a
/// swimming one keeps swimming (nothing else sets it, and sneaking does
/// not take the swimming movement type away).
fn stance_for(current: sky_ai::Stance, sneaking: bool) -> sky_ai::Stance {
    use sky_ai::Stance;
    match (current, sneaking) {
        (Stance::Swimming, _) => Stance::Swimming,
        (_, true) => Stance::Sneaking,
        (_, false) => Stance::Standing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Input `i` of a `UseMagic`, holding what `fill` puts in it.
    fn input(i: u8, fill: impl FnOnce(&mut RawValue)) -> RawValue {
        let mut v = RawValue {
            index: Some(i),
            location: None,
            target: None,
            flag: None,
            number: None,
            topic: None,
            object: None,
            object_type: None,
        };
        fill(&mut v);
        v
    }

    /// The templates spell the same input with and without spaces.
    #[test]
    fn a_sandboxs_inputs_are_read_as_both_templates_spell_them() {
        let names = [
            "AllowSitting",
            "Allow Special Furniture?",
            "AllowIdleMarkers",
            "AllowSleeping",
        ];
        let names: Vec<(u8, String)> = (0u8..).zip(names.map(str::to_owned)).collect();
        let values: Vec<RawValue> = (0..4)
            .map(|i| input(i, |v| v.flag = Some(i == 3)))
            .collect();
        let allow = allow_of(&[0, 1, 2, 3], &names, &[&values]);
        assert_eq!(
            (
                allow.furniture,
                allow.special,
                allow.idle_markers,
                allow.sleeping
            ),
            (false, false, false, true)
        );
    }

    /// The inputs are read in the order of the CK wiki's procedure page;
    /// a spell that is no form (a type) gives no act.
    #[test]
    fn a_use_magic_reads_its_inputs_in_order() {
        let spell = GlobalFormId(0x12FCD);
        let marker = sky_ai::Target::Reference(GlobalFormId(7));
        let mut values = vec![
            input(3, |v| v.object = Some(spell)),
            input(4, |v| v.target = Some(marker)),
            input(5, |v| v.flag = Some(true)),
            input(12, |v| v.flag = Some(true)),
        ];
        for (i, n) in (6..=11).zip([2.0, 3.0, 1.0, 5.0, 4.0, 6.0]) {
            values.push(input(i, |v| v.number = Some(n)));
        }
        let reads: Vec<u8> = (2..=12).collect();
        let act = act_of("UseMagic", &reads, &[&values], true).expect("an act");
        assert_eq!(act.target, marker);
        assert!(act.hold_when_blocked);
        let casts = sky_ai::Casts {
            spell,
            time: (2.0, 3.0),
            cooldown: (1.0, 5.0),
            number: (4.0, 6.0),
            dual: true,
            repeat: true,
        };
        assert_eq!(act.deed, sky_ai::Deed::Cast(casts));
        values[0].object = None;
        assert_eq!(act_of("UseMagic", &reads, &[&values], false), None);
        assert_eq!(act_of("UseWeapon", &reads, &[&values], false), None);
    }

    /// The inputs of a `UseWeapon` are read in the order of its CK wiki
    /// page; `HoldWhenBlocked` is the ninth.
    #[test]
    fn a_use_weapon_reads_its_inputs_in_order() {
        let marker = sky_ai::Target::Reference(GlobalFormId(7));
        let mut values = vec![
            input(1, |v| v.object_type = Some(20)),
            input(2, |v| v.target = Some(marker)),
        ];
        for i in [4, 5, 7, 8, 14, 16] {
            values.push(input(i, |v| v.flag = Some(true)));
        }
        for (i, n) in (9..=13).zip([2.0, 5.0, 3.0, 1.0, 4.0]) {
            values.push(input(i, |v| v.number = Some(n)));
        }
        let reads: Vec<u8> = (0..18).collect();
        let act = act_of("UseWeapon", &reads, &[&values], false).expect("an act");
        assert_eq!(act.target, marker);
        assert!(act.hold_when_blocked);
        let uses = sky_ai::Uses {
            arm: sky_ai::Arm::Ranged,
            always_hit: false,
            repeat: true,
            harmless: true,
            pause: Some((2.0, 5.0)),
            volleys: 3.0,
            shots: (1.0, 4.0),
            starts_fight: true,
            power: true,
        };
        assert_eq!(act.deed, sky_ai::Deed::Weapon(uses));
        // A creature's own weapons ("Weapons: None") are not done.
        values[0].object_type = Some(18);
        assert_eq!(act_of("UseWeapon", &reads, &[&values], false), None);
    }

    #[test]
    fn a_swimming_actor_keeps_its_stance_when_the_game_syncs_sneaking() {
        use sky_ai::Stance;
        assert_eq!(stance_for(Stance::Standing, true), Stance::Sneaking);
        assert_eq!(stance_for(Stance::Sneaking, false), Stance::Standing);
        assert_eq!(stance_for(Stance::Swimming, false), Stance::Swimming);
        assert_eq!(stance_for(Stance::Swimming, true), Stance::Swimming);
    }

    #[test]
    fn an_update_asks_for_each_sound_once_and_not_for_the_swimmers() {
        let mut queue = Vec::new();
        let who = GlobalFormId(1);
        for e in [
            "SoundPlay.WPNBowFire",
            "SoundPlay.WPNBowFire",
            "SoundPlay.FSTSwimSwim",
            "FootLeft",
            "SoundStop.WPNBowFire",
        ] {
            queue_sound(&mut queue, 0, who, e);
        }
        let kinds: Vec<_> = queue.iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [CueKind::Play, CueKind::Stop]);
    }

    #[test]
    fn foot_events_are_the_footstep_tags() {
        for e in ["FootLeft", "FootSprintRight", "footscuffleft", "FootFront"] {
            assert!(is_foot_event(e), "{e}");
        }
        for e in ["Foot", "moveStart", "SoundPlay.NPCFootstep", "", "Fo"] {
            assert!(!is_foot_event(e), "{e}");
        }
    }

    #[test]
    fn an_update_s_events_go_to_scripts_once_each_in_order() {
        let a = Some(GlobalFormId::new(0, 0x10));
        let mut q = vec![(a, "FootLeft".to_owned())];
        let from = q.len();
        for e in ["weaponSwing", "FootLeft", "weaponSwing", "preHitFrame"] {
            queue_event(&mut q, from, None, e);
        }
        let names: Vec<&str> = q.iter().map(|(_, e)| e.as_str()).collect();
        // The earlier update's FootLeft is its own.
        assert_eq!(
            names,
            ["FootLeft", "weaponSwing", "FootLeft", "preHitFrame"]
        );
        while q.len() < MAX_ANIMATION_EVENTS {
            q.push((a, String::new()));
        }
        let from = q.len();
        queue_event(&mut q, from, a, "attackStop");
        assert_eq!(q.len(), MAX_ANIMATION_EVENTS, "capped");
    }

    #[test]
    fn matrices_round_trip_the_stored_heading() {
        for h in [0.0f32, 0.7, 2.0, -1.2] {
            let yaw = yaw_of([0.0, 0.0, h]);
            let m = actor_matrix(Vec3::new(1.0, 2.0, 3.0), yaw, 1.0);
            let stored = model_matrix(&Transform {
                position: [1.0, 2.0, 3.0],
                rotation: [0.0, 0.0, h],
                scale: 1.0,
            });
            assert!(m.abs_diff_eq(stored, 1e-5), "{h}");
            // The AI's heading is where the model's +y (its front) points.
            let front = m.transform_vector3(Vec3::Y);
            assert!((front.y.atan2(front.x) - yaw).abs() % std::f32::consts::TAU < 1e-4);
        }
    }

    fn spec(r: u32, c: GlobalFormId) -> ActorSpec {
        ActorSpec {
            reference: GlobalFormId::new(0, r),
            packages: Vec::new(),
            feet: Vec3::ZERO,
            yaw: 0.0,
            editor_cell: Some(c),
            cell: Some(c),
            capsule: sky_physics::PlayerConfig::default(),
            modes: Default::default(),
        }
    }

    fn empty_mesh(id: u32) -> Arc<NavMeshData> {
        Arc::new(NavMeshData {
            room: None,
            id: GlobalFormId::new(0, id),
            vertices: Vec::new(),
            triangles: Vec::new(),
            doors: Vec::new(),
        })
    }

    #[test]
    fn removing_a_cell_forgets_its_actors_and_only_their_cached_references() {
        let cell = GlobalFormId::new(0, 0x10);
        let other = GlobalFormId::new(0, 0x11);
        let mut d = AiDriver::new(AiConfig::default());
        for (c, r) in [(cell, 0x20), (other, 0x21)] {
            d.add_cell(CellAi {
                disabled: Vec::new(),
                cell: c,
                navmeshes: Vec::new(),
                actors: vec![CellActor::bare(spec(r, c), 1.0)],
                doors: Vec::new(),
                furniture: Vec::new(),
                inner_doors: Vec::new(),
                runes: Vec::new(),
            });
        }
        // The departing actor, the other cell's actor and a marker.
        for r in [0x20, 0x21, 0x30] {
            d.refs.refs.insert(GlobalFormId::new(0, r), None);
        }
        d.remove_cell(cell);
        assert_eq!(d.cached_refs(), 2);
        assert!(!d.refs.refs.contains_key(&GlobalFormId::new(0, 0x20)));
        assert_eq!(d.departed, [GlobalFormId::new(0, 0x20)]);
        assert!(d.ai.actor(GlobalFormId::new(0, 0x20)).is_none());
        assert!(d.ai.actor(GlobalFormId::new(0, 0x21)).is_some());
        assert_eq!(d.scales.len(), 1);
    }

    #[test]
    fn one_that_walked_on_goes_with_the_cell_it_is_in() {
        let [added, entered] = [0x10, 0x11].map(|n| GlobalFormId::new(0, n));
        let id = GlobalFormId::new(0, 0x20);
        let mut d = AiDriver::new(AiConfig::default());
        let cell = |cell, actors| CellAi {
            disabled: Vec::new(),
            cell,
            navmeshes: Vec::new(),
            actors,
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        };
        d.add_cell(cell(added, vec![CellActor::bare(spec(0x20, added), 1.0)]));
        d.ai.set_cell(id, entered);
        d.remove_cell(added);
        assert!(d.ai.actor(id).is_some(), "the cell it left");
        // Reading the one it is in, which does not list it, keeps it.
        d.add_cell(cell(entered, Vec::new()));
        assert!(d.ai.actor(id).is_some(), "the read of the cell it is in");
        d.remove_cell(entered);
        assert!(d.ai.actor(id).is_none());
    }

    #[test]
    fn adding_a_loaded_cell_again_keeps_the_actors_still_in_it() {
        let world = sky_world::testutil::doors_world().expect("world");
        let cell = GlobalFormId::new(0, 0x10);
        let id = |n| GlobalFormId::new(0, n);
        // No time budget: a slow machine must not defer the one tick this
        // test looks at.
        let mut d = AiDriver::new(AiConfig {
            budget: std::time::Duration::from_secs(3600),
            ..AiConfig::default()
        });
        let wait = Package {
            id: id(0x50),
            edid: "Wait".into(),
            procedure: ProcedureKind::Wait,
            schedule: ANY_TIME,
            conditions: Vec::new(),
            location: None,
            target: None,
            gait: sky_physics::Gait::Walk,
            allow: Default::default(),
            tree: None,
            ignore_combat: false,
            weapon_drawn: false,
            combat_style: None,
            default_list: false,
            greet: None,
            act: None,
        };
        let with_package = |r| ActorSpec {
            packages: vec![wait.clone()],
            ..spec(r, cell)
        };
        d.add_cell(CellAi {
            disabled: Vec::new(),
            cell,
            navmeshes: vec![empty_mesh(0x40)],
            actors: vec![
                CellActor::bare(with_package(0x20), 1.0),
                CellActor::bare(spec(0x21, cell), 1.0),
            ],
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        });
        let ready = |_: Vec3| true;
        d.tick(AiFrame {
            world: &world,
            runtime: None,
            collision: None,
            player: Vec3::ZERO,
            dt: 0.1,
            time: GameTime::from_days_since_start(0.5),
            ground_ready: &ready,
            ways: None,
        });
        let running = |d: &AiDriver| d.ai.actor(id(0x20)).and_then(|a| a.package().map(|p| p.id));
        assert_eq!(running(&d), Some(id(0x50)));
        // Moved off its editor spot: the actor (its package, procedure and
        // position) must survive the reload.
        let moved = Vec3::new(50.0, 0.0, 0.0);
        d.ai.teleport(id(0x20), moved);
        for r in [0x20, 0x21, 0x30] {
            d.refs.refs.insert(id(r), None);
        }
        // Read again: 0x21 is gone (disabled since), 0x22 is new, the
        // navmesh changed and 0x20 is twice the size.
        let mut bigger = with_package(0x20);
        bigger.capsule = scaled_capsule(bigger.capsule, 2.0);
        d.add_cell(CellAi {
            disabled: Vec::new(),
            cell,
            navmeshes: vec![empty_mesh(0x41)],
            actors: vec![
                CellActor::bare(bigger, 2.0),
                CellActor::bare(spec(0x22, cell), 1.0),
            ],
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        });
        let kept = d.ai.actor(id(0x20)).map(|a| a.feet());
        assert_eq!(kept, Some(moved), "the kept actor was not reset");
        assert_eq!(running(&d), Some(id(0x50)), "the kept actor's package");
        let height = d.ai.actor(id(0x20)).map(|a| a.capsule().height);
        assert_eq!(
            height,
            Some(PlayerConfig::default().height * 2.0),
            "the capsule follows the scale"
        );
        assert!(d.ai.actor(id(0x21)).is_none());
        assert!(d.ai.actor(id(0x22)).is_some());
        assert_eq!(d.departed, [id(0x21)]);
        // Only the departed actor's record was dropped from the cache.
        assert!(!d.refs.refs.contains_key(&id(0x21)));
        assert!(d.refs.refs.contains_key(&id(0x20)) && d.refs.refs.contains_key(&id(0x30)));
        assert!(!d.nav.contains(id(0x40)));
        assert!(d.nav.contains(id(0x41)));
        assert_eq!(d.scales.get(&id(0x20)), Some(&2.0));
        assert_eq!(d.scales.len(), 2);
    }

    #[test]
    fn the_reference_cache_is_bounded() {
        let world = sky_world::testutil::doors_world().expect("world");
        let mut refs = RefCache::default();
        for n in 0..RefCache::LIMIT as u32 + 10 {
            refs.get(&world, GlobalFormId::new(0, 0x10_0000 + n));
        }
        assert!(refs.len() <= RefCache::LIMIT, "{}", refs.len());
        assert!(refs.len() >= 10);
    }

    /// On screen as offstage: of two doors into the place's space, the
    /// shorter walk, on both sides of the door together.
    #[test]
    fn of_two_doors_into_a_space_the_shorter_walk_is_taken() {
        let hall = SpaceKey::Interior(GlobalFormId::new(0, 0x900));
        let door = |at: f32, lets_out: f32| WayOut {
            door: Vec3::new(at, 0.0, 0.0),
            to: hall,
            arrival: Vec3::new(lets_out, 0.0, 0.0),
            reference: None,
        };
        let ways = Ways {
            here: Some(SpaceKey::Exterior(GlobalFormId::new(0, 0x3C))),
            doors: vec![door(100.0, 3000.0), door(600.0, 0.0)],
            toward: HashMap::new(),
        };
        let taken = |from: f32, goal: f32| {
            let at = |x: f32| Some(Vec3::new(x, 0.0, 0.0));
            ways.door_to(hall, at(from), at(goal))
                .expect("a door")
                .door
                .x
        };
        assert_eq!(taken(0.0, 100.0), 600.0);
        assert_eq!(taken(0.0, 2900.0), 100.0);
        // Both let out as near the goal: the one nearer the walker.
        assert_eq!(taken(0.0, 1500.0), 100.0);
        assert_eq!(taken(900.0, 1500.0), 600.0);
        // Hostile places still pick a door.
        for x in [f32::NAN, f32::INFINITY, 1e30] {
            let at = Some(Vec3::splat(x));
            assert!(ways.door_to(hall, at, at).is_some(), "{x}");
        }
    }

    /// With no shown door into a place's interior, a door into the
    /// worldspace it is reached from leads toward it.
    #[test]
    fn a_door_out_to_the_worldspace_leads_toward_an_interior_beyond() {
        let ws = SpaceKey::Exterior(GlobalFormId::new(0, 0x3C));
        let hall = SpaceKey::Interior(GlobalFormId::new(0, 0x900));
        let other = SpaceKey::Interior(GlobalFormId::new(0, 0x901));
        let out = WayOut {
            door: Vec3::new(1.0, 2.0, 0.0),
            to: ws,
            arrival: Vec3::ZERO,
            reference: None,
        };
        let mut ways = Ways {
            here: Some(other),
            doors: vec![out],
            toward: HashMap::new(),
        };
        assert!(ways.door_to(hall, None, None).is_none());
        // The hall is one door from the worldspace, which is one from here.
        ways.toward
            .insert(hall, Depths::from([(hall, 0), (ws, 1), (other, 2)]));
        assert_eq!(ways.door_to(hall, None, None), Some(&out));
        assert!(ways.leads_toward(ws, hall));
        assert!(!ways.leads_toward(other, hall));
        // From a space nearer the hall than the worldspace, the door out
        // to it leads away.
        ways.here = Some(SpaceKey::Interior(GlobalFormId::new(0, 0x902)));
        let beside = ways.here.unwrap();
        let depths = [(hall, 0), (ws, 1), (other, 2), (beside, 1)];
        ways.toward.insert(hall, Depths::from(depths));
        assert!(ways.door_to(hall, None, None).is_none());
        assert!(!ways.leads_toward(ws, hall));
    }
}
