//! The sounds the actors' behavior graphs ask for: an event
//! `SoundPlay.<editor id>` plays that `SNDR` or `SOUN` at the one who
//! moves (CK wiki "Animation Events" lists them for weapon swings, shields
//! and bows); `SoundStop.` cuts it and `SoundRelease.` ends its loop. The
//! names are the game data's.
//!
//! A weapon's draw, sheathe and swing are its record's (`WEAP` `NAM9`,
//! `NAM8`, `TNAM`: xEdit "Equip Sound", "Unequip Sound", "Attack Fail
//! Sound"), on the graph's `weaponDraw`, `weaponSheathe`, `weaponSwing`
//! and `weaponLeftSwing`: the vanilla player graph raises no `SoundPlay`
//! for them with a sword, dagger, mace, war axe, greatsword, warhammer or
//! bow in hand (the iron ones, tried in both views).
//!
//! An event raised again within a tenth of a second is one: the clips raise a swing
//! on two frames in a row.
//!
//! A sound with a loop is played once per actor and follows it, until it is
//! stopped or the actor is gone or dead. A one-shot an event names that
//! starts farther than it can be heard is not started, and a weapon's that
//! loops is not played ([`GameAudio::play_object`]). The mixer has no limit
//! on voices.
//
// TODO(unverified): no public source says whether `SoundRelease` lets the
// loop's last pass finish (here it is cut), nor who hears the `2_` and
// `NPC` events of the paired kill moves (here nobody), whether the
// original plays the attack fail sound when the swing hits (here always),
// nor how soon one event may sound again.

use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;
use sky_audio::VoiceId;
use sky_loadorder::GlobalFormId;

use super::objects::Act;
use super::read::Job;
use super::{AudioOut, GameAudio, MAX_QUEUED, ONE_SHOT_WAIT, play};
use crate::ai::AnimSound;

/// Voices of animation sounds remembered at most, to stop them by.
const MAX_VOICES: usize = 256;
/// Seconds a stopped sound fades over.
const FADE: f32 = 0.05;
/// Seconds within which an actor's same event is the same one.
const AGAIN: f32 = 0.1;

/// What an event asks of a sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueKind {
    Play,
    Stop,
    Release,
    /// The weapon in a hand (the left one, or the right) does `act`.
    Weapon {
        act: Act,
        left: bool,
    },
}

/// What an animation event asks to be heard, if anything, and by what
/// name.
pub fn sound_cue(event: &str) -> Option<(CueKind, &str)> {
    let weapon = [
        ("weaponDraw", Act::Draw, false),
        ("weaponSheathe", Act::Sheathe, false),
        ("weaponSwing", Act::Swing, false),
        ("weaponLeftSwing", Act::Swing, true),
    ];
    if let Some(&(_, act, left)) = weapon.iter().find(|w| event.eq_ignore_ascii_case(w.0)) {
        return Some((CueKind::Weapon { act, left }, event));
    }
    let (head, name) = event.split_once('.')?;
    let kinds = [
        ("SoundPlay", CueKind::Play),
        ("SoundStop", CueKind::Stop),
        ("SoundRelease", CueKind::Release),
    ];
    let kind = kinds.iter().find(|k| head.eq_ignore_ascii_case(k.0))?.1;
    (!name.is_empty()).then_some((kind, name))
}

struct Voice {
    actor: GlobalFormId,
    name: String,
    voice: VoiceId,
    looping: bool,
}

#[derive(Default)]
pub(super) struct Cues {
    /// Every sound by editor id, once read; `asked` until then.
    names: Option<Arc<HashMap<String, GlobalFormId>>>,
    asked: bool,
    /// Sounds whose name or descriptor is being read, with the seconds
    /// they have waited.
    waiting: Vec<(AnimSound, f32)>,
    voices: Vec<Voice>,
    /// What each actor raised lately, and how long ago.
    lately: Vec<(AnimSound, f32)>,
}

impl Cues {
    pub(super) fn reading_names(&self) -> bool {
        self.asked && self.names.is_none()
    }

    pub(super) fn named(&mut self, names: Arc<HashMap<String, GlobalFormId>>) {
        self.names = Some(names);
    }

    /// Nothing of the actors goes on or is still to come.
    pub(super) fn stop_all(&mut self, out: &mut impl AudioOut) {
        for v in self.voices.drain(..) {
            out.stop(v.voice, FADE);
        }
        self.waiting.clear();
        self.lately.clear();
    }
}

impl<O: AudioOut> GameAudio<O> {
    /// One frame of the animations' sounds: `place` says where an actor
    /// sounds from now, for a loop or not (`None`: it is gone; for a loop,
    /// dead too, while a dying one still cries out), `weapon` what its left
    /// or right hand holds, `ear` where the listener is, `dt` the time the
    /// world moved.
    pub fn play_cues(
        &mut self,
        new: Vec<AnimSound>,
        place: &dyn Fn(GlobalFormId, bool) -> Option<Vec3>,
        weapon: &dyn Fn(GlobalFormId, bool) -> Option<GlobalFormId>,
        ear: Vec3,
        dt: f32,
    ) {
        self.stats.cues_raised += new.len() as u64;
        // Ended voices are forgotten; loops follow their actor.
        let out = &mut self.out;
        self.cues.voices.retain(|v| {
            if !out.is_active(v.voice) {
                return false;
            }
            if v.looping {
                let Some(at) = place(v.actor, true) else {
                    out.stop(v.voice, FADE);
                    return false;
                };
                out.set_position(v.voice, at.to_array());
            }
            true
        });
        for (cue, waited) in std::mem::take(&mut self.cues.waiting) {
            if !self.cue(&cue, place, ear) && waited + dt < ONE_SHOT_WAIT {
                self.cues.waiting.push((cue, waited + dt));
            }
        }
        self.cues.lately.retain_mut(|(_, age)| {
            *age += dt;
            *age < AGAIN
        });
        for cue in new {
            if self.cues.lately.iter().any(|(c, _)| *c == cue) {
                continue;
            }
            if self.cues.lately.len() < MAX_VOICES {
                self.cues.lately.push((cue.clone(), 0.0));
            }
            match cue.kind {
                CueKind::Weapon { act, left } => {
                    // A draw or a sheathing with none in that hand is the
                    // other's; a swing of a bare fist is no weapon's.
                    let held = weapon(cue.actor, left).or_else(|| {
                        let other = act != Act::Swing;
                        other.then(|| weapon(cue.actor, !left)).flatten()
                    });
                    if let (Some(at), Some(held)) = (place(cue.actor, false), held) {
                        self.play_object(held, act, at);
                    }
                }
                CueKind::Stop | CueKind::Release => self.stop_cue(&cue),
                CueKind::Play => {
                    if !self.cue(&cue, place, ear) && self.cues.waiting.len() < MAX_QUEUED {
                        self.cues.waiting.push((cue, 0.0));
                    }
                }
            }
        }
    }

    /// Stops what `cue` names: all of it, or only a loop for a release.
    fn stop_cue(&mut self, cue: &AnimSound) {
        let same = |actor, name: &str| actor == cue.actor && name.eq_ignore_ascii_case(&cue.name);
        self.cues.waiting.retain(|(c, _)| !same(c.actor, &c.name));
        // Played again after it, it is heard again.
        self.cues
            .lately
            .retain(|(c, _)| c.kind != CueKind::Play || !same(c.actor, &c.name));
        let out = &mut self.out;
        self.cues.voices.retain(|v| {
            let stop = same(v.actor, &v.name) && (cue.kind == CueKind::Stop || v.looping);
            if stop {
                out.stop(v.voice, FADE);
            }
            !stop
        });
    }

    /// Plays `cue`; false while something of it is being read.
    fn cue(
        &mut self,
        cue: &AnimSound,
        place: &dyn Fn(GlobalFormId, bool) -> Option<Vec3>,
        ear: Vec3,
    ) -> bool {
        let Some(at) = place(cue.actor, false) else {
            return true;
        };
        let Some(names) = &self.cues.names else {
            if !self.cues.asked {
                self.cues.asked = true;
                self.reader.ask(Job::Names);
            }
            return false;
        };
        let Some(&id) = names.get(&cue.name.to_ascii_lowercase()) else {
            return true;
        };
        let Some(def) = self.bank.sound(id) else {
            return false;
        };
        let again = def.looping
            && (self.cues.voices.iter())
                .any(|v| v.actor == cue.actor && v.name.eq_ignore_ascii_case(&cue.name));
        let far = !def.looping && def.attenuation.is_some_and(|a| at.distance(ear) > a.max);
        if again || far || (def.looping && place(cue.actor, true).is_none()) {
            return true;
        }
        let voice = play(
            &mut self.out,
            &mut self.bank,
            &mut self.rng,
            &def,
            Some(at),
            0.0,
        );
        if let Some(voice) = voice {
            self.stats.cues_heard += 1;
            if self.cues.voices.len() >= MAX_VOICES {
                // A loop forgotten could never be stopped.
                let old = self.cues.voices.remove(0);
                if old.looping {
                    self.out.stop(old.voice, FADE);
                }
            }
            self.cues.voices.push(Voice {
                actor: cue.actor,
                name: cue.name.clone(),
                voice,
                looping: def.looping,
            });
        }
        true
    }
}
