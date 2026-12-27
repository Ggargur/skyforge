//! Fast travel in the session ([`crate::fast_travel`] has the rules): the
//! map's ([`Session::fast_travel`]) and the scripts' (`Game.FastTravel`).
//!
//! The player arrives where the marker's linked reference stands, facing
//! as it does (the marker itself without one): vanilla's markers link to
//! an `XMarkerHeading`. On arrival the hours pass ([`Session::pass_time`]),
//! `OnPlayerFastTravelEnd` is sent and the game autosaves.
//!
//! Only the hours of a trip under way are kept, not saved: loads wait for
//! trips to end, and a load forgets them. Teammates that follow are put next
//! to the player once it stands at the other end ([`crate::live`]).

use std::time::Instant;

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_records::land::WRLD_NO_FAST_TRAVEL;
use sky_records::world::MAP_MARKER_CAN_TRAVEL;
use sky_runtime::{Placement, Runtime};

use super::Session;
use crate::audio::AudioOut;
use crate::doors::Destination;
use crate::fast_travel::{Conditions, Refusal, hours, is_a_place};
use crate::physics::{Mode, PhysicsSink};
use crate::sink::SceneSink;
use crate::travel::{SpaceKey, Trip};

impl<A: AudioOut> Session<A> {
    /// Takes the player to the map marker `marker`, or says why not (the
    /// message, also shown on the HUD).
    pub fn fast_travel(
        &mut self,
        marker: GlobalFormId,
        scene: &mut dyn SceneSink,
    ) -> Result<(), String> {
        self.may_start()?;
        if self
            .scripts
            .as_ref()
            .and_then(|s| s.host.runtime())
            .is_none()
        {
            return Err("scripts are not running".into());
        }
        let target = self
            .travel_target(marker)
            .map_err(|r| self.refuse_travel(r))?;
        self.set_out(target, scene)
    }

    /// Where a trip to `marker` would lead, or what refuses it (nothing
    /// is said): the map asks before it asks the player.
    pub(super) fn travel_target(&mut self, marker: GlobalFormId) -> Result<GlobalFormId, Refusal> {
        let Some(rt) = self.scripts.as_ref().and_then(|s| s.host.runtime()) else {
            return Err(Refusal::Unavailable);
        };
        let Some(flags) = rt.map_marker(marker) else {
            return Err(Refusal::Unavailable);
        };
        let target = rt.linked_reference(marker, None).unwrap_or(marker);
        let script_off = !rt.fast_travel_enabled();
        let forbidden_place = match self.travel.current() {
            SpaceKey::Interior(_) => true,
            SpaceKey::Exterior(ws) => self
                .world
                .worldspace(ws)
                .is_ok_and(|w| w.flags & WRLD_NO_FAST_TRAVEL != 0),
        };
        let dangers = self.dangers();
        let in_combat = match (
            self.ai.as_ref(),
            self.scripts.as_ref().and_then(|s| s.host.runtime()),
        ) {
            (Some(ai), Some(rt)) => ai.in_combat(rt),
            _ => false,
        };
        let conditions = Conditions {
            forbidden_place,
            script_off,
            in_combat,
            enemies_near: dangers.enemies_near,
            taking_damage: dangers.taking_damage,
            alarm: dangers.alarm,
            in_air: dangers.in_air,
            overencumbered: self.items.over_encumbered(),
            undiscovered: flags & MAP_MARKER_CAN_TRAVEL == 0,
        };
        if let Some(r) = conditions.refusal() {
            return Err(r);
        }
        match self.destination(target) {
            Some(_) => Ok(target),
            None => Err(Refusal::Unavailable),
        }
    }

    /// Debug (`--fast-travel`): discovers `marker` and travels there once
    /// the scripts are up and the player stands on the ground.
    pub fn fast_travel_when_ready(&mut self, marker: GlobalFormId) {
        self.travel_flag = Some(marker);
    }

    fn flagged_travel(&mut self, scene: &mut dyn SceneSink) {
        if self.travel_flag.is_none() || self.may_start().is_err() || self.dangers().in_air {
            return;
        }
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let Some(marker) = self.travel_flag.take() else {
            return;
        };
        if let Some(flags) = rt.map_marker(marker) {
            rt.discover_map_marker(marker, flags);
        }
        if let Err(e) = self.fast_travel(marker, scene) {
            eprintln!("fast travel: --fast-travel {:08x} failed: {e}", marker.0);
        }
    }

    /// The trips asked for: the map's, `--fast-travel`'s, and a script's
    /// `Game.FastTravel(destination)`.
    pub(super) fn scripted_travel(&mut self, scene: &mut dyn SceneSink) {
        self.map_travel(scene);
        self.flagged_travel(scene);
        let Some(to) = self
            .scripts
            .as_mut()
            .and_then(|s| s.host.runtime_mut())
            .and_then(Runtime::take_fast_travel)
        else {
            return;
        };
        let started = self.may_start().and_then(|()| {
            if self.items.over_encumbered() {
                return Err(self.refuse_travel(Refusal::Overencumbered));
            }
            self.set_out(to, scene)
        });
        if let Err(e) = started {
            eprintln!("fast travel: a script's trip to {:08x} failed: {e}", to.0);
        }
    }

    /// Nothing else is under way.
    pub(super) fn may_start(&self) -> Result<(), String> {
        let busy = self.travel.is_waiting()
            || self.play.teleport.is_some()
            // A door the console opened for him takes him next frame.
            || self.play.console_activation.is_some()
            || self.saves.flow.is_loading()
            || self.rest.is_some()
            || self.turn.is_dead();
        if busy {
            return Err("fast travel: not now".into());
        }
        Ok(())
    }

    fn refuse_travel(&mut self, refusal: Refusal) -> String {
        let text = refusal.text(&self.world, self.names.as_ref());
        eprintln!("fast travel refused: {text}");
        match self.ui.as_mut() {
            Some(ui) => ui.notify(&text),
            None => eprintln!("notification: {text}"),
        }
        text
    }

    /// Where the reference `to` stands, when that is outdoors: vanilla's
    /// `Game.FastTravel` does not take the player indoors.
    fn destination(&self, to: GlobalFormId) -> Option<(Destination, Placement)> {
        let rt = self.scripts.as_ref()?.host.runtime()?;
        let p = rt
            .placement(to)
            .filter(|p| is_a_place(p.position, p.angle))?;
        let d = crate::doors::destination(&self.world, to, p.position)?;
        matches!(d, Destination::Exterior { .. }).then_some((d, p))
    }

    /// Starts the trip to where the reference `to` stands, outdoors.
    fn set_out(&mut self, to: GlobalFormId, scene: &mut dyn SceneSink) -> Result<(), String> {
        let Some((dest, p)) = self.destination(to) else {
            return Err(self.refuse_travel(Refusal::Unavailable));
        };
        let feet = self.camera.position - Vec3::Z * crate::adapt::EYE_HEIGHT;
        let speed = self.rig.player().config().movement.walk.forward;
        let scale = self.sky.as_ref().map_or(self.clock, |s| s.clock).time_scale;
        let way = hours(&self.world, feet, p.position.into(), speed, scale);
        self.play.journey = Some(way);
        self.turn.law.entered_by(GlobalFormId::NULL);
        let travel = &mut self.travel;
        let host = self.scripts.as_mut().map(|s| &mut s.host);
        let mut sink = PhysicsSink {
            scene,
            world: Some(&mut self.rig.world),
        };
        let trip = travel.travel_to(dest, p.position, p.angle, &mut sink, host, Instant::now());
        eprintln!("fast travel: {way:.2} hours to {:08x}", to.0);
        match trip {
            Trip::Arrived(a) => {
                self.arrive(*a);
                self.camera.pitch = 0.0;
                Ok(())
            }
            Trip::Waiting => Ok(()),
            Trip::Nowhere | Trip::Busy => {
                self.play.journey = None;
                Err(self.refuse_travel(Refusal::Unavailable))
            }
        }
    }

    /// How many fast travels ended in this run (each sent
    /// `OnPlayerFastTravelEnd` once), and the last one's hours.
    pub fn fast_travels(&self) -> (u32, f64) {
        self.journeys
    }

    /// A save is being loaded or a trip is under way: what is pressed now
    /// is spent on the place being left.
    pub fn changing_place(&self) -> bool {
        self.saves.flow.is_loading()
            || self.travel.is_waiting()
            || self.loading.up
            || self.play.teleport.is_some()
    }

    /// Whether the walking player stands on something.
    pub fn stands(&self) -> bool {
        self.rig.mode() == Mode::Walk && !self.rig.is_held() && self.rig.player().grounded()
    }

    /// The player is there: the way's hours pass and the scripts hear.
    pub(super) fn end_journey(&mut self, hours: f64) {
        self.pass_time(hours);
        self.journeys = (self.journeys.0.saturating_add(1), hours);
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            rt.send_fast_travel_end(hours as f32);
        }
    }
}
