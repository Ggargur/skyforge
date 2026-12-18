//! The `AVAL` section: actor values and combat.

use sky_loadorder::GlobalFormId;
use sky_runtime::ActorValuesSnapshot;
use sky_runtime::actor_values::{AvState, MAX_VALUES};

use super::common::*;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `AVAL` section: every actor's values (base, permanent, temporary
/// and damage modifiers by name), whether it bleeds out, and who fights
/// whom; version 2 adds the actors held down (`SetNoBleedoutRecovery`)
/// and the bases whose protected flag scripts set.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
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
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Slot, Strings};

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
            let mut save = SaveGame::default();
            save.runtime.protected = protected;
            write(&mut w, &save);
            w.buf
        };
        let a = GlobalFormId::new(0, 0x900);
        let b = GlobalFormId::new(0, 0x901);
        let ok = section(vec![(a, true), (b, false)]);
        let mut save = SaveGame::default();
        read(&mut Reader::new(&ok, &[], &plugins), &mut save).expect("distinct");
        assert_eq!(save.runtime.protected, [(a, true), (b, false)]);
        let twice = section(vec![(a, true), (b, false), (a, false)]);
        let mut save = SaveGame::default();
        assert!(read(&mut Reader::new(&twice, &[], &plugins), &mut save).is_err());
    }
}
