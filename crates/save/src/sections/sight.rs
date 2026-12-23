//! The `SGHT` section: the line of sight registrations and `HasLOS`
//! calls.

use sky_runtime::sight::{SightKind, SightRegistration};

use super::common::corrupt;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The `SGHT` section: each registration (who registered, viewer,
/// target, what it waits for and what was last seen), then the waiting
/// stacks.
pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    let s = &save.runtime.sight;
    w.records(&s.registrations, |w, r| {
        w.handle(r.owner);
        w.form(r.viewer);
        w.form(r.target);
        w.u8(match r.kind {
            SightKind::Changes => 0,
            SightKind::Gain => 1,
            SightKind::Loss => 2,
        });
        w.opt(&r.seen, |w, &b| w.bool(b));
    });
    w.list(&s.waiting, |w, &s| w.u64(s));
}

/// Reads `SGHT` into `save` (a save without it has none). One whose
/// registrant, viewer or target is gone is dropped; one twice, too
/// many or an unknown kind is refused.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let registrations = r.records_some(|r| {
        let owner = r.handle()?;
        let (viewer, target) = (r.form()?, r.form()?);
        let kind = match r.u8()? {
            0 => SightKind::Changes,
            1 => SightKind::Gain,
            2 => SightKind::Loss,
            _ => return Err(corrupt("an unknown line of sight kind")),
        };
        let seen = r.opt(|r| r.bool())?;
        Ok(owner
            .zip(viewer.zip(target))
            .map(|(owner, (viewer, target))| SightRegistration {
                owner,
                viewer,
                target,
                kind,
                seen,
            }))
    })?;
    save.runtime.sight.registrations = registrations;
    save.runtime.sight.waiting = r.list(|r| r.u64())?;
    save.runtime.sight.check().map_err(Error::Corrupt)
}

#[cfg(test)]
mod tests {
    use sky_loadorder::GlobalFormId;
    use sky_papyrus::Handle;

    use super::*;
    use crate::codec::{Slot, Strings};

    fn back(save: &SaveGame) -> Result<SaveGame> {
        let plugins = [Some(Slot {
            index: 0,
            max_local: 0xFF_FFFF,
        })];
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        write(&mut w, save);
        let bytes = w.buf;
        let table = strings.list;
        let mut out = SaveGame::default();
        read(&mut Reader::new(&bytes, &table, &plugins), &mut out)?;
        Ok(out)
    }

    #[test]
    fn registrations_come_back_and_one_twice_is_refused() {
        let one = SightRegistration {
            owner: Handle(7),
            viewer: GlobalFormId::new(0, 0x14),
            target: GlobalFormId::new(0, 0x900),
            kind: SightKind::Loss,
            seen: Some(true),
        };
        let mut save = SaveGame::default();
        save.runtime.sight.registrations = vec![one.clone()];
        save.runtime.sight.waiting = vec![3];
        assert_eq!(
            back(&save).expect("reads").runtime.sight,
            save.runtime.sight
        );
        save.runtime.sight.registrations.push(one);
        assert!(back(&save).is_err());
        save.runtime.sight.registrations.pop();
        save.runtime.sight.waiting = vec![3, 3];
        assert!(back(&save).is_err());
    }
}
