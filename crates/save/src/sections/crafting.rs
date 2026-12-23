//! The `CRFT` section: crafting.

use sky_loadorder::GlobalFormId;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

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
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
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
    // Appended: the copies of each holder's items.
    w.records(&c.copies, |w, (h, f, copies)| {
        w.form(*h);
        w.form(*f);
        super::inventories::write_copies(w, copies);
    });
}

/// Reads `CRFT` into `s` (a save without it knows nothing and made
/// nothing). Entries whose plugin is gone are dropped (a made form of a
/// gone effect or item with them). Ids that are not made forms, an id
/// twice, a number that is not finite, and more than there can be are
/// refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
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
        // One entry per worn item: two may share an enchantment.
        l.sort_unstable();
        Ok(a.map(|a| (a, l)))
    })?;
    bound(worn.len(), "wearers")?;
    worn.sort_by_key(|w| w.0);
    if worn.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a wearer twice".into()));
    }
    // A save from before them has none.
    let mut copies = if r.at_end() {
        Vec::new()
    } else {
        r.records_some(|r| {
            let h = r.form()?;
            let f = r.form()?;
            let list = super::inventories::read_copies(r)?;
            Ok(h.zip(f).map(|(h, f)| (h, f, list)))
        })?
    };
    bound(copies.len(), "stacks of copies")?;
    copies.sort_by_key(|c| (c.0, c.1));
    if copies
        .windows(2)
        .any(|w| (w[0].0, w[0].1) == (w[1].0, w[1].1))
    {
        return Err(Error::Corrupt("a stack's copies twice".into()));
    }
    s.crafting = CraftingSnapshot {
        copies,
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
