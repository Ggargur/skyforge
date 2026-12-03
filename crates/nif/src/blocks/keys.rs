//! Animation key groups and the pure maths that evaluates them at a time.
//!
//! A [`KeyGroup`] is the on-disk `NiKeyGroup`: an interpolation type and a
//! list of time-ordered keys. [`KeyGroup::evaluate`] samples it:
//!
//! * `Linear`: straight lerp (slerp for rotations).
//! * `Quadratic`: cubic Hermite spline using the stored forward/backward
//!   tangents (already expressed per segment, so no time scaling).
//! * `Tbc`: Kochanek-Bartels spline; tangents are derived from the
//!   neighbouring keys and each key's tension / bias / continuity.
//! * `Const`: the value of the last key at or before `t`.
//! * Bool keys always step.

use crate::error::{NifError, Result};
use crate::math::Vec3;
use crate::reader::Reader;

/// `KeyType`: how values between two keys are computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyType {
    Linear,
    Quadratic,
    Tbc,
    /// Rotation stored as three float key groups (only valid for rotations).
    XyzRotation,
    Const,
}

impl KeyType {
    fn from_u32(v: u32) -> Result<KeyType> {
        Ok(match v {
            1 => KeyType::Linear,
            2 => KeyType::Quadratic,
            3 => KeyType::Tbc,
            4 => KeyType::XyzRotation,
            5 => KeyType::Const,
            _ => {
                return Err(NifError::Invalid {
                    what: "key type",
                    value: u64::from(v),
                });
            }
        })
    }
}

/// Extra per-key data, depending on the group's [`KeyType`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KeyTangents<T> {
    None,
    /// Hermite tangents of a `Quadratic` key.
    Quadratic {
        forward: T,
        backward: T,
    },
    /// Kochanek-Bartels parameters of a `Tbc` key.
    Tbc {
        tension: f32,
        bias: f32,
        continuity: f32,
    },
}

/// One animation key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key<T> {
    pub time: f32,
    pub value: T,
    pub tangents: KeyTangents<T>,
}

impl<T> Key<T> {
    /// A key without tangents.
    pub fn new(time: f32, value: T) -> Key<T> {
        Key {
            time,
            value,
            tangents: KeyTangents::None,
        }
    }
}

/// Vector-space operations needed to interpolate a key value.
pub trait KeyValue: Copy {
    fn lerp(a: Self, b: Self, t: f32) -> Self;
    fn add(self, o: Self) -> Self;
    fn sub(self, o: Self) -> Self;
    fn scale(self, f: f32) -> Self;
}

impl KeyValue for f32 {
    fn lerp(a: f32, b: f32, t: f32) -> f32 {
        a + (b - a) * t
    }
    fn add(self, o: f32) -> f32 {
        self + o
    }
    fn sub(self, o: f32) -> f32 {
        self - o
    }
    fn scale(self, f: f32) -> f32 {
        self * f
    }
}

impl KeyValue for Vec3 {
    fn lerp(a: Vec3, b: Vec3, t: f32) -> Vec3 {
        [
            f32::lerp(a[0], b[0], t),
            f32::lerp(a[1], b[1], t),
            f32::lerp(a[2], b[2], t),
        ]
    }
    fn add(self, o: Vec3) -> Vec3 {
        [self[0] + o[0], self[1] + o[1], self[2] + o[2]]
    }
    fn sub(self, o: Vec3) -> Vec3 {
        [self[0] - o[0], self[1] - o[1], self[2] - o[2]]
    }
    fn scale(self, f: f32) -> Vec3 {
        [self[0] * f, self[1] * f, self[2] * f]
    }
}

/// Booleans step: they never blend.
impl KeyValue for bool {
    fn lerp(a: bool, _b: bool, _t: f32) -> bool {
        a
    }
    fn add(self, _o: bool) -> bool {
        self
    }
    fn sub(self, _o: bool) -> bool {
        self
    }
    fn scale(self, _f: f32) -> bool {
        self
    }
}

/// A time-ordered list of keys with one interpolation type.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyGroup<T> {
    pub interpolation: KeyType,
    pub keys: Vec<Key<T>>,
}

impl<T> Default for KeyGroup<T> {
    fn default() -> Self {
        KeyGroup {
            interpolation: KeyType::Linear,
            keys: Vec::new(),
        }
    }
}

/// Cubic Hermite basis: `p0`, `p1` end values, `m0`, `m1` tangents, `u` in 0..1.
fn hermite<T: KeyValue>(p0: T, p1: T, m0: T, m1: T, u: f32) -> T {
    let u2 = u * u;
    let u3 = u2 * u;
    p0.scale(2.0 * u3 - 3.0 * u2 + 1.0)
        .add(p1.scale(-2.0 * u3 + 3.0 * u2))
        .add(m0.scale(u3 - 2.0 * u2 + u))
        .add(m1.scale(u3 - u2))
}

/// Outgoing and incoming Kochanek-Bartels tangents of key `i`.
///
/// A missing neighbour (first/last key) is replaced by the existing
/// difference, so evenly spaced linear data stays linear.
fn tbc_tangents<T: KeyValue>(keys: &[Key<T>], i: usize) -> Option<(T, T)> {
    let k = keys.get(i)?;
    let KeyTangents::Tbc {
        tension: t,
        bias: b,
        continuity: c,
    } = k.tangents
    else {
        return None;
    };
    let d_prev = match i.checked_sub(1).and_then(|p| keys.get(p)) {
        Some(p) => k.value.sub(p.value),
        None => keys.get(i + 1)?.value.sub(k.value),
    };
    let d_next = match keys.get(i + 1) {
        Some(n) => n.value.sub(k.value),
        None => d_prev,
    };
    let out = d_prev
        .scale((1.0 - t) * (1.0 + b) * (1.0 + c) * 0.5)
        .add(d_next.scale((1.0 - t) * (1.0 - b) * (1.0 - c) * 0.5));
    let inc = d_prev
        .scale((1.0 - t) * (1.0 + b) * (1.0 - c) * 0.5)
        .add(d_next.scale((1.0 - t) * (1.0 - b) * (1.0 + c) * 0.5));
    Some((out, inc))
}

impl<T: KeyValue> KeyGroup<T> {
    /// Index of the segment containing `t`: `keys[i].time <= t < keys[i+1].time`.
    fn segment(&self, t: f32) -> usize {
        self.keys
            .partition_point(|k| k.time <= t)
            .saturating_sub(1)
            .min(self.keys.len().saturating_sub(2))
    }

    /// Samples the group at time `t`. `None` only for an empty group;
    /// outside the key range the first/last value is held.
    pub fn evaluate(&self, t: f32) -> Option<T> {
        let first = self.keys.first()?;
        let last = self.keys.last()?;
        if self.keys.len() == 1 || t <= first.time {
            return Some(first.value);
        }
        if t >= last.time {
            return Some(last.value);
        }
        let i = self.segment(t);
        let (a, b) = (self.keys.get(i)?, self.keys.get(i + 1)?);
        let span = b.time - a.time;
        if span <= 0.0 {
            return Some(b.value);
        }
        let u = (t - a.time) / span;
        Some(match self.interpolation {
            KeyType::Const => a.value,
            KeyType::Quadratic => match (a.tangents, b.tangents) {
                (
                    KeyTangents::Quadratic { forward, .. },
                    KeyTangents::Quadratic { backward, .. },
                ) => hermite(a.value, b.value, forward, backward, u),
                _ => T::lerp(a.value, b.value, u),
            },
            KeyType::Tbc => match (tbc_tangents(&self.keys, i), tbc_tangents(&self.keys, i + 1)) {
                (Some((out, _)), Some((_, inc))) => hermite(a.value, b.value, out, inc, u),
                _ => T::lerp(a.value, b.value, u),
            },
            KeyType::Linear | KeyType::XyzRotation => T::lerp(a.value, b.value, u),
        })
    }
}

/// Quaternion `(w, x, y, z)`, the on-disk order.
pub type Quat = [f32; 4];

/// Spherical interpolation between unit quaternions (shortest arc).
pub fn slerp(a: Quat, b: Quat, t: f32) -> Quat {
    let mut dot: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
    let mut b = b;
    if dot < 0.0 {
        dot = -dot;
        b = b.map(|x| -x);
    }
    let (wa, wb) = if dot > 0.9995 {
        (1.0 - t, t)
    } else {
        let theta = dot.clamp(-1.0, 1.0).acos();
        let s = theta.sin();
        (((1.0 - t) * theta).sin() / s, (t * theta).sin() / s)
    };
    let q = [
        wa * a[0] + wb * b[0],
        wa * a[1] + wb * b[1],
        wa * a[2] + wb * b[2],
        wa * a[3] + wb * b[3],
    ];
    let n = q.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 { q.map(|x| x / n) } else { a }
}

/// Hamilton product of two `(w, x, y, z)` quaternions.
pub fn quat_mul(a: Quat, b: Quat) -> Quat {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

/// Quaternion for a rotation of `angle` radians about the unit `axis`.
fn axis_angle(axis: Vec3, angle: f32) -> Quat {
    let (s, c) = (angle * 0.5).sin_cos();
    [c, axis[0] * s, axis[1] * s, axis[2] * s]
}

/// Rotation keys of an `NiTransformData`.
#[derive(Debug, Clone, PartialEq)]
pub enum RotationKeys {
    /// Quaternion keys; `Linear`, `Quadratic` and `Const` keys carry no
    /// tangents, `Tbc` keys carry their parameters.
    Quaternion {
        interpolation: KeyType,
        keys: Vec<Key<Quat>>,
    },
    /// Euler angles in radians, one float group per axis.
    Xyz {
        x: KeyGroup<f32>,
        y: KeyGroup<f32>,
        z: KeyGroup<f32>,
    },
}

impl RotationKeys {
    /// Rotation at time `t` as a quaternion. Quaternion keys are slerped
    /// (also for `Quadratic`/`Tbc`, whose tangents are not applied);
    /// Euler keys are composed as `Rz * Ry * Rx`.
    pub fn evaluate(&self, t: f32) -> Option<Quat> {
        match self {
            RotationKeys::Quaternion {
                interpolation,
                keys,
            } => {
                let first = keys.first()?;
                let last = keys.last()?;
                if keys.len() == 1 || t <= first.time {
                    return Some(first.value);
                }
                if t >= last.time {
                    return Some(last.value);
                }
                let i = keys
                    .partition_point(|k| k.time <= t)
                    .saturating_sub(1)
                    .min(keys.len() - 2);
                let (a, b) = (keys.get(i)?, keys.get(i + 1)?);
                let span = b.time - a.time;
                if span <= 0.0 {
                    return Some(b.value);
                }
                if *interpolation == KeyType::Const {
                    return Some(a.value);
                }
                Some(slerp(a.value, b.value, (t - a.time) / span))
            }
            RotationKeys::Xyz { x, y, z } => {
                let ax = x.evaluate(t).unwrap_or(0.0);
                let ay = y.evaluate(t).unwrap_or(0.0);
                let az = z.evaluate(t).unwrap_or(0.0);
                let qx = axis_angle([1.0, 0.0, 0.0], ax);
                let qy = axis_angle([0.0, 1.0, 0.0], ay);
                let qz = axis_angle([0.0, 0.0, 1.0], az);
                Some(quat_mul(qz, quat_mul(qy, qx)))
            }
        }
    }
}

/// `NiTransformData` / `NiKeyframeData`: rotation, translation and scale keys.
#[derive(Debug, Clone, PartialEq)]
pub struct TransformData {
    pub rotation: RotationKeys,
    pub translation: KeyGroup<Vec3>,
    pub scale: KeyGroup<f32>,
}

/// The sampled channels of a [`TransformData`]; `None` where the channel has no keys.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformSample {
    pub translation: Option<Vec3>,
    pub rotation: Option<Quat>,
    pub scale: Option<f32>,
}

impl TransformData {
    /// Samples all three channels at time `t`.
    pub fn evaluate(&self, t: f32) -> TransformSample {
        TransformSample {
            translation: self.translation.evaluate(t),
            rotation: self.rotation.evaluate(t),
            scale: self.scale.evaluate(t),
        }
    }
}

// ---- decoding ------------------------------------------------------------

/// Reads one value of a key group.
pub(crate) trait ReadKey: Sized {
    fn read(r: &mut Reader) -> Result<Self>;
    const SIZE: usize;
}

impl ReadKey for f32 {
    const SIZE: usize = 4;
    fn read(r: &mut Reader) -> Result<f32> {
        r.f32("key value")
    }
}
impl ReadKey for Vec3 {
    const SIZE: usize = 12;
    fn read(r: &mut Reader) -> Result<Vec3> {
        r.vec3("key value")
    }
}
impl ReadKey for bool {
    const SIZE: usize = 1;
    fn read(r: &mut Reader) -> Result<bool> {
        r.bool("key value")
    }
}

fn read_tbc<T>(r: &mut Reader) -> Result<KeyTangents<T>> {
    Ok(KeyTangents::Tbc {
        tension: r.f32("tension")?,
        bias: r.f32("bias")?,
        continuity: r.f32("continuity")?,
    })
}

/// Reads a `KeyGroup<T>`: count, interpolation (only if any key), keys.
pub(crate) fn read_group<T: ReadKey>(r: &mut Reader) -> Result<KeyGroup<T>> {
    let n = r.u32("num keys")?;
    if n == 0 {
        return Ok(KeyGroup::default());
    }
    let interpolation = KeyType::from_u32(r.u32("key interpolation")?)?;
    let n = r.count(n, 4 + T::SIZE, "keys")?;
    let mut keys = Vec::with_capacity(n);
    for _ in 0..n {
        let time = r.f32("key time")?;
        let value = T::read(r)?;
        let tangents = match interpolation {
            KeyType::Quadratic => KeyTangents::Quadratic {
                forward: T::read(r)?,
                backward: T::read(r)?,
            },
            KeyType::Tbc => read_tbc(r)?,
            _ => KeyTangents::None,
        };
        keys.push(Key {
            time,
            value,
            tangents,
        });
    }
    Ok(KeyGroup {
        interpolation,
        keys,
    })
}

/// Reads the rotation channel of `NiTransformData`.
fn read_rotation(r: &mut Reader) -> Result<RotationKeys> {
    let n = r.u32("num rotation keys")?;
    if n == 0 {
        return Ok(RotationKeys::Quaternion {
            interpolation: KeyType::Linear,
            keys: Vec::new(),
        });
    }
    let interpolation = KeyType::from_u32(r.u32("rotation interpolation")?)?;
    if interpolation == KeyType::XyzRotation {
        return Ok(RotationKeys::Xyz {
            x: read_group(r)?,
            y: read_group(r)?,
            z: read_group(r)?,
        });
    }
    let n = r.count(n, 20, "rotation keys")?;
    let mut keys = Vec::with_capacity(n);
    for _ in 0..n {
        let time = r.f32("key time")?;
        let value = r.vec4("rotation")?;
        let tangents = if interpolation == KeyType::Tbc {
            read_tbc(r)?
        } else {
            KeyTangents::None
        };
        keys.push(Key {
            time,
            value,
            tangents,
        });
    }
    Ok(RotationKeys::Quaternion {
        interpolation,
        keys,
    })
}

pub(crate) fn parse_transform_data(r: &mut Reader) -> Result<TransformData> {
    Ok(TransformData {
        rotation: read_rotation(r)?,
        translation: read_group(r)?,
        scale: read_group(r)?,
    })
}
