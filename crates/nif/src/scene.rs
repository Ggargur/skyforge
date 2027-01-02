//! Scene-graph traversal.

use crate::math::Transform;
use crate::{Block, Nif, NodeKind, Ref};

/// One step of a [`Walk`].
#[derive(Debug, Clone, Copy)]
pub struct Visit<'a> {
    pub index: u32,
    pub block: &'a Block,
    /// Index of the parent node, `None` for roots.
    pub parent: Option<u32>,
    /// Depth below the root (roots are 0).
    pub depth: usize,
    /// Transform from this object's space to its root's space (the
    /// root's own transform excluded unless the walk came from
    /// [`Nif::walk_with_roots`]).
    pub transform: Transform,
}

/// Upper bound on the visits of one [`Walk`] over a file of `blocks` blocks.
///
/// Sharing a block between parents is legal, so a walk visits it once per
/// parent path; a hostile file of stacked "diamonds" would otherwise have
/// exponentially many paths. Real files stay far below this bound.
pub(crate) fn max_visits(blocks: usize) -> usize {
    blocks.saturating_mul(16).saturating_add(1024)
}

/// Depth-first, pre-order traversal of the scene graph starting at the
/// footer roots, following `NiNode` children.
///
/// A block reachable through several parents is visited once per parent
/// path, each time with that path's transform. A child that is already an
/// ancestor on the current path is skipped, so cyclic files terminate; the
/// total number of visits is also capped (see [`Nif::walk`]).
pub struct Walk<'a> {
    nif: &'a Nif,
    /// Compose the roots' own transforms into the visits (see
    /// [`Nif::walk_with_roots`]).
    keep_roots: bool,
    /// Pending `(index, parent, depth, parent transform)`.
    stack: Vec<(u32, Option<u32>, usize, Transform)>,
    /// Blocks on the path from the root to the last visited block.
    path: Vec<u32>,
    /// `on_path[i]` mirrors `path.contains(&i)` in O(1), so deep chains stay
    /// linear instead of quadratic.
    on_path: Vec<bool>,
    budget: usize,
}

impl<'a> Iterator for Walk<'a> {
    type Item = Visit<'a>;

    fn next(&mut self) -> Option<Visit<'a>> {
        while let Some((index, parent, depth, parent_tf)) = self.stack.pop() {
            // Pre-order DFS: entries at `depth` are children of path[..depth].
            for popped in self.path.drain(depth.min(self.path.len())..) {
                if let Some(flag) = self.on_path.get_mut(popped as usize) {
                    *flag = false;
                }
            }
            if self.on_path.get(index as usize).copied().unwrap_or(false) {
                continue;
            }
            let Some(block) = self.nif.block(index) else {
                continue;
            };
            if self.budget == 0 {
                self.stack.clear();
                return None;
            }
            self.budget -= 1;
            let transform = match block.av_object() {
                Some(av) if parent.is_some() || self.keep_roots => parent_tf.compose(&av.transform),
                _ => parent_tf,
            };
            self.path.push(index);
            if let Some(flag) = self.on_path.get_mut(index as usize) {
                *flag = true;
            }
            let children = match block {
                Block::Node(n) => n.children.as_slice(),
                Block::MasterParticleSystem(m) => m.node.children.as_slice(),
                _ => &[],
            };
            for c in children.iter().rev().flatten() {
                self.stack.push((*c, Some(index), depth + 1, transform));
            }
            return Some(Visit {
                index,
                block,
                parent,
                depth,
                transform,
            });
        }
        None
    }
}

impl Nif {
    /// Traverses the scene graph from the roots, as the engine places the
    /// model: a root's own local transform is *not* applied, because the
    /// engine overwrites it with the reference's placement (several
    /// hundred vanilla wall and floor pieces store a stray 90 degree turn
    /// there, which would put their walls in the wrong place). Transforms
    /// are relative to the root's space. This is the rule for a model
    /// placed by a reference; a model attached to a node (a weapon on a
    /// bone, an animation or art object) is positioned by another path of
    /// the engine, so its caller has to decide for itself whether the
    /// root's stored transform applies ([`walk_with_roots`](Self::walk_with_roots)):
    /// a few vanilla weapon and animation-object roots are rotated. The
    /// number of visits is capped at
    /// 16 per block (plus a small constant) to defuse files that share
    /// blocks in exponentially many ways.
    pub fn walk(&self) -> Walk<'_> {
        self.walk_roots(false)
    }

    /// [`walk`](Self::walk) with the roots' stored transforms composed in,
    /// for tools that show the file as written.
    pub fn walk_with_roots(&self) -> Walk<'_> {
        self.walk_roots(true)
    }

    fn walk_roots(&self, keep_roots: bool) -> Walk<'_> {
        let stack = self
            .root_refs()
            .iter()
            .rev()
            .flatten()
            .map(|&r| (r, None, 0, Transform::IDENTITY))
            .collect();
        Walk {
            nif: self,
            keep_roots,
            stack,
            path: Vec::new(),
            on_path: vec![false; self.blocks().len()],
            budget: max_visits(self.blocks().len()),
        }
    }

    /// Per block: whether a `NiSwitchNode` above it leaves it undrawn
    /// (nifxml: only the active child, its `Index`, is drawn).
    /// `harvested` is for a harvested plant, and says whether it is a
    /// `TREE`: its switches show their second child instead, which the
    /// game's plants keep their picked-over mesh in, and a tree with no
    /// switch shows nothing.
    pub fn undrawn(&self, harvested: Option<bool>) -> Vec<bool> {
        let mut out = vec![false; self.blocks().len()];
        let mut switches = false;
        for v in self.walk() {
            let under = v.parent.and_then(|p| {
                let above = out.get(p as usize).copied()?;
                let other = match self.block(p) {
                    Some(Block::Node(n)) => match n.kind {
                        NodeKind::NiSwitchNode { index, .. } => {
                            switches = true;
                            let active = if harvested.is_some() { 1 } else { index };
                            n.children.get(active as usize).copied().flatten() != Some(v.index)
                        }
                        _ => false,
                    },
                    _ => false,
                };
                Some(above || other)
            });
            if let Some(slot) = out.get_mut(v.index as usize) {
                *slot = under.unwrap_or(false);
            }
        }
        if harvested == Some(true) && !switches {
            out.fill(true);
        }
        out
    }

    /// Child references of node `i` (empty for non-nodes).
    pub fn children(&self, i: u32) -> &[Ref] {
        match self.block(i) {
            Some(Block::Node(n)) => &n.children,
            Some(Block::MasterParticleSystem(m)) => &m.node.children,
            _ => &[],
        }
    }

    /// Root-space transform of block `i` along the first path that reaches
    /// it; `None` if no root reaches it. Computed once, in a single walk.
    pub fn transform_of(&self, i: u32) -> Option<Transform> {
        let table = self.first_transforms.get_or_init(|| {
            let mut t = vec![None; self.blocks().len()];
            for v in self.walk() {
                if let Some(slot @ None) = t.get_mut(v.index as usize) {
                    *slot = Some(v.transform);
                }
            }
            t
        });
        table.get(i as usize).copied().flatten()
    }
}
