//! The `FLYR` section: the flights under way ([`sky_ai::FlightMemory`]).

use sky_ai::Phase;
use sky_ai::flight::{
    FlierState, FlightMemory, MAX_FLIGHTS, MAX_PHASE_TIME, MAX_SPEED, Order, Source,
};

use super::common::*;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The farthest a flight order's place is taken from the origin, game
/// units (the worldspaces are far smaller).
pub const MAX_COORD: f32 = 4.0e6;
/// The widest circle an order has, game units.
pub const MAX_RADIUS: f32 = 1.0e6;
/// The largest heading (radians, either way) a landing order may hold; the
/// flier itself takes a yaw within the same bounds.
pub const MAX_HEADING: f32 = 1.0e4;

fn phase(p: Phase) -> u8 {
    match p {
        Phase::Grounded => 0,
        Phase::TakingOff => 1,
        Phase::Flying => 2,
        Phase::Hovering => 3,
        Phase::Landing => 4,
    }
}

fn read_phase(r: &mut Reader<'_>) -> Result<Phase> {
    Ok(match r.u8()? {
        0 => Phase::Grounded,
        1 => Phase::TakingOff,
        2 => Phase::Flying,
        3 => Phase::Hovering,
        4 => Phase::Landing,
        p => return Err(Error::Corrupt(format!("flight phase {p}"))),
    })
}

fn source(s: Source) -> u8 {
    match s {
        Source::Manual => 0,
        Source::Package => 1,
        Source::Combat => 2,
    }
}

fn read_source(r: &mut Reader<'_>) -> Result<Source> {
    Ok(match r.u8()? {
        0 => Source::Manual,
        1 => Source::Package,
        2 => Source::Combat,
        s => return Err(Error::Corrupt(format!("flight source {s}"))),
    })
}

fn order(w: &mut Writer<'_>, o: &Order) {
    match *o {
        Order::Stay => w.u8(0),
        Order::Circle {
            centre,
            radius,
            clockwise,
        } => {
            w.u8(1);
            v3(w, centre);
            w.f32(radius);
            w.bool(clockwise);
        }
        Order::FlyTo { goal } => {
            w.u8(2);
            v3(w, goal);
        }
        Order::Hover { at } => {
            w.u8(3);
            v3(w, at);
        }
        Order::Land { at, heading } => {
            w.u8(4);
            v3(w, at);
            w.f32(heading);
        }
    }
}

/// A place of an order: finite and not farther than [`MAX_COORD`].
fn place(r: &mut Reader<'_>) -> Result<glam::Vec3> {
    let p = read_v3(r)?;
    if p.abs().max_element() > MAX_COORD {
        return Err(corrupt("a flight order's place out of the world"));
    }
    Ok(p)
}

fn read_order(r: &mut Reader<'_>) -> Result<Order> {
    Ok(match r.u8()? {
        0 => Order::Stay,
        1 => {
            let centre = place(r)?;
            let radius = f32_ok(r)?;
            if !(0.0..=MAX_RADIUS).contains(&radius) {
                return Err(corrupt("a flight circle's radius"));
            }
            Order::Circle {
                centre,
                radius,
                clockwise: r.bool()?,
            }
        }
        2 => Order::FlyTo { goal: place(r)? },
        3 => Order::Hover { at: place(r)? },
        4 => {
            let at = place(r)?;
            let heading = f32_ok(r)?;
            if heading.abs() > MAX_HEADING {
                return Err(corrupt("a flight landing's heading"));
            }
            Order::Land { at, heading }
        }
        o => return Err(Error::Corrupt(format!("flight order {o}"))),
    })
}

/// The `FLYR` section: for each flight the actor, how its flier moves,
/// its order and its source.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.world.flights, |w, m| {
        w.form(m.reference);
        w.u8(phase(m.state.phase));
        w.f32(m.state.yaw);
        w.f32(m.state.pitch);
        w.f32(m.state.speed);
        w.f32(m.state.time);
        w.f32(m.state.turning);
        order(w, &m.order);
        w.u8(source(m.source));
    });
}

/// Reads `FLYR` into `save` (a save without it has nobody flying: an
/// actor in the air falls and walks). A flight of an actor that is gone
/// is left out; a phase, order or source that is none, a number that is
/// not finite, a speed beyond [`MAX_SPEED`], a time beyond
/// [`MAX_PHASE_TIME`], an actor listed twice and more than
/// [`MAX_FLIGHTS`] flights are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut flights: Vec<FlightMemory> = r.records_some(|r| {
        let reference = r.form()?;
        let phase = read_phase(r)?;
        let (yaw, pitch, speed, time, turning) =
            (f32_ok(r)?, f32_ok(r)?, f32_ok(r)?, f32_ok(r)?, f32_ok(r)?);
        if !(0.0..=MAX_SPEED).contains(&speed) || !(0.0..=MAX_PHASE_TIME).contains(&time) {
            return Err(corrupt("a flight's speed or time"));
        }
        let order = read_order(r)?;
        let source = read_source(r)?;
        Ok(reference.map(|reference| FlightMemory {
            reference,
            state: FlierState {
                yaw,
                pitch,
                speed,
                phase,
                time,
                turning,
            },
            order,
            source,
        }))
    })?;
    if flights.len() > MAX_FLIGHTS {
        return Err(Error::Corrupt(format!("{} flights", flights.len())));
    }
    flights.sort_by_key(|m| m.reference);
    if flights.windows(2).any(|p| p[0].reference == p[1].reference) {
        return Err(corrupt("an actor's flight saved twice"));
    }
    save.world.flights = flights;
    Ok(())
}
