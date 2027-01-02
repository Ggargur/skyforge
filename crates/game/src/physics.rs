//! The walking player: the collision world follows the scene
//! ([`PhysicsSink`]), the player moves through it at the fixed physics
//! rate ([`Rig`]), and the movement values and collision layers come from
//! the load order.
//!
//! # No falling through on arrival
//!
//! After a spawn or a load door the player is held in place (no gravity,
//! no movement) until every model and landscape cell within
//! [`RESIDENT_RADIUS`] has its collision in the world, and until the
//! caller says the cell under the player is loaded. Holding lasts at most
//! [`MAX_HOLD`]; a space that never settles (a missing mesh still counts
//! as settled) would otherwise freeze the player. Waiting for collision
//! that fell behind while walking is bounded by the same limit.
//!
//! # Clutter, triggers and doors
//!
//! Each fixed step the world steps, then the player moves (pushing the
//! bodies it walks into) and is sensed against trigger volumes. After a
//! frame's steps, [`Rig::sync`] hands the scene the poses of the bodies
//! that moved (interpolated) and returns them for the script runtime;
//! [`Rig::take_trigger_events`] returns who entered or left a trigger. A
//! door's collision follows its open state through
//! [`SceneSink::set_collision_enabled`].

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_physics::{
    CollisionWorld, FixedStep, Gait, LayerMask, Layers, ModelSource, MoveInput, Movement, PLAYER,
    Player, PlayerConfig, PoseUpdate, STEP, Speeds, TriggerEvent, TurnRates, WorldStats,
};
use sky_render::terrain::{QUAD_GRID, TerrainMesh, quadrant_origin};
use sky_render::{Aabb, BonePose, CloseUp, Instance, LeafPose, NodePoses, Playing, WaterPlane};
use sky_vfs::Vfs;
use sky_world::World;

use crate::frame_parts;
pub use crate::movement_types::{RaceMovement, RaceSpeeds, StateSpeeds};
use crate::sink::{SceneSink, matrix_bits};

/// Collision within this many units of the player must be resident before
/// it moves (half an exterior cell).
pub const RESIDENT_RADIUS: f32 = 2048.0;
/// While walking, collision within this many units must be resident or
/// the player waits (streaming fell behind).
pub const NEAR_RADIUS: f32 = 512.0;
/// The longest the player is held waiting for collision.
pub const MAX_HOLD: Duration = Duration::from_secs(10);
/// Main-thread time per frame for inserting finished shapes.
pub const INSERT_BUDGET: Duration = Duration::from_millis(1);

/// `NPC_Default_MT` and `NPC_Sprinting_MT` in `Skyrim.esm`.
const DEFAULT_MT: u32 = 0x0003_580D;
pub(crate) const SPRINTING_MT: u32 = 0x0003_4D9C;
/// `NPC_Swimming_MT`. The playable races name no `SWMV` of their own.
const SWIMMING_MT: u32 = 0x0003_6D42;
/// `L_CHARCONTROLLER`'s layer index (`COLL` `BNAM`).
const CHAR_CONTROLLER: u32 = 30;
/// `COLL` `GNAM` flag: the layer is a trigger volume.
const COLL_TRIGGER_VOLUME: u32 = 1;

/// Reads models through the VFS, for the collision loader.
pub fn vfs_source(vfs: Arc<Vfs>) -> ModelSource {
    Arc::new(move |path: &str| {
        vfs.read(path)
            .map(|b| b.into_owned())
            .map_err(|e| format!("{path}: {e}"))
    })
}

pub(crate) fn subrecords(world: &World<'_>, id: GlobalFormId) -> Vec<([u8; 4], Vec<u8>)> {
    let Some(Ok(rec)) = world.record(id) else {
        return Vec::new();
    };
    let Ok(subs) = rec.subrecords() else {
        return Vec::new();
    };
    subs.filter_map(|s| s.ok())
        .map(|s| (s.signature.0, s.data.to_vec()))
        .collect()
}

pub(crate) fn u32_at(d: &[u8], i: usize) -> Option<u32> {
    d.get(i * 4..i * 4 + 4)
        .and_then(|b| b.try_into().ok())
        .map(u32::from_le_bytes)
}

pub(crate) fn f32_at(d: &[u8], i: usize) -> Option<f32> {
    u32_at(d, i).map(f32::from_bits)
}

/// The layers the character controller collides with, and the ones that
/// are trigger volumes.
struct CollRows {
    character: Option<LayerMask>,
    /// Layers whose `COLL` record has the "trigger volume" flag (`GNAM`
    /// bit 0); `None` when no record has a `GNAM` at all.
    triggers: Option<LayerMask>,
}

fn coll_rows(world: &World<'_>) -> CollRows {
    let colls = world.ids_with_signature(*b"COLL");
    let mut index_of = std::collections::HashMap::new();
    let mut row = None;
    let mut triggers: Option<u64> = None;
    for id in &colls {
        let subs = subrecords(world, *id);
        let bnam = subs
            .iter()
            .find(|(s, _)| s == b"BNAM")
            .and_then(|(_, d)| u32_at(d, 0));
        let Some(bnam) = bnam else { continue };
        index_of.insert(*id, bnam);
        if let Some(flags) = subs
            .iter()
            .find(|(s, _)| s == b"GNAM")
            .and_then(|(_, d)| u32_at(d, 0))
        {
            let bits = triggers.get_or_insert(0);
            if flags & COLL_TRIGGER_VOLUME != 0
                && let Ok(layer) = u8::try_from(bnam)
            {
                *bits |= LayerMask::of(&[layer]).0;
            }
        }
        if bnam == CHAR_CONTROLLER {
            let plugin = world.winner(*id).unwrap_or(0);
            let raw: Vec<u32> = subs
                .iter()
                .find(|(s, _)| s == b"CNAM")
                .map(|(_, d)| (0..d.len() / 4).filter_map(|i| u32_at(d, i)).collect())
                .unwrap_or_default();
            let ids: Vec<GlobalFormId> = raw
                .iter()
                .filter_map(|r| world.load_order().resolve(plugin, *r).ok())
                .collect();
            row = Some(ids);
        }
    }
    let character = row.map(|row| {
        let layers: Vec<u8> = row
            .iter()
            .filter_map(|id| index_of.get(id))
            .filter_map(|&i| u8::try_from(i).ok())
            .collect();
        LayerMask::of(&layers)
    });
    CollRows {
        character,
        triggers: triggers.map(LayerMask),
    }
}

/// The layers the character controller collides with: the `CNAM` list of
/// the `COLL` record whose `BNAM` is `L_CHARCONTROLLER` (30), as layer
/// indices. `None` when the load order has no such record.
pub fn character_layers(world: &World<'_>) -> Option<LayerMask> {
    coll_rows(world).character
}

/// [`character_layers`] with the trigger volumes: the layers whose `COLL`
/// record has the trigger flag, of those the character collides with.
/// Without any flag in the load order the vanilla trigger layers apply.
pub fn collision_layers(world: &World<'_>) -> Option<Layers> {
    let rows = coll_rows(world);
    let character = rows.character?;
    Some(match rows.triggers {
        Some(t) => Layers::with_triggers(character, t),
        None => Layers::new(character),
    })
}

/// Left, right, forward and back walk and run speeds of a movement
/// type's `SPED`: floats 0..8 are left walk and run, right walk and run,
/// forward walk and run, back walk and run. A direction without a speed
/// (the sprinting type has no sideways ones) takes `fallback`'s.
pub(crate) fn speeds_from_sped(
    sped: &[u8],
    fallback: Option<(Speeds, Speeds)>,
) -> Option<(Speeds, Speeds)> {
    let f = |i| f32_at(sped, i);
    let (fb_walk, fb_run) = fallback.unzip();
    let pick = |v: f32, fb: Option<f32>| if v > 0.0 { v } else { fb.unwrap_or(v) };
    let walk = Speeds {
        left: pick(f(0)?, fb_walk.map(|s| s.left)),
        right: pick(f(2)?, fb_walk.map(|s| s.right)),
        forward: f(4)?,
        back: f(6)?,
    };
    let run = Speeds {
        left: pick(f(1)?, fb_run.map(|s| s.left)),
        right: pick(f(3)?, fb_run.map(|s| s.right)),
        forward: f(5)?,
        back: f(7)?,
    };
    Some((walk, run))
}

/// The turn rates of a movement type's `SPED`: the two on the spot, then
/// while running, which the shorter form (40 bytes) lacks: its running
/// one on the spot then stands in. A rate that is missing, not positive or
/// not a number is `fallback`'s.
pub(crate) fn turns_from_sped(sped: &[u8], fallback: TurnRates) -> TurnRates {
    let read = |i| f32_at(sped, i).filter(|v: &f32| v.is_finite() && *v > 0.0);
    let standing_run = read(9);
    TurnRates {
        standing_walk: read(8).unwrap_or(fallback.standing_walk),
        standing_run: standing_run.unwrap_or(fallback.standing_run),
        moving_run: read(10).or(standing_run).unwrap_or(fallback.moving_run),
    }
}

/// Walk and run speeds of a movement type.
fn movement_type(
    world: &World<'_>,
    local: u32,
    fallback: Option<(Speeds, Speeds)>,
) -> Option<(Speeds, Speeds)> {
    let subs = subrecords(world, GlobalFormId::new(0, local));
    let sped = subs.iter().find(|(s, _)| s == b"SPED")?;
    speeds_from_sped(&sped.1, fallback)
}

/// A float game setting by editor ID.
pub fn game_setting_f32(world: &World<'_>, edid: &str) -> Option<f32> {
    f32_at(&game_setting(world, edid)?, 0)
}

/// A whole-number game setting (`i...`) by editor ID.
pub fn game_setting_i32(world: &World<'_>, edid: &str) -> Option<i32> {
    let data = game_setting(world, edid)?;
    Some(i32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

/// The `DATA` of a game setting by editor ID.
fn game_setting(world: &World<'_>, edid: &str) -> Option<Vec<u8>> {
    for id in world.ids_with_signature(*b"GMST") {
        let subs = subrecords(world, id);
        let Some(name) = subs.iter().find(|(s, _)| s == b"EDID") else {
            continue;
        };
        if name.1.split(|&c| c == 0).next() == Some(edid.as_bytes()) {
            return subs
                .iter()
                .find(|(s, _)| s == b"DATA")
                .map(|(_, d)| d.to_vec());
        }
    }
    None
}

/// The player's speeds and jump from the load order: `NPC_Default_MT`
/// walk and run in the four directions, `NPC_Sprinting_MT` as the sprint
/// (sideways speeds from the run when the type has none), `fJumpHeightMin`;
/// the vanilla values ([`Movement::default`]) for whatever is missing.
pub fn movement(world: &World<'_>) -> Movement {
    let mut m = Movement::default();
    let turns = subrecords(world, GlobalFormId::new(0, DEFAULT_MT));
    if let Some((_, sped)) = turns.iter().find(|(s, _)| s == b"SPED") {
        m.turn = turns_from_sped(sped, m.turn);
    }
    let default = movement_type(world, DEFAULT_MT, None);
    if let Some((walk, run)) = default {
        m.walk = walk;
        m.run = run;
    }
    if let Some((_, sprint)) = movement_type(world, SPRINTING_MT, Some((m.walk, m.run))) {
        m.sprint = sprint;
    }
    if let Some((walk, run)) = movement_type(world, SWIMMING_MT, None) {
        m.swim_walk = walk;
        m.swim_run = run;
    }
    if let Some(j) = game_setting_f32(world, "fJumpHeightMin") {
        m.jump_height = j;
    }
    m
}

/// A zero-terminated string subrecord.
pub(crate) fn cstr(d: &[u8]) -> String {
    String::from_utf8_lossy(d.split(|&c| c == 0).next().unwrap_or(&[])).into_owned()
}

/// What the physics reads from the load order (on the setup worker).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsData {
    /// Layers the character controller collides with, and the trigger
    /// volumes among them.
    pub layers: Layers,
    pub movement: Movement,
}

impl PhysicsData {
    /// Reads [`collision_layers`] and [`movement`], with the vanilla
    /// values for whatever the load order lacks.
    pub fn read(world: &World<'_>) -> PhysicsData {
        PhysicsData {
            layers: collision_layers(world).unwrap_or_default(),
            movement: movement(world),
        }
    }

    /// The player for these values.
    pub fn player(&self) -> PlayerConfig {
        PlayerConfig {
            movement: self.movement,
            ..PlayerConfig::default()
        }
    }
}

/// A cell's south-west corner and its 33 × 33 heights, read back from the
/// landscape mesh built for drawing.
pub fn terrain_heights(mesh: &TerrainMesh) -> Option<(Vec2, Vec<f32>)> {
    const N: usize = 33;
    if mesh.quads.len() != 4 {
        return None;
    }
    let origin = mesh.quads[0]
        .vertices
        .first()
        .map(|v| Vec2::new(v.position[0], v.position[1]))?;
    let mut h = vec![0.0; N * N];
    for (q, quad) in mesh.quads.iter().enumerate() {
        if quad.vertices.len() != QUAD_GRID * QUAD_GRID {
            return None;
        }
        let (r0, c0) = quadrant_origin(q);
        for (i, v) in quad.vertices.iter().enumerate() {
            let (r, c) = (r0 + i / QUAD_GRID, c0 + i % QUAD_GRID);
            if let Some(slot) = h.get_mut(r * N + c) {
                *slot = v.position[2];
            }
        }
    }
    Some((origin, h))
}

/// The quadrants of a cell's drawn landscape the cell hides (0 south-west,
/// 1 south-east, 2 north-west, 3 north-east): they are not solid either.
pub fn terrain_hidden(mesh: &TerrainMesh) -> [bool; 4] {
    std::array::from_fn(|q| mesh.quads.get(q).is_some_and(|quad| quad.hidden))
}

/// The capsule of an actor with the skeleton `skeleton` drawn at
/// `transform` (its feet, uniform scale: the reference's scale times the
/// height its race and base give): sized from the skeleton's bound
/// ([`sky_physics::capsule_of_bound`]), or the player's at that scale
/// when the skeleton has none.
pub fn add_actor_capsule(world: &mut CollisionWorld, key: u64, transform: &Mat4, skeleton: &str) {
    let (scale, rotation, feet) = transform.to_scale_rotation_translation();
    let s = scale.x.abs();
    let (radius, height) = world.skeleton_capsule(skeleton, s).unwrap_or_else(|| {
        let c = PlayerConfig::default();
        (c.radius * s, c.height * s)
    });
    world.set_actor(key, feet, radius, height);
    world.set_actor_skeleton(key, skeleton);
    // Actors face +y in their model.
    let ahead = rotation * Vec3::Y;
    let hull = world.skeleton_hull(skeleton, s).map(Arc::new);
    world.set_actor_hull(key, hull, ahead.y.atan2(ahead.x));
}

/// A [`SceneSink`] that also keeps a [`CollisionWorld`] in step with what
/// the scene shows: instances, landscape and prefetched models, and the
/// capsules of living actors (moved by the AI from then on).
pub struct PhysicsSink<'a> {
    pub scene: &'a mut dyn SceneSink,
    /// `None` passes everything to the scene alone (no walking player).
    pub world: Option<&'a mut CollisionWorld>,
}

/// The model whose collision the drawn `model` has: a harvested plant
/// keeps its own. TODO(unverified): whether what a harvest takes away
/// still collides.
fn collides_as(model: &str) -> &str {
    sky_render::split_harvested_key(model).0
}

impl SceneSink for PhysicsSink<'_> {
    fn actor_ready(&mut self, recipe: &sky_render::ActorRecipe) -> bool {
        self.scene.actor_ready(recipe)
    }

    fn add_instances(&mut self, instances: Vec<Instance>) {
        if let Some(w) = self.world.as_deref_mut() {
            frame_parts::noted("collision", instances.len(), || {
                for i in instances.iter().filter(|i| i.actor.is_none()) {
                    let model = collides_as(&i.model);
                    if i.still {
                        w.add_static_instance(model, i.transform);
                    } else {
                        w.add_instance(model, i.transform);
                    }
                }
            });
        }
        self.scene.add_instances(instances);
    }

    fn retain_instances(&mut self, keep: &mut dyn FnMut(&str, &Mat4) -> bool) {
        // `keep` may count (remove n copies), so it runs once per instance:
        // over the scene's, then over the simulated bodies' (which the
        // scene no longer lists); the world drops the same multiset of the
        // rest. Keyed by the transform's bits, compared by model name, so
        // no entry allocates.
        let mut removed: HashMap<[u32; 16], Vec<(String, usize)>> = HashMap::new();
        self.scene.retain_instances(&mut |m, xf| {
            let k = keep(m, xf);
            if !k {
                let list = removed.entry(matrix_bits(xf)).or_default();
                match list.iter_mut().find(|(name, _)| name == m) {
                    Some((_, n)) => *n += 1,
                    None => list.push((m.to_owned(), 1)),
                }
            }
            k
        });
        let Some(world) = self.world.as_deref_mut() else {
            return;
        };
        let bodies = world.retain_instances(|m, xf, simulated| {
            if simulated {
                return keep(m, xf);
            }
            let Some(list) = removed.get_mut(&matrix_bits(xf)) else {
                return true;
            };
            match list.iter_mut().find(|(name, n)| name == m && *n > 0) {
                Some((_, n)) => {
                    *n -= 1;
                    false
                }
                None => true,
            }
        });
        for key in bodies {
            self.scene.remove_moving(key);
        }
    }

    fn add_references(&mut self, refs: Vec<(u64, Instance)>) {
        if let Some(w) = self.world.as_deref_mut() {
            for (key, i) in &refs {
                match &i.actor {
                    // A living actor stands in a capsule; the dead lie
                    // where the player walks over them, a ragdoll.
                    Some(recipe) => {
                        if recipe.dead {
                            // It falls from the pose it died in (still the
                            // scene's until the new instance is drawn).
                            let pose = self
                                .scene
                                .actor_pose(&crate::adapt::actor_key(GlobalFormId(*key)));
                            match (&recipe.placed_pose, &pose) {
                                // A corpse placed dead, never drawn yet:
                                // it lies as its `XRGD` says.
                                (Some(placed), None) => {
                                    let placed: Vec<sky_physics::PlacedBone> = placed
                                        .iter()
                                        .map(|&(position, rotation)| sky_physics::PlacedBone {
                                            position,
                                            rotation,
                                        })
                                        .collect();
                                    w.add_placed_ragdoll(
                                        *key,
                                        &recipe.skeleton,
                                        i.transform,
                                        &placed,
                                    );
                                }
                                _ => {
                                    let at = |name: &str| pose.as_ref().and_then(|p| p.get(name));
                                    w.add_actor_ragdoll(
                                        *key,
                                        &recipe.skeleton,
                                        i.transform,
                                        &at,
                                        Vec3::ZERO,
                                    );
                                }
                            }
                        } else {
                            w.remove_ragdoll(*key);
                            add_actor_capsule(w, *key, &i.transform, &recipe.skeleton);
                        }
                    }
                    None => {
                        let model = collides_as(&i.model);
                        let replaced = if i.still {
                            w.add_static_reference(*key, model, i.transform)
                        } else {
                            w.add_reference(*key, model, i.transform)
                        };
                        for id in replaced {
                            self.scene.remove_moving(id);
                        }
                    }
                }
            }
        }
        // A primitive (a trigger box) has collision, nothing to draw.
        let refs = refs
            .into_iter()
            .filter(|(_, i)| !sky_world::is_primitive_model(&i.model))
            .collect();
        self.scene.add_references(refs);
    }

    fn move_reference(&mut self, key: u64, model: &str, from: Mat4, to: Mat4) {
        if let Some(w) = self.world.as_deref_mut() {
            // A body it had is a static one from now on: its overlay goes
            // and the instance is drawn again.
            let bodies = w.move_reference(key, to);
            if !bodies.is_empty() {
                for body in bodies {
                    self.scene.remove_moving(body);
                }
                self.scene.add_references(vec![(
                    key,
                    Instance {
                        actor: None,
                        model: model.to_owned(),
                        transform: to,
                        emittance: None,
                        alternate: None,
                        water: None,
                        still: true,
                    },
                )]);
                return;
            }
        }
        self.scene.move_reference(key, model, from, to);
    }

    fn remove_references(&mut self, refs: &[(u64, String, Mat4)]) {
        let Some(w) = self.world.as_deref_mut() else {
            self.scene.remove_references(refs);
            return;
        };
        let keys: Vec<u64> = refs.iter().map(|r| r.0).collect();
        for &k in &keys {
            w.remove_actor(k);
            if w.ragdoll(k).is_some() {
                w.remove_ragdoll(k);
                self.scene
                    .set_ragdoll(&crate::adapt::actor_key(GlobalFormId(k)), None);
            }
        }
        let bodies = w.remove_references(&keys);
        if bodies.is_empty() {
            self.scene.remove_references(refs);
            return;
        }
        // A simulated body's static instance left the scene when it was
        // promoted; its overlay goes instead.
        let rest: Vec<(u64, String, Mat4)> = refs
            .iter()
            .filter(|r| !bodies.contains(&r.0))
            .cloned()
            .collect();
        self.scene.remove_references(&rest);
        for key in bodies {
            self.scene.remove_moving(key);
        }
    }

    fn release(&mut self, key: u64) {
        if let Some(w) = self.world.as_deref_mut() {
            w.release(key);
        }
    }

    fn set_posed(&mut self, key: u64, model: &str, transform: &Mat4, poses: NodePoses) {
        if let Some(w) = self.world.as_deref_mut() {
            w.set_node_poses(key, &poses);
        }
        self.scene.set_posed(key, model, transform, poses);
    }

    fn set_moving(&mut self, key: u64, model: &str, transform: Mat4) {
        self.scene.set_moving(key, model, transform);
    }

    fn set_item_view(&mut self, item: Option<&crate::item_menus::ItemModel>) {
        self.scene.set_item_view(item);
    }

    fn set_moving_sequence(&mut self, key: u64, name: &'static str, seconds: f32) {
        self.scene.set_moving_sequence(key, name, seconds);
    }

    fn set_moving_close_up(&mut self, key: u64, view: CloseUp) {
        self.scene.set_moving_close_up(key, view);
    }

    fn remove_moving(&mut self, key: u64) {
        self.scene.remove_moving(key);
    }

    fn set_ragdoll(&mut self, key: &str, bones: Option<BonePose>) {
        self.scene.set_ragdoll(key, bones);
    }

    fn actor_pose(&self, key: &str) -> Option<BonePose> {
        self.scene.actor_pose(key)
    }

    fn sever_head(&mut self, key: &str, node: &str) -> Option<Mat4> {
        self.scene.sever_head(key, node)
    }

    fn set_severed_head(&mut self, key: &str, world: Option<Mat4>) {
        self.scene.set_severed_head(key, world);
    }

    fn set_actor_face(&mut self, key: &str, face: Option<sky_render::FaceExpression>) {
        self.scene.set_actor_face(key, face);
    }

    fn set_actor_look(&mut self, key: &str, look: Option<sky_render::HeadLook>) {
        self.scene.set_actor_look(key, look);
    }

    fn set_actor_recipe(&mut self, key: &str, recipe: &std::sync::Arc<sky_render::ActorRecipe>) {
        self.scene.set_actor_recipe(key, recipe);
    }

    fn warm_actor_face(&mut self, key: &str) {
        self.scene.warm_actor_face(key);
    }

    fn set_collision_enabled(&mut self, key: u64, enabled: bool) {
        if let Some(w) = self.world.as_deref_mut() {
            w.set_collision_enabled(key, enabled);
        }
        self.scene.set_collision_enabled(key, enabled);
    }

    fn set_playing(&mut self, model: &str, transform: &Mat4, playing: Option<Arc<Playing>>) {
        self.scene.set_playing(model, transform, playing);
    }

    fn set_door(&mut self, model: &str, transform: &Mat4, open: bool, swing: bool) -> Option<f32> {
        self.scene.set_door(model, transform, open, swing)
    }

    fn door_pose(&self, model: &str, transform: &Mat4) -> Option<LeafPose> {
        self.scene.door_pose(model, transform)
    }

    fn door_collision(&mut self, key: u64, model: &str, xf: &Mat4, passable: bool) -> bool {
        let Some(w) = self.world.as_deref_mut() else {
            return self.scene.door_collision(key, model, xf, passable);
        };
        let pose = self.scene.door_pose(model, xf);
        if let Some(p) = &pose {
            w.set_node_poses(key, &p.nodes);
        }
        w.set_door(key, passable, pose.is_some());
        pose.is_some_and(|p| !p.moving)
    }

    fn add_terrain(&mut self, key: u64, mesh: TerrainMesh) {
        if let Some(w) = self.world.as_deref_mut()
            && let Some((origin, heights)) = terrain_heights(&mesh)
        {
            w.add_terrain(key, origin, heights, terrain_hidden(&mesh));
        }
        self.scene.add_terrain(key, mesh);
    }

    fn remove_terrain(&mut self, key: u64) {
        if let Some(w) = self.world.as_deref_mut() {
            w.remove_terrain(key);
        }
        self.scene.remove_terrain(key);
    }

    fn add_water(&mut self, key: u64, plane: WaterPlane) {
        // Where the player swims is where the water is drawn.
        if let Some(w) = self.world.as_deref_mut() {
            w.set_water(key, plane.min, plane.max, plane.height);
        }
        self.scene.add_water(key, plane);
    }

    fn remove_water(&mut self, key: u64) {
        if let Some(w) = self.world.as_deref_mut() {
            w.remove_water(key);
        }
        self.scene.remove_water(key);
    }

    fn add_grass(&mut self, key: u64, grass: sky_render::GrassMesh) {
        self.scene.add_grass(key, grass);
    }

    fn remove_grass(&mut self, key: u64) {
        self.scene.remove_grass(key);
    }

    fn model_bounds(&self, model: &str) -> Option<Aabb> {
        self.scene.model_bounds(model)
    }

    fn ray_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        self.scene.ray_hit(model, xf, origin, dir)
    }

    fn surface_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<(f32, Vec3)> {
        self.scene.surface_hit(model, xf, origin, dir)
    }

    fn has_triangles(&self, model: &str) -> bool {
        self.scene.has_triangles(model)
    }

    fn set_prefetch(&mut self, mut models: Vec<String>, textures: Vec<String>) {
        if let Some(w) = self.world.as_deref_mut() {
            w.prefetch(&models);
        }
        // As in `add_references`: a primitive has collision, nothing to
        // draw (and no file the scene could load).
        models.retain(|m| !sky_world::is_primitive_model(m));
        self.scene.set_prefetch(models, textures);
    }

    fn prefetch_pending(&self) -> usize {
        self.scene.prefetch_pending()
    }
}

impl crate::pick::CollisionRays for CollisionWorld {
    fn ray(&self, key: u64, origin: Vec3, dir: Vec3, max: f32) -> Option<Option<f32>> {
        self.ray_hit(key, origin, dir, max)
    }

    fn actor_ray(
        &self,
        key: u64,
        origin: Vec3,
        dir: Vec3,
        max: f32,
        pose: &dyn Fn() -> Option<BonePose>,
    ) -> Option<Option<f32>> {
        if !self.actor_near(key, origin, dir, max)? {
            return Some(None);
        }
        let pose = pose();
        let bone = pose.as_ref().map(|p| |name: &str| p.get(name));
        let bone = bone.as_ref().map(|b| b as &dyn Fn(&str) -> Option<Mat4>);
        CollisionWorld::actor_ray(self, key, origin, dir, max, bone)
    }
}

/// Walking (collision, gravity) or flying (the free camera).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Walk,
    Fly,
}

/// The bit a severed head's body key has over its actor's
/// ([`sky_physics::head_key`]).
const HEAD_BIT: u64 = sky_physics::head_key(0);

/// Kept samples of step and frame times.
const SAMPLES: usize = 4096;

fn push_sample(v: &mut std::collections::VecDeque<Duration>, d: Duration) {
    if v.len() == SAMPLES {
        v.pop_front();
    }
    v.push_back(d);
}

/// p50, p99 and max of `v`.
pub fn percentiles(v: &std::collections::VecDeque<Duration>) -> (Duration, Duration, Duration) {
    let mut s: Vec<Duration> = v.iter().copied().collect();
    s.sort_unstable();
    let at = |p: f32| {
        s.get(((s.len() as f32 - 1.0) * p).round() as usize)
            .copied()
            .unwrap_or_default()
    };
    (at(0.5), at(0.99), s.last().copied().unwrap_or_default())
}

/// The collision world, the player and the fixed-step clock.
pub struct Rig {
    pub world: CollisionWorld,
    player: Player,
    clock: FixedStep,
    mode: Mode,
    /// A jump asked in a frame too short for a fixed step: the next
    /// step's. Dropped when the player is put somewhere.
    jump_pending: bool,
    /// Walks through everything ([`Rig::set_noclip`]).
    noclip: bool,
    /// Since when the player waits for collision (spawn, teleport).
    held_since: Option<Instant>,
    /// Waits that ended: how long from the spawn or teleport until the
    /// collision around the player was resident.
    waits: Vec<Duration>,
    /// Steps held after arrival because collision near the player was
    /// still building (streaming fell behind).
    stalls: u64,
    /// Since when the player has been held by such a stall.
    stalled_since: Option<Instant>,
    /// How long a hold or a stall lasts at most.
    max_hold: Duration,
    /// Lowest the feet went below the ground under them (game units).
    lowest_below_ground: f32,
    /// Player move plus world step, per fixed step.
    step_times: std::collections::VecDeque<Duration>,
    /// Everything [`Rig::frame`] does, per frame.
    frame_times: std::collections::VecDeque<Duration>,
    /// Ragdolls handed to the scene at rest (not again until they move).
    ragdolls_resting: Vec<u64>,
    /// Corpses (and the fallen) whose ragdolls came to rest in the last
    /// [`Rig::sync`].
    rested: Vec<GlobalFormId>,
    /// Where the player's feet were as its body fell ([`Rig::fall`]):
    /// while set it has a ragdoll and no capsule, and is not moved.
    fallen: Option<Vec3>,
    /// [`Rig::set_world_rate`], and the part of a world step not yet run.
    world_rate: f32,
    world_owed: f32,
}

/// The key of the player's ragdoll: its reference's, as any corpse's (its
/// capsule's is [`PLAYER`]).
pub const PLAYER_BODY: u64 = crate::player_body::PLAYER_REF as u64;

/// The scene's name of the actor whose ragdoll is `key`.
fn ragdoll_key(key: u64) -> String {
    if key == PLAYER_BODY {
        crate::player_body::PLAYER_KEY.to_owned()
    } else {
        crate::adapt::actor_key(GlobalFormId(key))
    }
}

impl Rig {
    /// A rig over `world` with the player's feet at `feet`, held until
    /// the collision there is resident.
    pub fn new(world: CollisionWorld, cfg: PlayerConfig, feet: Vec3) -> Rig {
        let mut world = world;
        world.set_actor(PLAYER, feet, cfg.radius, cfg.height);
        let mut player = Player::new(cfg, feet).with_capsule(PLAYER);
        player.set_can_swim(true);
        Rig {
            world,
            player,
            clock: FixedStep::default(),
            mode: Mode::Walk,
            jump_pending: false,
            noclip: false,
            held_since: Some(Instant::now()),
            waits: Vec::new(),
            stalls: 0,
            stalled_since: None,
            max_hold: MAX_HOLD,
            lowest_below_ground: 0.0,
            step_times: std::collections::VecDeque::new(),
            frame_times: std::collections::VecDeque::new(),
            ragdolls_resting: Vec::new(),
            rested: Vec::new(),
            fallen: None,
            world_rate: 1.0,
            world_owed: 0.0,
        }
    }

    /// Changes how long a hold or a stall lasts at most (tests).
    pub fn set_max_hold(&mut self, d: Duration) {
        self.max_hold = d;
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn player(&self) -> &Player {
        &self.player
    }

    /// Whether the walking player swims.
    pub fn swimming(&self) -> bool {
        self.mode == Mode::Walk && self.player.swimming()
    }

    /// [`Player::set_speed_scale`].
    pub fn set_speed_scale(&mut self, scale: f32) {
        self.player.set_speed_scale(scale);
    }

    /// [`Player::set_gait_speeds`].
    pub fn set_gait_speeds(&mut self, speeds: Option<(sky_physics::Speeds, sky_physics::Speeds)>) {
        self.player.set_gait_speeds(speeds);
    }

    /// Whether deep water makes the player swim: not a dead one's body,
    /// nor one on furniture.
    pub fn set_can_swim(&mut self, on: bool) {
        self.player.set_can_swim(on);
    }

    /// Pushes the walking player with `velocity` (game units per second;
    /// a shout's push): see [`Player::knock`].
    pub fn knock(&mut self, velocity: Vec3) {
        if self.mode == Mode::Walk {
            self.player.knock(velocity);
        }
    }

    /// [`Player::dash`], for the walking player with its collision there.
    pub fn dash(&mut self, dir: Vec2, keys: &[(f32, f32)]) -> bool {
        self.mode == Mode::Walk && self.held_since.is_none() && self.player.dash(dir, keys)
    }

    /// Ends a dash under way.
    pub fn end_dash(&mut self) {
        self.player.end_dash();
    }

    /// The fall the walking player landed from since the last call (game
    /// units).
    pub fn take_fall(&mut self) -> Option<f32> {
        self.player.take_fall()
    }

    /// Drops the player's fall under way: it is the game left behind's.
    pub fn forget_fall(&mut self) {
        self.player.forget_fall();
    }

    /// Whether the player is waiting for collision after a spawn or a
    /// teleport.
    pub fn is_held(&self) -> bool {
        self.held_since.is_some()
    }

    /// Puts the feet at `feet` and holds the player until the collision
    /// there is resident (a load door, a fly-to-walk switch).
    pub fn teleport(&mut self, feet: Vec3) {
        self.jump_pending = false;
        self.player.teleport(feet);
        if self.mode == Mode::Walk && self.fallen.is_none() {
            let c = self.player.config();
            self.world.set_actor(PLAYER, feet, c.radius, c.height);
        }
        self.held_since = Some(Instant::now());
        // A stall of the place left behind says nothing about this one.
        self.stalled_since = None;
    }

    /// Moves the walking player by `delta` (horizontal, game units)
    /// through the collision world: an attack's root motion. Nothing
    /// while flying or held for collision.
    pub fn shove(&mut self, delta: Vec3) {
        if self.mode != Mode::Walk || self.held_since.is_some() {
            return;
        }
        self.player.shove(&mut self.world, delta, STEP);
    }

    /// Puts the feet at `feet` without waiting for collision (the player
    /// stays where it was: a killmove holds it in place).
    pub fn hold_at(&mut self, feet: Vec3) {
        self.jump_pending = false;
        self.player.teleport(feet);
        self.follow_player(feet);
    }

    /// As [`Rig::hold_at`], with the feet on the ground: the AI walks
    /// the player, which does not fall.
    pub fn stand_at(&mut self, feet: Vec3) {
        self.jump_pending = false;
        self.player.stand_at(feet);
        self.follow_player(feet);
    }

    /// The walking player's capsule goes to `feet`.
    fn follow_player(&mut self, feet: Vec3) {
        if self.mode == Mode::Walk {
            let c = self.player.config();
            self.world.set_actor(PLAYER, feet, c.radius, c.height);
        }
    }

    /// The console's `tcl`: the walking player goes where the movement
    /// keys and the look take him, without collision or gravity, and stays
    /// in the world (seen, and in the triggers). Off again, he stands and
    /// falls from where he is, once the collision there is resident.
    ///
    /// TODO(unverified): what the original does switched off inside a wall
    /// or under the ground; here the character controller is left to it.
    pub fn set_noclip(&mut self, on: bool) {
        if std::mem::replace(&mut self.noclip, on) && !on && self.mode == Mode::Walk {
            self.teleport(self.player.feet());
        }
    }

    /// Switches between walking and flying; walking starts at `feet`.
    pub fn set_mode(&mut self, mode: Mode, feet: Vec3) {
        let was = self.mode;
        self.mode = mode;
        if mode == Mode::Walk && was != Mode::Walk {
            self.teleport(feet);
        }
        if mode == Mode::Fly && was == Mode::Walk {
            // The free camera is not in the world: it triggers nothing,
            // leaves what the player was in and blocks no one.
            self.world.leave_all(PLAYER);
            self.world.remove_actor(PLAYER);
        }
    }

    /// The player's body falls, as a dead actor's does: a ragdoll of the
    /// skeleton `path` drawn at `xf`, from `pose` ([`CollisionWorld::add_actor_ragdoll`]),
    /// pushed by what killed it. Its capsule leaves the world and it moves
    /// no more until [`Rig::stand`].
    pub fn fall(&mut self, path: &str, xf: Mat4, pose: &dyn Fn(&str) -> Option<Mat4>) {
        self.fallen = Some(self.player.feet());
        self.world.leave_all(PLAYER);
        self.world.remove_actor(PLAYER);
        self.world
            .add_actor_ragdoll(PLAYER_BODY, path, xf, pose, Vec3::ZERO);
    }

    /// Where the player's feet were as it fell, while it lies.
    pub fn fallen(&self) -> Option<Vec3> {
        self.fallen
    }

    /// The fallen player stands again: its ragdoll goes, its capsule is
    /// back where its feet now are.
    pub fn stand(&mut self, scene: &mut dyn SceneSink) {
        if self.fallen.take().is_none() {
            return;
        }
        self.world.remove_ragdoll(PLAYER_BODY);
        self.ragdolls_resting.retain(|&k| k != PLAYER_BODY);
        scene.set_ragdoll(crate::player_body::PLAYER_KEY, None);
        if self.mode == Mode::Walk {
            let c = self.player.config();
            self.world
                .set_actor(PLAYER, self.player.feet(), c.radius, c.height);
        }
    }

    /// How many of the world's seconds pass in one of the player's: below
    /// 1 under Slow Time, which slows the world more than the player.
    pub fn set_world_rate(&mut self, rate: f32) {
        self.world_rate = if rate.is_finite() {
            rate.clamp(0.0, 1.0)
        } else {
            1.0
        };
        // At full rate the world keeps step with the player: a part left
        // over would put every pose drawn from now on ahead by it.
        if self.world_rate >= 1.0 {
            self.world_owed = 0.0;
        }
    }

    /// Runs the physics for a frame of `dt` seconds. `space_ready` says
    /// whether the cell under the player is loaded (the caller's streaming
    /// knows). Returns the feet position to draw. Never blocks.
    pub fn frame(&mut self, input: &MoveInput, dt: f32, space_ready: bool) -> Vec3 {
        let t = Instant::now();
        self.world.update(INSERT_BUDGET);
        self.world.set_focus(self.player.feet());
        let steps = self.clock.advance(dt);
        // Above 60 fps a frame may run no step: the press waits for one.
        let mut input = *input;
        input.jump |= std::mem::take(&mut self.jump_pending);
        self.jump_pending = input.jump && steps == 0;
        for _ in 0..steps {
            let s = Instant::now();
            // The world first: what it just got (insertions of this frame)
            // is in its queries before the player moves.
            self.world_owed += self.world_rate;
            if self.world_owed >= 1.0 {
                self.world_owed -= 1.0;
                self.world.step();
            }
            if self.mode == Mode::Walk {
                self.walk_step(&input, space_ready);
            }
            push_sample(&mut self.step_times, s.elapsed());
        }
        push_sample(&mut self.frame_times, t.elapsed());
        self.drawn_feet()
    }

    /// The feet as last drawn, between the last two steps: these move with
    /// the frames, where the player's own feet move a whole step at a time.
    pub fn drawn_feet(&self) -> Vec3 {
        self.player.feet_at(self.clock.alpha())
    }

    fn walk_step(&mut self, input: &MoveInput, space_ready: bool) {
        if self.fallen.is_some() {
            self.player.hold();
            return;
        }
        if self.noclip {
            (self.held_since, self.stalled_since) = (None, None);
            self.player.noclip_step(input, STEP);
            self.player.sense(&mut self.world);
            self.follow_player(self.player.feet());
            return;
        }
        let feet = self.player.feet();
        if let Some(since) = self.held_since {
            let resident = space_ready && self.world.resident_around(feet, RESIDENT_RADIUS);
            if !resident && since.elapsed() < self.max_hold {
                self.player.hold();
                return;
            }
            self.waits.push(since.elapsed());
            self.held_since = None;
        } else if !space_ready || !self.world.resident_around(feet, NEAR_RADIUS) {
            // Streaming fell behind the player: wait rather than fall, but
            // not forever (a space that never settles would freeze it).
            let since = *self.stalled_since.get_or_insert_with(Instant::now);
            if since.elapsed() < self.max_hold {
                self.stalls += 1;
                self.player.hold();
                return;
            }
        } else {
            self.stalled_since = None;
        }
        self.player.step(&mut self.world, input, STEP);
        self.player.sense(&mut self.world);
        let feet = self.player.feet();
        if self.player.grounded()
            && let Some(g) = self.world.fixed_ground_below(feet + Vec3::Z * 64.0, 256.0)
        {
            self.lowest_below_ground = self.lowest_below_ground.min(feet.z - g);
        }
    }

    /// Hands the scene the bodies that became simulated (their static
    /// instance goes) and the poses of those that moved, interpolated to
    /// the frame. Returns the poses, for the script runtime.
    pub fn sync(&mut self, scene: &mut dyn SceneSink) -> Vec<PoseUpdate> {
        // One call: each walks the whole scene.
        let promoted: Vec<(u64, String, Mat4)> = self
            .world
            .take_promoted()
            .into_iter()
            .map(|p| (p.key, p.model.to_string(), p.original))
            .collect();
        if !promoted.is_empty() {
            scene.remove_references(&promoted);
        }
        // The world's own place between its last two steps.
        let alpha = self.world_owed + self.clock.alpha() * self.world_rate;
        let updates = self.world.take_pose_updates(alpha.min(1.0));
        for u in &updates {
            // A jointed instance is drawn by its parts.
            scene.set_moving(u.draw, &u.model, u.transform);
        }
        // Severed heads a loaded save did not have are no longer drawn.
        for owner in self.world.take_dropped_heads() {
            scene.set_severed_head(&crate::adapt::actor_key(GlobalFormId(owner)), None);
        }
        // The ragdolls that move, and each once more as it comes to rest.
        self.rested.clear();
        let keys = self.world.ragdoll_keys();
        // After a load every one is drawn again, asleep or not.
        if self.world.take_reposed() {
            self.ragdolls_resting.clear();
        }
        self.ragdolls_resting.retain(|k| keys.contains(k));
        for key in keys {
            // A severed head (its actor's key with the bit set) goes with
            // its actor's body (out of the world).
            let owner = (key & HEAD_BIT != 0).then_some(key ^ HEAD_BIT);
            if let Some(owner) = owner
                && self.world.actor_feet(owner).is_none()
                && self.world.ragdoll(owner).is_none()
            {
                self.world.remove_ragdoll(key);
                scene.set_severed_head(&crate::adapt::actor_key(GlobalFormId(owner)), None);
                continue;
            }
            let resting = self.world.ragdoll_asleep(key);
            let was = self.ragdolls_resting.contains(&key);
            match (resting, was) {
                (true, true) => continue,
                (true, false) => {
                    self.ragdolls_resting.push(key);
                    if owner.is_none() && key != PLAYER_BODY {
                        self.rested.push(GlobalFormId(key));
                    }
                }
                // Woken (struck, or something fell on it): it moves again
                // and its next rest is pushed too.
                (false, true) => self.ragdolls_resting.retain(|&k| k != key),
                (false, false) => {}
            }
            if let Some(owner) = owner {
                if let Some(at) = self.world.head(owner) {
                    let actor = crate::adapt::actor_key(GlobalFormId(owner));
                    scene.set_severed_head(&actor, Some(at));
                }
                continue;
            }
            if let Some((names, bones)) = self.world.ragdoll_bones(key) {
                scene.set_ragdoll(&ragdoll_key(key), Some(BonePose { names, bones }));
            }
        }
        updates
    }

    /// The actors whose ragdolls came to rest in the last [`Rig::sync`].
    pub fn take_rested(&mut self) -> Vec<GlobalFormId> {
        std::mem::take(&mut self.rested)
    }

    /// Makes the head cut off `actor` a body where `at` puts it (its node
    /// to world, game units), thrown at `velocity`.
    pub fn add_head(&mut self, actor: GlobalFormId, at: Mat4, velocity: Vec3) -> bool {
        self.world.add_head(actor.0, at, velocity)
    }

    /// Pushes the ragdoll of `actor` (or the one it is about to get) by
    /// the blow that killed it, at `velocity` (game units a second) on
    /// the whole and landing at `at` (without one, on every body alike).
    pub fn push_corpse(&mut self, actor: GlobalFormId, velocity: Vec3, at: Option<Vec3>) {
        match at {
            Some(at) => self.world.strike_ragdoll(actor.0, velocity, at),
            None => self.world.push_ragdoll(actor.0, velocity),
        }
    }

    /// Where the corpse `actor`'s ragdoll lies: its pelvis (its first
    /// body), if it has one.
    pub fn corpse_at(&self, actor: GlobalFormId) -> Option<Vec3> {
        self.world.ragdoll_places(actor.0)?.first().copied()
    }

    /// Who entered or left a trigger volume since the last call.
    pub fn take_trigger_events(&mut self) -> Vec<TriggerEvent> {
        self.world.take_trigger_events()
    }

    /// Waits for resident collision that ended so far.
    pub fn waits(&self) -> &[Duration] {
        &self.waits
    }

    /// Steps the player was held after arriving because collision near it
    /// was still building.
    pub fn stalls(&self) -> u64 {
        self.stalls
    }

    /// How far below the ground under it a grounded player has been
    /// (0 or negative, game units). Loose things are not ground: the
    /// player walks over clutter lying about, some of it into its feet.
    pub fn lowest_below_ground(&self) -> f32 {
        self.lowest_below_ground
    }

    pub fn stats(&self) -> WorldStats {
        self.world.stats()
    }

    /// (p50, p99, max) of the fixed steps: player move plus world step.
    pub fn step_times(&self) -> (Duration, Duration, Duration) {
        percentiles(&self.step_times)
    }

    /// (p50, p99, max) of [`Rig::frame`]: shape insertion and the steps.
    pub fn frame_times(&self) -> (Duration, Duration, Duration) {
        percentiles(&self.frame_times)
    }

    /// A summary for the exit log.
    pub fn report(&self) -> String {
        let s = self.stats();
        let (p50, p99, max) = self.step_times();
        let (f50, f99, fmax) = self.frame_times();
        let mut w: Vec<Duration> = self.waits.clone();
        w.sort_unstable();
        format!(
            "physics: {} steps, step (player + world) p50 {p50:.2?} p99 {p99:.2?} max {max:.2?}, world step alone p50 {:.2?} p99 {:.2?}; per frame p50 {f50:.2?} p99 {f99:.2?} max {fmax:.2?}\n\
             bodies: {} instances, {} colliders, {} landscape cells; {} models ({} triangles, {} failed), build time {:.2?} on workers\n\
             clutter: {} simulated bodies, {} awake now, {} at most, {} trigger volumes\n\
             collision resident after spawn/teleport: {w:.2?}; stalled steps {}",
            s.steps,
            s.step_p50,
            s.step_p99,
            s.instances,
            s.colliders,
            s.terrain_cells,
            s.models_ready,
            s.triangles,
            s.model_failures,
            s.build_time,
            s.bodies,
            s.active_bodies,
            s.peak_active_bodies,
            s.sensors,
            self.stalls,
        )
    }
}

/// The player's move for the held keys, the camera's yaw and the jump
/// key: forward/back along the yaw, strafing to the right of it.
pub fn move_input(keys: &sky_render::MoveInput, yaw: f32, jump: bool) -> MoveInput {
    let axis = |pos: bool, neg: bool| f32::from(u8::from(pos)) - f32::from(u8::from(neg));
    let (sy, cy) = yaw.sin_cos();
    let forward = Vec2::new(cy, sy);
    let right = Vec2::new(sy, -cy);
    let wish = forward * axis(keys.forward, keys.back) + right * axis(keys.right, keys.left);
    MoveInput {
        wish: wish.normalize_or_zero(),
        facing: forward,
        gait: if keys.fast { Gait::Sprint } else { Gait::Run },
        jump,
        pitch: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::RecordingScene;

    #[test]
    fn move_input_follows_the_camera_yaw() {
        let keys = sky_render::MoveInput {
            forward: true,
            ..Default::default()
        };
        let m = move_input(&keys, std::f32::consts::FRAC_PI_2, false);
        assert!((m.wish - Vec2::Y).length() < 1e-5);
        assert!((m.facing - Vec2::Y).length() < 1e-5);
        let keys = sky_render::MoveInput {
            right: true,
            fast: true,
            ..Default::default()
        };
        let m = move_input(&keys, 0.0, true);
        assert!((m.wish - Vec2::new(0.0, -1.0)).length() < 1e-5);
        assert_eq!(m.gait, Gait::Sprint);
        assert!(m.jump);
    }

    #[test]
    fn terrain_heights_round_trip_through_the_drawn_mesh() {
        use sky_render::terrain::{TerrainInput, TerrainQuadInput, TerrainTexture, build_terrain};
        let heights: Vec<f32> = (0..33 * 33).map(|i| i as f32).collect();
        let tex = TerrainQuadInput {
            base: TerrainTexture {
                diffuse: "d.dds".into(),
                normal: None,
            },
            layers: Vec::new(),
            hidden: false,
        };
        let hidden = TerrainQuadInput {
            hidden: true,
            ..tex.clone()
        };
        let mesh = build_terrain(&TerrainInput {
            origin: Vec2::new(-4096.0, 8192.0),
            heights: heights.clone(),
            normals: None,
            colors: None,
            quadrants: [tex.clone(), hidden, tex.clone(), tex],
        });
        let (origin, h) = terrain_heights(&mesh).unwrap();
        assert_eq!(origin, Vec2::new(-4096.0, 8192.0));
        assert_eq!(h, heights, "a hidden quadrant keeps its heights");
        assert_eq!(terrain_hidden(&mesh), [false, true, false, false]);
    }

    fn empty_world() -> CollisionWorld {
        CollisionWorld::new(
            Arc::new(|p: &str| Err(format!("{p}: none"))),
            1,
            LayerMask::CHARACTER_DEFAULT,
        )
    }

    #[test]
    fn sink_mirrors_instances_and_removes_counted_copies() {
        let mut scene = RecordingScene::default();
        let mut world = empty_world();
        let xf = Mat4::from_translation(Vec3::X);
        let inst = Instance {
            alternate: None,
            water: None,
            actor: None,
            model: "meshes/a.nif".into(),
            transform: xf,
            emittance: None,
            still: false,
        };
        {
            let mut sink = PhysicsSink {
                scene: &mut scene,
                world: Some(&mut world),
            };
            sink.add_instances(vec![inst.clone(), inst.clone()]);
            // Remove one of the two copies.
            let mut left = 1;
            sink.retain_instances(&mut |_, _| {
                if left > 0 {
                    left -= 1;
                    false
                } else {
                    true
                }
            });
        }
        assert_eq!(world.stats().instances, 1);
    }

    /// A trigger box (`XPRM`) of a prefetched space is collision only:
    /// the collision world builds it ahead, the scene never loads it (it
    /// has no file: every one counted as a failed model, #171).
    #[test]
    fn prefetched_primitives_go_to_the_collision_world_not_the_scene() {
        let mut scene = RecordingScene::default();
        let mut world = empty_world();
        let trigger = "primitive:box:130,25.3,75.5:49".to_owned();
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut world),
        }
        .set_prefetch(
            vec!["meshes/a.nif".into(), trigger.clone()],
            vec!["textures/a.dds".into()],
        );
        assert_eq!(scene.prefetch.0, vec!["meshes/a.nif".to_owned()]);
        assert_eq!(scene.prefetch.1, vec!["textures/a.dds".to_owned()]);
        let s = world.stats();
        assert_eq!(s.models_ready + s.models_pending + s.model_failures, 2);
        assert!(world.knows_model(&trigger), "the trigger box is built");
        assert!(world.knows_model("meshes/a.nif"));
        assert!(!world.knows_model("meshes/b.nif"));
        // Without a collision world as well.
        let mut scene = RecordingScene::default();
        PhysicsSink {
            scene: &mut scene,
            world: None,
        }
        .set_prefetch(vec!["primitive:sphere:64:12".into()], Vec::new());
        assert!(scene.prefetch.0.is_empty());
    }

    #[test]
    fn rig_holds_the_player_until_the_space_is_ready() {
        let mut world = empty_world();
        world.add_terrain(
            1,
            Vec2::new(-2048.0, -2048.0),
            vec![0.0; 33 * 33],
            [false; 4],
        );
        let mut rig = Rig::new(world, PlayerConfig::default(), Vec3::new(0.0, 0.0, 100.0));
        let idle = MoveInput::default();
        for _ in 0..30 {
            rig.frame(&idle, STEP, false);
        }
        assert!(rig.is_held());
        assert_eq!(rig.player().feet().z, 100.0);
        assert!(rig.world.settle(Duration::from_secs(5)));
        for _ in 0..120 {
            rig.frame(&idle, STEP, true);
        }
        assert!(!rig.is_held());
        assert_eq!(rig.waits().len(), 1);
        let z = rig.player().feet().z;
        assert!(z.abs() < 2.0, "landed on the landscape: {z}");
        assert!(rig.lowest_below_ground() > -1.0);
    }

    /// A source with a 0.5 m cube of 5 kg on the clutter layer, a 2 m
    /// static box and a wide floor.
    fn clutter_source() -> ModelSource {
        use sky_physics::testutil::{Body, NifWriter};
        Arc::new(|p: &str| {
            let mut w = NifWriter::new();
            w.node(&[], 1, [0.0; 3], 1.0);
            w.collision_object(0, 2);
            match p {
                "meshes/clutter.nif" => {
                    w.block("bhkRigidBody", Body::new(3, 4, 5.0, 1).bytes());
                    w.box_shape([0.25, 0.25, 0.25], 0.0);
                }
                "meshes/box.nif" => {
                    w.block("bhkRigidBody", Body::new(3, 1, 0.0, 7).bytes());
                    w.box_shape([1.0, 1.0, 1.0], 0.0);
                }
                "meshes/floor.nif" => {
                    w.block("bhkRigidBody", Body::new(3, 1, 0.0, 7).bytes());
                    w.box_shape([50.0, 50.0, 1.0], 0.0);
                }
                _ => return Err(format!("{p}: none")),
            }
            Ok(w.bytes())
        })
    }

    fn clutter_rig() -> Rig {
        let mut world = CollisionWorld::new(clutter_source(), 1, LayerMask::CHARACTER_DEFAULT);
        // Top at z = 0.
        world.add_instance(
            "meshes/floor.nif",
            Mat4::from_translation(Vec3::new(0.0, 0.0, -sky_physics::HAVOK_SCALE)),
        );
        Rig::new(world, PlayerConfig::default(), Vec3::new(5000.0, 0.0, 0.0))
    }

    fn crate_at(z: f32) -> (u64, Instance) {
        (
            7,
            Instance {
                alternate: None,
                water: None,
                actor: None,
                model: "meshes/clutter.nif".into(),
                transform: Mat4::from_translation(Vec3::new(0.0, 0.0, z)),
                emittance: None,
                still: false,
            },
        )
    }

    /// Slow Time ends between two of the world's steps: what falls is drawn
    /// where it would be without it, not ahead by the part left over.
    #[test]
    fn nothing_is_left_over_of_a_slowed_world() {
        let drawn = |slowed: bool| {
            let mut rig = clutter_rig();
            let mut scene = RecordingScene::default();
            let (key, inst) = crate_at(2000.0);
            PhysicsSink {
                scene: &mut scene,
                world: Some(&mut rig.world),
            }
            .add_references(vec![(key, inst)]);
            assert!(rig.world.settle(Duration::from_secs(5)));
            if slowed {
                // Half a step owed, before anything moves.
                rig.set_world_rate(0.5);
                rig.frame(&MoveInput::default(), STEP, true);
                rig.set_world_rate(1.0);
            }
            assert!(rig.world.activate(key));
            for _ in 0..10 {
                rig.frame(&MoveInput::default(), STEP, true);
            }
            rig.sync(&mut scene);
            scene.moving[&key].1.w_axis.z
        };
        assert_eq!(drawn(true), drawn(false));
    }

    fn actor_at(dead: bool, x: f32) -> Instance {
        Instance {
            alternate: None,
            water: None,
            model: format!("actors/{x}"),
            transform: Mat4::from_scale_rotation_translation(
                Vec3::splat(1.5),
                glam::Quat::from_rotation_z(1.0),
                Vec3::new(x, 0.0, 10.0),
            ),
            actor: Some(Arc::new(sky_render::ActorRecipe {
                dead,
                ..Default::default()
            })),
            emittance: None,
            still: false,
        }
    }

    /// A fallen player has no capsule, also once a script moved him; he
    /// gets one where he is when he stands.
    #[test]
    fn a_fallen_player_has_no_capsule_until_he_stands() {
        let mut rig = clutter_rig();
        let mut scene = RecordingScene::default();
        rig.stand(&mut scene);
        assert!(rig.world.actor_feet(PLAYER).is_some());
        rig.fall("meshes/none.nif", Mat4::IDENTITY, &|_| None);
        assert!(rig.fallen().is_some());
        assert_eq!(rig.world.actor_feet(PLAYER), None);
        let moved = Vec3::new(400.0, 0.0, 10.0);
        rig.teleport(moved);
        assert_eq!(rig.world.actor_feet(PLAYER), None);
        assert_ne!(rig.fallen(), Some(rig.player().feet()), "seen as moved");
        rig.stand(&mut scene);
        assert_eq!(
            (rig.fallen(), rig.world.actor_feet(PLAYER)),
            (None, Some(moved))
        );
    }

    /// A save from before a beheading loaded in the same space: the
    /// living actor's severed head (it has a capsule, so it is kept
    /// otherwise) goes and is no longer drawn.
    #[test]
    fn a_load_drops_a_living_actors_severed_head() {
        let mut rig = clutter_rig();
        let mut scene = RecordingScene::default();
        rig.world
            .set_actor(0x10, Vec3::new(100.0, 0.0, 10.0), 20.0, 120.0);
        assert!(rig.add_head(
            GlobalFormId(0x10),
            Mat4::from_translation(Vec3::new(100.0, 0.0, 120.0)),
            Vec3::ZERO
        ));
        rig.sync(&mut scene);
        assert!(rig.world.head(0x10).is_some(), "its owner stands");
        rig.world.restore_ragdolls(Vec::new());
        rig.sync(&mut scene);
        assert!(rig.world.head(0x10).is_none());
        let key = crate::adapt::actor_key(GlobalFormId(0x10));
        assert_eq!(
            scene.severed_heads.get(&key),
            Some(&None),
            "no longer drawn"
        );
    }

    #[test]
    fn living_actors_get_capsules_the_dead_none() {
        let mut rig = clutter_rig();
        let mut scene = RecordingScene::default();
        let (alive, dead) = (actor_at(false, 100.0), actor_at(true, 300.0));
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        }
        .add_references(vec![(0x10, alive.clone()), (0x11, dead)]);
        assert_eq!(
            rig.world.actor_feet(0x10),
            Some(Vec3::new(100.0, 0.0, 10.0))
        );
        let r = rig.world.actor_radius(0x10).expect("radius");
        assert!((r - 22.0 * 1.5).abs() < 1e-3, "scaled: {r}");
        assert_eq!(rig.world.actor_feet(0x11), None, "a corpse is walked over");
        assert_eq!(scene.instances.len(), 2, "both drawn");
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        }
        .remove_references(&[(0x10, alive.model, alive.transform)]);
        assert_eq!(rig.world.actor_feet(0x10), None);
    }

    #[test]
    fn the_walking_player_has_a_capsule_the_free_camera_none() {
        let mut rig = clutter_rig();
        assert_eq!(
            rig.world.actor_feet(PLAYER),
            Some(Vec3::new(5000.0, 0.0, 0.0))
        );
        rig.set_mode(Mode::Fly, Vec3::ZERO);
        assert_eq!(rig.world.actor_feet(PLAYER), None);
        rig.set_mode(Mode::Walk, Vec3::new(10.0, 0.0, 5.0));
        assert_eq!(
            rig.world.actor_feet(PLAYER),
            Some(Vec3::new(10.0, 0.0, 5.0))
        );
        rig.teleport(Vec3::new(20.0, 0.0, 5.0));
        assert_eq!(
            rig.world.actor_feet(PLAYER),
            Some(Vec3::new(20.0, 0.0, 5.0))
        );
    }

    #[test]
    fn a_referenced_body_is_drawn_by_its_pose_and_removed_by_its_key() {
        let mut rig = clutter_rig();
        let mut scene = RecordingScene::default();
        let (key, inst) = crate_at(200.0);
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        }
        .add_references(vec![(key, inst.clone())]);
        assert!(scene.keyed.contains(&key));
        assert!(rig.world.settle(Duration::from_secs(5)));
        // Placed bodies stay fixed and drawn as placed until pushed.
        assert!(rig.sync(&mut scene).is_empty());
        assert!(!scene.instances.is_empty());
        // Pushed: the static instance leaves the scene, the pose overlay
        // takes over.
        assert!(rig.world.activate(key));
        let poses = rig.sync(&mut scene);
        assert!(scene.instances.is_empty());
        assert_eq!(poses.len(), 1);
        for _ in 0..30 {
            rig.frame(&MoveInput::default(), STEP, true);
        }
        let poses = rig.sync(&mut scene);
        assert_eq!(poses.len(), 1);
        let (model, xf) = &scene.moving[&key];
        assert_eq!(model, "meshes/clutter.nif");
        assert!(xf.w_axis.z < 200.0, "falling: {}", xf.w_axis.z);
        assert_eq!(xf.w_axis.z, poses[0].transform.w_axis.z);
        // Removed by key: the overlay goes, and the scene's static
        // instance (already gone) is not looked for.
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        }
        .remove_references(&[(key, inst.model, inst.transform)]);
        assert!(scene.moving.is_empty() && scene.keyed.is_empty());
        assert_eq!(rig.stats().bodies, 0);
        assert!(rig.sync(&mut scene).is_empty());
    }

    #[test]
    fn a_primitive_reference_has_a_trigger_volume_and_is_not_drawn() {
        let mut rig = clutter_rig();
        let mut scene = RecordingScene::default();
        let (key, inst) = crate_at(200.0);
        let prim = Instance {
            model: "primitive:box:64,64,64:12".into(),
            ..inst.clone()
        };
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        }
        .add_references(vec![(key + 1, prim), (key, inst)]);
        assert!(rig.world.settle(Duration::from_secs(5)));
        assert_eq!(rig.world.stats().sensors, 1);
        assert!(scene.keyed.contains(&key));
        assert!(!scene.keyed.contains(&(key + 1)));
    }

    #[test]
    fn the_bodies_promoted_in_a_frame_leave_the_scene_in_one_scan() {
        let mut rig = clutter_rig();
        let mut scene = RecordingScene::default();
        let mut refs = Vec::new();
        for k in 0..5u64 {
            let (_, mut inst) = crate_at(200.0);
            inst.transform = Mat4::from_translation(Vec3::new(k as f32 * 100.0, 0.0, 200.0));
            refs.push((k, inst));
        }
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        }
        .add_references(refs);
        assert!(rig.world.settle(Duration::from_secs(5)));
        rig.world.activate_all();
        // Spread over steps: these few wake in the first.
        rig.world.step();
        rig.sync(&mut scene);
        assert!(scene.instances.is_empty());
        // Each call of the real scene walks every instance it has.
        assert_eq!(scene.removal_calls, 1);
    }

    #[test]
    fn a_removal_before_the_body_was_announced_takes_the_static_instance() {
        let mut rig = clutter_rig();
        let mut scene = RecordingScene::default();
        let (key, inst) = crate_at(200.0);
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        }
        .add_references(vec![(key, inst.clone())]);
        assert!(rig.world.settle(Duration::from_secs(5)));
        // Never synced: the scene still lists the static copy.
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        }
        .remove_references(&[(key, inst.model, inst.transform)]);
        assert!(scene.instances.is_empty());
        assert!(scene.moving.is_empty());
    }

    #[test]
    fn anonymous_bodies_leave_with_retain_instances() {
        let mut rig = clutter_rig();
        let mut scene = RecordingScene::default();
        let (_, inst) = crate_at(200.0);
        let other = Instance {
            alternate: None,
            water: None,
            actor: None,
            model: "meshes/box.nif".into(),
            transform: Mat4::from_translation(Vec3::new(900.0, 0.0, 0.0)),
            emittance: None,
            still: false,
        };
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        }
        .add_instances(vec![inst, other]);
        assert!(rig.world.settle(Duration::from_secs(5)));
        rig.world.activate_all();
        rig.sync(&mut scene);
        for _ in 0..10 {
            rig.frame(&MoveInput::default(), STEP, true);
        }
        rig.sync(&mut scene);
        assert_eq!(scene.moving.len(), 1);
        assert_eq!(scene.instances.len(), 1, "the static box stays");
        // Keep the box only.
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        }
        .retain_instances(&mut |m, _| m == "meshes/box.nif");
        assert!(scene.moving.is_empty());
        assert_eq!(rig.stats().bodies, 0);
        // The floor and the box.
        assert_eq!(rig.stats().instances, 2);
    }

    #[test]
    fn the_sink_switches_collision_on_the_world_and_the_scene() {
        let mut rig = clutter_rig();
        let mut scene = RecordingScene::default();
        let inst = Instance {
            alternate: None,
            water: None,
            actor: None,
            model: "meshes/box.nif".into(),
            transform: Mat4::from_translation(Vec3::new(900.0, 0.0, 0.0)),
            emittance: None,
            still: false,
        };
        let mut sink = PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        };
        sink.add_references(vec![(4, inst)]);
        sink.set_collision_enabled(4, false);
        assert_eq!(scene.collision.get(&4), Some(&false));
        assert!(rig.world.settle(Duration::from_secs(5)));
        let probe = Vec3::new(900.0, 0.0, 500.0);
        // Only the floor is there to stand on.
        let ground = rig.world.ground_below(probe, 1000.0).expect("floor");
        assert!(ground.abs() < 0.5, "{ground}");
    }

    #[test]
    fn walking_waits_for_collision_that_fell_behind_but_not_forever() {
        let mut rig = Rig::new(
            empty_world(),
            PlayerConfig::default(),
            Vec3::new(0.0, 0.0, 100.0),
        );
        rig.set_max_hold(Duration::from_millis(40));
        let idle = MoveInput::default();
        // Arrive: nothing to wait for.
        for _ in 0..5 {
            rig.frame(&idle, STEP, true);
        }
        assert!(!rig.is_held());
        let z = rig.player().feet().z;
        // The cell under the player is not loaded: it waits...
        for _ in 0..10 {
            rig.frame(&idle, STEP, false);
        }
        assert_eq!(rig.player().feet().z, z);
        assert!(rig.stalls() > 0);
        // ... until the limit, then walks (falls) on.
        std::thread::sleep(Duration::from_millis(60));
        for _ in 0..10 {
            rig.frame(&idle, STEP, false);
        }
        assert!(rig.player().feet().z < z, "gave up waiting");
        // Resident again: the next stall waits afresh.
        for _ in 0..3 {
            rig.frame(&idle, STEP, true);
        }
        let z = rig.player().feet().z;
        for _ in 0..5 {
            rig.frame(&idle, STEP, false);
        }
        assert_eq!(rig.player().feet().z, z);
    }

    /// Above 60 fps most frames run no step.
    #[test]
    fn a_jump_pressed_in_a_frame_without_a_step_is_made() {
        let mut world = empty_world();
        world.add_terrain(
            1,
            Vec2::new(-2048.0, -2048.0),
            vec![0.0; 33 * 33],
            [false; 4],
        );
        assert!(world.settle(Duration::from_secs(5)));
        let mut rig = Rig::new(world, PlayerConfig::default(), Vec3::new(0.0, 0.0, 10.0));
        let idle = MoveInput::default();
        for _ in 0..60 {
            rig.frame(&idle, STEP, true);
        }
        assert!(rig.player().grounded());
        let jump = MoveInput { jump: true, ..idle };
        rig.frame(&jump, STEP / 3.0, true);
        for _ in 0..12 {
            rig.frame(&idle, STEP / 3.0, true);
        }
        assert!(rig.player().feet().z > 10.0, "{}", rig.player().feet());
    }

    #[test]
    fn a_teleport_forgets_a_stall_that_had_timed_out() {
        let mut rig = Rig::new(
            empty_world(),
            PlayerConfig::default(),
            Vec3::new(0.0, 0.0, 100.0),
        );
        rig.set_max_hold(Duration::from_millis(40));
        let idle = MoveInput::default();
        for _ in 0..5 {
            rig.frame(&idle, STEP, true);
        }
        // A stall that ran out of patience.
        for _ in 0..3 {
            rig.frame(&idle, STEP, false);
        }
        std::thread::sleep(Duration::from_millis(60));
        rig.frame(&idle, STEP, false);
        // A load door: the held player waits out its own hold first, and
        // then the stall of the new place waits afresh.
        rig.teleport(Vec3::new(0.0, 0.0, 100.0));
        std::thread::sleep(Duration::from_millis(60));
        rig.frame(&idle, STEP, false);
        let z = rig.player().feet().z;
        rig.frame(&idle, STEP, false);
        assert_eq!(rig.player().feet().z, z, "waits for the new place too");
    }

    #[test]
    fn switching_to_the_free_camera_leaves_the_triggers_the_player_was_in() {
        use sky_physics::testutil::{Body, NifWriter};
        let source: ModelSource = Arc::new(|p: &str| {
            if p != "meshes/zone.nif" {
                return Err(format!("{p}: none"));
            }
            let mut w = NifWriter::new();
            w.node(&[], 1, [0.0; 3], 1.0);
            w.collision_object(0, 2);
            w.block("bhkRigidBody", Body::new(3, 12, 0.0, 7).bytes());
            w.box_shape([3.0, 3.0, 3.0], 0.0);
            Ok(w.bytes())
        });
        let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
        world.add_reference(9, "meshes/zone.nif", Mat4::from_translation(Vec3::ZERO));
        assert!(world.settle(Duration::from_secs(5)));
        let mut rig = Rig::new(world, PlayerConfig::default(), Vec3::new(0.0, 0.0, 10.0));
        rig.frame(&MoveInput::default(), STEP, true);
        rig.frame(&MoveInput::default(), STEP, true);
        let events = rig.take_trigger_events();
        assert!(
            events.iter().any(|e| e.trigger == 9 && e.entered),
            "{events:?}"
        );
        rig.set_mode(Mode::Fly, Vec3::ZERO);
        let events = rig.take_trigger_events();
        assert_eq!(
            events,
            vec![TriggerEvent {
                trigger: 9,
                occupant: PLAYER,
                entered: false
            }]
        );
    }

    #[test]
    fn fly_mode_leaves_the_player_alone() {
        let mut rig = Rig::new(empty_world(), PlayerConfig::default(), Vec3::ZERO);
        rig.set_mode(Mode::Fly, Vec3::ZERO);
        rig.frame(&MoveInput::default(), 0.5, true);
        assert_eq!(rig.player().feet(), Vec3::ZERO);
        rig.set_mode(Mode::Walk, Vec3::new(5.0, 0.0, 0.0));
        assert!(rig.is_held());
        assert_eq!(rig.player().feet().x, 5.0);
    }
}
