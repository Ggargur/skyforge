//! The `SUMN` section: the creatures summoned, with their casters and the
//! time they have left.

use sky_loadorder::GlobalFormId;
use sky_runtime::CREATED_PLUGIN;

use super::common::*;
use crate::codec::{Reader, Writer};
use crate::error::Result;
use crate::{MAX_SUMMONS, SaveGame, SummonState};

/// The longest a summon can have left, in seconds (an effect's duration
/// is a 32-bit count of seconds; a day is far beyond any spell).
pub const MAX_SUMMON_SECONDS: f32 = 86_400.0;

/// The `SUMN` section: each summoned creature (a reference made at play,
/// saved with the rest of the references), its caster and its time left
/// (at most [`MAX_SUMMON_SECONDS`]: a mod's endless summon is written as
/// the longest one the reader takes, so that no save is one the game
/// then refuses to load).
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.world.summons, |w, s| {
        w.form(s.creature);
        w.form(s.caster);
        w.f32(if s.left > MAX_SUMMON_SECONDS {
            MAX_SUMMON_SECONDS
        } else {
            s.left
        });
    });
}

/// Reads `SUMN` into `save` (a save without it has no summons: those of
/// an older build were not saved). A summon whose caster is of a plugin
/// that is gone is kept with the null form as its caster, which no
/// reference is: the game takes its creature (a reference made at play,
/// in `RUNT`) out when it loads, instead of keeping it for good. A
/// creature that is not a reference made at play, one that is its own
/// caster, a time left that is not finite, is negative or longer than
/// [`MAX_SUMMON_SECONDS`], a creature listed twice and more than
/// [`MAX_SUMMONS`] summons are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut summons = r.records(|r| {
        let creature = r.form()?;
        let caster = r.form()?;
        let left = f32_ok(r)?;
        if !(0.0..=MAX_SUMMON_SECONDS).contains(&left) {
            return Err(corrupt(&format!("a summon with {left} s left")));
        }
        let Some(creature) = creature else {
            return Err(corrupt("a summoned creature of a missing plugin"));
        };
        if creature.plugin_index() != CREATED_PLUGIN {
            return Err(corrupt("a summoned creature that was not made at play"));
        }
        if Some(creature) == caster {
            return Err(corrupt("a creature that summoned itself"));
        }
        Ok(SummonState {
            creature,
            caster: caster.unwrap_or(GlobalFormId::NULL),
            left,
        })
    })?;
    if summons.len() > MAX_SUMMONS {
        return Err(corrupt(&format!("{} summons", summons.len())));
    }
    summons.sort_by_key(|s| s.creature);
    if summons.windows(2).any(|p| p[0].creature == p[1].creature) {
        return Err(corrupt("a creature summoned twice"));
    }
    save.world.summons = summons;
    Ok(())
}
