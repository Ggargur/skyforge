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
use sky_ai::{
    ActorSpec, Ai, AiConfig, AiEvent, AiHost, ClipBlend, Frame, GameTime, NavMeshData, NavWorld,
    Package, ProcedureKind, TickStats,
};
use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_physics::{CollisionWorld, PlayerConfig};
use sky_records::package::PackageSchedule;
use sky_records::{FormRef, Navm, Pack, RecordView};
use sky_render::LocomotionPose;
use sky_runtime::Runtime;
use sky_world::{ActorInstance, Transform, World};

use crate::adapt::{actor_key, is_visible, model_matrix};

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

/// What one `PACK` record contributes, owned.
struct RawPackage {
    edid: String,
    flags: u32,
    preferred_speed: u8,
    schedule: Option<PackageSchedule>,
    conditions: Vec<Cond>,
    template: Option<GlobalFormId>,
    location: Option<sky_ai::PackageLocation>,
    target: Option<sky_ai::Target>,
    procedures: Vec<String>,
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
            let (location, target) =
                Package::inputs_of(p.inputs.iter().map(|i| &i.value), &resolve);
            let g = p.general;
            Some(RawPackage {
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
                location,
                target,
                procedures: p.procedures().map(str::to_owned).collect(),
            })
        })?
        .ok()
        .flatten()
}

/// The package `id` ready to run: its schedule, conditions and inputs,
/// the procedure from its template chain (see [`sky_ai::package`]). None
/// when `id` is not a readable `PACK`.
pub fn load_package(world: &World<'_>, id: GlobalFormId) -> Option<Package> {
    let own = read_raw(world, id)?;
    let (mut location, mut target) = (own.location, own.target);
    let mut procedures = own.procedures.clone();
    let mut next = own.template;
    for _ in 0..MAX_TEMPLATE_DEPTH {
        if !procedures.is_empty() {
            break;
        }
        let Some(t) = next.filter(|&t| t != id) else {
            break;
        };
        let Some(raw) = read_raw(world, t) else {
            break;
        };
        location = location.or(raw.location);
        target = target.or(raw.target);
        procedures = raw.procedures;
        next = raw.template;
    }
    Some(Package {
        id,
        edid: own.edid,
        procedure: ProcedureKind::from_procedures(procedures.iter().map(String::as_str)),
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

/// The record work for one cell's AI (see the module docs).
#[derive(Debug, Clone)]
pub struct CellAi {
    pub cell: GlobalFormId,
    pub navmeshes: Vec<Arc<NavMeshData>>,
    /// Specs of the cell's enabled actors, with their draw scale.
    pub actors: Vec<(ActorSpec, f32)>,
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
                    capsule: PlayerConfig {
                        height: capsule.height * scale,
                        radius: capsule.radius * scale,
                        ..capsule
                    },
                };
                (spec, scale)
            })
            .collect();
        CellAi {
            cell,
            navmeshes: cell_navmeshes(world, cell),
            actors,
        }
    }

    /// Keeps the actors `keep` accepts (e.g. the ones scripts have
    /// enabled: `!Runtime::is_disabled`, which also follows enable
    /// parents).
    pub fn retain(&mut self, mut keep: impl FnMut(GlobalFormId) -> bool) {
        self.actors.retain(|(s, _)| keep(s.reference));
    }
}

/// Positions and linked references of placed references, read from their
/// records once.
#[derive(Debug, Default)]
pub struct RefCache {
    refs: HashMap<GlobalFormId, Option<Placed>>,
}

#[derive(Debug, Clone)]
struct Placed {
    position: Vec3,
    linked: Vec<(Option<GlobalFormId>, GlobalFormId)>,
}

impl RefCache {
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
            c.actors.iter().map(|(s, _)| s.reference).collect();
        self.drop_actors(|a| a.cell == Some(c.cell) && !keep.contains(&a.reference));
        for (spec, scale) in c.actors {
            self.scales.insert(spec.reference, scale);
            if self.ai.actor(spec.reference).is_none() {
                self.ai.add(spec);
            }
        }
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
    pub fn motions(&self) -> impl Iterator<Item = (String, Mat4, LocomotionPose)> + '_ {
        self.ai.actors().iter().map(|a| {
            let scale = self.scales.get(&a.reference).copied().unwrap_or(1.0);
            (
                actor_key(a.reference),
                actor_matrix(a.feet(), a.yaw(), scale),
                locomotion_pose(&a.clips()),
            )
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
                actors: vec![(spec(r, c), 1.0)],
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
        let cell = GlobalFormId::new(0, 0x10);
        let mut d = AiDriver::new(AiConfig::default());
        d.add_cell(CellAi {
            cell,
            navmeshes: vec![empty_mesh(0x40)],
            actors: vec![(spec(0x20, cell), 1.0), (spec(0x21, cell), 1.0)],
        });
        // Moved off its editor spot: the actor (its package, procedure and
        // position) must survive the reload.
        let moved = Vec3::new(50.0, 0.0, 0.0);
        d.ai.teleport(GlobalFormId::new(0, 0x20), moved);
        // Read again: 0x21 is gone (disabled since), 0x22 is new, and the
        // navmesh changed.
        d.add_cell(CellAi {
            cell,
            navmeshes: vec![empty_mesh(0x41)],
            actors: vec![(spec(0x20, cell), 2.0), (spec(0x22, cell), 1.0)],
        });
        let kept = d.ai.actor(GlobalFormId::new(0, 0x20)).map(|a| a.feet());
        assert_eq!(kept, Some(moved), "the kept actor was not reset");
        assert!(d.ai.actor(GlobalFormId::new(0, 0x21)).is_none());
        assert!(d.ai.actor(GlobalFormId::new(0, 0x22)).is_some());
        assert_eq!(d.departed, [GlobalFormId::new(0, 0x21)]);
        assert!(!d.nav.contains(GlobalFormId::new(0, 0x40)));
        assert!(d.nav.contains(GlobalFormId::new(0, 0x41)));
        assert_eq!(d.scales.get(&GlobalFormId::new(0, 0x20)), Some(&2.0));
        assert_eq!(d.scales.len(), 2);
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
}
