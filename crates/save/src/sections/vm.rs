//! The `PVM_` section: the Papyrus VM ([`sky_papyrus::VmSnapshot`]).

use sky_papyrus::{
    Handle, SnapBlock, SnapDest, SnapFrame, SnapFunc, SnapInstance, SnapObject, SnapStack,
    SnapStatus, SnapTarget, SnapValue, VmSnapshot, WaitClock,
};

use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

fn value(w: &mut Writer<'_>, v: &SnapValue) {
    match v {
        SnapValue::None => w.u8(0),
        SnapValue::Int(i) => {
            w.u8(1);
            w.i32(*i);
        }
        SnapValue::Float(f) => {
            w.u8(2);
            w.f32(*f);
        }
        SnapValue::Bool(b) => {
            w.u8(3);
            w.bool(*b);
        }
        SnapValue::String(s) => {
            w.u8(4);
            w.pstr(s);
        }
        SnapValue::Object { handle, class } => {
            w.u8(5);
            w.handle(*handle);
            w.pstr(class);
        }
        SnapValue::Array(i) => {
            w.u8(6);
            w.u32(*i);
        }
    }
}

fn read_value(r: &mut Reader<'_>) -> Result<SnapValue> {
    Ok(match r.u8()? {
        0 => SnapValue::None,
        1 => SnapValue::Int(r.i32()?),
        2 => SnapValue::Float(r.f32()?),
        3 => SnapValue::Bool(r.bool()?),
        4 => SnapValue::String(r.pstr()?),
        5 => {
            let handle = r.handle()?;
            let class = r.pstr()?;
            match handle {
                Some(handle) => SnapValue::Object { handle, class },
                None => SnapValue::None,
            }
        }
        6 => SnapValue::Array(r.u32()?),
        t => return Err(Error::Corrupt(format!("value tag {t}"))),
    })
}

fn func(w: &mut Writer<'_>, f: &SnapFunc) {
    w.pstr(&f.class);
    w.u32(f.index);
    w.pstr(&f.name);
    w.u64(f.fingerprint);
}

fn read_func(r: &mut Reader<'_>) -> Result<SnapFunc> {
    Ok(SnapFunc {
        class: r.pstr()?,
        index: r.u32()?,
        name: r.pstr()?,
        fingerprint: r.u64()?,
    })
}

fn this(w: &mut Writer<'_>, t: &Option<(Handle, sky_papyrus::PStr)>) {
    w.opt(t, |w, (h, c)| {
        w.handle(*h);
        w.pstr(c);
    });
}

fn read_this(r: &mut Reader<'_>) -> Result<Option<(Handle, sky_papyrus::PStr)>> {
    Ok(r.opt(|r| {
        let h = r.handle()?;
        let c = r.pstr()?;
        Ok(h.map(|h| (h, c)))
    })?
    .flatten())
}

fn dest(w: &mut Writer<'_>, d: SnapDest) {
    match d {
        SnapDest::Discard => w.u8(0),
        SnapDest::StackResult => w.u8(1),
        SnapDest::Local(i) => {
            w.u8(2);
            w.u32(u32::from(i));
        }
        SnapDest::Var(i) => {
            w.u8(3);
            w.u32(u32::from(i));
        }
        SnapDest::State => w.u8(4),
        SnapDest::Unknown => w.u8(5),
        SnapDest::Inherited(up, slot) => {
            w.u8(6);
            w.u32(u32::from(up));
            w.u32(u32::from(slot));
        }
    }
}

fn read_dest(r: &mut Reader<'_>) -> Result<SnapDest> {
    Ok(match r.u8()? {
        0 => SnapDest::Discard,
        1 => SnapDest::StackResult,
        2 => SnapDest::Local(r.u16()?),
        3 => SnapDest::Var(r.u16()?),
        4 => SnapDest::State,
        5 => SnapDest::Unknown,
        6 => SnapDest::Inherited(r.u16()?, r.u16()?),
        t => return Err(Error::Corrupt(format!("destination tag {t}"))),
    })
}

fn status(s: SnapStatus) -> u8 {
    match s {
        SnapStatus::Running => 0,
        SnapStatus::Suspended => 1,
        SnapStatus::Waiting => 2,
        SnapStatus::Finished => 3,
        SnapStatus::Aborted => 4,
    }
}

fn read_status(r: &mut Reader<'_>) -> Result<SnapStatus> {
    Ok(match r.u8()? {
        0 => SnapStatus::Running,
        1 => SnapStatus::Suspended,
        2 => SnapStatus::Waiting,
        3 => SnapStatus::Finished,
        4 => SnapStatus::Aborted,
        t => return Err(Error::Corrupt(format!("stack status {t}"))),
    })
}

fn clock(c: WaitClock) -> u8 {
    match c {
        WaitClock::Unpaused => 0,
        WaitClock::Real => 1,
        WaitClock::GameHours => 2,
    }
}

fn read_clock(r: &mut Reader<'_>) -> Result<WaitClock> {
    Ok(match r.u8()? {
        0 => WaitClock::Unpaused,
        1 => WaitClock::Real,
        2 => WaitClock::GameHours,
        t => return Err(Error::Corrupt(format!("wait clock {t}"))),
    })
}

pub(crate) fn write_vm(w: &mut Writer<'_>, s: &VmSnapshot) {
    w.list(&s.arrays, |w, a| w.list(a, value));
    w.records(&s.objects, |w, o| {
        w.handle(o.handle);
        w.opt(&o.native, |w, n| w.pstr(n));
        w.list(&o.instances, |w, &i| w.u32(i));
    });
    w.records(&s.instances, |w, i| {
        w.handle(i.handle);
        w.pstr(&i.class);
        w.bool(i.freed);
        w.records(&i.blocks, |w, b| {
            w.pstr(&b.class);
            w.list(&b.vars, |w, (n, v)| {
                w.pstr(n);
                value(w, v);
            });
        });
        w.pstr(&i.state);
        w.opt(&i.lock, |w, &l| w.u64(l));
    });
    w.records(&s.stacks, |w, st| {
        w.u64(st.id);
        w.records(&st.frames, |w, f| {
            func(w, &f.func);
            w.opt(&f.inst, |w, &i| w.u32(i));
            this(w, &f.this);
            w.u32(f.ip);
            w.list(&f.slots, value);
            w.u32(f.block);
            dest(w, f.dest);
        });
        w.opt(&st.start, |w, (t, args)| {
            func(w, &t.func);
            w.opt(&t.inst, |w, &i| w.u32(i));
            this(w, &t.this);
            w.list(args, value);
        });
        w.opt(&st.event, |w, e| w.pstr(e));
        w.u8(status(st.status));
        w.opt(&st.result, value);
        w.opt(&st.pending, |w, &d| dest(w, d));
        w.opt(&st.wake, |w, &(c, at)| {
            w.u8(clock(c));
            w.f64(at);
        });
        w.opt(&st.held, |w, &i| w.u32(i));
        w.u64(st.ops_since_yield);
        w.bool(st.keep_result);
    });
    w.list(&s.queue, |w, &q| w.u64(q));
    w.u64(s.next_stack);
    for c in s.clock {
        w.f64(c);
    }
}

pub(crate) fn read_vm(r: &mut Reader<'_>) -> Result<VmSnapshot> {
    let arrays = r.list(|r| r.list(read_value))?;
    let objects = r.records_some(|r| {
        let handle = r.handle()?;
        let native = r.opt(|r| r.pstr())?;
        let instances = r.list(|r| r.u32())?;
        Ok(handle.map(|handle| SnapObject {
            handle,
            native,
            instances,
        }))
    })?;
    let instances = r.records(|r| {
        let handle = r.handle()?;
        let class = r.pstr()?;
        let freed = r.bool()?;
        let blocks = r.records(|r| {
            Ok(SnapBlock {
                class: r.pstr()?,
                vars: r.list(|r| Ok((r.pstr()?, read_value(r)?)))?,
            })
        })?;
        let state = r.pstr()?;
        let lock = r.opt(|r| r.u64())?;
        // An instance on a form that is gone stays, detached, so the
        // instance numbers hold; stacks inside it finish against nothing.
        Ok(match handle {
            Some(handle) => SnapInstance {
                handle,
                class,
                freed,
                blocks,
                state,
                lock,
            },
            None => SnapInstance {
                handle: Handle(0),
                class,
                freed: true,
                blocks: Vec::new(),
                state: sky_papyrus::PStr::from(""),
                lock: None,
            },
        })
    })?;
    let stacks = r.records(|r| {
        let id = r.u64()?;
        let frames = r.records(|r| {
            Ok(SnapFrame {
                func: read_func(r)?,
                inst: r.opt(|r| r.u32())?,
                this: read_this(r)?,
                ip: r.u32()?,
                slots: r.list(read_value)?,
                block: r.u32()?,
                dest: read_dest(r)?,
            })
        })?;
        let start = r.opt(|r| {
            let t = SnapTarget {
                func: read_func(r)?,
                inst: r.opt(|r| r.u32())?,
                this: read_this(r)?,
            };
            Ok((t, r.list(read_value)?))
        })?;
        Ok(SnapStack {
            id,
            frames,
            start,
            event: r.opt(|r| r.pstr())?,
            status: read_status(r)?,
            result: r.opt(read_value)?,
            pending: r.opt(read_dest)?,
            wake: r.opt(|r| Ok((read_clock(r)?, r.f64()?)))?,
            held: r.opt(|r| r.u32())?,
            ops_since_yield: r.u64()?,
            keep_result: r.bool()?,
        })
    })?;
    let queue = r.list(|r| r.u64())?;
    let next_stack = r.u64()?;
    let clock = [r.f64()?, r.f64()?, r.f64()?];
    Ok(VmSnapshot {
        arrays,
        objects,
        instances,
        stacks,
        queue,
        next_stack,
        clock,
    })
}
