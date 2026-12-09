//! Furniture and idle markers the AI uses: beds, chairs, benches, lean
//! markers (`FURN`) and idle markers (`IDLM`) of the loaded cells.
//!
//! A [`Furniture`] is one placed reference with its markers in world
//! space. A furniture's markers come from its model's
//! `BSFurnitureMarkerNode` (nifxml `FurniturePosition`: offset, heading,
//! animation type 1 sit / 2 sleep / 4 lean, entry bits 1 front, 2 behind,
//! 4 right, 8 left, 16 up), placed with the reference's transform
//! ([`Furniture::place`]); an idle marker is one standing marker at the
//! reference, facing its heading, kept for its `IDLT` idle time.
//!
//! The [`FurnitureSet`] holds those of the loaded cells and who uses
//! which marker: a marker serves one actor at a time
//! ([`FurnitureSet::reserve`]). The AI asks it for the nearest free
//! marker of some use within a package's radius
//! ([`FurnitureSet::nearest_free`]).
//!
//! An actor walks to the marker's entry point ([`Marker::entry`]: in
//! front of the marker on the side it is entered from), then snaps to the
//! marker's pose (position and heading) and holds it; leaving, it is put
//! back at the entry point.
//!
//! Unverified (no public source gives the original's numbers): the
//! entry distance ([`ENTRY_DISTANCE`]), entering from the first entry side
//! a marker allows, and snapping instead of playing the enter and exit
//! animations.

use std::collections::HashMap;

use glam::{Vec2, Vec3};
use sky_loadorder::GlobalFormId;

/// How far from a marker (game units) its entry point lies.
pub const ENTRY_DISTANCE: f32 = 64.0;

/// What a marker is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkerUse {
    Sit,
    Sleep,
    Lean,
    /// An idle marker: stand there facing its heading.
    Stand,
}

impl MarkerUse {
    /// From a `FurniturePosition` animation type (1 sit, 2 sleep, 4 lean).
    pub fn from_animation_type(t: u16) -> Option<MarkerUse> {
        match t {
            1 => Some(MarkerUse::Sit),
            2 => Some(MarkerUse::Sleep),
            4 => Some(MarkerUse::Lean),
            _ => None,
        }
    }

    /// The `FurniturePosition` animation type of this use (1 sit, 2
    /// sleep, 4 lean; 0 for an idle marker).
    pub fn animation_type(self) -> u16 {
        match self {
            MarkerUse::Sit => 1,
            MarkerUse::Sleep => 2,
            MarkerUse::Lean => 4,
            MarkerUse::Stand => 0,
        }
    }

    /// How high above the root the furniture clips of this use hold the
    /// body's seat: a marker that high needs no lift. These are the
    /// standard marker heights of vanilla furniture (chairs and benches 34,
    /// beds 37.1; leans and workbenches at the floor), which the chair and
    /// bed clips fit with no vertical root motion and the seated pelvis
    /// 39-46 above the root. Read from the data, not checked against the
    /// original engine; a bedroll (marker at 7-9.5) clamps to the floor
    /// like its own clips expect.
    pub fn standard_height(self) -> f32 {
        match self {
            MarkerUse::Sit => 34.0,
            MarkerUse::Sleep => 37.1,
            MarkerUse::Lean | MarkerUse::Stand => 0.0,
        }
    }
}

/// The side a marker is entered from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Front,
    Behind,
    Right,
    Left,
    Up,
}

impl Side {
    /// The entry bit of this side (1 front, 2 behind, 4 right, 8 left,
    /// 16 up).
    pub fn bit(self) -> u16 {
        match self {
            Side::Front => 1,
            Side::Behind => 2,
            Side::Right => 4,
            Side::Left => 8,
            Side::Up => 16,
        }
    }

    /// The first side `bits` allow (1 front, 2 behind, 4 right, 8 left,
    /// 16 up); front when none is set.
    pub fn from_entry_bits(bits: u16) -> Side {
        [
            (1, Side::Front),
            (8, Side::Left),
            (4, Side::Right),
            (2, Side::Behind),
            (16, Side::Up),
        ]
        .into_iter()
        .find(|(b, _)| bits & b != 0)
        .map_or(Side::Front, |(_, s)| s)
    }
}

/// One marker in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marker {
    /// Where the user's feet (the skeleton's root) go. For furniture: the
    /// reference's height, raised by however far the marker stands above
    /// its use's [`MarkerUse::standard_height`] (the clips carry that
    /// much): a chair's or bed's user stays on the floor, a cart driver
    /// goes up onto the bench.
    pub at: Vec3,
    /// The user's heading (radians counter-clockwise from +x).
    pub yaw: f32,
    pub kind: MarkerUse,
    pub side: Side,
    /// Where the user walks to before taking the pose.
    pub entry: Vec3,
}

impl Marker {
    /// A marker at `at` facing `yaw`, entered from `side`; its entry point
    /// lies [`ENTRY_DISTANCE`] that way.
    pub fn new(at: Vec3, yaw: f32, kind: MarkerUse, side: Side) -> Marker {
        let front = Vec2::new(yaw.cos(), yaw.sin());
        let dir = match side {
            Side::Front | Side::Up => front,
            Side::Behind => -front,
            // Right of a user facing `front`.
            Side::Right => Vec2::new(front.y, -front.x),
            Side::Left => Vec2::new(-front.y, front.x),
        };
        let entry = match (kind, side) {
            (MarkerUse::Stand, _) | (_, Side::Up) => at,
            _ => at + (dir * ENTRY_DISTANCE).extend(0.0),
        };
        Marker {
            at,
            yaw,
            kind,
            side,
            entry,
        }
    }
}

/// A marker as its model gives it (nifxml `FurniturePosition`), before
/// placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelMarker {
    pub offset: Vec3,
    /// Radians, clockwise from the model's +y (like a stored heading).
    pub heading: f32,
    pub animation_type: u16,
    pub entry_bits: u16,
}

/// One furniture or idle marker reference. See the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct Furniture {
    pub reference: GlobalFormId,
    pub markers: Vec<Marker>,
    /// A bedroll (its sleep clips differ from a bed's).
    pub bedroll: bool,
    /// Its base object's keywords (`FurnitureCounterLeanMarker`,
    /// `isCookingSpit`...): with the markers, they choose the animations
    /// its users play.
    pub keywords: Vec<GlobalFormId>,
    /// Idle markers: seconds a user stays (`IDLT`; 0: the user's choice).
    pub wait: f32,
}

impl Furniture {
    /// A furniture reference at `position` with stored rotation `rotation`
    /// (radians, z clockwise) and `scale`, with its model's markers.
    /// Markers of an unknown animation type are left out.
    pub fn place(
        reference: GlobalFormId,
        position: Vec3,
        rotation: [f32; 3],
        scale: f32,
        markers: &[ModelMarker],
    ) -> Furniture {
        let rz = rotation[2];
        // Model +x/+y → world for a rotation `rz` clockwise about z.
        let (s, c) = rz.sin_cos();
        let to_world =
            |v: Vec3| Vec3::new(v.x * c + v.y * s, -v.x * s + v.y * c, v.z) * scale + position;
        let markers = markers
            .iter()
            .filter_map(|m| {
                let kind = MarkerUse::from_animation_type(m.animation_type)?;
                let heading = rz + m.heading;
                let yaw = std::f32::consts::FRAC_PI_2 - heading;
                // The marker stands at the seat or mattress, but the
                // furniture clips already hold the body at a standard
                // height above the root: the root rises only by what the
                // marker stands above that height (a bar stool, a cart's
                // bench, a wall alcove), never below the floor (workbench
                // markers at 0, bedrolls).
                let mut at = to_world(m.offset);
                at.z = position.z + (m.offset.z * scale - kind.standard_height()).max(0.0);
                let mut marker = Marker::new(at, yaw, kind, Side::from_entry_bits(m.entry_bits));
                // The user walks up to it on the floor.
                marker.entry.z = position.z;
                Some(marker)
            })
            .collect();
        Furniture {
            reference,
            markers,
            bedroll: false,
            keywords: Vec::new(),
            wait: 0.0,
        }
    }

    /// An idle marker at `position` facing the stored heading
    /// `rotation[2]`, kept `wait` seconds.
    pub fn idle_marker(
        reference: GlobalFormId,
        position: Vec3,
        rotation: [f32; 3],
        wait: f32,
    ) -> Furniture {
        let yaw = std::f32::consts::FRAC_PI_2 - rotation[2];
        Furniture {
            reference,
            markers: vec![Marker::new(position, yaw, MarkerUse::Stand, Side::Front)],
            bedroll: false,
            keywords: Vec::new(),
            wait,
        }
    }

    /// Whether it has a marker of `kind`.
    pub fn offers(&self, kind: MarkerUse) -> bool {
        self.markers.iter().any(|m| m.kind == kind)
    }
}

/// A marker of a furniture: the reference and the marker's index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Seat {
    pub furniture: GlobalFormId,
    pub marker: u8,
}

/// The furniture of the loaded cells and who uses what. See the module
/// docs.
#[derive(Debug, Clone, Default)]
pub struct FurnitureSet {
    items: HashMap<GlobalFormId, Furniture>,
    cells: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    users: HashMap<Seat, GlobalFormId>,
    seats: HashMap<GlobalFormId, Seat>,
}

impl FurnitureSet {
    pub fn new() -> FurnitureSet {
        FurnitureSet::default()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Sets the furniture of `cell` (replacing what it had).
    pub fn set_cell(&mut self, cell: GlobalFormId, items: Vec<Furniture>) {
        // Read again: who sits on furniture still there keeps sitting.
        for id in self.cells.remove(&cell).unwrap_or_default() {
            self.items.remove(&id);
        }
        let ids = items.iter().map(|f| f.reference).collect();
        for f in items {
            self.items.insert(f.reference, f);
        }
        self.cells.insert(cell, ids);
        self.release_lost();
    }

    /// Drops `cell`'s furniture; its users let go.
    pub fn remove_cell(&mut self, cell: GlobalFormId) {
        for id in self.cells.remove(&cell).unwrap_or_default() {
            self.items.remove(&id);
        }
        self.release_lost();
    }

    /// Users of markers no longer there let go.
    fn release_lost(&mut self) {
        let gone: Vec<GlobalFormId> = self
            .seats
            .iter()
            .filter(|(_, s)| !self.items.contains_key(&s.furniture))
            .map(|(a, _)| *a)
            .collect();
        for a in gone {
            self.release(a);
        }
    }

    pub fn get(&self, reference: GlobalFormId) -> Option<&Furniture> {
        self.items.get(&reference)
    }

    pub fn marker(&self, seat: Seat) -> Option<&Marker> {
        self.items
            .get(&seat.furniture)?
            .markers
            .get(usize::from(seat.marker))
    }

    /// Who uses `seat`.
    pub fn user(&self, seat: Seat) -> Option<GlobalFormId> {
        self.users.get(&seat).copied()
    }

    /// What `actor` holds.
    pub fn seat_of(&self, actor: GlobalFormId) -> Option<Seat> {
        self.seats.get(&actor).copied()
    }

    /// `actor` takes `seat` (letting go of any other): false when someone
    /// else holds it or it does not exist.
    pub fn reserve(&mut self, seat: Seat, actor: GlobalFormId) -> bool {
        if self.marker(seat).is_none() {
            return false;
        }
        match self.users.get(&seat) {
            Some(a) if *a != actor => return false,
            Some(_) => return true,
            None => {}
        }
        self.release(actor);
        self.users.insert(seat, actor);
        self.seats.insert(actor, seat);
        true
    }

    /// `actor` lets go of what it holds.
    pub fn release(&mut self, actor: GlobalFormId) {
        if let Some(s) = self.seats.remove(&actor) {
            self.users.remove(&s);
        }
    }

    /// The free marker (or the one `actor` holds) whose kind `want`
    /// accepts and whose position is within `radius` of `centre` in plan
    /// view, nearest `from`. With `only`, just that reference's markers.
    pub fn nearest_free(
        &self,
        actor: GlobalFormId,
        centre: Vec3,
        radius: f32,
        from: Vec3,
        only: Option<GlobalFormId>,
        want: impl Fn(&Furniture, &Marker) -> bool,
    ) -> Option<Seat> {
        self.free(actor, centre, radius, from, only, want)
            .first()
            .map(|(_, s)| *s)
    }

    /// The markers [`FurnitureSet::nearest_free`] chooses from, nearest
    /// `from` first, with their distance.
    pub fn free(
        &self,
        actor: GlobalFormId,
        centre: Vec3,
        radius: f32,
        from: Vec3,
        only: Option<GlobalFormId>,
        want: impl Fn(&Furniture, &Marker) -> bool,
    ) -> Vec<(f32, Seat)> {
        let mut out = Vec::new();
        let mut consider = |f: &Furniture| {
            for (i, m) in f.markers.iter().enumerate() {
                let Ok(marker) = u8::try_from(i) else {
                    break;
                };
                let seat = Seat {
                    furniture: f.reference,
                    marker,
                };
                if self.users.get(&seat).is_some_and(|u| *u != actor) || !want(f, m) {
                    continue;
                }
                if m.at.truncate().distance(centre.truncate()) > radius {
                    continue;
                }
                // The z term keeps a marker on another floor behind ones
                // on this floor.
                let d = m.entry.truncate().distance(from.truncate()) + (m.at.z - from.z).abs();
                out.push((d, seat));
            }
        };
        match only {
            Some(r) => {
                if let Some(f) = self.items.get(&r) {
                    consider(f);
                }
            }
            None => self.items.values().for_each(&mut consider),
        }
        out.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| (a.1.furniture, a.1.marker).cmp(&(b.1.furniture, b.1.marker)))
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cell read again keeps who sits where (on furniture still there).
    #[test]
    fn reading_a_cell_again_keeps_its_users() {
        let place = |id: u32, x: f32| Furniture {
            reference: GlobalFormId::new(0, id),
            markers: vec![Marker::new(
                Vec3::new(x, 0.0, 0.0),
                0.0,
                MarkerUse::Sit,
                Side::Front,
            )],
            bedroll: false,
            keywords: Vec::new(),
            wait: 0.0,
        };
        let cell = GlobalFormId::new(0, 0x100);
        let (a, b) = (GlobalFormId::new(0, 0x77), GlobalFormId::new(0, 0x78));
        let mut set = FurnitureSet::new();
        set.set_cell(cell, vec![place(1, 0.0), place(2, 100.0)]);
        let seat = |f: u32| Seat {
            furniture: GlobalFormId::new(0, f),
            marker: 0,
        };
        assert!(set.reserve(seat(1), a));
        assert!(set.reserve(seat(2), b));
        set.set_cell(cell, vec![place(1, 0.0)]);
        assert_eq!(set.user(seat(1)), Some(a));
        assert_eq!(set.seat_of(b), None, "its chair is gone");
    }

    fn gid(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    #[test]
    fn markers_are_placed_with_the_reference() {
        // A chair turned 90° clockwise (its front, model +y, now faces +x):
        // the marker 10 units in front of its origin is 10 units along +x.
        let f = Furniture::place(
            gid(1),
            Vec3::new(100.0, 0.0, 5.0),
            [0.0, 0.0, std::f32::consts::FRAC_PI_2],
            1.0,
            &[ModelMarker {
                offset: Vec3::new(0.0, 10.0, 0.0),
                heading: 0.0,
                animation_type: 1,
                entry_bits: 1,
            }],
        );
        let m = f.markers[0];
        assert!(
            m.at.abs_diff_eq(Vec3::new(110.0, 0.0, 5.0), 1e-3),
            "{}",
            m.at
        );
        // Facing the model's +y, turned: +x (yaw 0).
        assert!(m.yaw.abs() < 1e-5, "{}", m.yaw);
        assert_eq!(m.kind, MarkerUse::Sit);
        assert!(
            m.entry
                .abs_diff_eq(Vec3::new(110.0 + ENTRY_DISTANCE, 0.0, 5.0), 1e-3),
            "{}",
            m.entry
        );
        // A bed entered from its left side: the entry is to the user's left.
        let bed = Furniture::place(
            gid(2),
            Vec3::ZERO,
            [0.0; 3],
            1.0,
            &[ModelMarker {
                offset: Vec3::ZERO,
                heading: 0.0,
                animation_type: 2,
                entry_bits: 8,
            }],
        );
        let m = bed.markers[0];
        assert_eq!((m.kind, m.side), (MarkerUse::Sleep, Side::Left));
        // Facing +y, left is -x.
        assert!(
            m.entry
                .abs_diff_eq(Vec3::new(-ENTRY_DISTANCE, 0.0, 0.0), 1e-3)
        );
        // Unknown animation types are left out.
        let none = Furniture::place(
            gid(3),
            Vec3::ZERO,
            [0.0; 3],
            1.0,
            &[ModelMarker {
                offset: Vec3::ZERO,
                heading: 0.0,
                animation_type: 0,
                entry_bits: 0,
            }],
        );
        assert!(none.markers.is_empty());
    }

    /// Uses and sides round-trip their `FurniturePosition` numbers.
    #[test]
    fn uses_and_sides_give_back_their_numbers() {
        for t in [1, 2, 4] {
            let u = MarkerUse::from_animation_type(t).expect("use");
            assert_eq!(u.animation_type(), t);
        }
        assert_eq!(MarkerUse::Stand.animation_type(), 0);
        for bit in [1, 2, 4, 8, 16] {
            assert_eq!(Side::from_entry_bits(bit).bit(), bit);
        }
    }

    /// Issue #105: the furniture clips hold the body at a standard seat or
    /// mattress height above the root, so the root goes only as far above
    /// the reference as the marker stands above that height.
    #[test]
    fn the_root_rises_by_the_marker_height_above_the_standard_seat() {
        let root = |z: f32, kind: u16, scale: f32| {
            let f = Furniture::place(
                gid(1),
                Vec3::new(0.0, 0.0, 100.0),
                [0.0; 3],
                scale,
                &[ModelMarker {
                    offset: Vec3::new(0.0, -10.0, z),
                    heading: 0.0,
                    animation_type: kind,
                    entry_bits: 1,
                }],
            );
            let m = f.markers[0];
            // The entry point stays on the floor.
            assert!((m.entry.z - 100.0).abs() < 1e-3, "{}", m.entry);
            m.at.z - 100.0
        };
        let cases = [
            ("chair", 34.003, 1, 1.0, 0.0),
            ("bench", 33.84, 1, 1.0, 0.0),
            ("workbench", 0.0, 1, 1.0, 0.0),
            ("bar stool", 49.39, 1, 1.0, 15.39),
            ("cart passenger", 59.4, 1, 1.0, 25.4),
            ("cart driver", 132.35, 1, 1.0, 98.35),
            ("chair at twice the size", 34.0, 1, 2.0, 34.0),
            ("bed", 37.093, 2, 1.0, 0.0),
            ("bedroll", 9.483, 2, 1.0, 0.0),
            ("ground bedroll", 0.0, 2, 1.0, 0.0),
            ("wall alcove", 114.0, 2, 1.0, 76.9),
            ("rail lean", 0.0, 4, 1.0, 0.0),
        ];
        for (name, z, kind, scale, want) in cases {
            let got = root(z, kind, scale);
            assert!((got - want).abs() < 0.01, "{name}: {got} not {want}");
        }
    }

    #[test]
    fn a_marker_serves_one_actor_and_the_nearest_free_one_is_found() {
        let mut set = FurnitureSet::new();
        let chair = |id, x| Furniture {
            reference: gid(id),
            markers: vec![Marker::new(
                Vec3::new(x, 0.0, 0.0),
                0.0,
                MarkerUse::Sit,
                Side::Front,
            )],
            bedroll: false,
            keywords: Vec::new(),
            wait: 0.0,
        };
        set.set_cell(gid(0x100), vec![chair(1, 100.0), chair(2, 300.0)]);
        let sit = |_: &Furniture, m: &Marker| m.kind == MarkerUse::Sit;
        let (a, b) = (gid(0x50), gid(0x51));
        let near = set.nearest_free(a, Vec3::ZERO, 500.0, Vec3::ZERO, None, sit);
        let first = Seat {
            furniture: gid(1),
            marker: 0,
        };
        assert_eq!(near, Some(first));
        assert!(set.reserve(first, a));
        assert!(!set.reserve(first, b), "taken");
        // b gets the other chair; a still finds its own.
        let other = set.nearest_free(b, Vec3::ZERO, 500.0, Vec3::ZERO, None, sit);
        assert_eq!(other.map(|s| s.furniture), Some(gid(2)));
        assert_eq!(
            set.nearest_free(a, Vec3::ZERO, 500.0, Vec3::ZERO, None, sit),
            Some(first)
        );
        // Out of the radius: none.
        assert!(
            set.nearest_free(b, Vec3::ZERO, 50.0, Vec3::ZERO, None, sit)
                .is_none()
        );
        // Only one reference.
        assert!(
            set.nearest_free(b, Vec3::ZERO, 500.0, Vec3::ZERO, Some(gid(1)), sit)
                .is_none()
        );
        set.release(a);
        assert!(set.reserve(first, b));
        assert_eq!(set.seat_of(b), Some(first));
        // The cell unloads: users let go.
        set.remove_cell(gid(0x100));
        assert!(set.seat_of(b).is_none() && set.is_empty());
    }
}
