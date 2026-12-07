//! Glue between the load order, the script runtime, the AI ([`sky_ai`])
//! and the renderer: packages and navmeshes read from records, the AI's
//! questions answered by the runtime (or the records, before scripts
//! run), package events sent to scripts, and moving actors handed to the
//! scene with their walk/run/idle blend.
//!
//! [`CellAi::read`] does the record work for one cell (its navmeshes and
//! the specs of its actors) and is `Send`, so it runs on the cell loader's
//! worker; [`AiDriver::add_cell`] only hands the result to the AI.
//!
//! TODO(unverified): without a script runtime a package with conditions
//! never runs (the conditions cannot be evaluated), so actors fall back to
//! their unconditional packages until scripts are up.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use sky_ai::package::TreeBranch;
use sky_ai::{
    ActorSpec, Ai, AiConfig, AiEvent, AiHost, ClipBlend, Frame, GameTime, Location, NavMeshData,
    NavWorld, Package, ProcedureKind, TickStats,
};
use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_physics::{CollisionWorld, PlayerConfig};
use sky_records::package::PackageSchedule;
use sky_records::{FormRef, Navm, Pack, RecordView};
use sky_render::{ActorRecipe, LocomotionPose};
use sky_runtime::Runtime;
use sky_world::{ActorInstance, CellSpace, Transform, World};

use crate::adapt::{actor_key, actor_recipe, is_visible, model_matrix};
use crate::travel::SpaceKey;

/// Longest `PKCU` template chain followed.
const MAX_TEMPLATE_DEPTH: usize = 4;

/// A schedule that allows any time (packages without `PSDT`).
const ANY_TIME: PackageSchedule = PackageSchedule {
    month: -1,
    day_of_week: -1,
    date: 0,
    hour: -1,
    minute: -1,
    unused: [0; 3],
    duration: 0,
};

/// A `PKC2` index that names no data input.
const NO_INPUT: u8 = 255;

/// One value of a `PACK`: the data input it fills, resolved.
#[derive(Debug, Clone, Copy)]
struct RawValue {
    index: Option<u8>,
    location: Option<sky_ai::PackageLocation>,
    target: Option<sky_ai::Target>,
}

/// What one `PACK` record contributes, owned.
struct RawPackage {
    edid: String,
    flags: u32,
    preferred_speed: u8,
    schedule: Option<PackageSchedule>,
    conditions: Vec<Cond>,
    template: Option<GlobalFormId>,
    values: Vec<RawValue>,
    /// The tree's procedures with the data inputs (`PKC2`) each reads.
    procedures: Vec<(String, Vec<u8>)>,
    /// Which procedures only time another ([`sky_ai::package::timers`]).
    timers: Vec<bool>,
}

fn read_raw(world: &World<'_>, id: GlobalFormId) -> Option<RawPackage> {
    world
        .with_record(id, |info, body| {
            if &info.signature.0 != b"PACK" {
                return None;
            }
            let p = Pack::decode(body, false).ok()?;
            let order = world.load_order();
            let resolve_ref = |r: FormRef| -> Option<GlobalFormId> {
                if r.is_null() {
                    None
                } else {
                    order.resolve(info.plugin, r.raw()).ok()
                }
            };
            let resolve = |raw: u32| resolve_ref(FormRef(raw));
            let values = p
                .inputs
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let (location, target) =
                        Package::inputs_of(std::iter::once(&v.value), &resolve);
                    RawValue {
                        index: p.input_indexes.get(i).copied(),
                        location,
                        target,
                    }
                })
                .collect();
            let g = p.general;
            let tree: Vec<TreeBranch<'_>> = p
                .branches
                .iter()
                .map(|b| match b.procedure.as_deref() {
                    Some(name) => TreeBranch::Procedure(name),
                    None => TreeBranch::Composite {
                        kind: &b.kind,
                        children: b.root.map_or(0, |r| r.0),
                    },
                })
                .collect();
            Some(RawPackage {
                timers: sky_ai::package::timers(&tree),
                edid: p.edid.to_string(),
                flags: g.map_or(0, |g| g.flags),
                preferred_speed: g.map_or(0, |g| g.preferred_speed),
                schedule: p.schedule,
                conditions: p
                    .conditions
                    .iter()
                    .map(|c| Cond::resolve(c, resolve_ref))
                    .collect(),
                template: p.template.and_then(|t| resolve_ref(t.template)),
                values,
                procedures: p
                    .branches
                    .iter()
                    .filter_map(|b| Some((b.procedure.as_deref()?.to_owned(), b.inputs.clone())))
                    .collect(),
            })
        })?
        .ok()
        .flatten()
}

/// The location and target the main procedure reads (see
/// [`sky_ai::package`]): its data inputs looked up in `values` (later
/// values override earlier ones), else the first location and target
/// values of the instance, then of the templates (`chain`, instance
/// first).
fn place_and_target(
    main: Option<&str>,
    reads: &[u8],
    chain: &[&[RawValue]],
) -> (Option<sky_ai::PackageLocation>, Option<sky_ai::Target>) {
    let by_index = |index: u8| {
        chain
            .iter()
            .find_map(|values| values.iter().rev().find(|v| v.index == Some(index)))
    };
    let read: Vec<RawValue> = reads
        .iter()
        .filter(|&&i| i != NO_INPUT)
        .filter_map(|&i| by_index(i).copied())
        .collect();
    let location = read.iter().find_map(|v| v.location);
    let target = read.iter().find_map(|v| v.target);
    if location.is_some() || target.is_some() {
        let at_target = main.is_some_and(sky_ai::package::target_is_place);
        return (
            location.or_else(|| target.filter(|_| at_target).and_then(Package::location_at)),
            target,
        );
    }
    let first = |f: &dyn Fn(&RawValue) -> bool| {
        chain
            .iter()
            .find_map(|values| values.iter().find(|v| f(v)).copied())
    };
    (
        first(&|v| v.location.is_some()).and_then(|v| v.location),
        first(&|v| v.target.is_some()).and_then(|v| v.target),
    )
}

/// The package `id` ready to run: its schedule, conditions and inputs,
/// the procedure from its template chain (see [`sky_ai::package`]). None
/// when `id` is not a readable `PACK`.
pub fn load_package(world: &World<'_>, id: GlobalFormId) -> Option<Package> {
    let own = read_raw(world, id)?;
    let mut chain = vec![own.values.clone()];
    let mut procedures = own.procedures.clone();
    let mut timers = own.timers.clone();
    let mut next = own.template;
    for _ in 0..MAX_TEMPLATE_DEPTH {
        let Some(t) = next.filter(|&t| t != id) else {
            break;
        };
        let Some(raw) = read_raw(world, t) else {
            break;
        };
        chain.push(raw.values);
        if procedures.is_empty() {
            procedures = raw.procedures;
            timers = raw.timers;
        }
        next = raw.template;
    }
    let names: Vec<&str> = procedures.iter().map(|(n, _)| n.as_str()).collect();
    let main = sky_ai::package::main_procedure(&names, &timers);
    let main_name = main.and_then(|i| names.get(i)).copied();
    let reads = main
        .and_then(|i| procedures.get(i))
        .map_or(&[][..], |(_, r)| r.as_slice());
    let chain_refs: Vec<&[RawValue]> = chain.iter().map(Vec::as_slice).collect();
    let (location, target) = place_and_target(main_name, reads, &chain_refs);
    Some(Package {
        id,
        edid: own.edid,
        procedure: main_name.map_or(ProcedureKind::Other(String::new()), ProcedureKind::named),
        schedule: own.schedule.unwrap_or(ANY_TIME),
        conditions: own.conditions,
        location,
        target,
        gait: Package::gait_of(own.flags, own.preferred_speed),
    })
}

/// The packages of an actor placed as `reference` of base `base`, in
/// `PKID` order (unreadable ones left out).
pub fn actor_packages(
    world: &World<'_>,
    base: GlobalFormId,
    reference: GlobalFormId,
) -> Vec<Package> {
    world
        .actor_packages(base, reference)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| load_package(world, p))
        .collect()
}

/// The geometry of the `NAVM` `id`.
pub fn load_navmesh(world: &World<'_>, id: GlobalFormId) -> Option<NavMeshData> {
    world
        .with_record(id, |info, body| {
            let n = Navm::decode(body, false).ok()?;
            let g = n.geometry.as_ref()?;
            let order = world.load_order();
            // A mesh with non-finite vertices is not loaded.
            NavMeshData::from_geometry(id, g, |r: FormRef| {
                if r.is_null() {
                    None
                } else {
                    order.resolve(info.plugin, r.raw()).ok()
                }
            })
            .ok()
        })?
        .ok()
        .flatten()
}

/// Navmeshes of `cell`.
pub fn cell_navmeshes(world: &World<'_>, cell: GlobalFormId) -> Vec<Arc<NavMeshData>> {
    world
        .cell_navmeshes(cell)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| load_navmesh(world, id).map(Arc::new))
        .collect()
}

/// AI heading (radians counter-clockwise from +x) of a stored rotation
/// (heading clockwise from +y).
pub fn yaw_of(rotation: [f32; 3]) -> f32 {
    std::f32::consts::FRAC_PI_2 - rotation[2]
}

/// The draw transform of an actor at `feet` facing `yaw`, scaled.
pub fn actor_matrix(feet: Vec3, yaw: f32, scale: f32) -> Mat4 {
    model_matrix(&Transform {
        position: feet.to_array(),
        rotation: [0.0, 0.0, std::f32::consts::FRAC_PI_2 - yaw],
        scale,
    })
}

/// The renderer's pose for a clip blend.
pub fn locomotion_pose(c: &ClipBlend) -> LocomotionPose {
    LocomotionPose {
        idle_time: c.idle_time,
        walk_time: c.walk_time,
        run_time: c.run_time,
        weights: c.weights,
    }
}

/// The space a cell is in: itself for an interior, its worldspace for
/// an exterior cell (grid or persistent). None for a form that is not a
/// cell.
pub fn space_of_cell(world: &World<'_>, cell: GlobalFormId) -> Option<SpaceKey> {
    Some(match world.cell_space(cell)? {
        CellSpace::Interior => SpaceKey::Interior(cell),
        CellSpace::Exterior { world, .. } => SpaceKey::Exterior(world),
    })
}

/// The space a placed reference is in (its record's cell).
pub fn space_of_reference(world: &World<'_>, reference: GlobalFormId) -> Option<SpaceKey> {
    space_of_cell(world, world.reference_cell(reference)?)
}

/// Where a package sends its actor, read from the records: the space,
/// the point and the cell holding it (for an "in cell" location, or a
/// reference's cell; a persistent exterior reference's is the
/// worldspace's persistent cell).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub space: SpaceKey,
    pub at: Vec3,
    pub cell: Option<GlobalFormId>,
    /// The package location's radius.
    pub radius: f32,
}

/// Where a load door leads, for an actor heading out of its space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WayOut {
    /// Where the door stands.
    pub door: Vec3,
    /// The space it leads to.
    pub to: SpaceKey,
    /// Where it lets out there.
    pub arrival: Vec3,
}

/// The space the AI runs in and its load doors: what turns a package
/// place in another space into a walk to the door toward it
/// ([`AiHost::way_to`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ways {
    pub here: Option<SpaceKey>,
    pub doors: Vec<WayOut>,
    /// For an interior: the spaces it is reached through, nearest first
    /// (`live::ways_toward`). A door into one leads toward it.
    pub toward: HashMap<SpaceKey, Vec<SpaceKey>>,
}

impl Ways {
    /// Whether a door to `to` leads toward `space`: into it, or into a
    /// space it is reached through.
    pub fn leads_toward(&self, to: SpaceKey, space: SpaceKey) -> bool {
        to == space || self.toward.get(&space).is_some_and(|v| v.contains(&to))
    }

    /// The door toward `space` whose far side is nearest `toward` (any
    /// door to it without a point); with no door into it, a door into
    /// the nearest space it is reached through.
    pub fn door_to(&self, space: SpaceKey, toward: Option<Vec3>) -> Option<&WayOut> {
        let dist = |w: &&WayOut| toward.map_or(0.0, |t| w.arrival.distance_squared(t));
        let direct = self
            .doors
            .iter()
            .filter(|w| w.to == space)
            .min_by(|a, b| dist(a).total_cmp(&dist(b)));
        direct.or_else(|| {
            let via = self.toward.get(&space)?;
            self.doors
                .iter()
                .filter_map(|w| Some((via.iter().position(|s| *s == w.to)?, w)))
                .min_by_key(|(i, _)| *i)
                .map(|(_, w)| w)
        })
    }
}

/// One actor of a cell, read for the AI.
#[derive(Debug, Clone)]
pub struct CellActor {
    pub spec: ActorSpec,
    /// Draw scale.
    pub scale: f32,
    /// How it is drawn, for showing it in a cell its record is not in.
    pub recipe: Option<Arc<ActorRecipe>>,
    /// Where each of its packages sends it (None: where it stands).
    pub places: Vec<Option<Place>>,
    /// The space its record is in.
    pub home: Option<SpaceKey>,
}

impl CellActor {
    /// An actor with no recipe or places, in no space (tests).
    pub fn bare(spec: ActorSpec, scale: f32) -> CellActor {
        CellActor {
            places: vec![None; spec.packages.len()],
            spec,
            scale,
            recipe: None,
            home: None,
        }
    }
}

/// The record work for one cell's AI (see the module docs).
#[derive(Debug, Clone)]
pub struct CellAi {
    pub cell: GlobalFormId,
    pub navmeshes: Vec<Arc<NavMeshData>>,
    /// The cell's enabled actors.
    pub actors: Vec<CellActor>,
    /// For interiors its actors' packages send them to: the spaces each
    /// is reached through ([`Ways::toward`]). Filled by the caller (it
    /// reads other cells).
    pub toward: Vec<(SpaceKey, Vec<SpaceKey>)>,
}

impl CellAi {
    /// Reads `cell`'s navmeshes and its `actors` packages; `capsule` is the
    /// actors' controller at scale 1.
    pub fn read(
        world: &World<'_>,
        cell: GlobalFormId,
        actors: &[ActorInstance],
        capsule: PlayerConfig,
    ) -> CellAi {
        let mut refs = RefCache::default();
        let home = space_of_cell(world, cell);
        let actors = actors
            .iter()
            .filter(|a| is_visible(&a.flags))
            .map(|a| {
                let scale = a.transform.scale * a.appearance.height;
                let spec = ActorSpec {
                    reference: a.reference,
                    packages: actor_packages(world, a.base, a.reference),
                    feet: Vec3::from(a.transform.position),
                    yaw: yaw_of(a.transform.rotation),
                    editor_cell: Some(cell),
                    cell: Some(cell),
                    capsule: scaled_capsule(capsule, scale),
                };
                let places = spec
                    .packages
                    .iter()
                    .map(|p| place_of(world, &mut refs, &spec, p))
                    .collect();
                CellActor {
                    scale,
                    recipe: Some(Arc::new(actor_recipe(&a.appearance))),
                    places,
                    home,
                    spec,
                }
            })
            .collect();
        CellAi {
            cell,
            navmeshes: cell_navmeshes(world, cell),
            actors,
            toward: Vec::new(),
        }
    }

    /// Keeps the actors `keep` accepts (e.g. the ones scripts have
    /// enabled: `!Runtime::is_disabled`, which also follows enable
    /// parents).
    pub fn retain(&mut self, mut keep: impl FnMut(GlobalFormId) -> bool) {
        self.actors.retain(|a| keep(a.spec.reference));
    }
}

/// The controller of an actor drawn at `scale`.
pub fn scaled_capsule(capsule: PlayerConfig, scale: f32) -> PlayerConfig {
    PlayerConfig {
        height: capsule.height * scale,
        radius: capsule.radius * scale,
        ..capsule
    }
}

/// Where package `p` sends the actor `spec`, from the records (see
/// [`Place`]); None for "near self" and packages without a location.
/// TODO(unverified): an "in cell" location in a cell that is not the
/// editor cell is the arrival point of a load door into it (else its
/// first placed reference).
pub fn place_of(
    world: &World<'_>,
    refs: &mut RefCache,
    spec: &ActorSpec,
    p: &Package,
) -> Option<Place> {
    let radius = p.location?.radius;
    let at_reference = |refs: &mut RefCache, r: GlobalFormId| {
        let cell = world.reference_cell(r);
        Some(Place {
            space: space_of_cell(world, cell?)?,
            at: refs.get(world, r)?.position,
            cell,
            radius,
        })
    };
    let in_cell = |refs: &mut RefCache, c: GlobalFormId| {
        let at = if spec.editor_cell == Some(c) {
            spec.feet
        } else {
            entry_point(world, refs, c)?
        };
        Some(Place {
            space: space_of_cell(world, c)?,
            at,
            cell: Some(c),
            radius,
        })
    };
    match p.location?.place {
        Location::NearReference(r) => at_reference(refs, r),
        Location::NearLinkedReference(kw) => {
            let r = refs
                .get(world, spec.reference)?
                .linked
                .iter()
                .find(|(k, _)| *k == kw)
                .map(|(_, r)| *r)?;
            at_reference(refs, r)
        }
        Location::InCell(c) => in_cell(refs, c),
        Location::NearEditorLocation | Location::Other(_) => in_cell(refs, spec.editor_cell?),
        Location::NearSelf => None,
    }
}

/// Where an actor comes into `cell`: the arrival point of a load door
/// leading in, else the first placed reference's position.
fn entry_point(world: &World<'_>, refs: &mut RefCache, cell: GlobalFormId) -> Option<Vec3> {
    let ids = world.cell_refs(cell).ok()?;
    let mut first = None;
    for id in ids {
        let Some(p) = refs.get(world, id).cloned() else {
            continue;
        };
        first = first.or(Some(p.position));
        // A door here leads out; its partner's link lets out here.
        let back = p
            .teleport
            .and_then(|(partner, _)| refs.get(world, partner)?.teleport);
        if let Some((door, arrival)) = back
            && door == id
        {
            return Some(arrival);
        }
    }
    first
}

/// Positions, linked references and door links of placed references,
/// read from their records once (at most [`RefCache::LIMIT`] kept).
#[derive(Debug, Default)]
pub struct RefCache {
    refs: HashMap<GlobalFormId, Option<Placed>>,
}

#[derive(Debug, Clone)]
struct Placed {
    position: Vec3,
    linked: Vec<(Option<GlobalFormId>, GlobalFormId)>,
    /// `XTEL`: the linked door and where it lets out.
    teleport: Option<(GlobalFormId, Vec3)>,
}

impl RefCache {
    /// References kept: past it the cache starts over (the references
    /// packages name are few; a long session must not grow it forever).
    pub const LIMIT: usize = 4096;

    /// References cached.
    pub fn len(&self) -> usize {
        self.refs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.refs.is_empty()
    }

    /// Forgets every reference (they are read again when asked).
    pub fn clear(&mut self) {
        self.refs.clear();
    }

    /// Forgets one reference (read again when asked).
    pub fn forget(&mut self, id: GlobalFormId) {
        self.refs.remove(&id);
    }

    fn get(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<&Placed> {
        if self.refs.len() >= Self::LIMIT && !self.refs.contains_key(&id) {
            self.refs.clear();
        }
        self.refs
            .entry(id)
            .or_insert_with(|| read_placed(world, id))
            .as_ref()
    }
}

fn read_placed(world: &World<'_>, id: GlobalFormId) -> Option<Placed> {
    world
        .with_record(id, |info, body| {
            let p = match &info.signature.0 {
                b"REFR" => sky_records::Refr::decode(body, false).ok()?.0,
                b"ACHR" => sky_records::Achr::decode(body, false).ok()?.0,
                _ => return None,
            };
            let order = world.load_order();
            let resolve = |r: FormRef| order.resolve(info.plugin, r.raw()).ok();
            Some(Placed {
                teleport: p
                    .teleport
                    .and_then(|t| Some((resolve(t.destination)?, Vec3::from(t.position)))),
                position: Vec3::from(p.placement?.position),
                linked: p
                    .linked_refs
                    .iter()
                    .filter_map(|(k, r)| {
                        Some((k.filter(|k| !k.is_null()).and_then(resolve), resolve(*r)?))
                    })
                    .collect(),
            })
        })?
        .ok()
        .flatten()
}

/// The AI's questions answered by the runtime when there is one, else by
/// the records.
pub struct GameHost<'a, 'w> {
    pub world: &'a World<'w>,
    pub runtime: Option<&'a Runtime>,
    pub refs: &'a mut RefCache,
    /// The space the actors are in and its doors; None: every place is
    /// taken to be in the actors' space.
    pub ways: Option<&'a Ways>,
}

impl GameHost<'_, '_> {
    /// The door toward `space` when it is not the actors' space.
    fn way_out(&self, space: Option<SpaceKey>, toward: Option<Vec3>) -> Option<Option<Vec3>> {
        let ways = self.ways?;
        let space = space?;
        if ways.here == Some(space) {
            return None;
        }
        Some(ways.door_to(space, toward).map(|w| w.door))
    }
}

impl AiHost for GameHost<'_, '_> {
    fn conditions_pass(&mut self, actor: GlobalFormId, package: &Package) -> bool {
        if package.conditions.is_empty() {
            return true;
        }
        self.runtime
            .is_some_and(|rt| rt.conditions_pass(actor, &package.conditions))
    }

    fn position_of(&mut self, reference: GlobalFormId) -> Option<Vec3> {
        if let Some(p) = self.runtime.and_then(|rt| rt.position(reference)) {
            return Some(Vec3::from(p));
        }
        self.refs.get(self.world, reference).map(|p| p.position)
    }

    fn linked_reference(
        &mut self,
        actor: GlobalFormId,
        keyword: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        if let Some(rt) = self.runtime {
            return rt.linked_reference(actor, keyword);
        }
        self.refs
            .get(self.world, actor)?
            .linked
            .iter()
            .find(|(k, _)| *k == keyword)
            .map(|(_, r)| *r)
    }

    /// The reference, or the door toward it when it is in another space
    /// (None when no shown door leads there).
    fn way_to(&mut self, _actor: GlobalFormId, reference: GlobalFormId) -> Option<Vec3> {
        let at = self.position_of(reference);
        match self.way_out(space_of_reference(self.world, reference), at) {
            Some(door) => door,
            None => at,
        }
    }

    fn way_into(&mut self, _actor: GlobalFormId, cell: GlobalFormId) -> Option<Vec3> {
        self.way_out(space_of_cell(self.world, cell), None)
            .flatten()
    }
}

/// Sends package events to scripts: each actor's `End`/`Change` of the old
/// package and `Start` of the new one become one
/// [`Runtime::package_changed`]. Returns the handlers queued.
pub fn send_package_events(runtime: &mut Runtime, events: &[AiEvent]) -> usize {
    let mut ended: Vec<(GlobalFormId, GlobalFormId)> = Vec::new();
    let mut queued = 0;
    for e in events {
        match *e {
            AiEvent::End { actor, package } => ended.push((actor, package)),
            AiEvent::Change { .. } => {}
            AiEvent::Start { actor, package } => {
                let old = ended
                    .iter()
                    .position(|(a, _)| *a == actor)
                    .map(|i| ended.swap_remove(i).1);
                queued += runtime.package_changed(actor, old, Some(package));
            }
        }
    }
    for (actor, old) in ended {
        queued += runtime.package_changed(actor, Some(old), None);
    }
    queued
}

/// One frame of input for [`AiDriver::tick`].
pub struct AiFrame<'a, 'w> {
    pub world: &'a World<'w>,
    pub runtime: Option<&'a mut Runtime>,
    pub collision: Option<&'a mut CollisionWorld>,
    pub player: Vec3,
    /// Real seconds since the last frame.
    pub dt: f32,
    pub time: GameTime,
    /// Whether the collision under a point is resident.
    pub ground_ready: &'a dyn Fn(Vec3) -> bool,
    /// The space the actors are in and its load doors (see [`Ways`]).
    pub ways: Option<&'a Ways>,
}

/// The AI of the loaded cells.
pub struct AiDriver {
    pub ai: Ai,
    pub nav: NavWorld,
    refs: RefCache,
    /// Navmeshes added by each cell.
    cells: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    /// Draw scale of each actor.
    scales: HashMap<GlobalFormId, f32>,
    /// Each actor's draw key ([`actor_key`]), made once.
    keys: HashMap<GlobalFormId, String>,
    /// Actors removed since the last tick, for the runtime to forget.
    departed: Vec<GlobalFormId>,
}

impl AiDriver {
    pub fn new(config: AiConfig) -> AiDriver {
        AiDriver {
            ai: Ai::new(config),
            nav: NavWorld::new(),
            refs: RefCache::default(),
            cells: HashMap::new(),
            scales: HashMap::new(),
            keys: HashMap::new(),
            departed: Vec::new(),
        }
    }

    /// Adds a cell read by [`CellAi::read`]. Adding a loaded cell again
    /// replaces its navmeshes and drops its actors the new read leaves
    /// out; the actors still in it keep running as they were (package,
    /// procedure, position).
    pub fn add_cell(&mut self, c: CellAi) {
        self.drop_navmeshes(c.cell);
        let ids = c.navmeshes.iter().map(|m| m.id).collect();
        for m in c.navmeshes {
            self.nav.add(m);
        }
        self.cells.insert(c.cell, ids);
        let keep: std::collections::HashSet<GlobalFormId> =
            c.actors.iter().map(|a| a.spec.reference).collect();
        self.drop_actors(|a| a.cell == Some(c.cell) && !keep.contains(&a.reference));
        for a in c.actors {
            self.add_actor(a.spec, a.scale);
        }
    }

    /// Runs `spec` drawn at `scale`; an actor already running keeps its
    /// package, procedure and position, and takes the new scale and
    /// capsule.
    pub fn add_actor(&mut self, spec: ActorSpec, scale: f32) {
        let old = self.scales.insert(spec.reference, scale);
        self.keys
            .entry(spec.reference)
            .or_insert_with(|| actor_key(spec.reference));
        if self.ai.actor(spec.reference).is_none() {
            self.ai.add(spec);
        } else if old != Some(scale) {
            self.ai.set_capsule(spec.reference, spec.capsule);
        }
    }

    /// Stops running `reference` (it left for another space): unlike a
    /// cell unload, the runtime keeps its package.
    pub fn remove_actor(&mut self, reference: GlobalFormId) {
        self.ai.remove(reference);
        self.scales.remove(&reference);
        self.keys.remove(&reference);
    }

    /// Draw scale of a running actor.
    pub fn scale(&self, reference: GlobalFormId) -> Option<f32> {
        self.scales.get(&reference).copied()
    }

    /// Drops a cell's navmeshes and the actors in it, with their cached
    /// records; the runtime forgets the actors' packages on the next tick.
    /// The cached references their packages named stay (record data that
    /// does not change, bounded by the references packages name).
    pub fn remove_cell(&mut self, cell: GlobalFormId) {
        self.drop_navmeshes(cell);
        self.drop_actors(|a| a.cell == Some(cell));
    }

    fn drop_navmeshes(&mut self, cell: GlobalFormId) {
        if let Some(ids) = self.cells.remove(&cell) {
            for id in ids {
                self.nav.remove(id);
            }
        }
    }

    /// Removes the actors `gone` names: their scales and cached records
    /// go, and the runtime is told on the next tick.
    fn drop_actors(&mut self, mut gone: impl FnMut(&sky_ai::AiActor) -> bool) {
        let start = self.departed.len();
        let departed = &mut self.departed;
        self.ai.retain(|a| {
            let drop = gone(a);
            if drop {
                departed.push(a.reference);
            }
            !drop
        });
        for r in &self.departed[start..] {
            self.scales.remove(r);
            self.keys.remove(r);
            self.refs.forget(*r);
        }
    }

    /// References cached for the AI.
    pub fn cached_refs(&self) -> usize {
        self.refs.len()
    }

    pub fn has_cell(&self, cell: GlobalFormId) -> bool {
        self.cells.contains_key(&cell)
    }

    /// Runs one AI tick: script re-evaluation requests first, package
    /// events to scripts after.
    pub fn tick(&mut self, f: AiFrame<'_, '_>) -> (Vec<AiEvent>, TickStats) {
        let mut runtime = f.runtime;
        let departed = std::mem::take(&mut self.departed);
        if let Some(rt) = runtime.as_deref_mut() {
            rt.forget_actor_packages(&departed);
            for a in rt.take_package_evaluations() {
                self.ai.evaluate_package(a);
            }
        }
        let mut host = GameHost {
            world: f.world,
            runtime: runtime.as_deref(),
            refs: &mut self.refs,
            ways: f.ways,
        };
        let (events, stats) = self.ai.tick(
            Frame {
                dt: f.dt,
                time: f.time,
                nav: &self.nav,
                collision: f.collision,
                player: f.player,
                ground_ready: f.ground_ready,
            },
            &mut host,
        );
        if let Some(rt) = runtime {
            send_package_events(rt, &events);
        }
        (events, stats)
    }

    /// Each actor's draw key, transform and locomotion pose, for
    /// `Scene::set_actor_motion`.
    pub fn motions(&self) -> impl Iterator<Item = (&str, Mat4, LocomotionPose)> + '_ {
        self.ai.actors().iter().filter_map(|a| {
            let scale = self.scales.get(&a.reference).copied().unwrap_or(1.0);
            Some((
                self.keys.get(&a.reference)?.as_str(),
                actor_matrix(a.feet(), a.yaw(), scale),
                locomotion_pose(&a.clips()),
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrices_round_trip_the_stored_heading() {
        for h in [0.0f32, 0.7, 2.0, -1.2] {
            let yaw = yaw_of([0.0, 0.0, h]);
            let m = actor_matrix(Vec3::new(1.0, 2.0, 3.0), yaw, 1.0);
            let stored = model_matrix(&Transform {
                position: [1.0, 2.0, 3.0],
                rotation: [0.0, 0.0, h],
                scale: 1.0,
            });
            assert!(m.abs_diff_eq(stored, 1e-5), "{h}");
            // The AI's heading is where the model's +y (its front) points.
            let front = m.transform_vector3(Vec3::Y);
            assert!((front.y.atan2(front.x) - yaw).abs() % std::f32::consts::TAU < 1e-4);
        }
    }

    fn spec(r: u32, c: GlobalFormId) -> ActorSpec {
        ActorSpec {
            reference: GlobalFormId::new(0, r),
            packages: Vec::new(),
            feet: Vec3::ZERO,
            yaw: 0.0,
            editor_cell: Some(c),
            cell: Some(c),
            capsule: sky_physics::PlayerConfig::default(),
        }
    }

    fn empty_mesh(id: u32) -> Arc<NavMeshData> {
        Arc::new(NavMeshData {
            id: GlobalFormId::new(0, id),
            vertices: Vec::new(),
            triangles: Vec::new(),
        })
    }

    #[test]
    fn removing_a_cell_forgets_its_actors_and_only_their_cached_references() {
        let cell = GlobalFormId::new(0, 0x10);
        let other = GlobalFormId::new(0, 0x11);
        let mut d = AiDriver::new(AiConfig::default());
        for (c, r) in [(cell, 0x20), (other, 0x21)] {
            d.add_cell(CellAi {
                cell: c,
                navmeshes: Vec::new(),
                actors: vec![CellActor::bare(spec(r, c), 1.0)],
                toward: Vec::new(),
            });
        }
        // The departing actor, the other cell's actor and a marker.
        for r in [0x20, 0x21, 0x30] {
            d.refs.refs.insert(GlobalFormId::new(0, r), None);
        }
        d.remove_cell(cell);
        assert_eq!(d.cached_refs(), 2);
        assert!(!d.refs.refs.contains_key(&GlobalFormId::new(0, 0x20)));
        assert_eq!(d.departed, [GlobalFormId::new(0, 0x20)]);
        assert!(d.ai.actor(GlobalFormId::new(0, 0x20)).is_none());
        assert!(d.ai.actor(GlobalFormId::new(0, 0x21)).is_some());
        assert_eq!(d.scales.len(), 1);
    }

    #[test]
    fn adding_a_loaded_cell_again_keeps_the_actors_still_in_it() {
        let world = sky_world::testutil::doors_world().expect("world");
        let cell = GlobalFormId::new(0, 0x10);
        let id = |n| GlobalFormId::new(0, n);
        let mut d = AiDriver::new(AiConfig::default());
        let wait = Package {
            id: id(0x50),
            edid: "Wait".into(),
            procedure: ProcedureKind::Wait,
            schedule: ANY_TIME,
            conditions: Vec::new(),
            location: None,
            target: None,
            gait: sky_physics::Gait::Walk,
        };
        let with_package = |r| ActorSpec {
            packages: vec![wait.clone()],
            ..spec(r, cell)
        };
        d.add_cell(CellAi {
            cell,
            navmeshes: vec![empty_mesh(0x40)],
            actors: vec![
                CellActor::bare(with_package(0x20), 1.0),
                CellActor::bare(spec(0x21, cell), 1.0),
            ],
            toward: Vec::new(),
        });
        let ready = |_: Vec3| true;
        d.tick(AiFrame {
            world: &world,
            runtime: None,
            collision: None,
            player: Vec3::ZERO,
            dt: 0.1,
            time: GameTime::from_days_since_start(0.5),
            ground_ready: &ready,
            ways: None,
        });
        let running = |d: &AiDriver| d.ai.actor(id(0x20)).and_then(|a| a.package().map(|p| p.id));
        assert_eq!(running(&d), Some(id(0x50)));
        // Moved off its editor spot: the actor (its package, procedure and
        // position) must survive the reload.
        let moved = Vec3::new(50.0, 0.0, 0.0);
        d.ai.teleport(id(0x20), moved);
        for r in [0x20, 0x21, 0x30] {
            d.refs.refs.insert(id(r), None);
        }
        // Read again: 0x21 is gone (disabled since), 0x22 is new, the
        // navmesh changed and 0x20 is twice the size.
        let mut bigger = with_package(0x20);
        bigger.capsule = scaled_capsule(bigger.capsule, 2.0);
        d.add_cell(CellAi {
            cell,
            navmeshes: vec![empty_mesh(0x41)],
            actors: vec![
                CellActor::bare(bigger, 2.0),
                CellActor::bare(spec(0x22, cell), 1.0),
            ],
            toward: Vec::new(),
        });
        let kept = d.ai.actor(id(0x20)).map(|a| a.feet());
        assert_eq!(kept, Some(moved), "the kept actor was not reset");
        assert_eq!(running(&d), Some(id(0x50)), "the kept actor's package");
        let height = d.ai.actor(id(0x20)).map(|a| a.capsule().height);
        assert_eq!(
            height,
            Some(PlayerConfig::default().height * 2.0),
            "the capsule follows the scale"
        );
        assert!(d.ai.actor(id(0x21)).is_none());
        assert!(d.ai.actor(id(0x22)).is_some());
        assert_eq!(d.departed, [id(0x21)]);
        // Only the departed actor's record was dropped from the cache.
        assert!(!d.refs.refs.contains_key(&id(0x21)));
        assert!(d.refs.refs.contains_key(&id(0x20)) && d.refs.refs.contains_key(&id(0x30)));
        assert!(!d.nav.contains(id(0x40)));
        assert!(d.nav.contains(id(0x41)));
        assert_eq!(d.scales.get(&id(0x20)), Some(&2.0));
        assert_eq!(d.scales.len(), 2);
    }

    #[test]
    fn the_reference_cache_is_bounded() {
        let world = sky_world::testutil::doors_world().expect("world");
        let mut refs = RefCache::default();
        for n in 0..RefCache::LIMIT as u32 + 10 {
            refs.get(&world, GlobalFormId::new(0, 0x10_0000 + n));
        }
        assert!(refs.len() <= RefCache::LIMIT, "{}", refs.len());
        assert!(refs.len() >= 10);
    }

    #[test]
    fn clip_blends_become_render_poses() {
        let c = ClipBlend {
            idle_time: 1.0,
            walk_time: 2.0,
            run_time: 3.0,
            weights: [0.25, 0.75, 0.0],
        };
        let p = locomotion_pose(&c);
        assert_eq!(
            (p.idle_time, p.walk_time, p.run_time, p.weights),
            (1.0, 2.0, 3.0, [0.25, 0.75, 0.0])
        );
    }

    /// With no shown door into a place's interior, a door into the
    /// worldspace it is reached from leads toward it.
    #[test]
    fn a_door_out_to_the_worldspace_leads_toward_an_interior_beyond() {
        let ws = SpaceKey::Exterior(GlobalFormId::new(0, 0x3C));
        let hall = SpaceKey::Interior(GlobalFormId::new(0, 0x900));
        let other = SpaceKey::Interior(GlobalFormId::new(0, 0x901));
        let out = WayOut {
            door: Vec3::new(1.0, 2.0, 0.0),
            to: ws,
            arrival: Vec3::ZERO,
        };
        let mut ways = Ways {
            here: Some(other),
            doors: vec![out],
            toward: HashMap::new(),
        };
        assert!(ways.door_to(hall, None).is_none());
        ways.toward.insert(hall, vec![ws]);
        assert_eq!(ways.door_to(hall, None), Some(&out));
        assert!(ways.leads_toward(ws, hall));
        assert!(!ways.leads_toward(other, hall));
    }
}
