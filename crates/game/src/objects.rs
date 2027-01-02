//! Objects that move by a behavior graph: levers, pull chains, gates,
//! puzzle pillars, movable statics (Helgen keep's falling hall), and the
//! benches with a graph (`mark_furniture`).
//!
//! Their models name a behavior project (`BSBehaviorGraphExtraData`)
//! with a Havok skeleton and animations, the kind actors have
//! ([`sky_hkx::graph`]). `attach` reads it on the thread that reads a
//! cell; [`ObjectGraphs`] runs one graph per loaded reference, takes the
//! events scripts send (`PlayAnimation`) and gives back the events the
//! graph raised and how far its nodes moved. Only graphs on the way
//! somewhere are stepped: one that stands still costs nothing per frame.
//! A graph is first stepped when sent an event, so a model that moves by
//! itself (the Eye of Magnus, cave worms) stands still when loaded (issue
//! #478). One started in the state it was left in
//! ([`sky_runtime::object_state`]) is run on until it rests before it is
//! first posed.
//!
//! A state may play one of the NIF's own sequences instead (word walls,
//! the words on High Hrothgar's floor): the sequence runs while the state
//! is played and raises its text keys (`object_sequences`), and
//! the scene is told what to show ([`Playing`]).
//!
//! A bench is sent the events its user's graph raises
//! ([`crate::bench_use`]) and shows what its states play ([`Playing`]):
//! the grindstone's clips turn the stone and its sequence `Sparks`
//! sprays, the forge's `Bellows` and `Hammer` move it and flare. No
//! public page says the game hands the events over; the vanilla human
//! graph raises exactly the names the benches' graphs take
//! (`BlacksmithSharpeningWheelSpin`, `Bellows`), and nothing in it waits
//! for them. Once its user is gone it is taken back to its start and left
//! there (the sawmill keeps the log on its chute, for its script to cut).
//! Its states are not saved: a load finds nobody at work.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use crate::furniture::FurnitureRecord;
use crate::object_sequences::{self, Clock, Sequence};
use glam::Mat4;
use sky_hkx::AnimationContainer;
use sky_hkx::graph::{ClipSample, Instance, Project};
use sky_loadorder::GlobalFormId;
use sky_nif::{ExtraValue, Nif};
use sky_render::anim::{Layer, PoseScratch, Rig};
use sky_render::skin::Skeleton;
use sky_render::{NodePoses, Playing};
use sky_runtime::AnimationGraph;

/// A graph that has not changed for this long is at rest: longer than the
/// waits some graphs have in them.
const REST_SECONDS: f32 = 10.0;

/// A graph started in the states it was left in is run this far before it
/// is first posed, so that it stands where it was: updates of
/// [`SETTLE_STEP`] seconds, at most this many.
const SETTLE_UPDATES: usize = 100;
const SETTLE_STEP: f32 = 0.5;

/// A part that stood still this long no longer strikes: longer than a
/// frame of a slow machine.
const STRIKING_SECONDS: f32 = 0.2;

/// What takes a bench back to its start once its user is gone: the
/// grindstone's wildcard, and the event every state of the forge takes.
/// TODO(unverified): what the original sends then.
const LEFT: [&str; 2] = ["IdleForceDefaultState", "end"];

/// Events kept for a graph to take later; more are lost.
const MOST_HELD: usize = 8;

/// Updates a held event waits for a graph to raise nothing: one that
/// raises events every update gets it anyway.
const MOST_WAITED: u8 = 8;

/// A model's behavior project and what poses its nodes.
pub struct ObjectModel {
    project: Arc<Project>,
    /// What scripts may send and wait for.
    pub events: Arc<AnimationGraph>,
    skeleton: Skeleton,
    rig: Option<Rig>,
    clips: Vec<Option<AnimationContainer>>,
    /// The NIF's own.
    sequences: Vec<Sequence>,
    /// NIF block → the skeleton node it hangs from.
    blocks: Vec<(u32, usize)>,
    /// The machine states of a graph nothing was sent to.
    start: Vec<(u64, i32)>,
    /// A bench's.
    bench: bool,
}

impl std::fmt::Debug for ObjectModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObjectModel").finish_non_exhaustive()
    }
}

impl PartialEq for ObjectModel {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl ObjectModel {
    /// Reads `model` and the project it names; `None` for a model without
    /// one, or one that does not load.
    pub fn read(
        model: &str,
        bench: bool,
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Option<ObjectModel> {
        let nif = Nif::parse(&read(model)?).ok()?;
        let file = nif.blocks().iter().find_map(|b| match b {
            sky_nif::Block::ExtraData(e) => match &e.value {
                ExtraValue::BehaviorGraph { file, .. } => file.as_deref(),
                _ => None,
            },
            _ => None,
        })?;
        let project = Project::load_shared(&format!("meshes/{file}"), read).ok()?;
        let container = |path: String| AnimationContainer::parse(&read(&path)?).ok();
        let clips: Vec<_> = (0..project.character.animations.len() as u32)
            .map(|i| project.animation_path(i).and_then(container))
            .collect();
        let skeleton = Skeleton::from_nif(&nif);
        let rig = container(project.rig_path())
            .zip(clips.iter().flatten().next())
            .and_then(|(s, idle)| Rig::new(&skeleton, Arc::new(s), Arc::new(idle.clone()), model));
        let mut blocks = Vec::new();
        let mut at: HashMap<u32, usize> = HashMap::new();
        for v in nif.walk() {
            let own = nif
                .get::<sky_nif::NiNode>(v.index)
                .and_then(|n| n.av.name())
                .and_then(|n| skeleton.index.get(&n.to_ascii_lowercase()).copied());
            let node = own.or_else(|| v.parent.and_then(|p| at.get(&p).copied()));
            if let Some(n) = node {
                at.insert(v.index, n);
                blocks.push((v.index, n));
            }
        }
        let mut first = Instance::new(&project);
        first.update(&project, 0.0);
        Some(ObjectModel {
            bench,
            start: first.machine_states(),
            events: Arc::new(AnimationGraph::new(
                project.events.iter().map(String::as_str),
            )),
            project,
            skeleton,
            rig,
            clips,
            sequences: object_sequences::read(&nif),
            blocks,
        })
    }

    /// The nodes posed by `clips`.
    fn pose(&self, clips: &[ClipSample], scratch: &mut PoseScratch) -> NodePoses {
        let Some(rig) = &self.rig else {
            return NodePoses::default();
        };
        let layers: Vec<Layer<'_>> = clips
            .iter()
            .filter_map(|c| {
                Some(Layer {
                    clip: self.clips.get(c.animation as usize)?.as_ref()?,
                    time: c.time,
                    weight: c.weight,
                    raw_weight: c.raw_weight,
                    bones: c.mask.map(|m| self.project.bone_weights(m)),
                })
            })
            .collect();
        let (mut rest, mut posed) = (Vec::new(), Vec::new());
        self.skeleton.world(&[], &mut rest);
        rig.blend(&self.skeleton, &layers, scratch, &mut posed);
        let delta: Vec<Mat4> = posed
            .iter()
            .zip(&rest)
            .map(|(p, r)| *p * r.inverse())
            .collect();
        Arc::new(
            self.blocks
                .iter()
                .filter_map(|&(block, n)| {
                    let d = *delta.get(n)?;
                    (d.is_finite() && !d.abs_diff_eq(Mat4::IDENTITY, 1e-4)).then_some((block, d))
                })
                .collect(),
        )
    }
}

/// "Is Perch" among a `FURN`'s `MNAM` flags (xEdit's
/// `wbDefinitionsTES5.pas`).
pub(crate) const IS_PERCH: u32 = 0x0400_0000;

/// The keyword of the sawmill's furniture, which is no workbench
/// (`FurnitureResourceObjectSawmill`).
const SAWMILL: GlobalFormId = GlobalFormId(0x0008_8107);

/// Marks for [`attach`] the furniture among `refs` whose models may have
/// a graph: the dragon perches (Helgen's tower wall is one), and the
/// benches, which are the workbenches and the sawmill.
///
/// TODO(unverified): the original runs the graph of every model that
/// names one. The other furniture with one (levers, the dwemer pipes and
/// ports creatures come out of, coffins, shackles) is left as it was:
/// not tried (issue #525).
pub(crate) fn mark_furniture(world: &sky_world::World<'_>, refs: &mut [crate::adapt::CellRef]) {
    for r in refs.iter_mut().filter(|r| !r.activator) {
        let Some(base) = r.base else { continue };
        let Some(f) = FurnitureRecord::read(world, base) else {
            continue;
        };
        r.bench = f.keywords.contains(&SAWMILL) || crate::crafting::bench_of(world, base).is_some();
        r.activator = r.bench || f.flags & IS_PERCH != 0;
    }
}

/// Reads the graphs of the references a cell read marked as activators
/// (off the frame thread); a model is read once.
pub(crate) fn attach(read: &dyn Fn(&str) -> Option<Vec<u8>>, refs: &mut [crate::adapt::CellRef]) {
    type Read = HashMap<(String, bool), Option<Arc<ObjectModel>>>;
    static MODELS: OnceLock<Mutex<Read>> = OnceLock::new();
    let models = MODELS.get_or_init(Default::default);
    for r in refs.iter_mut().filter(|r| r.activator) {
        let Some(path) = r.draw.as_ref().map(|d| sky_vfs::normalize_path(&d.model)) else {
            continue;
        };
        let key = (path, r.bench);
        let known = models
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .cloned();
        r.object = known.unwrap_or_else(|| {
            // Not remembered while there is nothing to read it with.
            read(&key.0)?;
            let m = ObjectModel::read(&key.0, key.1, read).map(Arc::new);
            models
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, m.clone());
            m
        });
    }
}

struct Object {
    model: Arc<ObjectModel>,
    graph: Instance,
    clips: Vec<ClipSample>,
    states: Vec<(u64, i32)>,
    /// The states last told of.
    kept: Vec<(u64, i32)>,
    pose: NodePoses,
    /// Seconds nothing changed.
    still: f32,
    /// Seconds since a node last moved.
    unmoved: f32,
    /// Whether the last step raised events the graph has yet to take.
    owes: bool,
    /// Events sent while it did:
    /// it takes one transition an update, and a script woken by an event
    /// sends the next before the graph has moved on the others of that
    /// update (a spike wall's `180Back` after `Done` and `Trans`).
    held: Vec<String>,
    /// Updates the held events have waited.
    waited: u8,
    /// How far the sequences are; not a bench's, which starts them over
    /// by its user's events.
    clock: Clock,
    /// What the scene was last told to play: a bench that was sent
    /// something, or another object no longer playing as it started.
    playing: Option<Arc<Playing>>,
    /// A bench whose user is gone: the seconds it is still stepped, to
    /// finish its way back.
    leaving: Option<f32>,
    /// A bench a script has sent on: whoever leaves it, the script's work
    /// may still be going on, so it is stepped as other objects are.
    scripted: bool,
}

impl Object {
    /// One update: whether the graph may have more to do.
    fn update(&mut self, dt: f32) -> bool {
        let p = &self.model.project;
        let clips = self.graph.update(p, dt);
        let same = clips == self.clips.as_slice();
        self.clips.clear();
        self.clips.extend_from_slice(clips);
        let states = self.graph.machine_states();
        let moved = !same || states != self.states || self.graph.fading();
        self.states = states;
        moved || !self.graph.raised().is_empty()
    }

    /// A bench's: what it plays from now is what its state plays, from
    /// the start when that is new or `again`. Whether it changed.
    fn play(&mut self, again: bool) -> bool {
        if !self.model.bench {
            return false;
        }
        let sequences = self.graph.sequences(&self.model.project);
        let old = self.playing.as_deref();
        if !again && old.is_some_and(|p| p.sequences == sequences) {
            return false;
        }
        let cue = old.map_or(0, |p| p.cue.wrapping_add(1));
        self.playing = Some(Arc::new(Playing {
            sequences,
            at: Vec::new(),
            cue,
        }));
        true
    }

    /// Has the clock follow the state; whether what plays changed.
    fn follow(&mut self) -> bool {
        if self.model.bench || self.model.sequences.is_empty() {
            return false;
        }
        let names = self.graph.sequences(&self.model.project);
        self.clock.follow(&self.model.sequences, &names)
    }

    /// Tells of what the clock runs; `cues` is [`ObjectGraphs::cues`].
    fn retell(&mut self, cues: &mut u32) {
        *cues = cues.wrapping_add(1);
        let cue = *cues;
        self.playing = Some(self.clock.playing(&self.model.sequences, cue));
    }

    fn raised(&self) -> Vec<String> {
        let names = &self.model.project.events;
        self.graph
            .raised()
            .iter()
            .filter_map(|&e| names.get(usize::from(e)).cloned())
            .collect()
    }
}

/// What a step did to one object.
#[derive(Debug)]
pub struct Stepped {
    pub id: GlobalFormId,
    /// The nodes, when they are not where they were.
    pub pose: Option<NodePoses>,
    /// The events the graph raised, in order.
    pub events: Vec<String>,
    /// The machine states, when they are not those told of last; empty
    /// for a graph back as its project starts.
    pub states: Option<Vec<(u64, i32)>>,
    /// It came to rest: it raises nothing more until sent an event.
    pub rested: bool,
    /// What it plays changed ([`ObjectGraphs::playing`]).
    pub played: bool,
}

/// The graphs of the loaded objects.
#[derive(Default)]
pub struct ObjectGraphs {
    objects: HashMap<GlobalFormId, Object>,
    /// The ones to step, in a fixed order.
    active: BTreeSet<GlobalFormId>,
    scratch: PoseScratch,
    /// Benches whose sequence started over since the last step.
    replayed: Vec<GlobalFormId>,
    /// The last [`Playing::cue`] told of an object other than a bench.
    cues: u32,
}

impl ObjectGraphs {
    /// Drops every graph, for a load. The cues go on: the scene keeps its
    /// instances, and would take a sequence that starts over in the loaded
    /// game for the one it is playing.
    pub fn clear(&mut self) {
        *self = ObjectGraphs {
            cues: self.cues,
            ..ObjectGraphs::default()
        };
    }

    /// Starts the graph of `id`: in its project's start state, or, where
    /// it was left (`kept`, a [`Stepped::states`]), standing as it did
    /// then. Returns its pose.
    pub fn insert(
        &mut self,
        id: GlobalFormId,
        model: Arc<ObjectModel>,
        kept: Option<&[(u64, i32)]>,
    ) -> NodePoses {
        // A bench starts over: a load finds nobody at it.
        let kept = kept.filter(|_| !model.bench);
        let mut o = Object {
            clock: Clock::default(),
            playing: None,
            leaving: None,
            scripted: false,
            graph: Instance::new(&model.project),
            kept: kept.unwrap_or(&model.start).to_vec(),
            model,
            clips: Vec::new(),
            states: Vec::new(),
            pose: NodePoses::default(),
            still: 0.0,
            unmoved: f32::INFINITY,
            owes: false,
            held: Vec::new(),
            waited: 0,
        };
        o.graph.hold_user_controlled();
        if o.model.bench {
            o.graph.play_weightless_sequences();
        }
        if let Some(kept) = kept {
            o.graph.restore(kept);
        }
        o.update(0.0);
        // What was on its way when it was left arrives before it is seen.
        let mut settling = kept.is_some();
        for _ in 0..SETTLE_UPDATES {
            if !settling {
                break;
            }
            o.still = if o.update(SETTLE_STEP) {
                0.0
            } else {
                o.still + SETTLE_STEP
            };
            settling = o.still < REST_SECONDS;
        }
        o.follow();
        if kept.is_some() {
            let (graph, model) = (&o.graph, &o.model);
            let awaits = |key: &str| graph.would_take(&model.project, key);
            o.clock.resume(&model.sequences, awaits);
            // On its way again, so that what it awaits comes.
            settling |= o.clock.running(&model.sequences);
            if o.states != o.model.start && !o.model.sequences.is_empty() {
                o.retell(&mut self.cues);
            }
        }
        o.pose = o.model.pose(&o.clips, &mut self.scratch);
        let pose = Arc::clone(&o.pose);
        self.active.remove(&id);
        if settling {
            self.active.insert(id);
        }
        self.objects.insert(id, o);
        pose
    }

    pub fn remove(&mut self, id: GlobalFormId) -> bool {
        self.active.remove(&id);
        self.objects.remove(&id).is_some()
    }

    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    pub fn contains(&self, id: GlobalFormId) -> bool {
        self.objects.contains_key(&id)
    }

    /// The pose `id` is drawn and collides in.
    pub fn pose(&self, id: GlobalFormId) -> Option<NodePoses> {
        self.objects.get(&id).map(|o| Arc::clone(&o.pose))
    }

    /// Whether `id` is a bench's graph.
    pub fn is_bench(&self, id: GlobalFormId) -> bool {
        self.objects.get(&id).is_some_and(|o| o.model.bench)
    }

    /// Whether `id` has anything to tell the scene to play.
    pub fn plays(&self, id: GlobalFormId) -> bool {
        let can = |o: &Object| o.model.bench || !o.model.sequences.is_empty();
        self.objects.get(&id).is_some_and(can)
    }

    /// What the scene is to play for `id`: None while it plays what it
    /// started with, and for a bench nothing was sent to.
    pub fn playing(&self, id: GlobalFormId) -> Option<Arc<Playing>> {
        let o = self.objects.get(&id)?;
        let told = o.playing.as_ref()?;
        Some(if o.model.bench {
            Arc::clone(told)
        } else {
            // As far as they are now: the scene may have just got it.
            o.clock.playing(&o.model.sequences, told.cue)
        })
    }

    /// Hands the bench `id` an event its user's graph raised. One that
    /// names a sequence the bench plays starts it over: the smith raises
    /// `Hammer` once a blow, and the forge's state does not take it twice.
    pub fn user_event(&mut self, id: GlobalFormId, event: &str) {
        let bench = self.objects.get_mut(&id).filter(|o| o.model.bench);
        let Some(o) = bench.filter(|o| o.model.project.event(event).is_some()) else {
            return;
        };
        let again = o
            .playing
            .as_deref()
            .is_some_and(|p| (p.sequences.iter()).any(|s| s.eq_ignore_ascii_case(event)));
        if again {
            o.play(true);
            o.still = 0.0;
            self.replayed.push(id);
            // Told to the scene at the next step.
            self.active.insert(id);
        }
        self.hand(id, event);
    }

    /// The user of the bench `id` is gone: it goes back to its start and
    /// then stands, unless a script works it: the sawmill's cut goes on
    /// for 49 seconds, time enough to sit down there and leave again.
    pub fn leave(&mut self, id: GlobalFormId) {
        // One that was never sent anything has nothing to leave. One that
        // came to rest while used (the bellows' sequence outlasts the
        // wait) still has.
        let used = |o: &Object| o.playing.is_some();
        if !self.active.contains(&id) && !self.objects.get(&id).is_some_and(used) {
            return;
        }
        for event in LEFT {
            self.hand(id, event);
        }
        if let Some(o) = self.objects.get_mut(&id).filter(|o| o.model.bench) {
            o.leaving = (!o.scripted).then_some(REST_SECONDS);
            o.still = 0.0;
            // Stepped till then, whether or not it took either event.
            self.active.insert(id);
        }
    }

    /// Sends `event`, a script's, to the graph of `id`. False when the
    /// graph has the event but nothing in the state it is in takes it.
    pub fn send(&mut self, id: GlobalFormId, event: &str) -> bool {
        let taken = self.hand(id, event);
        // A bench left is sent on its way by someone else: the lever cuts
        // the log its loader has just left on the sawmill.
        if let Some(o) = self.objects.get_mut(&id)
            && taken
            && o.model.project.event(event).is_some()
        {
            o.leaving = None;
            o.scripted = true;
        }
        taken
    }

    /// [`ObjectGraphs::send`], whoever sends it.
    fn hand(&mut self, id: GlobalFormId, event: &str) -> bool {
        let Some(o) = self.objects.get_mut(&id) else {
            return true;
        };
        let p = &o.model.project;
        // Behind those already held, whatever the graph owes now.
        if (o.owes || !o.held.is_empty()) && p.event(event).is_some() {
            if o.held.len() < MOST_HELD {
                o.held.push(event.to_owned());
            }
            o.still = 0.0;
            self.active.insert(id);
            return true;
        }
        let ignored = p.event(event).is_some() && !o.graph.would_take(p, event);
        if o.graph.send_named(p, event) {
            o.still = 0.0;
            self.active.insert(id);
        }
        !ignored
    }

    /// Whether the graph of `id` is on its way.
    pub fn is_active(&self, id: GlobalFormId) -> bool {
        self.active.contains(&id)
    }

    /// The objects whose nodes are moving: only these strike.
    pub fn moving(&self) -> impl Iterator<Item = GlobalFormId> + '_ {
        let moves = |id: &GlobalFormId| {
            let unmoved = self.objects.get(id).map_or(f32::INFINITY, |o| o.unmoved);
            unmoved < STRIKING_SECONDS
        };
        // A bench's turning stone strikes nobody.
        let strikes = |id: &GlobalFormId| !self.objects.get(id).is_some_and(|o| o.model.bench);
        (self.active.iter().copied()).filter(move |id| moves(id) && strikes(id))
    }

    /// How many graphs are on their way.
    pub fn active(&self) -> usize {
        self.active.len()
    }

    /// Advances the graphs on their way by `dt` seconds.
    pub fn step(&mut self, dt: f32) -> Vec<Stepped> {
        let mut out = Vec::new();
        if !(dt > 0.0 && dt.is_finite()) || self.active.is_empty() {
            return out;
        }
        let replayed = std::mem::take(&mut self.replayed);
        for id in self.active.clone() {
            let Some(o) = self.objects.get_mut(&id) else {
                self.active.remove(&id);
                continue;
            };
            o.still = if o.update(dt) { 0.0 } else { o.still + dt };
            let model = Arc::clone(&o.model);
            let changed = o.follow();
            let mut keys = Vec::new();
            o.clock.advance(&model.sequences, dt, &mut keys);
            // A sequence longer than the wait is not at rest.
            if o.clock.running(&model.sequences) {
                o.still = 0.0;
            }
            if changed {
                o.retell(&mut self.cues);
            }
            if let Some(left) = &mut o.leaving {
                *left -= dt;
            }
            // A bench left alone stands, though its idle clip goes on.
            let rested = o.still >= REST_SECONDS || o.leaving.is_some_and(|l| l <= 0.0);
            let played = o.play(false) || changed || replayed.contains(&id);
            // Left and back: nothing is computed for it any more.
            let left = rested && o.leaving.is_some() && o.playing.take().is_some();
            let played = played || left;
            if rested {
                o.leaving = None;
                self.active.remove(&id);
            }
            let pose = o.model.pose(&o.clips, &mut self.scratch);
            let moved = pose != o.pose;
            o.pose = pose;
            o.unmoved = if moved { 0.0 } else { o.unmoved + dt };
            // A bench's states are not kept: a load finds nobody at it.
            let states = (!o.model.bench && o.states != o.kept).then(|| {
                o.kept.clone_from(&o.states);
                if o.states == o.model.start {
                    Vec::new()
                } else {
                    o.states.clone()
                }
            });
            let mut events = o.raised();
            for key in keys {
                let Some(e) = model.project.event(key) else {
                    continue;
                };
                let Some(name) = model.project.events.get(usize::from(e)) else {
                    continue;
                };
                if events.contains(name) {
                    continue;
                }
                events.push(name.clone());
                // Given to the graph only where its state takes it: a
                // loop's key every turn would hold back what scripts send.
                if o.graph.would_take(&model.project, key) {
                    o.graph.send(e);
                }
            }
            o.owes = !o.graph.raised().is_empty();
            // Held while the graph has its own still to take: behind one
            // its state takes, this one would be lost.
            if !o.held.is_empty() {
                o.waited += 1;
                if o.owes && o.waited < MOST_WAITED {
                    o.still = 0.0;
                    self.active.insert(id);
                } else {
                    o.waited = 0;
                    for event in std::mem::take(&mut o.held) {
                        o.graph.send_named(&o.model.project, &event);
                    }
                }
            }
            out.push(Stepped {
                states,
                id,
                pose: moved.then(|| Arc::clone(&o.pose)),
                events,
                rested,
                played,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_hkx::behavior::{
        BehaviorGraph, CharacterData, Node, NodeKind, State, StateMachine, Transition,
        transition_flags,
    };

    const EVENTS: [&str; 4] = ["Go", "Done", "Trans", "Back"];

    /// A spike wall's shape: `Go` leads to a state that raises `Done` as it
    /// is entered, whose next raises `Trans`, and only the one after takes
    /// `Back`.
    fn wall() -> ObjectModel {
        let state = |id: i32, on: i32, enter: Vec<i32>| State {
            id,
            name: format!("S{id}"),
            generator: None,
            transitions: vec![Transition {
                event: on,
                to_state: (id + 1) % 4,
                to_nested_state: 0,
                priority: 0,
                flags: transition_flags::DISABLE_CONDITION,
                condition: None,
                blend: None,
                self_transition: 0,
            }],
            enter_events: enter,
            exit_events: Vec::new(),
            enter_payloads: Vec::new(),
            exit_payloads: Vec::new(),
            probability: 1.0,
            enable: true,
        };
        let machine = Node {
            class: "hkbStateMachine".into(),
            name: "wall".into(),
            bindings: Vec::new(),
            kind: NodeKind::StateMachine(StateMachine {
                start_state: 0,
                states: vec![
                    state(0, 0, vec![]),
                    state(1, 1, vec![1]),
                    state(2, 2, vec![2]),
                    state(3, 3, vec![]),
                ],
                wildcard: Vec::new(),
                self_transition: 0,
                sync_variable: None,
            }),
        };
        let graph = BehaviorGraph {
            character_properties: Vec::new(),
            name: "Wall.hkb".into(),
            root: Some(0),
            variables: Vec::new(),
            events: EVENTS.map(String::from).to_vec(),
            nodes: vec![machine],
        };
        let character = CharacterData {
            bone_weights: Vec::new(),
            name: "Wall".into(),
            rig: "skeleton.hkx".into(),
            behavior: "Wall.hkx".into(),
            animations: Vec::new(),
            scale: 1.0,
        };
        let project = Arc::new(Project::new(character, vec![("Wall.hkx".into(), graph)]));
        let mut first = Instance::new(&project);
        first.update(&project, 0.0);
        ObjectModel {
            bench: false,
            start: first.machine_states(),
            events: Arc::new(AnimationGraph::new(EVENTS)),
            project,
            skeleton: Skeleton::default(),
            rig: None,
            clips: Vec::new(),
            sequences: Vec::new(),
            blocks: Vec::new(),
        }
    }

    /// A word on the floor: `Go` plays `Play` once, whose key `Done` leads
    /// to the loop `Idle`, which `Back` leaves.
    fn word() -> ObjectModel {
        let mut model = wall();
        let mut graph = model.project.graphs[0].clone();
        let names = ["Wait", "Play", "Idle"];
        let NodeKind::StateMachine(sm) = &mut graph.nodes[0].kind else {
            unreachable!()
        };
        sm.states.truncate(3);
        for (i, state) in sm.states.iter_mut().enumerate() {
            state.generator = Some(1 + i as u32);
            state.enter_events.clear();
            // `Go`, `Done`, `Back`.
            state.transitions[0].event = [0, 1, 3][i];
            state.transitions[0].to_state = [1, 2, 0][i];
        }
        for name in names {
            graph.nodes.push(Node {
                class: "BGSGamebryoSequenceGenerator".into(),
                name: name.into(),
                bindings: Vec::new(),
                kind: NodeKind::Sequence {
                    sequence: name.into(),
                },
            });
        }
        let character = model.project.character.clone();
        model.project = Arc::new(Project::new(character, vec![("Wall.hkx".into(), graph)]));
        let mut first = Instance::new(&model.project);
        first.update(&model.project, 0.0);
        model.start = first.machine_states();
        let keys = |end: f32, text: &str| [(0.0, "start".into()), (end, text.into())];
        model.sequences = vec![
            Sequence::new("Wait", 0.03, false, keys(0.03, "end")),
            // Longer than a graph waits before it rests.
            Sequence::new("Play", 30.0, false, keys(30.0, "Done\r\nSoundPlay.Word")),
            Sequence::new("Idle", 5.0, true, keys(5.0, "Trans")),
        ];
        model
    }

    /// The events `graphs` raises in `steps` updates of a tenth.
    fn run(graphs: &mut ObjectGraphs, steps: usize) -> Vec<String> {
        (0..steps)
            .flat_map(|_| graphs.step(0.1))
            .flat_map(|s| s.events)
            .collect()
    }

    fn names(graphs: &ObjectGraphs, id: GlobalFormId) -> Vec<String> {
        graphs
            .playing(id)
            .map_or_else(Vec::new, |p| p.sequences.clone())
    }

    #[test]
    fn a_sequence_runs_with_its_state_and_its_keys_move_the_graph_on() {
        let id = GlobalFormId(1);
        let mut graphs = ObjectGraphs::default();
        graphs.insert(id, Arc::new(word()), None);
        assert!(graphs.playing(id).is_none(), "as it started");
        graphs.send(id, "Go");
        assert_eq!(run(&mut graphs, 280), Vec::<String>::new());
        assert_eq!(names(&graphs, id), ["Play"]);
        assert!(graphs.is_active(id), "not at rest halfway");
        assert_eq!(run(&mut graphs, 30), ["Done"]);
        assert_eq!(names(&graphs, id), ["Idle"]);
        // The loop's key, once a turn, and then it rests.
        assert_eq!(run(&mut graphs, 52), ["Trans"]);
        run(&mut graphs, 200);
        assert!(!graphs.is_active(id), "a loop does not keep it stepped");
        assert!(graphs.send(id, "Back"), "nothing holds it back");
        run(&mut graphs, 2);
        assert_eq!(names(&graphs, id), ["Wait"]);
    }

    #[test]
    fn a_word_left_while_it_plays_is_played_again_and_still_tells() {
        let id = GlobalFormId(1);
        let model = Arc::new(word());
        let mut graphs = ObjectGraphs::default();
        graphs.insert(id, Arc::clone(&model), None);
        graphs.send(id, "Go");
        let states = |graphs: &mut ObjectGraphs| {
            let out: Vec<Stepped> = (0..10).flat_map(|_| graphs.step(0.1)).collect();
            out.into_iter().filter_map(|s| s.states).next_back()
        };
        let halfway = states(&mut graphs).expect("playing");
        // Over a load too, where the scene still plays the old one.
        let mut other = ObjectGraphs::default();
        other.insert(id, Arc::clone(&model), Some(&halfway));
        let old = other.playing(id).expect("told");
        other.clear();
        assert!(other.is_empty() && other.active() == 0);
        other.insert(id, Arc::clone(&model), Some(&halfway));
        assert_ne!(other.playing(id), Some(old), "starts over");
        graphs.insert(id, Arc::clone(&model), Some(&halfway));
        let told = graphs.playing(id).expect("told");
        assert_eq!((told.sequences[0].as_str(), told.at[0]), ("Play", 0.0));
        assert!(graphs.is_active(id));
        assert_eq!(run(&mut graphs, 310), ["Done"]);
        // Left in the loop: it stands there, on no way anywhere.
        graphs.insert(id, model, Some(&[(halfway[0].0, 2)]));
        assert_eq!(names(&graphs, id), ["Idle"]);
        assert!(!graphs.is_active(id));
    }

    #[test]
    fn hostile_sequence_times_end() {
        // One of no length still raises its key.
        let all = [Sequence::new("s", 0.0, false, [(0.0, "a".into())])];
        let (mut clock, mut out) = (Clock::default(), Vec::new());
        clock.follow(&all, &["s".to_owned()]);
        assert!(clock.running(&all));
        clock.advance(&all, 0.1, &mut out);
        assert_eq!(out, ["a"]);
        let keys = [(f32::NAN, "a".to_owned()), (1e30, "b".to_owned())];
        for seconds in [f32::NAN, f32::INFINITY, -1.0, 0.0, 1e-40] {
            for loops in [false, true] {
                let all = [Sequence::new("s", seconds, loops, keys.clone())];
                let mut clock = Clock::default();
                clock.follow(&all, &["s".to_owned()]);
                let mut out = Vec::new();
                for dt in [0.0, 1e30, 1e30] {
                    clock.advance(&all, dt, &mut out);
                }
                assert!(!clock.running(&all), "{seconds} {loops}");
            }
        }
    }

    #[test]
    fn an_event_sent_while_the_graph_owes_waits_until_it_owes_nothing() {
        let id = GlobalFormId(1);
        let mut graphs = ObjectGraphs::default();
        graphs.insert(id, Arc::new(wall()), None);
        let step = |graphs: &mut ObjectGraphs| {
            let out = graphs.step(0.1);
            out.into_iter().flat_map(|s| s.events).collect::<Vec<_>>()
        };
        graphs.send(id, "Go");
        assert_eq!(step(&mut graphs), ["Done"]);
        // Sent by the script that `Done` wakes: the graph has yet to take
        // `Done`, and then `Trans`.
        graphs.send(id, "Back");
        assert_eq!(step(&mut graphs), ["Trans"]);
        for _ in 0..3 {
            step(&mut graphs);
        }
        let o = &graphs.objects[&id];
        assert_eq!(o.states, o.model.start, "the wall is back");
    }

    #[test]
    fn a_bench_hears_its_user_and_stands_once_left_though_its_idle_loops() {
        let id = GlobalFormId(1);
        let bench = ObjectModel {
            bench: true,
            ..wall()
        };
        let mut graphs = ObjectGraphs::default();
        // A load finds nobody at it: what was kept is not restored.
        graphs.insert(id, Arc::new(bench), Some(&[(0, 2)]));
        assert_eq!(graphs.objects[&id].states, graphs.objects[&id].model.start);
        graphs.leave(id);
        graphs.user_event(id, "no such event");
        assert_eq!(graphs.active(), 0, "untouched");
        graphs.user_event(id, "Go");
        let out = graphs.step(0.1);
        assert!(out[0].played && out[0].states.is_none(), "{out:?}");
        assert!(graphs.playing(id).is_some());
        assert_eq!(graphs.moving().count(), 0, "strikes nobody");
        // At rest while still used: it is left all the same.
        for _ in 0..200 {
            graphs.step(0.1);
        }
        assert_eq!(graphs.active(), 0);
        graphs.leave(id);
        assert_eq!(graphs.active(), 1);
        let last: Vec<Stepped> = (0..200).flat_map(|_| graphs.step(0.1)).collect();
        assert_eq!(graphs.active(), 0);
        assert!(graphs.playing(id).is_none(), "back to rest");
        assert!(last.iter().any(|s| s.played), "and said so");
        // A script works it on: it is not stopped halfway, nor by the
        // next user's leaving.
        graphs.user_event(id, "Back");
        graphs.step(0.1);
        graphs.leave(id);
        assert!(graphs.objects[&id].leaving.is_some());
        assert!(graphs.send(id, "Go"));
        assert!(graphs.objects[&id].leaving.is_none());
        graphs.user_event(id, "Go");
        graphs.leave(id);
        assert!(graphs.objects[&id].leaving.is_none());
    }
}
