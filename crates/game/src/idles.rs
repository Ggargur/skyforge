//! The idle tree (`IDLE` records) and the furniture animations it picks.
//!
//! The game does not hard-code which animation an actor plays to sit on a
//! chair, lean on a bar counter or turn a cooking spit: it asks the idle
//! tree. The idles under an action (`AACT`; for furniture
//! `ActionActivate`) form a tree whose nodes have conditions; a node that
//! names a behavior-graph event (`ENAM`) plays it. The furniture nodes
//! test what the marker is for (`IsFurnitureAnimType`: a counter lean
//! marker is a "sit" marker), the side the actor gets in from
//! (`IsFurnitureEntryType`), the furniture's keywords (`HasKeyword` on the
//! target: `FurnitureCounterLeanMarker`, `isCookingSpit`, `isBarCounter`)
//! and how far the actor is in sitting down (`GetSitting` 2 getting in, 3
//! seated, 4 getting up). See the CK wiki "Idle Animations" and
//! "GetSitting".
//!
//! [`IdleTree::pick`] walks the tree depth first: the children of a node
//! in their order (each idle names the sibling before it), the first one
//! whose conditions pass is entered; a node whose children all fail plays
//! its own event, if it has one, else the walk goes on with its next
//! sibling. A subtree only counts for actors of the behavior graph it
//! names (`DNAM`, inherited by the nodes that name none).
//!
//! An idle of no parent is under no action: only what lists it (an idle
//! marker, `marker_idles`) plays it.
//!
//! A condition whose function `sky-conditions` does not evaluate reads 0
//! ([`Evaluator::set_unknown_value`]): the actor is not jumping, carrying
//! a torch or on a mount. Passing them instead (as elsewhere) would enter
//! the torch and pick-up groups listed before the furniture ones.
//!
//! Unverified (no public source describes the engine's walk): going on
//! with the next sibling when a whole subtree fails, and unknown
//! functions reading 0.

use std::collections::HashMap;

use sky_conditions::{Cond, Evaluator, FurnitureUse, Queries, Subjects};
use sky_loadorder::GlobalFormId;
use sky_records::{FormRef, Idle, RecordView};
use sky_world::World;

use crate::animation::Animator;

/// Deepest idle tree walked (guards against cycles in broken data).
const MAX_DEPTH: usize = 32;

/// One idle: a node of the tree.
#[derive(Debug, Clone, PartialEq)]
pub struct IdleNode {
    pub id: GlobalFormId,
    pub edid: String,
    /// The behavior-graph event it plays; empty for a grouping node.
    pub event: String,
    /// The behavior graph of its subtree ([`behavior_key`]); empty when
    /// it is its parent's.
    pub behavior: String,
    pub conditions: Vec<Cond>,
}

/// The idle tree. See the module docs.
#[derive(Debug, Clone, Default)]
pub struct IdleTree {
    nodes: Vec<IdleNode>,
    /// Each parent's children (indices into `nodes`), in order.
    children: HashMap<GlobalFormId, Vec<usize>>,
    /// Actions (`AACT`) by EditorID.
    actions: HashMap<String, GlobalFormId>,
}

/// A behavior graph path as idles and projects are compared: lowercase,
/// forward slashes, without a leading `meshes/`.
pub fn behavior_key(path: &str) -> String {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    p.strip_prefix("meshes/").map(str::to_owned).unwrap_or(p)
}

/// The behavior graph of a project ([`behavior_key`]): its root behavior.
pub fn project_behavior(p: &sky_hkx::graph::Project) -> String {
    let root = p.graph_paths.first().map_or("", String::as_str);
    behavior_key(&format!("{}{}", p.folder, root))
}

impl IdleTree {
    /// A tree from its nodes: each with its parent (an idle or an action)
    /// and the sibling before it (None for the first). The links are
    /// read as insertions in load order: a DLC idle that names no
    /// previous sibling goes before the old first child, and one that
    /// names an idle that already had a follower goes between them
    /// (vanilla's chair group has both). Siblings whose previous one is
    /// under another parent follow, then cycles, in FormID order.
    pub fn from_nodes(
        nodes: Vec<(IdleNode, GlobalFormId, Option<GlobalFormId>)>,
        actions: HashMap<String, GlobalFormId>,
    ) -> IdleTree {
        let mut by_parent: HashMap<GlobalFormId, Vec<(usize, Option<GlobalFormId>)>> =
            HashMap::new();
        let mut list = Vec::with_capacity(nodes.len());
        for (i, (node, parent, previous)) in nodes.into_iter().enumerate() {
            by_parent.entry(parent).or_default().push((i, previous));
            list.push(node);
        }
        let mut children = HashMap::new();
        for (parent, mut kids) in by_parent {
            // Latest loaded first: of two idles naming the same previous
            // sibling, the later plugin's was inserted last, right after
            // it, so it comes first.
            kids.sort_by_key(|(i, _)| std::cmp::Reverse(list[*i].id));
            let siblings: std::collections::HashSet<GlobalFormId> =
                kids.iter().map(|&(i, _)| list[i].id).collect();
            let is_sibling = |id: GlobalFormId| siblings.contains(&id);
            // The kids naming each previous sibling, in `kids` order.
            let mut followers: HashMap<GlobalFormId, Vec<usize>> = HashMap::new();
            for (k, &(_, previous)) in kids.iter().enumerate() {
                if let Some(p) = previous {
                    followers.entry(p).or_default().push(k);
                }
            }
            let mut ordered: Vec<usize> = Vec::with_capacity(kids.len());
            let mut placed = vec![false; kids.len()];
            // Depth first from the first children (no previous sibling),
            // each followed by the idles that name it as their previous;
            // then from those whose previous sibling is under another
            // parent, in FormID order; then cycles, in FormID order.
            let mut heads: Vec<usize> = (0..kids.len()).filter(|&k| kids[k].1.is_none()).collect();
            let mut lost: Vec<usize> = (0..kids.len())
                .filter(|&k| kids[k].1.is_some_and(|p| !is_sibling(p)))
                .collect();
            lost.reverse();
            heads.extend(lost);
            let mut cycles: Vec<usize> = (0..kids.len()).rev().collect();
            heads.append(&mut cycles);
            for head in heads {
                let mut stack = vec![head];
                while let Some(k) = stack.pop() {
                    if std::mem::replace(&mut placed[k], true) {
                        continue;
                    }
                    let (i, _) = kids[k];
                    ordered.push(i);
                    let id = list[i].id;
                    if let Some(next) = followers.get(&id) {
                        stack.extend(next.iter().copied().filter(|&j| !placed[j]).rev());
                    }
                }
            }
            children.insert(parent, ordered);
        }
        IdleTree {
            nodes: list,
            children,
            actions,
        }
    }

    /// Every idle of `world`, and its actions.
    pub fn read(world: &World<'_>) -> IdleTree {
        let order = world.load_order();
        let mut nodes = Vec::new();
        for id in world.ids_with_signature(*b"IDLE") {
            let node = world.with_record(id, |info, body| {
                let v = Idle::decode(body, false).ok()?;
                let resolve = |r: FormRef| -> Option<GlobalFormId> {
                    if r.is_null() {
                        None
                    } else {
                        order.resolve(info.plugin, r.raw()).ok()
                    }
                };
                // One of no parent is in no action's walk, but an idle
                // marker may list it.
                let parent = resolve(v.parent).unwrap_or(GlobalFormId::NULL);
                Some((
                    IdleNode {
                        id,
                        edid: v.edid.to_string(),
                        event: v.event.to_string(),
                        behavior: behavior_key(&v.behavior),
                        conditions: v
                            .conditions
                            .iter()
                            .map(|c| Cond::resolve(c, resolve))
                            .collect(),
                    },
                    parent,
                    resolve(v.previous),
                ))
            });
            if let Some(Ok(Some(n))) = node {
                nodes.push(n);
            }
        }
        let mut actions = HashMap::new();
        for id in world.ids_with_signature(*b"AACT") {
            let edid = world.record(id).and_then(Result::ok).and_then(|r| {
                r.subrecords()
                    .ok()?
                    .filter_map(Result::ok)
                    .find(|s| &s.signature.0 == b"EDID")
                    .map(|s| sky_records::field::text(s.data).into_owned())
            });
            if let Some(e) = edid {
                actions.insert(e, id);
            }
        }
        IdleTree::from_nodes(nodes, actions)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The idle of the `IDLE` form `id`.
    pub fn node(&self, id: GlobalFormId) -> Option<&IdleNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// The event that takes `who`, of graph `anim`, out of an idle: what
    /// `ActionIdleStop` gives, or `ActionResetGraph` when the graph does
    /// not take that now: the scrib's and the seeker's have none, and the
    /// human one's wounded and crossed arms do not hear `IdleStop`. None
    /// with the weapon out, which a reset would put away, and none after a
    /// stagger, a fall or bleeding out, which a reset would end.
    /// TODO(unverified): that the original falls back on the reset.
    pub fn stop_event(&self, anim: &Animator, who: Subjects, q: &mut dyn Queries) -> Option<&str> {
        if anim.idle_cut {
            return None;
        }
        let behavior = project_behavior(anim.project());
        let mut event = |action: &str| {
            let n = self.pick(self.action(action)?, &behavior, who, q)?;
            Some(n.event.as_str())
        };
        event("ActionIdleStop")
            .filter(|e| anim.would_take(e))
            .or_else(|| event("ActionResetGraph").filter(|_| anim.hands_up().is_none()))
    }

    /// The children of an idle or action, in order.
    pub fn children(&self, parent: GlobalFormId) -> impl Iterator<Item = &IdleNode> + '_ {
        self.children
            .get(&parent)
            .into_iter()
            .flatten()
            .map(|&i| &self.nodes[i])
    }

    /// The action (`AACT`) with EditorID `edid`.
    pub fn action(&self, edid: &str) -> Option<GlobalFormId> {
        self.actions.get(edid).copied()
    }

    /// The idle an actor of behavior graph `behavior` ([`behavior_key`])
    /// plays under `root` (an action or an idle), conditions run on `who`
    /// (see the module docs).
    pub fn pick(
        &self,
        root: GlobalFormId,
        behavior: &str,
        who: Subjects,
        q: &mut dyn Queries,
    ) -> Option<&IdleNode> {
        let mut eval = Evaluator::new();
        eval.set_unknown_value(Some(0.0));
        self.walk(root, "", behavior, who, q, &mut eval, 0)
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        parent: GlobalFormId,
        inherited: &str,
        behavior: &str,
        who: Subjects,
        q: &mut dyn Queries,
        eval: &mut Evaluator,
        depth: usize,
    ) -> Option<&IdleNode> {
        if depth > MAX_DEPTH {
            return None;
        }
        for &i in self.children.get(&parent)? {
            let n = &self.nodes[i];
            let graph = if n.behavior.is_empty() {
                inherited
            } else {
                n.behavior.as_str()
            };
            if !graph.is_empty() && graph != behavior {
                continue;
            }
            if !eval.evaluate(&n.conditions, who, q) {
                continue;
            }
            if let Some(found) = self.walk(n.id, graph, behavior, who, q, eval, depth + 1) {
                return Some(found);
            }
            if !n.event.is_empty() {
                return Some(n);
            }
        }
        None
    }

    /// The events that take an actor of `behavior` into and out of a
    /// furniture marker: the idles `ActionActivate` picks while it sits
    /// down (`GetSitting` 2) and gets up (4). See [`FurnitureAsk`].
    pub fn furniture_events(&self, behavior: &str, ask: &FurnitureAsk) -> Option<(String, String)> {
        let root = self.action("ActionActivate")?;
        let who = Subjects {
            subject: Some(ask.actor),
            target: Some(ask.furniture),
        };
        let pick = |sitting: i32| {
            let mut q = FurnitureQueries {
                ask,
                sitting,
                quick: false,
            };
            self.pick(root, behavior, who, &mut q)
                .map(|n| n.event.clone())
        };
        Some((pick(2)?, pick(4)?))
    }

    /// The way out `ActionActivate` picks for one in a hurry
    /// (`IsExitingInteractionQuick`), when the tree has one other than
    /// the plain exit. TODO(unverified): that a fight or a flight is what
    /// the original calls a hurry.
    pub fn quick_exit(&self, behavior: &str, ask: &FurnitureAsk) -> Option<String> {
        let root = self.action("ActionActivate")?;
        let who = Subjects {
            subject: Some(ask.actor),
            target: Some(ask.furniture),
        };
        let pick = |hurried: bool| {
            let mut q = FurnitureQueries {
                ask,
                sitting: 4,
                quick: hurried,
            };
            self.pick(root, behavior, who, &mut q)
                .map(|n| n.event.clone())
        };
        let quick = pick(true)?;
        (Some(&quick) != pick(false).as_ref()).then_some(quick)
    }

    /// The enter event alone, for furniture whose tree has no way out
    /// (the victim's on the executioner's block).
    pub fn enter_event(&self, behavior: &str, ask: &FurnitureAsk) -> Option<String> {
        let root = self.action("ActionActivate")?;
        let who = Subjects {
            subject: Some(ask.actor),
            target: Some(ask.furniture),
        };
        let mut q = FurnitureQueries {
            ask,
            sitting: 2,
            quick: false,
        };
        self.pick(root, behavior, who, &mut q)
            .map(|n| n.event.clone())
    }

    /// The event that puts an actor of `behavior` onto the marker at once
    /// (`IsEnteringInteractionQuick`: it loads already there), when the
    /// tree has one other than the plain enter.
    pub fn instant_event(&self, behavior: &str, ask: &FurnitureAsk) -> Option<String> {
        let root = self.action("ActionActivate")?;
        let who = Subjects {
            subject: Some(ask.actor),
            target: Some(ask.furniture),
        };
        let pick = |quick: bool| {
            let mut q = FurnitureQueries {
                ask,
                sitting: 2,
                quick,
            };
            self.pick(root, behavior, who, &mut q)
                .map(|n| n.event.clone())
        };
        let instant = pick(true)?;
        (Some(&instant) != pick(false).as_ref()).then_some(instant)
    }
}

/// What the furniture idles are asked about: an actor getting onto a
/// marker of a furniture reference.
#[derive(Debug, Clone, PartialEq)]
pub struct FurnitureAsk {
    pub actor: GlobalFormId,
    pub furniture: GlobalFormId,
    /// The furniture's base object's keywords.
    pub keywords: Vec<GlobalFormId>,
    /// The furniture's marker keywords the actor has (the block's idles
    /// ask `HasKeyword` of the executioner and the guard).
    pub actor_keywords: Vec<GlobalFormId>,
    /// The marker's animation type (1 sit, 2 sleep, 4 lean).
    pub anim_type: u16,
    /// The entry point (bits: 1 front, 2 behind, 4 right, 8 left, 16 up).
    pub entry: u16,
    pub child: bool,
}

/// The game as the furniture idles see it.
struct FurnitureQueries<'a> {
    ask: &'a FurnitureAsk,
    sitting: i32,
    /// Entering at once (`IsEnteringInteractionQuick`).
    quick: bool,
}

impl Queries for FurnitureQueries<'_> {
    fn has_keyword(&mut self, form: GlobalFormId, keyword: GlobalFormId) -> bool {
        (form == self.ask.furniture && self.ask.keywords.contains(&keyword))
            || (form == self.ask.actor && self.ask.actor_keywords.contains(&keyword))
    }
    fn is_child(&mut self, actor: GlobalFormId) -> bool {
        actor == self.ask.actor && self.ask.child
    }
    fn furniture_use(&mut self, actor: GlobalFormId) -> Option<FurnitureUse> {
        Some(if actor == self.ask.actor {
            FurnitureUse {
                anim_type: self.ask.anim_type,
                entry_type: u32::from(self.ask.entry) << sky_records::idle::ENTRY_TYPE_SHIFT,
                sitting: self.sitting,
                quick: self.quick,
            }
        } else {
            FurnitureUse::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_records::condition::{Operator, RunOn};

    fn g(id: u32) -> GlobalFormId {
        GlobalFormId::new(0, id)
    }

    /// `function(p1) == value` run on the subject (or the target).
    fn cond(function: u16, p1: sky_conditions::Param, value: f32, on_target: bool) -> Cond {
        Cond {
            function,
            operator: Some(Operator::Equal),
            or: false,
            swap_subject_target: false,
            against: sky_conditions::Against::Float(value),
            params: [p1, sky_conditions::Param::None],
            run_on: if on_target {
                RunOn::Target
            } else {
                RunOn::Subject
            },
            reference: None,
            param3: -1,
            link_keyword: None,
        }
    }

    fn num(n: i32) -> sky_conditions::Param {
        sky_conditions::Param::Number(n)
    }

    fn node(id: u32, edid: &str, event: &str, behavior: &str, conditions: Vec<Cond>) -> IdleNode {
        IdleNode {
            id: g(id),
            edid: edid.into(),
            event: event.into(),
            behavior: behavior_key(behavior),
            conditions,
        }
    }

    const ACTIVATE: u32 = 0x13009;
    const COUNTER: u32 = 0x88106;
    const SPECIAL: u32 = 0x6E9C7;
    const HUMAN: &str = "Actors\\Character\\Behaviors\\0_Master.hkx";

    /// A small tree shaped like vanilla's: a creature root, then the
    /// human root with the chair group (counter lean before the plain
    /// chair, plain chair split by entry side, exits by `GetSitting`).
    fn tree() -> IdleTree {
        let sitting = |v: f32| cond(159, sky_conditions::Param::None, v, false);
        let has = |k: u32, v: f32| cond(560, sky_conditions::Param::Form(Some(g(k))), v, true);
        let nodes = vec![
            (
                node(
                    0x100,
                    "DraugrActivate",
                    "",
                    "Actors\\Draugr\\Behaviors\\DraugrBehavior.hkx",
                    vec![],
                ),
                g(ACTIVATE),
                None,
            ),
            (
                node(0x101, "DraugrSit", "DraugrSitEvent", "", vec![]),
                g(0x100),
                None,
            ),
            (
                node(0x200, "ActivateRootChar", "", HUMAN, vec![]),
                g(ACTIVATE),
                Some(g(0x100)),
            ),
            // Before the chair, as vanilla's torch events: a function the
            // game does not evaluate (`GetWantBlocking` here) reads 0.
            (
                node(
                    0x205,
                    "TorchEvents",
                    "",
                    "",
                    vec![cond(0, sky_conditions::Param::None, 1.0, false)],
                ),
                g(0x200),
                None,
            ),
            (
                node(0x206, "TorchEquip", "torchEquip", "", vec![]),
                g(0x205),
                None,
            ),
            (
                node(0x210, "Chair", "", "", vec![cond(613, num(1), 1.0, false)]),
                g(0x200),
                Some(g(0x205)),
            ),
            (
                node(0x220, "CounterRoot", "", "", vec![has(COUNTER, 1.0)]),
                g(0x210),
                None,
            ),
            (
                node(
                    0x221,
                    "IdleCounterStart",
                    "IdleCounterStart",
                    "",
                    vec![sitting(2.0)],
                ),
                g(0x220),
                None,
            ),
            (
                node(
                    0x222,
                    "IdleCounterExit",
                    "IdleChairExitStart",
                    "",
                    vec![sitting(4.0)],
                ),
                g(0x220),
                Some(g(0x221)),
            ),
            // Listed before its previous sibling: the links order them.
            (
                node(
                    0x230,
                    "EnterChair",
                    "",
                    "",
                    vec![has(SPECIAL, 0.0), sitting(2.0)],
                ),
                g(0x210),
                Some(g(0x225)),
            ),
            (
                node(
                    0x232,
                    "EnterChairLeft",
                    "IdleChairLeftEnter",
                    "",
                    vec![cond(614, num(0x80000), 1.0, false)],
                ),
                g(0x230),
                Some(g(0x231)),
            ),
            (
                node(
                    0x231,
                    "EnterChairFront",
                    "IdleChairFrontEnter",
                    "",
                    vec![cond(614, num(0x10000), 1.0, false)],
                ),
                g(0x230),
                None,
            ),
            // Entering at once: before the walk-up enter, as vanilla's
            // `EnterChairInstant`.
            (
                node(
                    0x225,
                    "EnterChairInstant",
                    "IdleChairEnterInstant",
                    "",
                    vec![cond(631, sky_conditions::Param::None, 1.0, false)],
                ),
                g(0x210),
                Some(g(0x220)),
            ),
            (
                node(
                    0x240,
                    "ExitChair",
                    "IdleChairFrontExit",
                    "",
                    vec![has(SPECIAL, 0.0), sitting(4.0)],
                ),
                g(0x210),
                Some(g(0x230)),
            ),
        ];
        let actions = HashMap::from([("ActionActivate".to_owned(), g(ACTIVATE))]);
        IdleTree::from_nodes(nodes, actions)
    }

    fn ask(keywords: Vec<GlobalFormId>, entry: u16) -> FurnitureAsk {
        FurnitureAsk {
            actor_keywords: Vec::new(),
            actor: g(0xA),
            furniture: g(0xF),
            keywords,
            anim_type: 1,
            entry,
            child: false,
        }
    }

    #[test]
    fn a_chair_is_entered_from_its_side_and_left_with_its_exit() {
        let t = tree();
        let human = behavior_key(HUMAN);
        assert_eq!(
            t.furniture_events(&human, &ask(vec![], 8)),
            Some(("IdleChairLeftEnter".into(), "IdleChairFrontExit".into()))
        );
        assert_eq!(
            t.furniture_events(&human, &ask(vec![], 1)),
            Some(("IdleChairFrontEnter".into(), "IdleChairFrontExit".into()))
        );
    }

    /// Issue #140: a bar's counter lean marker is a "sit" marker; its
    /// keyword picks the lean, not the chair.
    #[test]
    fn a_counter_lean_marker_leans_on_the_counter() {
        let t = tree();
        assert_eq!(
            t.furniture_events(&behavior_key(HUMAN), &ask(vec![g(COUNTER)], 2)),
            Some(("IdleCounterStart".into(), "IdleChairExitStart".into()))
        );
    }

    /// The executionee's idle: the actor's keyword picks it, and the tree
    /// has no way out of it.
    #[test]
    fn an_actor_s_keyword_picks_an_enter_with_no_exit() {
        let victim = cond(
            560,
            sky_conditions::Param::Form(Some(g(SPECIAL))),
            1.0,
            false,
        );
        let entering = cond(159, sky_conditions::Param::None, 2.0, false);
        let kneel = node(0x400, "Kneel", "IdleKneel", HUMAN, vec![victim, entering]);
        let actions = HashMap::from([("ActionActivate".to_owned(), g(ACTIVATE))]);
        let t = IdleTree::from_nodes(vec![(kneel, g(ACTIVATE), None)], actions);
        let human = behavior_key(HUMAN);
        let mut asked = ask(vec![], 1);
        assert_eq!(t.enter_event(&human, &asked), None);
        asked.actor_keywords = vec![g(SPECIAL)];
        assert_eq!(t.enter_event(&human, &asked), Some("IdleKneel".into()));
        assert_eq!(t.furniture_events(&human, &asked), None);
    }

    #[test]
    fn only_the_actors_own_behavior_graph_counts() {
        let t = tree();
        let draugr = behavior_key("meshes/actors/draugr/behaviors/draugrbehavior.hkx");
        assert_eq!(
            t.furniture_events(&draugr, &ask(vec![], 1)),
            Some(("DraugrSitEvent".into(), "DraugrSitEvent".into()))
        );
        assert_eq!(
            t.furniture_events("actors/dog/behaviors/dog.hkx", &ask(vec![], 1)),
            None
        );
    }

    /// A DLC adds a first child (no previous sibling) without relinking
    /// the old first one, and another child after an idle that already
    /// had one: each goes in front of what was there (later plugins
    /// insert last), as if inserted in load order.
    #[test]
    fn siblings_added_by_later_plugins_go_in_front() {
        let dlc = |id: u32| GlobalFormId::new(2, id);
        let n = |id: GlobalFormId, edid: &str| IdleNode {
            id,
            edid: edid.into(),
            event: edid.into(),
            behavior: String::new(),
            conditions: Vec::new(),
        };
        let p = g(0x10);
        let nodes = vec![
            (n(g(0x30), "C"), p, Some(g(0x20))),
            (n(g(0x20), "A"), p, None),
            (n(g(0x40), "B"), p, Some(g(0x20))),
            (n(g(0x50), "D"), p, Some(g(0x30))),
            (n(dlc(0x05), "First"), p, None),
            (n(dlc(0x06), "AfterA"), p, Some(g(0x20))),
            // Its previous sibling is not under this parent.
            (n(g(0x60), "Lost"), p, Some(g(0x99))),
        ];
        let t = IdleTree::from_nodes(nodes, HashMap::new());
        let order: Vec<&str> = t.children(p).map(|k| k.edid.as_str()).collect();
        assert_eq!(order, ["First", "A", "AfterA", "B", "C", "D", "Lost"]);
    }

    /// PR #149 review: many siblings under one parent order in linear
    /// time (40k took a second when each step scanned them all).
    #[test]
    fn a_long_chain_of_siblings_orders_quickly() {
        let n = |id: u32| IdleNode {
            id: g(id),
            edid: String::new(),
            event: String::new(),
            behavior: String::new(),
            conditions: Vec::new(),
        };
        let p = g(0x10);
        // The CPU time to order `count` siblings, each naming the one before
        // as its previous sibling, listed backwards.
        let order = |count: u32| {
            let nodes: Vec<_> = (0..count)
                .rev()
                .map(|k| (n(0x100 + k), p, k.checked_sub(1).map(|j| g(0x100 + j))))
                .collect();
            let start = cpu_time::ThreadTime::now();
            let t = IdleTree::from_nodes(nodes, HashMap::new());
            let took = start.elapsed();
            let ids: Vec<GlobalFormId> = t.children(p).map(|k| k.id).collect();
            assert_eq!(ids, (0..count).map(|k| g(0x100 + k)).collect::<Vec<_>>());
            took
        };
        // Four times the siblings: linear is about 4 times the time,
        // quadratic 16. The floor is for a clock that ticks coarsely.
        let (small, large) = (order(10_000), order(40_000));
        let floor = std::time::Duration::from_millis(20);
        assert!(large < 10 * small.max(floor), "{large:?} vs {small:?}");
    }

    #[test]
    fn an_actor_entering_at_once_gets_the_instant_idle() {
        let t = tree();
        let human = behavior_key(HUMAN);
        assert_eq!(
            t.instant_event(&human, &ask(vec![], 8)),
            Some("IdleChairEnterInstant".into())
        );
        // Not entering at once: the plain enter, as before.
        assert_eq!(
            t.furniture_events(&human, &ask(vec![], 8)),
            Some(("IdleChairLeftEnter".into(), "IdleChairFrontExit".into()))
        );
        // A counter has no instant idle of its own here.
        assert_eq!(t.instant_event(&human, &ask(vec![g(COUNTER)], 2)), None);
    }

    #[test]
    fn a_marker_no_idle_takes_gives_none() {
        let t = tree();
        let mut a = ask(vec![], 1);
        a.anim_type = 2;
        assert_eq!(t.furniture_events(&behavior_key(HUMAN), &a), None);
    }
}
