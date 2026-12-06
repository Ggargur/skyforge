//! AI packages as the AI runs them, built from `PACK` records, and the
//! choice of the package an actor runs.
//!
//! # Selection
//!
//! An actor's packages are its `PKID` list in order (the NPC's, or its
//! template's with the "use AI packages" flag). The actor runs the first
//! one whose schedule allows the current game time
//! ([`crate::time::schedule_allows`]) and whose conditions pass, run on
//! the actor (CK wiki "Package"; UESP "Skyrim:AI Packages").
//!
//! # Procedure
//!
//! A package instance names a template (`PKCU`); the template's procedure
//! tree says what to do. A tree is mostly a sequence of an optional
//! `Travel` to the location, door handling and the main procedure, so
//! [`ProcedureKind::from_procedures`] takes the last procedure that is
//! not door or dialogue handling as the package's procedure, and the
//! procedures travel to their location first themselves
//! ([`crate::procedure`]). TODO(unverified): branch conditions and the
//! other branches of a tree are not evaluated.
//!
//! # Data inputs
//!
//! The location is the first `Location` value and the target the first
//! `SingleRef`/`TargetSelector` value of the instance (else of the
//! template). TODO(unverified): the template's input names
//! (`PKC2` indexes) are not used to pick them.
//!
//! # Speed
//!
//! TODO(unverified): the `PKDT` preferred speed (0 walk, 1 jog, 2 run,
//! 3 fast walk, per xEdit) applies only when the package flag
//! [`FLAG_PREFERRED_SPEED`] is set, and only while travelling; sandboxing,
//! sleeping and eating walk. Vanilla has 6427 of its 7611 packages at
//! "run" (mostly sandboxing), and its townsfolk walk.

use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_physics::Gait;
use sky_records::package::{InputValue, PackageSchedule, PackageTarget};

use crate::time::{GameTime, schedule_allows};

/// `PKDT` flag: the preferred speed applies (xEdit "Preferred Speed").
pub const FLAG_PREFERRED_SPEED: u32 = 0x2000;

/// What a package makes its actor do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcedureKind {
    /// Wander and idle near the location (also `Wander`).
    Sandbox,
    /// Go to the location and stay (also `Patrol`, `Escort`, `FollowTo`:
    /// their extra behaviour is not done).
    Travel,
    /// Go to the location (the bed) and sleep there.
    Sleep,
    /// Sandbox near food (stub: sandboxing).
    Eat,
    /// Go to the location and stand (`Sit`, `UseIdleMarker`: furniture
    /// is not used yet).
    Sit,
    /// Stand (at the location when it has one): `Wait`, `HoldPosition`,
    /// `Guard`, `KeepAnEyeOn`.
    Wait,
    /// Keep near the target.
    Follow,
    /// A procedure not done yet; the actor stands.
    Other(String),
}

impl ProcedureKind {
    /// The kind of a procedure tree's procedures, in order (see the
    /// module docs).
    pub fn from_procedures<'a>(procs: impl IntoIterator<Item = &'a str>) -> ProcedureKind {
        const AUX: [&str; 5] = ["UnlockDoors", "LockDoors", "Say", "ForceGreet", "Shout"];
        let procs: Vec<&str> = procs.into_iter().collect();
        let main = procs
            .iter()
            .rev()
            .find(|p| !AUX.iter().any(|a| a.eq_ignore_ascii_case(p)))
            .or(procs.last());
        let Some(main) = main else {
            return ProcedureKind::Other(String::new());
        };
        match main.to_ascii_lowercase().as_str() {
            "sandbox" | "wander" => ProcedureKind::Sandbox,
            "travel" | "patrol" | "escort" | "followto" => ProcedureKind::Travel,
            "sleep" => ProcedureKind::Sleep,
            "eat" => ProcedureKind::Eat,
            "sit" | "useidlemarker" => ProcedureKind::Sit,
            "wait" | "holdposition" | "guard" | "keepaneyeon" => ProcedureKind::Wait,
            "follow" => ProcedureKind::Follow,
            _ => ProcedureKind::Other((*main).to_owned()),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            ProcedureKind::Sandbox => "Sandbox",
            ProcedureKind::Travel => "Travel",
            ProcedureKind::Sleep => "Sleep",
            ProcedureKind::Eat => "Eat",
            ProcedureKind::Sit => "Sit",
            ProcedureKind::Wait => "Wait",
            ProcedureKind::Follow => "Follow",
            ProcedureKind::Other(s) => s,
        }
    }
}

/// Where a package happens (`PLDT`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Location {
    /// Near a reference.
    NearReference(GlobalFormId),
    /// In a cell: TODO(unverified) taken as near the actor's editor
    /// location when that is in the cell, else where the actor is.
    InCell(GlobalFormId),
    /// Near the actor's editor location.
    NearEditorLocation,
    /// Near where the actor is when the package starts (also "near
    /// current location" and "near self").
    NearSelf,
    /// Near the actor's linked reference (with this keyword).
    NearLinkedReference(Option<GlobalFormId>),
    /// A kind not done yet (aliases, object types...): near the editor
    /// location.
    Other(i32),
}

/// A package location with its radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackageLocation {
    pub place: Location,
    pub radius: f32,
}

/// Who a package is about (`PTDA`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    Reference(GlobalFormId),
    LinkedReference(Option<GlobalFormId>),
    SelfRef,
    /// A kind not done yet.
    Other(i32),
}

/// One package, ready to run.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub id: GlobalFormId,
    pub edid: String,
    pub procedure: ProcedureKind,
    pub schedule: PackageSchedule,
    pub conditions: Vec<Cond>,
    pub location: Option<PackageLocation>,
    pub target: Option<Target>,
    /// Travelling speed (see the module docs).
    pub gait: Gait,
}

impl Package {
    /// The location of a `PLDT` value; `resolve` makes a global id of a
    /// raw FormID of the package's plugin.
    pub fn location_of(
        l: &sky_records::package::PackageLocation,
        resolve: &impl Fn(u32) -> Option<GlobalFormId>,
    ) -> PackageLocation {
        let place = match l.kind {
            0 => resolve(l.target).map_or(Location::Other(0), Location::NearReference),
            1 => resolve(l.target).map_or(Location::Other(1), Location::InCell),
            2 | 12 => Location::NearSelf,
            3 => Location::NearEditorLocation,
            6 => Location::NearLinkedReference(resolve(l.target)),
            k => Location::Other(k),
        };
        PackageLocation {
            place,
            radius: l.radius.max(0) as f32,
        }
    }

    /// The target of a `PTDA` value.
    pub fn target_of(t: &PackageTarget, resolve: &impl Fn(u32) -> Option<GlobalFormId>) -> Target {
        match t.kind {
            0 => resolve(t.target).map_or(Target::Other(0), Target::Reference),
            3 => Target::LinkedReference(resolve(t.target)),
            6 => Target::SelfRef,
            k => Target::Other(k),
        }
    }

    /// The first location and target among data input values.
    pub fn inputs_of<'v>(
        values: impl IntoIterator<Item = &'v InputValue<'v>>,
        resolve: &impl Fn(u32) -> Option<GlobalFormId>,
    ) -> (Option<PackageLocation>, Option<Target>) {
        let (mut location, mut target) = (None, None);
        for v in values {
            match v {
                InputValue::Location(l) if location.is_none() => {
                    location = Some(Package::location_of(l, resolve));
                }
                InputValue::Target(t) if target.is_none() => {
                    target = Some(Package::target_of(t, resolve));
                }
                _ => {}
            }
        }
        (location, target)
    }

    /// The gait for travelling (see the module docs).
    pub fn gait_of(flags: u32, preferred_speed: u8) -> Gait {
        if flags & FLAG_PREFERRED_SPEED == 0 {
            return Gait::Walk;
        }
        match preferred_speed {
            1 | 2 => Gait::Run,
            _ => Gait::Walk,
        }
    }

    /// Whether the schedule allows the package at `t`.
    pub fn scheduled(&self, t: &GameTime) -> bool {
        schedule_allows(&self.schedule, t)
    }
}

/// The package to run: the first whose schedule allows `t` and whose
/// conditions `pass` (see the module docs). Conditions are only asked
/// for packages whose schedule allows them.
pub fn select(
    packages: &[Package],
    t: &GameTime,
    mut pass: impl FnMut(&Package) -> bool,
) -> Option<usize> {
    packages
        .iter()
        .position(|p| p.scheduled(t) && (p.conditions.is_empty() || pass(p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gid(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    fn pkg(id: u32, hour: i8, duration: i32, procedure: ProcedureKind) -> Package {
        Package {
            id: gid(id),
            edid: format!("P{id}"),
            procedure,
            schedule: PackageSchedule {
                month: -1,
                day_of_week: -1,
                date: 0,
                hour,
                minute: -1,
                unused: [0; 3],
                duration,
            },
            conditions: Vec::new(),
            location: None,
            target: None,
            gait: Gait::Walk,
        }
    }

    fn cond() -> Cond {
        Cond {
            function: 72,
            operator: None,
            or: false,
            swap_subject_target: false,
            against: sky_conditions::Against::Float(1.0),
            params: [sky_conditions::Param::None, sky_conditions::Param::None],
            run_on: sky_records::condition::RunOn::Subject,
            reference: None,
            param3: 0,
            link_keyword: None,
        }
    }

    /// A day in the life: sleep 22x8, work 8x12, sandbox the rest.
    fn schedule() -> Vec<Package> {
        vec![
            pkg(1, 22, 8 * 60, ProcedureKind::Sleep),
            pkg(2, 8, 12 * 60, ProcedureKind::Sandbox),
            pkg(3, -1, 0, ProcedureKind::Wait),
        ]
    }

    #[test]
    fn the_first_scheduled_package_runs_over_a_day() {
        let p = schedule();
        let mut seen = Vec::new();
        for h in 0..24 {
            let t = GameTime::from_days_since_start(f64::from(h) / 24.0 + 1e-6);
            let i = select(&p, &t, |_| true).expect("a package");
            seen.push((h, p[i].id.local_id()));
        }
        for (h, id) in seen {
            let want = match h {
                22 | 23 | 0..=5 => 1,
                8..=19 => 2,
                _ => 3,
            };
            assert_eq!(id, want, "hour {h}");
        }
    }

    #[test]
    fn failing_conditions_fall_through_and_are_asked_only_when_scheduled() {
        let mut p = schedule();
        p[1].conditions.push(cond());
        p[0].conditions.push(cond());
        let noon = GameTime::from_days_since_start(0.5);
        let mut asked = Vec::new();
        let i = select(&p, &noon, |pk| {
            asked.push(pk.id.local_id());
            false
        });
        assert_eq!(i, Some(2), "falls through to the fallback");
        assert_eq!(asked, vec![2], "the sleep package is not scheduled at noon");
        assert_eq!(select(&p[..2], &noon, |_| false), None);
    }

    #[test]
    fn procedure_is_the_main_one_of_the_tree() {
        use ProcedureKind as K;
        assert_eq!(
            K::from_procedures(["Travel", "UnlockDoors", "Sandbox"]),
            K::Sandbox
        );
        assert_eq!(
            K::from_procedures(["Travel", "LockDoors", "Sleep", "UnlockDoors"]),
            K::Sleep
        );
        assert_eq!(K::from_procedures(["Travel"]), K::Travel);
        assert_eq!(K::from_procedures(["HoldPosition"]), K::Wait);
        assert_eq!(
            K::from_procedures(["UnlockDoors"]),
            K::Other("UnlockDoors".into())
        );
        assert_eq!(K::from_procedures(["Flee"]), K::Other("Flee".into()));
        assert_eq!(K::from_procedures([]), K::Other(String::new()));
    }

    #[test]
    fn locations_targets_and_speed() {
        use sky_records::package::PackageLocation as Pldt;
        let resolve = |raw: u32| (raw != 0).then(|| gid(raw));
        let near = Package::location_of(
            &Pldt {
                kind: 0,
                target: 0x2BE15,
                radius: 100,
            },
            &resolve,
        );
        assert_eq!(near.place, Location::NearReference(gid(0x2BE15)));
        assert_eq!(near.radius, 100.0);
        let editor = Package::location_of(
            &Pldt {
                kind: 3,
                target: 0,
                radius: -5,
            },
            &resolve,
        );
        assert_eq!(
            (editor.place, editor.radius),
            (Location::NearEditorLocation, 0.0)
        );
        let values = [
            InputValue::Bool(true),
            InputValue::Target(PackageTarget {
                kind: 6,
                target: 0,
                count: 0,
            }),
            InputValue::Location(Pldt {
                kind: 12,
                target: 0,
                radius: 300,
            }),
            InputValue::Location(Pldt {
                kind: 0,
                target: 9,
                radius: 1,
            }),
        ];
        let (l, t) = Package::inputs_of(values.iter(), &resolve);
        assert_eq!(l.map(|l| l.place), Some(Location::NearSelf));
        assert_eq!(t, Some(Target::SelfRef));
        assert_eq!(Package::gait_of(0, 2), Gait::Walk);
        assert_eq!(Package::gait_of(FLAG_PREFERRED_SPEED, 2), Gait::Run);
        assert_eq!(Package::gait_of(FLAG_PREFERRED_SPEED, 0), Gait::Walk);
    }
}
