//! The `CRIM` section: crime.

use sky_loadorder::GlobalFormId;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `CRIM` section: the player's bounty with each faction (violent
/// and not), every bounty it ever had, the crimes behind the bounties
/// with their witnesses, the factions whose arrest it resists and the
/// actors it attacked first.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime;
    let c = &s.crime;
    let rows = |w: &mut Writer<'_>, list: &[(GlobalFormId, u32, u32)]| {
        w.records(list, |w, &(faction, violent, nonviolent)| {
            w.form(faction);
            w.u32(violent);
            w.u32(nonviolent);
        });
    };
    rows(w, &c.bounties);
    rows(w, &c.infamy);
    w.records(&c.crimes, |w, r| {
        w.form(r.faction);
        w.u32(r.gold);
        w.bool(r.violent);
        w.list(&r.witnesses, |w, &a| w.form(a));
    });
    w.list(&c.resisting, |w, &f| w.form(f));
    w.list(&c.assaulted, |w, &a| w.form(a));
    // The sentence, appended later: a save without it serves none.
    w.opt(&c.sentence, |w, s| {
        w.form(s.faction);
        w.u32(s.bounty.violent);
        w.u32(s.bounty.nonviolent);
        w.u32(s.days);
        w.opt_form(s.cell);
        w.opt_form(s.release);
        w.opt_form(s.chest);
        w.records(&s.taken, |w, &(form, n)| {
            w.form(form);
            w.u32(n);
        });
    });
    // What came after the sentence: the days served last, and what the
    // sentence needs of the player's gear (empty without a sentence).
    // A save without them has no days and wears nothing again.
    w.u32(c.days_in_jail);
    let s = c.sentence.as_ref();
    w.list(s.map_or(&[][..], |s| &s.worn[..]), |w, &f| w.form(f));
    let hands = s.map_or([None; 2], |s| s.hands);
    w.opt_form(hands[0]);
    w.opt_form(hands[1]);
    w.records(s.map_or(&[][..], |s| &s.outfit[..]), |w, &(form, n)| {
        w.form(form);
        w.u32(n);
    });
    // Appended: the cells `Cell.SetPublic` changed.
    w.records(&c.publics, |w, &(cell, public)| {
        w.form(cell);
        w.bool(public);
    });
}

/// Reads `CRIM` into `s` (a save without it has no bounty). A row of a
/// faction whose plugin is gone is dropped, as is a witness (a crime
/// left without one is dropped with it). A bounty past the most there
/// can be, a faction listed twice, and more rows, crimes or witnesses
/// than there can be are refused. The sentence is read when the section
/// has it; one the decoder refuses (no days, a week of weeks, an item
/// taken twice) is a corrupt save, one of a faction whose plugin is gone
/// is dropped.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    use sky_runtime::crime::{
        CrimeRecord, CrimeSnapshot, MAX_BOUNTIES, MAX_BOUNTY, MAX_CRIMES, MAX_DETECTIONS,
        MAX_JAIL_DAYS, MAX_OUTFIT, MAX_PUBLIC_CELLS, MAX_TAKEN, MAX_WITNESSES,
    };
    let gold = |x: u32| {
        if x <= MAX_BOUNTY {
            Ok(x)
        } else {
            Err(Error::Corrupt(format!("a bounty of {x}")))
        }
    };
    let rows = |r: &mut Reader<'_>, what: &str| -> Result<Vec<(GlobalFormId, u32, u32)>> {
        let mut list = r.records_some(|r| {
            let faction = r.form()?;
            let violent = gold(r.u32()?)?;
            let nonviolent = gold(r.u32()?)?;
            Ok(faction
                .filter(|_| violent > 0 || nonviolent > 0)
                .map(|f| (f, violent, nonviolent)))
        })?;
        if list.len() > MAX_BOUNTIES {
            return Err(Error::Corrupt(format!("{} {what}", list.len())));
        }
        list.sort_by_key(|b| b.0);
        if list.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(Error::Corrupt(format!("a faction with two {what}")));
        }
        Ok(list)
    };
    let bounties = rows(r, "bounties")?;
    let infamy = rows(r, "infamies")?;
    let crimes = r.records_some(|r| {
        let faction = r.form()?;
        let gold = gold(r.u32()?)?;
        let violent = r.bool()?;
        let mut witnesses = r.list_some(|r| r.form())?;
        if witnesses.len() > MAX_WITNESSES {
            return Err(Error::Corrupt(format!(
                "{} witnesses of a crime",
                witnesses.len()
            )));
        }
        let mut seen = std::collections::HashSet::new();
        witnesses.retain(|w| seen.insert(*w));
        Ok(faction
            .filter(|_| !witnesses.is_empty() && gold > 0)
            .map(|faction| CrimeRecord {
                faction,
                gold,
                violent,
                witnesses,
            }))
    })?;
    if crimes.len() > MAX_CRIMES {
        return Err(Error::Corrupt(format!("{} crimes", crimes.len())));
    }
    let mut resisting = r.list_some(|r| r.form())?;
    if resisting.len() > MAX_BOUNTIES {
        return Err(Error::Corrupt(format!(
            "{} arrests resisted",
            resisting.len()
        )));
    }
    resisting.sort_unstable();
    resisting.dedup();
    let mut assaulted = r.list_some(|r| r.form())?;
    if assaulted.len() > MAX_DETECTIONS {
        return Err(Error::Corrupt(format!(
            "{} actors attacked",
            assaulted.len()
        )));
    }
    assaulted.sort_unstable();
    assaulted.dedup();
    let mut sentence = if r.at_end() { None } else { read_sentence(r)? };
    // The tail: absent from a save of before it.
    let mut days_in_jail = 0;
    if !r.at_end() {
        days_in_jail = r.u32()?;
        if days_in_jail > MAX_JAIL_DAYS {
            return Err(Error::Corrupt(format!("{days_in_jail} days in jail")));
        }
        let worn = r.list_some(|r| r.form())?;
        let hands = [r.opt_form()?, r.opt_form()?];
        let outfit = r.records_some(|r| {
            let form = r.form()?;
            let n = r.u32()?;
            Ok(form.map(|f| (f, n)))
        })?;
        if worn.len() > MAX_TAKEN || outfit.len() > MAX_OUTFIT {
            return Err(Error::Corrupt("a sentence past its bounds".into()));
        }
        if let Some(s) = &mut sentence {
            // With no chest nothing was kept, so nothing is worn again.
            if s.chest.is_some() {
                s.worn = worn;
                s.hands = hands;
            }
            s.outfit = outfit;
            s.check()
                .map_err(|e| Error::Corrupt(format!("a sentence: {e}")))?;
        }
    }
    let mut publics = Vec::new();
    if !r.at_end() {
        publics = r.records_some(|r| {
            let cell = r.form()?;
            let public = r.bool()?;
            Ok(cell.map(|c| (c, public)))
        })?;
        if publics.len() > MAX_PUBLIC_CELLS {
            return Err(Error::Corrupt(format!("{} public cells", publics.len())));
        }
        publics.sort_unstable_by_key(|c| c.0);
        if publics.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(Error::Corrupt("a cell made public twice".into()));
        }
    }
    s.crime = CrimeSnapshot {
        sentence,
        days_in_jail,
        bounties,
        infamy,
        crimes,
        resisting,
        assaulted,
        publics,
    };
    Ok(())
}

/// The sentence of a save; None for none, or for a faction whose plugin
/// is gone.
fn read_sentence(r: &mut Reader<'_>) -> Result<Option<sky_runtime::crime::Sentence>> {
    use sky_runtime::crime::{Bounty, MAX_BOUNTY, MAX_TAKEN, Sentence};
    let Some(read) = r.opt(|r| {
        let faction = r.form()?;
        let violent = r.u32()?;
        let nonviolent = r.u32()?;
        let days = r.u32()?;
        let cell = r.opt_form()?;
        let release = r.opt_form()?;
        let chest = r.opt_form()?;
        let taken = r.records_some(|r| {
            let form = r.form()?;
            let n = r.u32()?;
            Ok(form.map(|f| (f, n)))
        })?;
        Ok((
            faction, violent, nonviolent, days, cell, release, chest, taken,
        ))
    })?
    else {
        return Ok(None);
    };
    let (faction, violent, nonviolent, days, cell, release, chest, taken) = read;
    if taken.len() > MAX_TAKEN || violent > MAX_BOUNTY || nonviolent > MAX_BOUNTY {
        return Err(Error::Corrupt("a sentence past its bounds".into()));
    }
    let Some(faction) = faction else {
        return Ok(None);
    };
    // Items whose plugin is gone were dropped above; a chest that is
    // gone leaves nothing to give back.
    let taken = if chest.is_some() { taken } else { Vec::new() };
    let s = Sentence {
        faction,
        bounty: Bounty {
            violent,
            nonviolent,
        },
        days,
        cell,
        release,
        chest,
        taken,
        worn: Vec::new(),
        hands: [None; 2],
        outfit: Vec::new(),
    };
    s.check()
        .map_err(|e| Error::Corrupt(format!("a sentence: {e}")))?;
    Ok(Some(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Slot, Strings};

    const PLUGINS: [Option<Slot>; 1] = [Some(Slot {
        index: 0,
        max_local: 0xFF_FFFF,
    })];

    fn f(local: u32) -> GlobalFormId {
        GlobalFormId::new(0, local)
    }

    /// The section as a build before the sentence wrote it: the lists
    /// and nothing after.
    fn old_section() -> Vec<u8> {
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        w.records(&[(f(0x30), 40u32, 5u32)], |w, &(faction, v, n)| {
            w.form(faction);
            w.u32(v);
            w.u32(n);
        });
        w.records::<(GlobalFormId, u32, u32)>(&[], |_, _| {});
        w.records::<u8>(&[], |_, _| {});
        w.list(&[f(0x30)], |w, &x| w.form(x));
        w.list::<GlobalFormId>(&[], |_, _| {});
        w.buf
    }

    fn read_bytes(bytes: &[u8]) -> Result<SaveGame> {
        let mut save = SaveGame::default();
        read(&mut Reader::new(bytes, &[], &PLUGINS), &mut save)?;
        Ok(save)
    }

    #[test]
    fn a_section_from_before_the_sentence_reads_with_none() {
        let save = read_bytes(&old_section()).expect("an old CRIM");
        let c = &save.runtime.crime;
        assert_eq!(c.bounties, [(f(0x30), 40, 5)]);
        assert_eq!(c.resisting, [f(0x30)]);
        assert!(c.sentence.is_none());
    }

    fn with_sentence(days: u32, taken: &[(u32, u32)], chest: Option<u32>) -> Vec<u8> {
        let mut bytes = old_section();
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        w.u8(1);
        w.form(f(0x30));
        w.u32(250);
        w.u32(30);
        w.u32(days);
        w.opt_form(Some(f(0x77)));
        w.opt_form(Some(f(0x78)));
        w.opt_form(chest.map(f));
        w.records(taken, |w, &(form, n)| {
            w.form(f(form));
            w.u32(n);
        });
        bytes.extend(w.buf);
        bytes
    }

    #[test]
    fn a_sentence_reads_and_a_hostile_one_is_refused() {
        let save =
            read_bytes(&with_sentence(3, &[(0x900, 2), (0x901, 1)], Some(0x40))).expect("ok");
        let s = save.runtime.crime.sentence.expect("a sentence");
        assert_eq!(
            (s.days, s.bounty.violent, s.bounty.nonviolent),
            (3, 250, 30)
        );
        assert_eq!((s.cell, s.release), (Some(f(0x77)), Some(f(0x78))));
        assert_eq!(s.taken, [(f(0x900), 2), (f(0x901), 1)]);
        // No days, a year and a day, an item twice, an empty stack:
        // refused. Things taken to a chest that is not named are dropped.
        for bad in [
            with_sentence(0, &[], Some(0x40)),
            with_sentence(366, &[], Some(0x40)),
            with_sentence(3, &[(0x900, 2), (0x900, 1)], Some(0x40)),
            with_sentence(3, &[(0x900, 0)], Some(0x40)),
        ] {
            assert!(read_bytes(&bad).is_err());
        }
        let lost = read_bytes(&with_sentence(3, &[(0x900, 2)], None)).expect("loads");
        assert!(
            lost.runtime
                .crime
                .sentence
                .expect("served")
                .taken
                .is_empty()
        );
        // A save from before the jail outfit has its sentence and nothing
        // of the gear: it wears nothing again and takes nothing off.
        let s = read_bytes(&with_sentence(3, &[(0x900, 2)], Some(0x40)))
            .expect("ok")
            .runtime
            .crime;
        assert_eq!(s.days_in_jail, 0);
        let s = s.sentence.expect("a sentence");
        assert!(s.worn.is_empty() && s.outfit.is_empty());
        assert_eq!(s.hands, [None, None]);
        // A section cut short in the sentence does not read either.
        let whole = with_sentence(3, &[(0x900, 2)], Some(0x40));
        assert!(read_bytes(&whole[..whole.len() - 3]).is_err());
    }

    #[test]
    fn the_days_served_and_the_gear_come_back_and_a_cut_tail_does_not_read() {
        let mut bytes = with_sentence(3, &[(0x900, 2)], Some(0x40));
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        w.u32(5);
        w.list(&[f(0x900)], |w, &x| w.form(x));
        w.opt_form(None);
        w.opt_form(Some(f(0x900)));
        w.records(&[(f(0x950), 1u32)], |w, &(form, n)| {
            w.form(form);
            w.u32(n);
        });
        let tail = w.buf;
        bytes.extend(&tail);
        let c = read_bytes(&bytes).expect("a tail").runtime.crime;
        assert_eq!(c.days_in_jail, 5);
        let s = c.sentence.expect("a sentence");
        assert_eq!(s.worn, [f(0x900)]);
        assert_eq!(s.hands, [None, Some(f(0x900))]);
        assert_eq!(s.outfit, [(f(0x950), 1)]);
        assert!(read_bytes(&bytes[..bytes.len() - 2]).is_err());
        // The days served with no sentence: the tail follows a none.
        let mut none = old_section();
        none.push(0);
        none.extend(&tail);
        let c = read_bytes(&none).expect("no sentence").runtime.crime;
        assert_eq!((c.days_in_jail, c.sentence), (5, None));
    }
}
