//! Music: the music type scripts pushed last (`MusicType.Add`), else the
//! location's (cell, region, worldspace), plays its tracks one after
//! another; a change of type fades the playing track out.
//!
//! Not yet: track conditions, combat music, ducking, cue points and loops
//! inside a track.

use std::sync::Arc;

use sky_audio::{PlayParams, VoiceId};
use sky_loadorder::GlobalFormId;

use super::bank::{MUSIC_CATEGORY, MusicType, SoundBank, Track};
use super::{AudioOut, Rng};

/// Linear gain of music.
pub const MUSIC_VOLUME: f32 = 0.6;
/// Seconds between a track ending and the next (also after a file that
/// failed to play).
const TRACK_GAP: f32 = 1.0;
/// Palettes nested deeper than this are not followed.
const PALETTE_DEPTH: usize = 4;

/// What plays now.
struct Playing {
    kind: Arc<MusicType>,
    voice: Option<VoiceId>,
    /// Seconds of silence left before the next track.
    wait: f32,
    /// Index of the next track for types that keep their order.
    next: usize,
    /// Tracks played of this type.
    played: usize,
}

#[derive(Default)]
pub struct Music {
    /// Types scripts added, the last on top.
    stack: Vec<GlobalFormId>,
    playing: Option<Playing>,
    /// The file of the track playing, for the exit report and tests.
    pub track: Option<String>,
    pub tracks_started: usize,
}

impl Music {
    pub fn add(&mut self, kind: GlobalFormId) {
        self.stack.retain(|k| *k != kind);
        self.stack.push(kind);
    }

    pub fn remove(&mut self, kind: GlobalFormId) {
        self.stack.retain(|k| *k != kind);
    }

    /// The music type playing.
    pub fn current(&self) -> Option<GlobalFormId> {
        self.playing.as_ref().map(|p| p.kind.id)
    }

    /// One frame: `location` is the music type of where the player is.
    pub fn update(
        &mut self,
        out: &mut dyn AudioOut,
        bank: &mut SoundBank,
        rng: &mut Rng,
        location: Option<GlobalFormId>,
        dt: f32,
    ) {
        let want = self.stack.last().copied().or(location);
        if self.current() != want {
            let fade = want
                .and_then(|w| bank.music_type(w))
                .map_or(3.0, |m| m.fade);
            if let Some(v) = self.playing.take().and_then(|p| p.voice) {
                out.stop(v, fade);
            }
            self.track = None;
            self.playing = want.and_then(|w| bank.music_type(w)).map(|kind| Playing {
                kind,
                voice: None,
                wait: 0.0,
                next: 0,
                played: 0,
            });
        }
        let Some(p) = self.playing.as_mut() else {
            return;
        };
        if let Some(v) = p.voice {
            if out.is_active(v) {
                return;
            }
            p.voice = None;
            self.track = None;
            p.wait = TRACK_GAP;
        }
        if p.wait > 0.0 {
            p.wait -= dt;
            return;
        }
        if p.kind.tracks.is_empty() || (p.kind.plays_one() && p.played > 0) {
            return;
        }
        let pick = if p.kind.in_order() {
            let i = p.next % p.kind.tracks.len();
            p.next = i + 1;
            i
        } else {
            rng.below(p.kind.tracks.len())
        };
        p.played += 1;
        let mut track = Some(p.kind.tracks[pick]);
        for _ in 0..PALETTE_DEPTH {
            let Some(t) = track.and_then(|t| bank.track(t)) else {
                p.wait = TRACK_GAP;
                return;
            };
            match &*t {
                Track::Palette { tracks } if !tracks.is_empty() => {
                    track = Some(tracks[rng.below(tracks.len())]);
                }
                Track::Palette { .. } => break,
                Track::Silent { duration } => {
                    p.wait = duration.max(TRACK_GAP);
                    return;
                }
                Track::Single { file, .. } => {
                    p.voice = Some(out.play(
                        file,
                        PlayParams {
                            volume: MUSIC_VOLUME,
                            category: MUSIC_CATEGORY,
                            fade_in: p.kind.fade.min(2.0),
                            ..PlayParams::default()
                        },
                    ));
                    self.track = Some(file.clone());
                    self.tracks_started += 1;
                    return;
                }
            }
        }
        p.wait = TRACK_GAP;
    }
}
