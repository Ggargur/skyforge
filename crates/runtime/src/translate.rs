//! `ObjectReference.TranslateTo`, `SplineTranslateTo`,
//! `SplineTranslateToRefNode`, `StopTranslation`, `HasNode` and
//! `MoveToNode`, and `Game.FindClosestActor` (what the critters flee from).
//! `TranslateToRef` and `SplineTranslateToRef` are script functions of the
//! shipped `ObjectReference.psc`.
//!
//! CK wiki "TranslateTo - ObjectReference": speed in units and turn in
//! degrees per second; a turn cap of 0 reaches the target angles with the
//! target position, a cap never turns faster than that;
//! `OnTranslationComplete` once both are reached,
//! `OnTranslationAlmostComplete` whatever the angles are;
//! `OnTranslationFailed` also when a new request replaces one. "Almost" is
//! 90% of the way (`ObjectReference.psc`). A disabled reference cannot be
//! translated. One whose cell is not loaded goes on (the same page: it can
//! be done from anywhere).
//!
//! TODO(unverified): the spline (a cubic Hermite curve whose end tangents
//! point where the two angles face, `afTangentMagnitude` long), its speed
//! along the curve (even in the curve's parameter), the short way around for
//! each angle, that `MoveTo`, `SetPosition` and `SetAngle` end a
//! translation, that a speed of 0 fails, and the port's bounds. Actors are
//! not translated yet: the AI places them.

use std::sync::Arc;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::natives::{float, form_arg, lock, string, this_ref};
use crate::runtime::Runtime;
use crate::state::{Command, State};

/// Most references translating at once; one more fails.
pub const MAX_TRANSLATIONS: usize = 4096;
/// The part of the way after which `OnTranslationAlmostComplete` is sent.
const ALMOST: f64 = 0.9;
/// No position a translation takes lies further out than this.
const MAX_COORD: f32 = 1.0e7;
const MAX_TANGENT: f32 = 1.0e5;
/// Straight pieces the length of a spline is measured in.
const PIECES: usize = 16;
/// Models whose nodes are kept; the map starts over past it.
const MODELS_KEPT: usize = 256;

/// A named node of a model, at scale 1: where it is from the model's origin
/// and how it is turned (row major).
#[derive(Debug, Clone)]
pub struct ModelNode {
    pub name: String,
    pub position: [f32; 3],
    pub rotation: [[f32; 3]; 3],
}

/// Reads the named nodes of the model at a path (as a record's `MODL` has
/// it): the host's, since the runtime reads no meshes.
pub type NodeSource = Arc<dyn Fn(&str) -> Vec<ModelNode> + Send + Sync>;

/// A reference on its way. Angles are radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Translation {
    pub from: [f32; 3],
    pub from_angle: [f32; 3],
    pub to: [f32; 3],
    pub to_angle: [f32; 3],
    /// The length of the spline's tangents; 0 for a straight line.
    pub tangent: f32,
    /// Units per second.
    pub speed: f32,
    /// Radians per second; 0 for no cap.
    pub max_turn: f32,
    /// Real seconds since it began.
    pub elapsed: f64,
    /// `OnTranslationAlmostComplete` was sent.
    pub almost: bool,
}

type Matrix = [[f32; 3]; 3];

/// The rotation of a reference's stored angles:
/// `Rx(-x) * Ry(-y) * Rz(-z)`, as the host draws it.
fn matrix(angle: [f32; 3]) -> Matrix {
    let (sx, cx) = (-angle[0]).sin_cos();
    let (sy, cy) = (-angle[1]).sin_cos();
    let (sz, cz) = (-angle[2]).sin_cos();
    [
        [cy * cz, -cy * sz, sy],
        [sx * sy * cz + cx * sz, cx * cz - sx * sy * sz, -sx * cy],
        [sx * sz - cx * sy * cz, cx * sy * sz + sx * cz, cx * cy],
    ]
}

/// The stored angles of a rotation: the inverse of [`matrix`].
fn angles(m: Matrix) -> [f32; 3] {
    let y = m[0][2].clamp(-1.0, 1.0).asin();
    let (x, z) = if m[0][2].abs() < 0.999_999 {
        ((-m[1][2]).atan2(m[2][2]), (-m[0][1]).atan2(m[0][0]))
    } else {
        (m[2][1].atan2(m[1][1]), 0.0)
    };
    [-x, -y, -z]
}

fn turned(m: Matrix, v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// The short way from angle `a` to `b`.
fn turn(a: f32, b: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (b - a + PI).rem_euclid(TAU) - PI
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

impl Translation {
    /// Whether the game keeps such a translation (also what a save may
    /// hold).
    pub fn is_sound(&self) -> bool {
        let point = |p: [f32; 3]| p.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD);
        point(self.from)
            && point(self.to)
            && point(self.from_angle)
            && point(self.to_angle)
            && self.tangent.abs() <= MAX_TANGENT
            && self.speed > 0.0
            && self.speed <= MAX_COORD
            && (0.0..=MAX_COORD).contains(&self.max_turn)
            && self.elapsed >= 0.0
            && self.elapsed.is_finite()
    }

    /// Where the path is at `t` of it, `0..=1`.
    fn point(&self, t: f32) -> [f32; 3] {
        if self.tangent == 0.0 {
            return [0, 1, 2].map(|i| self.from[i] + (self.to[i] - self.from[i]) * t);
        }
        let facing = |a| turned(matrix(a), [0.0, self.tangent, 0.0]);
        let (m0, m1) = (facing(self.from_angle), facing(self.to_angle));
        let (t2, t3) = (t * t, t * t * t);
        let h = [
            2.0 * t3 - 3.0 * t2 + 1.0,
            t3 - 2.0 * t2 + t,
            -2.0 * t3 + 3.0 * t2,
            t3 - t2,
        ];
        [0, 1, 2].map(|i| h[0] * self.from[i] + h[1] * m0[i] + h[2] * self.to[i] + h[3] * m1[i])
    }

    fn length(&self) -> f32 {
        if self.tangent == 0.0 {
            return distance(self.from, self.to);
        }
        let mut last = self.from;
        (1..=PIECES)
            .map(|i| {
                let next = self.point(i as f32 / PIECES as f32);
                let d = distance(last, next);
                last = next;
                d
            })
            .sum()
    }

    /// Seconds to the target position, and to the target angles too.
    fn times(&self) -> (f64, f64) {
        let travel = f64::from(self.length() / self.speed);
        let widest = (0..3)
            .map(|i| turn(self.from_angle[i], self.to_angle[i]).abs())
            .fold(0.0, f32::max);
        let turning = if self.max_turn > 0.0 {
            f64::from(widest / self.max_turn)
        } else {
            0.0
        };
        (travel, travel.max(turning))
    }

    /// The position and angles now, the part of the way gone and whether
    /// all of it is.
    fn now(&self) -> ([f32; 3], [f32; 3], f64, bool) {
        let (travel, all) = self.times();
        let part = |whole: f64| {
            if whole > self.elapsed {
                self.elapsed / whole
            } else {
                1.0
            }
        };
        let (way, turned) = (part(travel), part(all) as f32);
        let position = if way < 1.0 {
            self.point(way as f32)
        } else {
            self.to
        };
        let done = way >= 1.0 && turned >= 1.0;
        let angle = [0, 1, 2].map(|i| {
            if done {
                self.to_angle[i]
            } else {
                self.from_angle[i] + turn(self.from_angle[i], self.to_angle[i]) * turned
            }
        });
        (position, angle, way, done)
    }
}

impl State {
    fn tell_translation(&mut self, reference: GlobalFormId, event: &'static str) {
        self.commands
            .push_back(Command::Translation { reference, event });
    }

    /// Ends the translation of `id`, if one runs, with
    /// `OnTranslationFailed`.
    pub(crate) fn end_translation(&mut self, id: GlobalFormId) {
        if self.translations.remove(&id).is_some() {
            self.tell_translation(id, "OnTranslationFailed");
        }
    }

    /// Starts a translation of `id` to `to`, angles in degrees.
    fn translate(
        &mut self,
        id: GlobalFormId,
        to: [f32; 3],
        to_angle: [f32; 3],
        (tangent, speed, max_turn): (f32, f32, f32),
    ) {
        self.end_translation(id);
        let actor =
            id == self.player || self.reference(id).is_some_and(|r| r.signature == *b"ACHR");
        if actor {
            return;
        }
        let Some((from, from_angle)) = self.reference(id).map(|r| (r.position, r.angle)) else {
            return;
        };
        let t = Translation {
            from,
            from_angle,
            to,
            to_angle: to_angle.map(f32::to_radians),
            tangent: if tangent.is_finite() {
                tangent.clamp(-MAX_TANGENT, MAX_TANGENT)
            } else {
                0.0
            },
            // `min` would turn a NaN into a speed.
            speed: if speed > MAX_COORD { MAX_COORD } else { speed },
            // A negative cap "causes unpredictable rotation": none.
            max_turn: max_turn.to_radians().clamp(0.0, MAX_COORD),
            elapsed: 0.0,
            almost: false,
        };
        if !t.is_sound() || self.is_disabled(id) || self.translations.len() >= MAX_TRANSLATIONS {
            self.tell_translation(id, "OnTranslationFailed");
            return;
        }
        self.translations.insert(id, t);
    }

    /// Moves every translating reference on by `seconds` and returns the
    /// events for those that got far enough, which the caller sends at once
    /// (a save keeps them in the VM's queue).
    pub(crate) fn step_translations(&mut self, seconds: f64) -> Vec<(GlobalFormId, &'static str)> {
        let mut events = Vec::new();
        let ids: Vec<GlobalFormId> = self.translations.keys().copied().collect();
        for id in ids {
            if self.is_disabled(id) || self.is_held(id) || self.reference(id).is_none() {
                self.end_translation(id);
                continue;
            }
            let Some(t) = self.translations.get_mut(&id) else {
                continue;
            };
            t.elapsed += seconds;
            let (position, angle, way, done) = t.now();
            let almost = way >= ALMOST && !std::mem::replace(&mut t.almost, true);
            if way < ALMOST {
                t.almost = false;
            }
            self.slide(id, position, angle);
            if almost {
                events.push((id, "OnTranslationAlmostComplete"));
            }
            if done {
                self.translations.remove(&id);
                events.push((id, "OnTranslationComplete"));
            }
        }
        events
    }

    /// Puts a translating reference where it is now, and notes it for the
    /// host to move (without drawing it anew).
    fn slide(&mut self, id: GlobalFormId, position: [f32; 3], angle: [f32; 3]) {
        let Some(old) = self.reference(id).map(|r| r.position) else {
            return;
        };
        // Only a change of cell can change what is attached.
        let crossed =
            sky_world::grid_of(old[0], old[1]) != sky_world::grid_of(position[0], position[1]);
        let attached = crossed.then(|| self.attached_before(id)).flatten();
        if let Some(r) = self.reference(id) {
            r.position = position;
            r.angle = angle;
        }
        self.translated.insert(id);
        self.note_box(id);
        self.attached_after(id, attached);
    }

    /// The nodes of the model of the reference `id`.
    fn nodes_of(&mut self, id: GlobalFormId) -> Arc<Vec<ModelNode>> {
        let none = Arc::new(Vec::new());
        let Some(base) = self.reference(id).and_then(|r| r.base) else {
            return none;
        };
        if let Some(n) = self.model_nodes.get(&base) {
            return n.clone();
        }
        let Some(source) = self.node_source.clone() else {
            return none;
        };
        let model = self.world.with_record(base, |_, body| {
            Subrecords::new(body.data())
                .filter_map(Result::ok)
                .find(|s| s.signature.0 == *b"MODL")
                .map(|s| {
                    let path = s.data.strip_suffix(&[0]).unwrap_or(s.data);
                    String::from_utf8_lossy(path).into_owned()
                })
        });
        let model = model.and_then(Result::ok).flatten();
        let nodes = Arc::new(model.map_or_else(Vec::new, |m| source(&m)));
        if self.model_nodes.len() >= MODELS_KEPT {
            self.model_nodes.clear();
        }
        self.model_nodes.insert(base, nodes.clone());
        nodes
    }

    /// Where the node `name` of the reference `id` is in the world, and the
    /// angles it gives.
    fn node_place(&mut self, id: GlobalFormId, name: &str) -> Option<([f32; 3], [f32; 3])> {
        let nodes = self.nodes_of(id);
        let node = nodes.iter().find(|n| n.name.eq_ignore_ascii_case(name))?;
        let (at, angle) = self.reference(id).map(|r| (r.position, r.angle))?;
        let scale = match self.scales.get(&id) {
            Some(&made) => made,
            None => self.placed_scale(id),
        };
        let m = matrix(angle);
        let offset = turned(m, node.position.map(|v| v * scale));
        let r = node.rotation;
        let product: Matrix =
            [0, 1, 2].map(|i| turned([0, 1, 2].map(|c| [r[0][c], r[1][c], r[2][c]]), m[i]));
        let place = [0, 1, 2].map(|i| at[i] + offset[i]);
        let angle = angles(product);
        // A mesh may hold anything.
        (place.iter().chain(&angle))
            .all(|v| v.is_finite() && v.abs() <= MAX_COORD)
            .then_some((place, angle))
    }

    /// The closest living, enabled actor of the loaded references within
    /// `radius` of `at`, in the player's cell space.
    fn closest_actor(&mut self, at: [f32; 3], radius: f32) -> Option<GlobalFormId> {
        if !radius.is_finite() || radius < 0.0 {
            return None;
        }
        let ids: Vec<GlobalFormId> = self
            .loaded_refs
            .iter()
            .copied()
            .chain([self.player])
            .collect();
        let mut best: Option<(f32, GlobalFormId)> = None;
        for id in ids {
            let Some(d) = self.reference(id).and_then(|r| {
                (r.signature == *b"ACHR" && !r.dead && !r.disabled)
                    .then(|| distance(r.position, at))
            }) else {
                continue;
            };
            let closer = best.is_none_or(|(b, i)| d < b || (d == b && id < i));
            if d <= radius && closer && !self.is_disabled(id) {
                best = Some((d, id));
            }
        }
        best.map(|b| b.1)
    }
}

fn triple(c: &NativeCall<'_>, first: usize) -> [f32; 3] {
    [0, 1, 2].map(|i| float(c, first + i, 0.0))
}

pub(crate) fn translate_to(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let how = (0.0, float(c, 6, 0.0), float(c, 7, 0.0));
    st.translate(id, triple(c, 0), triple(c, 3), how);
    Ok(Value::None)
}

pub(crate) fn spline_translate_to(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let how = (float(c, 6, 0.0), float(c, 7, 0.0), float(c, 8, 0.0));
    st.translate(id, triple(c, 0), triple(c, 3), how);
    Ok(Value::None)
}

pub(crate) fn spline_to_node(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let target = form_arg(c, 0).ok_or("SplineTranslateToRefNode needs a target")?;
    let Some((at, angle)) = st.node_place(target, &string(c, 1)) else {
        st.end_translation(id);
        st.tell_translation(id, "OnTranslationFailed");
        return Ok(Value::None);
    };
    let how = (float(c, 2, 0.0), float(c, 3, 0.0), float(c, 4, 0.0));
    st.translate(id, at, angle.map(f32::to_degrees), how);
    Ok(Value::None)
}

pub(crate) fn stop_translation(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    st.end_translation(id);
    Ok(Value::None)
}

pub(crate) fn has_node(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let name = string(c, 0);
    Ok(Value::Bool(st.node_place(id, &name).is_some()))
}

pub(crate) fn move_to_node(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let target = form_arg(c, 0).ok_or("MoveToNode needs a target")?;
    if let Some((at, angle)) = st.node_place(target, &string(c, 1)) {
        st.end_translation(id);
        let cell = st.parent_cell(target);
        st.put(id, at, angle, cell, cell.unwrap_or(target));
    }
    Ok(Value::None)
}

pub(crate) fn find_closest_actor(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let found = st.closest_actor(triple(c, 0), float(c, 3, 0.0));
    Ok(found.map_or(Value::None, |id| st.form_value(id)))
}

impl Runtime {
    /// Who reads model nodes for `HasNode`, `MoveToNode` and
    /// `SplineTranslateToRefNode`.
    pub fn set_node_source(&mut self, source: NodeSource) {
        let mut st = lock(&self.shared);
        st.node_source = Some(source);
        st.model_nodes.clear();
    }

    /// The references a translation moved since the last call.
    pub fn take_translated(&mut self) -> Vec<GlobalFormId> {
        std::mem::take(&mut lock(&self.shared).translated)
            .into_iter()
            .collect()
    }

    /// The translation of `id`, if one runs.
    pub fn translation(&self, id: GlobalFormId) -> Option<Translation> {
        lock(&self.shared).translations.get(&id).copied()
    }
}
