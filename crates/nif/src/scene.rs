//! Scene-graph traversal.

use crate::math::Transform;
use crate::{Block, Nif, Ref};

/// One step of a [`Walk`].
#[derive(Debug, Clone, Copy)]
pub struct Visit<'a> {
    pub index: u32,
    pub block: &'a Block,
    /// Index of the parent node, `None` for roots.
    pub parent: Option<u32>,
    /// Depth below the root (roots are 0).
    pub depth: usize,
    /// Transform from this object's space to its root's space
    /// (the root's own transform included).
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
                Some(av) => parent_tf.compose(&av.transform),
                None => parent_tf,
            };
            self.path.push(index);
            if let Some(flag) = self.on_path.get_mut(index as usize) {
                *flag = true;
            }
            if let Block::Node(n) = block {
                for c in n.children.iter().rev().flatten() {
                    self.stack.push((*c, Some(index), depth + 1, transform));
                }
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
    /// Traverses the scene graph from the roots. The number of visits is
    /// capped at 16 per block (plus a small constant) to defuse files that
    /// share blocks in exponentially many ways.
    pub fn walk(&self) -> Walk<'_> {
        let stack = self
            .root_refs()
            .iter()
            .rev()
            .flatten()
            .map(|&r| (r, None, 0, Transform::IDENTITY))
            .collect();
        Walk {
            nif: self,
            stack,
            path: Vec::new(),
            on_path: vec![false; self.blocks().len()],
            budget: max_visits(self.blocks().len()),
        }
    }

    /// Child references of node `i` (empty for non-nodes).
    pub fn children(&self, i: u32) -> &[Ref] {
        match self.block(i) {
            Some(Block::Node(n)) => &n.children,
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
