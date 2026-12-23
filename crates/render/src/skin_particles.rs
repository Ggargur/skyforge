//! The particles an effect shader (`EFSH`) births over an actor's skin
//! (Flames' embers, frost mist): a particle system whose emitter is the
//! actor's own body.
//!
//! The body is its skinned bones: every bone of the actor's palette is a
//! segment from its node to its parent's, and a particle is born beside a
//! random point of a random segment (longer ones more often), leaving
//! along the direction away from the segment ([`skin_samples`]). The
//! original births them over the skin's triangles; this is a body-shaped
//! stand-in that needs no vertex data on the CPU. TODO(unverified): the
//! original's emission over the skin, and the birth rate as a count per
//! second over the whole body.
//!
//! The caller ([`crate::Scene::set_skin_particles`]) says each frame what
//! it wants and the birth rate; [`SkinFx`] keeps the simulations, one per
//! actor and slot, and drops them with the actor or once the births stop
//! and the last particle has died.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Vec3};

use crate::batch::MaterialId;
use crate::material::Material;
use crate::particles::{ParticleSim, ParticleSystemDesc, Rng, Track, Volume};
use crate::skin::{PaletteBone, Skeleton};

/// Skin particle systems playing at most, over every actor.
pub const MAX_SKIN_SYSTEMS: usize = 32;
/// Points of the body chosen each frame to be born at.
pub const SAMPLES_PER_FRAME: usize = 24;
/// Segments shorter than this (units) are not body (twist bones, nubs).
const MIN_SEGMENT: f32 = 1.5;
/// Longer ones are not either (a detached helper node).
const MAX_SEGMENT: f32 = 150.0;

/// What a shader asks of one actor, each frame it is shown.
#[derive(Debug, Clone)]
pub struct SkinParticles {
    /// The system: one emitter, its volume a [`Volume::Surface`] the
    /// scene fills, in world space.
    pub desc: Arc<ParticleSystemDesc>,
    /// Particles born per second now.
    pub rate: f32,
    /// How far from the body a particle is born (units).
    pub offset: f32,
}

/// Points on a posed body and their outward normals, in world space:
/// `count` of them, over the segments from each bone's node to its
/// parent's (`pose`: node → actor; `transform`: actor → world). Empty
/// while the actor has no usable bones.
pub fn skin_samples(
    skeleton: &Skeleton,
    bones: &[PaletteBone],
    pose: &[Mat4],
    transform: &Mat4,
    offset: f32,
    count: usize,
    rng: &mut Rng,
) -> Vec<(Vec3, Vec3)> {
    let mut segments: Vec<(Vec3, Vec3)> = Vec::new();
    let mut reach = Vec::new();
    let mut total = 0.0;
    for b in bones {
        let Some(n) = b.node else {
            continue;
        };
        let parent = skeleton.nodes.get(n).and_then(|s| s.parent);
        let (Some(a), Some(p)) = (pose.get(n), parent.and_then(|p| pose.get(p))) else {
            continue;
        };
        let (end, start) = (
            transform.transform_point3(a.w_axis.truncate()),
            transform.transform_point3(p.w_axis.truncate()),
        );
        let length = end.distance(start);
        if !(MIN_SEGMENT..=MAX_SEGMENT).contains(&length) {
            continue;
        }
        total += length;
        reach.push(total);
        segments.push((start, end));
    }
    if segments.is_empty() {
        return Vec::new();
    }
    let scale = transform.x_axis.truncate().length().max(0.01);
    (0..count)
        .map(|_| {
            let pick = rng.unit() * total;
            let i = reach.partition_point(|&r| r < pick).min(segments.len() - 1);
            let (start, end) = segments[i];
            let along = (end - start).normalize_or_zero();
            let point = start.lerp(end, rng.unit());
            // A random direction away from the segment.
            let random = Vec3::new(rng.unit() - 0.5, rng.unit() - 0.5, rng.unit() - 0.5);
            let out = (random - along * random.dot(along)).normalize_or(Vec3::Z);
            // A limb's girth: a share of its length.
            let girth = ((end - start).length() * 0.2).clamp(2.0 * scale, 9.0 * scale);
            (point + out * (girth + offset), out)
        })
        .collect()
}

/// A shader's particles over one actor.
struct SkinInst {
    source: Arc<ParticleSystemDesc>,
    desc: ParticleSystemDesc,
    sim: ParticleSim,
    material: MaterialId,
    textures: Vec<String>,
    rate: f32,
    offset: f32,
    /// The births stopped: it ends with the last particle.
    stopping: bool,
    rng: Rng,
}

/// A material a system bound, to be forgotten.
pub type Bound = (MaterialId, Vec<String>);

/// What [`SkinFx::step`] asks of the scene.
pub trait SkinHost {
    /// Whether the actor `key` is drawn.
    fn has_actor(&self, key: &str) -> bool;
    /// Makes the material of a new system.
    fn bind(&mut self, material: &Material) -> Bound;
    /// Points of the body of actor `key` ([`skin_samples`]).
    fn samples(&mut self, key: &str, offset: f32, rng: &mut Rng) -> Vec<(Vec3, Vec3)>;
    /// Draws a system's particles this frame.
    fn draw(
        &mut self,
        sim: &ParticleSim,
        desc: &ParticleSystemDesc,
        material: MaterialId,
        textures: &[String],
    );
}

/// The skin particle systems of a scene, by actor key and slot.
#[derive(Default)]
pub struct SkinFx {
    systems: HashMap<(String, u32), SkinInst>,
    pending: Vec<(String, u32, Option<SkinParticles>)>,
}

impl SkinFx {
    /// Asks for the slot `slot` of actor `key` to birth particles as
    /// `p` says (`None`: stop births; the live particles finish).
    pub fn set(&mut self, key: &str, slot: u32, p: Option<SkinParticles>) {
        self.pending.retain(|(k, s, _)| !(k == key && *s == slot));
        self.pending.push((key.to_owned(), slot, p));
    }

    /// Something was asked since the last step.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Systems playing.
    pub fn len(&self) -> usize {
        self.systems.len()
    }

    pub fn is_empty(&self) -> bool {
        self.systems.is_empty()
    }

    /// The material and textures of each system.
    pub(crate) fn materials(&self) -> impl Iterator<Item = (MaterialId, &[String])> {
        self.systems
            .values()
            .map(|s| (s.material, s.textures.as_slice()))
    }

    /// The slots playing on actor `key`.
    pub fn slots_on(&self, key: &str) -> Vec<u32> {
        self.systems
            .keys()
            .filter(|(k, _)| k == key)
            .map(|(_, s)| *s)
            .collect()
    }

    /// Applies what was asked and steps every system `dt` seconds,
    /// drawing each through `host`. Returns the materials of the systems
    /// that ended, for the caller to forget.
    pub fn step(&mut self, dt: f32, host: &mut dyn SkinHost) -> Vec<Bound> {
        let mut ended = Vec::new();
        for (key, slot, p) in std::mem::take(&mut self.pending) {
            let k = (key, slot);
            match p {
                Some(p) if host.has_actor(&k.0) => match self.systems.get_mut(&k) {
                    Some(s) if Arc::ptr_eq(&s.source, &p.desc) => {
                        s.rate = p.rate;
                        s.offset = p.offset;
                        s.stopping = false;
                    }
                    _ => {
                        if self.systems.len() >= MAX_SKIN_SYSTEMS && !self.systems.contains_key(&k)
                        {
                            continue;
                        }
                        let (material, textures) = host.bind(&p.desc.material);
                        let seed = k.0.bytes().fold(u64::from(k.1), |h, b| {
                            h.wrapping_mul(31).wrapping_add(u64::from(b))
                        });
                        let inst = SkinInst {
                            sim: ParticleSim::new(&p.desc, seed),
                            desc: (*p.desc).clone(),
                            source: p.desc,
                            material,
                            textures,
                            rate: p.rate,
                            offset: p.offset,
                            stopping: false,
                            rng: Rng::new(seed ^ 0x5EED),
                        };
                        if let Some(old) = self.systems.insert(k, inst) {
                            ended.push((old.material, old.textures));
                        }
                    }
                },
                Some(_) => {}
                None => {
                    if let Some(s) = self.systems.get_mut(&k) {
                        s.stopping = true;
                    }
                }
            }
        }
        let gone: Vec<(String, u32)> = self
            .systems
            .iter_mut()
            .filter_map(|(k, s)| {
                if !host.has_actor(&k.0) {
                    return Some(k.clone());
                }
                if !s.stopping {
                    let points = host.samples(&k.0, s.offset, &mut s.rng);
                    if let Some(e) = s.desc.emitters.first_mut() {
                        e.volume = Volume::Surface(points);
                        e.birth_rate = Track::Const(s.rate);
                    }
                }
                s.sim.stopping = s.stopping;
                s.sim.step(&s.desc, Mat4::IDENTITY, dt);
                host.draw(&s.sim, &s.desc, s.material, &s.textures);
                (s.stopping && s.sim.particles.is_empty()).then(|| k.clone())
            })
            .collect();
        for k in gone {
            if let Some(s) = self.systems.remove(&k) {
                ended.push((s.material, s.textures));
            }
        }
        ended
    }

    /// Drops every system (a scene torn down); returns their materials.
    pub fn clear(&mut self) -> Vec<Bound> {
        self.pending.clear();
        self.systems
            .drain()
            .map(|(_, s)| (s.material, s.textures))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::{EmitterDesc, ParticleSystemDesc};
    use crate::skin::SkeletonNode;

    /// A spine from the root straight up in three bones of 30 units.
    fn spine() -> (Skeleton, Vec<PaletteBone>, Vec<Mat4>) {
        let node = |name: &str, parent| SkeletonNode {
            name: name.into(),
            parent,
            local: Mat4::from_translation(Vec3::Z * 30.0),
        };
        let nodes = vec![
            node("root", None),
            node("spine0", Some(0)),
            node("spine1", Some(1)),
            node("head", Some(2)),
        ];
        let index = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.name.clone(), i))
            .collect();
        let pose = (0..4)
            .map(|i| Mat4::from_translation(Vec3::Z * 30.0 * i as f32))
            .collect();
        let bone = |n| PaletteBone {
            node: Some(n),
            fallback: Mat4::IDENTITY,
            bind: Mat4::IDENTITY,
        };
        (
            Skeleton {
                bones: Default::default(),
                nodes,
                index,
            },
            // The root has no parent: no segment.
            vec![bone(0), bone(1), bone(2), bone(3)],
            pose,
        )
    }

    #[test]
    fn samples_lie_beside_the_body_and_face_away_from_it() {
        let (skel, bones, pose) = spine();
        let at = Mat4::from_translation(Vec3::new(1000.0, 0.0, 0.0));
        let mut rng = Rng::new(3);
        let s = skin_samples(&skel, &bones, &pose, &at, 0.0, 200, &mut rng);
        assert_eq!(s.len(), 200);
        for (p, n) in &s {
            // Along the spine (x 1000, y 0, z 0..90), off it by its girth.
            let off = Vec3::new(p.x - 1000.0, p.y, 0.0);
            assert!((off.length() - 6.0).abs() < 1e-3, "{off:?}");
            assert!((-0.001..=90.001).contains(&p.z), "{p:?}");
            assert!((n.length() - 1.0).abs() < 1e-4);
            assert!(n.z.abs() < 1e-4, "away from the segment, not along it");
        }
        // The offset moves them out.
        let far = skin_samples(&skel, &bones, &pose, &at, 25.0, 10, &mut rng);
        assert!(
            far.iter()
                .all(|(p, _)| Vec3::new(p.x - 1000.0, p.y, 0.0).length() > 30.0)
        );
    }

    #[test]
    fn a_body_without_usable_bones_has_no_samples() {
        let (skel, bones, pose) = spine();
        let mut rng = Rng::new(1);
        assert!(
            skin_samples(&skel, &bones[..1], &pose, &Mat4::IDENTITY, 0.0, 8, &mut rng).is_empty()
        );
        assert!(skin_samples(&skel, &bones, &[], &Mat4::IDENTITY, 0.0, 8, &mut rng).is_empty());
        let tiny: Vec<Mat4> = vec![Mat4::IDENTITY; 4];
        assert!(skin_samples(&skel, &bones, &tiny, &Mat4::IDENTITY, 0.0, 8, &mut rng).is_empty());
    }

    fn desc() -> Arc<ParticleSystemDesc> {
        Arc::new(ParticleSystemDesc {
            name: None,
            frame: Mat4::IDENTITY,
            world_space: true,
            max: 64,
            material: Material::default(),
            emitters: vec![EmitterDesc {
                name: None,
                volume: Volume::Surface(Vec::new()),
                frame: Mat4::IDENTITY,
                speed: 10.0,
                speed_variation: 0.0,
                declination: 0.0,
                declination_variation: 0.0,
                planar_angle: 0.0,
                planar_angle_variation: 0.0,
                color: [1.0; 4],
                radius: 1.0,
                radius_variation: 0.0,
                life_span: 0.5,
                life_span_variation: 0.0,
                birth_rate: Track::Const(0.0),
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
        })
    }

    /// A host with an actor "a" drawn (or not), a fake binder and the
    /// samples of a point.
    struct Host {
        actor: bool,
        drawn: usize,
    }

    impl SkinHost for Host {
        fn has_actor(&self, key: &str) -> bool {
            self.actor && key == "a"
        }
        fn bind(&mut self, _: &Material) -> Bound {
            (MaterialId(7), vec!["t".to_owned()])
        }
        fn samples(&mut self, _: &str, _: f32, _: &mut Rng) -> Vec<(Vec3, Vec3)> {
            vec![(Vec3::new(0.0, 0.0, 50.0), Vec3::X)]
        }
        fn draw(&mut self, sim: &ParticleSim, _: &ParticleSystemDesc, m: MaterialId, _: &[String]) {
            assert_eq!(m, MaterialId(7));
            self.drawn += sim.particles.len();
        }
    }

    /// One step; returns what was drawn and the ended materials.
    fn step(fx: &mut SkinFx, actor: bool, dt: f32) -> (usize, Vec<Bound>) {
        let mut host = Host { actor, drawn: 0 };
        let ended = fx.step(dt, &mut host);
        (host.drawn, ended)
    }

    #[test]
    fn particles_are_born_while_asked_for_and_die_out_after() {
        let mut fx = SkinFx::default();
        let d = desc();
        let ask = |fx: &mut SkinFx| {
            fx.set(
                "a",
                1,
                Some(SkinParticles {
                    desc: Arc::clone(&d),
                    rate: 100.0,
                    offset: 0.0,
                }),
            );
        };
        ask(&mut fx);
        let (drawn, _) = step(&mut fx, true, 0.1);
        assert!(drawn >= 5, "born over the body: {drawn}");
        assert_eq!(fx.slots_on("a"), [1]);
        // Asked again with the same shader: the same system goes on.
        ask(&mut fx);
        step(&mut fx, true, 0.1);
        assert_eq!(fx.len(), 1);
        // Not asked for any more: no new births; the live ones finish
        // (0.5 s) and the system goes, its material to be forgotten.
        fx.set("a", 1, None);
        let (_, ended) = step(&mut fx, true, 0.1);
        assert!(ended.is_empty(), "still alive");
        let mut ended_all = Vec::new();
        for _ in 0..8 {
            ended_all.extend(step(&mut fx, true, 0.1).1);
        }
        assert_eq!(ended_all, [(MaterialId(7), vec!["t".to_owned()])]);
        assert!(fx.is_empty());
    }

    #[test]
    fn a_system_goes_with_its_actor_and_is_never_started_for_an_absent_one() {
        let mut fx = SkinFx::default();
        let d = desc();
        let mk = |rate| SkinParticles {
            desc: Arc::clone(&d),
            rate,
            offset: 0.0,
        };
        // No such actor: nothing is bound.
        fx.set("a", 1, Some(mk(50.0)));
        let (drawn, ended) = step(&mut fx, false, 0.1);
        assert_eq!((drawn, ended.len(), fx.len()), (0, 0, 0));
        // Playing, then the actor leaves (its cell unloaded, a save was
        // loaded): the system goes at once, particles and all.
        fx.set("a", 1, Some(mk(50.0)));
        step(&mut fx, true, 0.1);
        assert_eq!(fx.len(), 1);
        let (_, ended) = step(&mut fx, false, 0.1);
        assert_eq!(ended.len(), 1);
        assert!(fx.is_empty());
    }

    #[test]
    fn a_new_shader_in_a_slot_replaces_the_old_one_and_the_count_is_capped() {
        let mut fx = SkinFx::default();
        let d = desc();
        let one = |d: &Arc<ParticleSystemDesc>| SkinParticles {
            desc: Arc::clone(d),
            rate: 10.0,
            offset: 0.0,
        };
        fx.set("a", 1, Some(one(&d)));
        step(&mut fx, true, 0.05);
        fx.set("a", 1, Some(one(&desc())));
        let (_, ended) = step(&mut fx, true, 0.05);
        assert_eq!(ended.len(), 1, "the first one's material is let go");
        assert_eq!(fx.len(), 1);
        for slot in 10..10 + MAX_SKIN_SYSTEMS as u32 + 8 {
            fx.set("a", slot, Some(one(&d)));
        }
        step(&mut fx, true, 0.05);
        assert_eq!(fx.len(), MAX_SKIN_SYSTEMS);
        assert!(fx.clear().len() == MAX_SKIN_SYSTEMS && fx.is_empty());
    }

    #[test]
    fn a_small_actor_has_samples() {
        let (skel, bones, pose) = spine();
        let at = Mat4::from_scale(Vec3::splat(0.2));
        let samples = skin_samples(&skel, &bones, &pose, &at, 0.0, 4, &mut Rng::new(3));
        assert_eq!(samples.len(), 4);
    }
}
