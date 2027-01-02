//! Doors that swing: a placed door's model plays its `Open` and `Close`
//! sequences (`NiControllerManager`, a transform track per leaf) when its
//! open state changes, then stays at the end of the one it played.
//!
//! The host names the placed instance by its model and transform
//! ([`Scene::set_door`]) and says whether it is open and whether to
//! swing to that state or be there already (a cell loading, a save
//! loading). Each frame the leaves are drawn at the pose of the
//! sequence at the time since the change, relative to the pose the
//! model has at rest, so a shape moves with the node it hangs from and
//! the file's own placement of the root cancels out. A model with no
//! `Open` sequence (a trapdoor, a gate of another make) does not move.
//!
//! The sequences are the ones Skyrim's door models carry: `Open` ends
//! with the leaf swung out of the frame, `Close` with it back, both
//! clamped (the cycle type of the sequence), under a second long.
//! TODO(unverified): the original also plays the sequences' text keys
//! (sounds, and the collision's switch); the host does the sound and
//! the collision here.

use std::sync::Arc;

use glam::Mat4;

use super::{Playing, Scene};
use crate::effect_model::{EffectGraph, Target};

/// Sequence names, as the models name them.
const OPEN: &str = "Open";
const CLOSE: &str = "Close";

/// What a placed door was told: open or shut, and when it started to
/// swing there (`None`: it is there already).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Door {
    open: bool,
    since: Option<f64>,
}

/// A door's leaves for one frame: per graph node, how far the pose has
/// moved the node from where the model has it at rest (in model
/// space).
pub(super) struct DoorPose {
    pub graph: Arc<EffectGraph>,
    pub delta: Vec<Mat4>,
}

impl DoorPose {
    /// The transform of the shape at NIF block `block`, relative to the
    /// model, given its `rest` transform (None: not a leaf of the graph).
    #[cfg(test)]
    pub fn shape(&self, block: u32, rest: Mat4) -> Mat4 {
        self.moved(block, rest).unwrap_or(rest)
    }

    /// [`shape`](Self::shape), or None for a block the pose leaves where
    /// the model has it: a graph's clips may have moved that one.
    pub fn moved(&self, block: u32, rest: Mat4) -> Option<Mat4> {
        let delta = self.delta.get(self.graph.node_of(block)?)?;
        (!delta.abs_diff_eq(Mat4::IDENTITY, 1e-4)).then(|| *delta * rest)
    }
}

impl Door {
    pub(super) fn new(open: bool, since: Option<f64>) -> Door {
        Door { open, since }
    }

    /// The sequence the door is in at `now` and the seconds into it:
    /// `Open` whenever it is open, `Close` while its swing lasts, none
    /// once it is shut again.
    fn sequence(&self, graph: &EffectGraph, now: f64) -> Option<(usize, f64)> {
        // A clock that went back (a new session) leaves the door where
        // it was going.
        let elapsed = match self.since {
            Some(s) if now >= s => now - s,
            _ => f64::INFINITY,
        };
        if self.open {
            return graph.sequence(OPEN).map(|s| (s, elapsed));
        }
        let close = graph.sequence(CLOSE)?;
        (elapsed < f64::from(graph.duration(close))).then_some((close, elapsed))
    }

    /// The leaves' pose at `now`, or None while they stand at rest
    /// (shut and still, or a model without the sequences).
    pub(super) fn pose(&self, graph: &Arc<EffectGraph>, now: f64) -> Option<DoorPose> {
        let (seq, elapsed) = self.sequence(graph, now)?;
        // `INFINITY` seconds clamp to the end of the sequence.
        let seconds = if elapsed.is_finite() { elapsed } else { 1e9 };
        Some(DoorPose::of(graph, seq, seconds))
    }
}

impl DoorPose {
    /// The pose `seconds` into sequence `seq` of `graph`.
    fn of(graph: &Arc<EffectGraph>, seq: usize, seconds: f64) -> DoorPose {
        let rest = graph.pose(None, 0.0, Mat4::IDENTITY, glam::Vec3::ZERO);
        let posed = graph.pose(Some(seq), seconds, Mat4::IDENTITY, glam::Vec3::ZERO);
        let delta = posed
            .world
            .iter()
            .zip(&rest.world)
            .map(|(p, r)| *p * r.inverse())
            .collect();
        DoorPose {
            graph: Arc::clone(graph),
            delta,
        }
    }

    /// The pose `seconds` into the first of `playing`'s sequences that
    /// moves a node; None when none does (the instance stands as posed).
    pub(super) fn playing(
        graph: &Arc<EffectGraph>,
        playing: &Playing,
        seconds: f64,
    ) -> Option<DoorPose> {
        let moves = |seq: usize| {
            let tracks = graph.sequences.get(seq).into_iter().flat_map(|s| &s.tracks);
            tracks
                .into_iter()
                .any(|t| matches!(t.target, Target::Node(_)))
        };
        let mut named = (playing.sequences.iter().enumerate())
            .filter_map(|(i, n)| Some((i, graph.sequence(n)?)));
        let (i, seq) = named.find(|&(_, s)| moves(s))?;
        Some(DoorPose::of(graph, seq, playing.seconds(i, seconds)))
    }

    /// The pose of a moving instance held `seconds` into the sequence
    /// `name`: past its ends it stays at them, whatever its cycle type.
    /// None for a model without the sequence (it is drawn at rest).
    pub(super) fn held(graph: &Arc<EffectGraph>, name: &str, seconds: f32) -> Option<DoorPose> {
        let seq = graph.sequence(name)?;
        // Short of the very end: a looping sequence is at its start there.
        let last = (graph.duration(seq) - 1e-4).max(0.0);
        let seconds = if seconds.is_nan() { 0.0 } else { seconds };
        Some(DoorPose::of(
            graph,
            seq,
            f64::from(seconds.clamp(0.0, last)),
        ))
    }
}

/// Where a placed door's leaves are now ([`Scene::door_pose`]).
#[derive(Debug, Clone, PartialEq)]
pub struct LeafPose {
    /// Per NIF node block away from rest, how far it has moved (in model
    /// space).
    pub nodes: Vec<(u32, Mat4)>,
    /// The sequence still runs.
    pub moving: bool,
}

impl Scene {
    /// Where the leaves of the door placed as `model` at `transform` are,
    /// as it is drawn now ([`Scene::set_door`]); one never told its state
    /// stands at rest. None while the model is not resident, or without
    /// such an instance: nothing is known of them.
    pub fn door_pose(&self, model: &str, transform: &Mat4) -> Option<LeafPose> {
        let key = sky_vfs::normalize_path(model);
        let graph = self.effect_graphs.get(&key)?;
        let door = (self.instances.iter())
            .find(|p| p.key == key && p.transform == *transform)?
            .door;
        let at_rest = LeafPose {
            nodes: Vec::new(),
            moving: false,
        };
        // A model with nothing that moves stands as it is, as does a
        // door drawn at rest for want of a state.
        let (Some(graph), Some(door)) = (graph, door) else {
            return Some(at_rest);
        };
        let Some(pose) = door.pose(graph, self.anim_time) else {
            return Some(at_rest);
        };
        let moving = door
            .sequence(graph, self.anim_time)
            .is_some_and(|(s, t)| t < f64::from(graph.duration(s)));
        let nodes = (graph.nodes.iter().zip(&pose.delta))
            .filter(|(_, d)| !d.abs_diff_eq(Mat4::IDENTITY, 1e-4))
            .map(|(n, d)| (n.block, *d))
            .collect();
        Some(LeafPose { nodes, moving })
    }

    /// Tells the door placed as `model` at `transform` that it is `open`
    /// (or shut): with `swing` it plays its `Open` or `Close` sequence
    /// from now, else it stands at the end of it. Returns how long the
    /// swing lasts (None when it does not swing: the model is not
    /// resident yet or has no such sequence, or `swing` is off). Cheap
    /// for the usual call; it looks the instance up.
    pub fn set_door(
        &mut self,
        model: &str,
        transform: &Mat4,
        open: bool,
        swing: bool,
    ) -> Option<f32> {
        let key = sky_vfs::normalize_path(model);
        let since = swing.then_some(self.anim_time);
        let mut found = false;
        for p in &mut self.instances {
            if p.key == key && p.transform == *transform {
                p.door = Some(Door::new(open, since));
                found = true;
            }
        }
        if !found || !swing {
            return None;
        }
        let graph = self.effect_graphs.get(&key)?.as_ref()?;
        let seq = graph.sequence(if open { OPEN } else { CLOSE })?;
        Some(graph.duration(seq))
    }

    /// Moves the nodes of the object placed as `model` at `transform`:
    /// each shape whose NIF block is listed is drawn moved by its matrix
    /// (in model space). An empty list puts it back at rest.
    pub fn set_posed(&mut self, model: &str, transform: &Mat4, poses: super::NodePoses) {
        let key = sky_vfs::normalize_path(model);
        for p in &mut self.instances {
            if p.key == key && p.transform == *transform {
                p.posed = (!poses.is_empty()).then(|| Arc::clone(&poses));
            }
        }
    }

    /// Has the object placed as `model` at `transform` play `playing`: its
    /// effect's particles and shaders, and the nodes the sequences move.
    /// A new [`Playing::cue`] starts them from now. None puts it back as
    /// its graph starts.
    pub fn set_playing(&mut self, model: &str, transform: &Mat4, playing: Option<Arc<Playing>>) {
        let key = sky_vfs::normalize_path(model);
        let now = self.anim_time;
        for p in &mut self.instances {
            if p.key != key || p.transform != *transform {
                continue;
            }
            let since = (p.playing.as_ref())
                .filter(|(old, _)| playing.as_deref() == Some(old))
                .map_or(now, |(_, since)| *since);
            p.playing = playing.clone().map(|c| (c, since));
            let id = super::effects::placed_effect_id(p.uid);
            match &p.playing {
                Some(told) => self.fx.playing.insert(id, told.clone()),
                None => self.fx.playing.remove(&id),
            };
        }
    }

    /// Holds the moving instance `id` ([`Scene::set_moving`]) `seconds`
    /// into its model's sequence `name`, until told otherwise or
    /// removed. Set it again each frame to play it.
    pub fn set_moving_sequence(&mut self, id: u64, name: &'static str, seconds: f32) {
        if self.moving.contains_key(&id) {
            self.moving_sequences.insert(id, (name, seconds));
        }
    }

    /// Whether the model `key` (normalized) has an `Open` sequence: its
    /// leaves can swing away from where they are placed.
    pub(super) fn swings(&self, key: &str) -> bool {
        self.effect_graphs
            .get(key)
            .and_then(Option::as_ref)
            .is_some_and(|g| g.sequence(OPEN).is_some())
    }

    /// How many placed doors are told their state (the ones that stay
    /// open or are swinging).
    pub fn door_count(&self) -> usize {
        self.instances.iter().filter(|p| p.door.is_some()).count()
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use sky_nif::{AnimData, Interpolator, Key, KeyGroup, KeyType, RotationKeys, TransformData};

    use super::*;
    use crate::effect::Timing;
    use crate::effect_model::{EffectNode, Sequence, Target, Track, Value};

    fn scene() -> Scene {
        Scene::new(
            std::sync::Arc::new(sky_vfs::Vfs::builder().build().unwrap()),
            1,
        )
    }

    /// A sequence moving node 1 along x from `from` to `to` in a second.
    fn slide(name: &str, from: f32, to: f32) -> Sequence {
        let data = TransformData {
            rotation: RotationKeys::Quaternion {
                interpolation: KeyType::Linear,
                keys: Vec::new(),
            },
            translation: KeyGroup {
                interpolation: KeyType::Linear,
                keys: vec![
                    Key::new(0.0, [from, 0.0, 0.0]),
                    Key::new(1.0, [to, 0.0, 0.0]),
                ],
            },
            scale: KeyGroup::default(),
        };
        let interp = Interpolator::Transform {
            translation: [f32::MIN; 3],
            rotation: [f32::MIN; 4],
            scale: f32::MIN,
            data: None,
        };
        Sequence {
            name: name.into(),
            timing: Timing {
                cycle: 2,
                frequency: 1.0,
                phase: 0.0,
                start: 0.0,
                stop: 1.0,
            },
            tracks: vec![Track {
                target: Target::Node(1),
                value: Value::Transform(interp, Some(AnimData::Transform(data))),
            }],
        }
    }

    fn graph() -> Arc<EffectGraph> {
        let node = |name: &str, parent, block| EffectNode {
            name: Some(name.into()),
            block,
            parent,
            translation: Vec3::ZERO,
            rotation: glam::Quat::IDENTITY,
            scale: 1.0,
            billboard: None,
        };
        Arc::new(EffectGraph {
            nodes: vec![node("Door", None, 0), node("Leaf", Some(0), 7)],
            sequences: vec![slide("Open", 0.0, 100.0), slide("Close", 100.0, 0.0)],
            ..EffectGraph::default()
        })
    }

    fn x_of(pose: Option<DoorPose>) -> f32 {
        pose.map_or(0.0, |p| p.shape(7, Mat4::IDENTITY).w_axis.x)
    }

    #[test]
    fn a_moving_model_is_held_in_its_sequence_and_stops_at_its_ends() {
        let graph = Arc::new(EffectGraph {
            nodes: (0..2)
                .map(|i| EffectNode {
                    name: None,
                    block: i,
                    parent: None,
                    translation: Vec3::ZERO,
                    rotation: glam::Quat::IDENTITY,
                    scale: 1.0,
                    billboard: None,
                })
                .collect(),
            sequences: vec![slide("Intro", 0.0, 100.0)],
            ..EffectGraph::default()
        });
        let x = |name, seconds| {
            DoorPose::held(&graph, name, seconds)
                .map(|p| p.shape(1, Mat4::IDENTITY).transform_point3(Vec3::ZERO).x)
        };
        assert_eq!(x("Intro", 0.5), Some(50.0));
        assert_eq!(x("Intro", -3.0), Some(0.0));
        assert_eq!(x("Intro", f32::NAN), Some(0.0));
        let end = x("Intro", f32::INFINITY).unwrap();
        assert!(end > 99.9, "{end}");
        assert_eq!(x("Rotate", 0.5), None);
        // Only a moving instance takes one, and removing it forgets it.
        let mut scene = scene();
        scene.set_moving_sequence(1, "Intro", 0.5);
        assert!(scene.moving_sequences.is_empty());
        scene.set_moving(1, "a.nif", Mat4::IDENTITY);
        scene.set_moving_sequence(1, "Intro", 0.5);
        assert_eq!(scene.moving_sequences.len(), 1);
        scene.remove_moving(1);
        assert!(scene.moving_sequences.is_empty());
    }

    #[test]
    fn a_close_up_is_drawn_apart_till_it_is_removed() {
        let mut scene = scene();
        let view = crate::CloseUp {
            focus: 12.0,
            from: 91.0,
        };
        scene.set_moving_close_up(1, view);
        assert!(scene.moving_close_up.is_empty(), "only a moving instance");
        scene.resident.insert("a.nif".into(), vec![leaf(1)]);
        scene.set_moving(1, "a.nif", Mat4::IDENTITY);
        scene.set_moving(2, "a.nif", Mat4::IDENTITY);
        scene.set_moving_close_up(1, view);
        let plan = scene.frame_plan(Vec3::ZERO);
        let (got, list) = plan.close_up.as_ref().expect("close up");
        assert_eq!(*got, view);
        assert_eq!(list.opaque.len(), 1);
        assert_eq!(scene.draw_items().len(), 1, "the other alone");
        assert_eq!(plan.instances.len(), 2);
        // The map's picture has none of it.
        assert_eq!(scene.map_plan(Vec3::ZERO).instances.len(), 1);
        scene.remove_moving(1);
        assert!(scene.frame_plan(Vec3::ZERO).close_up.is_none());
        assert!(scene.moving_close_up.is_empty());
    }

    #[test]
    fn an_open_door_swings_out_and_stays_there() {
        let g = graph();
        let open = Door::new(true, Some(10.0));
        assert!(x_of(open.pose(&g, 10.0)).abs() < 1e-3, "starts shut");
        assert!((x_of(open.pose(&g, 10.5)) - 50.0).abs() < 1e-3, "half way");
        assert!((x_of(open.pose(&g, 11.0)) - 100.0).abs() < 1e-3);
        assert!((x_of(open.pose(&g, 500.0)) - 100.0).abs() < 1e-3, "clamped");
    }

    #[test]
    fn a_door_told_it_is_open_is_already_there() {
        let g = graph();
        let open = Door::new(true, None);
        assert!((x_of(open.pose(&g, 0.0)) - 100.0).abs() < 1e-3);
    }

    #[test]
    fn a_closing_door_swings_back_and_then_rests() {
        let g = graph();
        let shut = Door::new(false, Some(2.0));
        assert!((x_of(shut.pose(&g, 2.25)) - 75.0).abs() < 1e-3);
        assert!(shut.pose(&g, 3.5).is_none(), "shut again: at rest");
        assert!(Door::new(false, None).pose(&g, 9.0).is_none());
    }

    #[test]
    fn a_clock_that_went_back_does_not_swing_again() {
        let g = graph();
        let open = Door::new(true, Some(100.0));
        assert!((x_of(open.pose(&g, 5.0)) - 100.0).abs() < 1e-3);
        assert!(Door::new(false, Some(100.0)).pose(&g, 5.0).is_none());
    }

    #[test]
    fn a_model_without_the_sequences_stays_put() {
        let g = Arc::new(EffectGraph {
            nodes: graph().nodes.clone(),
            ..EffectGraph::default()
        });
        assert!(Door::new(true, Some(0.0)).pose(&g, 1.0).is_none());
    }

    #[test]
    fn a_shape_not_on_the_graph_keeps_its_transform() {
        let g = graph();
        let p = Door::new(true, None).pose(&g, 0.0).unwrap();
        let rest = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(p.shape(99, rest), rest);
        assert_eq!(p.shape(0, rest), rest, "the root stays");
        assert_eq!(p.moved(0, rest), None, "left to the graph's clips");
    }

    #[test]
    fn a_door_never_told_its_state_stands_at_rest() {
        let mut s = scene();
        let path = "meshes/door.nif";
        s.add_instances([crate::Instance::new(path, Mat4::IDENTITY)]);
        assert_eq!(s.door_pose(path, &Mat4::IDENTITY), None, "not resident");
        s.effect_graphs.insert(path.into(), Some(graph()));
        let rest = LeafPose {
            nodes: Vec::new(),
            moving: false,
        };
        assert_eq!(s.door_pose(path, &Mat4::IDENTITY), Some(rest));
        let far = Mat4::from_translation(Vec3::X);
        assert_eq!(s.door_pose(path, &far), None, "no instance there");
    }

    #[test]
    fn set_door_finds_the_instance_and_says_how_long_it_swings() {
        let mut s = scene();
        let at = Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0));
        s.add_instances([
            crate::Instance::new("meshes/door.nif", at),
            crate::Instance::new("meshes/door.nif", Mat4::IDENTITY),
        ]);
        assert_eq!(s.door_count(), 0);
        // Not resident: no sequence to measure yet.
        assert_eq!(s.set_door("Meshes\\Door.nif", &at, true, true), None);
        assert_eq!(s.door_count(), 1, "only the one at that place");
        s.effect_graphs
            .insert("meshes/door.nif".into(), Some(graph()));
        assert_eq!(s.set_door("meshes/door.nif", &at, true, true), Some(1.0));
        assert_eq!(s.set_door("meshes/door.nif", &at, false, true), Some(1.0));
        assert_eq!(s.set_door("meshes/door.nif", &at, true, false), None);
        // Another place: no such instance.
        let far = Mat4::from_translation(Vec3::new(9.0, 0.0, 0.0));
        assert_eq!(s.set_door("meshes/door.nif", &far, true, true), None);
        assert_eq!(s.door_count(), 1);
    }

    #[test]
    fn nothing_is_left_on_a_door_that_swings() {
        let mut s = scene();
        let at = |x: f32, y: f32| Vec3::new(x, y, 0.0);
        let leaf = crate::PickMesh::from_triangles(
            vec![at(-9.0, -9.0), at(9.0, -9.0), at(0.0, 9.0)],
            vec![[0, 1, 2]],
        );
        s.picks.insert("meshes/door.nif".into(), Arc::new(leaf));
        let hit = |s: &Scene| {
            let (from, down) = (Vec3::Z * 5.0, Vec3::NEG_Z);
            s.surface_hit("Meshes\\Door.nif", &Mat4::IDENTITY, from, down)
        };
        // One with no sequence to swing by stays put, and takes it.
        assert_eq!(hit(&s), Some((5.0, Vec3::Z)));
        s.effect_graphs
            .insert("meshes/door.nif".into(), Some(Arc::default()));
        assert_eq!(hit(&s), Some((5.0, Vec3::Z)));
        s.effect_graphs
            .insert("meshes/door.nif".into(), Some(graph()));
        assert_eq!(hit(&s), None);
    }

    /// A resident shape on NIF block `block`.
    fn leaf(block: u32) -> super::super::ResidentShape {
        use crate::batch::{MaterialId, MeshId};
        super::super::ResidentShape {
            mesh: MeshId(0),
            material: MaterialId(0),
            local: Mat4::IDENTITY,
            blended: false,
            no_sort: false,
            center: Vec3::ZERO,
            textures: Vec::new(),
            skin: None,
            body: None,
            index_count: 3,
            heavy: None,
            source: Arc::new(crate::Material::default()),
            name: None,
            index: 0,
            nodes: Arc::from(Vec::new()),
            hangs_from: None,
            scabbard: false,
            arrow: false,
            block,
            effect: false,
            local_center: Vec3::ZERO,
            bounds: None,
            bone_boxes: None,
        }
    }

    #[test]
    fn the_drawn_leaf_follows_the_swing_and_the_frame_does_not() {
        let mut s = scene();
        let at = Mat4::from_translation(Vec3::new(1000.0, 0.0, 0.0));
        s.resident
            .insert("meshes/door.nif".into(), vec![leaf(0), leaf(7)]);
        s.effect_graphs
            .insert("meshes/door.nif".into(), Some(graph()));
        s.add_instances([crate::Instance::new("meshes/door.nif", at)]);
        let xs = |s: &Scene| -> Vec<f32> {
            s.draw_items()
                .iter()
                .map(|d| d.transform.w_axis.x)
                .collect()
        };
        assert_eq!(xs(&s), [1000.0, 1000.0], "shut");
        s.set_animation_time(4.0);
        s.set_door("meshes/door.nif", &at, true, true);
        s.set_animation_time(4.5);
        assert_eq!(xs(&s), [1000.0, 1050.0], "the leaf, half way out");
        s.set_animation_time(9.0);
        assert_eq!(xs(&s), [1000.0, 1100.0], "open");
        s.set_door("meshes/door.nif", &at, false, true);
        s.set_animation_time(9.5);
        assert_eq!(xs(&s), [1000.0, 1050.0], "coming back");
        s.set_animation_time(11.0);
        assert_eq!(xs(&s), [1000.0, 1000.0], "shut");
    }

    #[test]
    fn a_posed_objects_listed_shapes_move_and_the_rest_do_not() {
        let mut s = scene();
        let at = Mat4::from_translation(Vec3::new(1000.0, 0.0, 0.0));
        s.resident
            .insert("meshes/gate.nif".into(), vec![leaf(0), leaf(7)]);
        s.add_instances([crate::Instance::new("meshes/gate.nif", at)]);
        let zs = |s: &Scene| -> Vec<f32> {
            s.draw_items()
                .iter()
                .map(|d| d.transform.w_axis.z)
                .collect()
        };
        let up = Mat4::from_translation(Vec3::Z * 200.0);
        s.set_posed("Meshes\\Gate.nif", &at, Arc::new(vec![(7, up)]));
        assert_eq!(zs(&s), [0.0, 200.0]);
        s.set_posed("meshes/gate.nif", &at, Arc::default());
        assert_eq!(zs(&s), [0.0, 0.0]);
    }
}
