//! Map markers in the session: discovery each frame the world runs, and
//! the compass's markers (see [`crate::map_markers`]). Nothing is kept
//! between frames: what was found is the runtime's.

use glam::Vec3;
use sky_ui::CompassMarker;
use sky_world::MapMarkers;

use super::Mode;
use super::Session;
use crate::audio::AudioOut;
use crate::travel::SpaceKey;

impl<A: AudioOut> Session<A> {
    /// Where the player is for the markers: its feet (the camera when
    /// flying).
    fn marker_place(&self) -> Vec3 {
        match self.rig.mode() {
            Mode::Walk => self.rig.player().feet(),
            Mode::Fly => self.camera.position,
        }
    }

    /// The markers of the space the player is in: none indoors, or before
    /// the loader has read them.
    fn markers_here(&self) -> Option<&MapMarkers> {
        match self.travel.current() {
            SpaceKey::Exterior(world) => Some(self.world.map_markers_ready(world)?),
            SpaceKey::Interior(_) => None,
        }
    }

    /// The player finds what it stands in. Not while a trip or a load is
    /// under way: the space, the player and the runtime may not be of one
    /// game then.
    pub(super) fn discover_markers(&mut self) {
        if self.travel.is_waiting() || self.saves.flow.is_loading() {
            return;
        }
        let at = self.marker_place();
        let SpaceKey::Exterior(world) = self.travel.current() else {
            return;
        };
        let Some(markers) = self.world.map_markers_ready(world) else {
            return;
        };
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        for m in self.marker_rules.discover(rt, markers, at) {
            let name = self
                .names
                .as_ref()
                .and_then(|n| n.full(&self.world, m.id))
                .unwrap_or_default();
            let line = match &self.discovered_text {
                Some(t) if t.contains("%s") => {
                    sky_ui::item_menu::printf(t, std::slice::from_ref(&name))
                }
                Some(t) => format!("{name} {t}"),
                None => name,
            };
            eprintln!("map: {line}");
            if let Some(ui) = self.ui.as_mut() {
                ui.discovered(&line);
            }
        }
    }

    /// The quest markers, for the compass. None while a trip or a load is
    /// under way, as for discovery.
    pub(super) fn quest_compass(&mut self) -> Vec<CompassMarker> {
        if self.travel.is_waiting() || self.saves.flow.is_loading() {
            return Vec::new();
        }
        let at = self.marker_place();
        let (SpaceKey::Interior(here) | SpaceKey::Exterior(here)) = self.travel.current();
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return Vec::new();
        };
        self.quest_markers.compass(&self.world, rt, here, at)
    }

    /// Everything on the compass now: the places near, then over them the
    /// quests' markers and the player's own.
    pub fn hud_compass(&mut self) -> Vec<CompassMarker> {
        let mut markers = self.compass_markers();
        markers.extend(self.quest_compass());
        markers
    }

    /// The ways to quest targets the compass keeps.
    pub fn quest_ways_known(&self) -> usize {
        self.quest_markers.known()
    }

    /// What the compass shows of the markers near.
    pub(super) fn compass_markers(&self) -> Vec<CompassMarker> {
        let (Some(markers), Some(rt)) = (
            self.markers_here(),
            self.scripts.as_ref().and_then(|s| s.host.runtime()),
        ) else {
            return Vec::new();
        };
        self.marker_rules.compass(rt, markers, self.marker_place())
    }
}
