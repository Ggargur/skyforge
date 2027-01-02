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
//! not door or dialogue handling as the package's procedure (a `Wait`
//! beside another procedure of a `Simultaneous` branch only times it:
//! [`timers`], [`main_procedure`]), and the
//! procedures travel to their location first themselves
//! ([`crate::procedure`]). That is what a tree with no branch conditions
//! runs. One with them picks its branch as it starts ([`Package::resolve`])
//! and is asked again while it runs ([`Package::resolve_again`]). A branch
//! whose conditions name what is not modelled (event data, an unfilled
//! package data input) does not run ([`UNEVALUABLE_PASS`]).
//! TODO(unverified): a `Sequence` is not run step by step.
//!
//! # Data inputs
//!
//! Each value of a package (and of its templates) fills a data input by
//! index (`UNAM`); the instance's values override the template's. The
//! main procedure's branch lists the inputs it reads (`PKC2`): the
//! location is the first `Location` among them and the target the first
//! `SingleRef`/`TargetSelector` (index 255 is "no input"); a procedure
//! whose target is its place ([`target_is_place`]: a `Patrol`'s
//! `PathStart`, a `Sit`'s furniture) and that reads no location goes to
//! the target ([`Package::location_at`]). A branch that lists no input it can
//! find falls back to the first `Location` and target values of the
//! instance (else of the template). TODO(unverified): the other procedures
//! of a `Simultaneous` branch (`Guard` beside a `Patrol`) are not run.
//!
//! # Speed
//!
//! TODO(unverified): the `PKDT` preferred speed (0 walk, 1 jog, 2 run,
//! 3 fast walk, per xEdit) applies only when the package flag
//! [`FLAG_PREFERRED_SPEED`] is set, and only on the way somewhere (a
//! travel, a patrol, an escort); sandboxing,
//! sleeping and eating walk. Vanilla has 6427 of its 7611 packages at
//! "run" (mostly sandboxing), and its townsfolk walk.

use std::sync::Arc;

use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_physics::Gait;
use sky_records::package::{InputValue, PackageSchedule, PackageTarget};

use crate::procedure::Allow;
use crate::time::{GameTime, schedule_allows};

/// `PKDT` flag: the preferred speed applies (xEdit "Preferred Speed").
pub const FLAG_PREFERRED_SPEED: u32 = 0x2000;
/// "Ignore Combat" (xEdit's `wbPackageFlags`, bit 20).
pub const FLAG_IGNORE_COMBAT: u32 = 0x0010_0000;
/// "Weapon Drawn" (bit 23; CommonLibSSE-NG `TESPackage.h`, b93280e8).
pub const FLAG_WEAPON_DRAWN: u32 = 0x0080_0000;

/// What a package makes its actor do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcedureKind {
    /// Wander and idle near the location, using furniture and idle
    /// markers (also `Wander`).
    Sandbox,
    /// Go to the location and stay (also `FollowTo`).
    Travel,
    /// Go to a bed at the location and sleep there.
    Sleep,
    /// Sit near the location (the eat template's `Sit`), else sandbox.
    Eat,
    /// Sit on the furniture the package names (else one near the
    /// location).
    Sit,
    /// Use the idle marker the package names (else one near the
    /// location).
    UseIdleMarker,
    /// Walk the linked-reference chain from the patrol start.
    Patrol,
    /// Walk to the location, waiting for the target.
    Escort,
    /// Run from the target (or to the location).
    Flee,
    /// Go to the target and face it.
    UseItemAt,
    /// Walk up to the target and face it.
    Dialogue,
    /// Stand (at the location when it has one): `Wait`, `HoldPosition`,
    /// `Guard`, `KeepAnEyeOn`.
    Wait,
    /// Keep near the target.
    Follow,
    /// Walk up to the target and activate it (CK wiki "Activate
    /// (Procedure)").
    Activate,
    /// A procedure not done yet; the actor stands.
    Other(String),
}

impl ProcedureKind {
    /// The kind of a procedure tree's procedures, in order (see the
    /// module docs).
    pub fn from_procedures<'a>(procs: impl IntoIterator<Item = &'a str>) -> ProcedureKind {
        let procs: Vec<&str> = procs.into_iter().collect();
        match main_procedure(&procs, &[]).and_then(|i| procs.get(i)) {
            Some(main) => ProcedureKind::named(main),
            None => ProcedureKind::Other(String::new()),
        }
    }

    /// The kind of one procedure.
    pub fn named(main: &str) -> ProcedureKind {
        match main.to_ascii_lowercase().as_str() {
            "sandbox" | "wander" => ProcedureKind::Sandbox,
            "travel" | "followto" => ProcedureKind::Travel,
            "patrol" => ProcedureKind::Patrol,
            "escort" => ProcedureKind::Escort,
            "flee" => ProcedureKind::Flee,
            "useitemat" => ProcedureKind::UseItemAt,
            "dialogue" => ProcedureKind::Dialogue,
            "sleep" => ProcedureKind::Sleep,
            "eat" => ProcedureKind::Eat,
            "sit" => ProcedureKind::Sit,
            "useidlemarker" => ProcedureKind::UseIdleMarker,
            "wait" | "holdposition" | "guard" | "keepaneyeon" => ProcedureKind::Wait,
            "follow" => ProcedureKind::Follow,
            "activate" => ProcedureKind::Activate,
            _ => ProcedureKind::Other(main.to_owned()),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            ProcedureKind::Sandbox => "Sandbox",
            ProcedureKind::Travel => "Travel",
            ProcedureKind::Sleep => "Sleep",
            ProcedureKind::Eat => "Eat",
            ProcedureKind::Sit => "Sit",
            ProcedureKind::UseIdleMarker => "UseIdleMarker",
            ProcedureKind::Patrol => "Patrol",
            ProcedureKind::Escort => "Escort",
            ProcedureKind::Flee => "Flee",
            ProcedureKind::UseItemAt => "UseItemAt",
            ProcedureKind::Dialogue => "Dialogue",
            ProcedureKind::Wait => "Wait",
            ProcedureKind::Follow => "Follow",
            ProcedureKind::Activate => "Activate",
            ProcedureKind::Other(s) => s,
        }
    }
}

/// Procedures that handle doors or dialogue around the one that says
/// what the package does.
const AUXILIARY: [&str; 5] = ["UnlockDoors", "LockDoors", "Say", "ForceGreet", "Shout"];

fn is_auxiliary(p: &str) -> bool {
    AUXILIARY.iter().any(|a| a.eq_ignore_ascii_case(p))
}

/// Which of a tree's procedures (in order) says what the package does:
/// the last one that is neither door or dialogue handling nor a timer
/// (`timers[i]`, see [`timers`]; missing entries are not timers), else
/// the last that is not door or dialogue handling, else the last. None
/// for an empty tree. See the module docs.
pub fn main_procedure(procs: &[&str], timers: &[bool]) -> Option<usize> {
    let timer = |i: usize| timers.get(i).copied().unwrap_or(false);
    (0..procs.len())
        .rev()
        .find(|&i| !is_auxiliary(procs[i]) && !timer(i))
        .or_else(|| procs.iter().rposition(|p| !is_auxiliary(p)))
        .or(procs.len().checked_sub(1))
}

/// One branch of a template's procedure tree, in record order (depth
/// first): `ANAM` with its `PRCB` child count, or a procedure (`PNAM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeBranch<'a> {
    Composite { kind: &'a str, children: u32 },
    Procedure(&'a str),
}

/// For each procedure of `tree`, in order, whether it only times another:
/// a `Wait` whose parent is a `Simultaneous` branch with another child
/// procedure that is neither a `Wait` nor door or dialogue handling (the
/// sit template's `Simultaneous[Sit, Wait]`). A `Wait` that is a step of
/// a `Sequence` is not a timer, unless a `Hover` is a step of it too: a
/// dragon waits there in the air (Alduin's repeated shout from hover, the
/// only vanilla tree this is about).
pub fn timers(tree: &[TreeBranch<'_>]) -> Vec<bool> {
    // (branch, children left) of the open composites.
    let mut open: Vec<(usize, u32)> = Vec::new();
    let mut parent: Vec<Option<usize>> = Vec::with_capacity(tree.len());
    for (i, b) in tree.iter().enumerate() {
        while open.last().is_some_and(|o| o.1 == 0) {
            open.pop();
        }
        let p = open.last_mut().map(|o| {
            o.1 -= 1;
            o.0
        });
        parent.push(p);
        if let TreeBranch::Composite { children, .. } = *b
            && children > 0
        {
            open.push((i, children));
        }
    }
    let procs: Vec<(usize, &str)> = tree
        .iter()
        .enumerate()
        .filter_map(|(i, b)| match *b {
            TreeBranch::Procedure(name) => Some((i, name)),
            TreeBranch::Composite { .. } => None,
        })
        .collect();
    let simultaneous = |p: Option<usize>| {
        p.and_then(|p| tree.get(p)).is_some_and(|b| {
            matches!(b, TreeBranch::Composite { kind, .. } if kind.eq_ignore_ascii_case("Simultaneous"))
        })
    };
    procs
        .iter()
        .map(|&(i, name)| {
            let beside = |fits: &dyn Fn(&str) -> bool| {
                procs
                    .iter()
                    .any(|&(j, other)| j != i && parent[j] == parent[i] && fits(other))
            };
            name.eq_ignore_ascii_case("Wait")
                && (beside(&|o| o.eq_ignore_ascii_case("Hover"))
                    || simultaneous(parent[i])
                        && beside(&|o| !o.eq_ignore_ascii_case("Wait") && !is_auxiliary(o)))
        })
        .collect()
}

/// Procedures whose reference input is where they happen (a `Patrol`'s
/// `PathStart`, the furniture of a `Sit` or `Sleep`): with no location
/// input, the actor goes to the target. Others (`Follow`, `Escort`,
/// `Activate`, `UseWeapon`...) only act on their target.
/// TODO(unverified): the list.
pub fn target_is_place(procedure: &str) -> bool {
    ["Patrol", "Sit", "Sleep", "UseIdleMarker"]
        .iter()
        .any(|p| p.eq_ignore_ascii_case(procedure))
}

/// Where a package happens (`PLDT`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Location {
    /// Near a reference.
    NearReference(GlobalFormId),
    /// In a cell: the point the host gives ([`AiHost::way_into`]: the
    /// load door toward it when it is in another space); else
    /// TODO(unverified) near the actor's editor location when that is in
    /// the cell, else where the actor is.
    ///
    /// [`AiHost::way_into`]: crate::AiHost::way_into
    InCell(GlobalFormId),
    /// Near what a reference alias of the package's quest holds (`PLDT`
    /// type 8); the host binds it ([`Package::bind_aliases`]).
    Alias(i32),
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
    /// What a reference alias of the package's quest holds (`PTDA` type
    /// 4); the host binds it ([`Package::bind_aliases`]).
    Alias(i32),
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
    /// What the main procedure's inputs allow (sandbox furniture, idle
    /// markers and sleeping; patrol repeat).
    pub allow: Allow,
    /// The procedure tree when a branch has conditions: the procedure,
    /// location and target are then chosen when the package starts
    /// ([`Package::resolve`]) and asked again while it runs
    /// ([`Package::resolve_again`]).
    pub tree: Option<Arc<ProcTree>>,
    /// The "Ignore Combat" flag (CK wiki "Package Flags"): whoever runs it
    /// neither fights nor flees, though it still counts as in combat.
    /// A procedure's override of the flags (`PFOR`) is not read.
    pub ignore_combat: bool,
    /// The actor has its weapon out while it runs the package (CK wiki
    /// "Package Flags").
    pub weapon_drawn: bool,
    /// The combat style its runner fights by while the package is its
    /// own, in place of the actor's (`CNAM`; CK wiki "Package (Form)",
    /// "Combat Style").
    pub combat_style: Option<GlobalFormId>,
    /// It comes from a default package list, under the actor's own: far
    /// from the player, where there is no collision to stop it, the actor
    /// does not walk for it.
    pub default_list: bool,
    /// What its `ForceGreet` asks ([`crate::greet`]).
    pub greet: Option<Arc<crate::greet::Greet>>,
    /// What its `Shout` asks ([`crate::act`]).
    pub act: Option<crate::act::Act>,
}

/// The procedure a package runs with what it reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub procedure: ProcedureKind,
    pub location: Option<PackageLocation>,
    pub target: Option<Target>,
    pub allow: Allow,
}

/// A composite branch of a procedure tree (CK wiki "Procedure Tree").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Composite {
    /// Children run in order.
    Sequence,
    /// The first child whose conditions pass runs.
    Stacked,
    /// Children run together.
    Simultaneous,
    /// One child at random runs.
    Random,
}

impl Composite {
    pub fn named(kind: &str) -> Composite {
        match kind.to_ascii_lowercase().as_str() {
            "stacked" | "stack" => Composite::Stacked,
            "simultaneous" => Composite::Simultaneous,
            "random" => Composite::Random,
            _ => Composite::Sequence,
        }
    }
}

/// One node of a [`ProcTree`].
#[derive(Debug, Clone, PartialEq)]
pub enum TreeNode {
    Composite {
        kind: Composite,
        conditions: Vec<Cond>,
        children: Vec<usize>,
    },
    /// The procedure of [`ProcTree::choices`] at this index.
    Procedure {
        conditions: Vec<Cond>,
        choice: usize,
    },
}

/// A template's procedure tree with its branch conditions (node 0 is the
/// root), and the procedure each leaf runs.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcTree {
    pub nodes: Vec<TreeNode>,
    pub choices: Vec<Choice>,
    /// Per choice: 2 for a procedure that says what the package does, 1
    /// for a timer, 0 for door or dialogue handling (see
    /// [`main_procedure`]).
    rank: Vec<u8>,
}

/// Whether the tree can evaluate a branch condition: not one run on
/// event data (not modelled), nor one run on or naming a package data
/// input the loader did not put anything in the place of.
pub fn evaluable(c: &Cond) -> bool {
    use sky_records::condition::RunOn;
    !matches!(c.run_on, RunOn::PackageData | RunOn::EventData)
        && !c
            .params
            .iter()
            .any(|p| matches!(p, sky_conditions::Param::Packdata(_)))
}

impl ProcTree {
    /// The tree of `branches` (record order, depth first, each with its
    /// conditions); its procedures, in order, run `choices`. None when
    /// the counts do not match or the branches are not one tree.
    pub fn build(
        branches: &[(TreeBranch<'_>, Vec<Cond>)],
        choices: Vec<Choice>,
    ) -> Option<ProcTree> {
        let tree: Vec<TreeBranch<'_>> = branches.iter().map(|b| b.0).collect();
        let timer = timers(&tree);
        let mut nodes = Vec::with_capacity(branches.len());
        let mut names = Vec::new();
        // (node, children left) of the open composites.
        let mut open: Vec<(usize, u32)> = Vec::new();
        for (i, (b, conditions)) in branches.iter().enumerate() {
            while open.last().is_some_and(|o| o.1 == 0) {
                open.pop();
            }
            if let Some(o) = open.last_mut() {
                o.1 -= 1;
                if let Some(TreeNode::Composite { children, .. }) = nodes.get_mut(o.0) {
                    children.push(i);
                }
            } else if i > 0 {
                // A second root: not a tree.
                return None;
            }
            match *b {
                TreeBranch::Composite { kind, children } => {
                    nodes.push(TreeNode::Composite {
                        kind: Composite::named(kind),
                        conditions: conditions.clone(),
                        children: Vec::new(),
                    });
                    if children > 0 {
                        open.push((i, children));
                    }
                }
                TreeBranch::Procedure(name) => {
                    nodes.push(TreeNode::Procedure {
                        conditions: conditions.clone(),
                        choice: names.len(),
                    });
                    names.push(name);
                }
            }
        }
        if names.len() != choices.len() || nodes.is_empty() {
            return None;
        }
        let rank = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                if is_auxiliary(n) {
                    0
                } else if timer.get(i).copied().unwrap_or(false) {
                    1
                } else {
                    2
                }
            })
            .collect();
        Some(ProcTree {
            nodes,
            choices,
            rank,
        })
    }

    /// Whether any branch has conditions it can evaluate.
    pub fn has_conditions(&self) -> bool {
        self.nodes.iter().any(|n| match n {
            TreeNode::Composite { conditions, .. } | TreeNode::Procedure { conditions, .. } => {
                conditions.iter().any(evaluable)
            }
        })
    }

    /// The procedure the tree runs (see the module docs). None when
    /// nothing runs.
    pub fn choose(&self, pass: &mut dyn FnMut(&[Cond]) -> bool, seed: u32) -> Option<&Choice> {
        let i = self.run(0, pass, seed, None, 0)?;
        self.choices.get(i)
    }

    /// [`ProcTree::choose`] while `running` runs: a `Random` branch stays
    /// with it while it is one that can run.
    fn choose_again(
        &self,
        pass: &mut dyn FnMut(&[Cond]) -> bool,
        seed: u32,
        running: &Choice,
    ) -> Option<&Choice> {
        let i = self.run(0, pass, seed, Some(running), 0)?;
        self.choices.get(i)
    }

    fn run(
        &self,
        node: usize,
        pass: &mut dyn FnMut(&[Cond]) -> bool,
        seed: u32,
        keep: Option<&Choice>,
        depth: usize,
    ) -> Option<usize> {
        if depth > 32 {
            return None;
        }
        let ok = |conds: &[Cond], pass: &mut dyn FnMut(&[Cond]) -> bool| {
            if conds.iter().all(evaluable) {
                return conds.is_empty() || pass(conds);
            }
            // OR binds tighter than AND (a term flagged OR joins the
            // next): each OR group passes on any term that can be
            // evaluated and passes; a group of none of those, as
            // [`UNEVALUABLE_PASS`] says.
            let mut start = 0;
            while start < conds.len() {
                let end = conds[start..]
                    .iter()
                    .position(|c| !c.or)
                    .map_or(conds.len(), |k| start + k + 1);
                let group = &conds[start..end];
                let mut known = group.iter().filter(|c| evaluable(c)).peekable();
                let passed = if known.peek().is_none() {
                    UNEVALUABLE_PASS
                } else {
                    known.any(|c| {
                        pass(&[Cond {
                            or: false,
                            ..c.clone()
                        }])
                    }) || (UNEVALUABLE_PASS && group.iter().any(|c| !evaluable(c)))
                };
                if !passed {
                    return false;
                }
                start = end;
            }
            true
        };
        match self.nodes.get(node)? {
            TreeNode::Procedure { conditions, choice } => ok(conditions, pass).then_some(*choice),
            TreeNode::Composite {
                kind,
                conditions,
                children,
            } => {
                if !ok(conditions, pass) {
                    return None;
                }
                match kind {
                    Composite::Stacked => children
                        .iter()
                        .find_map(|&c| self.run(c, pass, seed, keep, depth + 1)),
                    Composite::Random => {
                        let ran: Vec<usize> = children
                            .iter()
                            .filter_map(|&c| self.run(c, pass, seed, keep, depth + 1))
                            .collect();
                        ran.iter()
                            .copied()
                            .find(|&i| keep.is_some() && self.choices.get(i) == keep)
                            .or_else(|| ran.get(seed as usize % ran.len().max(1)).copied())
                    }
                    Composite::Sequence | Composite::Simultaneous => children
                        .iter()
                        .filter_map(|&c| self.run(c, pass, seed, keep, depth + 1))
                        .enumerate()
                        .max_by_key(|&(k, i)| (self.rank.get(i).copied().unwrap_or(0), k))
                        .map(|(_, i)| i),
                }
            }
        }
    }
}

/// Whether a branch whose conditions include ones the tree cannot
/// evaluate ([`evaluable`]) runs (when the rest pass).
pub const UNEVALUABLE_PASS: bool = false;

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
            8 => Location::Alias(l.target as i32),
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
            4 => Target::Alias(t.target as i32),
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

    /// A location at a target, for a procedure whose place is a
    /// reference input (a `Patrol`'s `PathStart`); None for target kinds
    /// not done.
    pub fn location_at(t: Target) -> Option<PackageLocation> {
        let place = match t {
            Target::Reference(r) => Location::NearReference(r),
            Target::LinkedReference(k) => Location::NearLinkedReference(k),
            Target::SelfRef => Location::NearSelf,
            Target::Alias(a) => Location::Alias(a),
            Target::Other(_) => return None,
        };
        Some(PackageLocation { place, radius: 0.0 })
    }

    /// The aliases its locations and targets name, each once: what
    /// [`Package::bind_aliases`] asks for. Empty after all are bound.
    pub fn aliases(&self) -> Vec<i32> {
        let choices = self.tree.iter().flat_map(|t| &t.choices);
        let all = std::iter::once((self.location, self.target))
            .chain(choices.map(|c| (c.location, c.target)));
        let mut out: Vec<i32> = all
            .flat_map(|(l, t)| {
                let place = match l.map(|l| l.place) {
                    Some(Location::Alias(a)) => Some(a),
                    _ => None,
                };
                let target = match t {
                    Some(Target::Alias(a)) => Some(a),
                    _ => None,
                };
                place.into_iter().chain(target)
            })
            .chain(self.greet.iter().flat_map(|g| g.aliases()))
            .chain(self.act.and_then(|a| a.alias()))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Puts the references `filled` gives in the places of the alias
    /// locations and targets; an empty alias stays as it is.
    pub fn bind_aliases(&mut self, filled: &dyn Fn(i32) -> Option<GlobalFormId>) {
        let bind = |location: &mut Option<PackageLocation>, target: &mut Option<Target>| {
            if let Some(l) = location
                && let Location::Alias(a) = l.place
                && let Some(r) = filled(a)
            {
                l.place = Location::NearReference(r);
            }
            if let Some(Target::Alias(a)) = *target
                && let Some(r) = filled(a)
            {
                *target = Some(Target::Reference(r));
            }
        };
        bind(&mut self.location, &mut self.target);
        if let Some(greet) = &mut self.greet {
            Arc::make_mut(greet).bind_aliases(filled);
        }
        if let Some(act) = &mut self.act {
            act.bind_alias(filled);
        }
        if let Some(tree) = &mut self.tree {
            for c in &mut Arc::make_mut(tree).choices {
                bind(&mut c.location, &mut c.target);
            }
        }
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

    /// The procedure, location, target and allowances the package runs
    /// with: chosen by its tree's branch conditions (`pass`) when it has
    /// some, else the main procedure's. `seed` picks among a `Random`
    /// branch's children.
    pub fn resolve(&self, pass: &mut dyn FnMut(&[Cond]) -> bool, seed: u32) -> Choice {
        if let Some(c) = self
            .tree
            .as_deref()
            .filter(|t| t.has_conditions())
            .and_then(|t| t.choose(pass, seed))
        {
            return c.clone();
        }
        Choice {
            procedure: self.procedure.clone(),
            location: self.location,
            target: self.target,
            allow: self.allow,
        }
    }

    /// The choice the package changes to while it runs `running`, asked
    /// again: None when it stays, which it also does when no branch can
    /// run.
    pub fn resolve_again(
        &self,
        pass: &mut dyn FnMut(&[Cond]) -> bool,
        seed: u32,
        running: &Choice,
    ) -> Option<Choice> {
        let tree = self.tree.as_deref().filter(|t| t.has_conditions())?;
        tree.choose_again(pass, seed, running)
            .filter(|&c| c != running)
            .cloned()
    }

    /// Which of its tree's procedures `choice` is, for a save
    /// ([`Package::saved_choice`]); None without a tree.
    pub fn branch_of(&self, choice: &Choice) -> Option<u32> {
        let choices = &self.tree.as_deref()?.choices;
        let i = choices.iter().position(|c| c == choice)?;
        u32::try_from(i).ok()
    }

    /// The choice that ran when a save was made: its `branch`'th, when
    /// that still runs a `kind`; else the main procedure's when it is one;
    /// else the first of the tree's. None without a tree, or with no such
    /// procedure in it.
    pub fn saved_choice(&self, branch: Option<u32>, kind: &ProcedureKind) -> Option<Choice> {
        let tree = self.tree.as_deref().filter(|t| t.has_conditions())?;
        let named = branch.and_then(|i| tree.choices.get(usize::try_from(i).ok()?));
        if let Some(c) = named.filter(|c| c.procedure == *kind) {
            return Some(c.clone());
        }
        if self.procedure == *kind {
            return Some(Choice {
                procedure: self.procedure.clone(),
                location: self.location,
                target: self.target,
                allow: self.allow,
            });
        }
        tree.choices.iter().find(|c| c.procedure == *kind).cloned()
    }

    /// Whether the package guides `who`: a procedure of it escorts them.
    pub fn leads(&self, who: GlobalFormId) -> bool {
        let guides = |p: &ProcedureKind, t: Option<Target>| {
            *p == ProcedureKind::Escort && t == Some(Target::Reference(who))
        };
        let tree = self.tree.iter().flat_map(|t| &t.choices);
        guides(&self.procedure, self.target)
            || tree.into_iter().any(|c| guides(&c.procedure, c.target))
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
            allow: Allow::default(),
            tree: None,
            ignore_combat: false,
            weapon_drawn: false,
            combat_style: None,
            default_list: false,
            greet: None,
            act: None,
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
    fn a_wait_times_only_beside_another_procedure_of_a_simultaneous() {
        use TreeBranch::{Composite, Procedure};
        let seq = |children| Composite {
            kind: "Sequence",
            children,
        };
        let sim = |children| Composite {
            kind: "Simultaneous",
            children,
        };
        // The sit template: Sequence[Sit, Simultaneous[Sit, Wait]].
        let sit = [
            seq(2),
            Procedure("Sit"),
            sim(2),
            Procedure("Sit"),
            Procedure("Wait"),
        ];
        let hover = [
            TreeBranch::Composite {
                kind: "Sequence",
                children: 3,
            },
            TreeBranch::Procedure("Hover"),
            TreeBranch::Procedure("Shout"),
            TreeBranch::Procedure("Wait"),
        ];
        let t = timers(&hover);
        let names = ["Hover", "Shout", "Wait"];
        assert_eq!(main_procedure(&names, &t), Some(0));
        let t = timers(&sit);
        assert_eq!(t, [false, false, true]);
        assert_eq!(main_procedure(&["Sit", "Sit", "Wait"], &t), Some(1));
        // A Wait that is a step of a Sequence (CarryAndKeepItem).
        let carry = [seq(2), Procedure("Activate"), Procedure("Wait")];
        let t = timers(&carry);
        assert_eq!(t, [false, false]);
        assert_eq!(main_procedure(&["Activate", "Wait"], &t), Some(1));
        // Alone in a Simultaneous, or beside door handling: not a timer.
        let t = timers(&[sim(2), Procedure("UnlockDoors"), Procedure("Wait")]);
        assert_eq!(t, [false, false]);
        // Siblings are direct children only: the Sit below is a niece.
        let nested = [sim(2), Procedure("Wait"), seq(1), Procedure("Sit")];
        assert_eq!(timers(&nested), [false, false]);
        // A Simultaneous after a finished one: counts restart.
        let two = [
            seq(2),
            sim(2),
            Procedure("Travel"),
            Procedure("Wait"),
            Procedure("Wait"),
        ];
        assert_eq!(timers(&two), [false, true, false]);
    }

    /// Branch conditions: a term on package data is not evaluated, but
    /// the terms OR'd with it are; AND'd with it, the branch does not run.
    #[test]
    fn a_branch_runs_on_the_other_terms_of_an_or() {
        use TreeBranch::{Composite, Procedure};
        let choice = |k| Choice {
            procedure: k,
            location: None,
            target: None,
            allow: Allow::default(),
        };
        let data = Cond {
            run_on: sky_records::condition::RunOn::PackageData,
            ..cond()
        };
        let or = Cond { or: true, ..cond() };
        let tree = |conds: Vec<Cond>| {
            ProcTree::build(
                &[
                    (
                        Composite {
                            kind: "Stacked",
                            children: 2,
                        },
                        Vec::new(),
                    ),
                    (Procedure("Sit"), conds),
                    (Procedure("Sandbox"), Vec::new()),
                ],
                vec![choice(ProcedureKind::Sit), choice(ProcedureKind::Sandbox)],
            )
            .expect("tree")
        };
        let chosen = |t: &ProcTree, passes: bool| {
            let mut pass = |c: &[Cond]| {
                assert!(c.iter().all(evaluable), "asked about package data");
                passes
            };
            t.choose(&mut pass, 0).map(|c| c.procedure.clone())
        };
        // A OR data: A decides.
        let t = tree(vec![or.clone(), data.clone()]);
        assert_eq!(chosen(&t, true), Some(ProcedureKind::Sit));
        assert_eq!(chosen(&t, false), Some(ProcedureKind::Sandbox));
        // data OR A: the same.
        let t = tree(vec![
            Cond {
                or: true,
                ..data.clone()
            },
            cond(),
        ]);
        assert_eq!(chosen(&t, true), Some(ProcedureKind::Sit));
        // A AND data: data is not known, the branch does not run.
        let t = tree(vec![cond(), data]);
        assert_eq!(chosen(&t, true), Some(ProcedureKind::Sandbox));
    }

    #[test]
    fn only_place_procedures_go_to_their_target() {
        assert!(target_is_place("Patrol"));
        assert!(target_is_place("sit"));
        assert!(!target_is_place("Follow"));
        assert!(!target_is_place("Activate"));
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
        assert_eq!(K::from_procedures(["Wait"]), K::Wait);
        assert_eq!(K::from_procedures(["UnlockDoors", "Wait"]), K::Wait);
        assert_eq!(
            K::from_procedures(["UnlockDoors"]),
            K::Other("UnlockDoors".into())
        );
        assert_eq!(K::from_procedures(["Flee"]), K::Flee);
        assert_eq!(K::from_procedures(["Orbit"]), K::Other("Orbit".into()));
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
