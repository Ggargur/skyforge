//! What a blow leaves where it lands: the spray of its impact's effect
//! model and the decal (blood on the ground and the walls).
//!
//! # Model (xEdit TES5 `IPCT`/`DODT`, NifSkope `NiPSysEmitter`)
//!
//! - **Spray.** The impact's effect model (`IPCT` `MODL`, for a blade on
//!   flesh `BloodSprayImpact01.nif`) holds particle systems, or addon
//!   nodes (`AddOnNode41`) standing for the model of an addon (`ADDN`
//!   41: `MPSBloodSplatImpact02.nif`) that holds them. Each is read
//!   once ([`read_spray`]): its texture (the `BSEffectShaderProperty`
//!   source texture) and atlas cells, its emitter's speed, declination,
//!   radius and life span (each with its variation), its birth rate (the
//!   emitter controller's), its gravity (the axis turned by the gravity
//!   object's rotation), and its scale and colour modifiers. A blow
//!   emits each system's particles at the birth rate for the impact's
//!   duration, the emitter's `Z` turned to the wound's outward normal;
//!   they fly and fall, grow and fade as the modifiers say (the colour in
//!   [`FADE_STEPS`] steps, each a sprite model), and die at the end of
//!   their life, drawn as camera-facing sprites
//!   (`sky_render::decal::sprite_key`). A system without a birth rate
//!   emits its pool's size at once.
//! - **Off the frame.** The effect models, their addon models and the
//!   palette textures are read by a thread ([`HitEffects::start_loader`]),
//!   every impact's ahead of its first blow; the frame only looks the
//!   result up ([`HitEffects::spray_of`]).
//! - **Decals.** An impact with decal data (`DODT`, from its texture set
//!   or its own) leaves its decal where the blood lands: on the ground
//!   under the wound and on a wall behind it, when one is near
//!   ([`blood_surfaces`]). It lies only on geometry that is drawn and
//!   stays put: the collision in the way names the instance (never an
//!   actor or clutter that can be pushed, nor a door that swings), and the decal goes on that
//!   instance's drawn triangle, facing as it does, or nowhere. The size
//!   is random within the `DODT` width and height, the turn random.
//!   Decals stay [`DECAL_LIFE`] seconds; at most [`MAX_DECALS`] at once,
//!   the oldest giving way.
//! - **Blood on the body.** The same decal goes on the struck actor,
//!   following its pose (`sky_render::body`), at most [`MAX_SKIN_DECALS`]
//!   at once and [`MAX_SKIN_DECALS_PER_ACTOR`] on one, for the same
//!   seconds. It is not saved.
//!
//! TODO(unverified): the fade's `fade_in` and `fade_out` as shares of the
//! life (see [`Fade`]), the decal lifetime and its fade (it goes at
//! once), a decal near an edge overhanging it, the
//! modifiers not read (rotation, drag, the LOD modifier, the emitter
//! volume), and the unit of a particle's radius (its size is twice it).

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use sky_loadorder::GlobalFormId;
use glam::{Mat4, Quat, Vec3};
use sky_nif::{Block, Nif, PSysKind};
use sky_physics::CollisionWorld;
use sky_records::sound::DecalData;

use crate::sink::SceneSink;

/// Draw keys of the hit effects (`Scene::set_moving`): this, plus a
/// counter.
pub const DRAW_KEY_BASE: u64 = 0xFFFF_FFF1_0000_0000;
/// The counter part of a draw key.
const DRAW_KEY_MASK: u64 = 0x00FF_FFFF;
/// Most decals at once.
pub const MAX_DECALS: usize = 64;
/// Most blood decals on bodies at once, and on one body: `[Decals]`
/// `uMaxSkinDecals` (the game's `High.ini` and `Ultra.ini`; 35 in
/// `Medium.ini`) and `uMaxSkinDecalPerActor` (`Skyrim_Default.ini`).
/// TODO(unverified): that they count what their names say.
pub const MAX_SKIN_DECALS: usize = 100;
pub const MAX_SKIN_DECALS_PER_ACTOR: usize = 60;
/// Most particles at once.
pub const MAX_PARTICLES: usize = 512;
/// Most particles one system emits on a blow.
pub const MAX_PER_SYSTEM: u32 = 24;
/// Seconds a decal stays.
pub const DECAL_LIFE: f32 = 120.0;
/// Units a decal floats over its surface (against fighting it).
const DECAL_LIFT: f32 = 0.25;
/// Steps a particle's colour is quantized to over its life: each step
/// is a sprite model of its own (`sky_render::decal::sprite_key`).
pub const FADE_STEPS: usize = 8;
/// Seconds a blow's effect plays when its impact says none.
pub const DEFAULT_DURATION: f32 = 0.1;
/// Longest a blow's effect plays.
pub const MAX_DURATION: f32 = 2.0;
/// Most particles a second one system is taken to emit.
pub const MAX_RATE: f32 = 1000.0;
/// Most emissions playing at once.
pub const MAX_EMISSIONS: usize = 64;

/// One particle system of an effect model.
#[derive(Debug, Clone, PartialEq)]
pub struct SprayEmitter {
    /// As stored (relative to `textures\`).
    pub texture: String,
    /// Atlas cells: left, top, right, bottom (the whole texture if none).
    pub cells: Vec<[f32; 4]>,
    pub speed: f32,
    pub speed_variation: f32,
    /// Radians from the emitter's `Z`.
    pub declination: f32,
    pub declination_variation: f32,
    /// A particle's size is twice its radius.
    pub radius: f32,
    pub radius_variation: f32,
    pub life_span: f32,
    pub life_span_variation: f32,
    /// Units a second, a second (the gravity modifier's axis times its
    /// strength); zero without one.
    pub gravity: Vec3,
    /// Particles a second while the blow's effect plays (the emitter
    /// controller's birth rate); 0 when the model gives none.
    pub rate: f32,
    /// Particles a blow emits at once when there is no [`rate`](Self::rate)
    /// (the pool's size, capped at [`MAX_PER_SYSTEM`]).
    pub count: u32,
    /// Scale over a particle's life (`BSPSysScaleModifier`, evenly spaced
    /// over it); empty is 1 throughout.
    pub scale: Vec<f32>,
    /// Colour and opacity over a particle's life
    /// (`BSPSysSimpleColorModifier`).
    pub fade: Fade,
    /// RGBA tint: the shader's emissive colour times its multiple times
    /// the emitter's initial colour (alpha: the shader's times the
    /// emitter's), times the palette's colour once read.
    pub color: [f32; 4],
    /// The shader's greyscale palette (`greyscale_texture`, as stored):
    /// the texture's grey picks a colour from it.
    pub palette: Option<String>,
}

/// A particle's colour over its life (`BSPSysSimpleColorModifier`): from
/// `colors[0]` to `colors[1]` over the first `fade_in` of it, `colors[1]`
/// then, and on to `colors[2]` over the last `fade_out`.
///
/// TODO(unverified): the fractions are read as shares of the life (the
/// modifier's `color1`/`color2` start and end fields are not used); the
/// vanilla values (0.01 to 0.6) fit either that or seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fade {
    pub fade_in: f32,
    pub fade_out: f32,
    pub colors: [[f32; 4]; 3],
}

impl Default for Fade {
    /// No modifier: full colour, gone at the end of the life (the last
    /// quarter fades).
    fn default() -> Self {
        Fade {
            fade_in: 0.0,
            fade_out: 0.25,
            colors: [[1.0; 4], [1.0; 4], [1.0, 1.0, 1.0, 0.0]],
        }
    }
}

/// A system's colour times a point of its fade.
fn tinted(color: [f32; 4], fade: [f32; 4]) -> [f32; 4] {
    [0, 1, 2, 3].map(|i| color[i] * fade[i])
}

/// The scale a particle `t` (0 to 1) through its life has, from the
/// scale modifier's `scales` (linear between them); 1 without any.
pub fn scale_at(scales: &[f32], t: f32) -> f32 {
    match scales {
        [] => 1.0,
        [one] => *one,
        _ => {
            let x = t.clamp(0.0, 1.0) * (scales.len() - 1) as f32;
            let i = (x as usize).min(scales.len() - 2);
            let f = x - i as f32;
            scales[i] + (scales[i + 1] - scales[i]) * f
        }
    }
}

/// The colour (RGBA multiplier) a particle `t` (0 to 1) through its life
/// has.
pub fn fade_at(f: &Fade, t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    let lerp = |a: [f32; 4], b: [f32; 4], x: f32| {
        let x = x.clamp(0.0, 1.0);
        [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * x)
    };
    let (fin, fout) = (f.fade_in.clamp(0.0, 1.0), f.fade_out.clamp(0.0, 1.0));
    if fin > 0.0 && t < fin {
        lerp(f.colors[0], f.colors[1], t / fin)
    } else if fout > 0.0 && t > 1.0 - fout {
        lerp(f.colors[1], f.colors[2], (t - (1.0 - fout)) / fout)
    } else {
        f.colors[1]
    }
}

/// The colour a greyscale texture shown through `palette` (RGBA8 rows,
/// `width` by `height`) mostly takes: the mean of the palette's middle
/// row over its brighter half (where the texture's bright texels look
/// up). `None` for an empty palette.
///
/// TODO(unverified): the renderer has no palette lookup; a sprite is
/// tinted this one colour instead of mapping each texel's grey.
pub fn palette_tint(width: u32, height: u32, rgba: &[u8]) -> Option<[f32; 3]> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    let row = &rgba[(h / 2) * w * 4..(h / 2 + 1) * w * 4];
    let px: Vec<&[u8; 4]> = row.as_chunks::<4>().0.iter().skip(w / 2).collect();
    let n = px.len().max(1) as f32;
    let mut sum = [0.0f32; 3];
    for p in &px {
        for (s, c) in sum.iter_mut().zip(p.iter()) {
            *s += f32::from(*c) / 255.0;
        }
    }
    Some(sum.map(|s| s / n))
}

/// An atlas cell as a particle system stores it (left, width, top,
/// height: see `sky_nif::ParticleData::subtexture_offsets`) as left, top,
/// right, bottom.
///
/// TODO(unverified): the stored order is inferred from the vanilla 2x2
/// atlases.
pub fn atlas_cell(c: [f32; 4]) -> [f32; 4] {
    [c[0], c[2], c[0] + c[1], c[2] + c[3]]
}

/// The particle systems of an effect model that can be drawn: those with
/// an emitter and an effect texture.
pub fn read_spray(nif: &Nif) -> Vec<SprayEmitter> {
    let mut out = Vec::new();
    for (index, b) in nif.blocks().iter().enumerate() {
        let Block::ParticleSystem(p) = b else {
            continue;
        };
        let Some(Block::EffectShader(shader)) = nif.resolve(p.shader_property) else {
            continue;
        };
        if shader.source_texture.is_empty() {
            continue;
        }
        let (cells, pool) = match nif.resolve(p.data) {
            Some(Block::ParticleData(d)) => (
                d.subtexture_offsets
                    .iter()
                    .map(|&c| atlas_cell(c))
                    .collect(),
                u32::from(d.max_particles),
            ),
            _ => (Vec::new(), MAX_PER_SYSTEM),
        };
        let mut emitter = None;
        let mut gravity = Vec3::ZERO;
        let mut scale = Vec::new();
        let mut fade = Fade::default();
        for m in &p.modifiers {
            let Some(Block::PSysModifier(m)) = nif.resolve(*m) else {
                continue;
            };
            if !m.active {
                continue;
            }
            match &m.kind {
                PSysKind::Emitter { emitter: e, .. } if emitter.is_none() => {
                    emitter = Some(e.clone());
                }
                PSysKind::Gravity {
                    gravity_object,
                    axis,
                    strength,
                    ..
                } => {
                    // The axis turned by the gravity object's own
                    // rotation (the vanilla sprays turn it over: down).
                    let a = Vec3::from_array(*axis);
                    if a.length_squared() > 0.0 && strength.is_finite() {
                        gravity += object_turn(nif, *gravity_object) * a.normalize() * *strength;
                    }
                }
                PSysKind::Scale { scales } => {
                    scale = scales
                        .iter()
                        .take(MAX_SCALES)
                        .map(|&v| if v.is_finite() { v.max(0.0) } else { 1.0 })
                        .collect();
                }
                PSysKind::SimpleColor {
                    fade_in,
                    fade_out,
                    colors,
                    ..
                } => {
                    let ok = |v: f32| {
                        if v.is_finite() {
                            v.clamp(0.0, 1.0)
                        } else {
                            0.0
                        }
                    };
                    fade = Fade {
                        fade_in: ok(*fade_in),
                        fade_out: ok(*fade_out),
                        colors: colors
                            .map(|c| c.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 })),
                    };
                }
                _ => {}
            }
        }
        let Some(e) = emitter else {
            continue;
        };
        let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
        out.push(SprayEmitter {
            texture: shader.source_texture.clone(),
            cells,
            speed: fin(e.speed).max(0.0),
            speed_variation: fin(e.speed_variation).abs(),
            declination: fin(e.declination),
            declination_variation: fin(e.declination_variation).abs(),
            radius: fin(e.initial_radius).max(0.0),
            radius_variation: fin(e.radius_variation).abs(),
            life_span: fin(e.life_span).max(0.0),
            life_span_variation: fin(e.life_span_variation).abs(),
            gravity,
            rate: birth_rate(nif, index),
            count: pool.clamp(1, MAX_PER_SYSTEM),
            scale,
            fade,
            color: {
                let s = shader.emissive_color;
                let m = fin(shader.emissive_multiple);
                let c = e.initial_color;
                [
                    fin(s[0] * m * c[0]).max(0.0),
                    fin(s[1] * m * c[1]).max(0.0),
                    fin(s[2] * m * c[2]).max(0.0),
                    fin(s[3] * c[3]).clamp(0.0, 1.0),
                ]
            },
            palette: (!shader.greyscale_texture.is_empty())
                .then(|| shader.greyscale_texture.clone()),
        });
    }
    out
}

/// Longest scale curve kept.
const MAX_SCALES: usize = 256;

/// The rotation a node (the gravity object) has of its own, identity for
/// anything else.
fn object_turn(nif: &Nif, object: sky_nif::Ref) -> glam::Mat3 {
    let Some(Block::Node(n)) = nif.resolve(object) else {
        return glam::Mat3::IDENTITY;
    };
    let r = n.av.transform.rotation;
    let m = glam::Mat3::from_cols_array_2d(&r).transpose();
    if m.is_finite() {
        m
    } else {
        glam::Mat3::IDENTITY
    }
}

/// Particles a second the emitter controller of the particle system at
/// block `system` gives (`BSPSysMultiTargetEmitterCtlr`'s float
/// interpolator); 0 if it has none.
fn birth_rate(nif: &Nif, system: usize) -> f32 {
    for b in nif.blocks() {
        let Block::Controller(c) = b else {
            continue;
        };
        if c.base.target != Some(system as u32)
            || !matches!(c.kind, sky_nif::ControllerKind::PSysEmitter { .. })
        {
            continue;
        }
        if let Some(Block::Interpolator(i)) = nif.resolve(c.interpolator)
            && let sky_nif::Interpolator::Float { value, .. } = &**i
            && value.is_finite()
            && *value > 0.0
            && *value < 1.0e6
        {
            return value.min(MAX_RATE);
        }
    }
    0.0
}

/// The addon node indices of an effect model: the values of its
/// `BSValueNode`s named `AddOnNode<N>`, each once, in file order.
pub fn addon_nodes(nif: &Nif) -> Vec<i32> {
    let mut out = Vec::new();
    for b in nif.blocks() {
        if let Block::Node(n) = b
            && let sky_nif::NodeKind::BSValueNode { value, .. } = n.kind
            && n.av
                .net
                .name
                .as_deref()
                .is_some_and(|s| s.starts_with("AddOnNode"))
            && !out.contains(&value)
        {
            out.push(value);
        }
    }
    out
}

/// Where a decal lies: on the surface at `point` facing `normal`, `size`
/// (width, height) across, turned `spin` radians about the normal.
pub fn decal_transform(point: Vec3, normal: Vec3, size: (f32, f32), spin: f32) -> Mat4 {
    let n = normal.try_normalize().unwrap_or(Vec3::Z);
    let turn = Quat::from_rotation_arc(Vec3::Z, n) * Quat::from_rotation_z(spin);
    Mat4::from_scale_rotation_translation(
        Vec3::new(size.0.max(0.0), size.1.max(0.0), 1.0),
        turn,
        point + n * DECAL_LIFT,
    )
}

/// The size of a decal: random within its `DODT` bounds; `t` are two
/// numbers in 0..1.
pub fn decal_size(d: &DecalData, t: (f32, f32)) -> (f32, f32) {
    let within = |lo: f32, hi: f32, t: f32| {
        let (lo, hi) = (lo.min(hi), lo.max(hi));
        (lo + (hi - lo) * t.clamp(0.0, 1.0)).max(0.0)
    };
    (
        within(d.min_width, d.max_width, t.0),
        within(d.min_height, d.max_height, t.1),
    )
}

/// The direction a particle leaves in: `declination` radians from `z`,
/// `planar` radians around it.
pub fn emit_direction(z: Vec3, declination: f32, planar: f32) -> Vec3 {
    let z = z.try_normalize().unwrap_or(Vec3::Z);
    let x = z.any_orthonormal_vector();
    let y = z.cross(x);
    let (s, c) = declination.sin_cos();
    z * c + (x * planar.cos() + y * planar.sin()) * s
}

/// Height over the feet a blow lands at (a human's chest).
pub const WOUND_HEIGHT: f32 = 90.0;
/// Units in front of the target's centre a blow lands at (a human's
/// capsule radius).
pub const WOUND_DEPTH: f32 = 20.0;
/// Units past the target the blood flies to land: on the ground there,
/// or on a wall within [`WALL_REACH`].
pub const BLOOD_REACH: f32 = 40.0;
/// How far behind the target a wall takes blood.
pub const WALL_REACH: f32 = 150.0;

/// Where the blood of a blow lands (points and the normals there): on the
/// ground past the target and on a wall behind it, for a wound at
/// `wound` facing `out`. Only on what is drawn and does not move (see the
/// module docs).
pub fn blood_surfaces(
    wound: Vec3,
    out: Vec3,
    collision: &CollisionWorld,
    drawn: &dyn SceneSink,
) -> Vec<(Vec3, Vec3)> {
    // Through the target, the way the blow went.
    let past = wound - out * (2.0 * WOUND_DEPTH + BLOOD_REACH);
    [(Vec3::NEG_Z, 2.0 * WOUND_HEIGHT), (-out, WALL_REACH)]
        .into_iter()
        .filter_map(|(dir, max)| drawn_surface(past, dir.try_normalize()?, max, collision, drawn))
        .collect()
}

/// Where the ray along the unit `dir` from `from` meets something that is
/// drawn and does not move, within `max`: the point and the normal there.
pub(crate) fn drawn_surface(
    from: Vec3,
    dir: Vec3,
    max: f32,
    collision: &CollisionWorld,
    drawn: &dyn SceneSink,
) -> Option<(Vec3, Vec3)> {
    let hit = collision.fixed_hit(from, dir, max)?;
    let (t, normal) = match hit.instance {
        // The landscape is drawn as it collides.
        None => (hit.distance, hit.normal),
        Some((model, xf)) => drawn.surface_hit(&model, &xf, from, dir)?,
    };
    (t <= max).then(|| (from + dir * t, normal))
}

/// Where a blow from one standing at `from` lands on one standing at
/// `to` (both feet), and out of the wound (back toward the striker,
/// level).
///
/// TODO(unverified): the game puts the impact where the weapon's
/// collision met the body; here it is the chest, on the side facing the
/// striker, for every race and scale. A body that is drawn gives its own
/// surface for the spray, sound and decal (`Scene::actor_wound`); this point
/// takes a blocked blow and an actor not drawn, and places the blood on
/// the ground and the walls.
pub fn wound(from: Vec3, to: Vec3) -> (Vec3, Vec3) {
    let dir = (to - from)
        .truncate()
        .try_normalize()
        .unwrap_or(glam::Vec2::X)
        .extend(0.0);
    (to + Vec3::Z * WOUND_HEIGHT - dir * WOUND_DEPTH, -dir)
}

/// Where a blow's spray and sound start: the struck body's surface (what
/// `body` finds, a little off it along `out` so that the spray is not born
/// inside), else `chest` ([`wound`]).
pub fn spray_point(chest: Vec3, out: Vec3, body: Option<Vec3>) -> Vec3 {
    body.map_or(chest, |p| p + out * 2.0)
}

/// A blow for [`HitEffects::spawn`].
#[derive(Debug, Clone)]
pub struct HitSpot {
    /// The wound.
    pub at: Vec3,
    /// Out of the wound (toward the one who struck).
    pub normal: Vec3,
    /// The effect model's particle systems.
    pub spray: Arc<[SprayEmitter]>,
    /// The decal's key (`sky_render::decal::decal_key`) and size bounds;
    /// `None` when the blow leaves none.
    pub decal: Option<(Arc<str>, DecalData)>,
    /// Where the blood lands: points on the ground and the walls, with
    /// their normals.
    pub surfaces: Vec<(Vec3, Vec3)>,
    /// Seconds the effect plays (the impact's `DATA` duration): its
    /// systems emit that long.
    pub duration: f32,
}

#[derive(Debug, Clone)]
struct Particle {
    key: u64,
    model: Arc<str>,
    at: Vec3,
    velocity: Vec3,
    gravity: Vec3,
    /// Full size (twice the radius); the scale modifier's factor is in
    /// `grown`.
    size: f32,
    grown: f32,
    age: f32,
    life: f32,
    /// Which of the system's colour steps `model` shows.
    step: usize,
    spray: Arc<[SprayEmitter]>,
    system: usize,
    cell: [f32; 4],
}

/// A system of a blow's effect still emitting.
#[derive(Debug, Clone)]
struct Emission {
    at: Vec3,
    normal: Vec3,
    spray: Arc<[SprayEmitter]>,
    system: usize,
    /// Seconds of the effect left.
    left: f32,
    /// The fraction of a particle owed.
    carry: f32,
}

#[derive(Debug, Clone)]
struct PlacedDecal {
    key: u64,
    model: Arc<str>,
    transform: Mat4,
    age: f32,
}

/// A decal on an actor's body (the scene holds where).
#[derive(Debug, Clone)]
struct SkinDecal {
    key: u64,
    /// The actor's scene key.
    actor: String,
    /// The skeleton whose rest pose it was put on.
    skeleton: String,
    age: f32,
}

/// The sprays and decals blows left (see the module docs).
#[derive(Debug)]
pub struct HitEffects {
    particles: Vec<Particle>,
    emissions: Vec<Emission>,
    decals: Vec<PlacedDecal>,
    /// Blood on bodies, oldest first. Not saved.
    bodies: Vec<SkinDecal>,
    /// Draw keys to take out of the scene.
    gone: Vec<u64>,
    /// The impact of the last blow or arrow on the world. Not saved.
    last_world: Option<GlobalFormId>,
    next: u64,
    rng: u64,
    /// Effect models' systems, by model path.
    sprays: HashMap<String, Arc<[SprayEmitter]>>,
    /// Sprite keys by texture, cell and colour.
    sprites: HashMap<(String, [u32; 4], [u32; 4]), Arc<str>>,
    /// The thread reading effect models, once started.
    loader: Option<Loader>,
}

/// Reads a file by its normalized path (`meshes\...`, `textures\...`).
pub type ReadFn = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// Most effect models the loader reads ahead (a modded load order may
/// hold many impacts).
const MAX_PREFETCH: usize = 4096;

/// The thread's request channel and its answers.
#[derive(Debug)]
struct Loader {
    ask: Sender<String>,
    results: Mutex<Receiver<(String, Arc<[SprayEmitter]>)>>,
    /// Models asked for and not yet answered.
    asked: HashSet<String>,
}

/// The key of an effect model: its normalized path under `meshes\`.
fn spray_path(model: &str) -> String {
    sky_vfs::normalize_path(&format!("meshes\\{model}"))
}

/// Parses the effect model at `path` (normalized, under `meshes\`), the
/// addon models its addon nodes stand for, and their palette textures,
/// through `read`.
pub fn read_spray_model(
    path: &str,
    addons: &HashMap<i32, String>,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Arc<[SprayEmitter]> {
    let parse = |p: &str| read(p).and_then(|b| Nif::parse(&b).ok());
    let mut got: Vec<SprayEmitter> = Vec::new();
    if let Some(nif) = parse(path) {
        got.extend(read_spray(&nif));
        for i in addon_nodes(&nif) {
            if let Some(m) = addons.get(&i)
                && let Some(n) = parse(&sky_vfs::normalize_path(&format!("meshes\\{m}")))
            {
                got.extend(read_spray(&n));
            }
        }
    }
    for e in &mut got {
        let tint = e.palette.as_deref().and_then(|p| {
            let bytes = read(&sky_render::material::texture_path(p)?)?;
            let dds = sky_dds::Dds::parse(&bytes).ok()?;
            palette_tint(dds.width(), dds.height(), &dds.decode_rgba8(0, 0).ok()?)
        });
        if let Some(t) = tint {
            for (c, t) in e.color.iter_mut().zip(t) {
                *c *= t;
            }
        }
    }
    got.into()
}

impl Default for HitEffects {
    fn default() -> Self {
        HitEffects {
            particles: Vec::new(),
            emissions: Vec::new(),
            decals: Vec::new(),
            bodies: Vec::new(),
            gone: Vec::new(),
            last_world: None,
            next: 0,
            rng: 0x9E37_79B9_7F4A_7C15,
            sprays: HashMap::new(),
            sprites: HashMap::new(),
            loader: None,
        }
    }
}

impl HitEffects {
    /// A number in 0..1.
    fn unit(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    /// `base` give or take `variation`.
    fn vary(&mut self, base: f32, variation: f32) -> f32 {
        base + variation * (self.unit() * 2.0 - 1.0)
    }

    fn key(&mut self) -> u64 {
        self.next = self.next.wrapping_add(1);
        DRAW_KEY_BASE | (self.next & DRAW_KEY_MASK)
    }

    /// Starts the thread that reads effect models: every impact's model
    /// (`IPCT` `MODL`, with the addon models its addon nodes stand for)
    /// is parsed there, with its palette texture, so that the first blow
    /// of each kind finds its spray read ([`HitEffects::spray_of`]).
    /// Models asked for before their turn go first.
    pub fn start_loader(&mut self, world: Arc<sky_world::World<'static>>, read: ReadFn) {
        let (ask, requests) = mpsc::channel();
        let (answer, results) = mpsc::channel();
        std::thread::spawn(move || {
            let mut impacts = crate::impacts::Impacts::new(Arc::clone(&world));
            let addons = impacts.addons();
            let mut queue: Vec<String> = world
                .ids_with_signature(*b"IPCT")
                .into_iter()
                .filter_map(|id| impacts.impact(id)?.model.clone())
                .take(MAX_PREFETCH)
                .map(|m| spray_path(&m))
                .collect();
            queue.reverse();
            let mut done = HashSet::new();
            loop {
                // What the frame asked for, before the rest.
                let next = match requests.try_recv() {
                    Ok(p) => p,
                    Err(mpsc::TryRecvError::Empty) => match queue.pop() {
                        Some(p) => p,
                        None => match requests.recv() {
                            Ok(p) => p,
                            Err(_) => return,
                        },
                    },
                    Err(mpsc::TryRecvError::Disconnected) => return,
                };
                if !done.insert(next.clone()) {
                    continue;
                }
                let got = read_spray_model(&next, &addons, &*read);
                if answer.send((next, got)).is_err() {
                    return;
                }
            }
        });
        self.loader = Some(Loader {
            ask,
            results: Mutex::new(results),
            asked: HashSet::new(),
        });
    }

    /// Takes in the models the loader has read.
    fn collect(&mut self) {
        let Some(l) = &mut self.loader else {
            return;
        };
        let Ok(results) = l.results.get_mut() else {
            return;
        };
        while let Ok((path, got)) = results.try_recv() {
            l.asked.remove(&path);
            self.sprays.insert(path, got);
        }
    }

    /// The particle systems of the effect model `model` (as stored,
    /// relative to `meshes\`) if they are read; never reads a file or
    /// parses a model itself. An unread model is asked of the loader
    /// ([`HitEffects::start_loader`]) and gives none for now: that blow
    /// shows no spray (the frame does not wait for the file).
    pub fn spray_of(&mut self, model: &str) -> Arc<[SprayEmitter]> {
        self.collect();
        let path = spray_path(model);
        if let Some(s) = self.sprays.get(&path) {
            return Arc::clone(s);
        }
        if let Some(l) = &mut self.loader
            && l.asked.insert(path.clone())
            && l.ask.send(path).is_err()
        {
            self.loader = None;
        }
        Arc::from([])
    }

    /// Whether the model's systems are read (an empty model counts).
    pub fn is_read(&mut self, model: &str) -> bool {
        self.collect();
        self.sprays.contains_key(&spray_path(model))
    }

    /// Like [`HitEffects::spray_of`] but reads and parses the model now,
    /// on this thread, through `read` (tools and tests; the game uses
    /// the loader).
    pub fn spray_blocking(
        &mut self,
        model: &str,
        addons: &HashMap<i32, String>,
        read: impl Fn(&str) -> Option<Vec<u8>>,
    ) -> Arc<[SprayEmitter]> {
        let path = spray_path(model);
        if let Some(s) = self.sprays.get(&path) {
            return Arc::clone(s);
        }
        let got = read_spray_model(&path, addons, &read);
        self.sprays.insert(path, Arc::clone(&got));
        got
    }

    fn sprite(&mut self, texture: &str, cell: [f32; 4], color: [f32; 4]) -> Arc<str> {
        let k = (
            texture.to_owned(),
            cell.map(f32::to_bits),
            color.map(f32::to_bits),
        );
        Arc::clone(
            self.sprites
                .entry(k)
                .or_insert_with(|| sky_render::decal::sprite_key(texture, cell, color).into()),
        )
    }

    /// One particle of system `system` of `spray`, leaving `at` along
    /// `normal`, already `age` seconds old.
    fn emit(
        &mut self,
        spray: &Arc<[SprayEmitter]>,
        system: usize,
        at: Vec3,
        normal: Vec3,
        age: f32,
    ) {
        let e = &spray[system];
        let cell = if e.cells.is_empty() {
            [0.0, 0.0, 1.0, 1.0]
        } else {
            e.cells[(self.unit() * e.cells.len() as f32) as usize % e.cells.len()]
        };
        let decl = self.vary(e.declination, e.declination_variation);
        let planar = self.unit() * std::f32::consts::TAU;
        let dir = emit_direction(normal, decl, planar);
        let speed = self.vary(e.speed, e.speed_variation).max(0.0);
        let size = 2.0 * self.vary(e.radius, e.radius_variation).max(0.0);
        let life = self.vary(e.life_span, e.life_span_variation).max(0.05);
        let color = fade_at(&e.fade, 0.5 / FADE_STEPS as f32);
        let model = self.sprite(&e.texture, cell, tinted(e.color, color));
        let key = self.key();
        self.particles.push(Particle {
            key,
            model,
            at,
            velocity: dir * speed,
            gravity: e.gravity,
            size,
            grown: scale_at(&e.scale, 0.0),
            age,
            life,
            step: 0,
            spray: Arc::clone(spray),
            system,
            cell,
        });
    }

    /// Two numbers in 0..1 for where on a body a blow strays to.
    pub fn stray(&mut self) -> (f32, f32) {
        (self.unit(), self.unit())
    }

    /// Takes in a decal of `data` on the actor drawn as `actor` with
    /// `skeleton`: its draw key, size and turn, for the scene. The oldest
    /// make room ([`HitEffects::take_gone`]).
    pub fn body_blood(
        &mut self,
        actor: &str,
        skeleton: &str,
        data: &DecalData,
    ) -> (u64, (f32, f32), f32) {
        if self.bodies.iter().filter(|b| b.actor == actor).count() >= MAX_SKIN_DECALS_PER_ACTOR
            && let Some(i) = self.bodies.iter().position(|b| b.actor == actor)
        {
            self.gone.push(self.bodies.remove(i).key);
        }
        if self.bodies.len() >= MAX_SKIN_DECALS {
            self.gone.push(self.bodies.remove(0).key);
        }
        let size = decal_size(data, (self.unit(), self.unit()));
        let spin = self.unit() * std::f32::consts::TAU;
        let key = self.key();
        self.bodies.push(SkinDecal {
            key,
            actor: actor.to_owned(),
            skeleton: skeleton.to_owned(),
            age: 0.0,
        });
        (key, size, spin)
    }

    /// Takes off the blood of actors no longer drawn, or drawn with
    /// another skeleton. The player's body is not drawn in first person:
    /// it keeps its blood.
    pub fn keep_bodies(&mut self, scene: &dyn crate::sink::SceneSink) {
        // Each actor is looked up once.
        let mut asked: Vec<(&str, Option<&str>)> = Vec::new();
        let gone = &mut self.gone;
        let kept: Vec<bool> = self
            .bodies
            .iter()
            .map(|b| {
                let now = match asked.iter().find(|a| a.0 == b.actor) {
                    Some(a) => a.1,
                    None => {
                        let now = scene.actor_skeleton(&b.actor);
                        asked.push((&b.actor, now));
                        now
                    }
                };
                now.map_or(b.actor == crate::player_body::PLAYER_KEY, |s| {
                    s == b.skeleton
                })
            })
            .collect();
        let mut kept = kept.into_iter();
        self.bodies.retain(|b| {
            let keep = kept.next().unwrap_or(true);
            if !keep {
                gone.push(b.key);
            }
            keep
        });
    }

    /// Decals on bodies.
    pub fn body_count(&self) -> usize {
        self.bodies.len()
    }

    /// The effects of one blow.
    pub fn spawn(&mut self, hit: &HitSpot) {
        let duration = if hit.duration > 0.0 {
            hit.duration.min(MAX_DURATION)
        } else {
            DEFAULT_DURATION
        };
        for (i, e) in hit.spray.iter().enumerate() {
            if e.rate > 0.0 {
                // Emits over the effect's duration, as its birth rate says.
                if self.emissions.len() >= MAX_EMISSIONS {
                    self.emissions.remove(0);
                }
                self.emissions.push(Emission {
                    at: hit.at,
                    normal: hit.normal,
                    spray: Arc::clone(&hit.spray),
                    system: i,
                    left: duration,
                    carry: 0.0,
                });
                continue;
            }
            for _ in 0..e.count {
                if self.particles.len() >= MAX_PARTICLES {
                    break;
                }
                self.emit(&hit.spray, i, hit.at, hit.normal, 0.0);
            }
        }
        if let Some((model, data)) = &hit.decal {
            for &(point, normal) in &hit.surfaces {
                if self.decals.len() >= MAX_DECALS {
                    let old = self.decals.remove(0);
                    self.gone.push(old.key);
                }
                let size = decal_size(data, (self.unit(), self.unit()));
                let spin = self.unit() * std::f32::consts::TAU;
                let key = self.key();
                self.decals.push(PlacedDecal {
                    key,
                    model: Arc::clone(model),
                    transform: decal_transform(point, normal, size, spin),
                    age: 0.0,
                });
            }
        }
    }

    /// Moves the particles on and ages everything by `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        let dt = dt.max(0.0);
        self.collect();
        // The systems still emitting: their birth rate over the step.
        for mut em in std::mem::take(&mut self.emissions) {
            let step = dt.min(em.left);
            let rate = em.spray[em.system].rate;
            let owed = rate * step + em.carry;
            let n = owed.floor();
            em.carry = owed - n;
            for _ in 0..(n as usize) {
                if self.particles.len() >= MAX_PARTICLES {
                    break;
                }
                let born = self.unit() * step;
                self.emit(&em.spray, em.system, em.at, em.normal, born);
            }
            em.left -= step;
            if em.left > 1e-6 {
                self.emissions.push(em);
            }
        }
        let mut particles = std::mem::take(&mut self.particles);
        particles.retain_mut(|p| {
            p.age += dt;
            p.velocity += p.gravity * dt;
            p.at += p.velocity * dt;
            let keep = p.age < p.life && p.at.is_finite();
            if !keep {
                self.gone.push(p.key);
                return false;
            }
            let t = p.age / p.life;
            let e = &p.spray[p.system];
            p.grown = scale_at(&e.scale, t);
            // The colour steps (a sprite model each).
            let step = ((t * FADE_STEPS as f32) as usize).min(FADE_STEPS - 1);
            if step != p.step {
                p.step = step;
                let at = (step as f32 + 0.5) / FADE_STEPS as f32;
                p.model = self.sprite(&e.texture, p.cell, tinted(e.color, fade_at(&e.fade, at)));
            }
            true
        });
        self.particles = particles;
        let gone = &mut self.gone;
        self.decals.retain_mut(|d| {
            d.age += dt;
            let keep = d.age < DECAL_LIFE;
            if !keep {
                gone.push(d.key);
            }
            keep
        });
        self.bodies.retain_mut(|b| {
            b.age += dt;
            let keep = b.age < DECAL_LIFE;
            if !keep {
                gone.push(b.key);
            }
            keep
        });
    }

    /// Everything to draw: draw key, model key and transform; sprites
    /// turned to a camera with these right and up vectors.
    pub fn draws(&self, right: Vec3, up: Vec3) -> Vec<(u64, Arc<str>, Mat4)> {
        let face = right.cross(up).try_normalize().unwrap_or(Vec3::Z);
        let turn = Mat4::from_cols(
            right.extend(0.0),
            up.extend(0.0),
            face.extend(0.0),
            glam::Vec4::W,
        );
        let mut out: Vec<_> = self
            .decals
            .iter()
            .map(|d| (d.key, Arc::clone(&d.model), d.transform))
            .collect();
        out.extend(self.particles.iter().map(|p| {
            let s = p.size * p.grown;
            (
                p.key,
                Arc::clone(&p.model),
                Mat4::from_translation(p.at) * turn * Mat4::from_scale(Vec3::new(s, s, 1.0)),
            )
        }));
        out
    }

    /// Draw keys whose effect ended since the last take.
    pub fn take_gone(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.gone)
    }

    /// Ends every effect (a load, a trip to another space): all draw
    /// keys go.
    pub fn clear(&mut self) {
        self.last_world = None;
        self.emissions.clear();
        self.gone.extend(self.particles.drain(..).map(|p| p.key));
        self.gone.extend(self.decals.drain(..).map(|d| d.key));
        self.gone.extend(self.bodies.drain(..).map(|d| d.key));
    }

    /// The impact of the last blow or arrow on the world since the last
    /// load or change of space.
    pub fn last_world(&self) -> Option<GlobalFormId> {
        self.last_world
    }

    /// A blow or an arrow on the world gave `impact`.
    pub fn met_world(&mut self, impact: GlobalFormId) {
        self.last_world = Some(impact);
    }

    /// The player arrived through a load door: in another space
    /// (`switched`) the blood and sprays stay behind with the cells left;
    /// a door within the space keeps them.
    pub fn arrived(&mut self, switched: bool) {
        if switched {
            self.clear();
        }
    }

    /// Particles and decals alive.
    pub fn counts(&self) -> (usize, usize) {
        (self.particles.len(), self.decals.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> DecalData {
        DecalData {
            min_width: 20.0,
            max_width: 40.0,
            min_height: 10.0,
            max_height: 30.0,
            ..DecalData::default()
        }
    }

    #[test]
    fn a_palette_tints_by_its_bright_half() {
        // 4 by 2: dark on the left, red on the right.
        let mut px = Vec::new();
        for _ in 0..2 {
            px.extend([0, 0, 0, 255, 0, 0, 0, 255, 200, 0, 0, 255, 100, 0, 0, 255]);
        }
        let t = palette_tint(4, 2, &px).expect("a tint");
        assert!((t[0] - 150.0 / 255.0).abs() < 1e-5 && t[1] == 0.0, "{t:?}");
        assert_eq!(palette_tint(0, 2, &px), None);
        assert_eq!(palette_tint(4, 4, &px), None);
    }

    #[test]
    fn atlas_cells_read_left_width_top_height() {
        // The second cell of a 2x2 atlas: the top right quarter.
        assert_eq!(atlas_cell([0.5, 0.5, 0.0, 0.5]), [0.5, 0.0, 1.0, 0.5]);
        assert_eq!(atlas_cell([0.0, 0.5, 0.5, 0.5]), [0.0, 0.5, 0.5, 1.0]);
    }

    #[test]
    fn a_decal_lies_on_its_surface_facing_out() {
        // On a wall facing +X.
        let m = decal_transform(Vec3::new(10.0, 0.0, 50.0), Vec3::X, (20.0, 30.0), 0.0);
        let centre = m.transform_point3(Vec3::ZERO);
        assert!((centre - Vec3::new(10.0 + DECAL_LIFT, 0.0, 50.0)).length() < 1e-4);
        let out = m.transform_vector3(Vec3::Z).normalize();
        assert!((out - Vec3::X).length() < 1e-4, "{out}");
        // Its corners are its size apart, in the wall's plane.
        let a = m.transform_point3(Vec3::new(-0.5, -0.5, 0.0));
        let b = m.transform_point3(Vec3::new(0.5, 0.5, 0.0));
        assert!((a.x - b.x).abs() < 1e-4);
        let d = b - a;
        assert!((d.length() - (20.0f32.hypot(30.0))).abs() < 1e-3);
        // A bad normal lies flat.
        let flat = decal_transform(Vec3::ZERO, Vec3::NAN, (1.0, 1.0), 1.0);
        assert!((flat.transform_vector3(Vec3::Z) - Vec3::Z).length() < 1e-4);
    }

    #[test]
    fn decal_sizes_stay_within_their_bounds() {
        assert_eq!(decal_size(&data(), (0.0, 0.0)), (20.0, 10.0));
        assert_eq!(decal_size(&data(), (1.0, 1.0)), (40.0, 30.0));
        assert_eq!(decal_size(&data(), (0.5, 2.0)), (30.0, 30.0));
        let swapped = DecalData {
            min_width: 40.0,
            max_width: 20.0,
            ..data()
        };
        assert_eq!(decal_size(&swapped, (0.0, 0.0)).0, 20.0);
    }

    #[test]
    fn a_blow_lands_on_the_chest_facing_the_striker() {
        let (at, out) = wound(Vec3::new(0.0, 0.0, 5.0), Vec3::new(100.0, 0.0, 0.0));
        assert_eq!(out, Vec3::NEG_X);
        assert_eq!(at, Vec3::new(100.0 - WOUND_DEPTH, 0.0, WOUND_HEIGHT));
        // From straight above: some level direction still.
        let (_, out) = wound(Vec3::new(0.0, 0.0, 300.0), Vec3::ZERO);
        assert!((out.length() - 1.0).abs() < 1e-6 && out.z == 0.0);
    }

    #[test]
    fn particles_leave_by_their_declination() {
        let z = Vec3::new(0.0, -1.0, 0.0);
        assert!((emit_direction(z, 0.0, 1.0) - z).length() < 1e-5);
        let side = emit_direction(z, std::f32::consts::FRAC_PI_2, 0.3);
        assert!(side.dot(z).abs() < 1e-5 && (side.length() - 1.0).abs() < 1e-5);
        let back = emit_direction(z, std::f32::consts::PI, 0.0);
        assert!((back + z).length() < 1e-5);
    }

    /// The first blow of a kind finds its model read already: the frame
    /// never reads or parses a model, the loader's thread does (what
    /// the first-hit hitch was).
    #[test]
    fn a_models_files_are_read_off_the_frame() {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        let world =
            sky_world::testutil::world_of(vec![("Doors.esm", sky_world::testutil::doors_plugin())])
                .expect("world");
        let reads = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&reads);
        let mut fx = HitEffects::default();
        fx.start_loader(
            world,
            Arc::new(move |p: &str| {
                log.lock()
                    .expect("log")
                    .push((p.to_owned(), std::thread::current().id()));
                None
            }),
        );
        // Not read yet: no spray for this blow, and no file read here.
        assert!(!fx.is_read("Effects\\Blood.nif"));
        assert!(fx.spray_of("Effects\\Blood.nif").is_empty());
        assert!(
            reads
                .lock()
                .expect("log")
                .iter()
                .all(|(_, t)| *t != std::thread::current().id()),
            "the frame read a file"
        );
        // Asked twice, read once, by the loader's thread.
        assert!(fx.spray_of("effects\\blood.nif").is_empty());
        let start = Instant::now();
        while !fx.is_read("Effects\\Blood.nif") {
            assert!(start.elapsed() < Duration::from_secs(10), "never read");
            std::thread::sleep(Duration::from_millis(5));
        }
        let got = reads.lock().expect("log").clone();
        assert_eq!(got, vec![("meshes/effects/blood.nif".to_owned(), got[0].1)]);
        assert_ne!(got[0].1, std::thread::current().id());
        // From now on the model is there for the frame (here no systems).
        assert!(fx.spray_of("Effects\\Blood.nif").is_empty());
        assert_eq!(reads.lock().expect("log").len(), 1);
    }

    fn spray() -> Arc<[SprayEmitter]> {
        Arc::from(vec![SprayEmitter {
            texture: "Effects\\Blood.dds".into(),
            cells: vec![[0.0, 0.0, 0.5, 0.5], [0.5, 0.0, 1.0, 0.5]],
            speed: 100.0,
            speed_variation: 20.0,
            declination: 0.3,
            declination_variation: 0.2,
            radius: 4.0,
            radius_variation: 1.0,
            life_span: 1.0,
            life_span_variation: 0.0,
            gravity: Vec3::new(0.0, 0.0, -500.0),
            rate: 0.0,
            count: 8,
            scale: Vec::new(),
            fade: Fade::default(),
            color: [0.4, 0.0, 0.0, 1.0],
            palette: None,
        }])
    }

    #[test]
    fn a_blow_sprays_falls_and_leaves_its_decals() {
        let mut fx = HitEffects::default();
        let hit = HitSpot {
            at: Vec3::new(0.0, 0.0, 100.0),
            normal: Vec3::X,
            spray: spray(),
            decal: Some(("decal|textures/blood/a.dds|".into(), data())),
            surfaces: vec![
                (Vec3::ZERO, Vec3::Z),
                (Vec3::new(-50.0, 0.0, 80.0), Vec3::X),
            ],
            duration: 0.1,
        };
        fx.spawn(&hit);
        assert_eq!(fx.counts(), (8, 2));
        let draws = fx.draws(Vec3::X, Vec3::Z);
        assert_eq!(draws.len(), 10);
        let keys: std::collections::HashSet<u64> = draws.iter().map(|d| d.0).collect();
        assert_eq!(keys.len(), 10, "every draw has its own key");
        assert!(keys.iter().all(|k| k & !DRAW_KEY_MASK == DRAW_KEY_BASE));
        assert!(draws.iter().any(|d| d.1.starts_with("sprite|")));
        // They fly out along +X, then fall.
        fx.update(0.1);
        let xs: Vec<f32> = fx.particles.iter().map(|p| p.at.x).collect();
        assert!(xs.iter().all(|&x| x > 0.0), "{xs:?}");
        fx.update(0.5);
        assert!(fx.particles.iter().all(|p| p.velocity.z < 0.0));
        // At the end of their life they go, the decals stay.
        fx.update(0.5);
        assert_eq!(fx.counts(), (0, 2));
        assert_eq!(fx.take_gone().len(), 8);
        fx.update(DECAL_LIFE);
        assert_eq!(fx.counts(), (0, 0));
        assert_eq!(fx.take_gone().len(), 2);
    }

    /// What the thick red cloud was: every particle of a system left in
    /// the first frame (its pool's size), at full size. They leave at the
    /// emitter controller's birth rate over the effect's duration.
    #[test]
    fn a_spray_emits_at_its_birth_rate_over_the_effects_duration() {
        let mut one = spray()[0].clone();
        one.rate = 100.0;
        one.count = 24;
        let mut fx = HitEffects::default();
        fx.spawn(&HitSpot {
            at: Vec3::ZERO,
            normal: Vec3::X,
            spray: Arc::from(vec![one]),
            decal: None,
            surfaces: Vec::new(),
            duration: 0.11,
        });
        // Nothing yet: the effect has not played a moment.
        assert_eq!(fx.counts(), (0, 0));
        for _ in 0..4 {
            fx.update(0.01);
        }
        let early = fx.counts().0;
        assert!((3..=5).contains(&early), "{early} after 0.04 s");
        // 100 a second for 0.11 s: eleven, not the pool's 24, and no more
        // once it ends.
        for _ in 0..30 {
            fx.update(0.01);
        }
        assert_eq!(fx.counts().0, 11);
        assert!(fx.emissions.is_empty());
        // A step longer than the effect emits only what is left of it.
        let mut one = spray()[0].clone();
        one.rate = 100.0;
        one.life_span = 100.0;
        fx.clear();
        fx.spawn(&HitSpot {
            at: Vec3::ZERO,
            normal: Vec3::X,
            spray: Arc::from(vec![one]),
            decal: None,
            surfaces: Vec::new(),
            duration: 0.1,
        });
        fx.update(5.0);
        assert_eq!(fx.counts().0, 10);
        // The caps hold for a hostile rate and duration.
        let mut huge = spray()[0].clone();
        huge.rate = MAX_RATE;
        huge.life_span = 100.0;
        for _ in 0..(MAX_EMISSIONS + 8) {
            fx.spawn(&HitSpot {
                at: Vec3::ZERO,
                normal: Vec3::X,
                spray: Arc::from(vec![huge.clone()]),
                decal: None,
                surfaces: Vec::new(),
                duration: 1.0e9,
            });
        }
        assert_eq!(fx.emissions.len(), MAX_EMISSIONS);
        assert!(fx.emissions.iter().all(|e| e.left <= MAX_DURATION));
        fx.update(MAX_DURATION);
        assert_eq!(fx.counts().0, MAX_PARTICLES);
        // A load or a trip to another space ends what was still emitting.
        fx.clear();
        fx.spawn(&HitSpot {
            at: Vec3::ZERO,
            normal: Vec3::X,
            spray: Arc::from(vec![huge.clone()]),
            decal: None,
            surfaces: Vec::new(),
            duration: 1.0,
        });
        assert_eq!(fx.emissions.len(), 1);
        fx.arrived(true);
        assert!(fx.emissions.is_empty());
        fx.update(1.0);
        assert_eq!(fx.counts().0, 0, "no particle of the old space");
    }

    #[test]
    fn particles_grow_and_fade_with_their_modifiers() {
        let scales = [0.0, 0.5, 1.0];
        assert!(scale_at(&scales, 0.0).abs() < 1e-6);
        assert_eq!(scale_at(&scales, 0.25), 0.25);
        assert_eq!(scale_at(&scales, 1.0), 1.0);
        assert_eq!(scale_at(&scales, 7.0), 1.0);
        assert_eq!(scale_at(&[], 0.3), 1.0);
        assert_eq!(scale_at(&[2.0], 0.3), 2.0);
        let f = Fade {
            fade_in: 0.2,
            fade_out: 0.4,
            colors: [[0.0; 4], [1.0; 4], [0.0; 4]],
        };
        assert!(fade_at(&f, 0.0)[3].abs() < 1e-5);
        assert!((fade_at(&f, 0.1)[3] - 0.5).abs() < 1e-6);
        assert_eq!(fade_at(&f, 0.5), [1.0; 4]);
        assert!((fade_at(&f, 0.8)[3] - 0.5).abs() < 1e-6);
        assert!(fade_at(&f, 1.0)[3].abs() < 1e-5);
        // In a particle: small and see-through at birth, bigger and
        // visible mid-life, gone by its end; each colour its own sprite.
        let mut sys = spray()[0].clone();
        sys.scale = vec![0.1, 1.0];
        sys.fade = f;
        sys.speed = 0.0;
        sys.speed_variation = 0.0;
        sys.radius_variation = 0.0;
        sys.life_span_variation = 0.0;
        sys.gravity = Vec3::ZERO;
        sys.count = 1;
        let mut fx = HitEffects::default();
        fx.spawn(&HitSpot {
            at: Vec3::ZERO,
            normal: Vec3::Z,
            spray: Arc::from(vec![sys]),
            decal: None,
            surfaces: Vec::new(),
            duration: 0.1,
        });
        let at = |fx: &HitEffects| {
            let d = fx.draws(Vec3::X, Vec3::Y);
            assert_eq!(d.len(), 1);
            let size = d[0].2.transform_vector3(Vec3::X).length();
            (d[0].1.to_string(), size)
        };
        let (born, small) = at(&fx);
        fx.update(0.5);
        let (mid, big) = at(&fx);
        assert!(big > small * 4.0, "{small} -> {big}");
        assert_ne!(born, mid, "its colour changed");
        fx.update(0.45);
        let (late, _) = at(&fx);
        assert_ne!(late, mid);
        fx.update(0.1);
        assert_eq!(fx.counts().0, 0);
    }

    #[test]
    fn a_trip_to_another_space_leaves_the_blood_behind() {
        let mut fx = HitEffects::default();
        let hit = HitSpot {
            at: Vec3::ZERO,
            normal: Vec3::Z,
            spray: spray(),
            decal: Some(("decal|a|".into(), data())),
            surfaces: vec![(Vec3::ZERO, Vec3::Z)],
            duration: 0.1,
        };
        fx.spawn(&hit);
        let alive = fx.counts();
        assert!(alive.0 > 0 && alive.1 > 0);
        fx.take_gone();
        // A door within the space: all stays.
        fx.arrived(false);
        assert_eq!(fx.counts(), alive);
        assert!(fx.take_gone().is_empty());
        // Another space: all goes, and the scene is told.
        fx.arrived(true);
        assert_eq!(fx.counts(), (0, 0));
        assert_eq!(fx.take_gone().len(), alive.0 + alive.1);
    }

    #[test]
    fn decals_and_particles_are_capped() {
        let mut fx = HitEffects::default();
        let hit = HitSpot {
            at: Vec3::ZERO,
            normal: Vec3::Z,
            spray: spray(),
            decal: Some(("decal|a|".into(), data())),
            surfaces: vec![(Vec3::ZERO, Vec3::Z)],
            duration: 0.1,
        };
        for _ in 0..(MAX_DECALS + 10) {
            fx.spawn(&hit);
        }
        assert_eq!(fx.counts(), (MAX_PARTICLES, MAX_DECALS));
        // The oldest decals gave way.
        assert_eq!(fx.take_gone().len(), 10);
        fx.clear();
        assert_eq!(fx.counts(), (0, 0));
        assert_eq!(fx.take_gone().len(), MAX_PARTICLES + MAX_DECALS);
    }

    #[test]
    fn blood_on_bodies_is_capped_aged_and_goes_with_its_actor() {
        let mut fx = HitEffects::default();
        let first = fx.body_blood("a", "s", &data()).0;
        for _ in 0..MAX_SKIN_DECALS_PER_ACTOR {
            fx.body_blood("a", "s", &data());
        }
        assert_eq!(fx.take_gone(), vec![first], "the oldest of the actor");
        for _ in 0..MAX_SKIN_DECALS - MAX_SKIN_DECALS_PER_ACTOR {
            fx.body_blood("b", "s", &data());
        }
        assert!(fx.take_gone().is_empty());
        fx.body_blood("c", "s", &data());
        assert_eq!(fx.take_gone().len(), 1, "the oldest of all");
        // "a" has left, "b" wears another skeleton, "c" stays.
        let mut scene = crate::sink::RecordingScene::default();
        scene.skeletons.insert("b".into(), "other".into());
        scene.skeletons.insert("c".into(), "s".into());
        fx.keep_bodies(&scene);
        assert_eq!(fx.take_gone().len(), MAX_SKIN_DECALS - 1);
        assert_eq!(fx.body_count(), 1);
        // The player's body is not drawn in first person.
        let player = crate::player_body::PLAYER_KEY;
        fx.body_blood(player, "s", &data());
        fx.keep_bodies(&scene);
        assert_eq!(fx.body_count(), 2);
        scene.skeletons.insert(player.into(), "wolf".into());
        fx.keep_bodies(&scene);
        assert_eq!((fx.body_count(), fx.take_gone().len()), (1, 1));
        fx.update(DECAL_LIFE + 1.0);
        assert_eq!(fx.take_gone().len(), 1);
        fx.body_blood("a", "s", &data());
        fx.arrived(false);
        assert_eq!(fx.body_count(), 1);
        fx.arrived(true);
        assert_eq!((fx.body_count(), fx.take_gone().len()), (0, 1));
    }

    #[test]
    fn the_spray_starts_on_the_body_where_one_is_found() {
        let (chest, out) = (Vec3::Z * WOUND_HEIGHT, Vec3::X);
        let seat = Vec3::new(3.0, 0.0, 60.0);
        assert_eq!(spray_point(chest, out, Some(seat)), seat + out * 2.0);
        assert_eq!(spray_point(chest, out, None), chest);
    }
}
