//! The `PVM_` (Papyrus VM), `RUNT` (runtime) and `AVAL` (actor values and
//! combat) sections.
//!
//! Fields are written in a fixed order. Each composite entry (an
//! instance, a stack, a frame, a reference, an actor...) is a
//! length-prefixed record, and so is each section: a newer build appends
//! fields at the end of a record or section, an older reader skips them.
//! A newer reader reading an older file sees the record end
//! ([`Reader::at_end`]) before the appended fields and leaves them at
//! their defaults. A layout change that cannot be expressed that way bumps
//! the section's version; state of a new kind (actor values, say) goes in
//! a new section, which older builds skip. A form or handle whose plugin is
//! not loaded any more drops the entry holding it, or reads as None where
//! a None is meaningful (an object variable, a crime faction).

use sky_loadorder::GlobalFormId;
use sky_papyrus::{
    Handle, SnapBlock, SnapDest, SnapFrame, SnapFunc, SnapInstance, SnapObject, SnapStack,
    SnapStatus, SnapTarget, SnapValue, VmSnapshot, WaitClock,
};
use sky_runtime::actor_values::{AvState, MAX_VALUES};
use sky_runtime::quest::{ObjectiveState, QuestState};
use sky_runtime::{
    ActorSnapshot, ActorValuesSnapshot, AliasSnapshot, CommandSnapshot, EventKind, LeveledAddition,
    RefSnapshot, RuntimeSnapshot, Teleport, TimerSnapshot,
};

use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

// ------------------------------------------------------------------ VM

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

// ------------------------------------------------------------- runtime

fn vec3(w: &mut Writer<'_>, v: [f32; 3]) {
    for x in v {
        w.f32(x);
    }
}

fn read_vec3(r: &mut Reader<'_>) -> Result<[f32; 3]> {
    Ok([r.f32()?, r.f32()?, r.f32()?])
}

fn quest_state(w: &mut Writer<'_>, q: &QuestState) {
    w.bool(q.running);
    w.i32(q.stage);
    w.len(q.stages_done.len());
    for &s in &q.stages_done {
        w.u32(u32::from(s));
    }
    w.len(q.objectives.len());
    for (&i, o) in &q.objectives {
        w.u32(u32::from(i));
        w.u8(u8::from(o.displayed) | u8::from(o.completed) << 1 | u8::from(o.failed) << 2);
    }
    w.bool(q.completed);
    w.bool(q.failed);
    w.bool(q.active);
}

fn read_quest_state(r: &mut Reader<'_>) -> Result<QuestState> {
    let running = r.bool()?;
    let stage = r.i32()?;
    let stages_done = r.list(|r| r.u16())?.into_iter().collect();
    let objectives = r
        .list(|r| {
            let i = r.u16()?;
            let f = r.u8()?;
            Ok((
                i,
                ObjectiveState {
                    displayed: f & 1 != 0,
                    completed: f & 2 != 0,
                    failed: f & 4 != 0,
                },
            ))
        })?
        .into_iter()
        .collect();
    Ok(QuestState {
        running,
        stage,
        stages_done,
        objectives,
        completed: r.bool()?,
        failed: r.bool()?,
        active: r.bool()?,
    })
}

fn event_kind(k: EventKind) -> u8 {
    match k {
        EventKind::Sleep => 0,
        EventKind::TrackedStats => 1,
    }
}

fn read_event_kind(r: &mut Reader<'_>) -> Result<EventKind> {
    Ok(match r.u8()? {
        0 => EventKind::Sleep,
        1 => EventKind::TrackedStats,
        t => return Err(Error::Corrupt(format!("event kind {t}"))),
    })
}

/// Two forms that must both still exist.
fn both(a: Option<GlobalFormId>, b: Option<GlobalFormId>) -> Option<(GlobalFormId, GlobalFormId)> {
    Some((a?, b?))
}

pub(crate) fn write_runtime(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    w.list(&s.attached, |w, (h, scripts)| {
        w.handle(*h);
        w.list(scripts, |w, s| w.str(s));
    });
    w.list(&s.fragments, |w, &(id, q)| {
        w.u64(id);
        w.opt_form(q);
    });
    w.records(&s.teleports, |w, t| {
        w.form(t.door);
        w.form(t.destination);
        vec3(w, t.position);
        vec3(w, t.rotation);
    });
    w.records(&s.quests, |w, (id, q)| {
        w.form(*id);
        quest_state(w, q);
    });
    w.list(&s.started_once, |w, &id| w.form(id));
    w.records(&s.aliases, |w, a| {
        w.form(a.quest);
        w.u32(a.id);
        w.bool(a.location);
        w.str(&a.name);
        w.u32(a.flags);
        w.opt_form(a.filled);
    });
    w.records(&s.refs, |w, r| {
        w.form(r.id);
        w.buf.extend(r.signature);
        w.opt_form(r.base);
        w.bool(r.disabled);
        vec3(w, r.position);
        vec3(w, r.angle);
        w.opt_form(r.cell);
        w.u8(u8::from(r.activation_blocked)
            | u8::from(r.locked) << 1
            | u8::from(r.destroyed) << 2
            | u8::from(r.no_favor_allowed) << 3
            | u8::from(r.ignores_friendly_hits) << 4
            | u8::from(r.dead) << 5);
        w.u8(r.lock_level);
        w.i32(r.open_state);
        w.opt_form(r.crime_faction);
    });
    w.u32(s.created_refs);
    w.list(&s.globals, |w, &(id, v)| {
        w.form(id);
        w.f32(v);
    });
    w.list(&s.user_logs, |w, l| w.str(l));
    w.records(&s.commands, |w, c| match *c {
        CommandSnapshot::QuestStarted { quest, reset } => {
            w.u8(0);
            w.form(quest);
            w.bool(reset);
        }
        CommandSnapshot::Died { actor, killer } => {
            w.u8(1);
            w.form(actor);
            w.opt_form(killer);
        }
        CommandSnapshot::Activate {
            target,
            activator,
            default_only,
        } => {
            w.u8(2);
            w.form(target);
            w.opt_form(activator);
            w.bool(default_only);
        }
        CommandSnapshot::StageSet { quest, stage } => {
            w.u8(3);
            w.form(quest);
            w.u32(u32::from(stage));
        }
    });
    w.list(&s.refused_quests, |w, &q| w.form(q));
    w.u64(s.rng);
    w.i32(s.next_sound_instance);
    w.list(&s.sound_waiting, |w, &(i, st)| {
        w.i32(i);
        w.u64(st);
    });
    w.records(&s.timers, |w, t| {
        w.handle(t.handle);
        w.str(&t.script);
        w.bool(t.game_time);
        w.f64(t.due);
        w.opt(&t.interval, |w, &i| w.f64(i));
    });
    w.f64(s.clock_real);
    w.f64(s.clock_game);
    w.records(&s.actors, |w, a| {
        w.form(a.id);
        w.list(&a.factions, |w, &(f, r)| {
            w.form(f);
            w.i32(i32::from(r));
        });
        w.list(&a.spells, |w, &f| w.form(f));
        w.list(&a.perks, |w, &f| w.form(f));
        w.list(&a.removed_perks, |w, &f| w.form(f));
    });
    w.list(&s.reactions, |w, &(a, b, r)| {
        w.form(a);
        w.form(b);
        w.u32(r);
    });
    w.list(&s.essential, |w, &(b, e)| {
        w.form(b);
        w.bool(e);
    });
    w.list(&s.packages, |w, &(a, p)| {
        w.form(a);
        w.form(p);
    });
    w.list(&s.evaluate, |w, &a| w.form(a));
    w.list(&s.form_lists, |w, (id, forms)| {
        w.form(*id);
        w.list(forms, |w, &f| w.form(f));
    });
    w.list(&s.leveled, |w, (id, adds)| {
        w.form(*id);
        w.list(adds, |w, a| {
            w.form(a.form);
            w.i32(a.level);
            w.i32(a.count);
        });
    });
    w.list(&s.keyword_data, |w, &(l, k, v)| {
        w.form(l);
        w.form(k);
        w.f32(v);
    });
    w.list(&s.registrations, |w, (h, script, kind)| {
        w.handle(*h);
        w.str(script);
        w.u8(event_kind(*kind));
    });
    w.list(&s.inventory_filters, |w, (h, script, forms)| {
        w.handle(*h);
        w.str(script);
        w.list(forms, |w, &f| w.form(f));
    });
    w.list(&s.loaded, |w, &id| w.form(id));
    w.list(&s.paused, |w, &h| w.handle(h));
    // Appended: the `PlayAnimationAndWait` stacks.
    w.list(&s.anim_waiting, |w, &st| w.u64(st));
}

pub(crate) fn read_runtime(r: &mut Reader<'_>, vm: VmSnapshot) -> Result<RuntimeSnapshot> {
    let attached = r.list_some(|r| {
        let h = r.handle()?;
        let scripts = r.list(|r| r.string())?;
        Ok(h.map(|h| (h, scripts)))
    })?;
    let fragments = r.list(|r| Ok((r.u64()?, r.opt_form()?)))?;
    let teleports = r.records_some(|r| {
        let door = r.form()?;
        let destination = r.form()?;
        let position = read_vec3(r)?;
        let rotation = read_vec3(r)?;
        Ok(both(door, destination).map(|(door, destination)| Teleport {
            door,
            destination,
            position,
            rotation,
        }))
    })?;
    let quests = r.records_some(|r| {
        let id = r.form()?;
        let q = read_quest_state(r)?;
        Ok(id.map(|id| (id, q)))
    })?;
    let started_once = r.list_some(|r| r.form())?;
    let aliases = r.records(|r| {
        let quest = r.form()?;
        let id = r.u32()?;
        let location = r.bool()?;
        let name = r.string()?;
        let flags = r.u32()?;
        let filled = r.opt_form()?;
        // A slot of a quest that is gone stays (alias handles index the
        // table), empty.
        Ok(AliasSnapshot {
            quest: quest.unwrap_or(GlobalFormId::NULL),
            id,
            location,
            name,
            flags,
            filled: quest.and(filled),
        })
    })?;
    let refs = r.records_some(|r| {
        let id = r.form()?;
        let sig = r.bytes(4)?;
        let signature = [sig[0], sig[1], sig[2], sig[3]];
        let base = r.opt_form()?;
        let disabled = r.bool()?;
        let position = read_vec3(r)?;
        let angle = read_vec3(r)?;
        let cell = r.opt_form()?;
        let flags = r.u8()?;
        let lock_level = r.u8()?;
        let open_state = r.i32()?;
        let crime_faction = r.opt_form()?;
        Ok(id.map(|id| RefSnapshot {
            id,
            signature,
            base,
            disabled,
            position,
            angle,
            cell,
            activation_blocked: flags & 1 != 0,
            locked: flags & 2 != 0,
            lock_level,
            open_state,
            destroyed: flags & 4 != 0,
            no_favor_allowed: flags & 8 != 0,
            ignores_friendly_hits: flags & 16 != 0,
            crime_faction,
            dead: flags & 32 != 0,
        }))
    })?;
    let created_refs = r.u32()?;
    let globals = r.list_some(|r| {
        let id = r.form()?;
        let v = r.f32()?;
        Ok(id.map(|id| (id, v)))
    })?;
    let user_logs = r.list(|r| r.string())?;
    let commands = r.records_some(|r| {
        Ok(match r.u8()? {
            0 => {
                let quest = r.form()?;
                let reset = r.bool()?;
                quest.map(|quest| CommandSnapshot::QuestStarted { quest, reset })
            }
            1 => {
                let actor = r.form()?;
                let killer = r.opt_form()?;
                actor.map(|actor| CommandSnapshot::Died { actor, killer })
            }
            2 => {
                let target = r.form()?;
                let activator = r.opt_form()?;
                let default_only = r.bool()?;
                target.map(|target| CommandSnapshot::Activate {
                    target,
                    activator,
                    default_only,
                })
            }
            3 => {
                let quest = r.form()?;
                let stage = r.u16()?;
                quest.map(|quest| CommandSnapshot::StageSet { quest, stage })
            }
            t => return Err(Error::Corrupt(format!("command tag {t}"))),
        })
    })?;
    let refused_quests = r.list_some(|r| r.form())?;
    let rng = r.u64()?;
    let next_sound_instance = r.i32()?;
    let sound_waiting = r.list(|r| Ok((r.i32()?, r.u64()?)))?;
    let timers = r.records_some(|r| {
        let handle = r.handle()?;
        let script = r.string()?;
        let game_time = r.bool()?;
        let due = r.f64()?;
        let interval = r.opt(|r| r.f64())?;
        Ok(handle.map(|handle| TimerSnapshot {
            handle,
            script,
            game_time,
            due,
            interval,
        }))
    })?;
    let clock_real = r.f64()?;
    let clock_game = r.f64()?;
    let actors = r.records_some(|r| {
        let id = r.form()?;
        let factions = r.list_some(|r| {
            let f = r.form()?;
            let rank = r.i32()?;
            let rank = i8::try_from(rank).map_err(|_| Error::Corrupt("faction rank".into()))?;
            Ok(f.map(|f| (f, rank)))
        })?;
        let spells = r.list_some(|r| r.form())?;
        let perks = r.list_some(|r| r.form())?;
        // Appended: an older save lost none of its records' perks.
        let removed_perks = if r.at_end() {
            Vec::new()
        } else {
            r.list_some(|r| r.form())?
        };
        Ok(id.map(|id| ActorSnapshot {
            id,
            factions,
            spells,
            perks,
            removed_perks,
        }))
    })?;
    let reactions = r.list_some(|r| {
        let a = r.form()?;
        let b = r.form()?;
        let v = r.u32()?;
        Ok(both(a, b).map(|(a, b)| (a, b, v)))
    })?;
    let essential = r.list_some(|r| {
        let b = r.form()?;
        let e = r.bool()?;
        Ok(b.map(|b| (b, e)))
    })?;
    let packages = r.list_some(|r| {
        let a = r.form()?;
        let p = r.form()?;
        Ok(both(a, p))
    })?;
    let evaluate = r.list_some(|r| r.form())?;
    let form_lists = r.list_some(|r| {
        let id = r.form()?;
        let forms = r.list_some(|r| r.form())?;
        Ok(id.map(|id| (id, forms)))
    })?;
    let leveled = r.list_some(|r| {
        let id = r.form()?;
        let adds = r.list_some(|r| {
            let form = r.form()?;
            let level = r.i32()?;
            let count = r.i32()?;
            Ok(form.map(|form| LeveledAddition { form, level, count }))
        })?;
        Ok(id.map(|id| (id, adds)))
    })?;
    let keyword_data = r.list_some(|r| {
        let l = r.form()?;
        let k = r.form()?;
        let v = r.f32()?;
        Ok(both(l, k).map(|(l, k)| (l, k, v)))
    })?;
    let registrations = r.list_some(|r| {
        let h = r.handle()?;
        let script = r.string()?;
        let kind = read_event_kind(r)?;
        Ok(h.map(|h| (h, script, kind)))
    })?;
    let inventory_filters = r.list_some(|r| {
        let h = r.handle()?;
        let script = r.string()?;
        let forms = r.list_some(|r| r.form())?;
        Ok(h.map(|h| (h, script, forms)))
    })?;
    let loaded = r.list_some(|r| r.form())?;
    let paused = r.list_some(|r| r.handle())?;
    // A save from before the waits were listed has none.
    let anim_waiting = if r.at_end() {
        Vec::new()
    } else {
        r.list(|r| r.u64())?
    };
    Ok(RuntimeSnapshot {
        vm,
        attached,
        fragments,
        teleports,
        quests,
        started_once,
        aliases,
        refs,
        created_refs,
        globals,
        user_logs,
        commands,
        refused_quests,
        rng,
        next_sound_instance,
        sound_waiting,
        // Section `SOND`.
        sound_plays: Vec::new(),
        anim_waiting,
        timers,
        clock_real,
        clock_game,
        actors,
        // In `AVAL` ([`read_actor_values`]).
        actor_values: Vec::new(),
        combat_targets: Vec::new(),
        protected: Vec::new(),
        // In `STAT` ([`read_stats`]).
        stats: Vec::new(),
        reactions,
        essential,
        packages,
        evaluate,
        form_lists,
        leveled,
        keyword_data,
        registrations,
        inventory_filters,
        loaded,
        paused,
        // In `DLOG` ([`read_dialogue`]).
        dialogue_said: Vec::new(),
        dialogue_added: Vec::new(),
        dialogue_talked: Vec::new(),
        // In `SKY_` ([`read_weather`]).
        weather: Default::default(),
        // In `INVT` ([`read_inventories`]).
        inventories: Vec::new(),
        items: Default::default(),
        // In `MAGI` ([`read_magic`]).
        magic: Default::default(),
        // In `SHOU` ([`read_shouts`]).
        shouts: Default::default(),
        // In `CRIM` ([`read_crime`]).
        crime: Default::default(),
        // In `BRTR` ([`read_barter`]).
        barter: Default::default(),
        // In `THIF` ([`read_thievery`]).
        lockpicking: Default::default(),
        crafting: Default::default(),
        pickpocket: Default::default(),
        // In `BOOK` ([`read_books`]).
        books: Default::default(),
        // In `PROG` ([`read_progression`]).
        progression: Default::default(),
    })
}

// -------------------------------------------------------- inventories

/// The `INVT` section: per holder (the player, or a reference the game
/// gave items), the items with their counts, the equipped items,
/// (version 2) how many of each are stolen and (version 3) what each
/// hand holds; then (version 2) the holders
/// filled from their records, the item seed, the picked-up references
/// with their holders and the references standing for stacks.
pub(crate) fn write_inventories(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    w.records(&s.inventories, |w, inv| {
        w.form(inv.holder);
        w.list(&inv.items, |w, &(item, count)| {
            w.form(item);
            w.u32(count);
        });
        w.list(&inv.equipped, |w, &item| w.form(item));
        w.list(&inv.stolen, |w, &(item, count)| {
            w.form(item);
            w.u32(count);
        });
        for h in inv.hands {
            w.opt_form(h);
        }
    });
    let items = &s.items;
    w.list(&items.filled, |w, &h| w.form(h));
    w.u64(items.seed);
    w.list(&items.held, |w, &(r, h)| {
        w.form(r);
        w.form(h);
    });
    w.list(&items.stacks, |w, &(r, n, stolen)| {
        w.form(r);
        w.u32(n);
        w.u32(stolen);
    });
}

/// Reads `INVT` into `s` (a save without it leaves every inventory
/// empty). An item whose plugin is gone is dropped, with its holder when
/// that leaves it nothing; more items than an inventory holds, a count
/// of none or above the most there can be, an item listed twice, and an
/// equipped item the holder does not carry are refused.
pub(crate) fn read_inventories(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    use sky_runtime::inventory::{MAX_COUNT, MAX_HOLDERS, MAX_STACKS};
    let all = r.records_some(|r| {
        let holder = r.form()?;
        let listed = r.list(|r| {
            let item = r.form()?;
            let count = r.u32()?;
            if count == 0 || count > MAX_COUNT {
                return Err(Error::Corrupt(format!("item count {count}")));
            }
            Ok(item.map(|i| (i, count)))
        })?;
        if listed.len() > MAX_STACKS {
            return Err(Error::Corrupt(format!("{} item stacks", listed.len())));
        }
        let mut items: Vec<(GlobalFormId, u32)> = listed.into_iter().flatten().collect();
        items.sort_unstable();
        if items.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(Error::Corrupt("an item listed twice".into()));
        }
        let worn = r.list(|r| r.form())?;
        if worn.len() > MAX_STACKS {
            return Err(Error::Corrupt(format!("{} equipped items", worn.len())));
        }
        let mut equipped: Vec<GlobalFormId> = worn.into_iter().flatten().collect();
        equipped.sort_unstable();
        equipped.dedup();
        if let Some(e) = equipped
            .iter()
            .find(|e| items.binary_search_by_key(e, |i| &i.0).is_err())
        {
            return Err(Error::Corrupt(format!("{e:?} equipped but not carried")));
        }
        // Version 2: the stolen counts (none in a version 1 record).
        let stolen = if r.at_end() {
            Vec::new()
        } else {
            let listed = r.list(|r| Ok((r.form()?, r.u32()?)))?;
            if listed.len() > MAX_STACKS {
                return Err(Error::Corrupt(format!("{} stolen stacks", listed.len())));
            }
            let mut stolen: Vec<(GlobalFormId, u32)> = listed
                .into_iter()
                .filter_map(|(f, n)| Some((f?, n)))
                .collect();
            stolen.sort_unstable();
            if stolen.windows(2).any(|w| w[0].0 == w[1].0) {
                return Err(Error::Corrupt("a stolen item listed twice".into()));
            }
            if let Some(&(f, n)) = stolen.iter().find(|&&(f, n)| {
                n == 0
                    || items
                        .binary_search_by_key(&f, |i| i.0)
                        .map_or(true, |i| items[i].1 < n)
            }) {
                return Err(Error::Corrupt(format!("{n} of {f:?} stolen")));
            }
            stolen
        };
        // Version 3: the hands (empty in an older record). What a hand
        // may hold is the runtime's to put right.
        let hands = if r.at_end() {
            [None; 2]
        } else {
            [r.opt_form()?, r.opt_form()?]
        };
        Ok(holder
            .filter(|_| !items.is_empty())
            .map(|holder| sky_runtime::InventorySnapshot {
                holder,
                items,
                equipped,
                stolen,
                hands,
            }))
    })?;
    if all.len() > MAX_HOLDERS {
        return Err(Error::Corrupt(format!("{} inventories", all.len())));
    }
    let mut all = all;
    all.sort_unstable_by_key(|i| i.holder);
    if all.windows(2).any(|w| w[0].holder == w[1].holder) {
        return Err(Error::Corrupt("a holder with two inventories".into()));
    }
    s.inventories = all;
    if r.at_end() {
        // Version 1: nothing filled, no references held.
        return Ok(());
    }
    use sky_runtime::inventory::MAX_HELD;
    let mut filled: Vec<GlobalFormId> = r.list(|r| r.form())?.into_iter().flatten().collect();
    if filled.len() > MAX_HOLDERS {
        return Err(Error::Corrupt(format!("{} filled holders", filled.len())));
    }
    filled.sort_unstable();
    filled.dedup();
    let seed = r.u64()?;
    let held = r.list(|r| Ok((r.form()?, r.form()?)))?;
    if held.len() > MAX_HELD {
        return Err(Error::Corrupt(format!("{} held references", held.len())));
    }
    // A reference whose plugin is gone goes; one whose holder is gone is
    // given to nobody and so stays hidden, as its items went with it.
    let mut held: Vec<(GlobalFormId, GlobalFormId)> = held
        .into_iter()
        .filter_map(|(r, h)| Some((r?, h.unwrap_or(GlobalFormId::NULL))))
        .collect();
    held.sort_unstable();
    if held.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a reference held twice".into()));
    }
    let stacks = r.list(|r| Ok((r.form()?, r.u32()?, r.u32()?)))?;
    if stacks.len() > MAX_HELD {
        return Err(Error::Corrupt(format!("{} stacks", stacks.len())));
    }
    let mut stacks: Vec<(GlobalFormId, u32, u32)> = stacks
        .into_iter()
        .filter_map(|(r, n, st)| Some((r?, n, st)))
        .collect();
    if let Some(&(_, n, st)) = stacks
        .iter()
        .find(|&&(_, n, st)| n == 0 || n > MAX_COUNT || st > n)
    {
        return Err(Error::Corrupt(format!("a stack of {n}, {st} stolen")));
    }
    stacks.sort_unstable();
    if stacks.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a stack listed twice".into()));
    }
    s.items = sky_runtime::ItemsSnapshot {
        filled,
        seed,
        held,
        stacks,
    };
    Ok(())
}

// -------------------------------------------------------------- magic

/// The `MAGI` section: the effects on actors, whose abilities were
/// applied, the spells in hands, the charge weapons used up and the
/// poisons on weapons.
pub(crate) fn write_magic(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    let m = &s.magic;
    w.u32(m.next_id);
    w.records(&m.effects, |w, (target, list)| {
        w.form(*target);
        w.records(list, |w, e| {
            w.u32(e.id);
            w.form(e.effect);
            w.form(e.source);
            w.u32(u32::from(e.index));
            w.opt_form(e.caster);
            w.f32(e.magnitude);
            w.opt(&e.duration, |w, &d| w.f32(d));
            w.f32(e.elapsed);
            w.bool(e.concentration);
        });
    });
    w.list(&m.abilities, |w, &a| w.form(a));
    w.records(&m.hands, |w, (actor, hands)| {
        w.form(*actor);
        w.opt_form(hands[0]);
        w.opt_form(hands[1]);
    });
    w.records(&m.charges, |w, &(holder, weapon, used)| {
        w.form(holder);
        w.form(weapon);
        w.f32(used);
    });
    w.records(&m.poisons, |w, &(holder, poison)| {
        w.form(holder);
        w.form(poison);
    });
}

// -------------------------------------------------------------- shouts

/// The `SHOU` section: the words of power learned and unlocked, the
/// shouts in voice slots and the voices recovering.
pub(crate) fn write_shouts(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    let s = &s.shouts;
    w.list(&s.known, |w, &x| w.form(x));
    w.list(&s.unlocked, |w, &x| w.form(x));
    w.records(&s.equipped, |w, &(actor, shout)| {
        w.form(actor);
        w.form(shout);
    });
    w.records(&s.recovery, |w, &(actor, t)| {
        w.form(actor);
        w.f32(t);
    });
}

/// Reads `MAGI` into `s` (a save without it has no effects on anyone).
/// An effect whose magic effect, source or target is of a plugin that is
/// gone is dropped (a caster that is gone is forgotten). Numbers that are
/// not finite, a negative time, an effect id of 0 or used twice, more
/// effects on an actor or more actors than there can be, an actor listed
/// twice and a negative charge are refused.
pub(crate) fn read_magic(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    use sky_runtime::magic::{ActiveEffect, MAX_AFFECTED, MAX_CHARGES, MAX_EFFECTS};
    let number = |x: f32, what: &str| {
        if x.is_finite() {
            Ok(x)
        } else {
            Err(Error::Corrupt(format!("{what} {x}")))
        }
    };
    let next_id = r.u32()?;
    let mut ids = std::collections::HashSet::new();
    let mut effects = r.records_some(|r| {
        let target = r.form()?;
        let list = r.records_some(|r| {
            let id = r.u32()?;
            let effect = r.form()?;
            let source = r.form()?;
            let index = u16::try_from(r.u32()?)
                .map_err(|_| Error::Corrupt("effect index out of range".into()))?;
            let caster = r.opt_form()?;
            let magnitude = number(r.f32()?, "effect magnitude")?;
            let duration = r.opt(|r| r.f32())?;
            let elapsed = number(r.f32()?, "effect time")?;
            let concentration = r.bool()?;
            if let Some(d) = duration
                && !(d.is_finite() && d >= 0.0)
            {
                return Err(Error::Corrupt(format!("effect duration {d}")));
            }
            if elapsed < 0.0 {
                return Err(Error::Corrupt(format!("effect time {elapsed}")));
            }
            if id == 0 || !ids.insert(id) {
                return Err(Error::Corrupt(format!("effect id {id} twice or none")));
            }
            Ok(effect.zip(source).map(|(effect, source)| ActiveEffect {
                id,
                effect,
                source,
                index,
                caster,
                magnitude,
                duration,
                elapsed,
                concentration,
            }))
        })?;
        if list.len() > MAX_EFFECTS {
            return Err(Error::Corrupt(format!(
                "{} effects on an actor",
                list.len()
            )));
        }
        Ok(target.filter(|_| !list.is_empty()).map(|t| (t, list)))
    })?;
    if effects.len() > MAX_AFFECTED {
        return Err(Error::Corrupt(format!(
            "{} actors with effects",
            effects.len()
        )));
    }
    effects.sort_by_key(|e| e.0);
    if effects.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("an actor with two effect lists".into()));
    }
    if effects
        .iter()
        .flat_map(|(_, l)| l.iter())
        .any(|e| e.id > next_id)
    {
        return Err(Error::Corrupt(
            "an effect id past the last one given".into(),
        ));
    }
    let mut abilities = r.list_some(|r| r.form())?;
    if abilities.len() > MAX_AFFECTED {
        return Err(Error::Corrupt(format!(
            "{} actors with abilities",
            abilities.len()
        )));
    }
    abilities.sort_unstable();
    abilities.dedup();
    let mut hands = r.records_some(|r| {
        let actor = r.form()?;
        let hands = [r.opt_form()?, r.opt_form()?];
        Ok(actor
            .filter(|_| hands.iter().any(Option::is_some))
            .map(|a| (a, hands)))
    })?;
    if hands.len() > MAX_AFFECTED {
        return Err(Error::Corrupt(format!(
            "{} actors with spells in hand",
            hands.len()
        )));
    }
    hands.sort_by_key(|h| h.0);
    if hands.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("an actor with two pairs of hands".into()));
    }
    let mut charges = r.records_some(|r| {
        let holder = r.form()?;
        let weapon = r.form()?;
        let used = number(r.f32()?, "charge")?;
        if used < 0.0 {
            return Err(Error::Corrupt(format!("charge {used}")));
        }
        Ok(holder.zip(weapon).map(|(h, w)| (h, w, used)))
    })?;
    if charges.len() > MAX_CHARGES {
        return Err(Error::Corrupt(format!("{} weapon charges", charges.len())));
    }
    charges.sort_by_key(|c| (c.0, c.1));
    if charges
        .windows(2)
        .any(|w| (w[0].0, w[0].1) == (w[1].0, w[1].1))
    {
        return Err(Error::Corrupt("a weapon with two charges".into()));
    }
    let mut poisons = r.records_some(|r| {
        let holder = r.form()?;
        let poison = r.form()?;
        Ok(holder.zip(poison))
    })?;
    if poisons.len() > MAX_CHARGES {
        return Err(Error::Corrupt(format!(
            "{} poisoned weapons",
            poisons.len()
        )));
    }
    poisons.sort_unstable();
    if poisons.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a weapon with two poisons".into()));
    }
    s.magic = sky_runtime::magic::MagicSnapshot {
        next_id,
        effects,
        abilities,
        hands,
        charges,
        poisons,
    };
    Ok(())
}

/// Reads `SHOU` into `s` (a save without it: no words, no shouts in
/// voice slots, every voice ready). More than there can be, an actor
/// listed twice and a time that is not finite or negative are refused.
pub(crate) fn read_shouts(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    use sky_runtime::shouts::MAX_SHOUT_ENTRIES;
    let words = |r: &mut Reader<'_>, what: &str| {
        let mut v = r.list_some(|r| r.form())?;
        if v.len() > MAX_SHOUT_ENTRIES {
            return Err(Error::Corrupt(format!("{} words {what}", v.len())));
        }
        v.sort_unstable();
        v.dedup();
        Ok(v)
    };
    let known = words(r, "learned")?;
    let unlocked = words(r, "unlocked")?;
    let mut equipped = r.records_some(|r| Ok(r.form()?.zip(r.form()?)))?;
    let mut recovery = r.records_some(|r| {
        let actor = r.form()?;
        let t = r.f32()?;
        if !(t.is_finite() && t >= 0.0) {
            return Err(Error::Corrupt(format!("voice recovery {t}")));
        }
        Ok(actor.map(|a| (a, t)))
    })?;
    if equipped.len() > MAX_SHOUT_ENTRIES || recovery.len() > MAX_SHOUT_ENTRIES {
        return Err(Error::Corrupt("too many voices".into()));
    }
    equipped.sort_by_key(|e| e.0);
    recovery.sort_by_key(|e| e.0);
    if equipped.windows(2).any(|w| w[0].0 == w[1].0)
        || recovery.windows(2).any(|w| w[0].0 == w[1].0)
    {
        return Err(Error::Corrupt("an actor with two voices".into()));
    }
    s.shouts = sky_runtime::shouts::ShoutSnapshot {
        known,
        unlocked,
        equipped,
        recovery,
    };
    Ok(())
}

// -------------------------------------------------------------- crime

/// The `CRIM` section: the player's bounty with each faction (violent
/// and not), every bounty it ever had, the crimes behind the bounties
/// with their witnesses, the factions whose arrest it resists and the
/// actors it attacked first.
pub(crate) fn write_crime(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    let c = &s.crime;
    let rows = |w: &mut Writer<'_>, list: &[(GlobalFormId, u32, u32)]| {
        w.records(list, |w, &(faction, violent, nonviolent)| {
            w.form(faction);
            w.u32(violent);
            w.u32(nonviolent);
        });
    };
    rows(w, &c.bounties);
    rows(w, &c.infamy);
    w.records(&c.crimes, |w, r| {
        w.form(r.faction);
        w.u32(r.gold);
        w.bool(r.violent);
        w.list(&r.witnesses, |w, &a| w.form(a));
    });
    w.list(&c.resisting, |w, &f| w.form(f));
    w.list(&c.assaulted, |w, &a| w.form(a));
}

/// Reads `CRIM` into `s` (a save without it has no bounty). A row of a
/// faction whose plugin is gone is dropped, as is a witness (a crime
/// left without one is dropped with it). A bounty past the most there
/// can be, a faction listed twice, and more rows, crimes or witnesses
/// than there can be are refused.
pub(crate) fn read_crime(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    use sky_runtime::crime::{
        CrimeRecord, CrimeSnapshot, MAX_BOUNTIES, MAX_BOUNTY, MAX_CRIMES, MAX_DETECTIONS,
        MAX_WITNESSES,
    };
    let gold = |x: u32| {
        if x <= MAX_BOUNTY {
            Ok(x)
        } else {
            Err(Error::Corrupt(format!("a bounty of {x}")))
        }
    };
    let rows = |r: &mut Reader<'_>, what: &str| -> Result<Vec<(GlobalFormId, u32, u32)>> {
        let mut list = r.records_some(|r| {
            let faction = r.form()?;
            let violent = gold(r.u32()?)?;
            let nonviolent = gold(r.u32()?)?;
            Ok(faction
                .filter(|_| violent > 0 || nonviolent > 0)
                .map(|f| (f, violent, nonviolent)))
        })?;
        if list.len() > MAX_BOUNTIES {
            return Err(Error::Corrupt(format!("{} {what}", list.len())));
        }
        list.sort_by_key(|b| b.0);
        if list.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(Error::Corrupt(format!("a faction with two {what}")));
        }
        Ok(list)
    };
    let bounties = rows(r, "bounties")?;
    let infamy = rows(r, "infamies")?;
    let crimes = r.records_some(|r| {
        let faction = r.form()?;
        let gold = gold(r.u32()?)?;
        let violent = r.bool()?;
        let mut witnesses = r.list_some(|r| r.form())?;
        if witnesses.len() > MAX_WITNESSES {
            return Err(Error::Corrupt(format!(
                "{} witnesses of a crime",
                witnesses.len()
            )));
        }
        let mut seen = std::collections::HashSet::new();
        witnesses.retain(|w| seen.insert(*w));
        Ok(faction
            .filter(|_| !witnesses.is_empty() && gold > 0)
            .map(|faction| CrimeRecord {
                faction,
                gold,
                violent,
                witnesses,
            }))
    })?;
    if crimes.len() > MAX_CRIMES {
        return Err(Error::Corrupt(format!("{} crimes", crimes.len())));
    }
    let mut resisting = r.list_some(|r| r.form())?;
    if resisting.len() > MAX_BOUNTIES {
        return Err(Error::Corrupt(format!(
            "{} arrests resisted",
            resisting.len()
        )));
    }
    resisting.sort_unstable();
    resisting.dedup();
    let mut assaulted = r.list_some(|r| r.form())?;
    if assaulted.len() > MAX_DETECTIONS {
        return Err(Error::Corrupt(format!(
            "{} actors attacked",
            assaulted.len()
        )));
    }
    assaulted.sort_unstable();
    assaulted.dedup();
    s.crime = CrimeSnapshot {
        bounties,
        infamy,
        crimes,
        resisting,
        assaulted,
    };
    Ok(())
}

// ------------------------------------------------------------- barter

/// The most skills whose experience a save keeps.
const MAX_SKILLS: usize = 64;

/// The `BRTR` section: the game day each vendor chest was last filled
/// (its restock counts from it) and the player's experience towards
/// each skill's next level.
pub(crate) fn write_barter(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    let b = &s.barter;
    w.records(&b.restocked, |w, &(chest, day)| {
        w.form(chest);
        w.f64(day);
    });
    w.records(&b.skill_xp, |w, (skill, xp)| {
        w.str(skill);
        w.f32(*xp);
    });
}

/// Reads `BRTR` into `s` (a save without it has every vendor chest to
/// fill and no skill experience). A chest whose plugin is gone is
/// dropped. A day or experience that is not a finite number (or is
/// negative), a chest or skill listed twice, and more of them than
/// there can be are refused.
pub(crate) fn read_barter(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    use sky_runtime::barter::{BarterSnapshot, MAX_RESTOCKS};
    let mut restocked = r.records_some(|r| {
        let chest = r.form()?;
        let day = r.f64()?;
        if !day.is_finite() || day < 0.0 {
            return Err(Error::Corrupt(format!("a chest restocked on day {day}")));
        }
        Ok(chest.map(|c| (c, day)))
    })?;
    if restocked.len() > MAX_RESTOCKS {
        return Err(Error::Corrupt(format!("{} chests", restocked.len())));
    }
    restocked.sort_by_key(|c| c.0);
    if restocked.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a chest restocked twice".into()));
    }
    let mut skill_xp = r.records_some(|r| {
        let skill = r.string()?;
        let xp = r.f32()?;
        if !xp.is_finite() || xp < 0.0 {
            return Err(Error::Corrupt(format!("{xp} experience")));
        }
        Ok(Some((skill, xp)))
    })?;
    if skill_xp.len() > MAX_SKILLS {
        return Err(Error::Corrupt(format!("{} skills", skill_xp.len())));
    }
    skill_xp.sort_by(|a, b| a.0.cmp(&b.0));
    if skill_xp.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a skill's experience twice".into()));
    }
    s.barter = BarterSnapshot {
        restocked,
        skill_xp,
    };
    Ok(())
}

// ----------------------------------------------------------- thievery

/// The `THIF` section: what is left of the lockpick in hand, the locks
/// the player picked (each gives its experience once) and who caught it
/// pickpocketing, with the game day.
pub(crate) fn write_thievery(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    w.f32(s.lockpicking.health);
    w.records(&s.lockpicking.picked, |w, &r| w.form(r));
    w.records(&s.pickpocket.caught, |w, &(actor, day)| {
        w.form(actor);
        w.f64(day);
    });
}

/// Reads `THIF` into `s` (a save without it has a new pick, no lock
/// picked and no one wary). References whose plugin is gone are
/// dropped. A health outside 0..=1, a day that is not a finite number,
/// an entry listed twice, and more than there can be are refused.
pub(crate) fn read_thievery(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    use sky_runtime::lockpicking::{LockpickSnapshot, MAX_PICKED};
    use sky_runtime::pickpocket::{MAX_CAUGHT, PickpocketSnapshot};
    let health = r.f32()?;
    if !health.is_finite() || !(0.0..=1.0).contains(&health) {
        return Err(Error::Corrupt(format!("a lockpick at {health}")));
    }
    let mut picked = r.records_some(|r| r.form())?;
    if picked.len() > MAX_PICKED {
        return Err(Error::Corrupt(format!("{} locks picked", picked.len())));
    }
    picked.sort_unstable();
    if picked.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::Corrupt("a lock picked twice".into()));
    }
    let mut caught = r.records_some(|r| {
        let actor = r.form()?;
        let day = r.f64()?;
        if !day.is_finite() {
            return Err(Error::Corrupt(format!("caught on day {day}")));
        }
        Ok(actor.map(|a| (a, day)))
    })?;
    if caught.len() > MAX_CAUGHT {
        return Err(Error::Corrupt(format!(
            "{} pickpocket victims",
            caught.len()
        )));
    }
    caught.sort_by_key(|c| c.0);
    if caught.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a pickpocket victim twice".into()));
    }
    s.lockpicking = LockpickSnapshot { health, picked };
    s.pickpocket = PickpocketSnapshot { caught };
    Ok(())
}

// ----------------------------------------------------------- crafting

fn write_effects(w: &mut Writer<'_>, list: &[sky_runtime::crafting::CreatedEffect]) {
    w.records(list, |w, e| {
        w.form(e.effect);
        w.f32(e.magnitude);
        w.u32(e.area);
        w.u32(e.duration);
    });
}

fn read_effects(r: &mut Reader<'_>) -> Result<Vec<sky_runtime::crafting::CreatedEffect>> {
    use sky_runtime::crafting::CreatedEffect;
    let list = r.records_some(|r| {
        let effect = r.form()?;
        let magnitude = r.f32()?;
        let area = r.u32()?;
        let duration = r.u32()?;
        if !magnitude.is_finite() || magnitude < 0.0 {
            return Err(Error::Corrupt(format!(
                "an effect of magnitude {magnitude}"
            )));
        }
        Ok(effect
            .filter(|e| *e != GlobalFormId::NULL)
            .map(|effect| CreatedEffect {
                effect,
                magnitude,
                area,
                duration,
            }))
    })?;
    if list.len() > MAX_MADE_EFFECTS {
        return Err(Error::Corrupt(format!("{} effects", list.len())));
    }
    Ok(list)
}

/// At most this many effects on a made potion or enchantment.
const MAX_MADE_EFFECTS: usize = 64;

/// The `CRFT` section: the effects known of each ingredient, the
/// enchantments learned, the potions, enchantments and items made, the
/// improved items, and the worn enchantments applied.
pub(crate) fn write_crafting(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    let c = &s.crafting;
    w.records(&c.known_effects, |w, &(i, k)| {
        w.form(i);
        w.u8(k);
    });
    w.records(&c.known_enchantments, |w, &e| w.form(e));
    w.records(&c.potions, |w, p| {
        w.form(p.id);
        w.bool(p.poison);
        w.form(p.name_effect);
        w.u32(p.value);
        write_effects(w, &p.effects);
    });
    w.records(&c.enchantments, |w, e| {
        w.form(e.id);
        w.bool(e.weapon);
        w.f32(e.cost);
        w.u32(e.charge);
        write_effects(w, &e.effects);
    });
    w.records(&c.items, |w, i| {
        w.form(i.id);
        w.form(i.base);
        w.form(i.enchantment);
        w.u32(i.charge);
        w.str(&i.name);
        w.i32(i.value);
    });
    w.records(&c.tempered, |w, (h, f, q)| {
        w.form(*h);
        w.form(*f);
        w.list(q, |w, &x| w.u32(u32::from(x)));
    });
    w.records(&c.worn, |w, (a, l)| {
        w.form(*a);
        w.list(l, |w, &e| w.form(e));
    });
}

/// Reads `CRFT` into `s` (a save without it knows nothing and made
/// nothing). Entries whose plugin is gone are dropped (a made form of a
/// gone effect or item with them). Ids that are not made forms, an id
/// twice, a number that is not finite, and more than there can be are
/// refused.
pub(crate) fn read_crafting(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    use sky_runtime::crafting::{
        CraftingSnapshot, CreatedEnchantment, CreatedItem, CreatedPotion, MAX_CREATED,
    };
    let made = |id: GlobalFormId| -> Result<GlobalFormId> {
        if id.plugin_index() == sky_runtime::CREATED_PLUGIN {
            Ok(id)
        } else {
            Err(Error::Corrupt(format!("{id:?} is not a made form")))
        }
    };
    let bound = |n: usize, what: &str| -> Result<()> {
        if n > MAX_CREATED {
            Err(Error::Corrupt(format!("{n} {what}")))
        } else {
            Ok(())
        }
    };
    let unique = |ids: &mut Vec<GlobalFormId>, what: &str| -> Result<()> {
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return Err(Error::Corrupt(format!("{what} twice")));
        }
        Ok(())
    };
    let mut known_effects = r.records_some(|r| {
        let i = r.form()?;
        let k = r.u8()?;
        if k > 0x0F {
            return Err(Error::Corrupt(format!("known effects {k:#x}")));
        }
        Ok(i.map(|i| (i, k)))
    })?;
    bound(known_effects.len(), "ingredients known")?;
    known_effects.sort_unstable_by_key(|k| k.0);
    let mut ids: Vec<_> = known_effects.iter().map(|k| k.0).collect();
    unique(&mut ids, "an ingredient")?;
    let mut known_enchantments = r.records_some(|r| r.form())?;
    bound(known_enchantments.len(), "enchantments known")?;
    unique(&mut known_enchantments, "an enchantment known")?;
    let potions = r.records_some(|r| {
        let id = r.form()?;
        let poison = r.bool()?;
        let name_effect = r.form()?;
        let value = r.u32()?;
        let effects = read_effects(r)?;
        let (Some(id), Some(name_effect)) = (id, name_effect) else {
            return Ok(None);
        };
        if effects.is_empty() {
            return Ok(None);
        }
        Ok(Some(CreatedPotion {
            id: made(id)?,
            poison,
            name_effect,
            value,
            effects,
        }))
    })?;
    bound(potions.len(), "potions")?;
    let enchantments = r.records_some(|r| {
        let id = r.form()?;
        let weapon = r.bool()?;
        let cost = r.f32()?;
        let charge = r.u32()?;
        let effects = read_effects(r)?;
        if !cost.is_finite() || cost < 0.0 {
            return Err(Error::Corrupt(format!("a hit costing {cost}")));
        }
        // As a potion: with every effect gone, nothing is left of it (and
        // the items carrying it go below).
        let Some(id) = id.filter(|_| !effects.is_empty()) else {
            return Ok(None);
        };
        Ok(Some(CreatedEnchantment {
            id: made(id)?,
            weapon,
            effects,
            cost,
            charge,
        }))
    })?;
    bound(enchantments.len(), "enchantments")?;
    let items = r.records_some(|r| {
        let id = r.form()?;
        let base = r.form()?;
        let enchantment = r.form()?;
        let charge = r.u32()?;
        let name = r.string()?;
        let value = r.i32()?;
        let (Some(id), Some(base), Some(enchantment)) = (id, base, enchantment) else {
            return Ok(None);
        };
        if name.len() > 1024 {
            return Err(Error::Corrupt("a long item name".into()));
        }
        // Items are made from records of the load order: one made from a
        // made form (itself, or one naming another) has no record to be.
        if base.plugin_index() == sky_runtime::CREATED_PLUGIN {
            return Err(Error::Corrupt(format!("an item made from {base:?}")));
        }
        Ok(Some(CreatedItem {
            id: made(id)?,
            base,
            enchantment,
            charge,
            name,
            value,
        }))
    })?;
    bound(items.len(), "items")?;
    let mut all: Vec<GlobalFormId> = potions
        .iter()
        .map(|p| p.id)
        .chain(enchantments.iter().map(|e| e.id))
        .chain(items.iter().map(|i| i.id))
        .collect();
    unique(&mut all, "a made form")?;
    // An item whose enchantment did not come back goes too.
    let items: Vec<CreatedItem> = items
        .into_iter()
        .filter(|i| {
            i.enchantment.plugin_index() != sky_runtime::CREATED_PLUGIN
                || enchantments.iter().any(|e| e.id == i.enchantment)
        })
        .collect();
    let mut tempered = r.records_some(|r| {
        let h = r.form()?;
        let f = r.form()?;
        let mut q = r.list(|r| {
            let q = r.u32()?;
            u16::try_from(q)
                .ok()
                .filter(|q| *q > 0)
                .ok_or_else(|| Error::Corrupt(format!("quality {q}")))
        })?;
        if q.len() > sky_runtime::inventory::MAX_COUNT as usize {
            return Err(Error::Corrupt(format!("{} improved items", q.len())));
        }
        q.sort_unstable_by(|a, b| b.cmp(a));
        Ok(match (h, f) {
            (Some(h), Some(f)) if !q.is_empty() => Some((h, f, q)),
            _ => None,
        })
    })?;
    bound(tempered.len(), "improved stacks")?;
    tempered.sort_by_key(|t| (t.0, t.1));
    if tempered
        .windows(2)
        .any(|w| (w[0].0, w[0].1) == (w[1].0, w[1].1))
    {
        return Err(Error::Corrupt("an improved stack twice".into()));
    }
    let mut worn = r.records_some(|r| {
        let a = r.form()?;
        let mut l = r.list_some(|r| r.form())?;
        if l.len() > MAX_MADE_EFFECTS {
            return Err(Error::Corrupt(format!("{} worn enchantments", l.len())));
        }
        l.sort_unstable();
        l.dedup();
        Ok(a.map(|a| (a, l)))
    })?;
    bound(worn.len(), "wearers")?;
    worn.sort_by_key(|w| w.0);
    if worn.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a wearer twice".into()));
    }
    s.crafting = CraftingSnapshot {
        known_effects,
        known_enchantments,
        potions,
        enchantments,
        items,
        tempered,
        worn,
    };
    Ok(())
}

// -------------------------------------------------------------- books

/// The `BOOK` section: the books the player has read (a skill book
/// read raises its skill once).
pub(crate) fn write_books(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    w.records(&s.books.read, |w, &b| w.form(b));
}

/// Reads `BOOK` into `s` (a save without it has read nothing). Books
/// whose plugin is gone are dropped; one listed twice, and more than
/// there can be, are refused.
pub(crate) fn read_books(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    use sky_runtime::books::{BooksSnapshot, MAX_READ};
    let mut read = r.records_some(|r| r.form())?;
    if read.len() > MAX_READ {
        return Err(Error::Corrupt(format!("{} books read", read.len())));
    }
    read.sort_unstable();
    if read.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::Corrupt("a book read twice".into()));
    }
    s.books = BooksSnapshot { read };
    Ok(())
}

// -------------------------------------------------------- progression

/// The `PROG` section: the player's level, experience and perk points,
/// then the encounter zones' and the leveled references' kept levels.
pub(crate) fn write_progression(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    let p = &s.progression;
    w.u32(u32::from(p.level));
    w.f32(p.xp);
    w.u32(p.perk_points);
    let zones: Vec<_> = p.locks.zones.iter().collect();
    w.records(&zones, |w, (z, l)| {
        w.form(**z);
        w.u32(u32::from(**l));
    });
    let refs: Vec<_> = p.locks.references.iter().collect();
    w.records(&refs, |w, (r, l)| {
        w.form(**r);
        w.u32(u32::from(**l));
    });
}

/// One kept level: the form (None when its plugin is gone) and level.
fn kept_level(r: &mut Reader<'_>) -> Result<Option<(GlobalFormId, u16)>> {
    let id = r.form()?;
    let l = r.u32()?;
    if l == 0 || l > u32::from(sky_runtime::progression::MAX_LEVEL) {
        return Err(Error::Corrupt(format!("kept level {l}")));
    }
    Ok(id.map(|id| (id, l as u16)))
}

/// Reads `PROG` into `s` (a save without it is at level 1 with nothing
/// leveled). Entries whose plugin is gone are dropped; a level of 0 or
/// past [`MAX_LEVEL`](sky_runtime::progression::MAX_LEVEL), experience
/// that is not a finite amount, and more kept levels than there can be
/// are refused.
pub(crate) fn read_progression(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    use sky_runtime::progression::{
        LevelLocks, MAX_LEVEL, MAX_LOCKS, MAX_PERK_POINTS, ProgressionSnapshot,
    };
    let level = r.u32()?;
    if level == 0 || level > u32::from(MAX_LEVEL) {
        return Err(Error::Corrupt(format!("player level {level}")));
    }
    let xp = r.f32()?;
    if !xp.is_finite() || xp < 0.0 {
        return Err(Error::Corrupt(format!("level experience {xp}")));
    }
    let perk_points = r.u32()?;
    if perk_points > MAX_PERK_POINTS {
        return Err(Error::Corrupt(format!("{perk_points} perk points")));
    }
    let zones = r.records_some(kept_level)?;
    let references = r.records_some(kept_level)?;
    if zones.len() > MAX_LOCKS || references.len() > MAX_LOCKS {
        return Err(Error::Corrupt("too many kept levels".into()));
    }
    s.progression = ProgressionSnapshot {
        level: level as u16,
        xp,
        perk_points,
        locks: LevelLocks {
            zones: zones.into_iter().collect(),
            references: references.into_iter().collect(),
        },
    };
    Ok(())
}

// -------------------------------------------------------------- stats

/// The `STAT` section: the misc stats counted (`Game.QueryStat`), by
/// lowercase name.
pub(crate) fn write_stats(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    w.list(&s.stats, |w, (name, v)| {
        w.str(name);
        w.i32(*v);
    });
}

/// Reads `STAT` into `s` (a save without it has counted nothing). More
/// than a game keeps, or a name twice, is refused.
pub(crate) fn read_stats(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    let mut stats = r.list(|r| Ok((r.string()?.to_ascii_lowercase(), r.i32()?)))?;
    if stats.len() > sky_runtime::stats::MAX_STATS {
        return Err(Error::Corrupt(format!("{} stats", stats.len())));
    }
    stats.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    if stats.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a stat twice".into()));
    }
    s.stats = stats;
    Ok(())
}

// ------------------------------------------------------- actor values

/// The `AVAL` section: every actor's values (base, permanent, temporary
/// and damage modifiers by name), whether it bleeds out, and who fights
/// whom; version 2 adds the actors held down (`SetNoBleedoutRecovery`)
/// and the bases whose protected flag scripts set.
pub(crate) fn write_actor_values(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    w.records(&s.actor_values, |w, a| {
        w.form(a.id);
        w.bool(a.bleeding_out);
        w.f32(a.bleedout_default);
        w.list(&a.values, |w, (name, v)| {
            w.str(name);
            w.f32(v.base);
            w.f32(v.permanent);
            w.f32(v.temporary);
            w.f32(v.damage);
        });
    });
    w.list(&s.combat_targets, |w, &(a, t)| {
        w.form(a);
        w.form(t);
    });
    let held: Vec<GlobalFormId> = s
        .actor_values
        .iter()
        .filter(|a| a.no_bleedout_recovery)
        .map(|a| a.id)
        .collect();
    w.list(&held, |w, &id| w.form(id));
    w.list(&s.protected, |w, &(b, p)| {
        w.form(b);
        w.bool(p);
    });
}

/// A saved number that must be finite.
fn finite(x: f32) -> Result<f32> {
    if x.is_finite() {
        Ok(x)
    } else {
        Err(Error::Corrupt(format!("actor value {x}")))
    }
}

/// Reads `AVAL` into `s` (a save without it leaves them empty: values
/// are made from the records again).
pub(crate) fn read_actor_values(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    s.actor_values = r.records_some(|r| {
        let id = r.form()?;
        let bleeding_out = r.bool()?;
        let bleedout_default = finite(r.f32()?)?;
        let values = r.list(|r| {
            let name = r.string()?;
            Ok((
                name,
                AvState {
                    base: finite(r.f32()?)?,
                    permanent: finite(r.f32()?)?,
                    temporary: finite(r.f32()?)?,
                    damage: finite(r.f32()?)?,
                },
            ))
        })?;
        if values.len() > MAX_VALUES {
            return Err(Error::Corrupt(format!("{} actor values", values.len())));
        }
        Ok(id.map(|id| ActorValuesSnapshot {
            id,
            values,
            bleeding_out,
            bleedout_default,
            no_bleedout_recovery: false,
        }))
    })?;
    s.combat_targets = r.list_some(|r| {
        let a = r.form()?;
        let t = r.form()?;
        Ok(both(a, t))
    })?;
    // Version 2: the actors held down (none in a version 1 section).
    if !r.at_end() {
        let held: std::collections::HashSet<GlobalFormId> =
            r.list_some(|r| r.form())?.into_iter().collect();
        for a in &mut s.actor_values {
            a.no_bleedout_recovery = held.contains(&a.id);
        }
        s.protected = r.list_some(|r| {
            let b = r.form()?;
            let p = r.bool()?;
            Ok(b.map(|b| (b, p)))
        })?;
        let mut bases: Vec<GlobalFormId> = s.protected.iter().map(|p| p.0).collect();
        bases.sort_unstable();
        if let Some(w) = bases.windows(2).find(|w| w[0] == w[1]) {
            return Err(Error::Corrupt(format!("{:?} protected twice", w[0])));
        }
    }
    Ok(())
}

// ----------------------------------------------------------- dialogue

/// The `DLOG` section: the dialogue responses said (with the game hour
/// of the last time, for say-once and its reset), the topics scripts
/// added to the player's list and the actors the player talked with.
pub(crate) fn write_dialogue(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    w.list(&s.dialogue_said, |w, &(info, at)| {
        w.form(info);
        w.f64(at);
    });
    w.list(&s.dialogue_added, |w, &t| w.form(t));
    w.list(&s.dialogue_talked, |w, &a| w.form(a));
}

/// Reads `DLOG` into `s` (a save without it leaves them empty: nothing
/// was said yet).
pub(crate) fn read_dialogue(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    s.dialogue_said = r.list_some(|r| {
        let info = r.form()?;
        let at = r.f64()?;
        if !at.is_finite() {
            return Err(Error::Corrupt(format!("dialogue hour {at}")));
        }
        Ok(info.map(|i| (i, at)))
    })?;
    s.dialogue_added = r.list_some(|r| r.form())?;
    s.dialogue_talked = r.list_some(|r| r.form())?;
    Ok(())
}

// ------------------------------------------------------------ weather

/// The `SKY_` section: the sky's weather state.
pub(crate) fn write_weather(w: &mut Writer<'_>, s: &RuntimeSnapshot) {
    let st = &s.weather;
    w.opt_form(st.current);
    w.opt_form(st.outgoing);
    w.f32(st.transition);
    w.bool(st.accelerated);
    w.bool(st.overridden);
    w.f32(st.hours_to_change);
    w.u64(st.rng);
}

/// Reads `SKY_` into `s` (a save without it leaves the default: the place
/// picks a weather). A weather whose plugin is gone reads as none; a
/// transition without both of its weathers is over. Whether the forms are
/// weathers is checked where the records are: `Runtime::restore`.
pub(crate) fn read_weather(r: &mut Reader<'_>, s: &mut RuntimeSnapshot) -> Result<()> {
    let current = r.opt_form()?;
    let outgoing = r.opt_form()?;
    let transition = r.f32()?;
    let accelerated = r.bool()?;
    let overridden = r.bool()?;
    let hours_to_change = r.f32()?;
    let rng = r.u64()?;
    let fading = current.is_some() && outgoing.is_some() && transition.is_finite();
    s.weather = sky_runtime::WeatherState {
        current,
        outgoing: outgoing.filter(|_| fading),
        transition: if fading {
            transition.clamp(0.0, 1.0)
        } else {
            1.0
        },
        accelerated: accelerated && fading,
        overridden: overridden && current.is_some(),
        hours_to_change: if hours_to_change.is_finite() {
            hours_to_change
        } else {
            0.0
        },
        rng,
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Slot, Strings};

    /// A version 1 `INVT` (records without stolen counts, no item state
    /// after them) reads with nothing stolen, filled or held.
    #[test]
    fn a_version_1_inventory_section_reads() {
        let form = |w: &mut Writer<'_>, local: u32| w.form(GlobalFormId::new(0, local));
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        w.records(&[(0x14u32, 0x900u32, 3u32)], |w, &(holder, item, n)| {
            form(w, holder);
            w.list(&[(item, n)], |w, &(i, n)| {
                form(w, i);
                w.u32(n);
            });
            w.list(&[item], |w, &i| form(w, i));
        });
        let buf = w.buf;
        let plugins = [Some(Slot {
            index: 0,
            max_local: 0xFF_FFFF,
        })];
        let mut r = Reader::new(&buf, &[], &plugins);
        let mut s = RuntimeSnapshot::default();
        s.items.seed = 99;
        read_inventories(&mut r, &mut s).expect("v1");
        assert_eq!(s.inventories.len(), 1);
        let inv = &s.inventories[0];
        assert_eq!(inv.holder, GlobalFormId::new(0, 0x14));
        assert_eq!(inv.items, [(GlobalFormId::new(0, 0x900), 3)]);
        assert_eq!(inv.equipped, [GlobalFormId::new(0, 0x900)]);
        assert!(inv.stolen.is_empty());
        assert_eq!(s.items.seed, 99, "no item state: left as it was");
        assert!(s.items.held.is_empty() && s.items.stacks.is_empty());
    }

    /// A base whose protected flag is saved twice is a corrupt `AVAL`.
    #[test]
    fn a_base_protected_twice_is_refused() {
        let plugins = [Some(Slot {
            index: 0,
            max_local: 0xFF_FFFF,
        })];
        let section = |protected: Vec<(GlobalFormId, bool)>| {
            let mut strings = Strings::default();
            let mut w = Writer::new(&mut strings);
            let s = RuntimeSnapshot {
                protected,
                ..RuntimeSnapshot::default()
            };
            write_actor_values(&mut w, &s);
            w.buf
        };
        let a = GlobalFormId::new(0, 0x900);
        let b = GlobalFormId::new(0, 0x901);
        let ok = section(vec![(a, true), (b, false)]);
        let mut s = RuntimeSnapshot::default();
        read_actor_values(&mut Reader::new(&ok, &[], &plugins), &mut s).expect("distinct");
        assert_eq!(s.protected, [(a, true), (b, false)]);
        let twice = section(vec![(a, true), (b, false), (a, false)]);
        let mut s = RuntimeSnapshot::default();
        assert!(read_actor_values(&mut Reader::new(&twice, &[], &plugins), &mut s).is_err());
    }
}
