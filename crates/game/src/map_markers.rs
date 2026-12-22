//! Map markers in play: the player discovers one by coming within its
//! radius, and the compass shows those near.
//!
//! Each frame only the markers of the grid cells around the player are
//! looked at ([`MapMarkers::near`]).
//!
//! # Rules
//!
//! - Discovery: the player is within the marker's `XRDS` radius (3D), or
//!   `iMapMarkerRevealDistance` for a marker without one. Then "Discovered"
//!   (`sDiscoveredText`) and the marker's name, and a discovery music type.
//!   No experience ([`sky_runtime::markers`]).
//! - Compass: a discovered marker (travel open) shows its icon within
//!   `fHUDCompassLocationMaxDist`; another shows its outline within
//!   `iMapMarkerVisibleDistance`, fading from
//!   `iMapMarkerFadeStartDistance`. A disabled marker does neither.
//!
//! TODO(unverified): no public source says which distance is which (the
//! settings' names are all there is), whether the radius is a sphere, what
//! a marker without `XRDS` uses, or which music type each marker type
//! plays (here by the types' names: the holds' capitals the city's, towns
//! and settlements the town's, caves, forts and ruins the dungeon's, the
//! rest the generic one).

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::sound::Musc;
use sky_runtime::Runtime;
use sky_ui::{CompassMarker, marker_frame};
use sky_world::settings::raw_settings;
use sky_world::{MapMarker, MapMarkers, World};

/// Markers on the compass at most (the nearest).
const MAX_SHOWN: usize = 64;
/// The farthest any setting is taken to.
const FARTHEST: f32 = 100_000.0;

/// The music type editor ids of a discovery.
const MUSIC: [&str; 4] = [
    "MUSDiscoveryCity",
    "MUSDiscoveryTown",
    "MUSDiscoveryDungeon",
    "MUSDiscoveryGeneric",
];

/// Which of [`MUSIC`] a marker of `kind` (`TNAM`) plays.
fn music_of(kind: u8) -> usize {
    match kind {
        1 | 35..=52 => 0,
        2 | 3 => 1,
        4 | 6..=8 => 2,
        _ => 3,
    }
}

/// The settings and records the rules read, once.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkerRules {
    pub reveal: f32,
    pub visible: f32,
    pub fade_start: f32,
    pub compass_max: f32,
    music: [Option<GlobalFormId>; 4],
}

impl MarkerRules {
    /// Reads the settings (vanilla's values when a load order sets none)
    /// and finds the discovery music. Not for the frame thread.
    pub fn load(world: &World<'_>) -> MarkerRules {
        let values = raw_settings(
            world,
            &[
                "iMapMarkerRevealDistance",
                "iMapMarkerVisibleDistance",
                "iMapMarkerFadeStartDistance",
                "fHUDCompassLocationMaxDist",
            ],
        );
        let int = |i: usize, default: i32| {
            let v = values[i].map_or(default, i32::from_le_bytes);
            (v.max(0) as f32).min(FARTHEST)
        };
        let max = values[3].map_or(20_000.0, f32::from_le_bytes);
        let mut music = [None; 4];
        for id in world.ids_with_signature(*b"MUSC") {
            let which = world
                .with_record(id, |info, body| {
                    let m = Musc::decode(body, info.localized).ok()?;
                    MUSIC.iter().position(|e| m.edid.eq_ignore_ascii_case(e))
                })
                .and_then(|r| r.ok())
                .flatten();
            if let Some(i) = which {
                music[i] = Some(id);
            }
        }
        MarkerRules {
            reveal: int(0, 1000),
            visible: int(1, 12_500),
            fade_start: int(2, 10_000),
            compass_max: if max.is_finite() {
                max.clamp(0.0, FARTHEST)
            } else {
                0.0
            },
            music,
        }
    }

    /// The music type a discovery of a marker of `kind` plays.
    pub fn music(&self, kind: u8) -> Option<GlobalFormId> {
        self.music[music_of(kind)]
    }

    /// The player stands at `at` (feet): the markers found by that, each
    /// once, with their music asked for.
    pub fn discover(&self, rt: &mut Runtime, markers: &MapMarkers, at: Vec3) -> Vec<MapMarker> {
        if !at.is_finite() {
            return Vec::new();
        }
        let range = markers.max_radius().max(self.reveal);
        let mut found = Vec::new();
        for m in markers.near([at.x, at.y], range) {
            let radius = m.radius.unwrap_or(self.reveal);
            if Vec3::from(m.position).distance_squared(at) <= radius * radius
                && rt.discover_map_marker(m.id, m.flags)
            {
                found.push(*m);
            }
        }
        for m in &found {
            if let Some(music) = self.music(m.kind) {
                rt.add_music(music);
            }
        }
        found
    }

    /// The compass's markers for a player at `at`, the nearest last (drawn
    /// over the rest).
    pub fn compass(&self, rt: &Runtime, markers: &MapMarkers, at: Vec3) -> Vec<CompassMarker> {
        if !at.is_finite() {
            return Vec::new();
        }
        let range = self.compass_max.max(self.visible);
        let near: Vec<(f32, &MapMarker)> = markers
            .near([at.x, at.y], range)
            .map(|m| {
                let (dx, dy) = (m.position[0] - at.x, m.position[1] - at.y);
                (dx.hypot(dy), m)
            })
            .filter(|(d, _)| *d <= range)
            .collect();
        let states = rt.map_marker_states(near.iter().map(|(_, m)| (m.id, m.flags)));
        let mut shown: Vec<(f32, CompassMarker)> = near
            .iter()
            .zip(states)
            .filter_map(|(&(distance, m), flags)| {
                let found = flags? & sky_records::world::MAP_MARKER_CAN_TRAVEL != 0;
                let alpha = if found {
                    (distance <= self.compass_max).then_some(1.0)?
                } else {
                    (distance < self.visible).then(|| {
                        let fade = (self.visible - self.fade_start).max(1.0);
                        ((self.visible - distance) / fade).min(1.0)
                    })?
                };
                let bearing = (m.position[0] - at.x)
                    .atan2(m.position[1] - at.y)
                    .to_degrees()
                    .rem_euclid(360.0);
                let marker = CompassMarker {
                    bearing,
                    alpha,
                    frame: marker_frame(m.kind, found)?,
                };
                Some((distance, marker))
            })
            .collect();
        shown.sort_by(|a, b| b.0.total_cmp(&a.0));
        let skip = shown.len().saturating_sub(MAX_SHOWN);
        shown.into_iter().skip(skip).map(|(_, m)| m).collect()
    }
}

