//! The `AIPR` section: what each running actor's AI was doing ([`sky_ai::ActorMemory`]).

use sky_ai::furniture::{MarkerUse, Seat, Side};
use sky_ai::procedure::{Ordered, PATROL_TRAIL, Patrol, Phase, Procedure, Then};
use sky_ai::{ActorMemory, ProcedureKind};
use sky_physics::Gait;

use super::common::*;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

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
        ProcedureKind::Activate => 14,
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
        14 => ProcedureKind::Activate,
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

fn side(s: Side) -> u8 {
    match s {
        Side::Front => 0,
        Side::Behind => 1,
        Side::Right => 2,
        Side::Left => 3,
        Side::Up => 4,
    }
}

fn read_side(r: &mut Reader<'_>) -> Result<Side> {
    Ok(match r.u8()? {
        0 => Side::Front,
        1 => Side::Behind,
        2 => Side::Right,
        3 => Side::Left,
        4 => Side::Up,
        s => return Err(Error::Corrupt(format!("entry side {s}"))),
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
        Phase::Ordered(furniture) => {
            w.u8(7);
            w.form(furniture);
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
        7 => r.form()?.map(Phase::Ordered),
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
        unread: false,
        ordered: None,
        kind,
        phase,
        patrol,
        last,
        tries,
        seek_again,
        last_target: None,
    }))
}

/// The `AIPR` section: what each running actor was doing
/// ([`ActorMemory`]).
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.world;
    w.records(&s.ai, |w, m| {
        w.form(m.reference);
        w.form(m.package);
        w.u32(m.seed);
        procedure(w, &m.procedure);
        w.f32(m.yaw);
        w.u64(m.rng);
        w.f32(m.evaluate_in);
        // Version 2: the side the marker is entered from.
        w.opt(&m.side, |w, s| w.u8(side(*s)));
        // Version 3: a script's move keeps it off its horse.
        w.bool(m.unseated);
        // Version 4: the package told its end.
        w.bool(m.told);
        // Version 5: the branch of its tree that ran.
        w.opt(&m.branch, |w, &b| w.u32(b));
        // Version 6: the furniture it was told to use.
        w.opt(&m.procedure.ordered, |w, o| {
            w.form(o.furniture);
            w.bool(o.sat);
        });
    });
}

/// Reads `AIPR` into `s` (a save without it has the actors start their
/// packages afresh).
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.world;
    let mut ai: Vec<ActorMemory> = r.records_some(|r| {
        let reference = r.form()?;
        let package = r.form()?;
        let seed = r.u32()?;
        let procedure = read_procedure(r)?;
        let yaw = f32_ok(r)?;
        let rng = r.u64()?;
        let evaluate_in = f32_ok(r)?;
        // Version 2: the side the marker is entered from (the marker's
        // default in a version 1 record).
        let side = if r.at_end() { None } else { r.opt(read_side)? };
        // Version 3: absent from an older record.
        let unseated = !r.at_end() && r.bool()?;
        // Version 4: likewise.
        let told = !r.at_end() && r.bool()?;
        // Version 5: likewise.
        let branch = if r.at_end() {
            None
        } else {
            r.opt(|r| r.u32())?
        };
        // Version 6: likewise. None when the furniture is gone.
        let ordered = if r.at_end() {
            None
        } else {
            r.opt(|r| {
                let furniture = r.form()?;
                let sat = r.bool()?;
                Ok(furniture.map(|furniture| Ordered { furniture, sat }))
            })?
            .flatten()
        };
        Ok((|| {
            Some(ActorMemory {
                reference: reference?,
                package: package?,
                seed,
                procedure: Procedure {
                    ordered,
                    ..procedure?
                },
                yaw,
                rng,
                evaluate_in,
                side,
                unseated,
                told,
                branch,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Slot, Strings};
    use sky_loadorder::GlobalFormId;

    #[test]
    fn an_activate_and_whether_it_was_done_round_trip() {
        let mut p = Procedure::new(ProcedureKind::Activate);
        p.tries = 1;
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        procedure(&mut w, &p);
        let back = read_procedure(&mut Reader::new(&w.buf, &[], &[]));
        assert_eq!(back.expect("reads"), Some(p));
    }

    #[test]
    fn a_version_2_record_reads_with_no_script_s_move() {
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        let form = GlobalFormId::new(0, 0x30);
        // As version 2 wrote it: nothing after the side.
        w.records(&[form], |w, &form| {
            w.form(form);
            w.form(form);
            w.u32(7);
            procedure(w, &Procedure::new(ProcedureKind::Travel));
            w.f32(0.0);
            w.u64(1);
            w.f32(0.5);
            w.opt(&Some(Side::Left), |w, s| w.u8(side(*s)));
        });
        let plugins = [Some(Slot {
            index: 0,
            max_local: 0xFF_FFFF,
        })];
        let mut save = SaveGame::default();
        read(&mut Reader::new(&w.buf, &[], &plugins), &mut save).expect("an old AIPR");
        let [m] = &save.world.ai[..] else {
            panic!("{:?}", save.world.ai);
        };
        assert_eq!(
            (m.side, m.unseated, m.told),
            (Some(Side::Left), false, false)
        );
    }
}
