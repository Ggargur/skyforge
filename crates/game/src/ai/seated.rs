//! What getting onto furniture and the furniture clips do to the world.
//!
//! * An actor that has got onto its marker activates the furniture, so
//!   the furniture's scripts get `OnActivate` with the actor. The
//!   executioner's block (`HeadChopBlockHookupSCRIPT`) waits for that from
//!   the executioner, the guard and the victim. Read from that script; the
//!   only other word on it found is a web search's excerpt of forum posts.
//!   One whose activation put it there does not activate it again.
//! * A part in an idle played together is played again to an actor back
//!   on its marker after a load ([`sky_runtime::scene_idles`]).
//! * A clip that raises `KillActor` kills the actor playing it, with no
//!   killer (no bounty, nobody accused), and one that raises `Decapitate`
//!   takes its head off. In the vanilla animation data the block's chop
//!   raises both; `KillActor` is also raised by other clips of a death
//!   (the soup, the Snow Elf's and Miraak's ends, a tentacle, and the
//!   executioner's own fall at the player's execution).
//!
//! An actor counts as on its marker when its graph raises
//! `IdleChairSitting` (the end of the block's and the chairs' enter
//! clips), or after [`SETTLE`] for a graph that never does. A clip of the
//! block played while the actor still gets in is not taken.

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;

use super::AiDriver;
use crate::combat::may_be_killed;

/// Raised by a graph whose actor has sat down.
const SAT: &str = "IdleChairSitting";
/// Seconds after which an actor on a marker counts as sat down whatever
/// its graph raised. Unverified: chosen past the block's enter clips.
const SETTLE: f32 = 5.0;
/// Clip events kept at most between two ticks.
const MAX_CLIP_EVENTS: usize = 64;

/// An actor on a marker.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sitting {
    furniture: GlobalFormId,
    seconds: f32,
    told: bool,
}

/// What [`AiDriver::animate`] saw, for [`AiDriver::settle_seats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SeatEvent {
    Sat {
        actor: GlobalFormId,
        furniture: GlobalFormId,
    },
    Left(GlobalFormId),
    Kill(GlobalFormId),
    Behead(GlobalFormId),
}

impl AiDriver {
    /// Looks at what `actor`'s graph raised and at the marker it holds
    /// (`furniture`, none when it stands), `dt` seconds after the last
    /// look.
    pub(super) fn watch_seat(
        &mut self,
        actor: GlobalFormId,
        furniture: Option<GlobalFormId>,
        updated: bool,
        dt: f32,
    ) {
        let Some(anim) = self.animators.get(&actor) else {
            return;
        };
        if updated {
            for (event, what) in [
                ("KillActor", SeatEvent::Kill(actor)),
                ("Decapitate", SeatEvent::Behead(actor)),
            ] {
                if anim.raised(event) && self.seat_events.len() < MAX_CLIP_EVENTS {
                    self.seat_events.push(what);
                }
            }
        }
        let sat = updated && anim.raised(SAT);
        let busy = anim.busy();
        self.sits(actor, furniture, sat, busy, dt);
    }

    /// Those other than `player` on a marker of `furniture`, getting on
    /// it, on it or getting off.
    pub fn users_of(
        &self,
        furniture: GlobalFormId,
        player: u32,
    ) -> impl Iterator<Item = GlobalFormId> + '_ {
        let player = GlobalFormId::new(0, player);
        (self.sitting.iter())
            .filter(move |&(&who, s)| who != player && s.furniture == furniture)
            .map(|(&who, _)| who)
            // Not one whose cell was dropped from under it.
            .filter(move |&who| {
                let using = self.ai.actor(who).and_then(|a| a.using());
                using.is_some_and(|s| s.furniture == furniture)
            })
    }

    /// The player's part of watching the seats: the furniture a
    /// package sat it on (none otherwise), `dt` seconds after the last
    /// look.
    pub fn watch_player_seat(
        &mut self,
        player: GlobalFormId,
        furniture: Option<GlobalFormId>,
        dt: f32,
    ) {
        let graph = self.player.as_ref();
        let sat = graph.is_some_and(|g| g.raised_events().any(|e| e == SAT));
        let busy = graph.is_some_and(|g| g.busy());
        self.sits(player, furniture, sat, busy, dt);
    }

    /// `actor` is on `furniture` (none when it stands); its graph raised
    /// that it sat down (`sat`) or still gets on or off (`busy`).
    fn sits(
        &mut self,
        actor: GlobalFormId,
        furniture: Option<GlobalFormId>,
        sat: bool,
        busy: bool,
        dt: f32,
    ) {
        // Up, or onto something else without standing in between.
        if self
            .sitting
            .get(&actor)
            .is_some_and(|s| Some(s.furniture) != furniture)
            && self.sitting.remove(&actor).is_some_and(|s| s.told)
        {
            self.seat_events.push(SeatEvent::Left(actor));
        }
        let Some(furniture) = furniture else {
            return;
        };
        let s = self.sitting.entry(actor).or_insert(Sitting {
            furniture,
            seconds: 0.0,
            told: false,
        });
        s.seconds += dt;
        if !s.told && !busy && (sat || s.seconds >= SETTLE) {
            s.told = true;
            self.seat_events.push(SeatEvent::Sat { actor, furniture });
        }
    }

    /// Acts on what [`AiDriver::watch_seat`] saw this tick.
    pub(super) fn settle_seats(&mut self, rt: &mut Runtime) {
        for event in std::mem::take(&mut self.seat_events) {
            match event {
                SeatEvent::Sat { actor, furniture } => {
                    if let Some(idle) = rt.held_idle(actor) {
                        if actor == rt.player() {
                            for g in self.player_graphs() {
                                g.play(&idle);
                            }
                        } else if let Some(a) = self.animators.get_mut(&actor) {
                            a.play(&idle);
                        }
                    }
                    // One who sits because it activated it has done so.
                    if !self.ai.sat_as_ordered(actor, furniture) {
                        rt.activate(furniture, Some(actor));
                    }
                }
                SeatEvent::Left(actor) => rt.drop_held_idle(actor),
                SeatEvent::Kill(actor) => {
                    rt.kill(actor, None);
                }
                SeatEvent::Behead(actor) => {
                    let (essential, protected) = (rt.is_essential(actor), rt.is_protected(actor));
                    if may_be_killed(essential, protected, false) {
                        self.combat.behead(actor);
                    }
                }
            }
        }
    }
}
