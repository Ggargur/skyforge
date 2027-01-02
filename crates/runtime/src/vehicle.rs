//! Actors tied to vehicles (`Actor.SetVehicle`): the riders in a cart.
//!
//! The shipped `Actor.psc` says what the native does: it attaches the
//! actor to a horse, cart or other vehicle, and `None` or the actor
//! itself detaches it. Where the actor stands on the vehicle comes from
//! the game's clips: the cart idles hold the body at its seat, measured
//! from the root, and the exit clips walk out from there, so a rider's
//! root is the vehicle's origin, facing its way. TODO(unverified): that
//! the original puts it there (the data fits no other place).
//!
//! The host puts the riders there each frame and ends a ride when the
//! exit clip is over, or the rider or the vehicle is gone.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::natives::{form_arg, lock, this_ref};
use crate::runtime::Runtime;
use crate::state::State;

/// Most actors riding at once (the opening has ten).
pub const MAX_RIDERS: usize = 64;

/// Longest event kept as a rider's cart idle (the longest in `Skyrim.esm`
/// has 31 characters).
pub const MAX_CART_IDLE: usize = 64;

fn untie(st: &mut State, rider: GlobalFormId) {
    st.riders.remove(&rider);
    st.cart_idles.remove(&rider);
    st.cart_replay.remove(&rider);
}

/// A script told `actor`'s graph `event`: a rider's cart idle is kept, as a
/// graph is not saved.
pub(crate) fn heard(st: &mut State, actor: GlobalFormId, event: &str) {
    let cart = (event.get(..8)).is_some_and(|p| p.eq_ignore_ascii_case("IdleCart"));
    if cart && event.len() <= MAX_CART_IDLE && st.riders.contains_key(&actor) {
        st.cart_idles.insert(actor, event.to_owned());
        st.cart_replay.remove(&actor);
    }
}

pub(crate) fn set_vehicle(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let rider = this_ref(st, c)?;
    let Some(vehicle) = form_arg(c, 0).filter(|&v| v != rider) else {
        untie(st, rider);
        return Ok(Value::None);
    };
    // Nor may the vehicle ride this actor, at any remove.
    let mut up = Some(vehicle);
    for _ in 0..=MAX_RIDERS {
        if up == Some(rider) {
            break;
        }
        up = up.and_then(|v| st.riders.get(&v).copied());
    }
    if up == Some(rider) || st.reference(vehicle).is_none() {
        return Err(format!("{vehicle:?} cannot carry {rider:?}"));
    }
    if !st.riders.contains_key(&rider) && st.riders.len() >= MAX_RIDERS {
        return Err("too many riders".into());
    }
    st.riders.insert(rider, vehicle);
    Ok(Value::None)
}

impl Runtime {
    /// Who rides what, by rider.
    pub fn riders(&self) -> Vec<(GlobalFormId, GlobalFormId)> {
        let st = lock(&self.shared);
        st.riders.iter().map(|(r, v)| (*r, *v)).collect()
    }

    /// What `rider` is tied to.
    pub fn vehicle_of(&self, rider: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).riders.get(&rider).copied()
    }

    /// Lets `rider` go, as `SetVehicle(None)`.
    pub fn leave_vehicle(&mut self, rider: GlobalFormId) {
        untie(&mut lock(&self.shared), rider);
    }

    /// Tells `rider`'s graph the cart idle a load found it in, once it has
    /// a graph to hear it.
    pub fn replay_cart_idle(&mut self, rider: GlobalFormId) {
        let st = &mut *lock(&self.shared);
        if st.cart_replay.contains(&rider)
            && let Some(event) = st.cart_idles.get(&rider)
            && st.anim.send(rider, event)
        {
            st.cart_replay.remove(&rider);
        }
    }
}
