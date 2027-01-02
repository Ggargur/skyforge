//! Music, after the Creation Kit's description of music types: the
//! types that may play are the ones scripts added (`MusicType.Add`), the
//! combat type while the player is attacked and the location's (cell,
//! region, worldspace); the one of the lowest priority number plays, a
//! newer one winning a tie.
//!
//! - A type that *ducks* plays over the track playing, which goes on
//!   lowered by the type's ducking until the type is done.
//! - Otherwise a change waits for the playing track's next cue point
//!   (`MUST` `FNAM`), where the track's finale (`BNAM`) plays as it
//!   fades; an *abrupt* type, or a track without cue points ahead, is
//!   replaced at once.
//! - A type that *does not queue* is dropped when added while another
//!   wins; a type that *plays one selection* leaves the stack after one
//!   track.
//! - A track plays only when its conditions pass on the player (day and
//!   night tracks, dragon fights); a track's loop region (`LNAM`) is
//!   played again as many times as it says.
//!
//! Guesses: where in a track the playing position is (counted from the
//! frames the track is heard, not read back from the mixer), the fade of
//! a track cut at a cue point, and the seconds between tracks.

use std::sync::Arc;

use sky_audio::{LoopRegion, PlayParams, VoiceId};
use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;

use super::bank::{
    Lookup, MUSIC_CATEGORY, MusicType, SingleTrack, SoundBank, Track, TrackKind, db_to_gain,
};
use super::{AudioOut, Rng};

/// Linear gain of music.
pub const MUSIC_VOLUME: f32 = 0.6;
/// Seconds between a track ending and the next (also after a file that
/// failed to play).
const TRACK_GAP: f32 = 1.0;
/// Palettes nested deeper than this are not followed.
const PALETTE_DEPTH: usize = 4;
/// Seconds a track cut at a cue point fades over (its finale takes over).
const CUE_FADE: f32 = 0.5;
/// Script types kept at most (the oldest dropped).
const MAX_STACK: usize = 16;
/// Tracks (palettes' included) looked at in one frame, at most.
const MAX_TRIES: usize = 64;

/// What the music hears of the game each frame.
pub struct MusicInput<'a> {
    /// The music type of where the player is.
    pub location: Option<GlobalFormId>,
    /// The combat music type, while the player is in combat.
    pub combat: Option<GlobalFormId>,
    /// Whether a track's conditions pass on the player.
    pub pass: &'a dyn Fn(&[Cond]) -> bool,
    pub dt: f32,
}

/// A type a script added.
struct Pushed {
    id: GlobalFormId,
    /// Not yet weighed against the others (see
    /// [`MusicType::does_not_queue`]).
    fresh: bool,
}

/// A type playing (or ducked).
struct Playing {
    kind: Arc<MusicType>,
    voice: Option<VoiceId>,
    /// The file track `voice` plays.
    track: Option<SingleTrack>,
    /// Seconds of the track heard.
    elapsed: f32,
    /// Seconds of silence left before the next track.
    wait: f32,
    /// Index of the next track for types that keep their order.
    next: usize,
    /// Tracks played of this type.
    played: usize,
    /// A finale to let end before the first track.
    finale: Option<VoiceId>,
}

impl Playing {
    fn new(kind: Arc<MusicType>, finale: Option<VoiceId>) -> Playing {
        Playing {
            kind,
            voice: None,
            track: None,
            elapsed: 0.0,
            wait: 0.0,
            next: 0,
            played: 0,
            finale,
        }
    }

    /// Whether a cue point of the track playing is still ahead.
    fn cue_ahead(&self) -> bool {
        let (Some(_), Some(t)) = (self.voice, &self.track) else {
            return false;
        };
        let pos = file_position(self.elapsed, t.loop_region);
        let looping = t
            .loop_region
            .is_some_and(|r| self.elapsed < r.end + r.count as f32 * (r.end - r.begin));
        t.cues.iter().any(|c| *c > pos) || (looping && !t.cues.is_empty())
    }
}

/// Where in its file a track is after `elapsed` seconds heard, its loop
/// region played again `count` times.
pub fn file_position(elapsed: f32, region: Option<LoopRegion>) -> f32 {
    let Some(r) = region.filter(|r| r.end > r.begin) else {
        return elapsed;
    };
    if elapsed <= r.end {
        return elapsed;
    }
    let len = r.end - r.begin;
    let extra = elapsed - r.end;
    if extra < r.count as f32 * len {
        r.begin + extra % len
    } else {
        elapsed - r.count as f32 * len
    }
}

/// Whether going from `from` to `to` in the file passed cue `cue` (a
/// jump back is a pass through the loop's end).
fn crossed(from: f32, to: f32, cue: f32) -> bool {
    if to >= from {
        cue > from && cue <= to
    } else {
        cue > from || cue <= to
    }
}

/// A track picked to play.
enum Picked {
    File(SingleTrack),
    Silence(f32),
    /// Nothing may play.
    None,
    /// A record is being read: try again next frame.
    Pending,
}

#[derive(Default)]
pub struct Music {
    /// Types scripts added, the last on top.
    stack: Vec<Pushed>,
    playing: Option<Playing>,
    /// The type a ducking type plays over.
    under: Vec<Playing>,
    /// The type that takes over at the playing track's next cue point.
    switch_to: Option<GlobalFormId>,
    /// The location's music of the last frame.
    located: Option<GlobalFormId>,
    /// The file of the track playing, for the exit report and tests.
    pub track: Option<String>,
    pub tracks_started: usize,
    pub finales_started: usize,
}

impl Music {
    pub fn add(&mut self, kind: GlobalFormId) {
        self.stack.retain(|k| k.id != kind);
        self.stack.push(Pushed {
            id: kind,
            fresh: true,
        });
        if self.stack.len() > MAX_STACK {
            self.stack.remove(0);
        }
    }

    pub fn remove(&mut self, kind: GlobalFormId) {
        self.stack.retain(|k| k.id != kind);
    }

    /// The last frame's location music, while anything still plays: what
    /// goes on while the next place is being read.
    pub(crate) fn location_held(&self) -> Option<GlobalFormId> {
        self.playing.as_ref().and(self.located)
    }

    /// Stops the music and forgets the types scripts added; the next frame
    /// picks again from where the player is.
    pub fn forget_game(&mut self, out: &mut dyn AudioOut) {
        for p in self.playing.take().into_iter().chain(self.under.drain(..)) {
            stop(out, &p, p.kind.fade);
        }
        self.stack.clear();
        self.switch_to = None;
        self.track = None;
        self.located = None;
    }

    /// The music type playing.
    pub fn current(&self) -> Option<GlobalFormId> {
        self.playing.as_ref().map(|p| p.kind.id)
    }

    /// The music type ducked last, under the one playing.
    pub fn ducked(&self) -> Option<GlobalFormId> {
        self.under.last().map(|p| p.kind.id)
    }

    /// The type that takes over at the next cue point.
    pub fn switching_to(&self) -> Option<GlobalFormId> {
        self.switch_to
    }

    /// The type that should play: the lowest priority number among the
    /// types that may play (a newer script type, then combat, then the
    /// location winning ties). Drops fresh types that do not queue and
    /// lose.
    fn choose(&mut self, bank: &mut SoundBank, input: &MusicInput<'_>) -> Option<Arc<MusicType>> {
        let mut best: Option<(u16, usize, Arc<MusicType>)> = None;
        let mut consider = |bank: &mut SoundBank, id: GlobalFormId, rank: usize| {
            if let Lookup::Ready(t) = bank.lookup_music_type(id)
                && best
                    .as_ref()
                    .is_none_or(|(p, r, _)| (t.priority, usize::MAX - rank) < (*p, usize::MAX - r))
            {
                best = Some((t.priority, rank, t));
            }
        };
        if let Some(l) = input.location {
            consider(bank, l, 0);
        }
        if let Some(c) = input.combat {
            consider(bank, c, 1);
        }
        for (i, p) in self.stack.iter().enumerate() {
            consider(bank, p.id, 2 + i);
        }
        let best = best.map(|b| b.2);
        let winner = best.as_ref().map(|b| b.id);
        let mut dropped = Vec::new();
        for p in self.stack.iter_mut().filter(|p| p.fresh) {
            let Some(t) = bank.lookup_music_type(p.id).ready() else {
                continue;
            };
            p.fresh = false;
            if Some(p.id) != winner && t.does_not_queue() {
                dropped.push(p.id);
            }
        }
        self.stack.retain(|p| !dropped.contains(&p.id));
        best
    }

    /// One frame.
    pub fn update(
        &mut self,
        out: &mut dyn AudioOut,
        bank: &mut SoundBank,
        rng: &mut Rng,
        input: &MusicInput<'_>,
    ) {
        let want = self.choose(bank, input);
        self.located = input.location;
        // A ducked type that may no longer play stops.
        let may = |id: GlobalFormId| {
            input.location == Some(id)
                || input.combat == Some(id)
                || self.stack.iter().any(|p| p.id == id)
        };
        self.under.retain(|u| {
            let keep = may(u.kind.id);
            if !keep {
                stop(out, u, u.kind.fade);
            }
            keep
        });
        let dt = input.dt;
        // Hear the track: where it was and is.
        let mut cue_passed = false;
        if let Some(p) = self.playing.as_mut()
            && let Some(v) = p.voice
            && out.is_active(v)
        {
            let region = p.track.as_ref().and_then(|t| t.loop_region);
            let from = file_position(p.elapsed, region);
            p.elapsed += dt;
            let to = file_position(p.elapsed, region);
            cue_passed = p
                .track
                .as_ref()
                .is_some_and(|t| t.cues.iter().any(|c| crossed(from, to, *c)));
        }
        match (want, self.current()) {
            (None, Some(_)) => {
                self.switch_to = None;
                if let Some(p) = self.playing.take() {
                    stop(out, &p, p.kind.fade);
                }
                for u in self.under.drain(..) {
                    stop(out, &u, u.kind.fade);
                }
                self.track = None;
            }
            (Some(w), cur) if cur != Some(w.id) => {
                let now = cur.is_none()
                    || w.abrupt()
                    || self.ducks_the_playing(&w)
                    || !self.playing.as_ref().is_some_and(Playing::cue_ahead);
                if now {
                    self.take_over(out, w, false);
                } else if cue_passed {
                    self.take_over(out, w, true);
                } else {
                    self.switch_to = Some(w.id);
                }
            }
            _ => self.switch_to = None,
        }
        self.play_tracks(out, bank, rng, input);
    }

    /// `w` takes over from the type playing: ducks it, or ends it (with
    /// its track's finale at a cue point).
    fn take_over(&mut self, out: &mut dyn AudioOut, w: Arc<MusicType>, at_cue: bool) {
        self.switch_to = None;
        // A type ducked before comes back where it is.
        let back = self.under.iter().position(|u| u.kind.id == w.id);
        let duck = !at_cue && back.is_none() && self.ducks_the_playing(&w);
        let mut finale = None;
        if let Some(old) = self.playing.take() {
            if duck {
                if let Some(v) = old.voice {
                    out.set_volume(v, MUSIC_VOLUME * db_to_gain(w.ducking));
                }
                self.under.push(old);
                self.playing = Some(Playing::new(w, None));
                self.track = None;
                return;
            }
            let fade = if at_cue {
                CUE_FADE
            } else {
                old.track.as_ref().map_or(0.0, |t| t.fade_out).max(w.fade)
            };
            stop(out, &old, fade);
            if at_cue && let Some(f) = old.track.as_ref().and_then(|t| t.finale.clone()) {
                finale = Some(out.play(
                    &f,
                    PlayParams {
                        volume: MUSIC_VOLUME,
                        category: MUSIC_CATEGORY,
                        ..PlayParams::default()
                    },
                ));
                self.finales_started += 1;
            }
        }
        self.track = None;
        if let Some(i) = back {
            let mut u = self.under.remove(i);
            if let Some(v) = u.voice {
                out.set_volume(v, MUSIC_VOLUME);
                self.track = u.track.as_ref().map(|t| t.file.clone());
            }
            u.finale = finale;
            self.playing = Some(u);
        } else {
            self.playing = Some(Playing::new(w, finale));
        }
    }

    /// Whether `w` plays over the track playing, which is ducked: a type
    /// that ducks, with nothing ducked yet or with the higher priority (CK
    /// wiki, Music Type, "Ducks Current Track": a track of higher priority
    /// added to one playing ducks that one, as a learnt word's does the
    /// combat music).
    fn ducks_the_playing(&self, w: &MusicType) -> bool {
        w.ducks()
            && (self.under.is_empty()
                || self
                    .playing
                    .as_ref()
                    .is_some_and(|p| p.voice.is_some() && w.priority < p.kind.priority))
    }

    /// Starts the next track of the type playing when its last ended.
    fn play_tracks(
        &mut self,
        out: &mut dyn AudioOut,
        bank: &mut SoundBank,
        rng: &mut Rng,
        input: &MusicInput<'_>,
    ) {
        let Some(p) = self.playing.as_mut() else {
            return;
        };
        if let Some(f) = p.finale {
            if out.is_active(f) {
                return;
            }
            p.finale = None;
        }
        if let Some(v) = p.voice {
            if out.is_active(v) {
                return;
            }
            p.voice = None;
            p.track = None;
            self.track = None;
            p.wait = TRACK_GAP;
            // A type that plays one selection is done.
            if p.kind.plays_one() {
                let id = p.kind.id;
                self.stack.retain(|s| s.id != id);
            }
            // A change waiting for a cue point happens now.
            if self.switch_to.is_some() {
                self.switch_to = None;
                if let Some(old) = self.playing.take() {
                    stop(out, &old, 0.0);
                }
                return;
            }
        }
        if p.wait > 0.0 {
            p.wait -= input.dt;
            return;
        }
        if p.kind.tracks.is_empty() || (p.kind.plays_one() && p.played > 0) {
            return;
        }
        let n = p.kind.tracks.len();
        let start = if p.kind.in_order() {
            p.next % n
        } else {
            rng.below(n)
        };
        let mut budget = MAX_TRIES;
        for k in 0..n {
            if budget == 0 {
                // Looked at enough for a frame: go on in the next.
                return;
            }
            let i = (start + k) % n;
            match pick(bank, rng, input.pass, p.kind.tracks[i], 0, &mut budget) {
                Picked::Pending => return,
                Picked::None => continue,
                Picked::Silence(d) => {
                    p.next = i + 1;
                    p.played += 1;
                    p.wait = d.max(TRACK_GAP);
                    return;
                }
                Picked::File(t) => {
                    p.next = i + 1;
                    p.played += 1;
                    p.voice = Some(out.play(
                        &t.file,
                        PlayParams {
                            volume: MUSIC_VOLUME,
                            category: MUSIC_CATEGORY,
                            fade_in: p.kind.fade.min(2.0),
                            loop_region: t.loop_region,
                            ..PlayParams::default()
                        },
                    ));
                    p.elapsed = 0.0;
                    self.track = Some(t.file.clone());
                    p.track = Some(t);
                    self.tracks_started += 1;
                    return;
                }
            }
        }
        // Nothing may play now: look again after a gap.
        p.wait = TRACK_GAP;
        if p.kind.plays_one() {
            p.played += 1;
            let id = p.kind.id;
            self.stack.retain(|s| s.id != id);
        }
    }
}

/// Stops a type's voices.
fn stop(out: &mut dyn AudioOut, p: &Playing, fade: f32) {
    for v in [p.voice, p.finale].into_iter().flatten() {
        out.stop(v, fade);
    }
}

/// The file or silence `id` plays: itself, or one of its palette's
/// tracks whose conditions pass. Each track looked at spends one of
/// `budget`.
fn pick(
    bank: &mut SoundBank,
    rng: &mut Rng,
    pass: &dyn Fn(&[Cond]) -> bool,
    id: GlobalFormId,
    depth: usize,
    budget: &mut usize,
) -> Picked {
    if *budget == 0 {
        return Picked::None;
    }
    *budget -= 1;
    let t: Arc<Track> = match bank.lookup_track(id) {
        Lookup::Ready(t) => t,
        Lookup::Pending => return Picked::Pending,
        Lookup::Missing => return Picked::None,
    };
    if !t.conditions.is_empty() && !pass(&t.conditions) {
        return Picked::None;
    }
    match &t.kind {
        TrackKind::Single(s) => Picked::File(s.clone()),
        TrackKind::Silent { duration } => Picked::Silence(*duration),
        TrackKind::Palette { tracks } if depth < PALETTE_DEPTH && !tracks.is_empty() => {
            let n = tracks.len();
            let start = rng.below(n);
            for k in 0..n {
                if *budget == 0 {
                    break;
                }
                match pick(bank, rng, pass, tracks[(start + k) % n], depth + 1, budget) {
                    Picked::None => continue,
                    other => return other,
                }
            }
            Picked::None
        }
        TrackKind::Palette { .. } => Picked::None,
    }
}
