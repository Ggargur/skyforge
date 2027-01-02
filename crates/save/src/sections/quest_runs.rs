//! The `QRUN` section: what the journal keeps of a quest's finished run
//! after the quest was reset.

use sky_runtime::EarlierRun;
use sky_runtime::quest::ObjectiveState;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// Each quest with its run: the flags, the objectives (index and flags) and
/// the log (stage and entry).
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.earlier_runs, |w, (quest, run)| {
        w.form(*quest);
        w.bool(run.counted);
        w.bool(run.completed);
        w.bool(run.failed);
        w.len(run.objectives.len());
        for (&index, o) in &run.objectives {
            w.u32(index.into());
            w.bool(o.displayed);
            w.bool(o.completed);
            w.bool(o.failed);
        }
        w.list(&run.log, |w, &(stage, entry)| {
            w.u32(stage.into());
            w.u32(entry.into());
        });
    });
}

/// Reads `QRUN` into `save`. A quest whose plugin is gone is dropped; what
/// [`EarlierRun::check`] refuses is refused, as is an objective listed
/// twice.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let narrow =
        |v: u32| u16::try_from(v).map_err(|_| Error::Corrupt("a quest index past 65535".into()));
    let mut runs = r.records_some(|r| {
        let quest = r.form()?;
        let mut run = EarlierRun {
            counted: r.bool()?,
            completed: r.bool()?,
            failed: r.bool()?,
            ..Default::default()
        };
        let objectives = r.list_some(|r| {
            let index = narrow(r.u32()?)?;
            let state = ObjectiveState {
                displayed: r.bool()?,
                completed: r.bool()?,
                failed: r.bool()?,
                shown: false,
            };
            Ok(Some((index, state)))
        })?;
        for (index, state) in objectives {
            if run.objectives.insert(index, state).is_some() {
                return Err(Error::Corrupt("an objective twice".into()));
            }
        }
        run.log = r.list_some(|r| Ok(Some((narrow(r.u32()?)?, narrow(r.u32()?)?))))?;
        Ok(quest.map(|q| (q, run)))
    })?;
    runs.sort_by_key(|q| q.0);
    EarlierRun::check(&runs).map_err(Error::Corrupt)?;
    save.runtime.earlier_runs = runs;
    Ok(())
}
