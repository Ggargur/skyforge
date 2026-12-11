//! The game's sections, for state that lives outside the runtime:
//! `AIPR` (what each actor's AI was doing), `PHYS` (simulated clutter),
//! `RGDL` (corpses' ragdolls); and `SOND` (the sounds `PlayAndWait`
//! stacks wait on, which the runtime keeps).
//!
//! Every form that is gone drops the entry holding it. A number that is
//! not finite, a part, node or trail beyond what the game makes, and an
//! entry listed twice are refused as corrupt.

use glam::{Quat, Vec3};
use sky_ai::furniture::{MarkerUse, Seat};
use sky_ai::procedure::{PATROL_TRAIL, Patrol, Phase, Procedure, Then};
use sky_ai::{ActorMemory, ProcedureKind};
use sky_loadorder::GlobalFormId;
use sky_physics::{BodyState, Gait, RagdollBodyState, RagdollState};
use sky_runtime::{RuntimeSnapshot, SoundPlay};

use crate::WorldState;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// Bodies a ragdoll has at most (the human skeleton has 18).
pub const MAX_RAGDOLL_BODIES: usize = 256;

fn corrupt(what: &str) -> Error {
    Error::Corrupt(what.into())
}

fn f32_ok(r: &mut Reader<'_>) -> Result<f32> {
    let x = r.f32()?;
    if x.is_finite() {
        Ok(x)
    } else {
        Err(Error::Corrupt(format!("game state number {x}")))
    }
}

fn v3(w: &mut Writer<'_>, v: Vec3) {
    w.f32(v.x);
    w.f32(v.y);
    w.f32(v.z);
}

fn read_v3(r: &mut Reader<'_>) -> Result<Vec3> {
    Ok(Vec3::new(f32_ok(r)?, f32_ok(r)?, f32_ok(r)?))
}

fn quat(w: &mut Writer<'_>, q: Quat) {
    w.f32(q.x);
    w.f32(q.y);
    w.f32(q.z);
    w.f32(q.w);
}

fn read_quat(r: &mut Reader<'_>) -> Result<Quat> {
    let q = Quat::from_xyzw(f32_ok(r)?, f32_ok(r)?, f32_ok(r)?, f32_ok(r)?);
    if q.length_squared() < 1e-6 {
        return Err(corrupt("a rotation of length 0"));
    }
    Ok(q.normalize())
}

// ----------------------------------------------------------------- AIPR

fn kind(w: &mut Writer<'_>, k: &ProcedureKind) {
    let tag = match k {
        ProcedureKind::Sandbox => 0,
        ProcedureKind::Travel => 1,
        ProcedureKind::Sleep => 2,
        ProcedureKind::Eat => 3,
        ProcedureKind::Sit => 4,
        ProcedureKind::UseIdleMarker => 5,
        ProcedureKind::Patrol => 6,
        ProcedureKind::Escort => 7,
        ProcedureKind::Flee => 8,
        ProcedureKind::UseItemAt => 9,
        ProcedureKind::Dialogue => 10,
        ProcedureKind::Wait => 11,
        ProcedureKind::Follow => 12,
        ProcedureKind::Other(_) => 13,
    };
    w.u8(tag);
    if let ProcedureKind::Other(name) = k {
        w.str(name);
    }
}

fn read_kind(r: &mut Reader<'_>) -> Result<ProcedureKind> {
    Ok(match r.u8()? {
        0 => ProcedureKind::Sandbox,
        1 => ProcedureKind::Travel,
        2 => ProcedureKind::Sleep,
        3 => ProcedureKind::Eat,
        4 => ProcedureKind::Sit,
        5 => ProcedureKind::UseIdleMarker,
        6 => ProcedureKind::Patrol,
        7 => ProcedureKind::Escort,
        8 => ProcedureKind::Flee,
        9 => ProcedureKind::UseItemAt,
        10 => ProcedureKind::Dialogue,
        11 => ProcedureKind::Wait,
        12 => ProcedureKind::Follow,
        13 => ProcedureKind::Other(r.string()?),
        k => return Err(Error::Corrupt(format!("procedure kind {k}"))),
    })
}

fn gait(g: Gait) -> u8 {
    match g {
        Gait::Walk => 0,
        Gait::Run => 1,
        Gait::Sprint => 2,
    }
}

fn read_gait(r: &mut Reader<'_>) -> Result<Gait> {
    Ok(match r.u8()? {
        0 => Gait::Walk,
        1 => Gait::Run,
        2 => Gait::Sprint,
        g => return Err(Error::Corrupt(format!("gait {g}"))),
    })
}

fn marker_use(m: MarkerUse) -> u8 {
    match m {
        MarkerUse::Sit => 0,
        MarkerUse::Sleep => 1,
        MarkerUse::Lean => 2,
        MarkerUse::Stand => 3,
    }
}

fn read_marker_use(r: &mut Reader<'_>) -> Result<MarkerUse> {
    Ok(match r.u8()? {
        0 => MarkerUse::Sit,
        1 => MarkerUse::Sleep,
        2 => MarkerUse::Lean,
        3 => MarkerUse::Stand,
        m => return Err(Error::Corrupt(format!("marker use {m}"))),
    })
}

fn seat(w: &mut Writer<'_>, s: Seat) {
    w.form(s.furniture);
    w.u8(s.marker);
}

/// A seat; None when its furniture is gone.
fn read_seat(r: &mut Reader<'_>) -> Result<Option<Seat>> {
    let furniture = r.form()?;
    let marker = r.u8()?;
    Ok(furniture.map(|furniture| Seat { furniture, marker }))
}

fn opt_f32(w: &mut Writer<'_>, v: Option<f32>) {
    w.opt(&v, |w, x| w.f32(*x));
}

fn read_opt_f32(r: &mut Reader<'_>) -> Result<Option<f32>> {
    r.opt(f32_ok)
}

fn then(w: &mut Writer<'_>, t: &Then) {
    match *t {
        Then::Idle => w.u8(0),
        Then::Sleep => w.u8(1),
        Then::Stand => w.u8(2),
        Then::Use { seat: s, hold } => {
            w.u8(3);
            seat(w, s);
            opt_f32(w, hold);
        }
        Then::Patrolled(m) => {
            w.u8(4);
            w.form(m);
        }
    }
}

/// What follows a move; None when a form it names is gone.
fn read_then(r: &mut Reader<'_>) -> Result<Option<Then>> {
    Ok(match r.u8()? {
        0 => Some(Then::Idle),
        1 => Some(Then::Sleep),
        2 => Some(Then::Stand),
        3 => {
            let s = read_seat(r)?;
            let hold = read_opt_f32(r)?;
            s.map(|seat| Then::Use { seat, hold })
        }
        4 => r.form()?.map(Then::Patrolled),
        t => return Err(Error::Corrupt(format!("move end {t}"))),
    })
}

fn phase(w: &mut Writer<'_>, p: &Phase) {
    match *p {
        Phase::Start => w.u8(0),
        Phase::Going {
            goal,
            gait: g,
            tolerance,
            then: t,
        } => {
            w.u8(1);
            v3(w, goal);
            w.u8(gait(g));
            w.f32(tolerance);
            then(w, &t);
        }
        Phase::Idle { left } => {
            w.u8(2);
            w.f32(left);
        }
        Phase::Sleeping => w.u8(3),
        Phase::Standing => w.u8(4),
        Phase::Facing(yaw) => {
            w.u8(5);
            w.f32(yaw);
        }
        Phase::Using {
            seat: s,
            kind: k,
            left,
        } => {
            w.u8(6);
            seat(w, s);
            w.u8(marker_use(k));
            opt_f32(w, left);
        }
    }
}

/// A phase; None when a form it names is gone.
fn read_phase(r: &mut Reader<'_>) -> Result<Option<Phase>> {
    Ok(match r.u8()? {
        0 => Some(Phase::Start),
        1 => {
            let goal = read_v3(r)?;
            let gait = read_gait(r)?;
            let tolerance = f32_ok(r)?;
            read_then(r)?.map(|then| Phase::Going {
                goal,
                gait,
                tolerance,
                then,
            })
        }
        2 => Some(Phase::Idle { left: f32_ok(r)? }),
        3 => Some(Phase::Sleeping),
        4 => Some(Phase::Standing),
        5 => Some(Phase::Facing(f32_ok(r)?)),
        6 => {
            let s = read_seat(r)?;
            let kind = read_marker_use(r)?;
            let left = read_opt_f32(r)?;
            s.map(|seat| Phase::Using { seat, kind, left })
        }
        p => return Err(Error::Corrupt(format!("procedure phase {p}"))),
    })
}

fn procedure(w: &mut Writer<'_>, p: &Procedure) {
    kind(w, &p.kind);
    phase(w, &p.phase);
    w.opt(&p.patrol, |w, t| {
        w.list(&t.trail, |w, &m| w.form(m));
        w.bool(t.back);
    });
    w.opt(&p.last, |w, &s| seat(w, s));
    w.u8(p.tries);
    w.bool(p.seek_again);
}

/// A procedure; None when a form its phase names is gone (a marker of a
/// patrol's trail or the last seat that is gone is left out).
fn read_procedure(r: &mut Reader<'_>) -> Result<Option<Procedure>> {
    let kind = read_kind(r)?;
    let phase = read_phase(r)?;
    let patrol = r.opt(|r| {
        let trail = r.list_some(|r| r.form())?;
        if trail.len() > PATROL_TRAIL {
            return Err(Error::Corrupt(format!("a patrol trail of {}", trail.len())));
        }
        Ok(Patrol {
            trail,
            back: r.bool()?,
        })
    })?;
    let last = r.opt(read_seat)?.flatten();
    let tries = r.u8()?;
    let seek_again = r.bool()?;
    Ok(phase.map(|phase| Procedure {
        kind,
        phase,
        patrol,
        last,
        tries,
        seek_again,
    }))
}

/// The `AIPR` section: what each running actor was doing
/// ([`ActorMemory`]).
pub(crate) fn write_ai(w: &mut Writer<'_>, s: &WorldState) {
    w.records(&s.ai, |w, m| {
        w.form(m.reference);
        w.form(m.package);
        w.u32(m.seed);
        procedure(w, &m.procedure);
        w.f32(m.yaw);
        w.u64(m.rng);
        w.f32(m.evaluate_in);
    });
}

/// Reads `AIPR` into `s` (a save without it has the actors start their
/// packages afresh).
pub(crate) fn read_ai(r: &mut Reader<'_>, s: &mut WorldState) -> Result<()> {
    let mut ai: Vec<ActorMemory> = r.records_some(|r| {
        let reference = r.form()?;
        let package = r.form()?;
        let seed = r.u32()?;
        let procedure = read_procedure(r)?;
        let yaw = f32_ok(r)?;
        let rng = r.u64()?;
        let evaluate_in = f32_ok(r)?;
        Ok((|| {
            Some(ActorMemory {
                reference: reference?,
                package: package?,
                seed,
                procedure: procedure?,
                yaw,
                rng,
                evaluate_in,
            })
        })())
    })?;
    if ai.len() > sky_ai::actor::MAX_MEMORIES {
        return Err(Error::Corrupt(format!("{} actor memories", ai.len())));
    }
    ai.sort_by_key(|m| m.reference);
    if ai.windows(2).any(|p| p[0].reference == p[1].reference) {
        return Err(corrupt("an actor's AI saved twice"));
    }
    s.ai = ai;
    Ok(())
}

// ----------------------------------------------------------------- PHYS

/// The `PHYS` section: the simulated bodies something moved.
pub(crate) fn write_bodies(w: &mut Writer<'_>, s: &WorldState) {
    w.records(&s.bodies, |w, b| {
        w.form(GlobalFormId(b.key));
        w.u32(b.part);
        v3(w, b.position);
        quat(w, b.rotation);
        v3(w, b.velocity);
        v3(w, b.spin);
        w.bool(b.asleep);
    });
}

/// Reads `PHYS` into `s` (a save without it has moved clutter at rest
/// where the runtime has it).
pub(crate) fn read_bodies(r: &mut Reader<'_>, s: &mut WorldState) -> Result<()> {
    let mut bodies: Vec<BodyState> = r.records_some(|r| {
        let key = r.form()?;
        let part = r.u32()?;
        if part > 0x7e {
            return Err(Error::Corrupt(format!("body part {part}")));
        }
        let position = read_v3(r)?;
        let rotation = read_quat(r)?;
        let velocity = read_v3(r)?;
        let spin = read_v3(r)?;
        let asleep = r.bool()?;
        Ok(key.map(|k| BodyState {
            key: k.0,
            part,
            position,
            rotation,
            velocity,
            spin,
            asleep,
        }))
    })?;
    bodies.sort_by_key(|b| (b.key, b.part));
    if bodies
        .windows(2)
        .any(|p| (p[0].key, p[0].part) == (p[1].key, p[1].part))
    {
        return Err(corrupt("a body saved twice"));
    }
    s.bodies = bodies;
    Ok(())
}

// ----------------------------------------------------------------- RGDL

/// The `RGDL` section: the corpses' ragdolls.
pub(crate) fn write_ragdolls(w: &mut Writer<'_>, s: &WorldState) {
    w.records(&s.ragdolls, |w, d| {
        w.form(GlobalFormId(d.key));
        w.bool(d.asleep);
        w.list(&d.bodies, |w, b| {
            w.u32(b.node);
            v3(w, b.position);
            quat(w, b.rotation);
            v3(w, b.velocity);
            v3(w, b.spin);
        });
    });
}

/// Reads `RGDL` into `s` (a save without it has corpses fall again from
/// their rest pose).
pub(crate) fn read_ragdolls(r: &mut Reader<'_>, s: &mut WorldState) -> Result<()> {
    let mut ragdolls: Vec<RagdollState> = r.records_some(|r| {
        let key = r.form()?;
        let asleep = r.bool()?;
        let bodies = r.list(|r| {
            Ok(RagdollBodyState {
                node: r.u32()?,
                position: read_v3(r)?,
                rotation: read_quat(r)?,
                velocity: read_v3(r)?,
                spin: read_v3(r)?,
            })
        })?;
        if bodies.len() > MAX_RAGDOLL_BODIES {
            return Err(Error::Corrupt(format!("a ragdoll of {}", bodies.len())));
        }
        Ok(key.map(|k| RagdollState {
            key: k.0,
            bodies,
            asleep,
        }))
    })?;
    ragdolls.sort_by_key(|d| d.key);
    if ragdolls.windows(2).any(|p| p[0].key == p[1].key) {
        return Err(corrupt("a ragdoll saved twice"));
    }
    s.ragdolls = ragdolls;
    Ok(())
}

// ----------------------------------------------------------------- SOND

/// The `SOND` section: what each sound a `PlayAndWait` waits on plays.
pub(crate) fn write_sounds(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    w.records(&s.sound_plays, |w, p| {
        w.i32(p.instance);
        w.form(p.sound);
        w.opt_form(p.source);
    });
}

/// Reads `SOND` into `s` (a save without it has each wait return at
/// once). A play whose sound is gone is dropped (its wait returns); one
/// whose source is gone plays unpositioned.
pub(crate) fn read_sounds(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    let mut plays: Vec<SoundPlay> = r.records_some(|r| {
        let instance = r.i32()?;
        let sound = r.form()?;
        let source = r.opt_form()?;
        Ok(sound.map(|sound| SoundPlay {
            instance,
            sound,
            source,
        }))
    })?;
    plays.sort_by_key(|p| p.instance);
    if plays.windows(2).any(|p| p[0].instance == p[1].instance) {
        return Err(corrupt("a sound instance saved twice"));
    }
    s.sound_plays = plays;
    Ok(())
}
