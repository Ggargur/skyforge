//! Map markers: which the player has on the map and may travel to
//! ("discovered"), what scripts changed of that, and their natives.
//!
//! A marker starts with its record's `FNAM` flags (xEdit: "Visible",
//! "Can Travel To"); only what differs from them is kept and saved.
//!
//! # Model
//!
//! - `ObjectReference.AddToMap(abAllowFastTravel = false)` puts the marker
//!   on the map, and allows travel when asked (CK wiki, `ObjectReference`
//!   script).
//! - `EnableFastTravel(abEnable = true)` allows or forbids travel to it.
//! - `IsMapMarkerVisible`, `CanFastTravelToMarker` read the two flags.
//! - `GetMapMarkerVisible` is 0 off the map, 1 on it, 2 on it and open to
//!   travel. Vanilla conditions test it `< 2` and `== 2`.
//! - A marker the player discovers gets both flags and counts one
//!   [`LOCATIONS_DISCOVERED`] (the statistic of UESP "Skyrim:Stats"). One
//!   that already allows travel is not discovered again.
//!
//! No experience is given: character experience comes from skill levels
//! alone (UESP "Skyrim:Leveling"), and the `iXPReward*` settings,
//! `iXPRewardDiscoverMapMarker` among them, include computer hacking, so
//! they are taken to be left over from another game.
//!
//! # Fast travel from scripts
//!
//! - `Game.EnableFastTravel(abEnable = true)` turns the player's fast
//!   travel off or on, saved; `IsFastTravelEnabled` and
//!   `IsFastTravelControlsEnabled` read it (the vanilla `Game` script).
//! - `Game.FastTravel(akDestination)` asks the host to take the player
//!   there ([`crate::Runtime::take_fast_travel`]); it returns at once.
//!   The host answers with [`crate::Runtime::send_fast_travel_end`].
//!
//! TODO(unverified): that a travel flag given by a script counts no
//! discovery, and that `GetMapMarkerVisible` is 0 for a marker that
//! allows travel but is not on the map.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};
use sky_records::world::{MAP_MARKER_CAN_TRAVEL, MAP_MARKER_VISIBLE, MapMarkerData, map_marker};

use crate::natives::{boolean, form_arg, lock, this_ref};
use crate::state::State;

/// The statistic a discovery adds to.
pub const LOCATIONS_DISCOVERED: &str = "Locations Discovered";
/// Markers with changed flags kept at most (scripts and play).
pub const MAX_MARKERS: usize = 8192;
/// The flags kept.
const KEPT: u8 = MAP_MARKER_VISIBLE | MAP_MARKER_CAN_TRAVEL;

/// Saved marker flags ([`crate::RuntimeSnapshot::markers`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarkerSnapshot {
    /// `(marker, FNAM bits)`, sorted by marker.
    pub entries: Vec<(GlobalFormId, u8)>,
    /// A script turned fast travel off (`Game.EnableFastTravel(false)`).
    pub travel_off: bool,
}

impl MarkerSnapshot {
    /// Whether a save may hold this: what a decoder refuses. More than
    /// [`MAX_MARKERS`], a marker twice (the list is sorted), a flag
    /// other than visible and travel.
    pub fn check(&self) -> Result<(), String> {
        if self.entries.len() > MAX_MARKERS {
            return Err(format!("{} map markers", self.entries.len()));
        }
        if self.entries.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err("a map marker listed twice".into());
        }
        if let Some((_, f)) = self.entries.iter().find(|(_, f)| f & !KEPT != 0) {
            return Err(format!("map marker flags {f:#x}"));
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(crate) struct MarkerData {
    /// Markers whose flags differ from their record's.
    changed: BTreeMap<GlobalFormId, u8>,
    travel_off: bool,
    /// The destination of the last `Game.FastTravel` the host has not
    /// taken. Not saved: the host takes it in the same frame.
    requested: Option<GlobalFormId>,
}

impl MarkerData {
    pub(crate) fn snapshot(&self) -> MarkerSnapshot {
        MarkerSnapshot {
            entries: self.changed.iter().map(|(&id, &f)| (id, f)).collect(),
            travel_off: self.travel_off,
        }
    }

    pub(crate) fn restore(&mut self, s: &MarkerSnapshot) {
        self.changed = s.entries.iter().copied().collect();
        self.travel_off = s.travel_off;
        self.requested = None;
    }

    fn flags(&self, id: GlobalFormId, record: u8) -> u8 {
        self.changed.get(&id).copied().unwrap_or(record & KEPT)
    }

    /// False when nothing could be kept ([`MAX_MARKERS`]).
    fn set(&mut self, id: GlobalFormId, record: u8, flags: u8) -> bool {
        let flags = flags & KEPT;
        if flags == record & KEPT {
            self.changed.remove(&id);
        } else if self.changed.len() < MAX_MARKERS || self.changed.contains_key(&id) {
            self.changed.insert(id, flags);
        } else {
            return false;
        }
        true
    }
}

impl State {
    /// The marker the reference `id` is, if it is one.
    pub(crate) fn map_marker_record(&self, id: GlobalFormId) -> Option<MapMarkerData> {
        self.world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"REFR" {
                    return None;
                }
                let subs: Vec<_> = sky_esp::Subrecords::new(body.data())
                    .map_while(Result::ok)
                    .collect();
                map_marker(&subs)
            })?
            .ok()
            .flatten()
    }

    /// The marker's flags now; None when `id` is not one.
    fn marker_flags(&self, id: GlobalFormId) -> Option<u8> {
        let m = self.map_marker_record(id)?;
        Some(self.markers.flags(id, m.flags))
    }

    /// `GetMapMarkerVisible` (see the module docs).
    pub(crate) fn map_marker_visible(&self, id: GlobalFormId) -> f32 {
        match self.marker_flags(id) {
            Some(f) if f & MAP_MARKER_VISIBLE == 0 => 0.0,
            Some(f) if f & MAP_MARKER_CAN_TRAVEL == 0 => 1.0,
            Some(_) => 2.0,
            None => 0.0,
        }
    }

    /// Sets the bits of `set` and clears those of `clear` on the marker
    /// `id`; nothing for a reference that is no marker.
    fn change_marker(&mut self, id: GlobalFormId, set: u8, clear: u8) {
        let Some(m) = self.map_marker_record(id) else {
            return;
        };
        let now = self.markers.flags(id, m.flags);
        self.markers.set(id, m.flags, (now | set) & !clear);
    }

    /// The player found the marker `id` whose record flags are `record`:
    /// both flags and one more location discovered. False when it already
    /// allows travel.
    pub(crate) fn discover_marker(&mut self, id: GlobalFormId, record: u8) -> bool {
        if self.markers.flags(id, record) & MAP_MARKER_CAN_TRAVEL != 0
            || !self.markers.set(id, record, KEPT)
        {
            return false;
        }
        self.increment_stat(LOCATIONS_DISCOVERED, 1);
        true
    }
}

type Res = Result<Value, String>;

fn add_to_map(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let travel = if boolean(c, 0, false) {
        MAP_MARKER_CAN_TRAVEL
    } else {
        0
    };
    st.change_marker(id, MAP_MARKER_VISIBLE | travel, 0);
    Ok(Value::None)
}

fn enable_fast_travel(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let (set, clear) = if boolean(c, 0, true) {
        (MAP_MARKER_CAN_TRAVEL, 0)
    } else {
        (0, MAP_MARKER_CAN_TRAVEL)
    };
    st.change_marker(id, set, clear);
    Ok(Value::None)
}

fn is_visible(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let f = st.marker_flags(id).unwrap_or(0);
    Ok(Value::Bool(f & MAP_MARKER_VISIBLE != 0))
}

fn can_travel(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_ref(st, c)?;
    let f = st.marker_flags(id).unwrap_or(0);
    Ok(Value::Bool(f & MAP_MARKER_CAN_TRAVEL != 0))
}

fn set_fast_travel(st: &mut State, c: &NativeCall<'_>) -> Res {
    st.markers.travel_off = !boolean(c, 0, true);
    Ok(Value::None)
}

fn fast_travel_enabled(st: &mut State, _: &NativeCall<'_>) -> Res {
    Ok(Value::Bool(!st.markers.travel_off))
}

fn fast_travel(st: &mut State, c: &NativeCall<'_>) -> Res {
    st.markers.requested = Some(form_arg(c, 0).ok_or("FastTravel needs a destination")?);
    Ok(Value::None)
}

/// The natives of this module, for [`crate::natives`].
pub(crate) fn native(class: &str, name: &str) -> Option<fn(&mut State, &NativeCall<'_>) -> Res> {
    Some(match (class, name) {
        ("ObjectReference", "AddToMap") => add_to_map,
        ("ObjectReference", "EnableFastTravel") => enable_fast_travel,
        ("ObjectReference", "IsMapMarkerVisible") => is_visible,
        ("ObjectReference", "CanFastTravelToMarker") => can_travel,
        ("Game", "EnableFastTravel") => set_fast_travel,
        ("Game", "IsFastTravelEnabled" | "IsFastTravelControlsEnabled") => fast_travel_enabled,
        ("Game", "FastTravel") => fast_travel,
        _ => return None,
    })
}

impl crate::Runtime {
    /// The flags now of the map marker `id`; None when it is no marker or
    /// is disabled.
    pub fn map_marker(&self, id: GlobalFormId) -> Option<u8> {
        let mut st = lock(&self.shared);
        if st.is_disabled(id) {
            return None;
        }
        st.marker_flags(id)
    }

    /// Whether no script turned fast travel off.
    pub fn fast_travel_enabled(&self) -> bool {
        !lock(&self.shared).markers.travel_off
    }

    /// Where `Game.FastTravel` asked to go since the last call.
    pub fn take_fast_travel(&mut self) -> Option<GlobalFormId> {
        lock(&self.shared).markers.requested.take()
    }

    /// `OnPlayerFastTravelEnd(hours)` to the player's scripts and the
    /// aliases that hold it.
    pub fn send_fast_travel_end(&mut self, hours: f32) -> usize {
        let me = self.player();
        self.send_event(me, "OnPlayerFastTravelEnd", vec![Value::Float(hours)])
    }

    /// The flags of the marker `id` now, `record` being its record's.
    pub fn map_marker_flags(&self, id: GlobalFormId, record: u8) -> u8 {
        lock(&self.shared).markers.flags(id, record)
    }

    /// For each `(marker, record flags)`, the flags now; None for a marker
    /// that is disabled (enable parents included). One lock for all.
    pub fn map_marker_states(
        &self,
        markers: impl IntoIterator<Item = (GlobalFormId, u8)>,
    ) -> Vec<Option<u8>> {
        let mut st = lock(&self.shared);
        markers
            .into_iter()
            .map(|(id, record)| (!st.is_disabled(id)).then(|| st.markers.flags(id, record)))
            .collect()
    }

    /// The player found the marker: both flags and one more location
    /// discovered; false
    /// when it was found already or is disabled.
    pub fn discover_map_marker(&mut self, id: GlobalFormId, record: u8) -> bool {
        let mut st = lock(&self.shared);
        !st.is_disabled(id) && st.discover_marker(id, record)
    }
}
