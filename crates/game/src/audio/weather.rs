//! The weather's sounds outdoors: its loops (`WTHR` `SNAM` default,
//! precipitation and wind), each as loud as the transition makes it,
//! and the thunder of lightning strikes.

use std::collections::{HashMap, HashSet};

use sky_audio::VoiceId;
use sky_loadorder::GlobalFormId;

use super::bank::{Lookup, SoundBank};
use super::{AudioOut, Rng, play};
use crate::sky::WeatherSounds;

/// Seconds of fade when a weather loop starts or stops.
const WEATHER_FADE: f32 = 2.0;
/// A loop's volume is changed when it moved by more than this.
const VOLUME_STEP: f32 = 0.02;
/// Weather loops playing at most.
const MAX_LOOPS: usize = 8;

#[derive(Default)]
pub struct WeatherAudio {
    /// Playing loops: sound, voice, the gain last set.
    loops: HashMap<GlobalFormId, (VoiceId, f32)>,
    /// Thunder whose sound is still being read.
    waiting: Vec<GlobalFormId>,
    /// Loops whose file would not play: not tried again.
    dead: HashSet<GlobalFormId>,
    pub thunder_played: u64,
}

impl WeatherAudio {
    pub fn loops_playing(&self) -> usize {
        self.loops.len()
    }

    /// One frame of the weather's sounds (`None`: indoors, silent).
    pub fn update(
        &mut self,
        out: &mut dyn AudioOut,
        bank: &mut SoundBank,
        rng: &mut Rng,
        sounds: Option<&WeatherSounds>,
    ) {
        let wanted: &[(GlobalFormId, f32)] = sounds.map_or(&[], |s| &s.loops);
        for (sound, gain) in wanted.iter().take(MAX_LOOPS) {
            if self.dead.contains(sound) {
                continue;
            }
            let Some(def) = bank.sound(*sound) else {
                continue;
            };
            match self.loops.get_mut(sound) {
                Some((v, last)) => {
                    if (gain - *last).abs() > VOLUME_STEP {
                        out.set_volume(*v, def.volume * gain);
                        *last = *gain;
                    }
                }
                None => {
                    let Some(v) = play(out, bank, rng, &def, None, WEATHER_FADE) else {
                        continue;
                    };
                    out.set_volume(v, def.volume * gain);
                    self.loops.insert(*sound, (v, *gain));
                }
            }
        }
        let dead = &mut self.dead;
        self.loops.retain(|s, (v, _)| {
            if !out.is_active(*v) {
                dead.insert(*s);
                return false;
            }
            let keep = wanted.iter().take(MAX_LOOPS).any(|w| w.0 == *s);
            if !keep {
                out.stop(*v, WEATHER_FADE);
            }
            keep
        });
        let thunder = sounds.map_or(&[][..], |s| &s.thunder);
        let mut waiting = std::mem::take(&mut self.waiting);
        waiting.extend(thunder);
        for t in waiting {
            match bank.lookup_sound(t) {
                Lookup::Ready(def) => {
                    if play(out, bank, rng, &def, None, 0.0).is_some() {
                        self.thunder_played += 1;
                    }
                }
                Lookup::Pending if self.waiting.len() < MAX_LOOPS => self.waiting.push(t),
                _ => {}
            }
        }
    }

    /// Stops every loop.
    pub fn stop_all(&mut self, out: &mut dyn AudioOut) {
        for (_, (v, _)) in self.loops.drain() {
            out.stop(v, WEATHER_FADE);
        }
    }
}
