//! The `PROG` section: progression.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;

use sky_runtime::progression::{LevelLocks, MAX_LOCKS, PlacedRoll, ProgressionSnapshot};

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `PROG` section: the player's level, experience and perk points,
/// then the encounter zones' and the leveled references' kept levels,
/// then (appended) the trainings taken at this level and the skills made
/// legendary, as (skill index, times) for those that were.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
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
    w.u8(p.trained);
    let legendary: Vec<(u8, u8)> = p
        .legendary
        .iter()
        .enumerate()
        .filter(|(_, n)| **n > 0)
        .map(|(i, &n)| (i as u8, n))
        .collect();
    w.list(&legendary, |w, &(skill, n)| {
        w.u8(skill);
        w.u8(n);
    });
    // Appended: what placed leveled items rolled.
    let rolls: Vec<_> = p.locks.rolls.iter().collect();
    w.records(&rolls, |w, (r, roll)| {
        w.form(**r);
        w.bool(roll.item.is_some());
        if let Some(item) = roll.item {
            w.form(item);
        }
        w.u32(roll.count);
        w.u32(roll.generation);
        w.bool(roll.pinned);
    });
}

/// One kept level: the form (None when its plugin is gone) and level.
fn kept_level(r: &mut Reader<'_>) -> Result<Option<(GlobalFormId, u16)>> {
    let id = r.form()?;
    let l = ProgressionSnapshot::saved_level("kept level", r.u32()?).map_err(Error::Corrupt)?;
    Ok(id.map(|id| (id, l)))
}

/// Reads `PROG` into `s` (a save without it is at level 1 with nothing
/// leveled). Entries whose plugin is gone are dropped; what
/// [`ProgressionSnapshot::check`] refuses is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let level =
        ProgressionSnapshot::saved_level("player level", r.u32()?).map_err(Error::Corrupt)?;
    let xp = r.f32()?;
    let perk_points = r.u32()?;
    let zones = r.records_some(kept_level)?;
    let references = r.records_some(kept_level)?;
    // Before the lists are collapsed into maps: the file's own counts.
    ProgressionSnapshot::check_counts(zones.len(), references.len()).map_err(Error::Corrupt)?;
    // Appended: a save from before has no trainings and no legendary
    // skills.
    let mut trained = 0;
    let mut legendary = [0u8; 18];
    if !r.at_end() {
        trained = r.u8()?;
        let mut last = None;
        for (skill, n) in r.list(|r| Ok((r.u8()?, r.u8()?)))? {
            // Ascending, so none is there twice, and a skill that exists.
            let slot = legendary
                .get_mut(usize::from(skill))
                .filter(|_| last.is_none_or(|l| skill > l))
                .ok_or_else(|| Error::Corrupt(format!("legendary skill {skill}")))?;
            *slot = n;
            last = Some(skill);
        }
    }
    // Appended: a save from before has no rolls.
    let mut rolls = Vec::new();
    if !r.at_end() {
        rolls = r.records_some(|r| {
            let id = r.form()?;
            // An item whose plugin is gone leaves the reference to roll
            // again.
            let (mut item, mut lost) = (None, false);
            if r.bool()? {
                item = r.form()?;
                lost = item.is_none();
            }
            let roll = PlacedRoll {
                item,
                count: r.u32()?,
                generation: r.u32()?,
                pinned: r.bool()?,
            };
            Ok(id.filter(|_| !lost).map(|id| (id, roll)))
        })?;
        if rolls.len() > MAX_LOCKS {
            return Err(Error::Corrupt("too many placed rolls".into()));
        }
    }
    let count = rolls.len();
    let rolls: BTreeMap<_, _> = rolls.into_iter().collect();
    if rolls.len() != count {
        return Err(Error::Corrupt("a placed roll twice".into()));
    }
    let progression = ProgressionSnapshot {
        level,
        xp,
        perk_points,
        locks: LevelLocks {
            zones: zones.into_iter().collect(),
            references: references.into_iter().collect(),
            rolls,
        },
        trained,
        legendary,
    };
    progression.check().map_err(Error::Corrupt)?;
    save.runtime.progression = progression;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::Strings;

    /// A `PROG` body: level 4, experience, perk points, no kept levels.
    fn head(w: &mut Writer<'_>) {
        w.u32(4);
        w.f32(12.0);
        w.u32(2);
        w.u32(0);
        w.u32(0);
    }

    fn read_body(buf: &[u8]) -> Result<ProgressionSnapshot> {
        let mut r = Reader::new(buf, &[], &[]);
        let mut save = SaveGame::default();
        read(&mut r, &mut save)?;
        Ok(save.runtime.progression)
    }

    /// A section from before the trainings and legendary skills reads
    /// with none.
    #[test]
    fn a_section_without_trainings_or_legendary_skills_reads() {
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        head(&mut w);
        let p = read_body(&w.buf).expect("an older section");
        assert_eq!((p.level, p.perk_points), (4, 2));
        assert_eq!((p.trained, p.legendary), (0, [0; 18]));
    }

    #[test]
    fn the_appended_trainings_and_legendary_skills_read_back() {
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        head(&mut w);
        w.u8(3);
        w.list(&[(2u8, 1u8), (17, 4)], |w, &(s, n)| {
            w.u8(s);
            w.u8(n);
        });
        let p = read_body(&w.buf).expect("reads");
        assert_eq!(p.trained, 3);
        let mut want = [0u8; 18];
        want[2] = 1;
        want[17] = 4;
        assert_eq!(p.legendary, want);
    }

    /// More trainings than any level allows, a skill that does not exist,
    /// one listed twice or out of order and a count past the cap are
    /// refused.
    #[test]
    fn hostile_trainings_and_legendary_skills_are_refused() {
        let tail = |trained: u8, list: &[(u8, u8)]| {
            let mut strings = Strings::default();
            let mut w = Writer::new(&mut strings);
            head(&mut w);
            w.u8(trained);
            w.list(list, |w, &(s, n)| {
                w.u8(s);
                w.u8(n);
            });
            w.buf
        };
        assert!(read_body(&tail(100, &[(0, 1)])).is_ok());
        for (what, bad) in [
            ("101 trainings", tail(101, &[])),
            ("a skill past the eighteenth", tail(0, &[(18, 1)])),
            ("a skill twice", tail(0, &[(3, 1), (3, 2)])),
            ("skills out of order", tail(0, &[(5, 1), (3, 2)])),
            ("a count past the cap", tail(0, &[(3, 101)])),
        ] {
            assert!(matches!(read_body(&bad), Err(Error::Corrupt(_))), "{what}");
        }
    }
}
