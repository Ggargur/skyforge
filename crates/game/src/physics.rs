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
//! as settled) would otherwise freeze the player.

use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_physics::{
    CollisionWorld, FixedStep, Gait, LayerMask, ModelSource, MoveInput, Movement, Player,
    PlayerConfig, STEP, WorldStats,
};
use sky_render::terrain::{QUAD_GRID, TerrainMesh, quadrant_origin};
use sky_render::{Aabb, Instance, WaterPlane};
use sky_vfs::Vfs;
use sky_world::World;

use crate::sink::SceneSink;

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
const SPRINTING_MT: u32 = 0x0003_4D9C;
/// `L_CHARCONTROLLER`'s layer index (`COLL` `BNAM`).
const CHAR_CONTROLLER: u32 = 30;

/// Reads models through the VFS, for the collision loader.
pub fn vfs_source(vfs: Arc<Vfs>) -> ModelSource {
    Arc::new(move |path: &str| {
        vfs.read(path)
            .map(|b| b.into_owned())
            .map_err(|e| format!("{path}: {e}"))
    })
}

fn subrecords(world: &World<'_>, id: GlobalFormId) -> Vec<([u8; 4], Vec<u8>)> {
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

fn u32_at(d: &[u8], i: usize) -> Option<u32> {
    d.get(i * 4..i * 4 + 4)
        .and_then(|b| b.try_into().ok())
        .map(u32::from_le_bytes)
}

fn f32_at(d: &[u8], i: usize) -> Option<f32> {
    u32_at(d, i).map(f32::from_bits)
}

/// The layers the character controller collides with: the `CNAM` list of
/// the `COLL` record whose `BNAM` is `L_CHARCONTROLLER` (30), as layer
/// indices. `None` when the load order has no such record.
pub fn character_layers(world: &World<'_>) -> Option<LayerMask> {
    let colls = world.ids_with_signature(*b"COLL");
    let mut index_of = std::collections::HashMap::new();
    let mut row = None;
    for id in &colls {
        let subs = subrecords(world, *id);
        let bnam = subs
            .iter()
            .find(|(s, _)| s == b"BNAM")
            .and_then(|(_, d)| u32_at(d, 0));
        let Some(bnam) = bnam else { continue };
        index_of.insert(*id, bnam);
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
    let row = row?;
    let layers: Vec<u8> = row
        .iter()
        .filter_map(|id| index_of.get(id))
        .filter_map(|&i| u8::try_from(i).ok())
        .collect();
    Some(LayerMask::of(&layers))
}

/// Forward walk and run of a movement type's `SPED` (floats 4 and 5).
fn forward_speeds(world: &World<'_>, local: u32) -> Option<(f32, f32)> {
    let subs = subrecords(world, GlobalFormId::new(0, local));
    let sped = subs.iter().find(|(s, _)| s == b"SPED")?;
    Some((f32_at(&sped.1, 4)?, f32_at(&sped.1, 5)?))
}

/// A float game setting by editor ID.
pub fn game_setting_f32(world: &World<'_>, edid: &str) -> Option<f32> {
    for id in world.ids_with_signature(*b"GMST") {
        let subs = subrecords(world, id);
        let Some(name) = subs.iter().find(|(s, _)| s == b"EDID") else {
            continue;
        };
        if name.1.split(|&c| c == 0).next() == Some(edid.as_bytes()) {
            return subs
                .iter()
                .find(|(s, _)| s == b"DATA")
                .and_then(|(_, d)| f32_at(d, 0));
        }
    }
    None
}

/// The player's speeds and jump from the load order: `NPC_Default_MT`
/// walk and run, `NPC_Sprinting_MT` run, `fJumpHeightMin`; the vanilla
/// values ([`Movement::default`]) for whatever is missing.
pub fn movement(world: &World<'_>) -> Movement {
    let mut m = Movement::default();
    if let Some((walk, run)) = forward_speeds(world, DEFAULT_MT) {
        m.walk = walk;
        m.run = run;
    }
    if let Some((_, sprint)) = forward_speeds(world, SPRINTING_MT) {
        m.sprint = sprint;
    }
    if let Some(j) = game_setting_f32(world, "fJumpHeightMin") {
        m.jump_height = j;
    }
    m
}

/// What the physics reads from the load order (on the setup worker).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsData {
    /// Layers the character controller collides with.
    pub layers: LayerMask,
    pub movement: Movement,
}

impl PhysicsData {
    /// Reads [`character_layers`] and [`movement`], with the vanilla
    /// values for whatever the load order lacks.
    pub fn read(world: &World<'_>) -> PhysicsData {
        PhysicsData {
            layers: character_layers(world).unwrap_or(LayerMask::CHARACTER_DEFAULT),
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

fn matrix_bits(m: &Mat4) -> [u32; 16] {
    m.to_cols_array().map(f32::to_bits)
}

/// A [`SceneSink`] that also keeps a [`CollisionWorld`] in step with what
/// the scene shows: instances, landscape and prefetched models.
pub struct PhysicsSink<'a> {
    pub scene: &'a mut dyn SceneSink,
    /// `None` passes everything to the scene alone (no walking player).
    pub world: Option<&'a mut CollisionWorld>,
}

impl SceneSink for PhysicsSink<'_> {
    fn add_instances(&mut self, instances: Vec<Instance>) {
        if let Some(w) = self.world.as_deref_mut() {
            for i in &instances {
                w.add_instance(&i.model, i.transform);
            }
        }
        self.scene.add_instances(instances);
    }

    fn retain_instances(&mut self, keep: &mut dyn FnMut(&str, &Mat4) -> bool) {
        // `keep` may count (remove n copies), so it runs once, over the
        // scene; the world drops the same multiset.
        let mut removed: std::collections::HashMap<(String, [u32; 16]), usize> =
            std::collections::HashMap::new();
        self.scene.retain_instances(&mut |m, xf| {
            let k = keep(m, xf);
            if !k {
                *removed.entry((m.to_owned(), matrix_bits(xf))).or_default() += 1;
            }
            k
        });
        let Some(world) = self.world.as_deref_mut() else {
            return;
        };
        if removed.is_empty() {
            return;
        }
        world.retain_instances(
            |m, xf| match removed.get_mut(&(m.to_owned(), matrix_bits(xf))) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    false
                }
                _ => true,
            },
        );
    }

    fn add_terrain(&mut self, key: u64, mesh: TerrainMesh) {
        if let Some(w) = self.world.as_deref_mut()
            && let Some((origin, heights)) = terrain_heights(&mesh)
        {
            w.add_terrain(key, origin, heights);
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
        self.scene.add_water(key, plane);
    }

    fn remove_water(&mut self, key: u64) {
        self.scene.remove_water(key);
    }

    fn model_bounds(&self, model: &str) -> Option<Aabb> {
        self.scene.model_bounds(model)
    }

    fn ray_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        self.scene.ray_hit(model, xf, origin, dir)
    }

    fn has_triangles(&self, model: &str) -> bool {
        self.scene.has_triangles(model)
    }

    fn set_prefetch(&mut self, models: Vec<String>, textures: Vec<String>) {
        if let Some(w) = self.world.as_deref_mut() {
            w.prefetch(&models);
        }
        self.scene.set_prefetch(models, textures);
    }

    fn prefetch_pending(&self) -> usize {
        self.scene.prefetch_pending()
    }
}

/// Walking (collision, gravity) or flying (the free camera).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Walk,
    Fly,
}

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
    /// Since when the player waits for collision (spawn, teleport).
    held_since: Option<Instant>,
    /// Waits that ended: how long from the spawn or teleport until the
    /// collision around the player was resident.
    waits: Vec<Duration>,
    /// Steps held after arrival because collision near the player was
    /// still building (streaming fell behind).
    stalls: u64,
    /// Lowest the feet went below the ground under them (game units).
    lowest_below_ground: f32,
    /// Player move plus world step, per fixed step.
    step_times: std::collections::VecDeque<Duration>,
    /// Everything [`Rig::frame`] does, per frame.
    frame_times: std::collections::VecDeque<Duration>,
}

impl Rig {
    /// A rig over `world` with the player's feet at `feet`, held until
    /// the collision there is resident.
    pub fn new(world: CollisionWorld, cfg: PlayerConfig, feet: Vec3) -> Rig {
        Rig {
            world,
            player: Player::new(cfg, feet),
            clock: FixedStep::default(),
            mode: Mode::Walk,
            held_since: Some(Instant::now()),
            waits: Vec::new(),
            stalls: 0,
            lowest_below_ground: 0.0,
            step_times: std::collections::VecDeque::new(),
            frame_times: std::collections::VecDeque::new(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn player(&self) -> &Player {
        &self.player
    }

    /// Whether the player is waiting for collision after a spawn or a
    /// teleport.
    pub fn is_held(&self) -> bool {
        self.held_since.is_some()
    }

    /// Puts the feet at `feet` and holds the player until the collision
    /// there is resident (a load door, a fly-to-walk switch).
    pub fn teleport(&mut self, feet: Vec3) {
        self.player.teleport(feet);
        self.held_since = Some(Instant::now());
    }

    /// Switches between walking and flying; walking starts at `feet`.
    pub fn set_mode(&mut self, mode: Mode, feet: Vec3) {
        if mode == Mode::Walk && self.mode != Mode::Walk {
            self.teleport(feet);
        }
        self.mode = mode;
    }

    /// Runs the physics for a frame of `dt` seconds. `space_ready` says
    /// whether the cell under the player is loaded (the caller's streaming
    /// knows). Returns the feet position to draw. Never blocks.
    pub fn frame(&mut self, input: &MoveInput, dt: f32, space_ready: bool) -> Vec3 {
        let t = Instant::now();
        self.world.update(INSERT_BUDGET);
        let steps = self.clock.advance(dt);
        for _ in 0..steps {
            let s = Instant::now();
            if self.mode == Mode::Walk {
                self.walk_step(input, space_ready);
            }
            self.world.step();
            push_sample(&mut self.step_times, s.elapsed());
        }
        push_sample(&mut self.frame_times, t.elapsed());
        self.player.feet_at(self.clock.alpha())
    }

    fn walk_step(&mut self, input: &MoveInput, space_ready: bool) {
        let feet = self.player.feet();
        if let Some(since) = self.held_since {
            let resident = space_ready && self.world.resident_around(feet, RESIDENT_RADIUS);
            if !resident && since.elapsed() < MAX_HOLD {
                self.player.hold();
                return;
            }
            self.waits.push(since.elapsed());
            self.held_since = None;
        } else if !space_ready || !self.world.resident_around(feet, NEAR_RADIUS) {
            // Streaming fell behind the player: wait rather than fall.
            self.stalls += 1;
            self.player.hold();
            return;
        }
        self.player.step(&self.world, input, STEP);
        let feet = self.player.feet();
        if self.player.grounded()
            && let Some(g) = self.world.ground_below(feet + Vec3::Z * 64.0, 256.0)
        {
            self.lowest_below_ground = self.lowest_below_ground.min(feet.z - g);
        }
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
    /// (0 or negative, game units).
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
        gait: if keys.fast { Gait::Sprint } else { Gait::Run },
        jump,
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
        };
        let mesh = build_terrain(&TerrainInput {
            origin: Vec2::new(-4096.0, 8192.0),
            heights: heights.clone(),
            normals: None,
            colors: None,
            quadrants: [tex.clone(), tex.clone(), tex.clone(), tex],
        });
        let (origin, h) = terrain_heights(&mesh).unwrap();
        assert_eq!(origin, Vec2::new(-4096.0, 8192.0));
        assert_eq!(h, heights);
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
            model: "meshes/a.nif".into(),
            transform: xf,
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

    #[test]
    fn rig_holds_the_player_until_the_space_is_ready() {
        let mut world = empty_world();
        world.add_terrain(1, Vec2::new(-2048.0, -2048.0), vec![0.0; 33 * 33]);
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
