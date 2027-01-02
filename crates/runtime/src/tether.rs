//! Carts tied to their horses (`ObjectReference.TetherToHorse` and
//! `SetMotionType`) and how a cart trails behind.
//!
//! The port's cart is kinematic: the horse pulls it and nothing pushes
//! back. The tip of the pole goes where the horse is, the front axle (on
//! the pole) trails the path of the tip and the back axle trails the front
//! one, each at the length the mesh gives ([`CartGeometry`]). The path is
//! followed in steps of a fixed length, so the same path gives the same
//! cart whatever the frame time. The horse's position is all that is read:
//! the CK wiki's `TetherToHorse` page says the original constrains the horse
//! to the cart's chassis in Havok and moves the horse into place, which the
//! port does not do. TODO(unverified): where the horse stands on the pole,
//! how the original's cart trails, and that a horse further than [`JUMP`]
//! takes its cart at once.
//!
//! `SetMotionType` (`ObjectReference.psc`, `Motion_Keyframed` 4 and
//! `Motion_Fixed` 5) holds a tethered cart where it is and any other type
//! lets it follow again. On other references it does nothing yet.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};

use crate::natives::lock;
use crate::natives::{form_arg, int, this_ref};
use crate::runtime::Runtime;
use crate::state::State;

/// Most carts tied at once (the vanilla data ties a handful).
pub const MAX_TETHERS: usize = 64;
/// Length of path the cart follows at a time, game units.
const STEP: f32 = 4.0;
/// A horse that moved further than this at once did not walk there.
pub const JUMP: f32 = 512.0;
/// A cart this far from where its trail left it was put there by something
/// else (a script's `MoveTo`). TODO(unverified): the port's own.
const MOVED: f32 = 64.0;

/// The lengths of a cart, game units (from its mesh).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CartGeometry {
    /// Front axle to the tip of the pole.
    pub pole: f32,
    /// Back axle to front axle.
    pub wheelbase: f32,
    pub front_radius: f32,
    pub back_radius: f32,
}

/// Where a tethered cart is on the ground plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trail {
    /// The tip of the pole: the horse when it was last followed.
    pub hitch: [f32; 2],
    /// Length of path walked past the last whole step.
    pub carry: f32,
    /// The middles of the front and back axles.
    pub front: [f32; 2],
    pub back: [f32; 2],
    /// How far the front and back wheels have turned, radians in `0..TAU`.
    pub spin: [f32; 2],
}

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn length(a: [f32; 2]) -> f32 {
    a[0].hypot(a[1])
}

/// The point `len` from `to` toward `from` (straight back along `-ahead`
/// when the two are on one spot).
fn trailing(to: [f32; 2], from: [f32; 2], len: f32, ahead: [f32; 2]) -> [f32; 2] {
    let d = sub(from, to);
    let l = length(d);
    let u = if l > 1e-3 {
        [d[0] / l, d[1] / l]
    } else {
        [-ahead[0], -ahead[1]]
    };
    [to[0] + u[0] * len, to[1] + u[1] * len]
}

impl Trail {
    /// The cart straight behind a horse at `horse` heading `heading`
    /// (radians clockwise from +Y).
    pub fn behind(horse: [f32; 2], heading: f32, g: &CartGeometry) -> Trail {
        let ahead = [heading.sin(), heading.cos()];
        let front = trailing(horse, horse, g.pole, ahead);
        Trail {
            hitch: horse,
            carry: 0.0,
            front,
            back: trailing(front, front, g.wheelbase, ahead),
            spin: [0.0; 2],
        }
    }

    /// The horse takes hold of a cart whose axles are at `front` and `back`:
    /// the cart comes to the pole's length from it, or straight behind it
    /// when it is far.
    pub fn take_hold(
        horse: [f32; 2],
        heading: f32,
        front: [f32; 2],
        back: [f32; 2],
        g: &CartGeometry,
    ) -> Trail {
        if length(sub(horse, front)) > JUMP {
            return Trail::behind(horse, heading, g);
        }
        let mut t = Trail {
            hitch: horse,
            carry: 0.0,
            front,
            back,
            spin: [0.0; 2],
        };
        let ahead = [heading.sin(), heading.cos()];
        t.front = trailing(horse, front, g.pole, ahead);
        t.back = trailing(t.front, back, g.wheelbase, ahead);
        t
    }

    /// Follows the horse from where it was to `horse` (not when that is no
    /// number).
    pub fn advance(&mut self, horse: [f32; 2], heading: f32, g: &CartGeometry) {
        if ![horse[0], horse[1], heading].iter().all(|v| v.is_finite()) {
            return;
        }
        if length(sub(horse, self.hitch)) > JUMP {
            let spin = self.spin;
            *self = Trail::behind(horse, heading, g);
            self.spin = spin;
            return;
        }
        // No more steps than a path of `JUMP` has: far from the origin a
        // step is less than the coordinates can tell apart.
        for _ in 0..(JUMP / STEP) as u32 + 2 {
            let d = sub(horse, self.hitch);
            let (len, need) = (length(d), STEP - self.carry);
            // `need` may be 0: `carry` can round up to a whole step.
            if len < need || len == 0.0 {
                self.carry += len;
                break;
            }
            let k = need / len;
            self.hitch = [self.hitch[0] + d[0] * k, self.hitch[1] + d[1] * k];
            self.carry = 0.0;
            self.follow(g);
        }
        self.hitch = horse;
    }

    /// Whether a cart whose front axle is at `front` is not where this
    /// trail left it: its trail has to start again from there.
    pub fn moved(&self, front: [f32; 2], g: &CartGeometry) -> bool {
        length(sub(front, self.drawn(g).front)) > MOVED
    }

    /// The cart as it is drawn: brought up to the horse, past the last
    /// whole step.
    pub fn drawn(&self, g: &CartGeometry) -> Trail {
        let mut t = *self;
        t.follow(g);
        t
    }

    fn follow(&mut self, g: &CartGeometry) {
        let dir = |from: [f32; 2], to: [f32; 2]| {
            let d = sub(to, from);
            let l = length(d).max(1e-3);
            [d[0] / l, d[1] / l]
        };
        let ahead = dir(self.back, self.front);
        let front = trailing(self.hitch, self.front, g.pole, ahead);
        let back = trailing(front, self.back, g.wheelbase, ahead);
        // Each axle rolls by what it moved along the cart, back or forward.
        let along = dir(back, front);
        let rolled = [sub(front, self.front), sub(back, self.back)];
        for (i, (d, r)) in rolled
            .iter()
            .zip([g.front_radius, g.back_radius])
            .enumerate()
        {
            let way = d[0] * along[0] + d[1] * along[1];
            self.spin[i] = (self.spin[i] + way / r.max(1.0)).rem_euclid(std::f32::consts::TAU);
        }
        (self.front, self.back) = (front, back);
    }

    /// Whether every number is one a cart can have (a save's).
    pub fn is_sound(&self) -> bool {
        let points = [self.hitch, self.front, self.back, self.spin];
        points.iter().flatten().all(|v| v.abs() < 1.0e9) && (0.0..=STEP).contains(&self.carry)
    }
}

/// A cart tied to a horse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tether {
    pub horse: GlobalFormId,
    /// Keyframed or fixed: the cart stays where it is.
    pub held: bool,
    /// Unset until the host has seen the cart's mesh.
    pub trail: Option<Trail>,
}

pub(crate) fn tether_to_horse(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let cart = this_ref(st, c)?;
    let Some(horse) = form_arg(c, 0) else {
        st.tethers.remove(&cart);
        return Ok(Value::None);
    };
    // Nor may the horse be a cart this one pulls, at any remove.
    let mut up = Some(horse);
    for _ in 0..=MAX_TETHERS {
        if up == Some(cart) {
            break;
        }
        up = up.and_then(|h| st.tethers.get(&h)).map(|t| t.horse);
    }
    if up == Some(cart) || st.reference(horse).is_none() {
        return Err(format!("{horse:?} cannot pull a cart"));
    }
    if st.tethers.get(&cart).is_some_and(|t| t.horse == horse) {
        return Ok(Value::None);
    }
    if !st.tethers.contains_key(&cart) && st.tethers.len() >= MAX_TETHERS {
        return Err("too many carts are tied".into());
    }
    st.tethers.insert(
        cart,
        Tether {
            horse,
            held: false,
            trail: None,
        },
    );
    Ok(Value::None)
}

pub(crate) fn set_motion_type(st: &mut State, c: &NativeCall<'_>) -> Result<Value, String> {
    let id = this_ref(st, c)?;
    let kind = int(c, 0, 0);
    if let Some(t) = st.tethers.get_mut(&id)
        && (1..=7).contains(&kind)
    {
        t.held = matches!(kind, 4 | 5);
    }
    Ok(Value::None)
}

impl Runtime {
    /// The tied carts, by cart.
    pub fn tethers(&self) -> Vec<(GlobalFormId, Tether)> {
        let st = lock(&self.shared);
        st.tethers.iter().map(|(c, t)| (*c, *t)).collect()
    }

    /// Whether `horse` has a cart tied to it that may move: not held, and
    /// not disabled (the host leaves such a cart alone).
    pub fn draws_cart(&self, horse: GlobalFormId) -> bool {
        let mut st = lock(&self.shared);
        let carts: Vec<GlobalFormId> = st
            .tethers
            .iter()
            .filter(|(_, t)| t.horse == horse && !t.held)
            .map(|(cart, _)| *cart)
            .collect();
        carts.into_iter().any(|cart| !st.is_disabled(cart))
    }

    /// Where the host's cart `cart` has got to. A trail no save could hold
    /// is not taken.
    pub fn set_trail(&mut self, cart: GlobalFormId, trail: Trail) {
        if !trail.is_sound() {
            return;
        }
        if let Some(t) = lock(&self.shared).tethers.get_mut(&cart) {
            t.trail = Some(trail);
        }
    }
}
