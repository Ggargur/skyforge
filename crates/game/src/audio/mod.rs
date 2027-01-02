//! The game's sound over `sky_audio`: ambient loops of placed sound
//! markers and acoustic spaces, region sounds, music by location,
//! footsteps from the actors' animation events and the sounds scripts
//! play (`Sound.Play`, `MusicType.Add`, `SoundCategory`).
//!
//! [`GameAudio::update`] runs once a frame on the main thread; record
//! reads of cells and actors happen on a worker ([`read::Reader`]),
//! decoding and mixing in `sky_audio`'s threads.

pub mod ambience;
pub mod bank;
pub mod cues;
pub mod fake;
pub mod music;
pub mod objects;
pub mod read;
pub mod strides;
pub mod weather;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_audio::{Attenuation, Backend, Engine, Event, Listener, PlayParams, ReverbParams, VoiceId};
use sky_loadorder::GlobalFormId;
use sky_runtime::{Runtime, SoundRequest};
use sky_vfs::Vfs;
use sky_world::World;

use crate::adapt::EYE_HEIGHT;
use crate::ai::Footstep;
use ambience::Ambience;
use bank::{Lookup, SoundBank, SoundDef};
use music::{Music, MusicInput};
use objects::{Act, Objects};
use read::{Done, FootSounds, GAIT_RUN, GAIT_WALK, Job, LandKey, LandMaterials, Reader};
use weather::WeatherAudio;

/// Where voices play: the engine, or a recording fake in tests.
pub trait AudioOut {
    fn play(&mut self, path: &str, params: PlayParams) -> VoiceId;
    fn stop(&mut self, id: VoiceId, fade: f32);
    fn set_position(&mut self, id: VoiceId, position: [f32; 3]);
    fn set_volume(&mut self, id: VoiceId, volume: f32);
    fn set_category(&mut self, category: u32, volume: f32, paused: bool);
    fn set_listener(&mut self, listener: Listener);
    fn is_active(&self, id: VoiceId) -> bool;
    /// Seconds a voice has played (`None` while it loads or when gone).
    fn played_seconds(&self, _id: VoiceId) -> Option<f32> {
        None
    }
    /// The reverb sends go to; `None` fades it out.
    fn set_reverb(&mut self, reverb: Option<ReverbParams>);
    /// `seconds` of a frame pass, before [`AudioOut::update`]: for an
    /// output with no device to pace it. The engine paces itself.
    fn advance(&mut self, _seconds: f32) {}
    /// Voices that ended since the last call.
    fn update(&mut self) -> Vec<Event>;
}

impl AudioOut for Engine {
    fn play(&mut self, path: &str, params: PlayParams) -> VoiceId {
        Engine::play(self, path, params)
    }
    fn stop(&mut self, id: VoiceId, fade: f32) {
        Engine::stop(self, id, fade);
    }
    fn set_position(&mut self, id: VoiceId, position: [f32; 3]) {
        Engine::set_position(self, id, position);
    }
    fn set_volume(&mut self, id: VoiceId, volume: f32) {
        Engine::set_volume(self, id, volume);
    }
    fn set_category(&mut self, category: u32, volume: f32, paused: bool) {
        Engine::set_category(self, category, volume, paused);
    }
    fn set_listener(&mut self, listener: Listener) {
        Engine::set_listener(self, listener);
    }
    fn is_active(&self, id: VoiceId) -> bool {
        Engine::is_active(self, id)
    }
    fn played_seconds(&self, id: VoiceId) -> Option<f32> {
        Engine::played_seconds(self, id)
    }
    fn set_reverb(&mut self, reverb: Option<ReverbParams>) {
        Engine::set_reverb(self, reverb);
    }
    fn update(&mut self) -> Vec<Event> {
        Engine::update(self)
    }
}

/// A small deterministic generator (splitmix64) for picking files and
/// variations.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..1`.
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Uniform in `0..n` (`n > 0`).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }
}

/// Plays `def` at `position` with its category; `fade` seconds of fade
/// in for loops.
pub fn play(
    out: &mut dyn AudioOut,
    bank: &mut SoundBank,
    rng: &mut Rng,
    def: &SoundDef,
    position: Option<Vec3>,
    fade: f32,
) -> Option<VoiceId> {
    let (file, mut params) = def.pick(rng, position)?;
    params.category = bank.category_key(def);
    if def.looping {
        params.fade_in = fade;
    }
    let file = file.to_owned();
    Some(out.play(&file, params))
}

/// A VFS reader for the engine: a `.wav` the descriptor names may be
/// shipped as `.xwm`.
pub fn vfs_reader(vfs: Arc<Vfs>) -> sky_audio::Reader {
    Arc::new(move |path: &str| {
        vfs.read(path).ok().map(|b| b.into_owned()).or_else(|| {
            let xwm = format!("{}.xwm", path.strip_suffix(".wav")?);
            vfs.read(&xwm).ok().map(|b| b.into_owned())
        })
    })
}

/// What a foot came down on, for its sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ground {
    /// Not known: the footstep set's default material.
    #[default]
    Unknown,
    /// A placed object's collision, by Havok material id.
    Havok(u32),
    /// The landscape: the material of the texture showing most there.
    Land,
    /// Shallow water: the footstep sets' own entry for it.
    Water,
}

/// `MATT` `MaterialWater` of `Skyrim.esm`.
pub(crate) const MATERIAL_WATER: GlobalFormId = GlobalFormId(0x0001_2F40);

/// Exterior cells whose ground materials are kept at most.
const MAX_LAND_CELLS: usize = 32;
/// Game units on a side of an exterior cell.
const CELL_SIZE: f32 = 4096.0;

/// Speed (units/s) from which footsteps use the run sounds (a guess).
const RUN_SPEED: f32 = 250.0;

/// Script sound instances kept at most (oldest forgotten).
const MAX_SCRIPT_VOICES: usize = 256;

/// How a spoken line falls off while the output models are not read, or
/// with none: the values of the game's `SOMDialogue3DDefault`.
const SPEECH_ATTENUATION: Attenuation = Attenuation {
    min: 70.0,
    max: 3000.0,
    curve: [1.0, 0.5, 0.2, 0.05, 0.0],
};
/// Seconds a cut-off line fades out over.
const SPEECH_CUT_FADE: f32 = 0.08;
/// `VOCShoutFXSlowTimeActiveLPSD`, `VOCShoutFXSlowTimeOutSD`.
const SLOW_TIME_LOOP: GlobalFormId = GlobalFormId(0x0003_F593);
const SLOW_TIME_OUT: GlobalFormId = GlobalFormId(0x0003_F594);
const SLOW_TIME_FADE: f32 = 0.5;

/// One frame of input for [`GameAudio::update`].
pub struct AudioFrame<'a> {
    /// The camera.
    pub listener: Listener,
    pub dt: f32,
    /// The time the world moved: `dt`, or none under a menu that pauses.
    pub world_dt: f32,
    /// The shown cells.
    pub cells: &'a [GlobalFormId],
    /// The cell the player is in.
    pub here: Option<GlobalFormId>,
    /// The worldspace, outside.
    pub worldspace: Option<GlobalFormId>,
    pub footsteps: Vec<Footstep>,
    pub runtime: Option<&'a mut Runtime>,
    /// The weather's sounds, outdoors.
    pub weather: Option<crate::sky::WeatherSounds>,
}

/// What the audio did over the run.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AudioStats {
    pub frames: u64,
    pub update_time: Duration,
    pub update_max: Duration,
    pub footsteps_raised: u64,
    pub footsteps_heard: u64,
    pub footsteps_silent: u64,
    /// Footsteps whose ground material was known.
    pub footsteps_on_material: u64,
    /// Sounds the animations asked for, and those that played of the ones
    /// they name (not the weapon records').
    pub cues_raised: u64,
    pub cues_heard: u64,
    pub script_plays: u64,
    pub script_unresolved: u64,
    pub cells_read: u64,
}

/// A script request waiting on a record read.
struct Deferred {
    request: SoundRequest,
}

/// The game's audio (see the module docs).
pub struct GameAudio<O: AudioOut> {
    pub out: O,
    pub bank: SoundBank,
    pub ambience: Ambience,
    pub music: Music,
    pub weather: WeatherAudio,
    /// The voice of [`GameAudio::slow_time`]'s loop.
    slow_loop: Option<VoiceId>,
    reader: Reader,
    /// Cells asked of the reader.
    asked: HashSet<GlobalFormId>,
    /// Actors' footstep sounds (`None`: being read).
    feet: HashMap<GlobalFormId, Option<Arc<FootSounds>>>,
    /// Exterior cells' ground materials (`None`: being read).
    land: HashMap<LandKey, Option<Arc<LandMaterials>>>,
    worldspace: Option<GlobalFormId>,
    /// The worldspace's persistent cells.
    persistent: (Option<GlobalFormId>, Vec<GlobalFormId>),
    /// Script instances and their voices, both ways.
    script_voices: HashMap<i32, VoiceId>,
    script_instances: HashMap<VoiceId, i32>,
    /// Script instances that ended and were not told to the runtime yet.
    ended: Vec<i32>,
    /// Script plays whose sound is still being read.
    deferred: Vec<Deferred>,
    /// Where a deferred play's source was when asked, and volume changes
    /// that came while it waited.
    deferred_at: HashMap<i32, Option<[f32; 3]>>,
    deferred_volume: HashMap<i32, f32>,
    /// Spoken lines playing, and those that ended (`false`: the file
    /// could not be played) and were not taken yet.
    speech: HashSet<VoiceId>,
    speech_ended: Vec<(VoiceId, bool)>,
    /// Spoken lines wait ([`GameAudio::hold_voices`]), and their volume.
    voices_held: bool,
    voice_volume: f32,
    rng: Rng,
    interior: bool,
    /// The reverb given to the output.
    reverb: Option<ReverbParams>,
    /// One-shot sounds asked by the game (a blow's impact) whose
    /// descriptor is being read, with the seconds they have waited.
    /// With whether it is a thing's ([`GameAudio::play_object`]).
    queued: Vec<(GlobalFormId, Option<Vec3>, bool, f32)>,
    /// Where the listener was at the last frame.
    ear: Option<Vec3>,
    /// Doors' and containers' sounds.
    objects: Objects,
    /// What the actors' animations ask to be heard.
    cues: cues::Cues,
    pub stats: AudioStats,
}

/// Seconds a one-shot waits for its descriptor before it is dropped (a
/// late impact sound would not match its blow).
const ONE_SHOT_WAIT: f32 = 0.5;
/// Most one-shots waiting at once.
const MAX_QUEUED: usize = 32;

impl<O: AudioOut> GameAudio<O> {
    /// Records are read on the reader thread, never in the frame.
    pub fn new(out: O, world: Arc<World<'static>>) -> GameAudio<O> {
        let reader = Reader::spawn(Arc::clone(&world));
        GameAudio::with_reader(out, world, reader)
    }

    /// [`GameAudio::new`] that reads the models' sound names from `vfs`.
    pub fn with_files(out: O, world: Arc<World<'static>>, vfs: Arc<Vfs>) -> GameAudio<O> {
        let read = read::reading_with(Arc::clone(&world), Some(vfs));
        GameAudio::with_reader(out, world, Reader::spawn_with(read))
    }

    /// With the given reader (tests hold one back).
    pub fn with_reader(out: O, world: Arc<World<'static>>, reader: Reader) -> GameAudio<O> {
        GameAudio {
            out,
            bank: SoundBank::new(world).with_reads(reader.sender()),
            ambience: Ambience::default(),
            music: Music::default(),
            weather: WeatherAudio::default(),
            slow_loop: None,
            reader,
            asked: HashSet::new(),
            feet: HashMap::new(),
            land: HashMap::new(),
            worldspace: None,
            persistent: (None, Vec::new()),
            script_voices: HashMap::new(),
            script_instances: HashMap::new(),
            ended: Vec::new(),
            deferred: Vec::new(),
            deferred_at: HashMap::new(),
            deferred_volume: HashMap::new(),
            speech: HashSet::new(),
            speech_ended: Vec::new(),
            voices_held: false,
            voice_volume: 1.0,
            rng: Rng::new(0x5EED_A0D1_0000_0001),
            interior: false,
            reverb: None,
            queued: Vec::new(),
            ear: None,
            objects: Objects::default(),
            cues: cues::Cues::default(),
            stats: AudioStats::default(),
        }
    }

    /// Waits up to `timeout` for the reads asked so far (tests).
    pub fn settle(&mut self, timeout: Duration) {
        let end = Instant::now() + timeout;
        while self.pending_reads() > 0 {
            let left = end.saturating_duration_since(Instant::now());
            match self.reader.take_timeout(left) {
                Some(d) => self.take_read(d),
                None => break,
            }
        }
    }

    fn pending_reads(&self) -> usize {
        self.asked
            .iter()
            .filter(|c| !self.ambience.has_cell(**c))
            .count()
            + self.feet.values().filter(|f| f.is_none()).count()
            + self.land.values().filter(|l| l.is_none()).count()
            + self.objects.known.values().filter(|o| o.is_none()).count()
            + usize::from(self.cues.reading_names())
            + self.bank.pending()
    }

    fn take_read(&mut self, d: Done) {
        match d {
            Done::Cell(c) => {
                if self.asked.contains(&c.cell) {
                    self.stats.cells_read += 1;
                    self.ambience.add_cell(c);
                }
            }
            Done::Feet(a, s) => {
                self.feet.insert(a, Some(s));
            }
            Done::Record(a) => self.bank.apply(a),
            Done::Base(b, s) => {
                self.objects.known.insert(b, Some(s));
            }
            Done::Names(n) => self.cues.named(n),
            Done::Land(k, l) => {
                if let Some(e) = self.land.get_mut(&k) {
                    *e = Some(l);
                }
            }
        }
    }

    /// Plays the sound `id` (an `SNDR` or a `SOUN`) once at `position`:
    /// now when its descriptor is known, else once it is read (within
    /// `ONE_SHOT_WAIT`, half a second).
    pub fn play_at(&mut self, id: GlobalFormId, position: Vec3) {
        if let Some(def) = self.bank.sound(id) {
            play(
                &mut self.out,
                &mut self.bank,
                &mut self.rng,
                &def,
                Some(position),
                0.0,
            );
        } else if self.queued.len() < MAX_QUEUED {
            self.queued.push((id, Some(position), false, 0.0));
        }
    }

    /// Plays what the base object `base` sounds like when it does `act`,
    /// at `position` (`None`: placeless); asked before its record is read,
    /// once it is. A place out of the sound's earshot is not played, nor is
    /// a looping sound: nothing would stop it.
    pub fn play_object(&mut self, base: GlobalFormId, act: Act, position: impl Into<Option<Vec3>>) {
        let position = position.into();
        match self.objects.known.get(&base) {
            Some(Some(sounds)) => {
                for id in Arc::clone(sounds).of(act) {
                    if let Some(def) = self.bank.sound(*id) {
                        self.play_once(&def, position);
                    } else if self.queued.len() < MAX_QUEUED {
                        self.queued.push((*id, position, true, 0.0));
                    }
                }
                return;
            }
            Some(None) => {}
            None => {
                self.objects.known.insert(base, None);
                self.reader.ask(Job::Base(base));
            }
        }
        if self.objects.waiting.len() < MAX_QUEUED {
            self.objects.waiting.push((base, act, position, 0.0));
        }
    }

    /// A one-shot that is a thing's: see [`play_object`](Self::play_object).
    fn play_once(&mut self, def: &bank::SoundDef, position: Option<Vec3>) {
        let far = (def.attenuation.zip(position).zip(self.ear))
            .is_some_and(|((a, at), ear)| at.distance(ear) > a.max);
        if !def.looping && !far {
            play(
                &mut self.out,
                &mut self.bank,
                &mut self.rng,
                def,
                position,
                0.0,
            );
        }
    }

    /// The container whose menu is up (reference, base, place), each
    /// frame: it sounds as it opens and, once another or none is up, as it
    /// closes.
    pub fn show_container(&mut self, now: Option<(GlobalFormId, GlobalFormId, Vec3)>) {
        let was = self.objects.container;
        if was.map(|c| c.0) == now.map(|c| c.0) {
            return;
        }
        self.objects.container = now;
        if let Some((_, base, at)) = was {
            self.play_object(base, Act::Close, at);
        }
        if let Some((_, base, at)) = now {
            self.play_object(base, Act::Open, at);
        }
    }

    /// Starts the sound `id` at `position` and returns its voice, to move
    /// and stop a loop by; None while its descriptor is still being read.
    pub fn start_at(&mut self, id: GlobalFormId, position: Vec3) -> Option<VoiceId> {
        let def = self.bank.sound(id)?;
        play(
            &mut self.out,
            &mut self.bank,
            &mut self.rng,
            &def,
            Some(position),
            0.0,
        )
    }

    /// The loop heard while time is slowed, and the sound of its end.
    /// The records `MAGShoutSlowTimeActiveLP` and `...Out` name these and
    /// no record names those, so the engine plays them (CommonLibSSE-NG's
    /// `SlowTimeEffect` keeps a sound handle). TODO(unverified): that the
    /// loop starts with the effect and the other as it ends. The voices
    /// themselves keep their pitch (TODO(unverified)).
    pub fn slow_time(&mut self, on: bool) {
        match self.slow_loop {
            None if on => self.slow_loop = self.start_ui(SLOW_TIME_LOOP),
            Some(v) if !on => {
                self.out.stop(v, SLOW_TIME_FADE);
                self.slow_loop = None;
                self.play_ui(SLOW_TIME_OUT);
            }
            _ => {}
        }
    }

    /// [`play_at`](Self::play_at) for a sound with no place: a menu's.
    pub fn play_ui(&mut self, id: GlobalFormId) {
        if self.start_ui(id).is_none() && self.queued.len() < MAX_QUEUED {
            self.queued.push((id, None, false, 0.0));
        }
    }

    /// Starts the placeless sound `id` and returns its voice, to stop a
    /// loop by; None while its descriptor is still being read.
    pub fn start_ui(&mut self, id: GlobalFormId) -> Option<VoiceId> {
        let def = self.bank.sound(id)?;
        play(
            &mut self.out,
            &mut self.bank,
            &mut self.rng,
            &def,
            None,
            0.0,
        )
    }

    /// The objects' sounds whose base was read since they were asked.
    fn play_waiting(&mut self, dt: f32) {
        for (base, act, at, waited) in std::mem::take(&mut self.objects.waiting) {
            if matches!(self.objects.known.get(&base), Some(Some(_))) {
                self.play_object(base, act, at);
            } else if waited + dt < ONE_SHOT_WAIT {
                self.objects.waiting.push((base, act, at, waited + dt));
            }
        }
    }

    /// The queued one-shots whose descriptor came.
    fn play_queued(&mut self, dt: f32) {
        let mut queued = std::mem::take(&mut self.queued);
        queued.retain_mut(|(id, at, thing, waited)| {
            if let Some(def) = self.bank.sound(*id) {
                if *thing {
                    self.play_once(&def, *at);
                } else {
                    play(&mut self.out, &mut self.bank, &mut self.rng, &def, *at, 0.0);
                }
                return false;
            }
            *waited += dt;
            *waited < ONE_SHOT_WAIT
        });
        self.queued = queued;
    }

    /// One frame.
    pub fn update(&mut self, f: AudioFrame<'_>) {
        let t0 = Instant::now();
        let ear = Vec3::from_array(f.listener.position);
        self.ear = Some(ear);
        self.out.set_listener(f.listener);
        while let Some(d) = self.reader.try_take() {
            self.take_read(d);
        }
        self.play_waiting(f.world_dt);
        self.play_queued(f.world_dt);
        // Cells: read the new ones, forget the gone.
        let interior = f.worldspace.is_none();
        self.worldspace = f.worldspace;
        if interior != self.interior {
            self.interior = interior;
            self.feet.clear();
        }
        // Outdoors the worldspace's persistent cell holds sound markers
        // too.
        if self.persistent.0 != f.worldspace {
            let cells = f
                .worldspace
                .map_or_else(Vec::new, |ws| self.bank.world().persistent_cells(ws));
            self.persistent = (f.worldspace, cells);
        }
        let mut shown = f.cells.to_vec();
        shown.extend(&self.persistent.1);
        for c in &shown {
            if self.asked.insert(*c) {
                self.reader.ask(Job::Cell(*c));
            }
        }
        self.asked.retain(|c| shown.contains(c));
        self.ambience.keep_cells(&shown);
        let mut runtime = f.runtime;
        self.scripts(runtime.as_deref_mut());
        self.ambience.weather_class = f.weather.as_ref().map_or(0, |w| w.class);
        let rt = runtime.as_deref();
        self.ambience.update(
            &mut self.out,
            &mut self.bank,
            &mut self.rng,
            ear,
            f.here,
            f.world_dt,
            &|e| rt.map_or(e.off, |rt| rt.is_disabled(e.reference)),
        );
        self.weather.update(
            &mut self.out,
            &mut self.bank,
            &mut self.rng,
            f.weather.as_ref(),
        );
        if self.ambience.reverb != self.reverb {
            self.reverb = self.ambience.reverb;
            self.out.set_reverb(self.reverb);
        }
        // Ready before the first line is said.
        self.bank.outputs();
        let location = self.location_music(f.here, f.worldspace);
        let rt = runtime.as_deref();
        // Combat music while anyone attacks the player.
        let combat = rt
            .filter(|rt| !rt.attackers_of(rt.player()).is_empty())
            .and_then(|_| self.bank.defaults())
            .and_then(|d| d.combat_music);
        // Without a runtime no track is held back by its conditions.
        let pass =
            |c: &[sky_conditions::Cond]| rt.is_none_or(|rt| rt.conditions_pass(rt.player(), c));
        self.music.update(
            &mut self.out,
            &mut self.bank,
            &mut self.rng,
            &MusicInput {
                location,
                combat,
                pass: &pass,
                dt: f.dt,
            },
        );
        self.stats.footsteps_raised += f.footsteps.len() as u64;
        for step in f.footsteps {
            self.footstep(&step);
        }
        for (key, volume, paused) in self.bank.take_category_changes() {
            self.out.set_category(key, volume, paused);
        }
        self.out.advance(f.dt);
        for e in self.out.update() {
            let (id, played) = match e {
                Event::Finished(id) => (id, true),
                Event::Failed(id, _) => (id, false),
            };
            if self.speech.remove(&id) {
                self.speech_ended.push((id, played));
                if self.speech_ended.len() > MAX_SCRIPT_VOICES {
                    self.speech_ended.remove(0);
                }
            }
            if let Some(i) = self.script_instances.remove(&id) {
                self.script_voices.remove(&i);
                self.ended.push(i);
            }
        }
        match runtime {
            Some(rt) => {
                for i in self.ended.drain(..) {
                    rt.sound_finished(i);
                }
            }
            None if self.ended.len() > MAX_SCRIPT_VOICES => self.ended.clear(),
            None => {}
        }
        let took = t0.elapsed();
        self.stats.frames += 1;
        self.stats.update_time += took;
        self.stats.update_max = self.stats.update_max.max(took);
    }

    /// The falloff of a line heard through the output model `over`, the
    /// dialogue one without (CK wiki "Topic Info", "Audio Output
    /// Override"); `None`: it has no place and is heard anywhere.
    pub fn voice_model(&mut self, over: Option<GlobalFormId>) -> Option<Attenuation> {
        let default = Some(SPEECH_ATTENUATION);
        let Some(o) = self.bank.outputs() else {
            return default;
        };
        let model = over.or(o.dialogue);
        model
            .and_then(|m| o.models.get(&m).copied())
            .unwrap_or(default)
    }

    /// Plays the voice file `path` (a dialogue line) at `position` (`None`:
    /// in the player's head, whatever its output model), heard through the
    /// output model `over` ([`GameAudio::voice_model`]).
    pub fn speak(
        &mut self,
        path: &str,
        position: Option<[f32; 3]>,
        over: Option<GlobalFormId>,
    ) -> VoiceId {
        let model = self.voice_model(over);
        let id = self.out.play(
            path,
            PlayParams {
                position: position.filter(|_| model.is_some()),
                attenuation: model.unwrap_or(SPEECH_ATTENUATION),
                category: bank::VOICE_CATEGORY,
                ..PlayParams::default()
            },
        );
        self.speech.insert(id);
        id
    }

    /// The player's volumes: of everything, and of the settings' sound
    /// categories by form id and editor id. Heard at once. Music and
    /// spoken lines are under none of the records' categories here: they
    /// take those of `AudioCategoryMUS` and `AudioCategoryVOCGeneral`.
    pub fn set_user_volumes(
        &mut self,
        master: f32,
        categories: &HashMap<GlobalFormId, (&str, f32)>,
    ) {
        let of = |editor_id: &str| {
            let found = categories.values().find(|c| c.0 == editor_id);
            master * found.map_or(1.0, |c| c.1)
        };
        self.out.set_category(0, master, false);
        self.out
            .set_category(bank::MUSIC_CATEGORY, of("AudioCategoryMUS"), false);
        self.voice_volume = of("AudioCategoryVOCGeneral");
        self.out
            .set_category(bank::VOICE_CATEGORY, self.voice_volume, self.voices_held);
        let by_id = categories.iter().map(|(&id, c)| (id, c.1)).collect();
        self.bank.set_user_volumes(master, by_id);
        for (key, volume, paused) in self.bank.take_category_changes() {
            self.out.set_category(key, volume, paused);
        }
    }

    /// Has the spoken lines wait where they are, or go on. In the data
    /// their category, `AudioCategoryVOCGeneral`, lies under
    /// `AudioCategoryPausedDuringMenu`: a menu that stops the world holds
    /// them.
    pub fn hold_voices(&mut self, held: bool) {
        if self.voices_held != held {
            self.voices_held = held;
            self.out
                .set_category(bank::VOICE_CATEGORY, self.voice_volume, held);
        }
    }

    /// Moves a spoken line that has a place to where its speaker is now,
    /// or silences it (`heard` false: the speaker is in another space).
    pub fn place_speech(&mut self, id: VoiceId, position: [f32; 3], heard: bool) {
        if self.speech.contains(&id) {
            self.out.set_position(id, position);
            self.out.set_volume(id, if heard { 1.0 } else { 0.0 });
        }
    }

    /// Seconds into the line of the spoken voice `id` (`None` while it
    /// loads, or once it ended).
    pub fn speech_seconds(&self, id: VoiceId) -> Option<f32> {
        self.speech
            .contains(&id)
            .then(|| self.out.played_seconds(id))
            .flatten()
    }

    /// Cuts a spoken line off; its end is not reported.
    pub fn stop_speech(&mut self, id: VoiceId) {
        if self.speech.remove(&id) {
            self.out.stop(id, SPEECH_CUT_FADE);
        }
    }

    /// Spoken lines that ended since the last call (`false`: the file
    /// could not be played).
    pub fn take_speech_ended(&mut self) -> Vec<(VoiceId, bool)> {
        std::mem::take(&mut self.speech_ended)
    }

    /// The location's music: the cell's or its region's, else the
    /// worldspace's.
    fn location_music(
        &mut self,
        here: Option<GlobalFormId>,
        worldspace: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        if let Some(h) = here {
            match self.ambience.cell(h) {
                Some(c) if c.music.is_some() => return c.music,
                Some(_) => {}
                // Its record is still being read (a door just gone
                // through): the music of the place left goes on.
                None => {
                    if let Some(m) = self.music.location_held() {
                        return Some(m);
                    }
                }
            }
        }
        self.bank.world_music(worldspace?)
    }

    /// Plays a foot event: the actor's footstep set's sound for the event
    /// and gait, at its feet.
    fn footstep(&mut self, step: &Footstep) {
        if let Some(id) = crate::ai::swim_sound(&step.event) {
            self.play_at(id, step.feet);
            self.stats.footsteps_heard += 1;
            return;
        }
        let sounds = match self.feet.get(&step.actor) {
            Some(Some(s)) => Arc::clone(s),
            Some(None) => return,
            None => {
                self.feet.insert(step.actor, None);
                self.reader.ask(Job::Feet(step.actor, self.interior));
                return;
            }
        };
        let gait = if step.speed >= RUN_SPEED {
            GAIT_RUN
        } else {
            GAIT_WALK
        };
        let Some(step_sounds) = sounds.step(&step.event, gait) else {
            self.stats.footsteps_silent += 1;
            return;
        };
        let materials = self
            .ground_material(step)
            .and_then(|m| Some(self.bank.materials()?.chain(m)))
            .unwrap_or_default();
        if !materials.is_empty() {
            self.stats.footsteps_on_material += 1;
        }
        let Some(def) = step_sounds.on(&materials).and_then(|s| self.bank.sound(s)) else {
            self.stats.footsteps_silent += 1;
            return;
        };
        if play(
            &mut self.out,
            &mut self.bank,
            &mut self.rng,
            &def,
            Some(step.feet),
            0.0,
        )
        .is_some()
        {
            self.stats.footsteps_heard += 1;
        }
    }

    /// The material (`MATT`) under a foot, when known.
    fn ground_material(&mut self, step: &Footstep) -> Option<GlobalFormId> {
        match step.ground {
            Ground::Unknown => None,
            Ground::Havok(id) => self.bank.materials()?.by_havok.get(&id).copied(),
            Ground::Water => Some(MATERIAL_WATER),
            Ground::Land => {
                let ws = self.worldspace?;
                let (gx, gy) = (
                    (step.feet.x / CELL_SIZE).floor(),
                    (step.feet.y / CELL_SIZE).floor(),
                );
                let key = (ws, gx as i32, gy as i32);
                let land = match self.land.get(&key) {
                    Some(Some(l)) => Arc::clone(l),
                    Some(None) => return None,
                    None => {
                        if self.land.len() >= MAX_LAND_CELLS {
                            self.land.retain(|_, l| l.is_none());
                        }
                        self.land.insert(key, None);
                        self.reader.ask(Job::Land(ws, key.1, key.2));
                        return None;
                    }
                };
                let local = (step.feet.x - gx * CELL_SIZE, step.feet.y - gy * CELL_SIZE);
                // Land without a material is the default land material.
                land.at(local.0, local.1)
                    .or_else(|| self.bank.defaults()?.land_material)
            }
        }
    }

    /// Carries out what scripts asked.
    fn scripts(&mut self, runtime: Option<&mut Runtime>) {
        match runtime {
            Some(rt) => {
                let requests = rt.take_sound_requests();
                let player = rt.player();
                // The player's own sounds come from his head, where the
                // listener is, not from his position: his feet.
                let head = |s| {
                    let up = if s == player { EYE_HEIGHT } else { 0.0 };
                    rt.position(s).map(|[x, y, z]| [x, y, z + up])
                };
                self.requests(requests, head);
            }
            // Plays still waiting on a read go on without the runtime.
            None if !self.deferred.is_empty() => self.requests(Vec::new(), |_| None),
            None => {}
        }
    }

    /// Carries out script requests; `position` places a source reference.
    pub fn requests(
        &mut self,
        requests: Vec<SoundRequest>,
        position: impl Fn(GlobalFormId) -> Option<[f32; 3]>,
    ) {
        // Plays waiting on a record read go first, in order.
        let waiting: Vec<SoundRequest> = std::mem::take(&mut self.deferred)
            .into_iter()
            .map(|d| d.request)
            .collect();
        for r in waiting.into_iter().chain(requests) {
            match r {
                SoundRequest::Play {
                    instance,
                    sound,
                    source,
                } => {
                    let def = match self.bank.lookup_sound(sound) {
                        Lookup::Ready(d) => Some(d),
                        Lookup::Missing => None,
                        Lookup::Pending => {
                            let at = source.and_then(&position);
                            self.defer(
                                SoundRequest::Play {
                                    instance,
                                    sound,
                                    source,
                                },
                                at,
                            );
                            continue;
                        }
                    };
                    let saved = self.deferred_at.remove(&instance).flatten();
                    let volume = self.deferred_volume.remove(&instance);
                    let at = source
                        .and_then(|s| saved.or_else(|| position(s)))
                        .map(Vec3::from_array);
                    let voice = def.and_then(|def| {
                        play(&mut self.out, &mut self.bank, &mut self.rng, &def, at, 0.0)
                    });
                    match voice {
                        Some(v) => {
                            self.stats.script_plays += 1;
                            if let Some(volume) = volume {
                                self.out.set_volume(v, volume);
                            }
                            if self.script_voices.len() >= MAX_SCRIPT_VOICES
                                && let Some(old) = self.script_voices.keys().min().copied()
                                && let Some(ov) = self.script_voices.remove(&old)
                            {
                                // Forgotten: a script waiting on it goes on.
                                self.script_instances.remove(&ov);
                                self.ended.push(old);
                            }
                            self.script_voices.insert(instance, v);
                            self.script_instances.insert(v, instance);
                        }
                        None => {
                            // Nothing to play: a waiting script goes on.
                            self.stats.script_unresolved += 1;
                            self.ended.push(instance);
                        }
                    }
                }
                SoundRequest::Stop { instance } if self.is_deferred(instance) => {
                    self.deferred.retain(|d| !matches!(d.request, SoundRequest::Play { instance: i, .. } if i == instance));
                    self.deferred_at.remove(&instance);
                    self.deferred_volume.remove(&instance);
                    self.ended.push(instance);
                }
                SoundRequest::SetVolume { instance, volume } if self.is_deferred(instance) => {
                    self.deferred_volume.insert(instance, volume);
                }
                SoundRequest::Stop { instance } => {
                    if let Some(v) = self.script_voices.get(&instance) {
                        self.out.stop(*v, 0.05);
                    }
                }
                SoundRequest::SetVolume { instance, volume } => {
                    if let Some(v) = self.script_voices.get(&instance) {
                        self.out.set_volume(*v, volume);
                    }
                }
                SoundRequest::MusicAdd(m) => self.music.add(m),
                SoundRequest::MusicRemove(m) => self.music.remove(m),
                SoundRequest::Category {
                    category,
                    volume,
                    muted,
                    paused,
                    ..
                } => self.bank.change_category(category, volume, muted, paused),
            }
        }
    }

    fn is_deferred(&self, instance: i32) -> bool {
        self.deferred
            .iter()
            .any(|d| matches!(d.request, SoundRequest::Play { instance: i, .. } if i == instance))
    }

    /// Keeps a play until its sound is read; at most
    /// [`MAX_SCRIPT_VOICES`] wait (the oldest then ends unplayed).
    fn defer(&mut self, request: SoundRequest, at: Option<[f32; 3]>) {
        if let SoundRequest::Play { instance, .. } = request {
            // A retry without the runtime keeps where the source was.
            let e = self.deferred_at.entry(instance).or_insert(None);
            if at.is_some() {
                *e = at;
            }
        }
        if self.deferred.len() >= MAX_SCRIPT_VOICES {
            let old = self.deferred.remove(0);
            if let SoundRequest::Play { instance, .. } = old.request {
                self.deferred_at.remove(&instance);
                self.deferred_volume.remove(&instance);
                self.ended.push(instance);
            }
        }
        self.deferred.push(Deferred { request });
    }

    /// A save was loaded: what scripts of the game left behind play, pushed
    /// and changed stops. Every field is named: a new one has to be put in
    /// its place here.
    // TODO(unverified): no public source says what the original keeps of a
    // script's music or category changes across a load; none of it is in
    // our saves.
    pub fn forget_game(&mut self) {
        let GameAudio {
            out,
            bank,
            music,
            script_voices,
            script_instances,
            ended,
            deferred,
            deferred_at,
            deferred_volume,
            queued,
            objects,
            cues,
            // Of the place, the actors and the load order, not of the game.
            ambience: _,
            weather: _,
            reader: _,
            asked: _,
            feet: _,
            land: _,
            worldspace: _,
            persistent: _,
            // Lines are cut by whoever spoke them.
            speech: _,
            speech_ended: _,
            // The menus' and the settings', not the game's.
            voices_held: _,
            voice_volume: _,
            rng: _,
            interior: _,
            ear: _,
            reverb: _,
            stats: _,
            slow_loop,
        } = self;
        if let Some(v) = slow_loop.take() {
            out.stop(v, 0.05);
        }
        for (_, v) in script_voices.drain() {
            out.stop(v, 0.05);
        }
        script_instances.clear();
        ended.clear();
        deferred.clear();
        deferred_at.clear();
        deferred_volume.clear();
        queued.clear();
        // A container up in the old game closes without a sound.
        objects.waiting.clear();
        objects.container = None;
        cues.stop_all(out);
        music.forget_game(out);
        bank.forget_category_changes();
    }

    /// Stops the ambience (the player left the space).
    pub fn leave(&mut self) {
        self.cues.stop_all(&mut self.out);
        self.ambience.stop_all(&mut self.out);
        self.weather.stop_all(&mut self.out);
    }
}

impl GameAudio<Engine> {
    /// What the audio cost over the run, for the exit report.
    pub fn report(&self) -> String {
        let e = self.out.stats();
        let s = &self.stats;
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        format!(
            "audio: {:?} backend at {} Hz; mixing {:.2}% of a core ({} blocks, {:.3} ms worst), \
             {} underruns; {} files decoded in {:.0} ms ({:.1} ms worst), {} streamed, \
             {} failed, {:.1} MB cached; game side {:.3} ms mean, {:.3} ms worst over {} frames; \
             {} cells read, {} foot events, {} heard ({} without a sound, {} on a known \
             material), {} script sounds ({} unresolved), {} music tracks ({} finales), \
             {} thunderclaps",
            e.backend.unwrap_or(Backend::Null),
            e.sample_rate,
            e.mix_load() * 100.0,
            e.mixed_blocks,
            ms(e.mix_max),
            e.underruns,
            e.decoded_files,
            ms(e.decode_time),
            ms(e.decode_max),
            e.streams,
            e.failures,
            e.cache_bytes as f64 / 1e6,
            ms(s.update_time) / s.frames.max(1) as f64,
            ms(s.update_max),
            s.frames,
            s.cells_read,
            s.footsteps_raised,
            s.footsteps_heard,
            s.footsteps_silent,
            s.footsteps_on_material,
            s.script_plays,
            s.script_unresolved,
            self.music.tracks_started,
            self.music.finales_started,
            self.weather.thunder_played,
        )
    }
}

#[cfg(test)]
mod tests;
