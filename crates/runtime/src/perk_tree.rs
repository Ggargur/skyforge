//! The skills' perk trees, and taking a perk with a perk point.
//!
//! Sources: UESP "Skyrim:Perks" and "Skyrim Mod:Mod File Format/AVIF";
//! the `AVIF` and `PERK` records.
//!
//! # Trees
//!
//! A skill's `AVIF` holds its tree ([`sky_records::avif`]): node 0 is the
//! root (no perk) and each node names the nodes it leads to. A node
//! stands for its perk and the ranks after it (`PERK` `NNAM`: Armsman
//! 1/5 to 5/5 are five perks). It sits at its grid cell plus its offset
//! in the cell ([`TreeNode::position`]).
//!
//! # Taking a perk
//!
//! The player may take the next rank of a node when it has a perk point,
//! the node is the root's or one of the nodes leading to it has a rank
//! taken, and the next rank's conditions hold for the player (the skill
//! level: `GetBaseActorValue OneHanded >= 20`, the rank before:
//! `HasPerk`). Taking it spends the point and adds the perk, with what
//! it does ([`crate::perks`]).

use std::sync::Arc;

use sky_conditions::{Against, Cond, Param, Subjects};
use sky_loadorder::GlobalFormId;
use sky_records::condition::Operator;
use sky_records::{Avif, RecordView};

use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// `GetBaseActorValue`.
const GET_BASE_ACTOR_VALUE: u16 = 277;
/// Ranks followed at most along `NNAM`.
const MAX_RANKS: usize = 16;
/// Nodes of a tree read at most.
const MAX_NODES: usize = 256;

/// One node of a perk tree.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeNode {
    pub index: u32,
    /// The first rank's perk; None for the root.
    pub perk: Option<GlobalFormId>,
    /// Grid cell plus offset: x to the right, y up the tree.
    pub position: (f32, f32),
    /// The nodes it leads to.
    pub children: Vec<u32>,
    /// The nodes that lead to it.
    pub parents: Vec<u32>,
}

/// A skill's perk tree.
#[derive(Debug, Clone, PartialEq)]
pub struct PerkTree {
    /// The skill's actor value name.
    pub skill: &'static str,
    pub nodes: Vec<TreeNode>,
    /// The greatest grid cell to the side of a node with a perk (the
    /// root's cell is not a place on the grid).
    pub columns: u32,
}

impl PerkTree {
    pub fn node(&self, index: u32) -> Option<&TreeNode> {
        self.nodes.iter().find(|n| n.index == index)
    }

    /// The nodes with a perk, in record order.
    pub fn perk_nodes(&self) -> impl Iterator<Item = &TreeNode> {
        self.nodes.iter().filter(|n| n.perk.is_some())
    }
}

/// Where a node stands for the player.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeState {
    /// The ranks taken and the ranks there are.
    pub ranks: (u8, u8),
    /// The perk the next rank is (the last rank's when all are taken).
    pub next: GlobalFormId,
    /// The next rank may be taken now, a perk point aside.
    pub open: bool,
    /// The skill level the next rank asks for, when it asks one.
    pub skill_needed: Option<f32>,
}

/// Why a perk was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerkRefusal {
    /// No such tree or node.
    NoNode,
    /// Every rank is taken.
    AllTaken,
    /// No perk point to spend.
    NoPoints,
    /// No node leading to it is taken, or its conditions fail.
    Locked,
}

impl State {
    /// The perk tree of `skill` (its actor value name), read once; None
    /// for an actor value without one.
    pub fn perk_tree(&mut self, skill: &str) -> Option<Arc<PerkTree>> {
        let k = crate::progression::skill(skill)?;
        if let Some(t) = self.progression.trees.get(k.av) {
            return t.clone();
        }
        let world = self.world.clone();
        let order = world.load_order();
        let mut found = None;
        for id in world.ids_with_signature(*b"AVIF") {
            let tree = world
                .with_record(id, |info, body| {
                    let a = Avif::decode(body, info.localized).ok()?;
                    if !a.edid.eq_ignore_ascii_case(k.record) {
                        return None;
                    }
                    let res = |f: sky_records::FormRef| {
                        f.resolve(order, info.plugin)
                            .ok()
                            .filter(|g| *g != GlobalFormId::NULL)
                    };
                    let mut nodes: Vec<TreeNode> = a
                        .nodes
                        .iter()
                        .take(MAX_NODES)
                        .map(|n| TreeNode {
                            index: n.index,
                            perk: res(n.perk),
                            position: (n.grid.0 as f32 + n.offset.0, n.grid.1 as f32 + n.offset.1),
                            children: n.children.clone(),
                            parents: Vec::new(),
                        })
                        .collect();
                    let links: Vec<(u32, u32)> = nodes
                        .iter()
                        .flat_map(|n| n.children.iter().map(move |&c| (n.index, c)))
                        .collect();
                    for (from, to) in links {
                        if let Some(n) = nodes.iter_mut().find(|n| n.index == to)
                            && !n.parents.contains(&from)
                        {
                            n.parents.push(from);
                        }
                    }
                    let columns = a
                        .nodes
                        .iter()
                        .zip(&nodes)
                        .filter(|(_, n)| n.perk.is_some())
                        .map(|(n, _)| n.grid.0)
                        .max()
                        .unwrap_or(0);
                    Some(PerkTree {
                        skill: k.av,
                        nodes,
                        columns,
                    })
                })
                .and_then(Result::ok)
                .flatten();
            if tree.is_some() {
                found = tree.map(Arc::new);
                break;
            }
        }
        self.progression.trees.insert(k.av, found.clone());
        found
    }

    /// The ranks of the node whose first perk is `first`, in order.
    pub fn perk_ranks(&mut self, first: GlobalFormId) -> Vec<GlobalFormId> {
        let mut out = vec![first];
        let mut at = first;
        while out.len() < MAX_RANKS {
            match self.perk(at).and_then(|p| p.next) {
                Some(n) if !out.contains(&n) => {
                    out.push(n);
                    at = n;
                }
                _ => break,
            }
        }
        out
    }

    /// Where node `index` of `tree` stands for the player; None for the
    /// root or a node that is not there.
    pub fn node_state(&mut self, tree: &PerkTree, index: u32) -> Option<NodeState> {
        let node = tree.node(index)?;
        let first = node.perk?;
        let player = self.player;
        let ranks = self.perk_ranks(first);
        let taken = ranks.iter().filter(|&&p| self.has_perk(player, p)).count();
        let total = ranks.len();
        let next = ranks[taken.min(total - 1)];
        let reached = node.parents.iter().any(|&p| {
            tree.node(p).is_some_and(|parent| match parent.perk {
                None => true,
                Some(perk) => self.has_perk(player, perk),
            })
        }) || node.parents.is_empty();
        let def = self.perk(next);
        let conditions = def
            .as_ref()
            .map(|d| d.conditions.clone())
            .unwrap_or_default();
        let skill_needed = skill_requirement(&conditions, tree.skill);
        let open = taken < total
            && reached
            && self.evaluate_strict(
                GlobalFormId::NULL,
                &conditions,
                Subjects {
                    subject: Some(player),
                    target: None,
                },
                None,
            );
        Some(NodeState {
            ranks: (taken as u8, total as u8),
            next,
            open,
            skill_needed,
        })
    }

    /// The player takes the next rank of node `index` of `skill`'s tree
    /// with a perk point (see the module docs): the perk taken.
    pub fn take_perk(&mut self, skill: &str, index: u32) -> Result<GlobalFormId, PerkRefusal> {
        let next = self.perk_ready(skill, index)?;
        let player = self.player;
        if !self.add_perk(player, next) {
            return Err(PerkRefusal::Locked);
        }
        let left = self.perk_points() - 1;
        self.set_perk_points(left);
        Ok(next)
    }

    /// The perk [`Self::take_perk`] would take now, or why it would not.
    pub fn perk_ready(&mut self, skill: &str, index: u32) -> Result<GlobalFormId, PerkRefusal> {
        let tree = self.perk_tree(skill).ok_or(PerkRefusal::NoNode)?;
        let state = self.node_state(&tree, index).ok_or(PerkRefusal::NoNode)?;
        if state.ranks.0 >= state.ranks.1 {
            return Err(PerkRefusal::AllTaken);
        }
        if self.perk_points() == 0 {
            return Err(PerkRefusal::NoPoints);
        }
        if !state.open {
            return Err(PerkRefusal::Locked);
        }
        Ok(state.next)
    }
}

/// The level of `skill` that `conditions` ask for (`GetBaseActorValue
/// skill >= N`), if any.
pub fn skill_requirement(conditions: &[Cond], skill: &str) -> Option<f32> {
    conditions.iter().find_map(|c| {
        if c.function != GET_BASE_ACTOR_VALUE
            || !matches!(
                c.operator,
                Some(Operator::GreaterOrEqual | Operator::Greater)
            )
        {
            return None;
        }
        let Param::Number(av) = c.params[0] else {
            return None;
        };
        let name = crate::conditions::actor_value_name(av)?;
        if !name.eq_ignore_ascii_case(skill) {
            return None;
        }
        match c.against {
            Against::Float(v) => Some(v),
            Against::Global(_) => None,
        }
    })
}

impl Runtime {
    /// The perk tree of `skill` ([`crate::perk_tree`]).
    pub fn perk_tree(&self, skill: &str) -> Option<Arc<PerkTree>> {
        lock(&self.shared).perk_tree(skill)
    }

    /// Where node `index` of `tree` stands for the player.
    pub fn node_state(&self, tree: &PerkTree, index: u32) -> Option<NodeState> {
        lock(&self.shared).node_state(tree, index)
    }

    /// The ranks of the node whose first perk is `first`.
    pub fn perk_ranks(&self, first: GlobalFormId) -> Vec<GlobalFormId> {
        lock(&self.shared).perk_ranks(first)
    }

    /// The perk [`Runtime::take_perk`] would take now.
    pub fn perk_ready(&mut self, skill: &str, index: u32) -> Result<GlobalFormId, PerkRefusal> {
        lock(&self.shared).perk_ready(skill, index)
    }

    /// The player takes the next rank of a node with a perk point.
    pub fn take_perk(&mut self, skill: &str, index: u32) -> Result<GlobalFormId, PerkRefusal> {
        lock(&self.shared).take_perk(skill, index)
    }
}
