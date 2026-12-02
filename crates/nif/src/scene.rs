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

/// Depth-first, pre-order traversal of the scene graph starting at the
/// footer roots. Follows `NiNode` children; every block is visited at most
/// once, so malformed cyclic graphs terminate.
pub struct Walk<'a> {
    nif: &'a Nif,
    stack: Vec<(u32, Option<u32>, usize, Transform)>,
    visited: Vec<bool>,
}

impl<'a> Iterator for Walk<'a> {
    type Item = Visit<'a>;

    fn next(&mut self) -> Option<Visit<'a>> {
        while let Some((index, parent, depth, parent_tf)) = self.stack.pop() {
            let Some(seen) = self.visited.get_mut(index as usize) else {
                continue;
            };
            if *seen {
                continue;
            }
            *seen = true;
            let Some(block) = self.nif.block(index) else {
                continue;
            };
            let transform = match block.av_object() {
                Some(av) => parent_tf.compose(&av.transform),
                None => parent_tf,
            };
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
    /// Traverses the scene graph from the roots.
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
            visited: vec![false; self.blocks().len()],
        }
    }

    /// Child references of node `i` (empty for non-nodes).
    pub fn children(&self, i: u32) -> &[Ref] {
        match self.block(i) {
            Some(Block::Node(n)) => &n.children,
            _ => &[],
        }
    }
}
