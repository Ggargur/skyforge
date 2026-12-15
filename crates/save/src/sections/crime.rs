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
}

/// Reads `CRIM` into `s` (a save without it has no bounty). A row of a
/// faction whose plugin is gone is dropped, as is a witness (a crime
/// left without one is dropped with it). A bounty past the most there
/// can be, a faction listed twice, and more rows, crimes or witnesses
/// than there can be are refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let s = &mut save.runtime;
    use sky_runtime::crime::{
        CrimeRecord, CrimeSnapshot, MAX_BOUNTIES, MAX_BOUNTY, MAX_CRIMES, MAX_DETECTIONS,
        MAX_WITNESSES,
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
    s.crime = CrimeSnapshot {
        bounties,
        infamy,
        crimes,
        resisting,
        assaulted,
    };
    Ok(())
}
