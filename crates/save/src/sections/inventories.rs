//! The `INVT` section: inventories.

use sky_loadorder::GlobalFormId;
use sky_runtime::ItemCopy;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `INVT` section: per holder (the player, or a reference the game
/// gave items), the items with their counts, the equipped items,
/// (version 2) how many of each are stolen and (version 3) what each
/// hand holds; then (version 2) the holders
/// filled from their records, the item seed, the picked-up references
/// with their holders and the references standing for stacks.
/// Appended later: what dropped references carry, and what actors had
/// taken from them.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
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
    // Appended: what dropped references carry.
    // A save from before the copies lists quality levels and one used
    // charge here; a new one lists nothing, and the copies after it.
    w.list(&[(); 0], |_, ()| {});
    w.list(&items.dropped, |w, (r, copies)| {
        w.form(*r);
        write_copies(w, copies);
    });
    // Appended: what actors had taken from them.
    w.list(&items.taken, |w, &(actor, item)| {
        w.form(actor);
        w.form(item);
    });
}

/// Reads `INVT` into `s` (a save without it leaves every inventory
/// empty). An item whose plugin is gone is dropped, with its holder when
/// that leaves it nothing; more items than an inventory holds, a count
/// of none or above the most there can be, an item listed twice, and an
/// equipped item the holder does not carry are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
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
    let dropped = read_dropped(r)?;
    let taken = read_taken(r)?;
    s.items = sky_runtime::ItemsSnapshot {
        filled,
        seed,
        taken,
        held,
        stacks,
        dropped,
    };
    Ok(())
}

/// What actors had taken from them, by actor and item (none in a save
/// from before it). One whose plugin is gone, the actor's or the item's,
/// goes.
fn read_taken(r: &mut Reader<'_>) -> Result<Vec<(GlobalFormId, GlobalFormId)>> {
    use sky_runtime::inventory::{MAX_TAKEN_ACTORS, MAX_TAKEN_PIECES};
    if r.at_end() {
        return Ok(Vec::new());
    }
    let listed = r.list(|r| Ok((r.form()?, r.form()?)))?;
    if listed.len() > MAX_TAKEN_ACTORS * MAX_TAKEN_PIECES {
        return Err(Error::Corrupt(format!("{} taken pieces", listed.len())));
    }
    let mut taken: Vec<_> = listed
        .into_iter()
        .filter_map(|(a, f)| Some((a?, f?)))
        .collect();
    taken.sort_unstable();
    if taken.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::Corrupt("a taken piece listed twice".into()));
    }
    let of_one = |w: &[(GlobalFormId, GlobalFormId)]| w.len() > MAX_TAKEN_PIECES;
    let actors: Vec<_> = taken.chunk_by(|a, b| a.0 == b.0).collect();
    if actors.len() > MAX_TAKEN_ACTORS || actors.into_iter().any(of_one) {
        return Err(Error::Corrupt("too many taken pieces".into()));
    }
    Ok(taken)
}

/// A list of copies, by place.
pub(super) fn write_copies(w: &mut Writer<'_>, copies: &[ItemCopy]) {
    w.list(copies, |w, c| {
        w.u32(u32::from(c.quality));
        w.f32(c.used);
    });
}

/// Reads [`write_copies`]: a quality or a used charge no item can have
/// is refused, and more copies than a stack holds.
pub(super) fn read_copies(r: &mut Reader<'_>) -> Result<Vec<ItemCopy>> {
    let copies = r.list(|r| {
        let q = r.u32()?;
        let quality = u16::try_from(q).map_err(|_| Error::Corrupt(format!("quality {q}")))?;
        let used = r.f32()?;
        if !(used.is_finite() && used >= 0.0) {
            return Err(Error::Corrupt(format!("charge used {used}")));
        }
        Ok(ItemCopy { quality, used })
    })?;
    if copies.len() > sky_runtime::inventory::MAX_COUNT as usize {
        return Err(Error::Corrupt(format!("{} copies", copies.len())));
    }
    Ok(copies)
}

/// What dropped references carry (none in a save from before it).
fn read_dropped(r: &mut Reader<'_>) -> Result<Vec<(GlobalFormId, Vec<ItemCopy>)>> {
    use sky_runtime::inventory::{MAX_COUNT, MAX_HELD};
    if r.at_end() {
        return Ok(Vec::new());
    }
    // From before the copies: one used charge and the quality levels.
    let mut listed = r.list(|r| {
        let item = r.form()?;
        let used = r.f32()?;
        if !(used.is_finite() && used >= 0.0) {
            return Err(Error::Corrupt(format!("charge used {used}")));
        }
        let q = r.list(|r| {
            let q = r.u32()?;
            u16::try_from(q)
                .ok()
                .filter(|q| *q > 0)
                .ok_or_else(|| Error::Corrupt(format!("quality {q}")))
        })?;
        if q.len() > MAX_COUNT as usize {
            return Err(Error::Corrupt(format!("{} improved items", q.len())));
        }
        let mut copies: Vec<ItemCopy> = q
            .into_iter()
            .map(|quality| ItemCopy { quality, used: 0.0 })
            .collect();
        if used > 0.0 {
            copies.resize(copies.len().max(1), ItemCopy::default());
            copies[0].used = used;
        }
        Ok((item, copies))
    })?;
    if !r.at_end() {
        listed.extend(r.list(|r| Ok((r.form()?, read_copies(r)?)))?);
    }
    if listed.len() > MAX_HELD {
        return Err(Error::Corrupt(format!("{} dropped items", listed.len())));
    }
    let mut dropped: Vec<_> = listed
        .into_iter()
        .filter_map(|(item, copies)| Some((item?, copies)))
        .collect();
    dropped.sort_by_key(|d| d.0);
    if dropped.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Corrupt("a dropped item listed twice".into()));
    }
    Ok(dropped)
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
        let mut save = SaveGame::default();
        save.runtime.items.seed = 99;
        read(&mut r, &mut save).expect("v1");
        let s = &save.runtime;
        assert_eq!(s.inventories.len(), 1);
        let inv = &s.inventories[0];
        assert_eq!(inv.holder, GlobalFormId::new(0, 0x14));
        assert_eq!(inv.items, [(GlobalFormId::new(0, 0x900), 3)]);
        assert_eq!(inv.equipped, [GlobalFormId::new(0, 0x900)]);
        assert!(inv.stolen.is_empty());
        assert_eq!(s.items.seed, 99, "no item state: left as it was");
        assert!(s.items.held.is_empty() && s.items.stacks.is_empty());
    }

    /// A save from before the taken pieces ends after the dropped ones:
    /// it reads with none.
    #[test]
    fn a_save_from_before_the_taken_pieces_reads() {
        let mut strings = Strings::default();
        let buf = Writer::new(&mut strings).buf;
        let taken = read_taken(&mut Reader::new(&buf, &[], &[])).expect("old");
        assert!(taken.is_empty());
    }

    /// What dropped references carried before the copies, one used charge
    /// and the quality levels: the charge is the first copy's.
    #[test]
    fn a_dropped_list_from_before_the_copies_reads() {
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        let listed = [(0x900u32, 40.0, vec![3u32, 1]), (0x901, 5.0, Vec::new())];
        w.list(&listed, |w, (r, used, q)| {
            w.form(GlobalFormId::new(0, *r));
            w.f32(*used);
            w.list(q, |w, &q| w.u32(q));
        });
        let buf = w.buf;
        let plugins = [Some(Slot {
            index: 0,
            max_local: 0xFF_FFFF,
        })];
        let dropped = read_dropped(&mut Reader::new(&buf, &[], &plugins)).expect("old");
        let copy = |quality, used| ItemCopy { quality, used };
        assert_eq!(dropped[0].1, [copy(3, 40.0), copy(1, 0.0)]);
        assert_eq!(dropped[1].1, [copy(0, 5.0)]);
    }
}
