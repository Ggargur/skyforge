//! The camera of killing blows: the `CPTH` tree picks the shots
//! ([`CameraTree::pick`]) and [`Playback`] plays them.
//!
//! The tree is walked as the idle tree is ([`crate::idles`]): the children
//! of a node in the order their previous links give, the first whose
//! conditions pass is entered, and the first node reached that has shots
//! (and no child that does) is taken. A condition nobody can answer fails,
//! which in the masters' tree ends at `FailSafeCamera`.
//!
//! A shot's model (`meshes/cameras/*.nif`) moves a node; its translation
//! is where the camera stands in the frame of the actor the shot names as
//! its location: x to its right, y ahead, seen with the model's own
//! `NiCamera` angle (vertical 20 to 51 degrees in the melee shots). It
//! looks at its target's posed torso ([`TORSO_TARGET`]): the flag for
//! that ([`sky_records::camera::FOLLOWS_TARGET`]) is set in every
//! `CAMS` of the masters but `1stPCam`, so it is not asked (a mod's shot
//! without it would turn as its model's rotation keys say). The model
//! node's rotation is not the view itself: taken so, the melee shots hold
//! the pair in under one frame in ten.
//!
//! TODO(unverified), none said by a public source (the CK wiki has no page
//! on the camera paths' playback): the walk; the frame's origin, taken as
//! [`ORIGIN_HEIGHT`] over the actor's feet; the rotation the models also
//! key (a look at the target does not need it, and it is left out); that
//! a hit shot starts as the blow lands and another follows at the longest
//! time; that the times are real seconds, the model's clock too; that the
//! global time multiplier slows the game and the player's and target's,
//! 1 in every melee shot, are left out; that the camera keeps
//! [`WALL_GAP`] from a wall and looks from higher rather than come nearer
//! than [`MIN_DISTANCE`]; that the area conditions look from the actor
//! they run on. The CK wiki has them start "at the target", but only from
//! the one they run on are they about where the shots stand: the paths ask
//! for the killer's left where the camera is to its left (x below 0).

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Quat, Vec3};
use sky_conditions::{Cond, Evaluator, Queries, Side, Subjects};
use sky_loadorder::GlobalFormId;
use sky_nif::{AnimData, Block, Interpolator, KeyGroup, Nif};
use sky_records::camera::{ACTION_HIT, AT_TIME_ZERO, CameraPath, CameraShot, FIRST_PERSON};
use sky_records::field::FormRef;
use sky_records::items::RecordView;
use sky_vfs::Vfs;
use sky_world::World;

use crate::audio::Rng;

/// What a shot's places are measured from, over an actor's feet: about the
/// hips, where the human skeleton holds `NPC COM`. TODO(unverified).
pub const ORIGIN_HEIGHT: f32 = 68.9;
/// How far the camera stays from a wall it would cross. TODO(unverified).
pub const WALL_GAP: f32 = 10.0;
/// A wall that would bring the camera nearer to what it looks at than this
/// has it look from higher instead: nearer, it stands in the body.
/// TODO(unverified).
pub const MIN_DISTANCE: f32 = 60.0;
/// The heights (degrees over level) it is then tried from, in turn.
const RAISED: [f32; 3] = [30.0, 60.0, 85.0];
/// How far the area around an actor is probed; the masters ask for at
/// most 320.
const AREA_REACH: f32 = 4096.0;
const MAX_DEPTH: usize = 64;
/// No path takes the camera further from its actor.
const MAX_OFFSET: f32 = 4096.0;
/// The node a shot looks at on its target: the "VATS Target" of the
/// torso in `BPTD` `DefaultBodyPartData` (0000001D). TODO(unverified):
/// that the camera paths look there and not at another part.
pub const TORSO_TARGET: &str = "npc spine2 [spn2]";
/// A posed torso further than this from its actor's feet is not believed
/// (the melee pairs carry one under 400 units).
const MAX_BODY: f32 = 600.0;
/// The widest and narrowest a model's camera is taken at (the masters'
/// are between 20 and 65 degrees).
const FOV_RANGE: (f32, f32) = (0.1, 2.6);
/// The slowest a shot runs the game: the slowest of the game's (UESP,
/// "CAMS").
const MIN_RATE: f32 = 0.025;
/// No shot lasts longer: the game's longest is 17 (UESP, "CAMS").
const MAX_SHOT: f32 = 120.0;
/// `GetVATSValue` kind 6, "Vats Action", and its values the melee blow is
/// not: the magic (3) and ranged (4) attacks and the player's death (11),
/// as the masters' paths name them (CK wiki "GetVATSValue").
const VATS_ACTION: i32 = 6;
const NOT_MELEE: [i32; 3] = [3, 4, 11];

/// A camera shot, ready to play.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shot {
    pub name: String,
    pub action: u32,
    pub location: u32,
    pub target: u32,
    pub flags: u32,
    /// The global time multiplier.
    pub rate: f32,
    pub max: f32,
    pub min: f32,
    /// Percent of the way from the target to the other actor.
    pub between: f32,
    pub path: Option<Arc<CamPath>>,
}

/// Where a shot's model puts the camera over time.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CamPath {
    pub keys: KeyGroup<sky_nif::Vec3>,
    /// The node's own translation, for a model with no keys.
    pub rest: Vec3,
    /// The vertical field of view of the model's `NiCamera`, radians.
    pub fov_y: Option<f32>,
}

impl CamPath {
    /// The camera's place at `time`, in the location actor's frame.
    pub fn at(&self, time: f32) -> Vec3 {
        let keyed = self.keys.evaluate(time);
        let at = keyed.map_or(self.rest, Vec3::from);
        // The game's paths stay within a few hundred units.
        if at.is_finite() {
            at.clamp(Vec3::splat(-MAX_OFFSET), Vec3::splat(MAX_OFFSET))
        } else {
            Vec3::ZERO
        }
    }

    /// The path of the node `nif` animates; one with no keys (the
    /// masters' `KillCam_FrontSideFarA.nif`) stays where the node is.
    pub fn from_nif(nif: &Nif) -> Option<CamPath> {
        // The frustum's top is half its height at a distance of one.
        let fov_y = nif.walk_with_roots().find_map(|v| match v.block {
            Block::Camera(c) => Some(2.0 * c.frustum_top.abs().atan()),
            _ => None,
        });
        let fov_y = fov_y
            .filter(|f| f.is_finite() && *f > 0.0)
            .map(|f| f.clamp(FOV_RANGE.0, FOV_RANGE.1));
        nif.walk_with_roots().find_map(|v| {
            let node = v.block.as_node()?;
            let controller = nif.resolve(node.av.net.controller);
            let Some(Block::Controller(c)) = controller else {
                return None;
            };
            let Some(Block::Interpolator(i)) = nif.resolve(c.interpolator) else {
                return None;
            };
            let Interpolator::Transform { data, .. } = &**i else {
                return None;
            };
            let keys = match nif.resolve(*data) {
                Some(Block::AnimData(a)) => match &**a {
                    AnimData::Transform(keys) => keys.translation.clone(),
                    _ => return None,
                },
                _ => KeyGroup::default(),
            };
            Some(CamPath {
                keys,
                rest: Vec3::from(node.av.transform.translation),
                fov_y,
            })
        })
    }
}

/// A node of the tree.
#[derive(Debug, Clone)]
pub struct Node {
    pub id: GlobalFormId,
    pub edid: String,
    pub conditions: Vec<Cond>,
    pub shots: Vec<Arc<Shot>>,
}

/// Every camera path of a load order.
#[derive(Debug, Clone, Default)]
pub struct CameraTree {
    nodes: Vec<Node>,
    /// Indices into `nodes`, in order; the roots under `NULL`.
    children: HashMap<GlobalFormId, Vec<usize>>,
}

impl CameraTree {
    /// From nodes with their parent and previous sibling.
    pub fn from_nodes(list: Vec<(Node, GlobalFormId, GlobalFormId)>) -> CameraTree {
        let mut groups: HashMap<GlobalFormId, Vec<(usize, GlobalFormId)>> = HashMap::new();
        let mut nodes = Vec::with_capacity(list.len());
        for (node, parent, previous) in list {
            groups
                .entry(parent)
                .or_default()
                .push((nodes.len(), previous));
            nodes.push(node);
        }
        let children = groups
            .into_iter()
            .map(|(parent, group)| {
                let mut after: HashMap<GlobalFormId, Vec<usize>> = HashMap::new();
                for &(i, previous) in &group {
                    after.entry(previous).or_default().push(i);
                }
                let mut ordered = Vec::with_capacity(group.len());
                let mut at = GlobalFormId::NULL;
                while let Some(next) = after.remove(&at) {
                    at = nodes[next[0]].id;
                    ordered.extend(next);
                }
                // Those whose chain is broken come last.
                let mut rest: Vec<usize> = after.into_values().flatten().collect();
                rest.sort_unstable();
                ordered.extend(rest);
                (parent, ordered)
            })
            .collect();
        CameraTree { nodes, children }
    }

    /// Every `CPTH` of `world`, with its shots and their models.
    pub fn read(world: &World<'_>, vfs: &Vfs) -> CameraTree {
        let order = world.load_order();
        let mut paths = HashMap::<String, Option<Arc<CamPath>>>::new();
        let mut shots = HashMap::<GlobalFormId, Arc<Shot>>::new();
        for id in world.ids_with_signature(*b"CAMS") {
            let shot = world.with_record(id, |_, body| {
                let v = CameraShot::decode(body, false).ok()?;
                let finite = |x: f32| {
                    if x.is_finite() {
                        x.clamp(0.0, MAX_SHOT)
                    } else {
                        0.0
                    }
                };
                let model = v.model.replace('\\', "/").to_ascii_lowercase();
                let path = (!model.is_empty()).then(|| {
                    let read = || {
                        let bytes = vfs.read(&format!("meshes/{model}")).ok()?;
                        CamPath::from_nif(&Nif::parse(&bytes).ok()?).map(Arc::new)
                    };
                    paths.entry(model.clone()).or_insert_with(read).clone()
                });
                let rate = v.time_multipliers[2];
                Some(Shot {
                    name: v.edid.to_string(),
                    action: v.action,
                    location: v.location,
                    target: v.target,
                    flags: v.flags,
                    // A world stood still would never end the shot.
                    rate: if rate > 0.0 {
                        rate.clamp(MIN_RATE, 1.0)
                    } else {
                        1.0
                    },
                    max: finite(v.max_time),
                    min: finite(v.min_time),
                    between: finite(v.percent_between).min(100.0),
                    path: path.flatten(),
                })
            });
            if let Some(Ok(Some(s))) = shot {
                shots.insert(id, Arc::new(s));
            }
        }
        let mut list = Vec::new();
        for id in world.ids_with_signature(*b"CPTH") {
            let node = world.with_record(id, |info, body| {
                let v = CameraPath::decode(body, false).ok()?;
                let resolve = |r: FormRef| -> Option<GlobalFormId> {
                    if r.is_null() {
                        None
                    } else {
                        order.resolve(info.plugin, r.raw()).ok()
                    }
                };
                let node = Node {
                    id,
                    edid: v.edid.to_string(),
                    conditions: v
                        .conditions
                        .iter()
                        .map(|c| Cond::resolve(c, resolve))
                        .collect(),
                    shots: v
                        .shots
                        .iter()
                        .filter_map(|&s| shots.get(&resolve(s)?).cloned())
                        .collect(),
                };
                let or_null = |r| resolve(r).unwrap_or(GlobalFormId::NULL);
                Some((node, or_null(v.parent), or_null(v.previous)))
            });
            if let Some(Ok(Some(n))) = node {
                list.push(n);
            }
        }
        CameraTree::from_nodes(list)
    }

    /// The shots of the path of editor id `edid`, its conditions unasked
    /// (the console's `killmove`).
    pub fn path(&self, edid: &str) -> Option<&[Arc<Shot>]> {
        let node = (self.nodes.iter()).find(|n| n.edid.eq_ignore_ascii_case(edid))?;
        (!node.shots.is_empty()).then_some(node.shots.as_slice())
    }

    /// The shots the tree picks, conditions run on `who`.
    pub fn pick(&self, who: Subjects, q: &mut dyn Queries) -> Option<&[Arc<Shot>]> {
        let mut eval = Evaluator::new();
        eval.set_strict(true);
        let mut seen = 0;
        self.walk(GlobalFormId::NULL, who, q, &mut eval, (0, &mut seen))
    }

    fn walk(
        &self,
        parent: GlobalFormId,
        who: Subjects,
        q: &mut dyn Queries,
        eval: &mut Evaluator,
        (depth, seen): (usize, &mut usize),
    ) -> Option<&[Arc<Shot>]> {
        if depth > MAX_DEPTH {
            return None;
        }
        for &i in self.children.get(&parent)? {
            // Parents that loop are not walked for ever.
            *seen += 1;
            if *seen > self.nodes.len() {
                return None;
            }
            let n = &self.nodes[i];
            if !eval.evaluate(&n.conditions, who, q) {
                continue;
            }
            if let Some(found) = self.walk(n.id, who, q, eval, (depth + 1, seen)) {
                return Some(found);
            }
            if !n.shots.is_empty() {
                return Some(&n.shots);
            }
        }
        None
    }
}

/// What the camera's conditions are answered from.
pub struct CameraQueries<'a> {
    /// The runtime's answers (races, keywords).
    pub inner: &'a mut dyn Queries,
    pub killer: GlobalFormId,
    pub victim: GlobalFormId,
    /// Feet and yaw of the two.
    pub killer_at: (Vec3, f32),
    pub victim_at: (Vec3, f32),
    pub first_person: bool,
    /// The killer's graph variable of a name.
    pub graph: &'a dyn Fn(&str) -> Option<f32>,
    /// The first hit of a ray through what stands still: origin, unit
    /// direction, reach.
    pub ray: &'a dyn Fn(Vec3, Vec3, f32) -> Option<f32>,
    pub rng: &'a mut Rng,
}

impl Queries for CameraQueries<'_> {
    fn random_percent(&mut self) -> i32 {
        (self.rng.unit() * 100.0) as i32
    }
    fn race(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.inner.race(actor)
    }
    fn has_keyword(&mut self, form: GlobalFormId, keyword: GlobalFormId) -> bool {
        self.inner.has_keyword(form, keyword)
    }
    fn global_value(&mut self, global: GlobalFormId) -> Option<f32> {
        self.inner.global_value(global)
    }
    fn has_magic_effect(&mut self, actor: GlobalFormId, effect: GlobalFormId) -> bool {
        self.inner.has_magic_effect(actor, effect)
    }
    fn paired_animation(&mut self, actor: GlobalFormId) -> Option<bool> {
        Some(actor == self.killer || actor == self.victim)
    }
    fn first_person(&mut self) -> Option<bool> {
        Some(self.first_person)
    }
    fn graph_variable(&mut self, actor: GlobalFormId, name: &str) -> Option<f32> {
        (actor == self.killer).then(|| (self.graph)(name)).flatten()
    }
    fn vats_value(&mut self, kind: i32, value: i32) -> Option<f32> {
        (kind == VATS_ACTION && NOT_MELEE.contains(&value)).then_some(0.0)
    }
    fn vats_area_free(&mut self, actor: GlobalFormId, side: Side) -> Option<f32> {
        let (feet, yaw) = if actor == self.killer {
            self.killer_at
        } else if actor == self.victim {
            self.victim_at
        } else {
            return None;
        };
        let turn = match side {
            Side::Front => 0.0,
            Side::Left => 0.5,
            Side::Back => 1.0,
            Side::Right => 1.5,
        } * std::f32::consts::PI;
        let dir = Vec3::new((yaw + turn).cos(), (yaw + turn).sin(), 0.0);
        let from = feet + Vec3::Z * ORIGIN_HEIGHT;
        Some((self.ray)(from, dir, AREA_REACH).unwrap_or(AREA_REACH))
    }
}

/// An actor as a shot sees it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stand {
    pub feet: Vec3,
    pub yaw: f32,
    /// Where [`TORSO_TARGET`] is posed, when a body is.
    pub torso: Option<Vec3>,
}

impl From<(Vec3, f32)> for Stand {
    fn from((feet, yaw): (Vec3, f32)) -> Stand {
        Stand {
            feet,
            yaw,
            torso: None,
        }
    }
}

impl Stand {
    /// About the hips, where the actor stands.
    fn middle(&self) -> Vec3 {
        self.feet + Vec3::Z * ORIGIN_HEIGHT
    }

    /// What is looked at: the posed torso, else [`Stand::middle`].
    fn aim(&self) -> Vec3 {
        let near = |p: &Vec3| p.distance(self.feet) <= MAX_BODY;
        self.torso.filter(near).unwrap_or_else(|| self.middle())
    }
}

/// The shots of one killing blow, playing.
#[derive(Debug, Clone)]
pub struct Playback {
    shots: Vec<Arc<Shot>>,
    index: usize,
    /// Real seconds of the shot, and of the model's clock.
    time: f32,
    model_time: f32,
}

impl Playback {
    /// `None` for no shots.
    pub fn new(shots: &[Arc<Shot>]) -> Option<Playback> {
        (!shots.is_empty()).then(|| Playback {
            shots: shots.to_vec(),
            index: 0,
            time: 0.0,
            model_time: 0.0,
        })
    }

    pub fn shot(&self) -> &Shot {
        &self.shots[self.index]
    }

    /// Whether the shot puts the camera somewhere: the first person one
    /// leaves the player's view.
    pub fn takes_view(&self) -> bool {
        let s = self.shot();
        s.flags & FIRST_PERSON == 0 && s.path.is_some()
    }

    /// The speed the game runs at.
    pub fn rate(&self) -> f32 {
        self.shot().rate
    }

    /// The shot's own vertical field of view, radians.
    pub fn fov_y(&self) -> Option<f32> {
        self.shot().path.as_ref()?.fov_y
    }

    /// `dt` real seconds go by; `struck` once the blow has landed. The
    /// shot after comes at the longest time, a hit shot as the blow lands
    /// (after the shortest).
    pub fn advance(&mut self, dt: f32, struck: bool) {
        self.time += dt;
        self.model_time += dt;
        let Some(next) = self.shots.get(self.index + 1) else {
            return;
        };
        let now = self.shot();
        let hit = next.action == ACTION_HIT && now.action != ACTION_HIT;
        if (hit && struck && self.time >= now.min) || self.time >= now.max {
            if next.flags & AT_TIME_ZERO != 0 {
                self.model_time = 0.0;
            }
            self.index += 1;
            self.time = 0.0;
        }
    }

    /// Whether the view is to be given back: the pair is `over` and the
    /// shot has had its shortest time, or the last shot its longest.
    pub fn done(&self, over: bool) -> bool {
        let s = self.shot();
        let last = self.index + 1 == self.shots.len();
        (over && self.time >= s.min) || (last && self.time >= s.max)
    }

    /// Where the camera stands and what it looks at, of the attacker and
    /// the victim; `ray` stops it at walls, measured from where the
    /// target stands, so a body that falls does not move the camera.
    pub fn view(
        &self,
        attacker: impl Into<Stand>,
        victim: impl Into<Stand>,
        ray: &dyn Fn(Vec3, Vec3, f32) -> Option<f32>,
    ) -> Option<(Vec3, Vec3)> {
        let (attacker, victim) = (attacker.into(), victim.into());
        let shot = self.shot();
        let path = shot.path.as_ref()?;
        // The target's and the projectile's places are the victim's; the
        // lead actor is taken as the attacker.
        let pick = |who: u32| match who {
            1 | 2 => (victim, attacker),
            _ => (attacker, victim),
        };
        let (from, _) = pick(shot.location);
        let turn = Quat::from_rotation_z(from.yaw - std::f32::consts::FRAC_PI_2);
        let at = from.middle() + turn * path.at(self.model_time);
        let (aim, other) = pick(shot.target);
        let between = shot.between / 100.0;
        let anchor = aim.middle().lerp(other.middle(), between);
        let (dir, far) = (at - anchor)
            .try_normalize()
            .map(|d| (d, anchor.distance(at)))?;
        let position = anchor + clear_of_walls(anchor, dir, far, ray);
        Some((position, aim.aim().lerp(other.aim(), between)))
    }
}

/// From `look`, the way to a camera `far` along `dir`, short of any wall.
/// Where the wall is nearer than [`MIN_DISTANCE`], the first of [`RAISED`]
/// with that much room, else the one with the most.
fn clear_of_walls(
    look: Vec3,
    dir: Vec3,
    far: f32,
    ray: &dyn Fn(Vec3, Vec3, f32) -> Option<f32>,
) -> Vec3 {
    let room = |d: Vec3| ray(look, d, far).map_or(far, |hit| (hit - WALL_GAP).max(1.0).min(far));
    let enough = MIN_DISTANCE.min(far);
    let mut best = (dir, room(dir));
    let level = dir.truncate().normalize_or_zero().extend(0.0);
    for up in RAISED {
        if best.1 >= enough {
            break;
        }
        let (sin, cos) = up.to_radians().sin_cos();
        let raised = level * cos + Vec3::Z * sin;
        let got = room(raised);
        if got > best.1 {
            best = (raised, got);
        }
    }
    best.0 * best.1
}

#[cfg(test)]
mod tests;
