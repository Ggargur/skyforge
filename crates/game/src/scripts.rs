//! Papyrus scripts in the game loop: the glue between [`sky_runtime`] and
//! the streamed scene.
//!
//! [`ScriptHost`] owns the [`Runtime`] and the per-reference state of every
//! loaded cell. The viewer calls [`ScriptHost::cell_loaded`] and
//! [`ScriptHost::cell_unloaded`] as cells stream in and out, and
//! [`ScriptHost::frame`] once per frame.
//!
//! # Frame budget
//!
//! Nothing here blocks the frame. A frame runs the VM for at most
//! [`HostConfig::vm_budget`] (the original's `fUpdateBudgetMS`, 1.2 ms) and
//! the per-reference work of cells loading and unloading for at most
//! [`HostConfig::attach_budget`] (at least one reference, so work always
//! advances). The runtime is built on a worker thread
//! ([`crate::boot::spawn_boot`]) and handed over with
//! [`ScriptHost::set_runtime`]; it then lives on the main thread. It is
//! `Send` but not shared, so there are no locks around the VM.
//!
//! # What a cell does
//!
//! - **Load**: every reference of the cell is entered into the table. With
//!   the runtime running, each reference (a few per frame) gets
//!   [`Runtime::reference_loaded`] (scripts attached on first sight,
//!   `OnInit`, `OnCellAttach`, `OnLoad`, and `OnCellLoad` once all of the
//!   cell's references have had those) and is shown only if the
//!   *runtime* says it is enabled, at the position the runtime says. So a
//!   reference a script disabled before its cell loaded never appears.
//!   While the runtime is still starting, the cell is shown by the static
//!   flag (initially disabled hides) so the world appears at once, and the
//!   references are reconciled when the runtime arrives.
//! - **Unload**: the cell's instances and lights go away at once; each
//!   reference gets [`Runtime::reference_unloaded`] (`OnCellDetach`,
//!   `OnUnload`). Script state is kept (see the `sky-runtime` docs), so a
//!   reload continues where it stopped.
//! - **Changes**: references scripts enable, disable, move or turn
//!   ([`Runtime::take_changed_references`]) are re-shown; children of an
//!   enable parent follow it, chains included.
//!
//! # Game clock
//!
//! The clock is the viewer's [`SkyClock`] (the same one that drives the
//! sky, or a plain one in interiors): its game time advances the VM's game
//! clock, and `GameHour`, `GameDaysPassed` and `TimeScale` of `Skyrim.esm`
//! are set from it every frame. `GameDaysPassed` is the start hour plus the
//! elapsed game time, in days (the original's starting value is unverified).
//!
//! # Unverified choices
//!
//! - Event order and meaning (`OnCellAttach`, `OnLoad`, `OnCellDetach`,
//!   `OnUnload`, `OnLoad` only for enabled references, state kept while
//!   unloaded, update registrations paused): see the `sky-runtime` docs.
//! - The cell's references load in the order the cell lists them, a few
//!   per frame, so a script on one reference can run before a neighbour's
//!   scripts are attached (the original loads a cell's objects together).
//! - The activate key reaches [`HostConfig::activate_reach`] units
//!   (`fActivatePickLength`) and picks the first reference the player can
//!   activate that the ray reaches (see [`pick`]): its
//!   collision when it has some in the physics world, else its triangles
//!   when the model is resident, else its box (not one the ray starts
//!   inside). Statics do not activate but stop the ray at their collision
//!   (or triangles), so nothing activates through a wall. The default
//!   processing (doors, locks, teleports) is the runtime's
//!   ([`sky_runtime::DefaultAction`]).
//! - `GameDaysPassed` starts at the start hour over 24.
//!
//! # Physics feedback
//!
//! Every reference goes to the scene under its id, so the collision world
//! can follow it. A door's collision follows its open state: scripts and
//! activations change it ([`Runtime::take_open_changes`]), the model
//! swings ([`SceneSink::set_door`]) and the collision goes with it
//! ([`SceneSink::door_collision`]): leaves follow their pose, and a model
//! whose collision no sequence moves is off from the start of `Open`
//! until `Close` has run out. Simulated clutter moves on its own:
//! [`ScriptHost::bodies_moved`] takes the poses the physics found, tells
//! the runtime (`GetPosition` follows) and keeps the crosshair on the body.
//! [`ScriptHost::trigger_events`] sends `OnTriggerEnter` and
//! `OnTriggerLeave` to the trigger's scripts, for the player and for actors
//! ([`crate::ai::sense_actors`]); [`ScriptHost::tick_triggers`] repeats
//! `OnTrigger`.
//!
//! # Not done
//!
//! The player is the camera: its position and heading are copied to the
//! player reference every frame. Cell transitions through load doors are
//! [`crate::travel`]'s: it unloads the old cell and loads the new one here
//! in the same frame.
//!
//! # Showing a loaded cell at once
//!
//! With the runtime running, a cell's references are shown in the frame it
//! loads, as the runtime's state says (enabled, placement); their events
//! (`OnInit`, `OnCellAttach`, `OnLoad`) still go out a few per frame. The
//! state of a reference is read from its record on first use, so a cell
//! whose references were warmed ([`ScriptHost::warm`], done while a load
//! door's destination is prefetched) shows without reading records.

use sky_render::ActorRecipe;
use sky_runtime::Approach;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use sky_papyrus::DEFAULT_UPDATE_BUDGET;
use sky_physics::{PLAYER, PoseUpdate, TriggerEvent};
use sky_render::{Instance, PointLight};
use sky_runtime::{CREATED_PLUGIN, DefaultAction, Placement, Runtime, Teleport};
use sky_world::{CellSpace, DoorLink, Transform, World, normalize_model_path};

use crate::adapt::{CellRef, Draw, angle_of, is_actor_draw, model_matrix};
use crate::bench_use::BenchCall;
use crate::frame_parts::noted;
use crate::names::Names;
use crate::objects::{ObjectGraphs, ObjectModel};
use crate::pick::{self, CollisionRays, NoCollision, PickRole};
use crate::sink::SceneSink;
use crate::sky::SkyClock;
use crate::stream::Grid;

/// Local ids in `Skyrim.esm` of the clock globals.
pub const GAME_HOUR: u32 = 0x38;
pub const GAME_DAYS_PASSED: u32 = 0x39;
pub const TIME_SCALE: u32 = 0x3A;

/// Per-frame time for cell work (attaching scripts, sending events).
pub const ATTACH_BUDGET: Duration = Duration::from_micros(1000);

/// Wall time a frame may spend showing references again after a load
/// ([`ScriptHost::load_runtime`]): a whole Whiterun takes a few frames.
pub const RESHOW_BUDGET: Duration = Duration::from_micros(4000);

/// Frame times kept for [`ScriptHost::frame_percentiles`].
/// The longest a door's collision is held off while it swings shut,
/// seconds (a model's own sequence is a second or two).
const MAX_DOOR_SWING: f32 = 10.0;

const TIMES_KEPT: usize = 1 << 14;

/// A loaded cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CellKey {
    Interior,
    Grid(Grid),
}

/// Budgets of one frame, and the activation reach.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostConfig {
    /// Wall time the VM may run per frame.
    pub vm_budget: Duration,
    /// Wall time cells loading and unloading may take per frame.
    pub attach_budget: Duration,
    /// An actor held back longer than this is shown anyway
    /// ([`HostStats::held_timeouts`]): the AI never placed it.
    pub hold_timeout: Duration,
    /// How far the activate key reaches from the camera
    /// ([`pick::activate_reach`]: `fActivatePickLength`).
    pub activate_reach: f32,
}

/// A native call this long is logged while `frames parts` is on.
const SLOW_NATIVE: Duration = Duration::from_millis(3);

impl Default for HostConfig {
    fn default() -> Self {
        HostConfig {
            vm_budget: DEFAULT_UPDATE_BUDGET,
            attach_budget: ATTACH_BUDGET,
            hold_timeout: Duration::from_secs(10),
            activate_reach: pick::DEFAULT_ACTIVATE_REACH,
        }
    }
}

/// What the viewer tells the host every frame.
#[derive(Debug, Clone, Copy)]
pub struct FrameInput {
    /// Real time since the previous frame.
    pub dt: Duration,
    /// Game time: the sky's clock, or the viewer's own in interiors.
    pub clock: SkyClock,
    /// Where the player's feet are: the position scripts and conditions
    /// know him by.
    pub player: Vec3,
    /// Camera yaw (see [`crate::adapt`]).
    pub yaw: f32,
}

/// What one [`ScriptHost::frame`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameReport {
    /// Wall time of the whole call.
    pub elapsed: Duration,
    /// VM instructions run.
    pub ops: u64,
    /// References loaded or unloaded in the runtime.
    pub refs_processed: usize,
    /// Cell work still waiting.
    pub jobs_pending: usize,
}

/// Counters over the host's life.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostStats {
    pub frames: u64,
    pub cells_loaded: usize,
    pub cells_unloaded: usize,
    /// References given to the runtime on a cell load, and on an unload.
    pub refs_loaded: usize,
    pub refs_unloaded: usize,
    /// Of those, references that got scripts or whose events had handlers.
    pub scripted_refs: usize,
    pub scripts_attached: usize,
    /// Event handlers queued by load and unload events.
    pub handlers: usize,
    /// Drawn references the runtime did not show as the record says at
    /// load (disabled by a script or an enable parent, or moved).
    pub load_corrections: usize,
    /// Times a script change (enable, disable, move) altered what is shown.
    pub script_changes: usize,
    pub vm_ops: u64,
    pub activations: usize,
    /// Actors shown after being held back past
    /// [`HostConfig::hold_timeout`] (the AI never placed them).
    pub held_timeouts: usize,
}

/// What the activate key did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Activation {
    pub target: GlobalFormId,
    /// Distance from the camera to where the ray reaches the target.
    pub distance: f32,
    /// `OnActivate` handlers queued.
    pub handlers: usize,
    /// The default processing (a door opening, a teleport, a lock...).
    pub action: DefaultAction,
}

/// The `p`th percentile (0..=100) of sorted samples, nearest rank.
pub fn percentile(sorted: &[Duration], p: f64) -> Duration {
    if sorted.is_empty() {
        return Duration::ZERO;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

/// What the crosshair is on: the reference, the prompt for it, and
/// whether it is someone else's.
#[derive(Debug, Clone, PartialEq)]
pub struct CrosshairPrompt {
    pub target: GlobalFormId,
    pub text: String,
    pub owned: bool,
}

/// A door whose collision still follows: it swings, or its leaves are not
/// known yet.
#[derive(Debug, Clone, Copy)]
struct Swing {
    open: bool,
    /// Seconds until a door swinging shut is back in its frame.
    left: f32,
}

/// Door swings kept for the host at most.
const MAX_DOOR_SWINGS: usize = 32;

/// A door told it is open or shut.
struct DoorCall {
    id: GlobalFormId,
    open: bool,
    /// It changed just now: its model swings. Else it is there already (a
    /// cell or a save loading).
    swing: bool,
}

/// One reference of a loaded cell.
struct Entry {
    cell: CellKey,
    draw: Option<Draw>,
    light: Option<PointLight>,
    /// Where the record places it: what a light moves relative to.
    origin: Option<Vec3>,
    enable_parent: Option<GlobalFormId>,
    static_visible: bool,
    pick: PickRole,
    base: Option<GlobalFormId>,
    teleport: Option<DoorLink>,
    /// The base object is a door: its collision follows its open state.
    door: bool,
    /// The graph of its model.
    object: Option<Arc<ObjectModel>>,
    /// The runtime has seen the reference load (and decided its state).
    processed: bool,
    /// The instance in the scene, as it was added (a simulated body
    /// moves from there).
    shown: Option<Mat4>,
    /// Where the physics has the body of this reference, once it moved.
    moved: Option<Mat4>,
    /// The light in the light list.
    lit: Option<PointLight>,
    /// Shown here although its record is elsewhere ([`ScriptHost::visit`]).
    visitor: bool,
    /// The model and alternate textures of the whole thing, while damage
    /// shows it with another.
    whole: Option<(String, Option<Arc<sky_render::AlternateTextures>>)>,
    /// To be let fall when it next goes into the scene
    /// ([`ScriptHost::drop_in`]).
    falls: bool,
}

/// The loaded cell that keeps the entry of `id` when the game `rt` is
/// loaded: None when `rt` has it in none of them. The cells' own
/// references stay; one made at play or visiting may be of the game left
/// behind only.
fn kept_in(
    rt: &Runtime,
    cell_ids: &HashMap<CellKey, GlobalFormId>,
    id: GlobalFormId,
    e: &Entry,
) -> Option<CellKey> {
    if id.plugin_index() != CREATED_PLUGIN && !e.visitor {
        return Some(e.cell);
    }
    if e.base.is_none() || rt.base_of(id) != e.base || rt.is_held(id) {
        return None;
    }
    // A cell whose record was not named cannot be compared.
    let Some(&own) = cell_ids.get(&e.cell) else {
        return Some(e.cell);
    };
    let at = standing_cell(rt, id)?;
    if at == own {
        return Some(e.cell);
    }
    cell_ids.iter().find(|&(_, &c)| c == at).map(|(&k, _)| k)
}

/// [`Runtime::parent_cell`], but for a reference of a worldspace's
/// persistent cell the grid cell it stands in.
pub(crate) fn standing_cell(rt: &Runtime, id: GlobalFormId) -> Option<GlobalFormId> {
    let cell = rt.parent_cell(id)?;
    let world = rt.world();
    let Some(CellSpace::Exterior {
        world: space,
        grid: None,
    }) = world.cell_space(cell)
    else {
        return Some(cell);
    };
    let at = rt.placement(id)?.position;
    let (x, y) = sky_world::grid_of(at[0], at[1]);
    world.exterior_id(space, x, y)
}

impl Entry {
    fn new(cell: CellKey, r: CellRef) -> Entry {
        let static_visible = r.statically_visible();
        let origin = r
            .draw
            .as_ref()
            .map(|d| Vec3::from(d.transform.position))
            .or(r.light.map(|l| l.position));
        Entry {
            cell,
            draw: r.draw,
            light: r.light,
            origin,
            enable_parent: r.enable_parent,
            static_visible,
            pick: r.pick,
            base: r.base,
            teleport: r.teleport,
            door: r.door,
            object: r.object,
            processed: false,
            shown: None,
            moved: None,
            lit: None,
            visitor: false,
            falls: false,
            whole: None,
        }
    }

    fn visual(&self) -> bool {
        self.draw.is_some() || self.light.is_some()
    }
}

/// The references of loaded cells and what of them is in the scene.
#[derive(Default)]
struct Table {
    entries: HashMap<GlobalFormId, Entry>,
    cells: HashMap<CellKey, Vec<GlobalFormId>>,
    /// The `CELL` record of the cells that have one named
    /// ([`ScriptHost::cell_loaded_in`]).
    cell_ids: HashMap<CellKey, GlobalFormId>,
    /// Enable parent to the children that follow it.
    children: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    /// Instances to add, under their reference's key.
    add: Vec<(u64, Instance)>,
    /// Instances to take out: key, model and the transform they were
    /// added with.
    remove: Vec<(u64, String, Mat4)>,
    /// References the scene moved and a load puts back: their removal is
    /// never cancelled by an addition at the same place.
    redrawn: HashSet<u64>,
    lights_dirty: bool,
    /// Instances in `add` to be let fall once the scene has them.
    release: Vec<u64>,
    /// Lying actors whose look changed: the scene draws the new one where
    /// they are.
    looks: Vec<GlobalFormId>,
    /// Doors that are open: they can be gone through, their leaves solid
    /// where they stand.
    open_doors: HashSet<GlobalFormId>,
    /// Door states waiting for the scene to have the instance.
    door_calls: Vec<DoorCall>,
    /// Doors of loaded cells that swung since the host last asked, for
    /// their sound: not those a cell or a save comes with.
    door_swings: Vec<(GlobalFormId, bool)>,
    /// Doors swinging shut: seconds until the leaf is back in its frame
    /// and the collision with it.
    swinging: HashMap<GlobalFormId, Swing>,
    /// References with a door link (`XTEL`).
    doors: HashSet<GlobalFormId>,
    /// References the game took out of the cell their record places them
    /// in ([`ScriptHost::set_away`]).
    away: HashSet<GlobalFormId>,
    /// Hold back the actors of cells that load, until released
    /// ([`ScriptHost::set_hold_actors`]).
    hold_actors: bool,
    /// Actors held back (not shown until released) and for how long.
    held: HashMap<GlobalFormId, Duration>,
    /// Bumped when the shown load doors change.
    doors_version: u64,
    /// The graphs of the loaded objects ([`crate::objects`]).
    objects: ObjectGraphs,
    /// Objects whose nodes the scene and the world have yet to be told.
    posed: Vec<GlobalFormId>,
    /// Objects that left: their graph goes from the runtime.
    gone_objects: Vec<GlobalFormId>,
}

/// Takes an instance out, gone for good or to be drawn anew: one the
/// scene was not handed yet just never goes there.
fn take_back(
    add: &mut Vec<(u64, Instance)>,
    remove: &mut Vec<(u64, String, Mat4)>,
    (key, model, transform): (u64, &str, Mat4),
) {
    let waits = |a: &(u64, Instance)| a.0 == key && a.1.transform == transform;
    match add.iter().position(waits) {
        Some(i) => drop(add.remove(i)),
        None => remove.push((key, model.to_owned(), transform)),
    }
}

impl Table {
    /// Makes the scene show `id` as asked: enabled or not, at `placement`
    /// (the record's when None). Returns whether anything changed.
    fn apply(&mut self, id: GlobalFormId, visible: bool, placement: Option<Placement>) -> bool {
        let Some(e) = self.entries.get_mut(&id) else {
            return false;
        };
        let visible =
            visible && (e.visitor || !self.away.contains(&id)) && !self.held.contains_key(&id);
        let mut changed = false;
        let moved = |draw: &Draw| match placement {
            Some(p) => Transform {
                position: p.position,
                rotation: p.angle,
                scale: draw.transform.scale,
            },
            None => draw.transform,
        };
        if let Some(d) = &e.draw {
            let want = visible.then(|| model_matrix(&moved(d)));
            if want != e.shown {
                if let Some(old) = e.shown {
                    take_back(&mut self.add, &mut self.remove, (id.0, &d.model, old));
                }
                if let Some(m) = want {
                    if std::mem::take(&mut e.falls) {
                        self.release.push(id.0);
                    }
                    self.add.push((
                        id.0,
                        Instance {
                            actor: d.actor.clone(),
                            model: d.model.clone(),
                            transform: m,
                            emittance: d.emittance.map(|e| e.0),
                            alternate: d.alternate.clone(),
                            water: d.water.map(|w| w.0),
                            still: d.still,
                        },
                    ));
                }
                e.shown = want;
                e.moved = None;
                changed = true;
                if e.teleport.is_some() {
                    self.doors_version += 1;
                }
            }
        }
        if let Some(base) = e.light {
            let shift = match (placement, e.origin) {
                (Some(p), Some(o)) => Vec3::from(p.position) - o,
                _ => Vec3::ZERO,
            };
            let want = visible.then_some(PointLight {
                position: base.position + shift,
                ..base
            });
            if want != e.lit {
                e.lit = want;
                self.lights_dirty = true;
                changed = true;
            }
        }
        changed
    }

    /// Moves what is shown of `id` to `placement` where it is: nothing is
    /// taken out and added again ([`Runtime::take_translated`]).
    fn slide(&mut self, id: GlobalFormId, placement: Placement, scene: &mut dyn SceneSink) {
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        // An actor is the AI's to move, and what is hidden has nothing to.
        if let (Some(d), Some(old)) = (&e.draw, e.shown)
            && d.actor.is_none()
        {
            let to = model_matrix(&Transform {
                position: placement.position,
                rotation: placement.angle,
                scale: d.transform.scale,
            });
            if to != old {
                // One still waiting to go in goes in at the new place.
                let waits = |a: &&mut (u64, Instance)| a.0 == id.0 && a.1.transform == old;
                match self.add.iter_mut().find(waits) {
                    Some(a) => a.1.transform = to,
                    None => scene.move_reference(id.0, &d.model, old, to),
                }
                e.shown = Some(to);
                e.moved = None;
            }
        }
        if let (Some(base), Some(o), Some(_)) = (e.light, e.origin, e.lit) {
            let want = Some(PointLight {
                position: base.position + Vec3::from(placement.position) - o,
                ..base
            });
            if want != e.lit {
                e.lit = want;
                self.lights_dirty = true;
            }
        }
    }

    /// Whether the visitor `id` lies loose in another cell than the one
    /// that shows it.
    fn left_its_cell(&self, rt: &Runtime, id: GlobalFormId) -> bool {
        let Some(e) = self.entries.get(&id).filter(|e| e.visitor) else {
            return false;
        };
        let (Some(&shown_in), Some(item)) = (self.cell_ids.get(&e.cell), rt.loose_item(id)) else {
            return false;
        };
        item.cell != shown_in
    }

    /// Draws the actor `id` dead or alive (its recipe's
    /// [`ActorRecipe::dead`](sky_render::ActorRecipe::dead)); a living
    /// actor thrown to the ground is drawn dead too, as the ragdoll it
    /// falls as ([`Runtime::is_fallen`]): when that
    /// changes, a shown actor is taken out and the next
    /// [`Table::apply`] adds it again.
    fn set_dead(&mut self, id: GlobalFormId, dead: bool) {
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        let Some(d) = e.draw.as_mut() else {
            return;
        };
        let Some(recipe) = d.actor.as_mut().filter(|r| r.dead != dead) else {
            return;
        };
        std::sync::Arc::make_mut(recipe).dead = dead;
        if let Some(old) = e.shown.take() {
            take_back(&mut self.add, &mut self.remove, (id.0, &d.model, old));
        }
    }

    fn look(&self, id: GlobalFormId) -> Option<Arc<ActorRecipe>> {
        self.entries.get(&id)?.draw.as_ref()?.actor.clone()
    }

    /// Whether the look of the actor `id` changed to `recipe`.
    fn set_look(&mut self, id: GlobalFormId, recipe: &Arc<ActorRecipe>) -> bool {
        let Some(e) = self.entries.get_mut(&id) else {
            return false;
        };
        let Some(d) = e.draw.as_mut() else {
            return false;
        };
        let Some(old_recipe) = d.actor.as_mut().filter(|r| !Arc::ptr_eq(r, recipe)) else {
            return false;
        };
        let mut new = recipe.clone();
        // How it lies is the drawn one's: dead, its head, the pose it was
        // placed in.
        if (new.dead, new.decapitated) != (old_recipe.dead, old_recipe.decapitated)
            || new.placed_pose.is_none() && old_recipe.placed_pose.is_some()
        {
            let r = Arc::make_mut(&mut new);
            (r.dead, r.decapitated) = (old_recipe.dead, old_recipe.decapitated);
            r.placed_pose = r
                .placed_pose
                .take()
                .or_else(|| old_recipe.placed_pose.clone());
        }
        let lies = old_recipe.dead;
        *old_recipe = new;
        // Taken out and added again, a body would be a new ragdoll, awake.
        if lies {
            self.looks.push(id);
        } else if let Some(old) = e.shown.take() {
            take_back(&mut self.add, &mut self.remove, (id.0, &d.model, old));
        }
        true
    }

    /// Draws the actor `id` beheaded or (`false`) whole
    /// ([`ActorRecipe::decapitated`](sky_render::ActorRecipe::decapitated)):
    /// a shown actor is taken out and the next [`Table::apply`] adds it
    /// again. Whether it changed.
    fn set_decapitated(&mut self, id: GlobalFormId, decapitated: bool) -> bool {
        let Some(e) = self.entries.get_mut(&id) else {
            return false;
        };
        let Some(d) = e.draw.as_mut() else {
            return false;
        };
        let Some(recipe) = d.actor.as_mut().filter(|r| r.decapitated != decapitated) else {
            return false;
        };
        std::sync::Arc::make_mut(recipe).decapitated = decapitated;
        if let Some(old) = e.shown.take() {
            take_back(&mut self.add, &mut self.remove, (id.0, &d.model, old));
        }
        true
    }

    /// Shows `id` with the model damage gave it, or its own again: the
    /// next [`Table::apply`] adds it anew, with its collision. A graph
    /// poses the whole model only.
    fn set_model(&mut self, id: GlobalFormId, damaged: Option<String>) {
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        let Some(d) = e.draw.as_mut().filter(|d| d.actor.is_none()) else {
            return;
        };
        let damaged = damaged.map(|m| normalize_model_path(&m));
        let now = (damaged.as_ref()).or(e.whole.as_ref().map(|w| &w.0));
        if now.is_none_or(|m| *m == d.model) {
            return;
        }
        if let Some(old) = e.shown.take() {
            take_back(&mut self.add, &mut self.remove, (id.0, &d.model, old));
        }
        match damaged {
            Some(model) => {
                e.whole.get_or_insert((d.model.clone(), d.alternate.take()));
                d.model = model;
                self.drop_object(id);
            }
            None => {
                if let Some((model, alternate)) = e.whole.take() {
                    d.model = model;
                    d.alternate = alternate;
                }
            }
        }
    }

    /// Shows the plant `id` harvested (`Some`: whether it is a tree) or
    /// with its own model again: the next [`Table::apply`] adds it anew.
    fn set_harvested(&mut self, id: GlobalFormId, harvested: Option<bool>) {
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        let Some(d) = e.draw.as_mut().filter(|d| d.actor.is_none()) else {
            return;
        };
        let (path, _) = sky_render::split_harvested_key(&d.model);
        let want = match harvested {
            Some(tree) => sky_render::harvested_key(path, tree),
            None => path.to_owned(),
        };
        if want == d.model {
            return;
        }
        if let Some(old) = e.shown.take() {
            take_back(&mut self.add, &mut self.remove, (id.0, &d.model, old));
        }
        d.model = want;
    }

    /// Draws the actor `id` as the runtime has it: lying down (dead, or a
    /// living actor thrown down as a ragdoll, [`Runtime::is_fallen`]) or
    /// standing, and a corpse whose head was cut off (a killmove, in this
    /// or an earlier session) beheaded ([`Runtime::note_beheaded`]).
    fn set_body(&mut self, id: GlobalFormId, rt: &Runtime) {
        self.set_model(id, rt.damaged_model(id));
        self.set_harvested(id, rt.harvested_look(id));
        self.set_dead(id, rt.is_fallen(id));
        self.set_decapitated(id, rt.is_beheaded(id));
        // `SetScale` may come after the host first had it.
        if let (Some(scale), Some(d)) = (
            rt.scale_of(id),
            self.entries.get_mut(&id).and_then(|e| e.draw.as_mut()),
        ) && d.actor.is_none()
        {
            d.transform.scale = scale;
        }
    }

    fn drop_object(&mut self, id: GlobalFormId) {
        if self.objects.remove(id) {
            self.gone_objects.push(id);
        }
    }

    /// Starts the graph of `id`, if it has a model with one and none
    /// runs.
    fn start_object(&mut self, id: GlobalFormId, rt: &mut Runtime) {
        let Some(model) = self.entries.get(&id).and_then(|e| e.object.clone()) else {
            return;
        };
        if self.objects.contains(id) || self.entries.get(&id).is_some_and(|e| e.whole.is_some()) {
            return;
        }
        let events = Arc::clone(&model.events);
        self.objects
            .insert(id, model, rt.object_state(id).as_deref());
        rt.set_animation_graph(id, Some(events));
        // A wait on the graph this one replaces would never end.
        rt.end_animation_waits(id);
        self.posed.push(id);
    }

    /// Sends the graphs what scripts asked, advances the ones on their way
    /// by `dt` seconds, and tells scripts what they raised.
    fn step_objects(&mut self, rt: &mut Runtime, dt: f32) {
        for id in std::mem::take(&mut self.gone_objects) {
            if !self.objects.contains(id) {
                rt.set_animation_graph(id, None);
            }
        }
        let objects = &self.objects;
        // The objects at rest that ignore all they were sent.
        let mut deaf = BTreeMap::new();
        for r in rt.take_animation_requests_where(|r| objects.contains(r)) {
            let sky_runtime::AnimationRequest::Event { reference, event } = r;
            let resting = !self.objects.is_active(reference);
            let ignored = !self.objects.send(reference, &event);
            *deaf.entry(reference).or_insert(resting) &= ignored;
        }
        // A wait on one would end only when it was given up on
        // (`default2StateActivator`'s `OnLoad` closes a shut gate, which
        // some gates' graphs ignore).
        for (id, ignored) in deaf {
            if ignored {
                rt.end_animation_waits(id);
            }
        }
        for s in self.objects.step(dt) {
            if let Some(states) = s.states {
                rt.keep_object_state(s.id, states);
            }
            if s.pose.is_some() || s.played {
                self.posed.push(s.id);
            }
            rt.animation_events(s.id, s.events.iter().map(String::as_str));
            if s.rested {
                rt.end_animation_waits(s.id);
            }
        }
    }

    /// Hands the scene (and with it the collision) the nodes that moved.
    fn tell_posed(&mut self, scene: &mut dyn SceneSink) {
        for id in std::mem::take(&mut self.posed) {
            if let Some(e) = self.entries.get(&id)
                && let Some(d) = &e.draw
                && let Some(at) = &e.shown
                && let Some(pose) = self.objects.pose(id)
            {
                scene.set_posed(id.0, &d.model, at, pose);
                // Only those that can play: each call walks the placed
                // instances. None too: a load leaves the scene as it was.
                if self.objects.plays(id) {
                    scene.set_playing(&d.model, at, self.objects.playing(id));
                }
            }
        }
    }

    /// Forgets the cell's references, queueing the removal of what is
    /// shown. Returns the references the cell owned.
    fn remove_cell(&mut self, cell: CellKey) -> Vec<GlobalFormId> {
        let mut owned = Vec::new();
        for id in self.cells.remove(&cell).unwrap_or_default() {
            if self.entries.get(&id).is_none_or(|e| e.cell != cell) {
                continue;
            }
            let Some(e) = self.entries.remove(&id) else {
                continue;
            };
            self.take_body(id, &e);
            self.drop_object(id);
            self.lights_dirty |= e.lit.is_some();
            self.doors.remove(&id);
            self.open_doors.remove(&id);
            self.swinging.remove(&id);
            self.held.remove(&id);
            if e.shown.is_some() && e.teleport.is_some() {
                self.doors_version += 1;
            }
            if let Some(p) = e.enable_parent
                && let Some(kids) = self.children.get_mut(&p)
            {
                kids.retain(|k| *k != id);
                if kids.is_empty() {
                    self.children.remove(&p);
                }
            }
            owned.push(id);
        }
        owned
    }

    /// Takes out what the forgotten entry `e` of `id` shows.
    fn take_body(&mut self, id: GlobalFormId, e: &Entry) {
        if let (Some(m), Some(d)) = (e.shown, &e.draw) {
            take_back(&mut self.add, &mut self.remove, (id.0, &d.model, m));
        }
    }

    /// Hands pending additions and removals to the scene. An instance that
    /// was added and removed before the scene ever saw it never reaches it
    /// ([`take_back`]), and a still one removed and added where it was stays
    /// in it. An actor does not: its look may have changed, also while it
    /// was hidden or out of the table.
    fn flush(&mut self, scene: &mut dyn SceneSink) {
        let mut remove = std::mem::take(&mut self.remove);
        let mut add = std::mem::take(&mut self.add);
        let redrawn = std::mem::take(&mut self.redrawn);
        if !remove.is_empty() && !add.is_empty() {
            let mut by_key: HashMap<u64, Vec<usize>> = HashMap::new();
            for (i, (k, _)) in add.iter().enumerate() {
                by_key.entry(*k).or_default().push(i);
            }
            let mut cancelled = vec![false; add.len()];
            remove.retain(|(k, model, xf)| {
                if redrawn.contains(k) {
                    return true;
                }
                let hit = by_key.get(k).and_then(|v| {
                    v.iter().copied().find(|&i| {
                        !cancelled[i]
                            && add[i].1.actor.is_none()
                            && add[i].1.model == *model
                            && add[i].1.transform == *xf
                    })
                });
                match hit {
                    Some(i) => {
                        cancelled[i] = true;
                        false
                    }
                    None => true,
                }
            });
            let mut i = 0;
            add.retain(|_| {
                i += 1;
                !cancelled[i - 1]
            });
        }
        if !remove.is_empty() {
            scene.remove_references(&remove);
        }
        // Doors added open are told so, for their leaves and collision to
        // stand open; objects added are posed.
        for (k, _) in &add {
            let id = GlobalFormId(*k);
            if self.objects.contains(id) {
                self.posed.push(id);
            }
            if self.open_doors.contains(&id) {
                self.door_calls.push(DoorCall {
                    id,
                    open: true,
                    swing: false,
                });
            }
        }
        if !add.is_empty() {
            scene.add_references(add);
        }
        for id in std::mem::take(&mut self.looks) {
            let shown = self.entries.get(&id).filter(|e| e.shown.is_some());
            if let Some(d) = shown.and_then(|e| e.draw.as_ref())
                && let Some(recipe) = &d.actor
            {
                scene.set_actor_recipe(&d.model, recipe);
            }
        }
        for key in std::mem::take(&mut self.release) {
            scene.release(key);
        }
        for call in std::mem::take(&mut self.door_calls) {
            self.tell_door(scene, call);
        }
        self.tell_posed(scene);
    }

    /// Gives a door's model its state and its collision its due: it
    /// follows the swing ([`SceneSink::door_collision`]), and a door
    /// swinging shut can be gone through until its `Close` has run out.
    fn tell_door(&mut self, scene: &mut dyn SceneSink, call: DoorCall) {
        let DoorCall { id, open, swing } = call;
        let lasts = self.entries.get(&id).and_then(|e| {
            let model = &e.draw.as_ref()?.model;
            scene.set_door(model, e.shown.as_ref()?, open, swing)
        });
        let left = lasts.filter(|_| !open);
        let left = left.map_or(0.0, |s| s.clamp(0.0, MAX_DOOR_SWING));
        let told = Swing { open, left };
        if self.door_collision(scene, id, told) {
            self.swinging.remove(&id);
        } else {
            self.swinging.insert(id, told);
        }
    }

    /// Has the collision of the door `id` stand as `door` does; whether
    /// there is nothing left to follow.
    fn door_collision(&self, scene: &mut dyn SceneSink, id: GlobalFormId, door: Swing) -> bool {
        let shown = self.entries.get(&id).and_then(|e| {
            let model = &e.draw.as_ref()?.model;
            Some((model, e.shown.as_ref()?))
        });
        let passable = door.open || door.left > 0.0;
        // One not in the scene has no collision: it is told again when
        // it is added.
        let done = shown.is_none_or(|(model, xf)| scene.door_collision(id.0, model, xf, passable));
        done && door.left <= 0.0
    }

    /// Follows the doors that swing: only they cost anything a frame.
    fn step_doors(&mut self, scene: &mut dyn SceneSink, dt: f32) {
        if self.swinging.is_empty() {
            return;
        }
        let mut swinging = std::mem::take(&mut self.swinging);
        swinging.retain(|&id, door| {
            door.left = (door.left - dt).max(0.0);
            !self.door_collision(scene, id, *door)
        });
        self.swinging = swinging;
    }
}

/// Per-reference cell work waiting for a frame.
enum Job {
    Load {
        cell: CellKey,
        next: usize,
    },
    /// Every reference of the cell is in: each gets `OnCellLoad`.
    Loaded {
        cell: CellKey,
        next: usize,
    },
    Unload {
        ids: Vec<GlobalFormId>,
        next: usize,
    },
    /// Read references' state ahead of their cell loading.
    Warm {
        ids: Vec<GlobalFormId>,
        next: usize,
    },
    /// Show references again as a runtime swapped in has them.
    Reshow {
        ids: Vec<GlobalFormId>,
        next: usize,
    },
}

/// See [`ScriptHost::sync_clock`].
fn advance_clock(
    rt: &mut Runtime,
    c: &mut ClockSync,
    clock: &SkyClock,
    dt: Duration,
    menu_mode: bool,
) {
    let game = clock.game_seconds;
    let delta_hours = match c.last_game_seconds {
        Some(prev) => ((game - prev) / 3600.0).max(0.0),
        None => {
            // A load before the first frame has set it already.
            c.start_hour.get_or_insert(clock.hour);
            0.0
        }
    };
    c.last_game_seconds = Some(game);
    c.elapsed_hours += delta_hours;
    rt.advance_time(dt, menu_mode, delta_hours);
    let plugin = rt.player().plugin_index();
    let days = c.days();
    for (local, value) in [
        (GAME_HOUR, clock.hour),
        (GAME_DAYS_PASSED, days as f32),
        (TIME_SCALE, clock.time_scale),
    ] {
        rt.set_global(GlobalFormId::new(plugin, local), value);
    }
}

/// Game time already given to the runtime.
#[derive(Default)]
struct ClockSync {
    last_game_seconds: Option<f64>,
    /// The hour of the first day the game began at; None before the
    /// first frame and the first load.
    start_hour: Option<f32>,
    elapsed_hours: f64,
}

impl ClockSync {
    fn hours(&self) -> f64 {
        f64::from(self.start_hour.unwrap_or(0.0)) + self.elapsed_hours
    }

    fn days(&self) -> f64 {
        self.hours() / 24.0
    }
}

/// The script runtime inside the game loop. See the module docs.
pub struct ScriptHost {
    cfg: HostConfig,
    runtime: Option<Runtime>,
    table: Table,
    jobs: VecDeque<Job>,
    clock: ClockSync,
    stats: HostStats,
    times: VecDeque<Duration>,
    /// [`ScriptHost::set_menu_mode`].
    menu_mode: bool,
    /// What scripts changed in the last frame ([`ScriptHost::script_changes`]).
    script_changes: Vec<GlobalFormId>,
    /// (trigger, occupant as the physics names it) entries waiting for the
    /// trigger's scripts.
    entering: Vec<(GlobalFormId, u64)>,
}

/// Most trigger entries waiting for their cell to load.
const MAX_ENTERING: usize = 256;

/// Whether `cell` still has references to load, or a save's to show again.
/// A trigger that fires before what it activates has its graph activates
/// nothing.
fn loading(jobs: &VecDeque<Job>, cell: CellKey) -> bool {
    jobs.iter().any(|j| match j {
        Job::Load { cell: c, .. } | Job::Loaded { cell: c, .. } => *c == cell,
        Job::Reshow { .. } => true,
        _ => false,
    })
}

/// The reference an occupant of a trigger volume stands for.
fn occupant(rt: &Runtime, sensed: u64) -> GlobalFormId {
    if sensed == PLAYER {
        rt.player()
    } else {
        GlobalFormId(sensed)
    }
}

impl ScriptHost {
    /// A host with no runtime yet: cells show by their static flags until
    /// [`ScriptHost::set_runtime`].
    pub fn new(cfg: HostConfig) -> ScriptHost {
        ScriptHost {
            cfg,
            runtime: None,
            table: Table::default(),
            jobs: VecDeque::new(),
            clock: ClockSync::default(),
            stats: HostStats::default(),
            times: VecDeque::new(),
            menu_mode: false,
            script_changes: Vec::new(),
            entering: Vec::new(),
        }
    }

    /// Hands over the started runtime. Cells loaded so far are reconciled
    /// with it a few references per frame.
    pub fn set_runtime(&mut self, runtime: Runtime) {
        // The world's leveling follows the new game from now on.
        if let Some(old) = self.runtime.replace(runtime) {
            old.detach_leveling();
        }
        if let Some(rt) = &self.runtime {
            rt.attach_leveling();
        }
        let mut cells: Vec<CellKey> = self.table.cells.keys().copied().collect();
        cells.sort_unstable();
        for cell in cells {
            self.jobs.push_back(Job::Load { cell, next: 0 });
        }
    }

    /// Swaps in a runtime restored from a save (`sky_save`) and returns
    /// the one it replaces. Every reference of the loaded cells is shown
    /// again as the new runtime says (enabled, placement, dead, door open
    /// or shut; a body the physics moved goes back to where the save has
    /// it) over the next frames, [`RESHOW_BUDGET`] a frame (the swap
    /// itself only queues them), then gets its load events again a few
    /// per frame (the restored runtime has nothing loaded).
    /// `GameDaysPassed` continues from `game_days` when given.
    ///
    /// `reload_cells` false: the save is of another space, which the
    /// player is about to travel to. The cells shown now get no load
    /// events (their scripts must not run in the loaded game); they stay
    /// on screen until the arrival unloads them, and the arrival's cells
    /// load as usual.
    ///
    /// A reference made at play or visiting stays when the restored
    /// runtime has it in a shown cell, and unloads with that one; the
    /// others are taken out.
    pub fn load_runtime(
        &mut self,
        runtime: Runtime,
        game_days: Option<f64>,
        reload_cells: bool,
    ) -> Option<Runtime> {
        // The old game gives the world's leveling back (its timers, clock
        // and kept levels) before the loaded one's go in: nothing the old
        // one did while this load ran is in them.
        let old = self.runtime.replace(runtime);
        self.forget_old_game(reload_cells);
        if let Some(o) = &old {
            o.detach_leveling();
        }
        if let Some(n) = &self.runtime {
            n.attach_leveling();
        }
        if let Some(days) = game_days.filter(|d| d.is_finite()) {
            let c = &mut self.clock;
            c.start_hour.get_or_insert(0.0);
            c.elapsed_hours = days * 24.0 - f64::from(c.start_hour.unwrap_or(0.0));
        }
        if self.runtime.is_none() {
            return old;
        }
        // What lies loose in the loaded game's shown cells.
        let mut cells: Vec<CellKey> = self.table.cell_ids.keys().copied().collect();
        cells.sort_unstable();
        self.settle_loose(&cells);
        let mut ids: Vec<GlobalFormId> = self.table.entries.keys().copied().collect();
        ids.sort_unstable();
        for id in &ids {
            if let Some(e) = self.table.entries.get_mut(id) {
                e.processed = false;
            }
            // Drawn whole until the save says otherwise: the heads a
            // save keeps are cut again as their corpses come back
            // ([`sky_physics::CollisionWorld::take_restored_heads`]).
            // Now, so that no cut made after this load is undone.
            self.table.set_decapitated(*id, false);
        }
        self.jobs.push_back(Job::Reshow { ids, next: 0 });
        // Refs the old runtime had changed are re-shown by the job; what
        // the restored one reports as changed is shown by it too.
        if let Some(rt) = self.runtime.as_mut() {
            rt.take_changed_references();
            rt.take_open_changes();
        }
        if reload_cells {
            let mut cells: Vec<CellKey> = self.table.cells.keys().copied().collect();
            cells.sort_unstable();
            for cell in cells {
                self.jobs.push_back(Job::Load { cell, next: 0 });
            }
        }
        old
    }

    /// Clears what the host holds of the game left behind, the new runtime
    /// being in. Every field is named: a new one has to be put in its
    /// place here.
    fn forget_old_game(&mut self, reload_cells: bool) {
        let ScriptHost {
            // Settings and what was measured.
            cfg: _,
            stats: _,
            times: _,
            // Set by the caller, and each frame.
            runtime,
            menu_mode: _,
            clock: _,
            table,
            jobs,
            script_changes,
            entering,
        } = self;
        let Table {
            // What the loaded cells list and the scene shows of it, shown
            // again as the new runtime says.
            entries,
            cells: _,
            children: _,
            add: _,
            remove: _,
            redrawn: _,
            lights_dirty: _,
            open_doors: _,
            // Drained each frame, before a load can come.
            release: _,
            looks: _,
            door_calls: _,
            door_swings,
            swinging: _,
            doors: _,
            doors_version: _,
            // The old game's graphs: started again as each is reshown, and
            // the new runtime was told of none.
            objects,
            posed,
            gone_objects,
            // Actors waiting for the AI to place them.
            hold_actors,
            held,
            cell_ids,
            away,
        } = table;
        objects.clear();
        posed.clear();
        gone_objects.clear();
        door_swings.clear();
        // Who left their cell is the save's to say (the AI marks them as it
        // reads the cells again). Until it has, those who are to be held
        // back are: one away in both games would show at home meanwhile.
        for id in away.drain() {
            let actor = entries.get(&id).is_some_and(|e| {
                !e.visitor && e.draw.as_ref().is_some_and(|d| is_actor_draw(id, d))
            });
            if *hold_actors && actor {
                held.insert(id, Duration::ZERO);
            }
        }
        // Work queued for the old runtime: loads are redone (or not at
        // all), unloads concern references the new one never loaded.
        jobs.clear();
        script_changes.clear();
        entering.clear();
        let mut kept: Vec<(GlobalFormId, Option<CellKey>)> = match runtime {
            Some(rt) => entries
                .iter()
                .map(|(&id, e)| (id, kept_in(rt, cell_ids, id, e)))
                .filter(|&(id, k)| k != entries.get(&id).map(|e| e.cell))
                .collect(),
            None => Vec::new(),
        };
        if !reload_cells {
            // The cells shown now belong to the game that was left: the
            // loaded one never visited them, so it never counts them as
            // left when the arrival unloads them.
            cell_ids.clear();
        }
        kept.sort_unstable_by_key(|&(id, _)| id);
        for (id, cell) in kept {
            match cell {
                Some(cell) => self.rehome(id, cell),
                None => self.take_out(id),
            }
        }
    }

    /// Lists `id` under the loaded cell `cell`: it unloads with that one.
    fn rehome(&mut self, id: GlobalFormId, cell: CellKey) {
        let Some(e) = self.table.entries.get_mut(&id) else {
            return;
        };
        let old = std::mem::replace(&mut e.cell, cell);
        if let Some(v) = self.table.cells.get_mut(&old) {
            v.retain(|x| *x != id);
        }
        if let Some(v) = self.table.cells.get_mut(&cell) {
            v.push(id);
        }
    }

    /// Shows `id` as the runtime has it (see [`ScriptHost::load_runtime`]).
    fn reshow(&mut self, id: GlobalFormId) {
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };
        self.table.start_object(id, rt);
        let Some(e) = self.table.entries.get_mut(&id) else {
            return;
        };
        if e.moved.take().is_some()
            && let (Some(m), Some(d)) = (e.shown.take(), &e.draw)
        {
            let body = (id.0, d.model.as_str(), m);
            take_back(&mut self.table.add, &mut self.table.remove, body);
            self.table.redrawn.insert(id.0);
        }
        if e.door {
            let open = rt
                .reference_info(id)
                .is_some_and(|i| matches!(i.open_state, 1 | 2));
            // A door still swinging shut when a load comes is told again
            // (without a swing): its timer and collision are the old game's.
            let swinging = self.table.swinging.contains_key(&id);
            if open != self.table.open_doors.contains(&id) || swinging {
                if open {
                    self.table.open_doors.insert(id);
                } else {
                    self.table.open_doors.remove(&id);
                }
                self.table.door_calls.push(DoorCall {
                    id,
                    open,
                    swing: false,
                });
            }
        }
        if e.visual() {
            self.table.set_body(id, rt);
            // One whole again has its graph back.
            self.table.start_object(id, rt);
            self.table.apply(id, rt.is_shown(id), rt.placement(id));
        }
    }

    /// The objects with a graph, and how many of them are on their way.
    pub fn object_counts(&self) -> (usize, usize) {
        (self.table.objects.len(), self.table.objects.active())
    }

    /// The pose the object `id` is drawn and collides in; `None` while it
    /// has no graph.
    pub fn object_pose(&self, id: GlobalFormId) -> Option<sky_render::NodePoses> {
        self.table.objects.pose(id)
    }

    /// References a load still has to show again
    /// ([`ScriptHost::load_runtime`]).
    pub fn reshow_pending(&self) -> usize {
        self.jobs
            .iter()
            .map(|j| match j {
                Job::Reshow { ids, next } => ids.len().saturating_sub(*next),
                _ => 0,
            })
            .sum()
    }

    pub fn is_running(&self) -> bool {
        self.runtime.is_some()
    }

    pub fn runtime(&self) -> Option<&Runtime> {
        self.runtime.as_ref()
    }

    /// Draws the actor `id` with `recipe` from now on, dead or beheaded
    /// as it is drawn now: taken out and added again when that changes.
    /// The recipe it is left with.
    pub fn set_look(&mut self, id: GlobalFormId, recipe: Arc<ActorRecipe>) -> Arc<ActorRecipe> {
        if !self.table.set_look(id, &recipe) {
            return recipe;
        }
        if let Some(rt) = self.runtime.as_ref() {
            self.table.apply(id, rt.is_shown(id), rt.placement(id));
        }
        self.table.look(id).unwrap_or(recipe)
    }

    /// Whether the actor `id` is drawn beheaded ([`ScriptHost::behead`]).
    pub fn is_beheaded(&self, id: GlobalFormId) -> bool {
        self.table
            .entries
            .get(&id)
            .and_then(|e| e.draw.as_ref())
            .and_then(|d| d.actor.as_ref())
            .is_some_and(|r| r.decapitated)
    }

    /// Draws the actor `id` beheaded from now on (its head cut by a
    /// killmove): it is drawn again at the next frame. Whether it was
    /// shown whole until now.
    /// The runtime keeps it ([`Runtime::note_beheaded`]): a cell shown
    /// again, and a save, draw the corpse headless.
    pub fn behead(&mut self, id: GlobalFormId) -> bool {
        if let Some(rt) = self.runtime.as_mut() {
            rt.note_beheaded(id);
        }
        if !self.table.set_decapitated(id, true) {
            return false;
        }
        if let Some(rt) = self.runtime.as_ref() {
            self.table.set_body(id, rt);
            self.table.apply(id, rt.is_shown(id), rt.placement(id));
        }
        true
    }

    pub fn runtime_mut(&mut self) -> Option<&mut Runtime> {
        self.runtime.as_mut()
    }

    pub fn stats(&self) -> HostStats {
        self.stats
    }

    /// Cell work (references to load or unload in the runtime) waiting.
    pub fn jobs_pending(&self) -> usize {
        self.jobs.len()
    }

    /// Every reference of the loaded cells, in id order: what
    /// [`ScriptHost::load_runtime`] asks the new runtime about.
    pub fn reference_ids(&self) -> Vec<GlobalFormId> {
        let mut ids: Vec<GlobalFormId> = self.table.entries.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// Whether the scene currently shows an instance for `id`.
    pub fn is_shown(&self, id: GlobalFormId) -> bool {
        self.table
            .entries
            .get(&id)
            .is_some_and(|e| e.shown.is_some())
    }

    /// The matrix of the instance shown for `id`.
    pub fn shown_transform(&self, id: GlobalFormId) -> Option<Mat4> {
        self.table.entries.get(&id).and_then(|e| e.shown)
    }

    /// The model and place of the shown reference `id` that is no actor
    /// (where the physics has its body, once it moved).
    pub fn shown_thing(&self, id: GlobalFormId) -> Option<(String, Mat4)> {
        let e = self.table.entries.get(&id)?;
        let draw = e.draw.as_ref().filter(|d| d.actor.is_none())?;
        let at = e.shown?;
        Some((draw.model.clone(), e.moved.unwrap_or(at)))
    }

    /// References of loaded cells.
    pub fn reference_count(&self) -> usize {
        self.table.entries.len()
    }

    /// p50, p99 and the maximum of the last frames' [`FrameReport::elapsed`].
    pub fn frame_percentiles(&self) -> Option<(Duration, Duration, Duration)> {
        if self.times.is_empty() {
            return None;
        }
        let mut v: Vec<Duration> = self.times.iter().copied().collect();
        v.sort_unstable();
        Some((percentile(&v, 50.0), percentile(&v, 99.0), v[v.len() - 1]))
    }

    /// A cell was loaded with these references. Its instances reach the
    /// scene in the next [`ScriptHost::frame`].
    pub fn cell_loaded(&mut self, cell: CellKey, refs: Vec<CellRef>) {
        self.cell_loaded_in(cell, None, refs);
    }

    /// [`ScriptHost::cell_loaded`], telling which `CELL` record it is:
    /// the runtime then counts the cell as shown to the player, and as
    /// left when it unloads (cells reset after the player has been away,
    /// [`sky_runtime::cell_resets`]).
    pub fn cell_loaded_in(&mut self, cell: CellKey, id: Option<GlobalFormId>, refs: Vec<CellRef>) {
        if self.table.cells.contains_key(&cell) {
            self.cell_unloaded(cell);
        }
        if let Some(id) = id {
            self.table.cell_ids.insert(cell, id);
        }
        self.stats.cells_loaded += 1;
        let mut ids = Vec::with_capacity(refs.len());
        let mut drawn = Vec::new();
        for r in refs {
            let id = r.id;
            // A visitor stays where it visits.
            if self.table.entries.get(&id).is_some_and(|e| e.visitor) {
                continue;
            }
            // A reference listed by two cells belongs to the newer one.
            self.take_out(id);
            if let Some(p) = r.enable_parent {
                self.table.children.entry(p).or_default().push(id);
            }
            if r.teleport.is_some() {
                self.table.doors.insert(id);
            }
            if self.table.hold_actors && r.draw.as_ref().is_some_and(|d| is_actor_draw(id, d)) {
                self.table.held.insert(id, Duration::ZERO);
            }
            drawn.extend(r.level.map(|level| (id, level)));
            self.table.entries.insert(id, Entry::new(cell, r));
            ids.push(id);
        }
        self.table.cells.insert(cell, ids);
        self.settle_loose(&[cell]);
        let ids = self.table.cells.get(&cell).cloned().unwrap_or_default();
        if let Some(rt) = self.runtime.as_ref() {
            // At once, not when the reference's job comes: the AI reads
            // the actors of a cell as soon as it is in.
            for (id, level) in drawn {
                rt.actor_drawn_at(id, level);
            }
            // Shown at once as the runtime says; the events follow.
            for &id in &ids {
                if self.table.entries.get(&id).is_some_and(Entry::visual) {
                    let visible = rt.is_shown(id);
                    self.table.set_body(id, rt);
                    self.table.apply(id, visible, rt.placement(id));
                }
            }
            if let Some(rt) = self.runtime.as_mut() {
                for &id in &ids {
                    self.table.start_object(id, rt);
                }
            }
            self.jobs.push_back(Job::Load { cell, next: 0 });
        } else {
            // No runtime yet: show by the static flag, reconcile later.
            for &id in &ids {
                let visible = self
                    .table
                    .entries
                    .get(&id)
                    .is_some_and(|e| e.static_visible);
                self.table.apply(id, visible, None);
            }
        }
    }

    /// Takes one entry out of the table (its instance and light go).
    fn forget(&mut self, id: GlobalFormId) {
        let Some(e) = self.table.entries.remove(&id) else {
            return;
        };
        self.table.take_body(id, &e);
        self.table.drop_object(id);
        self.table.lights_dirty |= e.lit.is_some();
        self.table.doors.remove(&id);
        self.table.open_doors.remove(&id);
        self.table.swinging.remove(&id);
        self.table.held.remove(&id);
        if e.shown.is_some() && e.teleport.is_some() {
            self.table.doors_version += 1;
        }
        if let Some(p) = e.enable_parent
            && let Some(kids) = self.table.children.get_mut(&p)
        {
            kids.retain(|k| *k != id);
        }
    }

    /// Whether `id` is shown as the runtime (or, before it runs, the
    /// record) says.
    fn wanted_state(&self, id: GlobalFormId) -> (bool, Option<Placement>) {
        match self.runtime.as_ref() {
            Some(rt) => (rt.is_shown(id), rt.placement(id)),
            None => (
                self.table
                    .entries
                    .get(&id)
                    .is_some_and(|e| e.static_visible),
                None,
            ),
        }
    }

    /// The game took `id` out of the cell its record places it in (the
    /// AI moved an actor to another space): it is not shown there,
    /// whatever the runtime says, also when that cell loads again, until
    /// `set_away(id, false)` brings it back. A visitor entry
    /// ([`ScriptHost::visit`]) still shows.
    pub fn set_away(&mut self, id: GlobalFormId, away: bool) {
        let changed = if away {
            self.table.away.insert(id)
        } else {
            self.table.away.remove(&id)
        };
        if !changed || self.table.entries.get(&id).is_none_or(|e| e.visitor) {
            return;
        }
        let (visible, placement) = self.wanted_state(id);
        self.table.apply(id, visible, placement);
    }

    /// Game days passed (`GameDaysPassed`) as of the last frame; None
    /// before the first frame with a runtime.
    pub fn game_days(&self) -> Option<f64> {
        let c = &self.clock;
        c.last_game_seconds?;
        Some(c.days())
    }

    /// Holds back the actors of the cells that load from now on (not
    /// shown) until [`ScriptHost::release`]: the AI places them first
    /// (it may move one elsewhere), so none shows at its record's spot
    /// and then jumps.
    pub fn set_hold_actors(&mut self, hold: bool) {
        self.table.hold_actors = hold;
    }

    /// Shows the actors held back longer than the timeout.
    fn age_held(&mut self, dt: Duration) {
        if self.table.held.is_empty() {
            return;
        }
        let timeout = self.cfg.hold_timeout;
        let mut expired = Vec::new();
        for (id, age) in &mut self.table.held {
            *age += dt;
            if *age > timeout {
                expired.push(*id);
            }
        }
        self.stats.held_timeouts += expired.len();
        for id in expired {
            self.release(id);
        }
    }

    /// Shows a held actor ([`ScriptHost::set_hold_actors`]) as the
    /// runtime says.
    pub fn release(&mut self, id: GlobalFormId) {
        if self.table.held.remove(&id).is_none() {
            return;
        }
        let (visible, placement) = self.wanted_state(id);
        self.table.apply(id, visible, placement);
    }

    /// Releases every held actor of a loaded cell.
    pub fn release_cell(&mut self, cell: CellKey) {
        let ids: Vec<GlobalFormId> = self
            .table
            .cells
            .get(&cell)
            .map(|v| {
                v.iter()
                    .copied()
                    .filter(|id| self.table.held.contains_key(id))
                    .collect()
            })
            .unwrap_or_default();
        for id in ids {
            self.release(id);
        }
    }

    /// Whether `id` is held back ([`ScriptHost::set_hold_actors`]).
    pub fn is_held(&self, id: GlobalFormId) -> bool {
        self.table.held.contains_key(&id)
    }

    /// Actors held back now.
    pub fn held_count(&self) -> usize {
        self.table.held.len()
    }

    /// The cells of the actors held back, each with its longest hold.
    pub fn held_cells(&self) -> Vec<(CellKey, Duration)> {
        let mut out: Vec<(CellKey, Duration)> = Vec::new();
        for (id, &age) in &self.table.held {
            let Some(e) = self.table.entries.get(id) else {
                continue;
            };
            match out.iter_mut().find(|c| c.0 == e.cell) {
                Some(c) => c.1 = c.1.max(age),
                None => out.push((e.cell, age)),
            }
        }
        out
    }

    /// Whether a loaded cell lists `id`, or it visits one.
    pub fn is_listed(&self, id: GlobalFormId) -> bool {
        self.table.entries.contains_key(&id)
    }

    /// The references scripts enabled, disabled, moved or turned in the
    /// last frame, with the children of the enable parents among them (the AI follows its actors with them).
    pub fn script_changes(&self) -> &[GlobalFormId] {
        &self.script_changes
    }

    /// Changes whenever the shown load doors change (what the AI's ways
    /// out are rebuilt on).
    pub fn doors_version(&self) -> u64 {
        self.table.doors_version
    }

    /// Whether `id` is away from its cell ([`ScriptHost::set_away`]).
    pub fn is_away(&self, id: GlobalFormId) -> bool {
        self.table.away.contains(&id)
    }

    /// Shows `r` as a reference of the loaded cell `cell` although its
    /// record is elsewhere (an actor the AI brought into this space), as
    /// the runtime says (enabled, placement); its load events follow a
    /// few per frame like the cell's. It goes with the cell, or with
    /// [`ScriptHost::leave`]; the cell it belongs to does not take it
    /// back while it visits. False when `cell` is not loaded.
    pub fn visit(&mut self, cell: CellKey, r: CellRef) -> bool {
        self.visit_as(cell, r, false)
    }

    /// Shows the item `id`, dropped just now, in the loaded cell it lies
    /// in ([`sky_runtime::Runtime::loose_item`]), and lets it fall. False
    /// when it lies in no loaded cell.
    pub fn drop_in(&mut self, id: GlobalFormId) -> bool {
        self.show_loose(id, true)
    }

    /// [`ScriptHost::visit`]s the loose item `id` where it lies.
    fn show_loose(&mut self, id: GlobalFormId, falls: bool) -> bool {
        let Some(rt) = self.runtime.as_ref() else {
            return false;
        };
        let Some(item) = rt.loose_item(id) else {
            return false;
        };
        let Some((&cell, _)) = self.table.cell_ids.iter().find(|c| *c.1 == item.cell) else {
            return false;
        };
        let r = crate::loose::cell_ref(rt, &item);
        self.visit_as(cell, r, falls)
    }

    /// Makes the loaded cells `cells` hold what lies loose in them: the
    /// items dropped or made at play there join as visitors (out of the
    /// loaded cell whose own they are, if any), and the cells' own items
    /// that lie elsewhere now stay out of theirs.
    fn settle_loose(&mut self, cells: &[CellKey]) {
        let Some(rt) = self.runtime.as_ref() else {
            return;
        };
        let mut joining = Vec::new();
        let loose = rt.loose_items();
        for &cell in cells {
            let Some(&here) = self.table.cell_ids.get(&cell) else {
                continue;
            };
            // Only actors are held away otherwise (by the AI).
            for id in self.table.cells.get(&cell).into_iter().flatten() {
                let draw = self.table.entries.get(id).and_then(|e| e.draw.as_ref());
                if draw.is_some_and(|d| !is_actor_draw(*id, d)) {
                    self.table.away.remove(id);
                }
            }
            for item in &loose {
                let listed = self.table.entries.get(&item.id);
                if item.cell == here {
                    if listed.is_none_or(|e| !e.visitor && e.cell != cell) {
                        joining.push((cell, crate::loose::cell_ref(rt, item)));
                    }
                } else if listed.is_some_and(|e| !e.visitor && e.cell == cell) {
                    self.table.away.insert(item.id);
                }
            }
        }
        for (cell, r) in joining {
            let id = r.id;
            self.take_out(id);
            let mut e = Entry::new(cell, r);
            e.visitor = true;
            self.table.entries.insert(id, e);
            self.table.cells.entry(cell).or_default().push(id);
        }
    }

    fn visit_as(&mut self, cell: CellKey, r: CellRef, falls: bool) -> bool {
        if !self.table.cells.contains_key(&cell) {
            return false;
        }
        let id = r.id;
        self.take_out(id);
        // It follows its enable parent as a listed one does.
        if let Some(p) = r.enable_parent {
            self.table.children.entry(p).or_default().push(id);
        }
        let mut e = Entry::new(cell, r);
        e.visitor = true;
        e.falls = falls;
        self.table.entries.insert(id, e);
        if let Some(v) = self.table.cells.get_mut(&cell) {
            v.push(id);
        }
        let (visible, placement) = self.wanted_state(id);
        self.table.apply(id, visible, placement);
        if self.runtime.is_some() {
            self.jobs.push_back(Job::Load {
                cell,
                next: self.table.cells.get(&cell).map_or(0, |v| v.len() - 1),
            });
        }
        true
    }

    /// The loaded cell whose `CELL` record is `cell`.
    pub fn loaded_key(&self, cell: GlobalFormId) -> Option<CellKey> {
        let mut loaded = self.table.cell_ids.iter();
        loaded.find(|c| *c.1 == cell).map(|(&k, _)| k)
    }

    /// The shown reference `id` moved into the loaded cell `cell`: it
    /// loads and unloads with that one from now on. Whether it changed
    /// cells.
    pub fn carry(&mut self, id: GlobalFormId, cell: CellKey) -> bool {
        if !self.table.cells.contains_key(&cell) {
            return false;
        }
        let Some(e) = self.table.entries.get_mut(&id) else {
            return false;
        };
        // Its events are still on their way: not yet. Nor while either
        // cell loads: that work goes by the place in the cell's list.
        let loads = |j: &Job| {
            matches!(j, Job::Load { cell: c, .. } | Job::Loaded { cell: c, .. }
                if *c == cell || *c == e.cell)
        };
        if e.cell == cell || !e.processed || self.jobs.iter().any(loads) {
            return false;
        }
        let old = std::mem::replace(&mut e.cell, cell);
        if let Some(v) = self.table.cells.get_mut(&old) {
            v.retain(|x| *x != id);
        }
        if let Some(v) = self.table.cells.get_mut(&cell) {
            v.push(id);
        }
        true
    }

    /// The `CELL` record `id` is listed under.
    pub fn cell_of(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        let e = self.table.entries.get(&id)?;
        self.table.cell_ids.get(&e.cell).copied()
    }

    /// A visitor ([`ScriptHost::visit`]) left: its instance goes at the
    /// next frame and it gets the unload events. Nothing for a reference
    /// that is not visiting.
    pub fn leave(&mut self, id: GlobalFormId) {
        if !self.table.entries.get(&id).is_some_and(|e| e.visitor) {
            return;
        }
        self.take_out(id);
        if self.runtime.is_some() {
            self.jobs.push_back(Job::Unload {
                ids: vec![id],
                next: 0,
            });
        }
    }

    /// Whether `id` is listed as a visitor ([`ScriptHost::visit`]).
    pub fn is_visitor(&self, id: GlobalFormId) -> bool {
        self.table.entries.get(&id).is_some_and(|e| e.visitor)
    }

    /// Takes `id` out of the table and the cell that lists it.
    fn take_out(&mut self, id: GlobalFormId) {
        let Some(old) = self.table.entries.get(&id).map(|e| e.cell) else {
            return;
        };
        if let Some(v) = self.table.cells.get_mut(&old)
            && let Some(at) = v.iter().position(|x| *x == id)
        {
            v.remove(at);
            // The cell's work goes by the place in this list: what was
            // behind the one taken moved down one.
            for job in &mut self.jobs {
                if let Job::Load { cell, next } | Job::Loaded { cell, next } = job
                    && *cell == old
                    && at < *next
                {
                    *next -= 1;
                }
            }
        }
        self.forget(id);
    }

    /// Reads the state of `ids` in the runtime a few per frame (after other
    /// cell work), so that a cell holding them shows without reading
    /// records when it loads. Nothing is sent to scripts.
    pub fn warm(&mut self, ids: Vec<GlobalFormId>) {
        if self.runtime.is_some() && !ids.is_empty() {
            self.jobs.push_back(Job::Warm { ids, next: 0 });
        }
    }

    /// A cell was unloaded: its instances and lights go at the next frame,
    /// its references get the unload events a few per frame.
    pub fn cell_unloaded(&mut self, cell: CellKey) {
        self.jobs.retain(
            |j| !matches!(j, Job::Load { cell: c, .. } | Job::Loaded { cell: c, .. } if *c == cell),
        );
        let ids = self.table.remove_cell(cell);
        let unloaded = ids.clone();
        if let Some(id) = self.table.cell_ids.remove(&cell)
            && let Some(rt) = self.runtime.as_ref()
        {
            rt.cell_hidden(id, &ids);
        }
        self.stats.cells_unloaded += 1;
        if self.runtime.is_some() {
            self.jobs.push_back(Job::Unload { ids, next: 0 });
        }
        // What rolled into a cell that stays is seen there.
        for id in unloaded {
            self.show_loose(id, false);
        }
    }

    /// Whether a menu that pauses the game is up: `Utility.Wait`, the
    /// update registrations, scenes, held actors and doors stop.
    pub fn set_menu_mode(&mut self, on: bool) {
        self.menu_mode = on;
    }

    /// The lights of the shown references, when they changed since the
    /// last call.
    pub fn take_lights(&mut self) -> Option<Vec<PointLight>> {
        if !std::mem::take(&mut self.table.lights_dirty) {
            return None;
        }
        Some(self.table.entries.values().filter_map(|e| e.lit).collect())
    }

    /// One frame of scripts: advances the game clock, does cell work, runs
    /// the VM, applies what scripts changed and hands the scene its
    /// additions and removals. Never waits on anything.
    pub fn frame(&mut self, scene: &mut dyn SceneSink, input: &FrameInput) -> FrameReport {
        let t0 = Instant::now();
        let mut report = FrameReport::default();
        if self.runtime.is_some() {
            noted("script clock", 0, || self.sync_runtime(input));
            report.refs_processed = noted("script cell work", 0, || self.run_jobs());
            if let Some(rt) = self.runtime.as_mut() {
                rt.time_natives(crate::frame_parts::watching().then_some(SLOW_NATIVE));
                report.ops = noted("script VM", 0, || rt.update(self.cfg.vm_budget).ops);
                for (name, took) in rt.take_slow_natives() {
                    eprintln!("slow native {name} {:.1} ms", took.as_secs_f32() * 1e3);
                    crate::frame_parts::note("slow natives", took, 1);
                }
            }
            noted("script changes", 0, || self.apply_changes());
            noted("translations", 0, || self.slide_translated(scene));
        }
        // What moves in the world stands still in a menu.
        let world_dt = if self.menu_mode {
            Duration::ZERO
        } else {
            input.dt
        };
        // The AI places held actors once scripts run: until then they wait.
        if self.is_running() {
            self.age_held(world_dt);
        }
        if let Some(rt) = self.runtime.as_mut() {
            self.table.step_objects(rt, world_dt.as_secs_f32());
        }
        noted("script flush", 0, || self.table.flush(scene));
        self.table.step_doors(scene, world_dt.as_secs_f32());
        report.jobs_pending = self.jobs.len();
        report.elapsed = t0.elapsed();
        self.stats.frames += 1;
        self.stats.vm_ops += report.ops;
        if self.times.len() == TIMES_KEPT {
            self.times.pop_front();
        }
        self.times.push_back(report.elapsed);
        report
    }

    /// Player, game clock and clock globals.
    fn sync_runtime(&mut self, input: &FrameInput) {
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };
        let heading = std::f32::consts::FRAC_PI_2 - input.yaw;
        rt.set_player_placement(input.player.to_array(), [0.0, 0.0, heading]);
        advance_clock(rt, &mut self.clock, &input.clock, input.dt, self.menu_mode);
    }

    /// The hour a script set the clock to since the last call, with the
    /// days passed moved to it.
    pub fn take_hour_set(&mut self) -> Option<f32> {
        let rt = self.runtime.as_mut()?;
        let hour = rt.take_hour_set()?;
        self.set_clock_hour(hour);
        Some(hour)
    }

    /// Moves the days passed to `hour` of the day they are in (the day is
    /// kept, the hour replaced), so that a save of this game has that hour.
    /// TODO(unverified): what the original does to `GameDaysPassed` when a
    /// script sets `GameHour`, an earlier hour included.
    pub fn set_clock_hour(&mut self, hour: f32) {
        let days = self.clock.hours();
        let set = (days / 24.0).floor() * 24.0 + f64::from(hour);
        self.clock.elapsed_hours += set - days;
    }

    /// Moves the days passed to `days`. Forward, the runtime's game-time
    /// clock moves as far (cell resets, vendors, update registrations);
    /// back, only the date does: that clock never runs back.
    pub fn set_game_days(&mut self, days: f64) {
        let before = self.clock.elapsed_hours;
        let start = f64::from(self.clock.start_hour.unwrap_or(0.0));
        self.clock.elapsed_hours = days * 24.0 - start;
        let forward = self.clock.elapsed_hours - before;
        if forward > 0.0
            && let Some(rt) = self.runtime.as_mut()
        {
            rt.advance_time(Duration::ZERO, self.menu_mode, forward);
        }
    }

    /// Where the reference is drawn: its placement, or where physics or
    /// its animation last moved it.
    pub fn drawn_transform(&self, id: GlobalFormId) -> Option<glam::Mat4> {
        let e = self.table.entries.get(&id)?;
        e.moved.or(e.shown)
    }

    /// Gives the runtime the game time of `clock` that it has not had yet,
    /// at once (waiting, sleeping): its clocks, its cells' timers and the
    /// globals `GameHour`, `GameDaysPassed` and `TimeScale`.
    pub fn sync_clock(&mut self, clock: &SkyClock) {
        if let Some(rt) = self.runtime.as_mut() {
            advance_clock(rt, &mut self.clock, clock, Duration::ZERO, true);
        }
    }

    /// Cell work for up to the attach budget (at least one reference).
    fn run_jobs(&mut self) -> usize {
        let start = Instant::now();
        let mut done = 0;
        let mut reshown = 0usize;
        while let Some(job) = self.jobs.front_mut() {
            match job {
                Job::Load { cell, next } => {
                    // The cell starts to load: it is shown to the player.
                    if *next == 0
                        && let (Some(&c), Some(rt)) =
                            (self.table.cell_ids.get(cell), self.runtime.as_ref())
                    {
                        rt.cell_shown(c);
                    }
                    let id = self
                        .table
                        .cells
                        .get(cell)
                        .and_then(|v| v.get(*next))
                        .copied();
                    *next += 1;
                    match id {
                        Some(id) => self.load_reference(id),
                        None => {
                            *job = Job::Loaded {
                                cell: *cell,
                                next: 0,
                            };
                            continue;
                        }
                    }
                }
                Job::Loaded { cell, next } => {
                    let id = self
                        .table
                        .cells
                        .get(cell)
                        .and_then(|v| v.get(*next))
                        .copied();
                    *next += 1;
                    let Some(id) = id else {
                        self.jobs.pop_front();
                        continue;
                    };
                    if let Some(rt) = self.runtime.as_mut() {
                        self.stats.handlers += rt.reference_cell_loaded(id);
                    }
                }
                Job::Unload { ids, next } => match ids.get(*next).copied() {
                    Some(id) => {
                        *next += 1;
                        self.unload_reference(id);
                    }
                    None => {
                        self.jobs.pop_front();
                        continue;
                    }
                },
                Job::Reshow { ids, next } => match ids.get(*next).copied() {
                    Some(id) => {
                        *next += 1;
                        self.reshow(id);
                        reshown += 1;
                        if reshown.is_multiple_of(64) && start.elapsed() >= RESHOW_BUDGET {
                            break;
                        }
                        continue;
                    }
                    None => {
                        self.jobs.pop_front();
                        continue;
                    }
                },
                Job::Warm { ids, next } => match ids.get(*next).copied() {
                    Some(id) => {
                        *next += 1;
                        if let Some(rt) = self.runtime.as_ref() {
                            rt.is_disabled(id);
                        }
                    }
                    None => {
                        self.jobs.pop_front();
                        continue;
                    }
                },
            }
            done += 1;
            if start.elapsed() >= self.cfg.attach_budget {
                break;
            }
        }
        done
    }

    fn load_reference(&mut self, id: GlobalFormId) {
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };
        // Before its events: `OnLoad` may play an animation.
        self.table.start_object(id, rt);
        let r = rt.reference_loaded(id);
        self.stats.refs_loaded += 1;
        self.stats.scripts_attached += r.newly_attached;
        self.stats.handlers += r.handlers;
        self.stats.scripted_refs += usize::from(r.newly_attached > 0 || r.handlers > 0);
        let Some(e) = self.table.entries.get_mut(&id) else {
            return;
        };
        e.processed = true;
        if e.door
            && rt
                .reference_info(id)
                .is_some_and(|i| matches!(i.open_state, 1 | 2))
            && self.table.open_doors.insert(id)
        {
            self.table.door_calls.push(DoorCall {
                id,
                open: true,
                swing: false,
            });
        }
        if !e.visual() {
            return;
        }
        let static_visible = e.static_visible;
        let record = e
            .draw
            .as_ref()
            .map(|d| (d.transform.position, d.transform.rotation));
        let visible = rt.is_shown(id);
        let placement = rt.placement(id);
        let moved = matches!(
            (placement, record),
            (Some(p), Some((pos, rot))) if p.position != pos || p.angle != rot
        );
        self.stats.load_corrections += usize::from(visible != static_visible || moved);
        self.table.set_body(id, rt);
        self.table.apply(id, visible, placement);
    }

    fn unload_reference(&mut self, id: GlobalFormId) {
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };
        // A reference that a newer cell took over stays loaded.
        if self.table.entries.contains_key(&id) {
            return;
        }
        let handlers = rt.reference_unloaded(id);
        self.stats.refs_unloaded += 1;
        self.stats.handlers += handlers;
    }

    /// Re-shows what scripts enabled, disabled or moved, and the children
    /// of enable parents that changed.
    fn apply_changes(&mut self) {
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };
        for (id, state) in rt.take_open_changes() {
            let Some(entry) = self.table.entries.get(&id).filter(|e| e.door) else {
                continue;
            };
            let seen = entry.processed && entry.shown.is_some();
            let open = matches!(state, 1 | 2);
            if open == self.table.open_doors.contains(&id) {
                continue;
            }
            if open {
                self.table.open_doors.insert(id);
            } else {
                self.table.open_doors.remove(&id);
            }
            self.table.door_calls.push(DoorCall {
                id,
                open,
                swing: true,
            });
            if seen && self.table.door_swings.len() < MAX_DOOR_SWINGS {
                self.table.door_swings.push((id, open));
            }
        }
        let changed = rt.take_changed_references();
        self.script_changes.clear();
        self.script_changes.extend_from_slice(&changed);
        let mut queue: VecDeque<GlobalFormId> = changed.into();
        let mut seen = HashSet::new();
        let mut made = Vec::new();
        while let Some(id) = queue.pop_front() {
            if !seen.insert(id) {
                continue;
            }
            // What is made at play (`PlaceAtMe`) appears, and what a
            // script moved to another cell goes there.
            if !self.table.entries.contains_key(&id) || self.table.left_its_cell(rt, id) {
                made.push(id);
            }
            if self
                .table
                .entries
                .get(&id)
                .is_some_and(|e| e.processed && e.visual())
            {
                let visible = rt.is_shown(id);
                let placement = rt.placement(id);
                self.table.set_body(id, rt);
                self.table.start_object(id, rt);
                if self.table.apply(id, visible, placement) {
                    self.stats.script_changes += 1;
                }
            }
            if let Some(kids) = self.table.children.get(&id) {
                // The AI follows them too: a parent's flip is their change.
                self.script_changes.extend(kids.iter().copied());
                queue.extend(kids.iter().copied());
            }
        }
        for id in made {
            // Out of the cell it left, listed there as a visitor still. It
            // unloads unless a loaded cell shows it.
            self.leave(id);
            self.show_loose(id, false);
        }
    }

    /// Moves what translations moved.
    fn slide_translated(&mut self, scene: &mut dyn SceneSink) {
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };
        for id in rt.take_translated() {
            if let Some(placement) = rt.placement(id) {
                self.table.slide(id, placement, scene);
            }
        }
    }

    /// The load door `door` was gone through by someone else: heard like a
    /// door that swings open, while it is shown.
    pub fn sound_load_door(&mut self, door: GlobalFormId) {
        let shown = (self.table.entries.get(&door)).is_some_and(|e| e.shown.is_some());
        // Two through it in one frame are one.
        if shown
            && self.table.door_swings.len() < MAX_DOOR_SWINGS
            && !self.table.door_swings.contains(&(door, true))
        {
            self.table.door_swings.push((door, true));
        }
    }

    /// What was activated since the last call: each one's base, place and
    /// whether it is a load door ([`Runtime::take_heard_activations`]).
    pub fn take_heard_activations(&mut self) -> Vec<(GlobalFormId, Vec3, bool)> {
        let Some(rt) = self.runtime.as_mut() else {
            return Vec::new();
        };
        (rt.take_heard_activations().into_iter())
            .filter_map(|id| {
                let at = Vec3::from(rt.position(id)?);
                // In a cell that is loaded: an interior elsewhere has places
                // of the same numbers.
                let entry = self.table.entries.get(&id)?;
                let door = Some(entry).filter(|e| e.door);
                // A door that leads nowhere swings, and is heard so.
                if door.is_some_and(|e| e.teleport.is_none()) {
                    return None;
                }
                Some((rt.base_of(id)?, at, door.is_some()))
            })
            .collect()
    }

    /// The doors that swung since the last call: base, place and whether
    /// they opened.
    pub fn take_door_swings(&mut self) -> Vec<(GlobalFormId, Vec3, bool)> {
        let swings = std::mem::take(&mut self.table.door_swings);
        let Some(rt) = self.runtime.as_ref() else {
            return Vec::new();
        };
        (swings.into_iter())
            .filter_map(|(id, open)| {
                let base = self.table.entries.get(&id)?.base?;
                Some((base, Vec3::from(rt.position(id)?), open))
            })
            .collect()
    }

    /// The explosions scripts placed in loaded cells since the last call
    /// ([`Runtime::take_blasts`]).
    pub fn take_blasts(&mut self) -> Vec<sky_runtime::Blast> {
        let Some(rt) = self.runtime.as_mut() else {
            return Vec::new();
        };
        let mut blasts = rt.take_blasts();
        blasts.retain(|b| self.table.cell_ids.values().any(|&c| c == b.cell));
        blasts
    }

    /// The reference the crosshair ray reaches first within
    /// [`HostConfig::activate_reach`], with the distance: shown references
    /// the player can activate, unless something that only stops the ray
    /// comes first. Collision decides where a
    /// reference has some in `collision`; the render side (triangles, then
    /// boxes) elsewhere. See [`pick`].
    pub fn pick_with(
        &self,
        origin: Vec3,
        dir: Vec3,
        scene: &dyn SceneSink,
        collision: &dyn CollisionRays,
    ) -> Option<(GlobalFormId, f32)> {
        let reach = self.cfg.activate_reach;
        self.pick_reaching(reach, origin, dir, scene, collision)
    }

    /// [`ScriptHost::pick_with`] as far as `reach`.
    pub fn pick_reaching(
        &self,
        reach: f32,
        origin: Vec3,
        dir: Vec3,
        scene: &dyn SceneSink,
        collision: &dyn CollisionRays,
    ) -> Option<(GlobalFormId, f32)> {
        let shown = self.table.entries.iter().filter_map(|(&id, e)| {
            let (m, d) = (e.shown?, e.draw.as_ref()?);
            Some(pick::Candidate {
                id,
                model: &d.model,
                transform: e.moved.unwrap_or(m),
                role: e.pick,
            })
        });
        pick::first(origin, dir, reach, shown, scene, collision)
    }

    /// How far the activate key reaches.
    pub fn activate_reach(&self) -> f32 {
        self.cfg.activate_reach
    }

    /// Sets how far the activate key reaches
    /// ([`HostConfig::activate_reach`]).
    pub fn set_activate_reach(&mut self, reach: f32) {
        self.cfg.activate_reach = reach;
    }

    /// [`ScriptHost::pick_with`] against render triangles and boxes only.
    pub fn pick(
        &self,
        origin: Vec3,
        dir: Vec3,
        scene: &dyn SceneSink,
    ) -> Option<(GlobalFormId, f32)> {
        self.pick_with(origin, dir, scene, &NoCollision)
    }

    /// The activate key: the default processing of the reference under
    /// the crosshair, and `OnActivate` to its scripts. `None` when nothing
    /// is in reach or scripts are not running yet.
    pub fn activate_with(
        &mut self,
        origin: Vec3,
        dir: Vec3,
        scene: &dyn SceneSink,
        collision: &dyn CollisionRays,
    ) -> Option<Activation> {
        self.runtime.as_ref()?;
        let (picked, distance) = self.pick_with(origin, dir, scene, collision)?;
        let me = self.runtime.as_ref()?.player();
        self.activate_ref(picked, me, distance)
    }

    /// `by` activates `picked`, as [`ScriptHost::activate_with`] does for
    /// what the crosshair is on. Only the player is kept off an actor busy
    /// in a scene.
    pub fn activate_ref(
        &mut self,
        picked: GlobalFormId,
        by: GlobalFormId,
        distance: f32,
    ) -> Option<Activation> {
        let rt = self.runtime.as_mut()?;
        // An ash pile is searched as the body it stands for.
        let target = rt.behind_pile(picked);
        if by == rt.player() && rt.scene_bars_activation(target) {
            return Some(Activation {
                target,
                distance,
                handlers: 0,
                action: DefaultAction::Busy,
            });
        }
        if by == rt.player() {
            rt.break_invisibility(by);
            rt.end_ethereal(by);
        }
        let a = if by == rt.player() {
            rt.activate_by_player(target)
        } else {
            rt.activate(target, Some(by))
        };
        self.stats.activations += 1;
        Some(Activation {
            target,
            distance,
            handlers: a.handlers,
            action: a.action,
        })
    }

    /// [`ScriptHost::activate_with`] against render triangles and boxes
    /// only.
    pub fn activate(
        &mut self,
        origin: Vec3,
        dir: Vec3,
        scene: &dyn SceneSink,
    ) -> Option<Activation> {
        self.activate_with(origin, dir, scene, &NoCollision)
    }

    /// The default activation the player picked among a perk's choices.
    pub fn activate_default(&mut self, target: GlobalFormId) -> Option<Activation> {
        let rt = self.runtime.as_mut()?;
        let a = rt.activate(target, Some(rt.player()));
        Some(Activation {
            target,
            distance: 0.0,
            handlers: a.handlers,
            action: a.action,
        })
    }

    /// The activate prompt of the reference the crosshair is on ("Open
    /// The Inn", "Search Chest (Locked: Adept)"), with its id and
    /// whether it is someone else's (shown red; taking an item is
    /// "Steal").
    pub fn prompt_with(
        &self,
        origin: Vec3,
        dir: Vec3,
        scene: &dyn SceneSink,
        collision: &dyn CollisionRays,
        world: &World<'_>,
        names: &Names,
    ) -> Option<CrosshairPrompt> {
        let (id, _) = self.pick_with(origin, dir, scene, collision)?;
        self.prompt_of(id, world, names)
    }

    /// The activate prompt of `id` ([`ScriptHost::prompt_with`]), under
    /// the label of a perk's choice that replaces it.
    pub fn prompt_of(
        &self,
        id: GlobalFormId,
        world: &World<'_>,
        names: &Names,
    ) -> Option<CrosshairPrompt> {
        let rt = self.runtime.as_ref()?;
        if rt.activation_filtered(id) {
            return None;
        }
        let mut prompt = self.default_prompt(id, world, names)?;
        if let Some((perk, label)) = self.runtime.as_ref()?.replacing_choice(id)
            && let Some(label) = names.all_texts(world, perk, *b"EPF2").get(label)
        {
            prompt.text = match prompt.text.split_once('\n') {
                Some((_, name)) => format!("{label}\n{name}"),
                None => label.clone(),
            };
        }
        Some(prompt)
    }

    /// The prompt of the default activation of `id`.
    pub fn default_prompt(
        &self,
        id: GlobalFormId,
        world: &World<'_>,
        names: &Names,
    ) -> Option<CrosshairPrompt> {
        let e = self.table.entries.get(&id)?;
        let rt = self.runtime.as_ref()?;
        // Nothing left to harvest, nothing to say.
        if rt.is_harvested(id) {
            return None;
        }
        let info = rt.reference_info(id);
        // A leveled lock shows the level it has risen to.
        let lock = rt.lock_level_of(id).map(|l| l.value());
        let open = info.is_some_and(|i| matches!(i.open_state, 1 | 2));
        let base = e.base?;
        // A dead actor is searched, however the player stands.
        if rt.is_dead(id)
            && let Some(text) = names.corpse_text(world, base, id)
        {
            return Some(CrosshairPrompt {
                target: id,
                text,
                owned: false,
            });
        }
        // A living actor: talked to, pickpocketed, or neither.
        let me = rt.player();
        if !rt.is_dead(id) && names.is_actor(world, base) {
            let text = match rt.approach(id)? {
                Approach::Pickpocket => names.pickpocket_text(world, base, id),
                Approach::Talk => {
                    let name = names.name_of(world, base, id);
                    names.activate_text_named(world, base, name, None, false, None, false)
                }
            }?;
            return Some(CrosshairPrompt {
                target: id,
                text,
                owned: false,
            });
        }
        // What belongs to someone else: items, containers, books, beds
        // and chairs, and plants (a door's crime is the picking of its
        // lock, a person's the pickpocket's).
        // A dropped item the player enchanted: its base's verb, and the
        // name it was given.
        let made = rt.created_item(base);
        let record = made.as_ref().map_or(base, |m| m.base);
        let named = made.map(|m| m.name).filter(|n| !n.is_empty());
        let owned = names.is_ownable(world, record) && rt.stolen_from(id, me).is_some();
        let link = e.teleport.as_ref();
        let text = names.activate_text_named(world, record, named, lock, open, link, owned)?;
        Some(CrosshairPrompt {
            target: id,
            text,
            owned,
        })
    }

    /// [`ScriptHost::prompt_with`] against render triangles and boxes
    /// only.
    pub fn prompt(
        &self,
        origin: Vec3,
        dir: Vec3,
        scene: &dyn SceneSink,
        world: &World<'_>,
        names: &Names,
    ) -> Option<CrosshairPrompt> {
        self.prompt_with(origin, dir, scene, &NoCollision, world, names)
    }

    /// The physics moved simulated references: the runtime learns where
    /// they are (`GetPosition`; not a script change) and the crosshair
    /// follows them. References not in the table are ignored, and so are
    /// the other parts of a jointed reference (its first body stands for
    /// it).
    pub fn bodies_moved(&mut self, updates: &[PoseUpdate]) {
        for u in updates.iter().filter(|u| u.draw == u.key) {
            let id = GlobalFormId(u.key);
            let Some(e) = self.table.entries.get_mut(&id) else {
                continue;
            };
            e.moved = Some(u.transform);
            if let Some(rt) = self.runtime.as_mut() {
                rt.set_reference_placement(id, u.position.to_array(), angle_of(u.rotation));
            }
        }
    }

    /// What happened at a bench ([`crate::bench_use`]).
    pub fn bench_call(&mut self, call: &BenchCall) {
        match call {
            BenchCall::Event(bench, event) => self.table.objects.user_event(*bench, event),
            BenchCall::Left(bench) => self.table.objects.leave(*bench),
        }
    }

    /// The loaded objects whose parts are moving.
    pub fn moving_objects(&self) -> Vec<GlobalFormId> {
        self.table.objects.moving().collect()
    }

    /// Occupants entered or left trigger volumes: tells the runtime
    /// ([`Runtime::send_trigger`]) with the occupant, the player or an
    /// actor. One who enters a volume whose cell is still loading for
    /// scripts, or before the game has started, is told when it has
    /// ([`ScriptHost::tick_triggers`]), or as they leave.
    /// Returns how many handlers were queued.
    pub fn trigger_events(&mut self, events: &[TriggerEvent]) -> usize {
        let mut n = 0;
        for e in events {
            let id = GlobalFormId(e.trigger);
            let entry = (id, e.occupant);
            if !e.entered {
                let waited = self.entering.iter().position(|&w| w == entry);
                if let Some(i) = waited {
                    self.entering.remove(i);
                }
                let Some(rt) = self.runtime.as_mut() else {
                    continue;
                };
                let who = Some(occupant(rt, e.occupant));
                // Gone before the rest of the cell was in: a loaded
                // trigger still hears of who passed through.
                if waited.is_some()
                    && self.table.entries.contains_key(&id)
                    && rt.is_reference_loaded(id)
                {
                    n += rt.send_trigger(id, true, who);
                }
                // The runtime drops the leave of one it does not hold as
                // inside, and one whose entry waited may be: a save has
                // them there. A trigger unloaded with someone inside still
                // gets the leave (a script counting occupants would never
                // see them go).
                n += rt.send_trigger(id, false, who);
                continue;
            }
            let Some(cell) = self.table.entries.get(&id).map(|e| e.cell) else {
                continue;
            };
            let loading = loading(&self.jobs, cell);
            match self.runtime.as_mut() {
                Some(rt) if !loading && rt.is_reference_loaded(id) => {
                    n += rt.send_trigger(id, true, Some(occupant(rt, e.occupant)));
                }
                // Its cell is still loading, or the game still starting:
                // who is inside is not reported again.
                _ if self.entering.len() < MAX_ENTERING => self.entering.push(entry),
                _ => {}
            }
        }
        n
    }

    /// `dt` seconds of play: tells the entries that waited for their
    /// trigger's cell to load, and `OnTrigger` for whoever stays inside.
    pub fn tick_triggers(&mut self, dt: f32) -> usize {
        let Some(rt) = self.runtime.as_mut() else {
            return 0;
        };
        let mut n = 0;
        let (table, jobs) = (&self.table.entries, &self.jobs);
        self.entering.retain(|&(id, who)| {
            let Some(e) = table.get(&id) else {
                return false;
            };
            let ready = !loading(jobs, e.cell) && rt.is_reference_loaded(id);
            if ready {
                n += rt.send_trigger(id, true, Some(occupant(rt, who)));
            }
            !ready
        });
        n + rt.tick_triggers(dt)
    }

    /// See [`Runtime::take_player_talk`].
    pub fn take_player_talk(&mut self) -> Option<GlobalFormId> {
        self.runtime.as_mut()?.take_player_talk()
    }

    /// A load door a script activated for the player.
    pub fn take_player_teleport(&mut self) -> Option<Teleport> {
        self.runtime.as_mut()?.take_player_teleport()
    }

    /// Shown references with a door link: id, base, model to world.
    pub fn shown_doors(&self) -> impl Iterator<Item = (GlobalFormId, GlobalFormId, Mat4)> + '_ {
        self.table.doors.iter().filter_map(|&id| {
            let e = self.table.entries.get(&id)?;
            Some((id, e.base?, e.moved.or(e.shown)?))
        })
    }

    /// The player walked into the automatic door `door`
    /// ([`crate::auto_doors`]): as an activation of it by the player.
    pub fn walk_into(&mut self, door: GlobalFormId) -> Option<DefaultAction> {
        let rt = self.runtime.as_mut()?;
        let player = rt.player();
        rt.break_invisibility(player);
        let action = rt.activate(door, Some(player)).action;
        self.stats.activations += 1;
        Some(action)
    }

    /// Shown references with a door link: id, where the door stands, link.
    pub fn load_doors(&self) -> Vec<(GlobalFormId, Vec3, DoorLink)> {
        let mut v: Vec<_> = self
            .table
            .doors
            .iter()
            .filter_map(|&id| {
                let e = self.table.entries.get(&id)?;
                Some((id, e.shown?.w_axis.truncate(), e.teleport?))
            })
            .collect();
        v.sort_unstable_by_key(|d| d.0);
        v
    }

    /// The base object of a loaded reference with a model.
    pub fn base_of(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        self.table.entries.get(&id)?.base
    }

    /// The door link of a loaded reference.
    pub fn door_link(&self, id: GlobalFormId) -> Option<DoorLink> {
        self.table.entries.get(&id)?.teleport
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::RecordingScene;

    fn id(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    fn at(x: f32) -> Transform {
        Transform {
            position: [x, 0.0, 0.0],
            ..Transform::default()
        }
    }

    fn drawn(n: u32, model: &str, x: f32) -> CellRef {
        CellRef {
            id: id(n),
            draw: Some(Draw {
                alternate: None,
                water: None,
                actor: None,
                model: model.to_owned(),
                transform: at(x),
                emittance: None,
                still: false,
            }),
            light: None,
            enable_parent: None,
            initially_disabled: false,
            pick: PickRole::Activate,
            base: None,
            teleport: None,
            door: false,
            activator: false,
            bench: false,
            object: None,
            level: None,
        }
    }

    fn input() -> FrameInput {
        FrameInput {
            dt: Duration::from_millis(16),
            clock: SkyClock::new(8.0, 20.0),
            player: Vec3::ZERO,
            yaw: 0.0,
        }
    }

    /// A script's hour is set in the day it is: the days passed do not go
    /// back, on the first day either, and a save of it loads at that hour.
    #[test]
    fn a_set_hour_keeps_the_day() {
        use sky_papyrus::MemorySource;
        let world = sky_world::testutil::doors_world().expect("world");
        let rt = || {
            Runtime::new(
                world.clone(),
                MemorySource::default(),
                crate::boot::GameLog::new(None).expect("log"),
            )
        };
        for (day, at, to) in [(5.0, 10.0, 23.0), (5.0, 3.0, 17.0), (0.0, 8.0, 22.0)] {
            let mut host = ScriptHost::new(HostConfig::default());
            let mut scene = RecordingScene::default();
            host.set_runtime(rt());
            host.frame(&mut scene, &input());
            host.load_runtime(rt(), Some((day * 24.0 + at) / 24.0), true);
            host.set_clock_hour(to);
            let days = host.game_days().expect("days");
            let want = (day * 24.0 + f64::from(to)) / 24.0;
            assert!((days - want).abs() < 1e-6, "{day} {at} {to}: {days}");

            // Saved (the days passed) and loaded: the same hour.
            let mut loaded = ScriptHost::new(HostConfig::default());
            loaded.set_runtime(rt());
            loaded.frame(&mut scene, &input());
            loaded.load_runtime(rt(), Some(days), true);
            let hour = (loaded.game_days().expect("days") * 24.0).rem_euclid(24.0);
            assert!((hour - f64::from(to)).abs() < 1e-4, "{hour} {to}");
        }
    }

    /// F9 while the scripts still start: the first frame after it must
    /// not add its hour to the days passed (#696, entry 15).
    #[test]
    fn a_load_before_the_first_frame_keeps_the_date() {
        use sky_papyrus::MemorySource;
        let world = sky_world::testutil::doors_world().expect("world");
        let log = crate::boot::GameLog::new(None).expect("log");
        let rt = Runtime::new(world, MemorySource::default(), log);
        let mut host = ScriptHost::new(HostConfig::default());
        host.load_runtime(rt, Some(2.5), true);
        host.frame(&mut RecordingScene::default(), &input());
        let days = host.game_days().expect("days");
        assert!((days - 2.5).abs() < 1e-6, "{days}");
    }

    /// A load forgets who had left their cell, and drops what was
    /// visiting it in the game left behind.
    #[test]
    fn a_load_brings_back_who_was_away_and_drops_visitors() {
        use sky_papyrus::MemorySource;
        let world = sky_world::testutil::doors_world().expect("world");
        let rt = || {
            Runtime::new(
                world.clone(),
                MemorySource::default(),
                crate::boot::GameLog::new(None).expect("log"),
            )
        };
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        let frames = |host: &mut ScriptHost, scene: &mut RecordingScene| {
            for _ in 0..20 {
                host.frame(scene, &input());
            }
        };
        host.set_runtime(rt());
        host.cell_loaded(CellKey::Interior, vec![drawn(1, "meshes/a.nif", 1.0)]);
        frames(&mut host, &mut scene);
        host.set_away(id(1), true);
        assert!(host.visit(CellKey::Interior, drawn(9, "meshes/dropped.nif", 5.0)));
        frames(&mut host, &mut scene);
        host.load_runtime(rt(), None, true);
        frames(&mut host, &mut scene);
        assert!(host.is_shown(id(1)) && !host.is_shown(id(9)));
        assert!(!host.is_listed(id(9)));
    }

    /// An item dropped before the save is still on the floor after it.
    #[test]
    fn a_load_keeps_the_dropped_items_the_save_has() {
        use sky_papyrus::MemorySource;
        use sky_world::testutil as fx;
        let world = fx::doors_world().expect("world");
        let mut old = Runtime::new(
            world.clone(),
            MemorySource::default(),
            crate::boot::GameLog::new(None).expect("log"),
        );
        let base = fx::gid(fx::BOTTLE_BASE);
        let player = old.player();
        let made = old.place_at(base, player, 1).expect("placed");
        let snap = old.snapshot();
        let later = old.place_at(base, player, 1).expect("placed");
        let mut new = Runtime::new(
            world.clone(),
            MemorySource::default(),
            crate::boot::GameLog::new(None).expect("log"),
        );
        new.restore(&snap);
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        host.set_runtime(old);
        host.cell_loaded(CellKey::Interior, Vec::new());
        for r in [made, later] {
            let mut item = drawn(0, "meshes/item.nif", 0.0);
            item.id = r;
            item.base = Some(base);
            assert!(host.visit(CellKey::Interior, item));
        }
        host.load_runtime(new, None, true);
        for _ in 0..20 {
            host.frame(&mut scene, &input());
        }
        assert!(host.is_shown(made) && !host.is_shown(later));
    }

    #[test]
    fn an_item_picked_up_and_dropped_after_the_save_is_back_in_its_place() {
        use sky_papyrus::MemorySource;
        use sky_world::testutil as fx;
        let world = fx::doors_world().expect("world");
        let new_rt = || {
            Runtime::new(
                world.clone(),
                MemorySource::default(),
                crate::boot::GameLog::new(None).expect("log"),
            )
        };
        let mut old = new_rt();
        let (bottle, base) = (fx::gid(fx::INN_BOTTLE), fx::gid(fx::BOTTLE_BASE));
        assert_eq!(old.base_of(bottle), Some(base));
        let table = Vec3::from(old.placement(bottle).expect("placed").position);
        let snap = old.snapshot();
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        host.set_runtime(old);
        let listed = |at: Vec3| {
            let mut r = drawn(0, "meshes/bottle.nif", 0.0);
            r.id = bottle;
            r.base = Some(base);
            if let Some(d) = r.draw.as_mut() {
                d.transform.position = at.to_array();
            }
            r
        };
        host.cell_loaded_in(
            CellKey::Interior,
            Some(fx::gid(fx::INN)),
            vec![listed(table)],
        );
        for _ in 0..20 {
            host.frame(&mut scene, &input());
        }
        assert!(host.is_shown(bottle));
        let rt = host.runtime_mut().expect("rt");
        let me = rt.player();
        rt.set_player_placement([300.0, 0.0, 0.0], [0.0; 3]);
        assert!(rt.pick_up(bottle, me).is_some());
        assert_eq!(rt.drop_item(me, base, 1), Some(bottle), "the very same");
        let p = Vec3::from(rt.placement(bottle).expect("p").position);
        assert_ne!(p, table);
        assert!(host.visit(CellKey::Interior, listed(p)));
        for _ in 0..20 {
            host.frame(&mut scene, &input());
        }
        assert!(host.is_shown(bottle));
        let mut new = new_rt();
        new.restore(&snap);
        host.load_runtime(new, None, true);
        for _ in 0..20 {
            host.frame(&mut scene, &input());
        }
        assert!(host.is_shown(bottle), "back on the table");
        let at = host.shown_transform(bottle).expect("m").w_axis.truncate();
        assert_eq!(at, table);
    }

    /// With actors held back for the AI, one that was away waits for it
    /// too: it may be away in the loaded game as well.
    #[test]
    fn a_load_holds_back_who_was_away_until_the_ai_places_them() {
        use sky_papyrus::MemorySource;
        let world = sky_world::testutil::doors_world().expect("world");
        let rt = || {
            Runtime::new(
                world.clone(),
                MemorySource::default(),
                crate::boot::GameLog::new(None).expect("log"),
            )
        };
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        host.set_runtime(rt());
        let mut actor = drawn(1, "meshes/actor.nif", 1.0);
        actor.draw.as_mut().expect("draw").model = crate::adapt::actor_key(id(1));
        host.cell_loaded(CellKey::Interior, vec![actor]);
        host.set_hold_actors(true);
        host.set_away(id(1), true);
        host.load_runtime(rt(), None, true);
        for _ in 0..5 {
            host.frame(&mut scene, &input());
        }
        assert!(!host.is_shown(id(1)));
        host.release(id(1));
        assert!(host.is_shown(id(1)));
    }

    /// With the cells' records named, a reference stays when the save has
    /// it in a shown one, and goes with that one from then on.
    #[test]
    fn a_load_keeps_what_the_save_has_in_a_shown_cell() {
        use sky_papyrus::MemorySource;
        use sky_world::testutil as fx;
        let world = fx::doors_world().expect("world");
        let new_rt = || {
            Runtime::new(
                world.clone(),
                MemorySource::default(),
                crate::boot::GameLog::new(None).expect("log"),
            )
        };
        let base = fx::gid(fx::BOTTLE_BASE);
        let (inn, town) = (fx::gid(fx::INN), fx::gid(fx::TOWN_CELL));
        let grid = CellKey::Grid(fx::TOWN_GRID);
        let mut old = new_rt();
        let player = old.player();
        let place = |rt: &mut Runtime, at: [f32; 3], cell| {
            let r = rt.place_at(base, player, 1).expect("placed");
            rt.set_reference_location(r, at, [0.0; 3], cell);
            r
        };
        let in_town = [5000.0, 9000.0, 0.0];
        let here = place(&mut old, [0.0; 3], inn);
        let there = place(&mut old, in_town, town);
        let elsewhere = place(&mut old, [0.0; 3], fx::gid(fx::CELLAR));
        let snap = old.snapshot();
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        host.set_runtime(old);
        host.cell_loaded_in(CellKey::Interior, Some(inn), Vec::new());
        host.cell_loaded_in(grid, Some(town), Vec::new());
        // All three are in the inn in the game left behind.
        for r in [here, there, elsewhere] {
            let mut item = drawn(0, "meshes/item.nif", 0.0);
            item.id = r;
            item.base = Some(base);
            assert!(host.visit(CellKey::Interior, item));
        }
        let mut new = new_rt();
        new.restore(&snap);
        host.load_runtime(new, None, true);
        for _ in 0..20 {
            host.frame(&mut scene, &input());
        }
        assert!(host.is_shown(here) && host.is_shown(there));
        assert!(!host.is_listed(elsewhere));
        host.cell_unloaded(CellKey::Interior);
        assert!(host.is_listed(there) && !host.is_listed(here));
    }

    /// A cell's own item dropped in the next one shows there also when its
    /// own cell loads first, and when a save is loaded that has it there.
    #[test]
    fn an_item_dropped_in_the_next_cell_shows_there_when_its_own_loads_first() {
        use sky_world::testutil as fx;
        let world = fx::doors_world().expect("world");
        let log = || crate::boot::GameLog::new(None).expect("log");
        let new_rt = || Runtime::new(world.clone(), sky_papyrus::MemorySource::default(), log());
        let (bottle, base) = (fx::gid(fx::INN_BOTTLE), fx::gid(fx::BOTTLE_BASE));
        let (town, next) = (fx::gid(fx::TOWN_CELL), fx::gid(fx::BROKEN_CELL));
        let mut rt = new_rt();
        let me = rt.player();
        assert!(rt.pick_up(bottle, me).is_some());
        assert_eq!(rt.drop_item(me, base, 1), Some(bottle));
        rt.set_reference_location(bottle, [5000.0, 9000.0, 0.0], [0.0; 3], town);
        let mut saved = new_rt();
        saved.restore(&rt.snapshot());
        // Walked up to; then loaded from a game that has it at home.
        for (first, load) in [(rt, None), (new_rt(), Some(saved))] {
            let mut host = ScriptHost::new(HostConfig::default());
            let mut scene = RecordingScene::default();
            host.set_runtime(first);
            let mut own = drawn(0, "meshes/bottle.nif", 9000.0);
            (own.id, own.base) = (bottle, Some(base));
            host.cell_loaded_in(CellKey::Grid(fx::BROKEN_GRID), Some(next), vec![own]);
            host.frame(&mut scene, &input());
            assert_eq!(host.is_shown(bottle), load.is_some(), "home alone");
            host.cell_loaded_in(CellKey::Grid(fx::TOWN_GRID), Some(town), Vec::new());
            if let Some(saved) = load {
                host.load_runtime(saved, None, true);
            }
            for _ in 0..20 {
                host.frame(&mut scene, &input());
            }
            assert!(host.is_shown(bottle));
            assert_eq!(scene.instances.len(), 1);
            host.cell_unloaded(CellKey::Grid(fx::TOWN_GRID));
            assert!(!host.is_listed(bottle), "it goes with the cell it lies in");
        }
    }

    #[test]
    fn percentiles_use_nearest_rank() {
        let v: Vec<Duration> = (1..=100).map(Duration::from_millis).collect();
        assert_eq!(percentile(&v, 50.0), Duration::from_millis(50));
        assert_eq!(percentile(&v, 99.0), Duration::from_millis(99));
        assert_eq!(percentile(&v, 100.0), Duration::from_millis(100));
        assert_eq!(percentile(&[], 50.0), Duration::ZERO);
        assert_eq!(percentile(&v[..1], 99.0), Duration::from_millis(1));
    }

    #[test]
    fn before_the_runtime_arrives_cells_show_by_their_static_flag() {
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        let mut off = drawn(2, "meshes/b.nif", 20.0);
        off.initially_disabled = true;
        host.cell_loaded(CellKey::Interior, vec![drawn(1, "meshes/a.nif", 10.0), off]);
        // Nothing reaches the scene until the frame.
        assert!(scene.instances.is_empty());
        let r = host.frame(&mut scene, &input());
        assert_eq!(scene.instances.len(), 1);
        assert_eq!(scene.instances[0].model, "meshes/a.nif");
        assert!(host.is_shown(id(1)) && !host.is_shown(id(2)));
        assert_eq!((r.ops, r.refs_processed, r.jobs_pending), (0, 0, 0));
        assert!(!host.is_running());
        assert_eq!(host.reference_count(), 2);
    }

    #[test]
    fn unloading_removes_exactly_the_cells_instances() {
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        // Two cells, identical stacked duplicates of one model.
        host.cell_loaded(CellKey::Grid((0, 0)), vec![drawn(1, "meshes/a.nif", 10.0)]);
        host.cell_loaded(CellKey::Grid((1, 0)), vec![drawn(2, "meshes/a.nif", 10.0)]);
        host.frame(&mut scene, &input());
        assert_eq!(scene.count("meshes/a.nif"), 2);
        host.cell_unloaded(CellKey::Grid((0, 0)));
        host.frame(&mut scene, &input());
        assert_eq!(scene.count("meshes/a.nif"), 1);
        assert!(!host.is_shown(id(1)) && host.is_shown(id(2)));
        assert_eq!(host.reference_count(), 1);
    }

    #[test]
    fn a_cell_loaded_and_unloaded_within_a_frame_never_reaches_the_scene() {
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        host.cell_loaded(CellKey::Interior, vec![drawn(1, "meshes/a.nif", 1.0)]);
        host.cell_unloaded(CellKey::Interior);
        host.frame(&mut scene, &input());
        assert_eq!((scene.added, scene.removed), (0, 0));
    }

    #[test]
    fn lights_follow_their_reference_and_are_reported_when_they_change() {
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        let mut torch = drawn(1, "meshes/torch.nif", 5.0);
        torch.light = Some(PointLight {
            position: Vec3::new(5.0, 0.0, 50.0),
            color: Vec3::ONE,
            radius: 300.0,
            falloff: 1.0,
            flicker: None,
            emittance: None,
        });
        let mut dark = torch.clone();
        dark.id = id(2);
        dark.initially_disabled = true;
        host.cell_loaded(CellKey::Interior, vec![torch, dark]);
        host.frame(&mut scene, &input());
        let lights = host.take_lights().expect("changed");
        assert_eq!(lights.len(), 1);
        assert_eq!(lights[0].position, Vec3::new(5.0, 0.0, 50.0));
        assert!(host.take_lights().is_none(), "reported once");
        host.cell_unloaded(CellKey::Interior);
        assert_eq!(host.take_lights().expect("changed").len(), 0);
    }

    #[test]
    fn reloading_a_cell_replaces_its_instances() {
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        host.cell_loaded(CellKey::Interior, vec![drawn(1, "meshes/a.nif", 1.0)]);
        host.frame(&mut scene, &input());
        host.cell_loaded(CellKey::Interior, vec![drawn(1, "meshes/a.nif", 2.0)]);
        host.frame(&mut scene, &input());
        assert_eq!(scene.instances.len(), 1);
        assert_eq!(scene.instances[0].transform.w_axis.x, 2.0);
    }

    #[test]
    fn a_reference_away_from_its_cell_stays_hidden_until_it_returns() {
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        host.cell_loaded(CellKey::Interior, vec![drawn(1, "meshes/a.nif", 1.0)]);
        host.frame(&mut scene, &input());
        host.set_away(id(1), true);
        host.frame(&mut scene, &input());
        assert!(!host.is_shown(id(1)));
        assert_eq!(scene.count("meshes/a.nif"), 0);
        // Still away when its cell loads again; away before it ever
        // loaded never reaches the scene.
        host.cell_loaded(CellKey::Interior, vec![drawn(1, "meshes/a.nif", 1.0)]);
        host.set_away(id(2), true);
        host.cell_loaded(CellKey::Grid((0, 0)), vec![drawn(2, "meshes/b.nif", 1.0)]);
        host.frame(&mut scene, &input());
        assert!(!host.is_shown(id(1)) && !host.is_shown(id(2)));
        assert_eq!(scene.count("meshes/a.nif") + scene.count("meshes/b.nif"), 0);
        host.set_away(id(1), false);
        host.frame(&mut scene, &input());
        assert!(host.is_shown(id(1)));
        assert_eq!(scene.count("meshes/a.nif"), 1);
    }

    #[test]
    fn a_visitor_is_listed_under_its_enable_parent_until_it_goes() {
        let mut host = ScriptHost::new(HostConfig::default());
        host.cell_loaded(CellKey::Grid((0, 0)), vec![]);
        let mut r = drawn(1, "meshes/v.nif", 1.0);
        r.enable_parent = Some(id(9));
        assert!(host.visit(CellKey::Grid((0, 0)), r.clone()));
        assert!(host.visit(CellKey::Grid((0, 0)), r.clone()));
        assert_eq!(host.table.children[&id(9)], [id(1)]);
        host.leave(id(1));
        assert!(host.table.children[&id(9)].is_empty());
        assert!(host.visit(CellKey::Grid((0, 0)), r));
        host.cell_unloaded(CellKey::Grid((0, 0)));
        assert!(!host.table.children.contains_key(&id(9)));
    }

    #[test]
    fn a_visitor_shows_in_the_cell_it_visits_until_it_leaves_or_the_cell_unloads() {
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        // Not loaded: nowhere to show it.
        assert!(!host.visit(CellKey::Grid((0, 0)), drawn(1, "meshes/v.nif", 50.0)));
        host.cell_loaded(CellKey::Grid((0, 0)), vec![drawn(2, "meshes/a.nif", 1.0)]);
        host.set_away(id(1), true);
        assert!(host.visit(CellKey::Grid((0, 0)), drawn(1, "meshes/v.nif", 50.0)));
        host.frame(&mut scene, &input());
        assert!(
            host.is_shown(id(1)),
            "away from home, shown where it visits"
        );
        assert_eq!(host.shown_transform(id(1)).map(|m| m.w_axis.x), Some(50.0));
        // Its home cell loading does not take it back.
        host.cell_loaded(CellKey::Grid((1, 0)), vec![drawn(1, "meshes/v.nif", 9.0)]);
        host.frame(&mut scene, &input());
        assert_eq!(scene.count("meshes/v.nif"), 1);
        assert_eq!(host.shown_transform(id(1)).map(|m| m.w_axis.x), Some(50.0));
        host.leave(id(1));
        host.frame(&mut scene, &input());
        assert!(!host.is_shown(id(1)));
        assert_eq!(scene.count("meshes/v.nif"), 0);
        // Visiting again, then the cell unloads with it.
        assert!(host.visit(CellKey::Grid((0, 0)), drawn(1, "meshes/v.nif", 60.0)));
        host.frame(&mut scene, &input());
        assert_eq!(scene.count("meshes/v.nif"), 1);
        host.cell_unloaded(CellKey::Grid((0, 0)));
        host.frame(&mut scene, &input());
        assert_eq!(scene.count("meshes/v.nif"), 0);
        assert!(!host.is_shown(id(1)));
    }

    #[test]
    fn held_actors_show_once_released() {
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        host.set_hold_actors(true);
        let actor = |n: u32, x: f32| {
            let mut r = drawn(n, "", x);
            if let Some(d) = r.draw.as_mut() {
                d.model = crate::adapt::actor_key(id(n));
            }
            r
        };
        host.cell_loaded(
            CellKey::Interior,
            vec![drawn(1, "meshes/a.nif", 1.0), actor(2, 2.0), actor(3, 3.0)],
        );
        host.frame(&mut scene, &input());
        assert!(host.is_shown(id(1)), "not an actor");
        assert!(!host.is_shown(id(2)) && host.is_held(id(2)));
        host.release(id(2));
        host.frame(&mut scene, &input());
        assert!(host.is_shown(id(2)));
        assert!(!host.is_shown(id(3)));
        host.release_cell(CellKey::Interior);
        assert!(host.is_shown(id(3)) && !host.is_held(id(3)));
        // Not held once the AI no longer asks.
        host.cell_unloaded(CellKey::Interior);
        host.set_hold_actors(false);
        host.cell_loaded(CellKey::Interior, vec![actor(2, 2.0)]);
        assert!(host.is_shown(id(2)));
    }

    /// The doors version changes when a shown load door goes, with its
    /// cell too (the AI rebuilds its ways out on it).
    #[test]
    fn the_doors_version_changes_when_a_load_door_cell_unloads() {
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene::default();
        let mut door = drawn(1, "meshes/door.nif", 1.0);
        door.teleport = Some(sky_world::DoorLink {
            door: id(9),
            position: [0.0; 3],
            rotation: [0.0; 3],
        });
        host.cell_loaded(CellKey::Grid((0, 0)), vec![door]);
        host.frame(&mut scene, &input());
        let shown = host.doors_version();
        assert_eq!(host.load_doors().len(), 1);
        host.cell_unloaded(CellKey::Grid((0, 0)));
        assert!(host.load_doors().is_empty());
        assert_ne!(host.doors_version(), shown);
    }

    #[test]
    fn nothing_activates_before_the_runtime_runs() {
        let mut host = ScriptHost::new(HostConfig::default());
        let mut scene = RecordingScene {
            bounds: Some(sky_render::Aabb {
                min: Vec3::splat(-5.0),
                max: Vec3::splat(5.0),
            }),
            ..RecordingScene::default()
        };
        host.cell_loaded(CellKey::Interior, vec![drawn(1, "meshes/a.nif", 100.0)]);
        host.frame(&mut scene, &input());
        // The box is there to be picked, but scripts are not running.
        assert_eq!(
            host.pick(Vec3::ZERO, Vec3::X, &scene).map(|p| p.0),
            Some(id(1))
        );
        assert!(host.activate(Vec3::ZERO, Vec3::X, &scene).is_none());
    }

    fn body(n: u32, x: f32) -> CellRef {
        let mut r = drawn(n, &format!("actors/{n}"), x);
        r.draw.as_mut().unwrap().actor = Some(Arc::new(ActorRecipe::default()));
        r
    }

    /// Any order of showing, hiding, drawing anew, dying, moving, unloading
    /// and loading between two frames leaves the scene with one body for
    /// each shown actor, drawn as asked last, and none for the others.
    #[test]
    fn any_order_of_redraws_and_hides_leaves_one_body_for_each_shown_actor() {
        const ACTORS: u32 = 3;
        for seed in 1..=2000u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut roll = |n: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % n
            };
            let cell = CellKey::Interior;
            let all = || (1..=ACTORS).map(|n| body(n, n as f32)).collect::<Vec<_>>();
            let mut host = ScriptHost::new(HostConfig::default());
            let mut scene = RecordingScene::default();
            host.cell_loaded(cell, all());
            let mut trace = Vec::new();
            for _ in 0..40 {
                let (op, n) = (roll(9), 1 + roll(u64::from(ACTORS)) as u32);
                trace.push((op, n));
                match op {
                    0 => host.set_away(id(n), true),
                    1 => host.set_away(id(n), false),
                    2 => {
                        let look = ActorRecipe {
                            weight: roll(4) as f32,
                            ..ActorRecipe::default()
                        };
                        host.table.set_look(id(n), &Arc::new(look));
                        host.table.apply(id(n), true, None);
                    }
                    3 => {
                        host.table.set_dead(id(n), roll(2) == 0);
                        host.table.apply(id(n), true, None);
                    }
                    4 => {
                        host.table.set_decapitated(id(n), roll(2) == 0);
                        host.table.apply(id(n), true, None);
                    }
                    5 => {
                        let x = n as f32 + roll(3) as f32 * 10.0;
                        let at = Placement {
                            position: [x, 0.0, 0.0],
                            angle: [0.0; 3],
                        };
                        host.table.apply(id(n), true, Some(at));
                    }
                    6 => host.cell_unloaded(cell),
                    7 => host.cell_loaded(cell, all()),
                    _ => host.table.flush(&mut scene),
                }
                if op != 8 && roll(4) != 0 {
                    continue;
                }
                host.table.flush(&mut scene);
                for n in 1..=ACTORS {
                    let model = format!("actors/{n}");
                    let bodies: Vec<_> = scene
                        .instances
                        .iter()
                        .filter(|i| i.model == model)
                        .collect();
                    let entry = host.table.entries.get(&id(n));
                    let shown = entry.and_then(|e| e.shown);
                    assert_eq!(
                        bodies.len(),
                        usize::from(shown.is_some()),
                        "seed {seed} actor {n}: {trace:?}"
                    );
                    assert_eq!(
                        shown.is_some(),
                        entry.is_some() && !host.is_away(id(n)),
                        "seed {seed} actor {n}: {trace:?}"
                    );
                    if let Some(b) = bodies.first() {
                        assert_eq!(Some(b.transform), shown, "seed {seed}: {trace:?}");
                        assert_eq!(b.actor, host.table.look(id(n)), "seed {seed}: {trace:?}");
                    }
                }
            }
        }
    }
}
