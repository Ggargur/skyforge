//! The `MAGI` section: magic.

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `MAGI` section: the effects on actors, whose abilities were
/// applied, the spells in hands, the charge weapons used up and the
/// poisons on weapons.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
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
    // Appended: the effects that came from a dual cast.
    w.list(&m.dual_effects, |w, &id| w.u32(id));
    // Appended: the bound weapons in hands.
    w.records(&m.bound, |w, b| {
        w.u32(b.effect);
        w.form(b.actor);
        w.form(b.weapon);
        w.bool(b.both);
        w.bool(b.left);
        for f in [b.items[0], b.items[1], b.spells[0], b.spells[1]] {
            w.opt_form(f);
        }
        w.opt_form(b.shield);
        w.opt_form(b.ammo);
    });
}

/// Reads `MAGI` into `s` (a save without it has no effects on anyone).
/// An effect whose magic effect, source or target is of a plugin that is
/// gone is dropped (a caster that is gone is forgotten). Numbers that are
/// not finite, a negative time, an effect id of 0 or used twice, more
/// effects on an actor or more actors than there can be, an actor listed
/// twice and a negative charge are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    use sky_runtime::magic::BoundWeapon;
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
    // Appended after the poisons: a save without it has no dual casts.
    let mut dual_effects = if r.at_end() {
        Vec::new()
    } else {
        r.list(|r| r.u32())?
    };
    dual_effects.sort_unstable();
    if dual_effects.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::Corrupt("a dual cast effect twice".into()));
    }
    // Only effects that are there can have come from a dual cast.
    let listed: std::collections::HashSet<u32> = effects
        .iter()
        .flat_map(|(_, l)| l.iter().map(|e| e.id))
        .collect();
    dual_effects.retain(|id| listed.contains(id));
    // Appended after the dual casts: a save without it binds nothing.
    let mut bound = if r.at_end() {
        Vec::new()
    } else {
        r.records_some(|r| {
            let effect = r.u32()?;
            let actor = r.form()?;
            let weapon = r.form()?;
            let both = r.bool()?;
            let left = r.bool()?;
            let mut held = [None; 6];
            for h in &mut held {
                *h = r.opt_form()?;
            }
            Ok(actor.zip(weapon).map(|(actor, weapon)| BoundWeapon {
                effect,
                actor,
                weapon,
                both,
                left,
                items: [held[0], held[1]],
                spells: [held[2], held[3]],
                shield: held[4],
                ammo: held[5],
            }))
        })?
    };
    bound.sort_unstable_by_key(|b| b.effect);
    if bound.windows(2).any(|w| w[0].effect == w[1].effect) {
        return Err(Error::Corrupt("a bound weapon twice".into()));
    }
    bound.retain(|b| listed.contains(&b.effect));
    s.magic = sky_runtime::magic::MagicSnapshot {
        next_id,
        effects,
        abilities,
        hands,
        charges,
        poisons,
        dual_effects,
        bound,
    };
    Ok(())
}
