//! `OnLocationChange(akOldLoc, akNewLoc)`: someone is in another location
//! (CK wiki "OnLocationChange - Actor"; either may be None: most of the
//! wilderness has none).
//!
//! The location is that of `GetCurrentLocation`. It is sent for the
//! player, when the host tells of another cell
//! ([`crate::Runtime::set_player_cell`]), and for an actor whose place the
//! host reports ([`crate::Runtime::set_reference_location`],
//! [`crate::Runtime::set_reference_placement`]) or a script sets (`MoveTo`,
//! `SetPosition`). It goes to the actor's scripts, then the aliases holding
//! it, then the scripts of the magic effects on it.
//!
//! Nothing is sent when nothing is known of where someone was: the player's
//! first cell of a session, the one a new game's opening takes him from
//! ([`crate::Runtime::player_not_placed_yet`]), and an actor the host
//! places for the first time ([`crate::Runtime::place_reference`]).
//! TODO(unverified): whether the original sends it there. Nor is it sent
//! when a reset or a respawn takes an actor home.
//!
//! A dragon in flight gets none until it is down (the same page): the host
//! says who flies ([`crate::Runtime::set_in_flight`]), and on landing the
//! location it took off from is compared with the one it is in. One killed
//! in the air is down as it dies: the game's `dragonActorSCRIPT` counts on
//! the event of a dragon's death to note the place it attacked.
//!
//! Neither is saved. An event not yet sent goes with the save, as a hit of
//! the same frame does; after a load the takeoff of a dragon in the air is
//! where the save left it.

use sky_loadorder::GlobalFormId;
use sky_papyrus::Value;

use crate::handle::effect_handle;
use crate::state::{Command, State};

impl State {
    /// What the host says of where a reference is.
    pub(crate) fn report_place(
        &mut self,
        id: GlobalFormId,
        position: [f32; 3],
        angle: [f32; 3],
        cell: Option<GlobalFormId>,
        told: bool,
    ) -> bool {
        let Some(r) = self.reference(id) else {
            return false;
        };
        // Within one grid square of one cell nothing changes: this runs
        // every frame for every actor that walks.
        let square = |p: [f32; 3]| sky_world::grid_of(p[0], p[1]);
        let stays =
            cell.is_none_or(|c| r.cell == Some(c)) && square(r.position) == square(position);
        let moves = told && !stays;
        let before = moves.then(|| self.location_before(id)).flatten();
        let attached = moves.then(|| self.attached_before(id)).flatten();
        if let Some(r) = self.reference(id) {
            r.position = position;
            r.angle = angle;
            r.cell = cell.or(r.cell);
        }
        self.location_after(id, before);
        self.attached_after(id, attached);
        true
    }

    /// Where `id` is before a change of place, when it is an actor that
    /// hears of its location; None for anything else.
    pub(crate) fn location_before(&mut self, id: GlobalFormId) -> Option<Option<GlobalFormId>> {
        if id == self.player
            || self.in_flight.contains_key(&id)
            || self.reference(id)?.signature != *b"ACHR"
        {
            return None;
        }
        Some(self.current_location(id))
    }

    /// After a change of place: queues the event when the location is
    /// another than `before` ([`State::location_before`]).
    pub(crate) fn location_after(
        &mut self,
        id: GlobalFormId,
        before: Option<Option<GlobalFormId>>,
    ) {
        if let Some(from) = before {
            let to = self.current_location(id);
            self.location_changed(id, from, to);
        }
    }

    /// `id` is in the air no longer: it hears of the location it is in,
    /// when it took off from another.
    pub(crate) fn landed(&mut self, id: GlobalFormId) {
        if let Some(from) = self.in_flight.remove(&id) {
            let to = self.current_location(id);
            self.location_changed(id, from, to);
        }
    }

    /// Queues the event. One still waiting for the same actor takes the
    /// new place, and goes when that is where it began.
    pub(crate) fn location_changed(
        &mut self,
        actor: GlobalFormId,
        from: Option<GlobalFormId>,
        to: Option<GlobalFormId>,
    ) {
        if from == to {
            return;
        }
        let waiting = self
            .commands
            .iter()
            .position(|c| matches!(c, Command::LocationChanged { actor: a, .. } if *a == actor));
        let Some(i) = waiting else {
            self.commands
                .push_back(Command::LocationChanged { actor, from, to });
            return;
        };
        if let Some(Command::LocationChanged {
            from: first,
            to: last,
            ..
        }) = self.commands.get_mut(i)
        {
            *last = to;
            if *first == to {
                self.commands.remove(i);
            }
        }
    }
}

impl crate::Runtime {
    /// Says whether actor `id` is in the air, where no change of location
    /// is told (see the module docs).
    pub fn set_in_flight(&mut self, id: GlobalFormId, flying: bool) {
        let mut st = crate::natives::lock(&self.shared);
        // The dead fly no more, whatever the host has not taken down yet.
        if !flying || st.reference(id).is_some_and(|r| r.dead) {
            st.landed(id);
        } else if !st.in_flight.contains_key(&id) {
            let from = st.current_location(id);
            st.in_flight.insert(id, from);
        }
    }

    /// The player stands where the host happened to put him (a new game,
    /// until the opening moves him): leaving there tells him nothing.
    pub fn player_not_placed_yet(&mut self) {
        crate::natives::lock(&self.shared).player_unplaced = true;
    }

    /// Sends the event of `actor`'s change of location.
    pub(crate) fn send_location_change(
        &mut self,
        actor: GlobalFormId,
        from: Option<GlobalFormId>,
        to: Option<GlobalFormId>,
    ) {
        let args = vec![self.activator_value(from), self.activator_value(to)];
        self.send_to_actor(actor, "OnLocationChange", args);
    }

    /// Sends event `name` to the scripts of `actor`, then the aliases
    /// holding it ([`crate::Runtime::send_event`]), then the scripts of the
    /// magic effects on it.
    pub(crate) fn send_to_actor(
        &mut self,
        actor: GlobalFormId,
        name: &str,
        args: Vec<Value>,
    ) -> usize {
        let mut n = self.send_event(actor, name, args.clone());
        let mut effects: Vec<u32> = {
            let st = crate::natives::lock(&self.shared);
            st.magic
                .objects
                .iter()
                .filter(|(_, o)| o.target == actor)
                .filter(|(id, _)| !st.magic.ended.iter().any(|e| e.0 == **id))
                .map(|(&id, _)| id)
                .collect()
        };
        effects.sort_unstable();
        for id in effects {
            n += self.vm.send_event(effect_handle(id), name, args.clone());
        }
        n
    }
}
