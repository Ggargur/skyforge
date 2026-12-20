//! The player on furniture ([`crate::player_furniture`]): taking a
//! marker when asked, held there until the player moves, then until the
//! exit clip ends; and the first and third person view's log.

use glam::Vec3;
use sky_loadorder::GlobalFormId;

use super::Session;
use crate::audio::AudioOut;

/// Frames an activated furniture's marker is waited for (its cell's
/// furniture is read on the AI's worker).
pub(super) const SIT_WAIT: u32 = 30;

/// Frames a scripted run's [`Session::sit`] waits for its marker.
const SIT_WAIT_SCRIPTED: u32 = 3000;

impl<A: AudioOut> Session<A> {
    /// The player takes a marker of this furniture reference (a chair, a
    /// bed, a woodchopping block) once its cell's furniture is known; 0
    /// is the nearest chair. A scripted run's call, for smoke runs and
    /// screenshots of the player's furniture.
    pub fn sit(&mut self, furniture: GlobalFormId) {
        self.furniture.sit_request = Some((furniture, SIT_WAIT_SCRIPTED));
    }

    /// Says which view the player is in.
    pub(super) fn log_view(&self) {
        eprintln!(
            "view: {} person",
            if self.view.third_person {
                "third"
            } else {
                "first"
            }
        );
    }

    /// Furniture's part of the frame's movement: onto a marker when
    /// asked, held there until the player moves, then until the exit
    /// clip ends. `input` is cleared while the player is held.
    pub(super) fn furniture_step(
        &mut self,
        feet: Vec3,
        input: &mut sky_physics::MoveInput,
        jump: bool,
    ) {
        let moving = input.wish.length_squared() > 0.0;
        let settled = self.furniture.seated.is_some();
        if let Some((target, wait)) = self.furniture.sit_request.take()
            && self.furniture.seated.is_none()
            && let Some(ai) = self.ai.as_mut()
        {
            let me = GlobalFormId::new(0, crate::player_body::PLAYER_REF);
            // `sit(0)`: the nearest chair.
            let target = if target.0 == 0 {
                ai.driver.nearest_chair(me, feet).unwrap_or(target)
            } else {
                target
            };
            match ai.driver.player_take_seat(me, target, feet) {
                Some(seat) => {
                    // Someone's bed: refused, with the game's line.
                    let refused = self
                        .scripts
                        .as_mut()
                        .and_then(|s| s.host.runtime_mut())
                        .is_some_and(|rt| crate::player_furniture::bed_refused(rt, target, &seat));
                    if refused {
                        ai.driver.player_leave_seat(me);
                        let text = crate::player_furniture::owned_bed_text(
                            &self.world,
                            self.names.as_ref(),
                        );
                        eprintln!("furniture {:08x}: refused, {text}", target.0);
                        match self.ui.as_mut() {
                            Some(ui) => ui.notify(&text),
                            None => eprintln!("notification: {text}"),
                        }
                    } else {
                        eprintln!(
                            "furniture {:08x}: the player takes marker {} ({:?})",
                            target.0, seat.seat.marker, seat.pose
                        );
                        self.furniture.seated = Some(seat);
                        self.furniture.getting_up = false;
                    }
                }
                None if wait > 0 => self.furniture.sit_request = Some((target, wait - 1)),
                None => eprintln!("furniture {:08x}: no free marker", target.0),
            }
        }
        // Seated: activating gets up (and activates nothing).
        let activate = settled && self.activate.take().is_some();
        if self.furniture.seated.is_some()
            && crate::player_furniture::wants_up(settled, moving, jump, activate)
        {
            self.stand_up();
        }
        if let Some(seat) = self.furniture.seated {
            *input = sky_physics::MoveInput::default();
            if self.rig.player().feet().distance(seat.marker.at) > 1.0 {
                self.rig.hold_at(seat.marker.at);
            }
        }
        if self.furniture.getting_up {
            let busy = self
                .ai
                .as_ref()
                .and_then(|a| a.driver.player_graph())
                .is_some_and(crate::player_graph::PlayerGraph::busy);
            if busy {
                *input = sky_physics::MoveInput::default();
            } else {
                self.furniture.getting_up = false;
            }
        }
    }

    /// The player gets up from the furniture it is on.
    pub(super) fn stand_up(&mut self) {
        let Some(seat) = self.furniture.seated.take() else {
            return;
        };
        eprintln!(
            "furniture {:08x}: the player gets up",
            seat.seat.furniture.0
        );
        self.furniture.getting_up = true;
        if let Some(ai) = self.ai.as_mut() {
            ai.driver
                .player_leave_seat(GlobalFormId::new(0, crate::player_body::PLAYER_REF));
        }
    }

    /// The player was moved off its furniture (a load, a door, a scripted
    /// move) or died: no seat held, no request pending, nothing held in
    /// place.
    pub(super) fn forget_furniture(&mut self) {
        if let Some(seat) = self.furniture.forget() {
            eprintln!(
                "furniture {:08x}: the player is moved off it",
                seat.furniture.0
            );
        }
        if let Some(ai) = self.ai.as_mut() {
            ai.driver
                .player_leave_seat(GlobalFormId::new(0, crate::player_body::PLAYER_REF));
        }
    }
}
