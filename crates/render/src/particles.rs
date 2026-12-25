//! Particle systems of NIF models (`NiParticleSystem`,
//! `BSStripParticleSystem`): what a system is made of, read once from
//! the file ([`ParticleSystemDesc`]), and its simulation on the CPU
//! ([`ParticleSim`]), drawn as camera-facing quads ([`ParticleSim::quads`]).
//!
//! The settings follow the public niftools `nif.xml` (`NiPSysEmitter`,
//! the volume emitters, `NiPSysEmitterCtlr`, `NiPSysGravityModifier`,
//! `NiPSysRotationModifier`, `BSPSysSimpleColorModifier`,
//! `BSPSysScaleModifier`, `BSPSysSubTexModifier`, `NiPSysDragModifier`).
//! The emission rules are the usual Gamebryo meanings of those fields;
//! where a choice was made it is marked unverified:
//!
//! - a direction is `declination` from the emitter's +Z, turned
//!   `planar angle` about it; variations are full ranges centred on the
//!   value (unverified: Gamebryo may treat them as ± half-ranges or
//!   ± full; centred ranges are used throughout);
//! - box, cylinder and sphere emitters place particles uniformly inside
//!   their volume around the emitter object; a mesh emitter at a random
//!   vertex of its meshes;
//! - the birth rate (particles per second) and the emitter's on/off are
//!   the emitter controller's keys, played by its timing;
//! - a system in world space leaves its particles where they were born;
//!   one in local space carries them with it.
//!
//! Strip systems (`BSStripParticleSystem`, ribbons in the original) are
//! drawn as plain particles. Colliders, bombs, spawn-on-death and the
//! wind and Havok modifiers are not simulated.

use glam::{Mat4, Quat, Vec2, Vec3};
use sky_nif::{
    AnimData, Controller, ControllerKind, EmitterShape, Interpolator, KeyGroup, Nif, PSysKind,
    PSysModifier, ParticleData, ParticleSystem, Ref,
};

use crate::effect::Timing;
use crate::material::{AlphaState, Material};
use crate::mesh::transform_to_mat4;

/// Particles one system keeps at most (whatever its data asks).
pub const MAX_PARTICLES: usize = 512;
/// Shortest and longest life of a particle, in seconds: a modded emitter
/// with an enormous or infinite life span must not keep a stopping effect
/// (and its simulation) playing for ever.
pub const MIN_LIFE: f32 = 0.05;
pub const MAX_LIFE: f32 = 120.0;

/// The volume an emitter fills.
#[derive(Debug, Clone, PartialEq)]
pub enum Volume {
    Box(Vec3),
    Cylinder {
        radius: f32,
        height: f32,
    },
    Sphere(f32),
    /// Vertices (model-root space) of the emitter meshes.
    Points(Vec<Vec3>),
    /// Points on a surface and their outward normals (model-root
    /// space): a particle is born at one and leaves along its normal, at
    /// the emitter's speed (an effect shader's particles over an
    /// actor's skin). The emitter's directions are not used.
    Surface(Vec<(Vec3, Vec3)>),
}

/// A track: constant or keyed.
#[derive(Debug, Clone, PartialEq)]
pub enum Track<T> {
    Const(T),
    Keys(KeyGroup<T>, Timing),
}

impl Track<f32> {
    pub fn at(&self, seconds: f64) -> f32 {
        match self {
            Track::Const(v) => *v,
            Track::Keys(g, t) => g.evaluate(t.local(seconds)).unwrap_or(0.0),
        }
    }
}

impl Track<bool> {
    pub fn at(&self, seconds: f64) -> bool {
        match self {
            Track::Const(v) => *v,
            Track::Keys(g, t) => g.evaluate(t.local(seconds)).unwrap_or(true),
        }
    }
}

/// One emitter of a system.
#[derive(Debug, Clone, PartialEq)]
pub struct EmitterDesc {
    pub name: Option<String>,
    pub volume: Volume,
    /// Emitter object → model root.
    pub frame: Mat4,
    pub speed: f32,
    pub speed_variation: f32,
    pub declination: f32,
    pub declination_variation: f32,
    pub planar_angle: f32,
    pub planar_angle_variation: f32,
    pub color: [f32; 4],
    pub radius: f32,
    pub radius_variation: f32,
    pub life_span: f32,
    pub life_span_variation: f32,
    /// Particles per second.
    pub birth_rate: Track<f32>,
    pub active: Track<bool>,
    /// Added to every particle's velocity at birth (model-root space; the
    /// effect shader's velocity). Zero for NIF emitters.
    pub velocity: Vec3,
    /// Acceleration along the direction a particle was sent, units/s²
    /// (the effect shader's acceleration along the normal). Zero for NIF
    /// emitters.
    pub direction_accel: f32,
}

/// A force on the particles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Force {
    /// Acceleration along `axis` (model-root space), `strength` units/s².
    Planar { axis: Vec3, strength: f32 },
    /// Acceleration toward `center` (model-root space).
    Spherical { center: Vec3, strength: f32 },
    /// Velocity lost per second, a share (0..=1).
    Drag(f32),
}

/// `BSPSysSimpleColorModifier`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimpleColor {
    pub fade_in: f32,
    pub fade_out: f32,
    pub color1_end: f32,
    pub color2_start: f32,
    pub color2_end: f32,
    pub colors: [[f32; 4]; 3],
    /// The age (0..=1) colour 3 is reached by; 1 for the NIF modifier.
    pub color3_at: f32,
}

impl SimpleColor {
    /// The colour of a particle at `age` (0..=1 of its life): colour 1
    /// up to `color1_end`, blending to colour 2 by `color2_start`, held
    /// to `color2_end`, then blending to colour 3 at the end; its alpha
    /// fades in over the first `fade_in` and out after `fade_out`.
    /// Unverified: how the original uses "colour 1 start" (ignored).
    pub fn at(&self, age: f32) -> [f32; 4] {
        let [c1, c2, c3] = self.colors;
        let lerp = |a: [f32; 4], b: [f32; 4], t: f32| {
            let t = t.clamp(0.0, 1.0);
            [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * t)
        };
        let span = |a: f32, b: f32| if b > a { (age - a) / (b - a) } else { 1.0 };
        let mut c = if age <= self.color1_end {
            c1
        } else if age < self.color2_start {
            lerp(c1, c2, span(self.color1_end, self.color2_start))
        } else if age <= self.color2_end {
            c2
        } else {
            lerp(c2, c3, span(self.color2_end, self.color3_at))
        };
        let mut fade = 1.0;
        if self.fade_in > 0.0 && age < self.fade_in {
            fade = age / self.fade_in;
        }
        if self.fade_out < 1.0 && age > self.fade_out {
            fade = fade.min((1.0 - age) / (1.0 - self.fade_out));
        }
        c[3] *= fade.clamp(0.0, 1.0);
        c
    }
}

/// A sub-texture animation (`BSPSysSubTexModifier`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubTex {
    pub start: f32,
    pub start_fudge: f32,
    pub end: f32,
    pub loop_start: f32,
    pub frame_count: f32,
}

/// Everything a particle system of a model is.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSystemDesc {
    pub name: Option<String>,
    /// The system's node → model root.
    pub frame: Mat4,
    pub world_space: bool,
    pub max: usize,
    pub material: Material,
    pub emitters: Vec<EmitterDesc>,
    pub forces: Vec<Force>,
    pub color: Option<SimpleColor>,
    /// Size over the life, evenly spaced keys.
    pub scales: Vec<f32>,
    /// Initial angle and its variation, speed and its variation
    /// (radians), random sign.
    pub rotation: Option<([f32; 4], bool)>,
    /// Atlas cells (left, top, right, bottom) and the animation.
    pub cells: Vec<[f32; 4]>,
    pub subtex: Option<SubTex>,
}

fn v3(v: [f32; 3]) -> Vec3 {
    Vec3::from(v)
}

/// The root-space transform of block `r`, if any root reaches it.
fn frame_of(nif: &Nif, r: Ref) -> Option<Mat4> {
    r.and_then(|i| nif.transform_of(i))
        .map(|t| transform_to_mat4(&t))
}

/// `m` without its rotation: its translation and scale.
fn unturned(m: Mat4) -> Mat4 {
    let (scale, _, translation) = m.to_scale_rotation_translation();
    Mat4::from_scale_rotation_translation(scale, Quat::IDENTITY, translation)
}

fn float_track(nif: &Nif, interp: Ref, timing: Timing) -> Option<Track<f32>> {
    let i = nif.get_ref::<Interpolator>(interp)?;
    let Interpolator::Float { value, data } = i else {
        return None;
    };
    match nif.get_ref::<AnimData>(*data) {
        Some(AnimData::Float(g)) if !g.keys.is_empty() => Some(Track::Keys(g.clone(), timing)),
        _ => value.is_finite().then_some(Track::Const(*value)),
    }
}

fn bool_track(nif: &Nif, interp: Ref, timing: Timing) -> Option<Track<bool>> {
    let i = nif.get_ref::<Interpolator>(interp)?;
    let Interpolator::Bool { value, data } = i else {
        return None;
    };
    match nif.get_ref::<AnimData>(*data) {
        Some(AnimData::Bool(g)) if !g.keys.is_empty() => Some(Track::Keys(g.clone(), timing)),
        _ => Some(Track::Const(*value)),
    }
}

/// Vertices of the shapes a mesh emitter names, in model-root space (at
/// most 256 of them).
fn mesh_points(nif: &Nif, meshes: &[Ref]) -> Vec<Vec3> {
    let wanted: Vec<u32> = meshes.iter().flatten().copied().collect();
    let mut out = Vec::new();
    for m in nif.meshes().flatten() {
        if !wanted.contains(&m.block) {
            continue;
        }
        let xf = transform_to_mat4(&m.transform);
        let step = (m.positions.len() / 256).max(1);
        out.extend(
            m.positions
                .iter()
                .step_by(step)
                .map(|p| xf.transform_point3(v3(*p))),
        );
    }
    out.truncate(256);
    out
}

impl ParticleSystemDesc {
    /// Reads the system at block `index` of `nif`; None when it is not
    /// one, has no emitter, or names no shader property: with the default
    /// material its quads are solid black squares (#461; six systems in
    /// the game's archives, three of them `NiMeshParticleSystem`s).
    /// TODO(unverified): what the original shows for them.
    pub fn from_nif(nif: &Nif, index: u32) -> Option<ParticleSystemDesc> {
        let sys = nif.get::<ParticleSystem>(index)?;
        nif.resolve(sys.shader_property)?;
        let frame = nif
            .transform_of(index)
            .map_or(Mat4::IDENTITY, |t| transform_to_mat4(&t));
        let data = nif.get_ref::<ParticleData>(sys.data);
        let alpha = nif.get_ref::<sky_nif::NiAlphaProperty>(sys.alpha_property);
        let mut material = match nif.get_ref::<sky_nif::BSEffectShaderProperty>(sys.shader_property)
        {
            Some(e) => Material::from_effect(e, alpha),
            None => Material {
                alpha: alpha.map(AlphaState::from_nif).unwrap_or_default(),
                shading: crate::material::Shading::Effect,
                ..Material::default()
            },
        };
        // Particles are quads facing the camera: never culled, never
        // writing depth.
        material.two_sided = true;
        material.z_write = false;
        material.vertex_colors = true;
        material.vertex_alpha = true;
        let max = data
            .map_or(64, |d| usize::from(d.max_particles))
            .clamp(1, MAX_PARTICLES);
        let cells = data
            .map(|d| {
                d.subtexture_offsets
                    .iter()
                    .map(|&c| atlas_cell(c))
                    .collect()
            })
            .unwrap_or_default();
        // The emitter controllers on the system, by modifier name.
        let mut controllers: Vec<&Controller> = Vec::new();
        let mut next = sys.av.net.controller;
        for _ in 0..32 {
            let Some(c) = nif.get_ref::<Controller>(next) else {
                break;
            };
            controllers.push(c);
            next = c.base.next;
        }
        let mut desc = ParticleSystemDesc {
            name: sys.av.net.name.clone(),
            frame,
            world_space: sys.world_space,
            max,
            material,
            emitters: Vec::new(),
            forces: Vec::new(),
            color: None,
            scales: Vec::new(),
            rotation: None,
            cells,
            subtex: None,
        };
        for m in sys
            .modifiers
            .iter()
            .filter_map(|&r| nif.get_ref::<PSysModifier>(r))
        {
            if !m.active {
                continue;
            }
            desc.add_modifier(nif, m, &controllers);
        }
        // An add-on model sends its particles by the node that names it:
        // many turn a node inside a quarter turn, the same as the naming
        // node's, and both applied drop a flame straight down. No page
        // says it; the game's models show it (docs/rendering.md).
        // TODO(unverified): that the original ignores these turns and
        // keeps the translations, and what it does with those of the
        // gravity nodes (kept here).
        if nif
            .roots()
            .any(|(i, _)| nif.type_name(i) == Some("BSMasterParticleSystem"))
        {
            for e in &mut desc.emitters {
                e.frame = unturned(e.frame);
            }
        }
        (!desc.emitters.is_empty()).then_some(desc)
    }

    fn add_modifier(&mut self, nif: &Nif, m: &PSysModifier, controllers: &[&Controller]) {
        match &m.kind {
            PSysKind::Emitter {
                emitter,
                emitter_object,
                shape,
            } => {
                let frame = frame_of(nif, *emitter_object).unwrap_or(self.frame);
                let volume = match shape {
                    EmitterShape::Box {
                        width,
                        height,
                        depth,
                    } => Volume::Box(Vec3::new(*width, *height, *depth)),
                    EmitterShape::Cylinder { radius, height } => Volume::Cylinder {
                        radius: *radius,
                        height: *height,
                    },
                    EmitterShape::Sphere { radius } => Volume::Sphere(*radius),
                    EmitterShape::Mesh { meshes, .. } => Volume::Points(mesh_points(nif, meshes)),
                };
                let ctl = controllers.iter().find(|c| match &c.kind {
                    ControllerKind::PSysEmitter { modifier_name, .. } => {
                        modifier_name.as_deref() == m.name.as_deref()
                    }
                    _ => false,
                });
                let (birth_rate, active) = match ctl {
                    Some(c) => {
                        let timing = Timing::of(c);
                        let vis = match &c.kind {
                            ControllerKind::PSysEmitter {
                                visibility_interpolator,
                                ..
                            } => bool_track(nif, *visibility_interpolator, timing),
                            _ => None,
                        };
                        (
                            float_track(nif, c.interpolator, timing).unwrap_or(Track::Const(0.0)),
                            vis.unwrap_or(Track::Const(true)),
                        )
                    }
                    None => (Track::Const(0.0), Track::Const(true)),
                };
                let e = emitter;
                self.emitters.push(EmitterDesc {
                    name: m.name.clone(),
                    volume,
                    frame,
                    speed: e.speed,
                    speed_variation: e.speed_variation,
                    declination: e.declination,
                    declination_variation: e.declination_variation,
                    planar_angle: e.planar_angle,
                    planar_angle_variation: e.planar_angle_variation,
                    color: e.initial_color,
                    radius: e.initial_radius,
                    radius_variation: e.radius_variation,
                    life_span: e.life_span,
                    life_span_variation: e.life_span_variation,
                    birth_rate,
                    active,
                    velocity: Vec3::ZERO,
                    direction_accel: 0.0,
                });
            }
            PSysKind::Gravity {
                gravity_object,
                axis,
                strength,
                force_type,
                ..
            } => {
                let obj = frame_of(nif, *gravity_object).unwrap_or(self.frame);
                self.forces.push(if *force_type == 1 {
                    Force::Spherical {
                        center: obj.w_axis.truncate(),
                        strength: *strength,
                    }
                } else {
                    Force::Planar {
                        axis: obj.transform_vector3(v3(*axis)).normalize_or_zero(),
                        strength: *strength,
                    }
                });
            }
            PSysKind::Drag { percentage, .. } => {
                self.forces.push(Force::Drag(percentage.clamp(0.0, 1.0)));
            }
            PSysKind::SimpleColor {
                fade_in,
                fade_out,
                color1_end,
                color2_end,
                color2_start,
                colors,
                ..
            } => {
                self.color = Some(SimpleColor {
                    fade_in: *fade_in,
                    fade_out: *fade_out,
                    color1_end: *color1_end,
                    color2_start: *color2_start,
                    color2_end: *color2_end,
                    colors: *colors,
                    color3_at: 1.0,
                });
            }
            PSysKind::Scale { scales } => self.scales = scales.clone(),
            PSysKind::Rotation {
                speed,
                speed_variation,
                angle,
                angle_variation,
                random_speed_sign,
                ..
            } => {
                self.rotation = Some((
                    [*angle, *angle_variation, *speed, *speed_variation],
                    *random_speed_sign,
                ));
            }
            PSysKind::SubTexture {
                start_frame,
                start_frame_fudge,
                end_frame,
                loop_start_frame,
                frame_count,
                ..
            } => {
                self.subtex = Some(SubTex {
                    start: *start_frame,
                    start_fudge: *start_frame_fudge,
                    end: *end_frame,
                    loop_start: *loop_start_frame,
                    frame_count: *frame_count,
                });
            }
            _ => {}
        }
    }

    /// The size factor at `age` (0..=1): the scale keys, evenly spaced
    /// over the life, linearly between.
    pub fn scale_at(&self, age: f32) -> f32 {
        match self.scales.len() {
            0 => 1.0,
            1 => self.scales[0],
            n => {
                let x = age.clamp(0.0, 1.0) * (n - 1) as f32;
                let i = (x.floor() as usize).min(n - 2);
                let t = x - i as f32;
                self.scales[i] + (self.scales[i + 1] - self.scales[i]) * t
            }
        }
    }
}

/// A small deterministic random source (xorshift).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// Uniform in 0..1.
    pub fn unit(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }

    /// `value` varied over a range of `variation` centred on it.
    pub fn vary(&mut self, value: f32, variation: f32) -> f32 {
        value + variation * (self.unit() - 0.5)
    }
}

/// The direction an emitter sends a particle, in emitter space:
/// `declination` from +Z, turned `planar` about it.
pub fn emit_direction(declination: f32, planar: f32) -> Vec3 {
    let (sd, cd) = declination.sin_cos();
    let (sp, cp) = planar.sin_cos();
    Vec3::new(sd * cp, sd * sp, cd)
}

/// A point inside `volume` for the random numbers `r` (each 0..1), in
/// emitter space.
pub fn volume_point(volume: &Volume, r: [f32; 3]) -> Vec3 {
    let c = |x: f32| x - 0.5;
    match volume {
        Volume::Box(size) => Vec3::new(c(r[0]), c(r[1]), c(r[2])) * *size,
        Volume::Cylinder { radius, height } => {
            let a = r[0] * std::f32::consts::TAU;
            let d = radius * r[1].sqrt();
            Vec3::new(d * a.cos(), d * a.sin(), c(r[2]) * height)
        }
        Volume::Sphere(radius) => {
            let z = r[0] * 2.0 - 1.0;
            let a = r[1] * std::f32::consts::TAU;
            let s = (1.0 - z * z).max(0.0).sqrt();
            Vec3::new(s * a.cos(), s * a.sin(), z) * radius * r[2].cbrt()
        }
        Volume::Points(p) if !p.is_empty() => {
            let i = ((r[0] * p.len() as f32) as usize).min(p.len() - 1);
            p[i]
        }
        Volume::Surface(p) if !p.is_empty() => {
            let i = ((r[0] * p.len() as f32) as usize).min(p.len() - 1);
            p[i].0
        }
        Volume::Points(_) | Volume::Surface(_) => Vec3::ZERO,
    }
}

/// One particle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    /// World space (or system space for a local system).
    pub position: Vec3,
    pub velocity: Vec3,
    pub age: f32,
    pub life: f32,
    pub radius: f32,
    pub color: [f32; 4],
    pub angle: f32,
    pub spin: f32,
    pub frame0: f32,
    /// Acceleration of this particle alone (along the direction it was
    /// sent), on top of the system's forces.
    pub accel: Vec3,
}

/// A running particle system.
#[derive(Debug, Clone)]
pub struct ParticleSim {
    pub particles: Vec<Particle>,
    /// Births owed (fractions carry to the next step).
    owed: Vec<f32>,
    rng: Rng,
    /// Seconds since it started.
    pub time: f64,
    /// Stop emitting (the effect is ending); live particles finish.
    pub stopping: bool,
}

impl ParticleSim {
    pub fn new(desc: &ParticleSystemDesc, seed: u64) -> ParticleSim {
        ParticleSim {
            particles: Vec::with_capacity(desc.max.min(64)),
            owed: vec![0.0; desc.emitters.len()],
            rng: Rng::new(seed),
            time: 0.0,
            stopping: false,
        }
    }

    /// Advances `dt` seconds with the model placed at `model` (model
    /// root → world).
    pub fn step(&mut self, desc: &ParticleSystemDesc, model: Mat4, dt: f32) {
        let dt = dt.clamp(0.0, 0.25);
        self.time += f64::from(dt);
        // Space particles live in: world, or the model root.
        let to_space = if desc.world_space {
            model
        } else {
            Mat4::IDENTITY
        };
        // Age, move, die.
        for p in &mut self.particles {
            p.age += dt;
            let mut accel = Vec3::ZERO;
            for f in &desc.forces {
                match *f {
                    Force::Planar { axis, strength } => {
                        accel += to_space.transform_vector3(axis).normalize_or_zero() * strength;
                    }
                    Force::Spherical { center, strength } => {
                        let c = to_space.transform_point3(center);
                        accel += (c - p.position).normalize_or_zero() * strength;
                    }
                    Force::Drag(share) => p.velocity *= (1.0 - share * dt).max(0.0),
                }
            }
            p.velocity += (accel + p.accel) * dt;
            p.position += p.velocity * dt;
            p.angle += p.spin * dt;
        }
        self.particles.retain(|p| p.age < p.life);
        if self.stopping {
            return;
        }
        for (i, e) in desc.emitters.iter().enumerate() {
            // A surface with no points yet (an actor not posed): nothing
            // is born, and nothing is owed.
            if matches!(&e.volume, Volume::Surface(s) if s.is_empty()) {
                continue;
            }
            if !e.active.at(self.time) {
                continue;
            }
            let rate = e.birth_rate.at(self.time).max(0.0);
            let owed = self.owed[i] + rate * dt;
            let n = owed.floor();
            self.owed[i] = owed - n;
            let frame = to_space * e.frame;
            for _ in 0..(n as usize).min(desc.max) {
                if self.particles.len() >= desc.max {
                    break;
                }
                let p = self.emit(desc, e, frame);
                self.particles.push(p);
            }
        }
    }

    fn emit(&mut self, desc: &ParticleSystemDesc, e: &EmitterDesc, frame: Mat4) -> Particle {
        let r = &mut self.rng;
        let r3 = [r.unit(), r.unit(), r.unit()];
        let local = volume_point(&e.volume, r3);
        // Mesh and surface points are already in model-root space.
        let position = match e.volume {
            Volume::Points(_) | Volume::Surface(_) => frame * e.frame.inverse() * local.extend(1.0),
            _ => frame * local.extend(1.0),
        }
        .truncate();
        let dir = match &e.volume {
            // Along the surface normal there.
            Volume::Surface(s) => {
                let i = ((r3[0] * s.len() as f32) as usize).min(s.len().saturating_sub(1));
                let n = s.get(i).map_or(Vec3::Z, |p| p.1);
                (frame * e.frame.inverse())
                    .transform_vector3(n)
                    .normalize_or_zero()
            }
            _ => {
                let d = emit_direction(
                    r.vary(e.declination, e.declination_variation),
                    r.vary(e.planar_angle, e.planar_angle_variation),
                );
                frame.transform_vector3(d).normalize_or_zero()
            }
        };
        let speed = r.vary(e.speed, e.speed_variation).max(0.0);
        let velocity = dir * speed + e.velocity;
        // `max` first: it turns a NaN into the minimum.
        let life = r
            .vary(e.life_span, e.life_span_variation)
            .max(MIN_LIFE)
            .clamp(MIN_LIFE, MAX_LIFE);
        let scale = frame.x_axis.truncate().length();
        let radius = r.vary(e.radius, e.radius_variation).max(0.0) * scale;
        let (angle, spin) = match desc.rotation {
            Some(([a, av, s, sv], random_sign)) => {
                let spin = r.vary(s, sv);
                let sign = if random_sign && r.unit() < 0.5 {
                    -1.0
                } else {
                    1.0
                };
                (r.vary(a, av), spin * sign)
            }
            None => (0.0, 0.0),
        };
        let frame0 = desc
            .subtex
            .map_or(0.0, |s| (s.start + s.start_fudge * r.unit()).floor());
        Particle {
            position,
            velocity,
            age: 0.0,
            life,
            radius,
            color: e.color,
            angle,
            spin,
            frame0,
            accel: dir * e.direction_accel,
        }
    }

    /// Whether it has nothing left to show and will not emit again.
    pub fn finished(&self) -> bool {
        self.stopping && self.particles.is_empty()
    }

    /// The particles as quads facing a camera at `eye` with `up` as its
    /// up: four vertices per particle (world space) and six indices,
    /// appended to `vertices`/`indices` (indices offset by the vertices
    /// already there). `model` places a local-space system.
    pub fn quads(
        &self,
        desc: &ParticleSystemDesc,
        model: Mat4,
        eye: Vec3,
        up: Vec3,
        vertices: &mut Vec<crate::mesh::Vertex>,
        indices: &mut Vec<u32>,
    ) {
        let to_world = if desc.world_space {
            Mat4::IDENTITY
        } else {
            model
        };
        for p in &self.particles {
            let age = (p.age / p.life).clamp(0.0, 1.0);
            let at = to_world.transform_point3(p.position);
            let size = p.radius * desc.scale_at(age);
            if size <= 0.0 {
                continue;
            }
            let color = desc.color.map_or(p.color, |c| {
                let k = c.at(age);
                [0, 1, 2, 3].map(|i| k[i] * p.color[i])
            });
            if color[3] <= 0.0 {
                continue;
            }
            let back = (eye - at).normalize_or(Vec3::Y);
            let right = up.cross(back).normalize_or(Vec3::X);
            let true_up = back.cross(right);
            let (s, c) = p.angle.sin_cos();
            let rx = (right * c + true_up * s) * size;
            let uy = (true_up * c - right * s) * size;
            let cell = self.cell(desc, p, age);
            let base = vertices.len() as u32;
            let rgba = color.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
            let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
            for (x, y) in corners {
                let pos = at + rx * x + uy * y;
                let uv = Vec2::new(
                    if x < 0.0 { cell[0] } else { cell[2] },
                    if y > 0.0 { cell[1] } else { cell[3] },
                );
                vertices.push(crate::mesh::Vertex {
                    position: pos.to_array(),
                    normal: back.to_array(),
                    tangent: [right.x, right.y, right.z, 1.0],
                    uv: uv.to_array(),
                    color: rgba,
                });
            }
            indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }

    /// The atlas cell a particle shows at `age`.
    fn cell(&self, desc: &ParticleSystemDesc, p: &Particle, age: f32) -> [f32; 4] {
        let n = desc.cells.len();
        if n == 0 {
            return [0.0, 0.0, 1.0, 1.0];
        }
        let frame = match desc.subtex {
            Some(s) => {
                let end = if s.end > s.start {
                    s.end
                } else {
                    n as f32 - 1.0
                };
                let span = (end - p.frame0).max(0.0);
                let count = if s.frame_count > 0.0 {
                    s.frame_count
                } else {
                    span + 1.0
                };
                let f = p.frame0 + (age * count).floor();
                if f > end {
                    let loop_span = (end - s.loop_start + 1.0).max(1.0);
                    s.loop_start + (f - s.loop_start).rem_euclid(loop_span)
                } else {
                    f
                }
            }
            None => p.frame0,
        };
        desc.cells[(frame.max(0.0) as usize).min(n - 1)]
    }
}

/// An atlas cell (left, top, right, bottom) from a NIF subtexture
/// offset: its left and width, top and height. Read off the vanilla
/// atlases (`fxfireatlas04.dds`, eight cells stacked: `(0, 1, i/8, 1/8)`;
/// `fxsparkfieldgreysmall.dds`, two by two: `(0.5, 0.5, 0, 0.5)` is the
/// top right).
pub fn atlas_cell(c: [f32; 4]) -> [f32; 4] {
    [c[0], c[2], c[0] + c[1], c[2] + c[3]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_cells_are_left_width_top_height() {
        assert_eq!(atlas_cell([0.0, 1.0, 0.25, 0.125]), [0.0, 0.25, 1.0, 0.375]);
        assert_eq!(atlas_cell([0.5, 0.5, 0.0, 0.5]), [0.5, 0.0, 1.0, 0.5]);
    }

    fn desc(volume: Volume) -> ParticleSystemDesc {
        ParticleSystemDesc {
            name: None,
            frame: Mat4::IDENTITY,
            world_space: true,
            max: 100,
            material: Material::default(),
            emitters: vec![EmitterDesc {
                name: None,
                volume,
                frame: Mat4::IDENTITY,
                speed: 10.0,
                speed_variation: 0.0,
                declination: 0.0,
                declination_variation: 0.0,
                planar_angle: 0.0,
                planar_angle_variation: 0.0,
                color: [1.0; 4],
                radius: 2.0,
                radius_variation: 0.0,
                life_span: 1.0,
                life_span_variation: 0.0,
                birth_rate: Track::Const(10.0),
                active: Track::Const(true),
                velocity: Vec3::ZERO,
                direction_accel: 0.0,
            }],
            forces: Vec::new(),
            color: None,
            scales: Vec::new(),
            rotation: None,
            cells: Vec::new(),
            subtex: None,
        }
    }

    #[test]
    fn directions_follow_declination_and_planar_angle() {
        assert!((emit_direction(0.0, 1.0) - Vec3::Z).length() < 1e-6);
        let side = emit_direction(std::f32::consts::FRAC_PI_2, 0.0);
        assert!((side - Vec3::X).length() < 1e-6);
        let turned = emit_direction(std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
        assert!((turned - Vec3::Y).length() < 1e-6);
        let down = emit_direction(std::f32::consts::PI, 0.0);
        assert!((down + Vec3::Z).length() < 1e-5);
    }

    #[test]
    fn volumes_hold_their_points() {
        let mut rng = Rng::new(7);
        for _ in 0..500 {
            let r = [rng.unit(), rng.unit(), rng.unit()];
            assert!(r.iter().all(|x| (0.0..1.0).contains(x)));
            let b = volume_point(&Volume::Box(Vec3::new(10.0, 4.0, 2.0)), r);
            assert!(b.x.abs() <= 5.0 && b.y.abs() <= 2.0 && b.z.abs() <= 1.0);
            let s = volume_point(&Volume::Sphere(3.0), r);
            assert!(s.length() <= 3.0 + 1e-4);
            let c = volume_point(
                &Volume::Cylinder {
                    radius: 2.0,
                    height: 6.0,
                },
                r,
            );
            assert!(c.truncate().length() <= 2.0 + 1e-4 && c.z.abs() <= 3.0);
        }
        let pts = Volume::Points(vec![Vec3::X, Vec3::Y]);
        assert_eq!(volume_point(&pts, [0.0, 0.0, 0.0]), Vec3::X);
        assert_eq!(volume_point(&pts, [0.99, 0.0, 0.0]), Vec3::Y);
    }

    #[test]
    fn the_birth_rate_sets_how_many_are_born() {
        let d = desc(Volume::Sphere(0.0));
        let mut sim = ParticleSim::new(&d, 1);
        // 10 per second for half a second, in small steps.
        for _ in 0..50 {
            sim.step(&d, Mat4::IDENTITY, 0.01);
        }
        assert_eq!(sim.particles.len(), 5);
        // They move along +Z at the emitter's speed.
        let p = sim.particles[0];
        assert!((p.velocity - Vec3::Z * 10.0).length() < 1e-4);
        assert!(p.position.z > 0.0);
        // After their life they die; a stopping system empties.
        sim.stopping = true;
        for _ in 0..120 {
            sim.step(&d, Mat4::IDENTITY, 0.01);
        }
        assert!(sim.finished());
    }

    #[test]
    fn a_life_span_without_bound_is_clamped() {
        for span in [f32::INFINITY, 1.0e9, f32::NAN, -5.0] {
            let mut d = desc(Volume::Sphere(0.0));
            d.emitters[0].life_span = span;
            let mut sim = ParticleSim::new(&d, 3);
            sim.step(&d, Mat4::IDENTITY, 0.5);
            assert!(!sim.particles.is_empty());
            assert!(
                sim.particles
                    .iter()
                    .all(|p| (MIN_LIFE..=MAX_LIFE).contains(&p.life)),
                "{span}"
            );
            // Stopped, the system empties within the longest life.
            sim.stopping = true;
            // A step is at most a quarter second.
            for _ in 0..(MAX_LIFE as usize * 4 + 8) {
                sim.step(&d, Mat4::IDENTITY, 0.25);
            }
            assert!(sim.finished(), "{span}");
        }
    }

    #[test]
    fn a_world_space_system_leaves_its_particles_behind() {
        let d = desc(Volume::Sphere(0.0));
        let mut sim = ParticleSim::new(&d, 2);
        sim.step(&d, Mat4::IDENTITY, 0.2);
        let born = sim.particles[0].position;
        assert!(born.x.abs() < 1e-3, "born at the emitter: {born}");
        // The model moves away; the particle stays (only its own speed).
        let moved = Mat4::from_translation(Vec3::new(100.0, 0.0, 0.0));
        sim.step(&d, moved, 0.0);
        assert!(sim.particles[0].position.x.abs() < 1e-3);
        // New ones are born where the model is now.
        sim.step(&d, moved, 0.2);
        assert!(sim.particles.iter().any(|p| p.position.x > 99.0));
    }

    #[test]
    fn gravity_pulls_along_its_axis() {
        let mut d = desc(Volume::Sphere(0.0));
        d.emitters[0].speed = 0.0;
        d.forces.push(Force::Planar {
            axis: -Vec3::Z,
            strength: 100.0,
        });
        let mut sim = ParticleSim::new(&d, 3);
        sim.step(&d, Mat4::IDENTITY, 0.1);
        sim.step(&d, Mat4::IDENTITY, 0.1);
        assert!(sim.particles[0].velocity.z < -9.0);
    }

    #[test]
    fn simple_color_blends_its_keys_and_fades() {
        let c = SimpleColor {
            fade_in: 0.1,
            fade_out: 0.9,
            color1_end: 0.2,
            color2_start: 0.4,
            color2_end: 0.6,
            colors: [
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0, 1.0],
            ],
            color3_at: 1.0,
        };
        assert_eq!(c.at(0.0)[3], 0.0, "fades in from nothing");
        assert_eq!(c.at(0.15), [1.0, 0.0, 0.0, 1.0]);
        let mid = c.at(0.3);
        assert!((mid[0] - 0.5).abs() < 1e-5 && (mid[1] - 0.5).abs() < 1e-5);
        assert_eq!(c.at(0.5), [0.0, 1.0, 0.0, 1.0]);
        let late = c.at(0.95);
        assert!(late[2] > 0.8 && (late[3] - 0.5).abs() < 1e-4, "{late:?}");
    }

    #[test]
    fn scales_are_spread_over_the_life() {
        let mut d = desc(Volume::Sphere(0.0));
        assert_eq!(d.scale_at(0.5), 1.0);
        d.scales = vec![0.0, 1.0, 0.5];
        assert_eq!(d.scale_at(0.0), 0.0);
        assert_eq!(d.scale_at(0.25), 0.5);
        assert_eq!(d.scale_at(0.5), 1.0);
        assert_eq!(d.scale_at(1.0), 0.5);
    }

    #[test]
    fn quads_face_the_camera() {
        let d = desc(Volume::Sphere(0.0));
        let mut sim = ParticleSim::new(&d, 4);
        sim.step(&d, Mat4::IDENTITY, 0.1);
        let (mut v, mut i) = (Vec::new(), Vec::new());
        let eye = Vec3::new(0.0, -100.0, 0.0);
        sim.quads(&d, Mat4::IDENTITY, eye, Vec3::Z, &mut v, &mut i);
        assert_eq!(v.len(), 4);
        assert_eq!(i, [0, 1, 2, 0, 2, 3]);
        // The quad lies across the view: every corner at the particle's
        // distance along the view, 2 units (its radius) off centre.
        let at = sim.particles[0].position;
        for c in &v {
            let p = Vec3::from(c.position);
            assert!(((p - at).y).abs() < 1e-4);
            assert!(((p - at).length() - 2.0 * 2f32.sqrt()).abs() < 1e-3);
        }
    }

    #[test]
    fn sub_textures_step_through_the_atlas() {
        let mut d = desc(Volume::Sphere(0.0));
        d.cells = (0..4)
            .map(|i| [i as f32 * 0.25, 0.0, (i + 1) as f32 * 0.25, 1.0])
            .collect();
        d.subtex = Some(SubTex {
            start: 0.0,
            start_fudge: 0.0,
            end: 3.0,
            loop_start: 0.0,
            frame_count: 4.0,
        });
        let sim = ParticleSim::new(&d, 5);
        let p = Particle {
            position: Vec3::ZERO,
            velocity: Vec3::ZERO,
            age: 0.0,
            life: 1.0,
            radius: 1.0,
            color: [1.0; 4],
            angle: 0.0,
            spin: 0.0,
            frame0: 0.0,
            accel: Vec3::ZERO,
        };
        assert_eq!(sim.cell(&d, &p, 0.0)[0], 0.0);
        assert_eq!(sim.cell(&d, &p, 0.6)[0], 0.5);
        assert_eq!(sim.cell(&d, &p, 0.99)[0], 0.75);
    }

    #[test]
    fn surface_particles_leave_along_their_normal_and_pick_up_their_own_pace() {
        let mut d = desc(Volume::Surface(vec![(Vec3::new(5.0, 0.0, 0.0), Vec3::X)]));
        d.emitters[0].velocity = Vec3::new(0.0, 0.0, 100.0);
        d.emitters[0].direction_accel = 30.0;
        let mut sim = ParticleSim::new(&d, 9);
        sim.step(&d, Mat4::IDENTITY, 0.5);
        assert!(!sim.particles.is_empty());
        for p in &sim.particles {
            assert_eq!(p.position, Vec3::new(5.0, 0.0, 0.0), "born on the surface");
            // The speed along the normal, and the shader's velocity on top.
            assert!((p.velocity - Vec3::new(10.0, 0.0, 100.0)).length() < 1e-4);
            assert!((p.accel - Vec3::new(30.0, 0.0, 0.0)).length() < 1e-4);
        }
        let before = sim.particles[0].velocity;
        sim.step(&d, Mat4::IDENTITY, 0.1);
        assert!((sim.particles[0].velocity.x - (before.x + 3.0)).abs() < 1e-3);
    }

    #[test]
    fn a_surface_without_points_births_nothing_and_owes_nothing() {
        let d = desc(Volume::Surface(Vec::new()));
        let mut sim = ParticleSim::new(&d, 9);
        sim.step(&d, Mat4::IDENTITY, 2.0);
        assert!(sim.particles.is_empty());
        let d = desc(Volume::Surface(vec![(Vec3::ZERO, Vec3::Z)]));
        sim.step(&d, Mat4::IDENTITY, 0.1);
        assert!(sim.particles.len() <= 1, "no births saved up for later");
    }

    #[test]
    fn simple_colour_can_reach_its_last_key_before_the_end() {
        let c = SimpleColor {
            fade_in: 0.0,
            fade_out: 1.0,
            color1_end: 0.0,
            color2_start: 0.2,
            color2_end: 0.2,
            colors: [[0.0; 4], [1.0; 4], [0.0, 0.0, 1.0, 0.5]],
            color3_at: 0.6,
        };
        assert_eq!(c.at(0.2), [1.0; 4]);
        assert_eq!(c.at(0.6), [0.0, 0.0, 1.0, 0.5]);
        assert_eq!(c.at(0.9), [0.0, 0.0, 1.0, 0.5], "held past its key");
    }
}
