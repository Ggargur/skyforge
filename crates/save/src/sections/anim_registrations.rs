//! The `ANRG` section: the scripts' `RegisterForAnimationEvent`s
//! ([`sky_runtime::AnimationRegistration`]).

use std::collections::HashSet;

use sky_runtime::AnimationRegistration;
use sky_runtime::anim_events::MAX_ANIMATION_REGISTRATIONS;

use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::{Error, Result};

/// The longest script or event name read: far past the game's.
const MAX_NAME: usize = 512;

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    // What the reader would refuse is not written.
    let fit: Vec<_> = save
        .runtime
        .anim_registrations
        .iter()
        .filter(|r| r.script.len() <= MAX_NAME && r.event.len() <= MAX_NAME)
        .collect();
    w.records(&fit, |w, r| {
        w.handle(r.owner);
        w.str(&r.script);
        w.form(r.sender);
        w.str(&r.event);
    });
}

/// Reads `ANRG` into `save`. An owner or sender of a plugin that is gone
/// drops the registration.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let all = r.records_some(|r| {
        let owner = r.handle()?;
        let script = r.string()?;
        let sender = r.form()?;
        let event = r.string()?;
        Ok(match (owner, sender) {
            (Some(owner), Some(sender)) => Some(AnimationRegistration {
                owner,
                script,
                sender,
                event,
            }),
            _ => None,
        })
    })?;
    let mut seen = HashSet::new();
    if all.len() > MAX_ANIMATION_REGISTRATIONS
        || !all.iter().all(|a| {
            a.script.len() <= MAX_NAME
                && a.event.len() <= MAX_NAME
                && seen.insert((
                    a.owner,
                    a.script.clone(),
                    a.sender,
                    a.event.to_ascii_lowercase(),
                ))
        })
    {
        return Err(Error::Corrupt("animation registrations".into()));
    }
    save.runtime.anim_registrations = all;
    Ok(())
}
