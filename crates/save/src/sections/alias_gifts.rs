//! The `ALGV` section: the quest aliases whose reference had their items,
//! and what they were.

use sky_runtime::alias_items::{AliasGift, MAX_GIFT_FORMS};
use sky_runtime::inventory::MAX_COUNT;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The most aliases listed: far above what any load order has that give
/// something (the masters: 157).
const MAX_GIVEN: usize = 65_536;

/// Each alias by its quest and id, with its items and counts.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let given = &save.runtime.aliases_gave;
    w.records(&given[..given.len().min(MAX_GIVEN)], |w, g| {
        w.form(g.quest);
        w.u32(g.alias);
        w.list(&g.items, |w, &(item, count)| {
            w.form(item);
            w.u32(count);
        });
    });
}

/// Reads `ALGV` into `save` (a save without it says none). A quest or item
/// whose plugin is gone is dropped; an alias or item listed twice, a count
/// of none or above the most there can be, and more than [`MAX_GIVEN`]
/// aliases or [`MAX_GIFT_FORMS`] items are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut given = r.records_some(|r| {
        let quest = r.form()?;
        let alias = r.u32()?;
        let listed = r.list(|r| {
            let item = r.form()?;
            let count = r.u32()?;
            if count == 0 || count > MAX_COUNT {
                return Err(Error::Corrupt(format!("alias item count {count}")));
            }
            Ok(item.map(|i| (i, count)))
        })?;
        if listed.len() > MAX_GIFT_FORMS {
            return Err(Error::Corrupt(format!("{} alias items", listed.len())));
        }
        let mut items: Vec<_> = listed.into_iter().flatten().collect();
        items.sort_unstable();
        if items.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(Error::Corrupt("an alias item listed twice".into()));
        }
        Ok(quest.map(|quest| AliasGift {
            quest,
            alias,
            items,
        }))
    })?;
    if given.len() > MAX_GIVEN {
        return Err(Error::Corrupt(format!("{} aliases", given.len())));
    }
    given.sort_by_key(|g| (g.quest, g.alias));
    if given
        .windows(2)
        .any(|w| (w[0].quest, w[0].alias) == (w[1].quest, w[1].alias))
    {
        return Err(Error::Corrupt("an alias listed twice".into()));
    }
    save.runtime.aliases_gave = given;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Slot, Strings};
    use sky_loadorder::GlobalFormId;

    fn decode(given: &[AliasGift]) -> Result<Vec<AliasGift>> {
        let mut save = SaveGame::default();
        save.runtime.aliases_gave = given.to_vec();
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        write(&mut w, &save);
        let buf = w.buf;
        let plugins = [Some(Slot {
            index: 0,
            max_local: 0xFF_FFFF,
        })];
        let mut back = SaveGame::default();
        read(&mut Reader::new(&buf, &[], &plugins), &mut back)?;
        Ok(back.runtime.aliases_gave)
    }

    #[test]
    fn what_no_game_can_hold_is_refused() {
        let gift = |items: &[(u32, u32)]| AliasGift {
            quest: GlobalFormId::new(0, 0x10),
            alias: 1,
            items: items
                .iter()
                .map(|&(f, n)| (GlobalFormId::new(0, f), n))
                .collect(),
        };
        let good = gift(&[(0x20, 1), (0x21, MAX_COUNT)]);
        let one = std::slice::from_ref(&good);
        assert_eq!(decode(one).unwrap(), one);
        assert!(decode(&[gift(&[(0x20, 0)])]).is_err());
        assert!(decode(&[gift(&[(0x20, MAX_COUNT + 1)])]).is_err());
        assert!(decode(&[gift(&[(0x20, 1), (0x20, 1)])]).is_err());
        assert!(decode(&[good.clone(), good]).is_err());
    }
}
