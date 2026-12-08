//! The law between the fight ([`crate::combat`]), the runtime's bounties
//! ([`sky_runtime::crime`]) and the window: trespass, alarms scripts
//! raise, and what an arrest comes to.
//!
//! - Trespass: the player in an interior someone owns that is no public
//!   area ([`Runtime::trespass_in`]). Once someone of a crime faction has
//!   had it detected there for [`TRESPASS_WARNING`] seconds on end, the
//!   faction's trespass bounty is added, once a visit.
//!   TODO(unverified): the original has the owner ask the player to
//!   leave first, and counts picked locks; the warning time stands in
//!   for the asking.
//! - `SendAssaultAlarm` and `SendTrespassAlarm` become crimes with the
//!   witnesses the fight knows.
//! - A guard that reached the player asks for the arrest
//!   ([`LawEvent::Arrest`]: the host starts its dialogue, whose scripts
//!   pay, go to jail or resist). Paid or served, the faction's actors
//!   stop fighting the player; jail puts it at the faction's jail marker
//!   ([`LawEvent::Jail`]).
//!   TODO(unverified): jail takes no time, no skill progress and no
//!   items, and stolen goods are not tracked.

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::crime::{CrimeEvent, CrimeKind};

use crate::combat::Combat;

/// Seconds a witness has the trespassing player detected before it is
/// reported.
pub const TRESPASS_WARNING: f32 = 10.0;

/// What the host is to do or say.
#[derive(Debug, Clone, PartialEq)]
pub enum LawEvent {
    /// A guard asks for the arrest: its dialogue starts.
    Arrest {
        guard: GlobalFormId,
        faction: GlobalFormId,
    },
    /// The player goes to the jail marker (when the faction has one).
    Jail {
        faction: GlobalFormId,
        marker: Option<GlobalFormId>,
    },
    /// For the log.
    Note(String),
}

/// The law's state between frames.
#[derive(Debug, Default)]
pub struct Law {
    /// The interior the player is in.
    cell: Option<GlobalFormId>,
    trespassing: bool,
    /// Seconds a witness has seen it there.
    seen: f32,
    reported: bool,
    /// The guard whose arrest is on, and whether its dialogue began.
    arrest: Option<(GlobalFormId, bool)>,
}

impl Law {
    /// Whether the player is where it may not be.
    pub fn trespassing(&self) -> bool {
        self.trespassing
    }

    /// One frame: `cell` is the interior the player is in (none
    /// outdoors).
    pub fn update(
        &mut self,
        rt: &mut Runtime,
        combat: &mut Combat,
        cell: Option<GlobalFormId>,
        dt: f32,
    ) -> Vec<LawEvent> {
        let mut out = Vec::new();
        // The arrest is on until its dialogue is over.
        if let Some((guard, begun)) = &mut self.arrest {
            let talking = rt.dialogue_with() == Some(*guard);
            if talking {
                *begun = true;
            } else if *begun || rt.is_dead(*guard) {
                self.arrest = None;
                rt.set_arresting(None);
            }
        }
        if cell != self.cell {
            self.cell = cell;
            self.seen = 0.0;
            self.reported = false;
            let on = cell.is_some_and(|c| rt.trespass_in(c));
            if on != self.trespassing {
                self.trespassing = on;
                rt.set_trespassing(on);
                if on {
                    out.push(LawEvent::Note("trespassing".into()));
                }
            }
        }
        if self.trespassing && !self.reported {
            let witnesses = combat.witnesses(rt);
            let faction = witnesses.iter().find_map(|&w| rt.actor_crime_faction(w));
            match faction {
                Some(f) => {
                    self.seen += dt;
                    if self.seen >= TRESPASS_WARNING {
                        self.reported = true;
                        rt.commit_crime_with(CrimeKind::Trespass, f, None, &witnesses);
                    }
                }
                None => self.seen = 0.0,
            }
        }
        for e in rt.take_crime_events() {
            match e {
                CrimeEvent::Committed {
                    kind,
                    faction,
                    gold,
                    victim,
                } => out.push(LawEvent::Note(format!(
                    "{kind:?}{}: {gold} bounty with {:08x} (now {})",
                    victim.map_or(String::new(), |v| format!(" of {:08x}", v.local_id())),
                    faction.local_id(),
                    rt.crime_gold(faction).total()
                ))),
                CrimeEvent::WitnessesGone { faction, gold } => out.push(LawEvent::Note(format!(
                    "the last witness is dead: {gold} off the bounty with {:08x}",
                    faction.local_id()
                ))),
                CrimeEvent::Paid { faction, gold } => {
                    combat.crime_settled(rt, faction);
                    out.push(LawEvent::Note(format!(
                        "paid {gold} to {:08x}",
                        faction.local_id()
                    )));
                }
                CrimeEvent::Jailed { faction, marker } => {
                    combat.crime_settled(rt, faction);
                    out.push(LawEvent::Jail { faction, marker });
                }
                CrimeEvent::Resisted { faction } => out.push(LawEvent::Note(format!(
                    "resisting arrest by {:08x}",
                    faction.local_id()
                ))),
                CrimeEvent::Alarm { kind, victim } => {
                    let witnesses = combat.witnesses(rt);
                    rt.commit_crime(kind, victim, &witnesses);
                }
            }
        }
        for (guard, faction) in combat.take_arrests() {
            if self.arrest.is_none() && rt.dialogue_with().is_none() {
                self.arrest = Some((guard, false));
                rt.set_arresting(Some(guard));
                out.push(LawEvent::Arrest { guard, faction });
            }
        }
        out
    }
}

/// The light on the player for detection, 0 to 100: daylight outdoors by
/// the hour, a lit room indoors, more with its torch out.
/// TODO(unverified): the original measures the light that falls on the
/// actor; this is a stand-in until the lights of a cell are sampled.
pub fn light_on_player(exterior: bool, hour: f32, torch: bool) -> f32 {
    let base = if exterior {
        // Dark from 21 to 5, light from 7 to 19, an even change between.
        let h = hour.rem_euclid(24.0);
        let day = if h < 12.0 {
            ((h - 5.0) / 2.0).clamp(0.0, 1.0)
        } else {
            ((21.0 - h) / 2.0).clamp(0.0, 1.0)
        };
        15.0 + 85.0 * day
    } else {
        40.0
    };
    if torch {
        (base + 50.0).min(100.0)
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_follows_the_hour_and_the_torch() {
        assert_eq!(light_on_player(true, 12.0, false), 100.0);
        assert_eq!(light_on_player(true, 0.0, false), 15.0);
        assert_eq!(light_on_player(true, 23.0, false), 15.0);
        assert_eq!(light_on_player(true, 6.0, false), 57.5);
        assert_eq!(light_on_player(true, 20.0, false), 57.5);
        assert_eq!(light_on_player(false, 3.0, false), 40.0);
        assert_eq!(light_on_player(false, 3.0, true), 90.0);
        assert_eq!(light_on_player(true, 12.0, true), 100.0);
    }
}
