//! The `RUNT` section: the runtime's state (quests, references, actors, timers, ...).
//!
//! State that has a section of its own (actor values, inventories, ...) is
//! left at its default here and filled by that section's reader.

use sky_loadorder::GlobalFormId;
use sky_papyrus::VmSnapshot;
use sky_runtime::quest::{MAX_LOG, ObjectiveState, QuestState};
use sky_runtime::{
    ActorSnapshot, AliasSnapshot, CommandSnapshot, EventKind, LeveledAddition, RefSnapshot,
    RuntimeSnapshot, Teleport, TimerSnapshot,
};

use super::common::*;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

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
    // Appended: a save from before the journal has no log.
    w.len(q.log.len());
    for &(stage, entry) in &q.log {
        w.u32(u32::from(stage));
        w.u32(u32::from(entry));
    }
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
    let (completed, failed, active) = (r.bool()?, r.bool()?, r.bool()?);
    let log = if r.at_end() {
        Vec::new()
    } else {
        r.list(|r| Ok((r.u16()?, r.u16()?)))?
    };
    let mut seen = std::collections::HashSet::new();
    if log.len() > MAX_LOG || !log.iter().all(|e| seen.insert(*e)) {
        return Err(Error::Corrupt("quest log entries".into()));
    }
    Ok(QuestState {
        running,
        stage,
        stages_done,
        objectives,
        completed,
        failed,
        active,
        log,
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
            | u8::from(r.dead) << 5
            | u8::from(r.beheaded) << 6);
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
    // Appended: the `Say` stacks.
    w.list(&s.say_waiting, |w, &st| w.u64(st));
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
            beheaded: flags & 64 != 0,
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
    // A save from before `Say` waited has none.
    let say_waiting = if r.at_end() {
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
        say_waiting,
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
        // In `SPCH` ([`read_speech`]).
        speech: Default::default(),
        // In `SCNE` ([`read_scenes`]).
        scenes: Default::default(),
        // In `STMG` ([`read_story`]).
        story: Default::default(),
        // In `FAVS` ([`read_favorites`]).
        favorites: Default::default(),
        // In `CTRL` (`controls.rs`).
        controls: Default::default(),
        // In `CART` (`tethers.rs`).
        tethers: Default::default(),
        // In `RIDE` (`rides.rs`).
        riders: Default::default(),
        // Section `CHAR`.
        character: Default::default(),
        markers: Default::default(),
        teammates: Vec::new(),
        triggers: Default::default(),
        // In `BOOK` ([`read_books`]).
        books: Default::default(),
        // In `PROG` ([`read_progression`]).
        progression: Default::default(),
        // In `RSET` ([`read_resets`]).
        resets: Default::default(),
        // In `OWNR` ([`read_owners`]).
        owners: Default::default(),
    })
}
