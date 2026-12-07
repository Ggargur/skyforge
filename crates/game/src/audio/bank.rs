//! Sound records resolved for playing: `SOUN` and `SNDR` to a
//! [`SoundDef`], `SNCT` category chains, `MUSC` music types and `MUST`
//! tracks. Read on demand from the [`World`] and kept.
//!
//! Field meanings are from UESP and the xEdit definitions; the ones that
//! are guesses say so.

use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;
use sky_audio::{Attenuation, PlayParams};
use sky_loadorder::GlobalFormId;
use sky_records::sound::{
    MUSC_CYCLE_TRACKS, MUSC_MAINTAIN_TRACK_ORDER, MUSC_PLAYS_ONE_SELECTION, MUST_PALETTE,
    MUST_SILENT, MUST_SINGLE,
};
use sky_records::{FormRef, Musc, Must, RecordBody, RecordView, Snct, Sndr, Sopm, Soun};
use sky_world::World;

use super::Rng;

/// The mixer category of music (no `SNCT` behind it).
pub const MUSIC_CATEGORY: u32 = u32::MAX;

/// `Data\Sound\FX\x.wav` -> `sound/fx/x.wav`: lowercase with `/`, the
/// `Data\` prefix dropped. Paths without one are relative to
/// `Data\Sound\` unless they start in `sound\` or `music\`; a few vanilla
/// paths are absolute build paths (`C:\...\Data\Sound\...`).
pub fn sound_path(stored: &str) -> String {
    let p = stored.replace('\\', "/").to_ascii_lowercase();
    let p = p.trim_start_matches('/');
    let p = p.rfind("/data/").map_or(p, |i| &p[i + 1..]);
    match p.strip_prefix("data/") {
        Some(rest) => rest.to_string(),
        None if p.starts_with("sound/") || p.starts_with("music/") => p.to_string(),
        None => format!("sound/{p}"),
    }
}

/// Decibels below full to a linear gain.
pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(-db / 20.0)
}

/// A sound descriptor ready to play.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundDef {
    pub id: GlobalFormId,
    /// VFS paths; one is picked per play.
    pub files: Vec<String>,
    pub looping: bool,
    /// Linear gain from the static attenuation.
    pub volume: f32,
    /// Playback rate from the frequency shift (percent).
    pub pitch: f32,
    /// Random playback rate change, ± this fraction.
    pub pitch_variance: f32,
    /// Random attenuation, up to this many dB.
    pub db_variance: f32,
    /// Distance attenuation; `None` plays unpositioned.
    pub attenuation: Option<Attenuation>,
    pub category: Option<GlobalFormId>,
}

impl SoundDef {
    /// A file and how to play it at `position` (`None`, or a sound without
    /// attenuation, plays unpositioned).
    pub fn pick(&self, rng: &mut Rng, position: Option<Vec3>) -> Option<(&str, PlayParams)> {
        let file = match self.files.len() {
            0 => return None,
            1 => &self.files[0],
            n => &self.files[rng.below(n)],
        };
        let pitch = self.pitch * (1.0 + self.pitch_variance * (rng.unit() * 2.0 - 1.0));
        let volume = self.volume * db_to_gain(self.db_variance * rng.unit());
        let attenuation = self.attenuation.unwrap_or_default();
        Some((
            file,
            PlayParams {
                volume,
                pitch: pitch.max(0.05),
                looping: self.looping,
                position: self.attenuation.and(position).map(|p| p.to_array()),
                attenuation,
                category: 0,
                fade_in: if self.looping { 0.5 } else { 0.0 },
            },
        ))
    }
}

/// A music type (`MUSC`).
#[derive(Debug, Clone, PartialEq)]
pub struct MusicType {
    pub id: GlobalFormId,
    pub edid: String,
    pub flags: u32,
    pub priority: u16,
    /// Fade duration, seconds.
    pub fade: f32,
    pub tracks: Vec<GlobalFormId>,
}

impl MusicType {
    pub fn plays_one(&self) -> bool {
        self.flags & MUSC_PLAYS_ONE_SELECTION != 0
    }

    pub fn in_order(&self) -> bool {
        self.flags & (MUSC_CYCLE_TRACKS | MUSC_MAINTAIN_TRACK_ORDER) != 0
    }
}

/// A music track (`MUST`).
#[derive(Debug, Clone, PartialEq)]
pub enum Track {
    /// A file streamed once.
    Single { file: String, fade_out: f32 },
    /// Silence for `duration` seconds.
    Silent { duration: f32 },
    /// One of these tracks.
    Palette { tracks: Vec<GlobalFormId> },
}

/// A sound category (`SNCT`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Category {
    pub parent: Option<GlobalFormId>,
    /// The record's volume, 0..=1.
    pub volume: f32,
    /// The mixer's key for it.
    pub key: u32,
}

/// Script changes to a category (`SoundCategory` natives).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CategoryState {
    pub volume: f32,
    pub muted: bool,
    pub paused: bool,
}

impl Default for CategoryState {
    fn default() -> Self {
        CategoryState {
            volume: 1.0,
            muted: false,
            paused: false,
        }
    }
}

/// Runs `f` on the winning record of `id` when it is a `sig`, with a
/// resolver for the form ids inside it.
fn read<T>(
    world: &World<'_>,
    id: GlobalFormId,
    sig: &[u8; 4],
    f: impl FnOnce(&RecordBody<'_>, bool, &dyn Fn(FormRef) -> Option<GlobalFormId>) -> Option<T>,
) -> Option<T> {
    world
        .with_record(id, |info, body| {
            if info.signature.0 != *sig {
                return None;
            }
            let order = world.load_order();
            let resolve = |r: FormRef| {
                (!r.is_null())
                    .then(|| order.resolve(info.plugin, r.raw()).ok())
                    .flatten()
            };
            f(body, info.localized, &resolve)
        })?
        .ok()?
}

/// The signature of the winning record of `id`.
pub fn signature(world: &World<'_>, id: GlobalFormId) -> Option<[u8; 4]> {
    world.with_record(id, |info, _| info.signature.0)?.ok()
}

/// Sound records, resolved once each.
pub struct SoundBank {
    world: Arc<World<'static>>,
    sounds: HashMap<GlobalFormId, Option<Arc<SoundDef>>>,
    categories: HashMap<GlobalFormId, Option<Category>>,
    music: HashMap<GlobalFormId, Option<Arc<MusicType>>>,
    tracks: HashMap<GlobalFormId, Option<Arc<Track>>>,
    /// Category changes from scripts.
    states: HashMap<GlobalFormId, CategoryState>,
    /// Categories whose mixer volume changed since the last
    /// [`SoundBank::take_category_changes`].
    dirty: bool,
}

impl SoundBank {
    pub fn new(world: Arc<World<'static>>) -> SoundBank {
        SoundBank {
            world,
            sounds: HashMap::new(),
            categories: HashMap::new(),
            music: HashMap::new(),
            tracks: HashMap::new(),
            states: HashMap::new(),
            dirty: false,
        }
    }

    pub fn world(&self) -> &Arc<World<'static>> {
        &self.world
    }

    /// The descriptor of a `SOUN` (through its `SDSC`) or an `SNDR`.
    pub fn sound(&mut self, id: GlobalFormId) -> Option<Arc<SoundDef>> {
        if let Some(d) = self.sounds.get(&id) {
            return d.clone();
        }
        let def = self.read_sound(id).map(Arc::new);
        if let Some(c) = def.as_ref().and_then(|d| d.category) {
            self.category(c);
        }
        self.sounds.insert(id, def.clone());
        def
    }

    fn read_sound(&self, id: GlobalFormId) -> Option<SoundDef> {
        let w = &*self.world;
        let descriptor = match signature(w, id)? {
            [b'S', b'O', b'U', b'N'] => read(w, id, b"SOUN", |b, l, r| {
                Soun::decode(b, l).ok()?.descriptor.and_then(r)
            })?,
            [b'S', b'N', b'D', b'R'] => id,
            _ => return None,
        };
        let (mut def, model) = read(w, descriptor, b"SNDR", |b, l, r| {
            let s = Sndr::decode(b, l).ok()?;
            let v = s.values.unwrap_or_default();
            Some((
                SoundDef {
                    id: descriptor,
                    files: s.files.iter().map(|f| sound_path(f)).collect(),
                    looping: s.is_looping(),
                    volume: db_to_gain(v.static_attenuation_db),
                    pitch: 1.0 + f32::from(v.frequency_shift) / 100.0,
                    pitch_variance: f32::from(v.frequency_variance).abs() / 100.0,
                    db_variance: f32::from(v.db_variance),
                    attenuation: None,
                    category: s.category.and_then(r),
                },
                s.output_model.and_then(r),
            ))
        })?;
        // Without an output model the sound is positional with the
        // default attenuation (a guess).
        def.attenuation = Some(Attenuation::default());
        if let Some(m) = model {
            let sopm = read(w, m, b"SOPM", |b, l, _| {
                let s = Sopm::decode(b, l).ok()?;
                Some((s.attenuates(), s.attenuation))
            });
            if let Some((attenuates, a)) = sopm {
                def.attenuation = match (attenuates, a) {
                    (false, _) => None,
                    (true, Some(a)) => Some(Attenuation {
                        min: a.min_distance,
                        max: a.max_distance,
                        // Guess: the five points are evenly spaced between
                        // the two distances.
                        curve: a.curve.map(|c| f32::from(c) / 100.0),
                    }),
                    (true, None) => Some(Attenuation::default()),
                };
            }
        }
        Some(def)
    }

    /// A sound category, with its mixer key.
    pub fn category(&mut self, id: GlobalFormId) -> Option<Category> {
        if let Some(c) = self.categories.get(&id) {
            return *c;
        }
        let key = self.categories.len() as u32 + 1;
        let c = read(&self.world, id, b"SNCT", |b, l, r| {
            let s = Snct::decode(b, l).ok()?;
            Some(Category {
                parent: s.parent.and_then(r),
                volume: s.volume.unwrap_or(1.0),
                key,
            })
        });
        self.categories.insert(id, c);
        if let Some(p) = c.and_then(|c| c.parent) {
            self.category(p);
        }
        self.dirty |= c.is_some();
        c
    }

    /// The mixer key of a sound's category (0: none).
    pub fn category_key(&mut self, def: &SoundDef) -> u32 {
        def.category
            .and_then(|c| self.category(c))
            .map_or(0, |c| c.key)
    }

    /// Applies a script change to a category.
    pub fn change_category(
        &mut self,
        id: GlobalFormId,
        volume: Option<f32>,
        muted: Option<bool>,
        paused: Option<bool>,
    ) {
        self.category(id);
        let s = self.states.entry(id).or_default();
        if let Some(v) = volume {
            s.volume = v;
        }
        if let Some(m) = muted {
            s.muted = m;
        }
        if let Some(p) = paused {
            s.paused = p;
        }
        self.dirty = true;
    }

    /// The volume and pause of a category with its parents': the record
    /// volumes and script changes multiply down the chain.
    pub fn effective(&self, id: GlobalFormId) -> (f32, bool) {
        let (mut volume, mut paused) = (1.0, false);
        let mut at = Some(id);
        for _ in 0..16 {
            let Some(c) = at else { break };
            let Some(Some(cat)) = self.categories.get(&c) else {
                break;
            };
            let s = self.states.get(&c).copied().unwrap_or_default();
            volume *= cat.volume * s.volume * if s.muted { 0.0 } else { 1.0 };
            paused |= s.paused;
            at = cat.parent;
        }
        (volume, paused)
    }

    /// Every known category's mixer key, volume and pause, when any
    /// changed since the last call.
    pub fn take_category_changes(&mut self) -> Vec<(u32, f32, bool)> {
        if !std::mem::take(&mut self.dirty) {
            return Vec::new();
        }
        let mut out: Vec<(u32, f32, bool)> = self
            .categories
            .iter()
            .filter_map(|(id, c)| {
                let (v, p) = self.effective(*id);
                Some((c.as_ref()?.key, v, p))
            })
            .collect();
        out.sort_by_key(|c| c.0);
        out
    }

    pub fn music_type(&mut self, id: GlobalFormId) -> Option<Arc<MusicType>> {
        if let Some(m) = self.music.get(&id) {
            return m.clone();
        }
        let m = read(&self.world, id, b"MUSC", |b, l, r| {
            let m = Musc::decode(b, l).ok()?;
            Some(Arc::new(MusicType {
                id,
                edid: m.edid.to_string(),
                flags: m.flags.unwrap_or(0),
                priority: m.priority.unwrap_or(50),
                fade: m.fade.unwrap_or(3.0),
                tracks: m.tracks.iter().filter_map(|t| r(*t)).collect(),
            }))
        });
        self.music.insert(id, m.clone());
        m
    }

    pub fn track(&mut self, id: GlobalFormId) -> Option<Arc<Track>> {
        if let Some(t) = self.tracks.get(&id) {
            return t.clone();
        }
        let t = read(&self.world, id, b"MUST", |b, l, r| {
            let t = Must::decode(b, l).ok()?;
            Some(Arc::new(match t.kind? {
                MUST_SINGLE => Track::Single {
                    file: sound_path(t.file.as_deref()?),
                    fade_out: t.fade_out.unwrap_or(0.0),
                },
                MUST_SILENT => Track::Silent {
                    duration: t.duration.unwrap_or(0.0),
                },
                MUST_PALETTE => Track::Palette {
                    tracks: t.tracks.iter().filter_map(|x| r(*x)).collect(),
                },
                _ => return None,
            }))
        });
        self.tracks.insert(id, t.clone());
        t
    }
}
