//! The `SCNE` section: the scenes that play.

use sky_runtime::scenes::{PlayingSnapshot, SceneSnapshot};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `SCNE` section: each scene playing with its phase and what its
/// actions did (the done ones, the timers' seconds left), and at the end of
/// each the completion fragment it waits for and, where there are any, the
/// actors it began without and then the answers of its package actions'
/// conditions (the first list is written, empty, before the second).
/// After the scenes, the scenes still
/// to be asked whether they start, where there are any.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.scenes.playing, |w, p| {
        w.form(p.scene);
        w.bool(p.began);
        w.u32(p.phase);
        w.bool(p.begun);
        w.list(&p.done, |w, &i| w.u32(i));
        w.list(&p.timers, |w, &(i, t)| {
            w.u32(i);
            w.f32(t);
        });
        w.list(&p.after, |w, &s| w.u64(s));
        if !p.without.is_empty() || !p.asked.is_empty() {
            w.list(&p.without, |w, &a| w.u32(a));
        }
        if !p.asked.is_empty() {
            w.list(&p.asked, |w, &(i, held)| {
                w.u32(i);
                w.bool(held);
            });
        }
    });
    if !save.runtime.scenes.starting.is_empty() {
        w.list(&save.runtime.scenes.starting, |w, &s| w.form(s));
    }
}

/// Reads `SCNE` into `save` (a save without it has no scene playing).
/// A scene of a plugin that is gone is dropped. What
/// [`SceneSnapshot::check`] refuses is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut playing = r.records_some(|r| {
        let scene = r.form()?;
        let began = r.bool()?;
        let phase = r.u32()?;
        let begun = r.bool()?;
        let done = r.list(|r| r.u32())?;
        let timers = r.list(|r| Ok((r.u32()?, r.f32()?)))?;
        // Absent from a save of before it.
        let after = if r.at_end() {
            Vec::new()
        } else {
            r.list(|r| r.u64())?
        };
        let without = if r.at_end() {
            Vec::new()
        } else {
            r.list(|r| r.u32())?
        };
        let asked = if r.at_end() {
            Vec::new()
        } else {
            r.list(|r| Ok((r.u32()?, r.bool()?)))?
        };
        Ok(scene.map(|scene| PlayingSnapshot {
            scene,
            began,
            phase,
            begun,
            done,
            timers,
            after,
            without,
            asked,
        }))
    })?;
    // A plugin order that changed since the save puts the scenes of the
    // remapped forms out of order.
    playing.sort_by_key(|p| p.scene);
    // Absent from a save of before it, and where nothing waits.
    let starting = if r.at_end() {
        Vec::new()
    } else {
        r.list(|r| r.form())?.into_iter().flatten().collect()
    };
    let scenes = SceneSnapshot { playing, starting };
    scenes.check().map_err(Error::Corrupt)?;
    save.runtime.scenes = scenes;
    Ok(())
}
