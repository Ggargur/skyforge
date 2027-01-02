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
//! back at the entry point. A marker allows several sides
//! ([`Marker::sides`], the model's entry bits less those the furniture
//! record disables); the AI enters from the one the actor comes from
//! ([`Marker::approach`]) and the set remembers it while the actor holds
//! the marker ([`FurnitureSet::set_side`]), so the enter and exit clips
//! and the conditions that read the entry type follow the side taken.
//!
//! Unverified (no public source gives the original's numbers or its
//! choice among the entry points): the entry distance
//! ([`ENTRY_DISTANCE`]), taking the allowed side whose entry point is on
//! the navmesh and nearest the actor, and snapping instead of playing the
//! enter and exit animations.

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

    /// How far above the marker's height the furniture clips of this use
    /// hold the pelvis: 5 for the chair clip (`chair_idlebasevar1`, pelvis
    /// 39.0 above the root, marker 34), 16 for the bed's
    /// (`bed_leftsleep`, 53.2 over 37.1). Measured on the vanilla clips,
    /// not checked against the original engine; the clips of the bar
    /// stool (54.7 over 49.4) and the carriage driver's bench (133.8 over
    /// 132.35) sit within a few units of the chair's.
    pub fn pelvis_above_seat(self) -> f32 {
        match self {
            MarkerUse::Sit => 5.0,
            MarkerUse::Sleep => 16.0,
            MarkerUse::Lean | MarkerUse::Stand => 0.0,
        }
    }

    /// The height above the root at which a clip whose pelvis is
    /// `pelvis` above the root holds the seat: what to pass to
    /// [`FurnitureSet::hold_height`].
    pub fn held_height(self, pelvis: f32) -> f32 {
        pelvis - self.pelvis_above_seat()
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
    /// much): a chair's or bed's user stays on the floor, a user of a
    /// marker standing higher goes up. Once the user's clip is known it
    /// is where that clip puts the body on the marker instead
    /// ([`FurnitureSet::hold_height`]): a clip that holds the body at the
    /// bench's height (the carriage driver's) needs no lift.
    pub at: Vec3,
    /// The user's heading (radians counter-clockwise from +x).
    pub yaw: f32,
    pub kind: MarkerUse,
    /// The side it is entered from by default: the first one it allows.
    pub side: Side,
    /// Where the user walks to before taking the pose, entering from
    /// `side`.
    pub entry: Vec3,
    /// Every entry side it allows (the bits of [`Side::bit`]).
    pub sides: u16,
    /// How high the model puts the marker above the furniture's floor
    /// (scaled); 0 for a marker made without a model.
    pub height: f32,
    /// The height of [`Marker::at`] before any user's clip moved it
    /// ([`FurnitureSet::hold_height`]); what it returns to when the user
    /// lets go.
    pub standard_z: f32,
    /// The keyword a user must have (the `FURN` marker entry's `FNMK`).
    pub keyword: Option<GlobalFormId>,
}

impl Marker {
    /// A marker at `at` facing `yaw`, entered from `side`; its entry point
    /// lies [`ENTRY_DISTANCE`] that way. It allows that side only (see
    /// [`Marker::with_sides`]).
    pub fn new(at: Vec3, yaw: f32, kind: MarkerUse, side: Side) -> Marker {
        Marker {
            at,
            yaw,
            kind,
            side,
            entry: entry_point(at, yaw, kind, side),
            sides: side.bit(),
            height: 0.0,
            standard_z: at.z,
            keyword: None,
        }
    }

    /// Where the root goes, up from the floor the marker stands on
    /// ([`Marker::entry`]), for a user whose clip holds the seat `held`
    /// above the root: the root rises by what the marker stands above
    /// that, never below the floor (a clip that holds the body higher than
    /// the marker, as the carriage driver's does, needs no lift).
    pub fn root_z(&self, held: f32) -> f32 {
        self.entry.z + (self.height - held).max(0.0)
    }

    /// The same marker allowing the sides in `bits` (1 front, 2 behind,
    /// 4 right, 8 left, 16 up); its default side is the first of them.
    /// No known side leaves it as it is.
    pub fn with_sides(mut self, bits: u16) -> Marker {
        let bits = bits & 0x1f;
        if bits != 0 {
            self.side = Side::from_entry_bits(bits);
            self.sides = bits;
            let z = self.entry.z;
            self.entry = entry_point(self.at, self.yaw, self.kind, self.side).with_z(z);
        }
        self
    }

    /// The entry point when entered from `side`, on the floor the default
    /// one is on.
    pub fn entry_on(&self, side: Side) -> Vec3 {
        entry_point(self.at, self.yaw, self.kind, side).with_z(self.entry.z)
    }

    /// The entry point when entered from `side`: `entry` itself for the
    /// default side.
    pub fn entry_for(&self, side: Side) -> Vec3 {
        if side == self.side {
            self.entry
        } else {
            self.entry_on(side)
        }
    }

    /// Whether `side` is one it allows.
    pub fn allows(&self, side: Side) -> bool {
        self.sides & side.bit() != 0
    }

    /// The sides to enter from: those it allows, `Up` only when it allows
    /// no other.
    pub fn entries(&self) -> impl Iterator<Item = Side> + '_ {
        let walkable = self.sides & !Side::Up.bit() != 0;
        [Side::Front, Side::Left, Side::Right, Side::Behind, Side::Up]
            .into_iter()
            .filter(move |s| self.allows(*s) && (*s != Side::Up || !walkable))
    }

    /// The side to enter from for an actor at `from`: of the allowed
    /// sides whose entry point `reachable` accepts (the default side when
    /// none is), the one nearest `from` in plan view. Ties go to the
    /// earlier side (front, left, right, behind).
    ///
    /// TODO(unverified): no public source says how the original picks
    /// among the entry points a marker allows.
    pub fn approach(&self, from: Vec3, reachable: impl Fn(Vec3) -> bool) -> (Side, Vec3) {
        self.entries()
            .map(|s| (s, self.entry_for(s)))
            .filter(|(_, e)| reachable(*e))
            .min_by(|a, b| {
                a.1.truncate()
                    .distance_squared(from.truncate())
                    .total_cmp(&b.1.truncate().distance_squared(from.truncate()))
            })
            .unwrap_or((self.side, self.entry))
    }
}

/// Where a marker is entered from on `side`.
fn entry_point(at: Vec3, yaw: f32, kind: MarkerUse, side: Side) -> Vec3 {
    let front = Vec2::new(yaw.cos(), yaw.sin());
    let dir = match side {
        Side::Front | Side::Up => front,
        Side::Behind => -front,
        // Right of a user facing `front`.
        Side::Right => Vec2::new(front.y, -front.x),
        Side::Left => Vec2::new(-front.y, front.x),
    };
    match (kind, side) {
        (MarkerUse::Stand, _) | (_, Side::Up) => at,
        _ => at + (dir * ENTRY_DISTANCE).extend(0.0),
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
    /// A dragon perch: its base's marker flags have "Is Perch".
    pub perch: bool,
    /// Its base object's keywords (`FurnitureCounterLeanMarker`,
    /// `isCookingSpit`...): with the markers, they choose the animations
    /// its users play.
    pub keywords: Vec<GlobalFormId>,
    /// Idle markers: seconds a user stays (`IDLT`; 0: the user's choice).
    pub wait: f32,
    /// Idle markers: what their users play.
    pub list: Option<MarkerIdles>,
}

/// The idles of an idle marker (`IDLM`: `IDLF` and `IDLA`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MarkerIdles {
    /// The `IDLE` forms, as listed.
    pub idles: Vec<GlobalFormId>,
    /// "Run In Sequence", else one at random.
    pub sequence: bool,
    /// "Do Once": each is played only once.
    pub once: bool,
    /// "Ignored by Sandbox": a sandbox does not find the marker.
    pub ignored_by_sandbox: bool,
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
                let mut marker = Marker::new(at, yaw, kind, Side::Front).with_sides(m.entry_bits);
                // The user walks up to it on the floor.
                marker.entry.z = position.z;
                marker.height = m.offset.z * scale;
                Some(marker)
            })
            .collect();
        Furniture {
            reference,
            markers,
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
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
            perch: false,
            keywords: Vec::new(),
            wait,
            list: None,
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
    /// The side each held marker is entered from, when it is not the
    /// marker's default (see [`FurnitureSet::set_side`]).
    entered: HashMap<Seat, Side>,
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
        // Read again: who sits on furniture still there keeps sitting, at
        // the height their clip put the root.
        let held: Vec<(Seat, f32, f32)> = self
            .users
            .keys()
            .filter_map(|s| self.marker(*s).map(|m| (*s, m.standard_z, m.at.z)))
            .collect();
        for id in self.cells.remove(&cell).unwrap_or_default() {
            self.items.remove(&id);
        }
        let ids = items.iter().map(|f| f.reference).collect();
        for f in items {
            self.items.insert(f.reference, f);
        }
        for (seat, standard, z) in held {
            if let Some(m) = self
                .items
                .get_mut(&seat.furniture)
                .and_then(|f| f.markers.get_mut(usize::from(seat.marker)))
                && (m.standard_z - standard).abs() < 1e-3
            {
                m.at.z = z;
            }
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

    /// The user of `seat` plays a clip that holds the seat `held` above
    /// the root (see [`MarkerUse::held_height`]): the marker's root goes
    /// where that puts the body on the seat ([`Marker::root_z`]), instead
    /// of at the standard seat height. Kept while the user holds the seat,
    /// also through a new reading of its cell; when the user lets go the
    /// marker is at its standard height again.
    /// False when [`FurnitureSet::held_root_z`] has no height for it.
    pub fn hold_height(&mut self, seat: Seat, held: f32) -> bool {
        let Some(z) = self.held_root_z(seat, held) else {
            return false;
        };
        let m = self
            .items
            .get_mut(&seat.furniture)
            .and_then(|f| f.markers.get_mut(usize::from(seat.marker)));
        m.map(|m| m.at.z = z).is_some()
    }

    /// Where the root of `seat`'s user goes for a clip that holds the seat
    /// `held` above it. None when there is no such marker, it is not a seat
    /// or a bed, or `held` is not a finite height. None for a bedroll: its
    /// clips (the pelvis 18.6 or 21.1 above the root) do not hold the body
    /// 16 above the mattress as a bed's do, and the root already goes on
    /// the ground there.
    pub fn held_root_z(&self, seat: Seat, held: f32) -> Option<f32> {
        let f = self.items.get(&seat.furniture).filter(|f| !f.bedroll)?;
        let m = f.markers.get(usize::from(seat.marker))?;
        (held.is_finite() && matches!(m.kind, MarkerUse::Sit | MarkerUse::Sleep))
            .then(|| m.root_z(held))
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
            self.entered.remove(&s);
            // The next user starts at the standard height.
            if let Some(m) = self
                .items
                .get_mut(&s.furniture)
                .and_then(|f| f.markers.get_mut(usize::from(s.marker)))
            {
                m.at.z = m.standard_z;
            }
        }
    }

    /// Whether `seat` is for an actor that has the keywords `has` says
    /// yes to. A marker naming a keyword takes only actors with it, and
    /// an actor with one of the furniture's marker keywords takes only
    /// such a marker (the executioner does not lie down on the block).
    /// TODO(unverified): read from the data, the two blocks that name
    /// marker keywords and the idle tree's roots for them.
    pub fn suits(&self, seat: Seat, mut has: impl FnMut(GlobalFormId) -> bool) -> bool {
        let Some(f) = self.items.get(&seat.furniture) else {
            return false;
        };
        match f.markers.get(usize::from(seat.marker)).map(|m| m.keyword) {
            Some(Some(k)) => has(k),
            Some(None) => !f.markers.iter().filter_map(|m| m.keyword).any(has),
            None => false,
        }
    }

    /// Says which side `actor`, who holds `seat`, enters it from. False
    /// (and nothing changes) when it does not hold it or the marker does
    /// not allow that side.
    pub fn set_side(&mut self, seat: Seat, actor: GlobalFormId, side: Side) -> bool {
        if self.users.get(&seat) != Some(&actor)
            || !self.marker(seat).is_some_and(|m| m.allows(side))
        {
            return false;
        }
        self.entered.insert(seat, side);
        true
    }

    /// The side `seat` is entered from: the one its user chose, else the
    /// marker's default; None when it does not exist.
    pub fn side(&self, seat: Seat) -> Option<Side> {
        let m = self.marker(seat)?;
        Some(
            self.entered
                .get(&seat)
                .copied()
                .filter(|s| m.allows(*s))
                .unwrap_or(m.side),
        )
    }

    /// The entry point of `seat` on the side it is entered from.
    pub fn entry(&self, seat: Seat) -> Option<Vec3> {
        let m = self.marker(seat)?;
        Some(m.entry_for(self.side(seat)?))
    }

    /// The free marker (or the one `actor` holds) whose kind `want`
    /// accepts and whose position is within `radius` of `centre` in plan
    /// view, nearest `from`. With `only`, just that reference's markers,
    /// wherever they are.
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
                // Furniture the package names is used wherever it stands.
                if only.is_none() && m.at.truncate().distance(centre.truncate()) > radius {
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
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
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

    /// The executioner's block: a marker that asks a keyword takes only
    /// who has it, and who has one takes no other's marker.
    #[test]
    fn a_marker_s_keyword_picks_who_sits_on_it() {
        let marker = |keyword| Marker {
            keyword,
            ..Marker::new(Vec3::ZERO, 0.0, MarkerUse::Sit, Side::Front)
        };
        let mut set = FurnitureSet::new();
        let block = Furniture {
            reference: gid(1),
            markers: vec![marker(Some(gid(10))), marker(None), marker(Some(gid(11)))],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        };
        set.set_cell(gid(0x100), vec![block]);
        let suits = |marker, has: Option<u32>| {
            let seat = Seat {
                furniture: gid(1),
                marker,
            };
            set.suits(seat, |k| Some(k) == has.map(gid))
        };
        assert!(suits(0, Some(10)) && !suits(0, None) && !suits(0, Some(11)));
        assert!(suits(1, None) && !suits(1, Some(10)) && !suits(1, Some(11)));
        assert!(suits(2, Some(11)));
        // A keyword no marker asks says nothing.
        assert!(suits(1, Some(12)));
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

    /// A marker allows the sides its entry bits name; an actor takes the
    /// allowed side nearest it whose entry point it can walk to.
    #[test]
    fn a_marker_is_entered_from_the_nearest_allowed_walkable_side() {
        // A bed facing +y, entered from its left (-x) or right (+x).
        let bed = Furniture::place(
            gid(1),
            Vec3::ZERO,
            [0.0; 3],
            1.0,
            &[ModelMarker {
                offset: Vec3::ZERO,
                heading: 0.0,
                animation_type: 2,
                entry_bits: Side::Left.bit() | Side::Right.bit(),
            }],
        );
        let m = bed.markers[0];
        assert_eq!(m.sides, 12);
        assert_eq!(m.side, Side::Left, "the default is the first allowed");
        assert!(
            m.entry_on(Side::Right)
                .abs_diff_eq(Vec3::new(ENTRY_DISTANCE, 0.0, 0.0), 1e-3)
        );
        assert_eq!(m.entry, m.entry_for(Side::Left));
        assert!(!m.allows(Side::Front));
        let any = |_: Vec3| true;
        // From either side of it, the side nearer.
        assert_eq!(m.approach(Vec3::new(500.0, 0.0, 0.0), any).0, Side::Right);
        assert_eq!(m.approach(Vec3::new(-500.0, 0.0, 0.0), any).0, Side::Left);
        // Against a wall on the right: the left, whichever side it comes from.
        let wall = |e: Vec3| e.x < 0.0;
        let (side, at) = m.approach(Vec3::new(500.0, 0.0, 0.0), wall);
        assert_eq!((side, at), (Side::Left, m.entry));
        // Nowhere to walk to: the default.
        assert_eq!(
            m.approach(Vec3::new(500.0, 0.0, 0.0), |_| false).0,
            Side::Left
        );
        // Equally near: the earlier side (left before right).
        assert_eq!(m.approach(Vec3::new(0.0, 500.0, 0.0), any).0, Side::Left);
        // Up is a way in only when there is no other.
        let up = Marker::new(Vec3::ZERO, 0.0, MarkerUse::Sit, Side::Front)
            .with_sides(Side::Up.bit() | Side::Behind.bit());
        assert_eq!(up.entries().collect::<Vec<_>>(), [Side::Behind]);
        let only_up =
            Marker::new(Vec3::ZERO, 0.0, MarkerUse::Sit, Side::Front).with_sides(Side::Up.bit());
        assert_eq!(only_up.entries().collect::<Vec<_>>(), [Side::Up]);
        // No bits, or bits no side has: unchanged.
        let none = Marker::new(Vec3::ZERO, 0.0, MarkerUse::Sit, Side::Behind).with_sides(0x40);
        assert_eq!((none.side, none.sides), (Side::Behind, Side::Behind.bit()));
    }

    /// The side a user enters from is kept while it holds the marker, only
    /// for sides the marker allows, and dies with the hold.
    #[test]
    fn the_side_taken_lives_as_long_as_the_hold() {
        let mut set = FurnitureSet::new();
        let marker = Marker::new(Vec3::ZERO, 0.0, MarkerUse::Sleep, Side::Left)
            .with_sides(Side::Left.bit() | Side::Right.bit());
        set.set_cell(
            gid(0x100),
            vec![Furniture {
                reference: gid(1),
                markers: vec![marker],
                bedroll: false,
                perch: false,
                keywords: Vec::new(),
                wait: 0.0,
                list: None,
            }],
        );
        let seat = Seat {
            furniture: gid(1),
            marker: 0,
        };
        let (a, b) = (gid(0x50), gid(0x51));
        assert!(!set.set_side(seat, a, Side::Right), "not held yet");
        assert_eq!(set.side(seat), Some(Side::Left));
        assert!(set.reserve(seat, a));
        assert!(!set.set_side(seat, b, Side::Right), "held by another");
        assert!(!set.set_side(seat, a, Side::Front), "not allowed");
        assert!(set.set_side(seat, a, Side::Right));
        assert_eq!(set.side(seat), Some(Side::Right));
        assert_eq!(set.entry(seat), Some(marker.entry_on(Side::Right)));
        set.release(a);
        assert_eq!(set.side(seat), Some(Side::Left), "forgotten");
        assert_eq!(set.entry(seat), Some(marker.entry));
        // Holding another seat lets go of the first one's side too.
        assert!(set.reserve(seat, a));
        assert!(set.set_side(seat, a, Side::Right));
        set.remove_cell(gid(0x100));
        assert_eq!(set.side(seat), None);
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

    /// The clip the user plays says where the root goes: the carriage
    /// driver's idle holds the pelvis 133.8 above the root, on a bench
    /// whose marker is 132.35 above the cart, so he needs no lift (the
    /// standard seat height put him 98 up, 100 above his bench); the bar
    /// stool's own clip holds 54.7 for a marker at 49.4; a chair clip on a
    /// marker higher than it holds is lifted by the difference.
    #[test]
    fn the_root_goes_where_the_clip_the_user_plays_puts_the_body_on_the_marker() {
        // (name, marker height, kind, pelvis of the clip, root above the floor)
        let cases = [
            ("chair", 34.003, 1, 38.97, 0.033),
            ("bench", 33.84, 1, 38.97, 0.0),
            ("bar stool, its own clip", 49.39, 1, 54.74, 0.0),
            ("bar stool, a chair clip", 49.39, 1, 38.97, 15.42),
            // At scale 1 the marker stands 3.55 above what the clip holds.
            // The cart in the game is scaled, which scales the marker's
            // height and the clip's alike (`held_height * scale`): its
            // driver is lifted by 0 there (`live_real`).
            ("cart driver, his own clip", 132.35, 1, 133.8, 3.55),
            ("bed", 37.093, 2, 53.17, 0.0),
            ("wall alcove, a bed clip", 114.0, 2, 53.17, 76.83),
            ("a clip much higher than the marker", 34.0, 1, 200.0, 0.0),
        ];
        for (name, z, kind, pelvis, want) in cases {
            let mut set = FurnitureSet::new();
            let f = Furniture::place(
                gid(1),
                Vec3::new(0.0, 0.0, 100.0),
                [0.0; 3],
                1.0,
                &[ModelMarker {
                    offset: Vec3::new(0.0, 0.0, z),
                    heading: 0.0,
                    animation_type: kind,
                    entry_bits: 1,
                }],
            );
            let use_ = f.markers[0].kind;
            set.set_cell(gid(0x100), vec![f]);
            let seat = Seat {
                furniture: gid(1),
                marker: 0,
            };
            assert!(set.hold_height(seat, use_.held_height(pelvis)), "{name}");
            let m = set.marker(seat).expect("marker");
            assert!((m.at.z - 100.0 - want).abs() < 0.01, "{name}: {}", m.at.z);
            // The entry stays on the floor.
            assert!((m.entry.z - 100.0).abs() < 1e-3, "{name}");
        }
        // A reading of the cell keeps the height while the user holds the
        // seat, and sets the standard one again for a seat nobody holds.
        let mut set = FurnitureSet::new();
        let driver = |_: ()| {
            Furniture::place(
                gid(1),
                Vec3::ZERO,
                [0.0; 3],
                1.0,
                &[ModelMarker {
                    offset: Vec3::new(0.0, 0.0, 132.35),
                    heading: 0.0,
                    animation_type: 1,
                    entry_bits: 1,
                }],
            )
        };
        let seat = Seat {
            furniture: gid(1),
            marker: 0,
        };
        let z = |set: &FurnitureSet| set.marker(seat).expect("marker").at.z;
        set.set_cell(gid(0x100), vec![driver(())]);
        assert!(set.hold_height(seat, 128.8));
        set.set_cell(gid(0x100), vec![driver(())]);
        assert!((z(&set) - 98.35).abs() < 0.01, "nobody holds it");
        assert!(set.reserve(seat, gid(7)));
        assert!(set.hold_height(seat, 128.8));
        assert!((z(&set) - 3.55).abs() < 0.01);
        set.set_cell(gid(0x100), vec![driver(())]);
        assert!((z(&set) - 3.55).abs() < 0.01, "the user stays on it");
        // When the user lets go the next one starts at the standard
        // height, and so does whoever else looks at the marker.
        set.release(gid(7));
        assert!((z(&set) - 98.35).abs() < 0.01);
        // A bedroll keeps where it was placed.
        let mut roll = Furniture::place(
            gid(3),
            Vec3::ZERO,
            [0.0; 3],
            1.0,
            &[ModelMarker {
                offset: Vec3::new(0.0, 0.0, 9.48),
                heading: 0.0,
                animation_type: 2,
                entry_bits: 1,
            }],
        );
        roll.bedroll = true;
        set.set_cell(gid(0x102), vec![roll]);
        let roll = Seat {
            furniture: gid(3),
            marker: 0,
        };
        // The bedroll clips hold the pelvis 18.6 and 21.1 above the root.
        for pelvis in [18.6, 21.1] {
            assert!(!set.hold_height(roll, MarkerUse::Sleep.held_height(pelvis)));
            let m = set.marker(roll).expect("marker");
            assert!(m.at.z.abs() < 1e-3, "on the ground: {}", m.at.z);
        }
        // Nothing to hold on a marker that is not there, a lean marker,
        // or a height that is no number.
        assert!(!set.hold_height(Seat { marker: 3, ..seat }, 40.0));
        assert!(!set.hold_height(seat, f32::NAN));
        let lean = Furniture::place(
            gid(2),
            Vec3::ZERO,
            [0.0; 3],
            1.0,
            &[ModelMarker {
                offset: Vec3::new(0.0, 0.0, 40.0),
                heading: 0.0,
                animation_type: 4,
                entry_bits: 1,
            }],
        );
        set.set_cell(gid(0x101), vec![lean]);
        let lean = Seat {
            furniture: gid(2),
            marker: 0,
        };
        assert!(!set.hold_height(lean, 0.0));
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
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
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
