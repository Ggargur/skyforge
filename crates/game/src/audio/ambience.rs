//! Ambient sound: the looping sound markers and placed objects near the
//! listener, the ambient loop of the acoustic space the listener is in, and
//! the region sounds of the exterior cell the player stands in.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::Vec3;
use sky_audio::{ReverbParams, VoiceId};
use sky_loadorder::GlobalFormId;

use super::bank::SoundBank;
use super::read::{CellSounds, Emitter};
use super::{AudioOut, Rng, play};

/// A marker starts this far inside its sound's audible range and stops
/// this far outside it.
const HYSTERESIS: f32 = 256.0;
/// Seconds of fade when an ambient loop starts or stops.
const AMBIENT_FADE: f32 = 1.5;
/// Region one-shots roll their chance every this many seconds (a guess).
const REGION_ROLL: f32 = 10.0;
/// The weather class region sounds play in when the weather has none.
pub const DEFAULT_CLASS: u32 = sky_records::sound::REGION_SOUND_PLEASANT;
/// Region one-shots play this far from the listener (a guess).
const REGION_SPOT: (f32, f32) = (512.0, 1536.0);

#[derive(Default)]
pub struct Ambience {
    /// The shown cells' sounds.
    cells: HashMap<GlobalFormId, Arc<CellSounds>>,
    /// Playing markers by reference.
    markers: HashMap<GlobalFormId, VoiceId>,
    /// Markers whose loop ended on its own (its file failed): not retried.
    dead: HashSet<GlobalFormId>,
    /// The acoustic space's loop (`SNDR`, voice).
    space: Option<(GlobalFormId, VoiceId)>,
    /// Region loops by `SNDR`.
    region: HashMap<GlobalFormId, VoiceId>,
    roll: f32,
    /// The reverb of the acoustic space the listener is in.
    pub reverb: Option<ReverbParams>,
    /// The weather class as region sound flags (0: [`DEFAULT_CLASS`]).
    pub weather_class: u32,
}

impl Ambience {
    pub fn add_cell(&mut self, sounds: Arc<CellSounds>) {
        self.cells.insert(sounds.cell, sounds);
    }

    pub fn has_cell(&self, cell: GlobalFormId) -> bool {
        self.cells.contains_key(&cell)
    }

    pub fn cell(&self, cell: GlobalFormId) -> Option<&Arc<CellSounds>> {
        self.cells.get(&cell)
    }

    /// Forgets the cells not in `shown`.
    pub fn keep_cells(&mut self, shown: &[GlobalFormId]) {
        self.cells.retain(|c, _| shown.contains(c));
    }

    pub fn markers_playing(&self) -> usize {
        self.markers.len()
    }

    /// The acoustic space loop playing.
    pub fn space_loop(&self) -> Option<GlobalFormId> {
        self.space.map(|s| s.0)
    }

    pub fn region_loops(&self) -> usize {
        self.region.len()
    }

    /// One frame at listener position `ear`; `here` is the cell the
    /// player is in.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        out: &mut dyn AudioOut,
        bank: &mut SoundBank,
        rng: &mut Rng,
        ear: Vec3,
        here: Option<GlobalFormId>,
        dt: f32,
        off: &dyn Fn(&Emitter) -> bool,
    ) {
        self.update_markers(out, bank, rng, ear, off);
        // The acoustic space: a placed one around the listener, else the
        // cell's.
        let here_sounds = here.and_then(|h| self.cells.get(&h)).cloned();
        let placed = self
            .cells
            .values()
            .flat_map(|c| &c.spaces)
            .find(|s| s.contains(ear))
            .map(|s| (s.ambient, s.reverb));
        let (ambient, reverb) = match placed {
            Some(a) => a,
            None => here_sounds
                .as_ref()
                .map_or((None, None), |c| (c.ambient, c.reverb)),
        };
        self.reverb = reverb;
        if self.space.map(|s| s.0) != ambient {
            if let Some((_, v)) = self.space.take() {
                out.stop(v, AMBIENT_FADE);
            }
            self.space = ambient.and_then(|a| {
                let def = bank.sound(a)?;
                let v = play(out, bank, rng, &def, None, AMBIENT_FADE)?;
                Some((a, v))
            });
        }
        self.update_region(out, bank, rng, ear, here_sounds.as_deref(), dt);
    }

    fn update_markers(
        &mut self,
        out: &mut dyn AudioOut,
        bank: &mut SoundBank,
        rng: &mut Rng,
        ear: Vec3,
        off: &dyn Fn(&Emitter) -> bool,
    ) {
        let mut near: HashSet<GlobalFormId> = HashSet::new();
        for e in self.cells.values().flat_map(|c| &c.emitters) {
            let Some(def) = bank.sound(e.sound) else {
                continue;
            };
            // Only loops play from markers: what starts one-shots on them
            // is not known yet.
            if !def.looping {
                continue;
            }
            let range = def.attenuation.map_or(f32::INFINITY, |a| a.max);
            let d = e.position.distance(ear);
            if self.dead.contains(&e.reference) {
                continue;
            }
            let playing = self.markers.get(&e.reference).copied();
            let keep = match playing {
                Some(_) => d <= range + HYSTERESIS,
                None => d <= range - HYSTERESIS.min(range * 0.5),
            };
            // Asked of those in range only.
            if !keep || off(e) {
                continue;
            }
            near.insert(e.reference);
            if playing.is_none()
                && let Some(v) = play(out, bank, rng, &def, Some(e.position), AMBIENT_FADE)
            {
                self.markers.insert(e.reference, v);
            }
        }
        let dead = &mut self.dead;
        self.markers.retain(|r, v| {
            if !out.is_active(*v) {
                dead.insert(*r);
                return false;
            }
            let keep = near.contains(r);
            if !keep {
                out.stop(*v, AMBIENT_FADE);
            }
            keep
        });
    }

    fn update_region(
        &mut self,
        out: &mut dyn AudioOut,
        bank: &mut SoundBank,
        rng: &mut Rng,
        ear: Vec3,
        here: Option<&CellSounds>,
        dt: f32,
    ) {
        let class = match self.weather_class {
            0 => DEFAULT_CLASS,
            c => c,
        };
        let sounds = here.map(|c| c.region_sounds.as_slice()).unwrap_or_default();
        // A sound without a class plays in every weather.
        let sounds = sounds
            .iter()
            .filter(|s| s.flags & 0xF == 0 || s.flags & class != 0);
        let mut wanted = Vec::new();
        self.roll += dt;
        let roll = self.roll >= REGION_ROLL;
        if roll {
            self.roll = 0.0;
        }
        for s in sounds {
            let Some(def) = bank.sound(s.sound) else {
                continue;
            };
            if def.looping {
                wanted.push(s.sound);
                if !self.region.contains_key(&s.sound)
                    && let Some(v) = play(out, bank, rng, &def, None, AMBIENT_FADE)
                {
                    self.region.insert(s.sound, v);
                }
            } else if roll && rng.unit() < s.chance {
                let angle = rng.unit() * std::f32::consts::TAU;
                let r = REGION_SPOT.0 + rng.unit() * (REGION_SPOT.1 - REGION_SPOT.0);
                let at = ear + Vec3::new(angle.cos() * r, angle.sin() * r, 0.0);
                play(out, bank, rng, &def, Some(at), 0.0);
            }
        }
        self.region.retain(|s, v| {
            let keep = wanted.contains(s);
            if !keep {
                out.stop(*v, AMBIENT_FADE);
            }
            keep
        });
    }

    /// Stops everything (leaving the space).
    pub fn stop_all(&mut self, out: &mut dyn AudioOut) {
        for (_, v) in self.markers.drain() {
            out.stop(v, AMBIENT_FADE);
        }
        for (_, v) in self.region.drain() {
            out.stop(v, AMBIENT_FADE);
        }
        if let Some((_, v)) = self.space.take() {
            out.stop(v, AMBIENT_FADE);
        }
    }
}
