//! The player's own marker on the world map: at most one, placed, moved and
//! removed there (the game's `sPlayerSetMarkerName`, "Custom Destination")
//! and saved.

use sky_loadorder::GlobalFormId;

use crate::natives::lock;

/// The farthest a coordinate of the marker may be, past any worldspace.
const MAX_COORDINATE: f32 = 1.0e7;

/// Where the player's marker stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerMarker {
    /// The worldspace whose map it was placed on.
    pub space: GlobalFormId,
    pub position: [f32; 3],
}

impl PlayerMarker {
    /// Whether a save may hold this: what a decoder refuses.
    pub fn check(&self) -> Result<(), String> {
        let near = |v: &f32| v.abs() <= MAX_COORDINATE;
        if !self.position.iter().all(near) {
            return Err(format!("player marker at {:?}", self.position));
        }
        Ok(())
    }
}

impl crate::Runtime {
    pub fn player_marker(&self) -> Option<PlayerMarker> {
        lock(&self.shared).player_marker
    }

    /// Places, moves or (None) removes the marker; one out of
    /// [`PlayerMarker::check`]'s bounds changes nothing.
    pub fn set_player_marker(&mut self, marker: Option<PlayerMarker>) {
        if marker.is_none_or(|m| m.check().is_ok()) {
            lock(&self.shared).player_marker = marker;
        }
    }
}
