//! Sound records resolved for playing: `SOUN` and `SNDR` to a
//! [`SoundDef`], `SNCT` category chains, `MUSC` music types and `MUST`
//! tracks. Read on demand from the [`World`] and kept.
//!
//! Field meanings are from UESP and the xEdit definitions; the ones that
//! are guesses say so.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use glam::Vec3;
use sky_audio::{Attenuation, LoopRegion, PlayParams, ReverbParams};
use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_records::sound::{
    MUSC_ABRUPT_TRANSITION, MUSC_CYCLE_TRACKS, MUSC_DOES_NOT_QUEUE, MUSC_DUCKS_CURRENT_TRACK,
    MUSC_MAINTAIN_TRACK_ORDER, MUSC_PLAYS_ONE_SELECTION, MUST_PALETTE, MUST_SILENT, MUST_SINGLE,
    havok_material_id,
};
use sky_records::{
    Dobj, FormRef, Matt, Musc, Must, RecordBody, RecordView, Snct, Sndr, Sopm, Soun, Wrld,
};
use sky_world::World;

use super::Rng;
use super::read::Job;

/// The mixer category of music (no `SNCT` behind it).
pub const MUSIC_CATEGORY: u32 = u32::MAX;
/// The mixer category of spoken lines (none either).
pub const VOICE_CATEGORY: u32 = u32::MAX - 1;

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

/// A `REVB`'s parameters for the mixer: levels from dB to gains, times
/// from milliseconds to seconds, percents to fractions.
pub fn reverb_params(d: &sky_records::sound::ReverbData) -> ReverbParams {
    let gain = |db: i8| 10f32.powf(f32::from(db) / 20.0);
    ReverbParams {
        decay: f32::from(d.decay_time).max(100.0) / 1000.0,
        hf_ratio: f32::from(d.decay_hf_ratio) / 100.0,
        hf_reference: f32::from(d.hf_reference).max(20.0),
        room: gain(d.room_filter),
        room_hf: gain(d.room_hf_filter),
        reflections: gain(d.reflections),
        reflections_delay: f32::from(d.reflect_delay) / 1000.0,
        reverb: gain(d.reverb_amp),
        reverb_delay: f32::from(d.reverb_delay) / 1000.0,
        diffusion: f32::from(d.diffusion).min(100.0) / 100.0,
        density: f32::from(d.density).min(100.0) / 100.0,
    }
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
    /// Share sent to the reverb, 0 to 1 (`SOPM` reverb send).
    pub reverb_send: f32,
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
                reverb_send: self.reverb_send,
                ..PlayParams::default()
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
    /// Lower wins.
    pub priority: u16,
    /// How far the track playing is lowered under this type when it
    /// ducks it, dB.
    pub ducking: f32,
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

    /// Plays over the track playing, which goes on lowered by
    /// [`MusicType::ducking`], instead of replacing it.
    pub fn ducks(&self) -> bool {
        self.flags & MUSC_DUCKS_CURRENT_TRACK != 0
    }

    /// Takes over at once instead of at the playing track's next cue
    /// point.
    pub fn abrupt(&self) -> bool {
        self.flags & MUSC_ABRUPT_TRANSITION != 0
    }

    /// Dropped when added while it cannot play, instead of waiting.
    pub fn does_not_queue(&self) -> bool {
        self.flags & MUSC_DOES_NOT_QUEUE != 0
    }
}

/// A music track (`MUST`): what it is, and when it may play.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub kind: TrackKind,
    /// Run on the player; a track whose conditions fail is not picked.
    pub conditions: Vec<Cond>,
}

/// A file track (`MUST` of type single).
#[derive(Debug, Clone, PartialEq)]
pub struct SingleTrack {
    pub file: String,
    /// Seconds the track fades out over when another takes over.
    pub fade_out: f32,
    /// Seconds into the file where another type may take over.
    pub cues: Vec<f32>,
    /// A file played when another type takes over at a cue point.
    pub finale: Option<String>,
    /// A stretch played again before the track goes on.
    pub loop_region: Option<LoopRegion>,
}

/// What a track plays.
#[derive(Debug, Clone, PartialEq)]
pub enum TrackKind {
    /// A file streamed once.
    Single(SingleTrack),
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

/// A record read the bank asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ask {
    Sound(GlobalFormId),
    Category(GlobalFormId),
    Music(GlobalFormId),
    Track(GlobalFormId),
    /// A worldspace's music type (`WRLD` `ZNAM`).
    WorldMusic(GlobalFormId),
    /// The default objects (`DOBJ`).
    Defaults,
    /// Every material (`MATT`).
    Materials,
    /// Every output model (`SOPM`), and the dialogue one.
    Outputs,
}

/// The output models spoken lines are heard through.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outputs {
    /// `DOP2`: the default object "Dialogue Output Model (3D)".
    pub dialogue: Option<GlobalFormId>,
    /// Each `SOPM`'s falloff; `None`: it does not attenuate with distance.
    pub models: HashMap<GlobalFormId, Option<Attenuation>>,
}

/// Every output model and the default object of dialogue's.
pub fn read_outputs(w: &World<'_>) -> Outputs {
    let models = w.ids_with_signature(*b"SOPM").into_iter();
    Outputs {
        dialogue: w.default_object(*b"DOP2"),
        models: models
            .filter_map(|id| Some((id, read_output(w, id)?.0)))
            .collect(),
    }
}

/// A `SOPM`'s falloff (`None`: none with distance) and reverb send.
fn read_output(w: &World<'_>, m: GlobalFormId) -> Option<(Option<Attenuation>, f32)> {
    let (attenuates, a, send) = read(w, m, b"SOPM", |b, l, _| {
        let s = Sopm::decode(b, l).ok()?;
        Some((s.attenuates(), s.attenuation, s.reverb_send))
    })?;
    // A radius that is no number would make a gain that is none.
    let a = a.filter(|a| a.min_distance.is_finite() && a.max_distance.is_finite());
    let attenuation = match (attenuates, a) {
        (false, _) => None,
        (true, Some(a)) => Some(Attenuation {
            min: a.min_distance,
            max: a.max_distance,
            // Guess: the five points are evenly spaced between the two
            // distances.
            curve: a.curve.map(|c| f32::from(c) / 100.0),
        }),
        (true, None) => Some(Attenuation::default()),
    };
    Some((attenuation, f32::from(send.unwrap_or(0)).min(100.0) / 100.0))
}

/// The materials (`MATT`): by Havok material id, and their parents.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Materials {
    pub by_havok: HashMap<u32, GlobalFormId>,
    pub parent: HashMap<GlobalFormId, GlobalFormId>,
}

impl Materials {
    /// `m` and its parents (at most 8).
    pub fn chain(&self, m: GlobalFormId) -> Vec<GlobalFormId> {
        let mut out = vec![m];
        while out.len() < 8 {
            match self.parent.get(out.last().expect("not empty")) {
                Some(p) if !out.contains(p) => out.push(*p),
                _ => break,
            }
        }
        out
    }
}

/// Every `MATT`, by the Havok id of its name (`MNAM`, else its editor
/// id).
pub fn read_materials(w: &World<'_>) -> Materials {
    let mut out = Materials::default();
    for id in w.ids_with_signature(*b"MATT") {
        let Some((name, parent)) = read(w, id, b"MATT", |b, l, r| {
            let m = Matt::decode(b, l).ok()?;
            let name = m.name.as_deref().unwrap_or(&m.edid).to_string();
            Some((name, m.parent.and_then(r)))
        }) else {
            continue;
        };
        out.by_havok.insert(havok_material_id(&name), id);
        if let Some(p) = parent {
            out.parent.insert(id, p);
        }
    }
    out
}

/// The default objects sound uses (`DOBJ`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Defaults {
    /// `BTMS`: the music type of combat.
    pub combat_music: Option<GlobalFormId>,
    /// `DLMT`: the material of land without one (`MATT`).
    pub land_material: Option<GlobalFormId>,
}

/// The default object manager (`DOBJ` `DefaultObjectManager`, 0x31 of
/// the first master; tests).
pub const DEFAULT_OBJECTS: u32 = 0x31;

/// A category record: its parent and volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CategoryRecord {
    pub parent: Option<GlobalFormId>,
    pub volume: f32,
}

/// A category and its parents, up the chain.
pub type CategoryChain = Vec<(GlobalFormId, Option<CategoryRecord>)>;

/// What a read found.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// A sound, with its category chain.
    Sound(GlobalFormId, Option<SoundDef>, CategoryChain),
    Category(GlobalFormId, CategoryChain),
    Music(GlobalFormId, Option<MusicType>),
    Track(GlobalFormId, Option<Track>),
    WorldMusic(GlobalFormId, Option<GlobalFormId>),
    Defaults(Defaults),
    Materials(Arc<Materials>),
    Outputs(Arc<Outputs>),
}

impl Answer {
    /// `ask`'s record is not there.
    pub fn missing(ask: Ask) -> Answer {
        match ask {
            Ask::Sound(id) => Answer::Sound(id, None, Vec::new()),
            Ask::Category(id) => Answer::Category(id, Vec::new()),
            Ask::Music(id) => Answer::Music(id, None),
            Ask::Track(id) => Answer::Track(id, None),
            Ask::WorldMusic(id) => Answer::WorldMusic(id, None),
            Ask::Defaults => Answer::Defaults(Defaults::default()),
            Ask::Materials => Answer::Materials(Arc::default()),
            Ask::Outputs => Answer::Outputs(Arc::default()),
        }
    }
}

/// Reads what `ask` names (on the reader thread, or at once).
pub fn answer(world: &World<'_>, ask: Ask) -> Answer {
    match ask {
        Ask::Sound(id) => {
            let def = read_sound(world, id);
            let chain = def
                .as_ref()
                .and_then(|d| d.category)
                .map_or_else(Vec::new, |c| read_category_chain(world, c));
            Answer::Sound(id, def, chain)
        }
        Ask::Category(id) => Answer::Category(id, read_category_chain(world, id)),
        Ask::Music(id) => Answer::Music(id, read_music_type(world, id)),
        Ask::Track(id) => Answer::Track(id, read_track(world, id)),
        Ask::WorldMusic(id) => Answer::WorldMusic(id, read_world_music(world, id)),
        Ask::Defaults => Answer::Defaults(read_defaults(world)),
        Ask::Materials => Answer::Materials(Arc::new(read_materials(world))),
        Ask::Outputs => Answer::Outputs(Arc::new(read_outputs(world))),
    }
}

/// The default objects. Every version of every `DOBJ` counts, in load
/// order, a later one replacing the keys it sets: the DLC versions of
/// the default object manager leave out keys such as `BTMS`.
pub fn read_defaults(w: &World<'_>) -> Defaults {
    let order = w.load_order();
    let mut out = Defaults::default();
    for id in w.ids_with_signature(*b"DOBJ") {
        let versions = w.with_record_versions(id, |info, body| {
            let d = Dobj::decode(body, info.localized).ok()?;
            let resolve = |key: &[u8; 4]| {
                d.get(key)
                    .and_then(|f| order.resolve(info.plugin, f.raw()).ok())
            };
            Some((resolve(b"BTMS"), resolve(b"DLMT")))
        });
        for (music, land) in versions
            .and_then(Result::ok)
            .unwrap_or_default()
            .into_iter()
            .flatten()
        {
            out.combat_music = music.or(out.combat_music);
            out.land_material = land.or(out.land_material);
        }
    }
    out
}

/// The descriptor of a `SOUN` (through its `SDSC`) or an `SNDR`.
pub fn read_sound(w: &World<'_>, id: GlobalFormId) -> Option<SoundDef> {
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
                reverb_send: 0.0,
            },
            s.output_model.and_then(r),
        ))
    })?;
    // Without an output model the sound is positional with the default
    // attenuation (a guess).
    def.attenuation = Some(Attenuation::default());
    if let Some((attenuation, send)) = model.and_then(|m| read_output(w, m)) {
        def.attenuation = attenuation;
        def.reverb_send = send;
    }
    Some(def)
}

/// A category and its parents (at most 16).
pub fn read_category_chain(w: &World<'_>, id: GlobalFormId) -> CategoryChain {
    let mut out: CategoryChain = Vec::new();
    let mut at = Some(id);
    while let Some(c) = at {
        if out.len() >= 16 || out.iter().any(|(k, _)| *k == c) {
            break;
        }
        let rec = read(w, c, b"SNCT", |b, l, r| {
            let s = Snct::decode(b, l).ok()?;
            Some(CategoryRecord {
                parent: s.parent.and_then(r),
                volume: s.volume.unwrap_or(1.0),
            })
        });
        out.push((c, rec));
        at = rec.and_then(|r| r.parent);
    }
    out
}

pub fn read_music_type(w: &World<'_>, id: GlobalFormId) -> Option<MusicType> {
    read(w, id, b"MUSC", |b, l, r| {
        let m = Musc::decode(b, l).ok()?;
        Some(MusicType {
            id,
            edid: m.edid.to_string(),
            flags: m.flags.unwrap_or(0),
            priority: m.priority.unwrap_or(50),
            ducking: m.ducking_db.unwrap_or(0.0),
            fade: m.fade.unwrap_or(3.0),
            tracks: m.tracks.iter().filter_map(|t| r(*t)).collect(),
        })
    })
}

pub fn read_track(w: &World<'_>, id: GlobalFormId) -> Option<Track> {
    read(w, id, b"MUST", |b, l, r| {
        let t = Must::decode(b, l).ok()?;
        let kind = match t.kind? {
            MUST_SINGLE => TrackKind::Single(SingleTrack {
                file: sound_path(t.file.as_deref()?),
                fade_out: t.fade_out.unwrap_or(0.0),
                cues: t.cue_points.clone(),
                finale: t
                    .finale
                    .as_deref()
                    .filter(|f| !f.is_empty())
                    .map(sound_path),
                loop_region: t
                    .loop_data
                    .filter(|l| l.ends > l.begins)
                    .map(|l| LoopRegion {
                        begin: l.begins,
                        end: l.ends,
                        count: l.count,
                    }),
            }),
            MUST_SILENT => TrackKind::Silent {
                duration: t.duration.unwrap_or(0.0),
            },
            MUST_PALETTE => TrackKind::Palette {
                tracks: t.tracks.iter().filter_map(|x| r(*x)).collect(),
            },
            _ => return None,
        };
        let conditions = t.conditions.iter().map(|c| Cond::resolve(c, r)).collect();
        Some(Track { kind, conditions })
    })
}

pub fn read_world_music(w: &World<'_>, id: GlobalFormId) -> Option<GlobalFormId> {
    read(w, id, b"WRLD", |b, l, r| {
        Wrld::decode(b, l).ok()?.music.and_then(r)
    })
}

/// A record the bank knows, does not know, or is reading.
#[derive(Debug, Clone, PartialEq)]
pub enum Lookup<T> {
    Ready(T),
    /// No such record (or not of the type).
    Missing,
    /// Being read: ask again later.
    Pending,
}

impl<T> Lookup<T> {
    pub fn ready(self) -> Option<T> {
        match self {
            Lookup::Ready(t) => Some(t),
            _ => None,
        }
    }
}

fn lookup<T: Clone>(v: Option<&Option<T>>) -> Lookup<T> {
    match v {
        Some(Some(t)) => Lookup::Ready(t.clone()),
        Some(None) => Lookup::Missing,
        None => Lookup::Pending,
    }
}

/// Sound records, resolved once each: read at once ([`SoundBank::new`]),
/// or on the reader thread ([`SoundBank::with_reads`]) so the frame never
/// decodes a record; then a first lookup is [`Lookup::Pending`].
pub struct SoundBank {
    world: Arc<World<'static>>,
    sounds: HashMap<GlobalFormId, Option<Arc<SoundDef>>>,
    categories: HashMap<GlobalFormId, Option<Category>>,
    music: HashMap<GlobalFormId, Option<Arc<MusicType>>>,
    tracks: HashMap<GlobalFormId, Option<Arc<Track>>>,
    world_music: HashMap<GlobalFormId, Option<GlobalFormId>>,
    defaults: Option<Defaults>,
    materials: Option<Arc<Materials>>,
    outputs: Option<Arc<Outputs>>,
    /// Category changes from scripts.
    states: HashMap<GlobalFormId, CategoryState>,
    /// The player's volumes ([`SoundBank::set_user_volumes`]).
    master: f32,
    user: HashMap<GlobalFormId, f32>,
    /// Categories whose mixer volume changed since the last
    /// [`SoundBank::take_category_changes`].
    dirty: bool,
    /// Where reads go; `None`: read at once.
    reads: Option<Sender<Job>>,
    asked: HashSet<Ask>,
}

impl SoundBank {
    /// A bank reading records at once, on the caller's thread.
    pub fn new(world: Arc<World<'static>>) -> SoundBank {
        SoundBank {
            world,
            sounds: HashMap::new(),
            categories: HashMap::new(),
            music: HashMap::new(),
            tracks: HashMap::new(),
            world_music: HashMap::new(),
            defaults: None,
            materials: None,
            outputs: None,
            states: HashMap::new(),
            master: 1.0,
            user: HashMap::new(),
            dirty: false,
            reads: None,
            asked: HashSet::new(),
        }
    }

    /// Reads go to `reads` (the reader thread); answers come back through
    /// [`SoundBank::apply`].
    pub fn with_reads(mut self, reads: Sender<Job>) -> SoundBank {
        self.reads = Some(reads);
        self
    }

    pub fn world(&self) -> &Arc<World<'static>> {
        &self.world
    }

    /// Records asked of the reader and not answered yet.
    pub fn pending(&self) -> usize {
        self.asked.len()
    }

    fn known(&self, ask: Ask) -> bool {
        match ask {
            Ask::Sound(id) => self.sounds.contains_key(&id),
            Ask::Category(id) => self.categories.contains_key(&id),
            Ask::Music(id) => self.music.contains_key(&id),
            Ask::Track(id) => self.tracks.contains_key(&id),
            Ask::WorldMusic(id) => self.world_music.contains_key(&id),
            Ask::Defaults => self.defaults.is_some(),
            Ask::Materials => self.materials.is_some(),
            Ask::Outputs => self.outputs.is_some(),
        }
    }

    /// Makes `ask` known: true when it is.
    fn get(&mut self, ask: Ask) -> bool {
        if self.known(ask) {
            return true;
        }
        match &self.reads {
            None => {
                let a = answer(&self.world, ask);
                self.apply(a);
                true
            }
            Some(tx) => {
                if self.asked.insert(ask) {
                    let _ = tx.send(Job::Record(ask));
                }
                false
            }
        }
    }

    fn add_categories(&mut self, chain: CategoryChain) {
        for (id, rec) in chain {
            if self.categories.contains_key(&id) {
                continue;
            }
            let key = self.categories.len() as u32 + 1;
            let c = rec.map(|r| Category {
                parent: r.parent,
                volume: r.volume,
                key,
            });
            self.dirty |= c.is_some();
            self.categories.insert(id, c);
        }
    }

    /// Takes in a read.
    pub fn apply(&mut self, a: Answer) {
        match a {
            Answer::Sound(id, def, chain) => {
                self.asked.remove(&Ask::Sound(id));
                self.add_categories(chain);
                self.sounds.insert(id, def.map(Arc::new));
            }
            Answer::Category(id, chain) => {
                self.asked.remove(&Ask::Category(id));
                if chain.is_empty() {
                    self.categories.insert(id, None);
                }
                self.add_categories(chain);
            }
            Answer::Music(id, m) => {
                self.asked.remove(&Ask::Music(id));
                self.music.insert(id, m.map(Arc::new));
            }
            Answer::Track(id, t) => {
                self.asked.remove(&Ask::Track(id));
                self.tracks.insert(id, t.map(Arc::new));
            }
            Answer::WorldMusic(id, m) => {
                self.asked.remove(&Ask::WorldMusic(id));
                self.world_music.insert(id, m);
            }
            Answer::Defaults(d) => {
                self.asked.remove(&Ask::Defaults);
                self.defaults = Some(d);
            }
            Answer::Materials(m) => {
                self.asked.remove(&Ask::Materials);
                self.materials = Some(m);
            }
            Answer::Outputs(o) => {
                self.asked.remove(&Ask::Outputs);
                self.outputs = Some(o);
            }
        }
    }

    /// The descriptor of a `SOUN` (through its `SDSC`) or an `SNDR`.
    pub fn lookup_sound(&mut self, id: GlobalFormId) -> Lookup<Arc<SoundDef>> {
        self.get(Ask::Sound(id));
        lookup(self.sounds.get(&id))
    }

    /// [`SoundBank::lookup_sound`] when ready.
    pub fn sound(&mut self, id: GlobalFormId) -> Option<Arc<SoundDef>> {
        self.lookup_sound(id).ready()
    }

    /// A sound category, with its mixer key.
    pub fn category(&mut self, id: GlobalFormId) -> Option<Category> {
        self.get(Ask::Category(id));
        self.categories.get(&id).copied().flatten()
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
        self.get(Ask::Category(id));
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

    /// Drops the script changes to the categories; the record volumes reach
    /// the mixer again.
    pub fn forget_category_changes(&mut self) {
        self.dirty |= !self.states.is_empty();
        self.states.clear();
    }

    /// The player's volumes: of everything, and of categories.
    pub fn set_user_volumes(&mut self, master: f32, categories: HashMap<GlobalFormId, f32>) {
        self.master = master;
        self.user = categories;
        self.dirty = true;
    }

    /// The volume and pause of a category with its parents': the record
    /// volumes, script changes and the player's multiply down the chain.
    pub fn effective(&self, id: GlobalFormId) -> (f32, bool) {
        let (mut volume, mut paused) = (self.master, false);
        let mut at = Some(id);
        for _ in 0..16 {
            let Some(c) = at else { break };
            let Some(Some(cat)) = self.categories.get(&c) else {
                break;
            };
            let s = self.states.get(&c).copied().unwrap_or_default();
            volume *= cat.volume * s.volume * if s.muted { 0.0 } else { 1.0 };
            volume *= self.user.get(&c).copied().unwrap_or(1.0);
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

    pub fn lookup_music_type(&mut self, id: GlobalFormId) -> Lookup<Arc<MusicType>> {
        self.get(Ask::Music(id));
        lookup(self.music.get(&id))
    }

    pub fn music_type(&mut self, id: GlobalFormId) -> Option<Arc<MusicType>> {
        self.lookup_music_type(id).ready()
    }

    pub fn lookup_track(&mut self, id: GlobalFormId) -> Lookup<Arc<Track>> {
        self.get(Ask::Track(id));
        lookup(self.tracks.get(&id))
    }

    pub fn track(&mut self, id: GlobalFormId) -> Option<Arc<Track>> {
        self.lookup_track(id).ready()
    }

    /// The materials (`None` while being read).
    pub fn materials(&mut self) -> Option<Arc<Materials>> {
        self.get(Ask::Materials);
        self.materials.clone()
    }

    /// The output models (`None` while being read).
    pub fn outputs(&mut self) -> Option<Arc<Outputs>> {
        self.get(Ask::Outputs);
        self.outputs.clone()
    }

    /// The default objects (`None` while being read).
    pub fn defaults(&mut self) -> Option<Defaults> {
        self.get(Ask::Defaults);
        self.defaults
    }

    /// The music type of a worldspace (`None` also while being read).
    pub fn world_music(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        self.get(Ask::WorldMusic(id));
        self.world_music.get(&id).copied().flatten()
    }
}
