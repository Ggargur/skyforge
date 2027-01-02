//! The `STMG` section: what the story manager remembers.

use sky_runtime::story::{StoryEvent, StorySnapshot};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

fn write_event(w: &mut Writer<'_>, e: &StoryEvent) {
    for b in e.kind {
        w.u8(b);
    }
    for r in e.refs.iter().chain(&e.locations) {
        w.opt_form(*r);
    }
    w.opt_form(e.keyword);
    w.opt_form(e.form);
    for v in e.values {
        w.i32(v);
    }
}

fn read_event(r: &mut Reader<'_>) -> Result<StoryEvent> {
    let kind = [r.u8()?, r.u8()?, r.u8()?, r.u8()?];
    let refs = [r.opt_form()?, r.opt_form()?];
    let locations = [r.opt_form()?, r.opt_form()?];
    let keyword = r.opt_form()?;
    let form = r.opt_form()?;
    let values = [r.i32()?, r.i32()?];
    Ok(StoryEvent {
        kind,
        refs,
        locations,
        keyword,
        form,
        values,
    })
}

/// The `STMG` section: when each quest was started from a node (game
/// hours), the quests each node ran in its round, and the event of each
/// running quest that one started.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime.story;
    w.records(&s.started, |w, &(q, t)| {
        w.form(q);
        w.f64(t);
    });
    w.records(&s.rounds, |w, (n, quests)| {
        w.form(*n);
        w.list(quests, |w, &q| w.form(q));
    });
    w.records(&s.events, |w, (q, e)| {
        w.form(*q);
        write_event(w, e);
    });
}

/// Reads `STMG` into `save` (a save without it remembers nothing). An
/// entry of a plugin that is gone is dropped. What
/// [`StorySnapshot::check`] refuses is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut started = r.records_some(|r| {
        let q = r.form()?;
        let t = r.f64()?;
        Ok(q.map(|q| (q, t)))
    })?;
    let mut rounds = r.records_some(|r| {
        let n = r.form()?;
        let mut quests = r.list_some(|r| r.form())?;
        quests.sort_unstable();
        Ok(n.map(|n| (n, quests)))
    })?;
    let mut events = r.records_some(|r| {
        let q = r.form()?;
        let e = read_event(r)?;
        Ok(q.map(|q| (q, e)))
    })?;
    // A plugin order that changed since the save puts the forms of the
    // remapped plugins out of order.
    started.sort_by_key(|e| e.0);
    rounds.sort_by_key(|e| e.0);
    events.sort_by_key(|e| e.0);
    let story = StorySnapshot {
        started,
        rounds,
        events,
    };
    story.check().map_err(Error::Corrupt)?;
    save.runtime.story = story;
    Ok(())
}
