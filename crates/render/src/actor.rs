//! Actors: a skeleton plus skinned parts, drawn in the skeleton's rest
//! pose (see [`crate::skin`] for the binding rules).
//!
//! An [`Instance`](crate::Instance) with an [`ActorRecipe`] is an actor;
//! its `model` string is then only the key the caller adds and removes it
//! by. The [`Scene`](crate::Scene) loads the skeleton and the part NIFs on
//! its workers (parts are shared between actors through the model cache,
//! the weight sibling of each skinned part is read with it), and once a
//! skeleton and a part are resident builds that part's bone palettes; the
//! frame only copies the finished draws.

use sky_vfs::normalize_path;

/// One skinned NIF of an actor.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorPart {
    /// `meshes/...` path.
    pub model: String,
    /// Biped slots (bit `n` is slot `30 + n`) whose partitions are hidden.
    pub hidden_slots: u32,
    /// Morph between the `_0`/`_1` variants by [`ActorRecipe::weight`].
    pub weighted: bool,
}

/// What an actor is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorRecipe {
    /// Skeleton NIF path.
    pub skeleton: String,
    pub parts: Vec<ActorPart>,
    /// Body weight, 0..=1.
    pub weight: f32,
}

impl ActorRecipe {
    /// The same recipe with every path normalised like the asset caches'
    /// keys.
    pub fn normalized(&self) -> ActorRecipe {
        ActorRecipe {
            skeleton: normalize_path(&self.skeleton),
            parts: self
                .parts
                .iter()
                .map(|p| ActorPart {
                    model: normalize_path(&p.model),
                    ..p.clone()
                })
                .collect(),
            weight: self.weight,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_lowercases_paths() {
        let r = ActorRecipe {
            skeleton: "Meshes\\Actors\\Skeleton.NIF".into(),
            parts: vec![ActorPart {
                model: "meshes\\A_1.nif".into(),
                hidden_slots: 4,
                weighted: true,
            }],
            weight: 0.5,
        };
        let n = r.normalized();
        assert_eq!(n.skeleton, "meshes/actors/skeleton.nif");
        assert_eq!(n.parts[0].model, "meshes/a_1.nif");
        assert_eq!(n.parts[0].hidden_slots, 4);
    }
}
