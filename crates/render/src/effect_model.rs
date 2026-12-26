//! The moving parts of an effect model (spell art, projectiles, hit art,
//! explosions): its scene graph with billboard nodes, the named
//! sequences of its `NiControllerManager` (node transforms, shader
//! values, particle emitters) and its particle systems.
//!
//! A model drawn as an effect ([`crate::Scene::set_effect`]) plays one
//! sequence at a time (vanilla casting art has `mIntro`, `mIdle`,
//! `mCharge`, `mReady`, `mCast`, `mCastCon`), looping or holding as the
//! sequence says; shader controllers outside the manager play on their
//! own timing. Sequence blocks name their target as `nif.xml` lays out
//! (`ControlledBlock`): a node (transform), a shape with its shader
//! property type and the controlled variable as text, or a particle
//! system with the emitter's name and `BirthRate` / `EmitterActive`.

use std::collections::HashMap;

use glam::{Mat4, Quat, Vec3};
use sky_nif::{AnimData, Block, ControllerSequence, Interpolator, KeyGroup, Nif, NodeKind, Ref};

use crate::effect::{Billboard, ShaderAnim, ShaderChannel, Timing};
use crate::material::Material;
use crate::mesh::transform_to_mat4;
use crate::particles::ParticleSystemDesc;

/// A scene-graph object of the model.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectNode {
    pub name: Option<String>,
    pub block: u32,
    pub parent: Option<usize>,
    /// Translation, rotation and scale relative to the parent.
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: f32,
    pub billboard: Option<Billboard>,
}

/// What a particle emitter's track drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmitterParam {
    BirthRate,
    Active,
    LifeSpan,
    Radius,
    Speed,
}

/// The target of one sequence track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    Node(usize),
    /// A shape (by node) and the shader value.
    Shader(usize, ShaderChannel),
    /// A particle system (index in [`EffectGraph::systems`]), its emitter
    /// (index in the system's) and the value.
    Emitter(usize, usize, EmitterParam),
}

/// The values a track gives.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Transform(Interpolator, Option<AnimData>),
    Float(KeyGroup<f32>),
    Color(KeyGroup<[f32; 3]>),
    Bool(KeyGroup<bool>),
    ConstFloat(f32),
    ConstBool(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub target: Target,
    pub value: Value,
}

/// A named animation of the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Sequence {
    pub name: String,
    pub timing: Timing,
    pub tracks: Vec<Track>,
}

/// The moving parts of one model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EffectGraph {
    pub nodes: Vec<EffectNode>,
    pub sequences: Vec<Sequence>,
    /// Particle systems and their node.
    pub systems: Vec<(ParticleSystemDesc, usize)>,
    /// Shader controllers outside the manager, by shape node.
    pub direct: Vec<(usize, ShaderAnim)>,
    /// The skeleton node the model asks to hang from (`AttachT` extra
    /// data `NamedNode&<name>`), lowercase.
    pub attach: Option<String>,
    /// Addon nodes (`BSValueNode` `AddOnNode##`) and their value: the node
    /// index of the `ADDN` record whose model plays there.
    pub addons: Vec<(usize, i32)>,
    /// The behavior project the model names (`BSBehaviorGraphExtraData`),
    /// relative to `meshes/`.
    pub behavior: Option<String>,
    /// The sequences its graph plays when nothing was sent to it, stage by
    /// stage ([`EffectGraph::set_rest`]); None without a graph, or one
    /// that does not load.
    pub(crate) rest: Option<Vec<Vec<usize>>>,
}

/// One frame of an effect model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EffectPose {
    /// Node → world.
    pub world: Vec<Mat4>,
    /// Shader values by shape node.
    pub shader: HashMap<usize, Vec<(ShaderChannel, ShaderValue)>>,
    /// Emitter values: (system, emitter) → values.
    pub emitters: HashMap<(usize, usize), Vec<(EmitterParam, f32)>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShaderValue {
    Float(f32),
    Color([f32; 3]),
}

/// The node named by the root's `AttachT` strings (`NamedNode&<node>`),
/// lowercase.
pub fn attach_node(nif: &Nif) -> Option<String> {
    let (_, root) = nif.roots().next()?;
    let av = root.av_object()?;
    av.net.extra_data.iter().find_map(|&r| {
        let e = nif.get_ref::<sky_nif::ExtraData>(r)?;
        if !e
            .name
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case("AttachT"))
        {
            return None;
        }
        match &e.value {
            sky_nif::ExtraValue::Strings(list) => list.iter().find_map(|s| {
                let (kind, node) = s.split_once('&')?;
                kind.eq_ignore_ascii_case("NamedNode")
                    .then(|| node.to_ascii_lowercase())
            }),
            _ => None,
        }
    })
}

/// The quaternion of a NIF key (`w, x, y, z`).
pub fn nif_quat(q: [f32; 4]) -> Quat {
    Quat::from_xyzw(q[1], q[2], q[3], q[0]).normalize()
}

fn is_set(v: f32) -> bool {
    v.is_finite() && v > -1e30
}

/// Whether a `BSValueNode` named `name` places an addon (`AddOnNode##`).
pub fn is_addon_node(name: &str) -> bool {
    name.len() >= 9 && name[..9].eq_ignore_ascii_case("addonnode")
}

impl EffectGraph {
    /// The graph of `nif`; None when it has nothing that moves (no
    /// sequence, controller on an effect shader, billboard or particle
    /// system).
    pub fn from_nif(nif: &Nif) -> Option<EffectGraph> {
        let mut g = EffectGraph::default();
        let mut by_block: HashMap<u32, usize> = HashMap::new();
        for v in nif.walk() {
            if by_block.contains_key(&v.index) {
                continue;
            }
            let Some(av) = v.block.av_object() else {
                continue;
            };
            let parent = v.parent.and_then(|p| by_block.get(&p).copied());
            // Roots stand where the reference puts them.
            let local = if parent.is_some() {
                transform_to_mat4(&av.transform)
            } else {
                Mat4::IDENTITY
            };
            let (s, r, t) = local.to_scale_rotation_translation();
            let billboard = match v.block {
                Block::Node(n) => match n.kind {
                    NodeKind::NiBillboardNode { mode } => Some(Billboard::from_mode(mode)),
                    _ => None,
                },
                _ => None,
            };
            if let Block::Node(n) = v.block
                && let NodeKind::BSValueNode { value, .. } = n.kind
                && av.name().is_some_and(is_addon_node)
            {
                g.addons.push((g.nodes.len(), value));
            }
            by_block.insert(v.index, g.nodes.len());
            g.nodes.push(EffectNode {
                name: av.name().map(str::to_owned),
                block: v.index,
                parent,
                translation: t,
                rotation: r,
                scale: s.x,
                billboard,
            });
        }
        let named: HashMap<String, usize> = g
            .nodes
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(i, n)| Some((n.name.clone()?.to_ascii_lowercase(), i)))
            .collect();
        for (i, n) in g.nodes.iter().enumerate() {
            if crate::model::is_particle_system(nif.type_name(n.block).unwrap_or(""))
                && let Some(d) = ParticleSystemDesc::from_nif(nif, n.block)
            {
                g.systems.push((d, i));
            }
        }
        for m in nif.meshes().flatten() {
            if let (Some(&node), Some(anim)) = (
                by_block.get(&m.block),
                ShaderAnim::from_nif(nif, m.shader_property),
            ) {
                g.direct.push((node, anim));
            }
        }
        for b in nif.blocks() {
            if let Block::Sequence(s) = b {
                g.add_sequence(nif, s, &named);
            }
        }
        g.attach = attach_node(nif);
        g.behavior = nif.blocks().iter().find_map(|b| match b {
            Block::ExtraData(e) => match &e.value {
                sky_nif::ExtraValue::BehaviorGraph { file, .. } => file.clone(),
                _ => None,
            },
            _ => None,
        });
        let moving = !g.sequences.is_empty()
            || !g.systems.is_empty()
            || !g.addons.is_empty()
            || !g.direct.is_empty()
            || g.nodes.iter().any(|n| n.billboard.is_some());
        moving.then_some(g)
    }

    fn add_sequence(&mut self, nif: &Nif, s: &ControllerSequence, named: &HashMap<String, usize>) {
        let mut tracks = Vec::new();
        for b in &s.blocks {
            let Some(node) = b
                .node_name
                .as_deref()
                .and_then(|n| named.get(&n.to_ascii_lowercase()).copied())
            else {
                continue;
            };
            let Some(interp) = nif.get_ref::<Interpolator>(b.interpolator) else {
                continue;
            };
            let data = |r: Ref| nif.get_ref::<AnimData>(r).cloned();
            let ctype = b.controller_type.as_deref().unwrap_or("");
            let target = match ctype {
                "NiTransformController" => Target::Node(node),
                "BSEffectShaderPropertyFloatController" => {
                    let Some(ch) = b
                        .controller_id
                        .as_deref()
                        .and_then(|v| v.parse().ok())
                        .and_then(ShaderChannel::from_float)
                    else {
                        continue;
                    };
                    Target::Shader(node, ch)
                }
                "BSEffectShaderPropertyColorController" => {
                    Target::Shader(node, ShaderChannel::EmissiveColor)
                }
                "NiPSysEmitterCtlr"
                | "NiPSysEmitterLifeSpanCtlr"
                | "NiPSysEmitterInitialRadiusCtlr"
                | "NiPSysEmitterSpeedCtlr" => {
                    let Some(sys) = self.systems.iter().position(|(_, n)| *n == node) else {
                        continue;
                    };
                    let emitter_name = b.controller_id.as_deref();
                    let Some(e) = self.systems[sys]
                        .0
                        .emitters
                        .iter()
                        .position(|e| e.name.as_deref() == emitter_name)
                    else {
                        continue;
                    };
                    let param = match (ctype, b.interpolator_id.as_deref()) {
                        ("NiPSysEmitterCtlr", Some("EmitterActive")) => EmitterParam::Active,
                        ("NiPSysEmitterCtlr", _) => EmitterParam::BirthRate,
                        ("NiPSysEmitterLifeSpanCtlr", _) => EmitterParam::LifeSpan,
                        ("NiPSysEmitterInitialRadiusCtlr", _) => EmitterParam::Radius,
                        _ => EmitterParam::Speed,
                    };
                    Target::Emitter(sys, e, param)
                }
                _ => continue,
            };
            let value = match (target, interp) {
                (Target::Node(_), Interpolator::Transform { data: d, .. }) => {
                    Value::Transform(interp.clone(), data(*d))
                }
                (_, Interpolator::Float { value, data: d }) => match data(*d) {
                    Some(AnimData::Float(g)) if !g.keys.is_empty() => Value::Float(g),
                    _ if is_set(*value) => Value::ConstFloat(*value),
                    _ => continue,
                },
                (_, Interpolator::Point3 { value, data: d }) => match data(*d) {
                    Some(AnimData::Pos(g)) if !g.keys.is_empty() => Value::Color(g),
                    _ if value.iter().all(|x| is_set(*x)) => Value::Color(KeyGroup {
                        interpolation: sky_nif::KeyType::Linear,
                        keys: vec![sky_nif::Key::new(0.0, *value)],
                    }),
                    _ => continue,
                },
                (_, Interpolator::Bool { value, data: d }) => match data(*d) {
                    Some(AnimData::Bool(g)) if !g.keys.is_empty() => Value::Bool(g),
                    _ => Value::ConstBool(*value),
                },
                _ => continue,
            };
            tracks.push(Track { target, value });
        }
        self.sequences.push(Sequence {
            name: s.name.clone().unwrap_or_default(),
            timing: Timing {
                cycle: s.cycle_type.min(2) as u16,
                frequency: s.frequency,
                phase: 0.0,
                start: s.start_time,
                stop: s.stop_time,
            },
            tracks,
        });
    }

    /// The sequence named `name` (case-insensitive).
    pub fn sequence(&self, name: &str) -> Option<usize> {
        self.sequences
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// The sequence a model plays when none is asked for: the first of
    /// `mIdle`, `Idle`, `Loop`, `mReady`, `Forward`, then the first there is.
    /// Unverified: the original plays what the art's behavior graph or
    /// the effect asks for.
    pub fn default_sequence(&self) -> Option<usize> {
        ["mIdle", "Idle", "Loop", "mReady", "Forward"]
            .iter()
            .find_map(|n| self.sequence(n))
            .or((!self.sequences.is_empty()).then_some(0))
    }

    /// Takes what the model's behavior graph plays when nothing was sent
    /// to it (`sky_hkx::graph::Project::rest_sequences`). A name the model
    /// has no sequence for plays nothing: TODO(unverified), the game's
    /// data has two such placed models.
    pub fn set_rest(&mut self, stages: &[Vec<String>]) {
        let indices = |names: &Vec<String>| names.iter().filter_map(|n| self.sequence(n)).collect();
        self.rest = Some(stages.iter().map(indices).collect());
    }

    /// What a placed reference of a model with a graph plays `seconds`
    /// after it began: the sequences and the seconds into them. A stage
    /// gives way to the next when the first of its sequences has run once
    /// (the ocean waves' short `mBegin` plays beside a long shader loop).
    /// None without a graph.
    pub fn at_rest(&self, mut seconds: f64) -> Option<(&[usize], f64)> {
        let (last, first) = self.rest.as_ref()?.split_last()?;
        for stage in first {
            let ran = stage.iter().map(|&s| self.duration(s));
            let ran = f64::from(ran.reduce(f32::min).unwrap_or(0.0));
            if seconds < ran {
                return Some((stage, seconds));
            }
            seconds -= ran;
        }
        Some((last, seconds))
    }

    /// The pose at `seconds` into sequence `seq`, for the model placed at
    /// `model` and a camera at `eye`.
    pub fn pose(&self, seq: Option<usize>, seconds: f64, model: Mat4, eye: Vec3) -> EffectPose {
        self.pose_all(seq.as_slice(), seconds, model, eye)
    }

    /// [`pose`](Self::pose) of several sequences playing at once; where two
    /// move one thing, the later one has it.
    pub fn pose_all(&self, seqs: &[usize], seconds: f64, model: Mat4, eye: Vec3) -> EffectPose {
        let at: Vec<(usize, f64)> = seqs.iter().map(|&s| (s, seconds)).collect();
        self.pose_each(&at, model, eye)
    }

    /// [`pose_all`](Self::pose_all), each at its own seconds.
    pub fn pose_each(&self, seqs: &[(usize, f64)], model: Mat4, eye: Vec3) -> EffectPose {
        let mut local: Vec<(Vec3, Quat, f32)> = self
            .nodes
            .iter()
            .map(|n| (n.translation, n.rotation, n.scale))
            .collect();
        let mut pose = EffectPose::default();
        for (s, seconds) in (seqs.iter()).filter_map(|&(i, at)| Some((self.sequences.get(i)?, at)))
        {
            let t = s.timing.local(seconds);
            for tr in &s.tracks {
                match (&tr.target, &tr.value) {
                    (Target::Node(n), Value::Transform(i, d)) => {
                        let Some(slot) = local.get_mut(*n) else {
                            continue;
                        };
                        if let Some(x) = i.transform_at(d.as_ref(), t) {
                            if let Some(p) = x.translation.filter(|p| p.iter().all(|v| is_set(*v)))
                            {
                                slot.0 = Vec3::from(p);
                            }
                            if let Some(q) = x.rotation.filter(|q| q.iter().all(|v| is_set(*v))) {
                                slot.1 = nif_quat(q);
                            }
                            if let Some(sc) = x.scale.filter(|s| is_set(*s)) {
                                slot.2 = sc;
                            }
                        }
                    }
                    (Target::Shader(n, ch), v) => {
                        let value = match v {
                            Value::Float(g) => g.evaluate(t).map(ShaderValue::Float),
                            Value::ConstFloat(f) => Some(ShaderValue::Float(*f)),
                            Value::Color(g) => g.evaluate(t).map(ShaderValue::Color),
                            _ => None,
                        };
                        if let Some(value) = value {
                            pose.shader.entry(*n).or_default().push((*ch, value));
                        }
                    }
                    (Target::Emitter(s, e, p), v) => {
                        let value = match v {
                            Value::Float(g) => g.evaluate(t),
                            Value::ConstFloat(f) => Some(*f),
                            Value::Bool(g) => g.evaluate(t).map(|b| if b { 1.0 } else { 0.0 }),
                            Value::ConstBool(b) => Some(if *b { 1.0 } else { 0.0 }),
                            _ => None,
                        };
                        if let Some(value) = value {
                            pose.emitters.entry((*s, *e)).or_default().push((*p, value));
                        }
                    }
                    _ => {}
                }
            }
        }
        pose.world = Vec::with_capacity(self.nodes.len());
        for (i, n) in self.nodes.iter().enumerate() {
            let (t, r, s) = local[i];
            let m = Mat4::from_scale_rotation_translation(Vec3::splat(s), r, t);
            let parent = n
                .parent
                .and_then(|p| pose.world.get(p).copied())
                .unwrap_or(model);
            let mut w = parent * m;
            if let Some(b) = n.billboard {
                w = b.orient(w, eye);
            }
            pose.world.push(w);
        }
        pose
    }

    /// `base` (a shape's material) with the shader values of `pose` and
    /// the direct controllers for the shape at node `node`.
    pub fn material(
        &self,
        pose: &EffectPose,
        node: usize,
        base: &Material,
        seconds: f64,
    ) -> Material {
        let mut m = match self.direct.iter().find(|(n, _)| *n == node) {
            Some((_, anim)) => anim.apply(base, seconds),
            None => base.clone(),
        };
        if let Some(values) = pose.shader.get(&node) {
            for (ch, v) in values {
                match (ch, v) {
                    (ShaderChannel::EmissiveColor, ShaderValue::Color(c)) => m.emissive_color = *c,
                    (ch, ShaderValue::Float(f)) if f.is_finite() => {
                        let one = ShaderAnim {
                            tracks: vec![crate::effect::ShaderTrack {
                                channel: *ch,
                                timing: Timing {
                                    cycle: 2,
                                    frequency: 1.0,
                                    phase: 0.0,
                                    start: 0.0,
                                    stop: 0.0,
                                },
                                keys: crate::effect::TrackKeys::Float(KeyGroup {
                                    interpolation: sky_nif::KeyType::Linear,
                                    keys: vec![sky_nif::Key::new(0.0, *f)],
                                }),
                            }],
                        };
                        m = one.apply(&m, 0.0);
                    }
                    _ => {}
                }
            }
        }
        m
    }

    /// The node of `block`.
    pub fn node_of(&self, block: u32) -> Option<usize> {
        self.nodes.iter().position(|n| n.block == block)
    }

    /// How long sequence `seq` runs (stop − start) over its frequency;
    /// 0 for one whose times are not finite.
    pub fn duration(&self, seq: usize) -> f32 {
        self.sequences.get(seq).map_or(0.0, |s| {
            let f = if s.timing.frequency > 0.0 {
                s.timing.frequency
            } else {
                1.0
            };
            let d = (s.timing.stop - s.timing.start) / f;
            // A hostile file's infinity or NaN is no length at all.
            if d.is_finite() { d.max(0.0) } else { 0.0 }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, parent: Option<usize>, t: Vec3, s: f32) -> EffectNode {
        EffectNode {
            name: Some(name.into()),
            block: 0,
            parent,
            translation: t,
            rotation: Quat::IDENTITY,
            scale: s,
            billboard: None,
        }
    }

    #[test]
    fn a_sequence_scales_its_node_and_children_follow() {
        use sky_nif::{Key, KeyType, RotationKeys, TransformData};
        let mut g = EffectGraph {
            nodes: vec![
                node("root", None, Vec3::ZERO, 1.0),
                node("sphere", Some(0), Vec3::new(0.0, 0.0, 10.0), 0.0001),
                node("shape", Some(1), Vec3::new(1.0, 0.0, 0.0), 1.0),
            ],
            ..EffectGraph::default()
        };
        let data = TransformData {
            rotation: RotationKeys::Quaternion {
                interpolation: KeyType::Linear,
                keys: Vec::new(),
            },
            translation: KeyGroup::default(),
            scale: KeyGroup {
                interpolation: KeyType::Linear,
                keys: vec![Key::new(0.0, 0.0), Key::new(1.0, 2.0)],
            },
        };
        let interp = Interpolator::Transform {
            translation: [f32::MIN; 3],
            rotation: [f32::MIN; 4],
            scale: f32::MIN,
            data: None,
        };
        g.sequences.push(Sequence {
            name: "mIdle".into(),
            timing: Timing {
                cycle: 0,
                frequency: 1.0,
                phase: 0.0,
                start: 0.0,
                stop: 1.0,
            },
            tracks: vec![Track {
                target: Target::Node(1),
                value: Value::Transform(interp, Some(AnimData::Transform(data))),
            }],
        });
        assert_eq!(g.default_sequence(), Some(0));
        let model = Mat4::from_translation(Vec3::new(100.0, 0.0, 0.0));
        let p = g.pose(Some(0), 0.5, model, Vec3::ZERO);
        // Scale 1 at half time: the shape is 1 unit off the sphere.
        let at = p.world[2].w_axis.truncate();
        assert!((at - Vec3::new(101.0, 0.0, 10.0)).length() < 1e-4, "{at}");
        // Without a sequence the file's tiny scale stands.
        let p = g.pose(None, 0.5, model, Vec3::ZERO);
        assert!(p.world[2].x_axis.length() < 0.001);
    }

    #[test]
    fn shader_tracks_reach_the_material() {
        let mut g = EffectGraph {
            nodes: vec![node("shape", None, Vec3::ZERO, 1.0)],
            ..EffectGraph::default()
        };
        g.sequences.push(Sequence {
            name: "a".into(),
            timing: Timing {
                cycle: 0,
                frequency: 1.0,
                phase: 0.0,
                start: 0.0,
                stop: 2.0,
            },
            tracks: vec![Track {
                target: Target::Shader(0, ShaderChannel::Alpha),
                value: Value::Float(KeyGroup {
                    interpolation: sky_nif::KeyType::Linear,
                    keys: vec![sky_nif::Key::new(0.0, 0.0), sky_nif::Key::new(2.0, 1.0)],
                }),
            }],
        });
        let p = g.pose(Some(0), 1.0, Mat4::IDENTITY, Vec3::ZERO);
        let m = g.material(&p, 0, &Material::default(), 1.0);
        assert!((m.opacity - 0.5).abs() < 1e-5);
        assert_eq!(g.duration(0), 2.0);
        assert_eq!(g.sequence("A"), Some(0));
    }

    #[test]
    fn a_model_at_rest_plays_its_stages_one_after_another() {
        let seq = |name: &str, stop: f32| Sequence {
            name: name.into(),
            timing: Timing {
                cycle: 0,
                frequency: 1.0,
                phase: 0.0,
                start: 0.0,
                stop,
            },
            tracks: Vec::new(),
        };
        let mut g = EffectGraph {
            sequences: vec![seq("Sparks", 9.0), seq("mIntro", 2.0), seq("UVanim", 3.0)],
            ..EffectGraph::default()
        };
        assert_eq!(g.at_rest(1.0), None, "no graph");
        let names = |s: &[&str]| s.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        g.set_rest(&[Vec::new()]);
        assert_eq!(g.at_rest(1.0), Some((&[][..], 1.0)), "plays nothing");
        // A name the model lacks plays nothing either.
        g.set_rest(&[names(&["Idle01"])]);
        assert_eq!(g.at_rest(1.0), Some((&[][..], 1.0)));
        g.set_rest(&[names(&["mintro"]), names(&["Sparks", "UVanim"])]);
        assert_eq!(g.at_rest(1.5), Some((&[1][..], 1.5)));
        assert_eq!(g.at_rest(5.0), Some((&[0, 2][..], 3.0)));
        // The first to end leads on, whatever longer one plays beside it.
        g.set_rest(&[names(&["Sparks", "mIntro"]), names(&["Sparks", "UVanim"])]);
        assert_eq!(g.at_rest(1.5), Some((&[0, 1][..], 1.5)));
        assert_eq!(g.at_rest(5.0), Some((&[0, 2][..], 3.0)));
        for hostile in [f64::NAN, f64::INFINITY, -1.0] {
            assert!(g.at_rest(hostile).is_some());
        }
    }

    #[test]
    fn a_sequence_of_hostile_times_has_no_length() {
        let seq = |start: f32, stop: f32, frequency: f32| Sequence {
            name: "a".into(),
            timing: Timing {
                cycle: 0,
                frequency,
                phase: 0.0,
                start,
                stop,
            },
            tracks: Vec::new(),
        };
        let g = EffectGraph {
            sequences: vec![
                seq(0.0, f32::INFINITY, 1.0),
                seq(f32::NAN, 1.0, 1.0),
                seq(0.0, f32::MAX, 1e-30),
                seq(0.0, 1.0, 1.0),
            ],
            ..EffectGraph::default()
        };
        for i in 0..3 {
            assert_eq!(g.duration(i), 0.0, "{i}");
        }
        assert_eq!(g.duration(3), 1.0);
    }

    #[test]
    fn nif_quaternions_are_w_first() {
        let q = nif_quat([0.0, 0.0, 0.0, 1.0]);
        assert!((q * Vec3::X - (-Vec3::X)).length() < 1e-5, "180 about z");
    }
}
