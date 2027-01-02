//! The law between the fight ([`crate::combat`]), the runtime's bounties
//! ([`sky_runtime::crime`]) and the window: trespass, alarms scripts
//! raise, and what an arrest comes to.
//!
//! - Trespass: the player came through a locked door into an interior
//!   someone owns that is no public area ([`Runtime::trespass_in`]; the
//!   host says which door, [`Law::entered_by`]). Once someone of a crime
//!   faction has had it detected there for [`TRESPASS_WARNING`] seconds
//!   on end, the faction's trespass bounty is added, once a visit.
//!   TODO(unverified): the original has the owner ask the player to
//!   leave first; the warning time stands in for the asking, and its
//!   length is open: UESP "Skyrim:Crime" has a bounty after 30 seconds,
//!   `fAITrespassWarningTimer` in `Skyrim.esm` is 5 ("time before an NPC
//!   will call the guards", CK wiki "Category:Settings"). Trespass is
//!   not saved: after a load the player trespasses again only once it
//!   comes through a locked door.
//! - `SendAssaultAlarm` and `SendTrespassAlarm` become crimes with the
//!   witnesses the fight knows.
//! - A guard that reached the player asks for the arrest
//!   ([`LawEvent::Arrest`]: the host starts its dialogue, whose scripts
//!   pay, go to jail or resist). An arrest whose dialogue has not begun
//!   after [`ARREST_WAIT`] seconds is given up, as is one whose guard or
//!   the player dies or whose guard is disabled; a load ends it
//!   ([`Law::loaded`]). The guard asks again later. Paid or served, the faction's actors
//!   stop fighting the player; jail takes it through the faction's jail
//!   marker into the jail cell, as a load door would ([`LawEvent::Jail`]).
//! - Jail time ([`Law::serve`]): the runtime holds the sentence
//!   ([`sky_runtime::crime::Sentence`]: days by the bounty, the things in
//!   the evidence chest). Once the player has arrived in the cell the law
//!   remembers it ([`Runtime::set_jail_cell`]); the player serves the
//!   sentence by sleeping in a bed there ([`LawEvent::Released`]: the host
//!   lets the days pass and puts the player at the jail marker), and
//!   leaving the cell any other way for [`ESCAPE_AFTER`] seconds is an
//!   escape: the bounty is back with the escape gold ([`Notice::BountyAdded`]).
//!   The cell is the whole interior the jail marker leads to: leaving
//!   the barred cell inside it is no escape, and any bed in it serves
//!   the sentence. A load starts the cell over: the first interior the
//!   loaded player is in is the cell, unless the save knew it.
//!   TODO(unverified): the barred cell inside the interior, and the
//!   bed of it, are not told apart from the rest of the jail.
//!   The faction's jail outfit (`JOUT`) is worn while serving and the
//!   gear worn before is worn again at the release
//!   ([`sky_runtime::crime`]). A marker whose link leads outdoors or
//!   nowhere serves the sentence at once. A load drops a release and a
//!   door decided before it.
//!   TODO(unverified): the original's guards open the cell door for the
//!   player who has served; here the release is by the marker.

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::crime::{CrimeEvent, CrimeKind};

use crate::combat::Combat;
use crate::names::Names;
use sky_world::World;

/// Seconds a witness has the trespassing player detected before it is
/// reported.
pub const TRESPASS_WARNING: f32 = 10.0;

/// Seconds an arrest waits for its dialogue to begin.
pub const ARREST_WAIT: f32 = 5.0;

/// Seconds out of the cell that make an escape (not a frame of a space
/// still being entered).
/// TODO(unverified): a stand-in for the original's rule.
pub const ESCAPE_AFTER: f32 = 1.0;

/// What the host is to do or say.
#[derive(Debug, Clone, PartialEq)]
pub enum LawEvent {
    /// A guard asks for the arrest: its dialogue starts.
    Arrest {
        guard: GlobalFormId,
        faction: GlobalFormId,
    },
    /// The player goes to jail: through the faction's jail marker into
    /// its jail (`arrival`, when the faction has a marker; see
    /// [`CrimeEvent::Jailed`]).
    Jail {
        faction: GlobalFormId,
        marker: Option<GlobalFormId>,
        arrival: Option<sky_runtime::Teleport>,
    },
    /// The player served its sentence: `days` pass, the progress of the
    /// skills in `lost` is gone, and it goes to `release` (the jail
    /// marker, outside; none when the marker is not placed).
    Released {
        faction: GlobalFormId,
        days: u32,
        lost: Vec<&'static str>,
        release: Option<sky_runtime::Teleport>,
    },
    /// For the HUD ([`CrimeTexts::text`]).
    Notice(Notice),
    /// For the log.
    Note(String),
}

/// A bounty change the HUD announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// A crime was seen: `gold` added to the bounty with `faction`.
    BountyAdded { faction: GlobalFormId, gold: u32 },
    /// The last witness of a crime died: its gold came off.
    WitnessKilled { faction: GlobalFormId, gold: u32 },
}

impl Notice {
    /// The crime faction it is about.
    pub fn faction(&self) -> GlobalFormId {
        match *self {
            Notice::BountyAdded { faction, .. } | Notice::WitnessKilled { faction, .. } => faction,
        }
    }
}

/// The game settings the bounty notices are made of: the gold, then
/// `sAddCrimeGold` and the crime faction's name ("5 bounty added to
/// Whiterun"); `sWitnessKilled` before the gold and `sRemoveCrimeGold`
/// ("Last witness killed. 5 bounty removed from Whiterun").
/// TODO(unverified): the order the original puts the parts in; the
/// settings read as parts of these sentences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrimeTexts {
    pub added: String,
    pub removed: String,
    pub witness_killed: String,
}

impl Default for CrimeTexts {
    /// The English masters' values.
    fn default() -> Self {
        CrimeTexts {
            added: "bounty added to".into(),
            removed: "bounty removed from".into(),
            witness_killed: "Last witness killed.".into(),
        }
    }
}

impl CrimeTexts {
    /// The settings of the load order (in the player's language); the
    /// English masters' for those it does not set. Reads the settings:
    /// call once.
    pub fn read(names: &Names, world: &World<'_>) -> CrimeTexts {
        let mut t = names
            .setting_texts(
                world,
                &["sAddCrimeGold", "sRemoveCrimeGold", "sWitnessKilled"],
            )
            .into_iter();
        let d = CrimeTexts::default();
        let mut next = |fallback: String| t.next().flatten().unwrap_or(fallback);
        CrimeTexts {
            added: next(d.added),
            removed: next(d.removed),
            witness_killed: next(d.witness_killed),
        }
    }

    /// What the HUD shows for `notice`; `faction` is the crime faction's
    /// name (`FULL`), which ends the sentence when it has one.
    pub fn text(&self, notice: &Notice, faction: Option<&str>) -> String {
        let to = faction.map_or(String::new(), |f| format!(" {f}"));
        match *notice {
            Notice::BountyAdded { gold, .. } => format!("{gold} {}{to}", self.added),
            Notice::WitnessKilled { gold, .. } => {
                format!("{} {gold} {}{to}", self.witness_killed, self.removed)
            }
        }
    }
}

/// Bounty notices waiting for the string tables: a notice raised while
/// they are still being read would lack the faction's name ("5 bounty
/// added to"), so it is held until they are in (or failed to load) (#145).
#[derive(Debug, Default)]
pub struct HeldNotices {
    held: Vec<Notice>,
}

impl HeldNotices {
    /// The notices to show now, `notice` after any held before it; none
    /// while `loading` (the string tables are still being read).
    pub fn offer(&mut self, notice: Option<Notice>, loading: bool) -> Vec<Notice> {
        self.held.extend(notice);
        if loading {
            Vec::new()
        } else {
            std::mem::take(&mut self.held)
        }
    }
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
    /// The door the player is going through, for the next cell.
    door: Option<GlobalFormId>,
    /// The arrest that is on.
    arrest: Option<Arrest>,
    /// Seconds out of the cell it is held in.
    away: f32,
}

/// An arrest under way.
#[derive(Debug, Clone, Copy)]
struct Arrest {
    guard: GlobalFormId,
    /// Whether its dialogue began.
    begun: bool,
    /// Seconds since it was asked for.
    waited: f32,
}

impl Law {
    /// Whether the player is where it may not be.
    pub fn trespassing(&self) -> bool {
        self.trespassing
    }

    /// The guard whose arrest is on.
    pub fn arresting(&self) -> Option<GlobalFormId> {
        self.arrest.map(|a| a.guard)
    }

    /// The player goes through load door `door`: whether the cell it
    /// leads to is a trespass depends on its lock.
    pub fn entered_by(&mut self, door: GlobalFormId) {
        self.door = Some(door);
    }

    /// A save was loaded: the arrest and the trespass of the game left
    /// behind are over, here and in the runtime (the sentence is the
    /// save's).
    pub fn loaded(&mut self, rt: &mut Runtime) {
        *self = Law::default();
        rt.set_arresting(None);
        rt.set_trespassing(false);
    }

    /// One frame of the sentence the player serves: the cell it is held
    /// in is known once it arrives, `asleep` (it lies on a bed) serves
    /// it, and being out of the cell for [`ESCAPE_AFTER`] seconds is an
    /// escape. The runtime's events come out of the next
    /// [`Law::update`].
    pub fn serve(&mut self, rt: &mut Runtime, cell: Option<GlobalFormId>, asleep: bool, dt: f32) {
        let Some(s) = rt.sentence() else {
            self.away = 0.0;
            return;
        };
        let Some(held) = s.cell else {
            // Arrived: in the interior the jail marker leads to (the one
            // the player is arrested in is not it, unless the jail is
            // that very interior); without it (a load in the middle of
            // the way) the first interior the player is in.
            let arrived = match rt.jail_destination() {
                Some(d) => cell.filter(|c| *c == d),
                None => cell,
            };
            if let Some(c) = arrived {
                rt.set_jail_cell(Some(c));
                self.away = 0.0;
            }
            return;
        };
        if cell == Some(held) {
            self.away = 0.0;
            if asleep {
                rt.serve_sentence();
            }
        } else {
            self.away += dt;
            if self.away >= ESCAPE_AFTER {
                rt.escape_jail();
            }
        }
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
        // The arrest is on until its dialogue is over, or until it is
        // given up: its dialogue did not begin, or someone in it is gone.
        if let Some(a) = &mut self.arrest {
            a.waited += dt;
            let talking = rt.dialogue_with() == Some(a.guard);
            if talking {
                a.begun = true;
            } else if a.begun
                || a.waited >= ARREST_WAIT
                || rt.is_dead(a.guard)
                || rt.is_disabled(a.guard)
                || rt.is_dead(rt.player())
            {
                self.arrest = None;
                rt.set_arresting(None);
            }
        }
        if cell != self.cell {
            self.cell = cell;
            self.seen = 0.0;
            self.reported = false;
            let door = self.door.take();
            let on = cell.is_some_and(|c| rt.trespass_in(c, door));
            if on != self.trespassing {
                self.trespassing = on;
                rt.set_trespassing(on);
                if on {
                    out.push(LawEvent::Note("trespassing".into()));
                }
            }
        }
        // A script opened the place to the public meanwhile.
        if self.trespassing && cell.is_some_and(|c| rt.made_public(c)) {
            self.trespassing = false;
            rt.set_trespassing(false);
        }
        if self.trespassing && !self.reported {
            match combat.witness_faction(rt) {
                Some(f) => {
                    self.seen += dt;
                    if self.seen >= TRESPASS_WARNING {
                        self.reported = true;
                        let witnesses = combat.witnesses(rt);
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
                } => {
                    out.push(LawEvent::Notice(Notice::BountyAdded { faction, gold }));
                    out.push(LawEvent::Note(format!(
                        "{kind:?}{}: {gold} bounty with {:08x} (now {})",
                        victim.map_or(String::new(), |v| format!(" of {:08x}", v.local_id())),
                        faction.local_id(),
                        rt.crime_gold(faction).total()
                    )));
                }
                CrimeEvent::WitnessesGone { faction, gold } => {
                    out.push(LawEvent::Notice(Notice::WitnessKilled { faction, gold }));
                    out.push(LawEvent::Note(format!(
                        "the last witness is dead: {gold} off the bounty with {:08x}",
                        faction.local_id()
                    )));
                }
                CrimeEvent::Paid { faction, gold } => {
                    combat.crime_settled(rt, faction);
                    out.push(LawEvent::Note(format!(
                        "paid {gold} to {:08x}",
                        faction.local_id()
                    )));
                }
                CrimeEvent::Jailed {
                    faction,
                    marker,
                    arrival,
                } => {
                    combat.crime_settled(rt, faction);
                    self.away = 0.0;
                    out.push(LawEvent::Jail {
                        faction,
                        marker,
                        arrival,
                    });
                }
                CrimeEvent::Served {
                    faction,
                    days,
                    lost,
                    release,
                } => {
                    combat.crime_settled(rt, faction);
                    self.away = 0.0;
                    out.push(LawEvent::Note(format!(
                        "served {days} days for {:08x}; the progress of {} skills is lost",
                        faction.local_id(),
                        lost.len()
                    )));
                    out.push(LawEvent::Released {
                        faction,
                        days,
                        lost,
                        release,
                    });
                }
                CrimeEvent::Escaped { faction, gold } => {
                    self.away = 0.0;
                    out.push(LawEvent::Notice(Notice::BountyAdded { faction, gold }));
                    out.push(LawEvent::Note(format!(
                        "escaped from the jail of {:08x}: {gold} more bounty (now {})",
                        faction.local_id(),
                        rt.crime_gold(faction).total()
                    )));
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
                self.arrest = Some(Arrest {
                    guard,
                    begun: false,
                    waited: 0.0,
                });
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
    fn notices_wait_for_the_string_tables() {
        let f = GlobalFormId::new(0, 0x267EA);
        let n = |gold| Notice::BountyAdded { faction: f, gold };
        let mut h = HeldNotices::default();
        assert!(h.offer(Some(n(5)), true).is_empty());
        assert!(h.offer(None, true).is_empty());
        assert!(h.offer(Some(n(40)), true).is_empty());
        // In order, once the names are read.
        assert_eq!(h.offer(None, false), vec![n(5), n(40)]);
        assert!(h.offer(None, false).is_empty());
        assert_eq!(h.offer(Some(n(1)), false), vec![n(1)]);
    }

    #[test]
    fn bounty_notices_read_as_vanilla_with_the_factions_name() {
        let t = CrimeTexts::default();
        let f = GlobalFormId::new(0, 0x267EA);
        let added = Notice::BountyAdded {
            faction: f,
            gold: 5,
        };
        assert_eq!(
            t.text(&added, Some("Whiterun")),
            "5 bounty added to Whiterun"
        );
        let gone = Notice::WitnessKilled {
            faction: f,
            gold: 5,
        };
        assert_eq!(
            t.text(&gone, Some("Whiterun")),
            "Last witness killed. 5 bounty removed from Whiterun"
        );
        // No editor id stands in for a missing name.
        assert_eq!(t.text(&added, None), "5 bounty added to");
        assert_eq!(gone.faction(), f);
    }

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
