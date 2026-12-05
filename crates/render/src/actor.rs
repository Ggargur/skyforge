//! Actors: a skeleton plus skinned parts, posed by an idle animation (see
//! [`crate::anim`]) or drawn in the skeleton's rest pose (see
//! [`crate::skin`] for the binding rules).
//!
//! An [`Instance`](crate::Instance) with an [`ActorRecipe`] is an actor;
//! its `model` string is then only the key the caller adds and removes it
//! by. The [`Scene`](crate::Scene) loads the skeleton and the part NIFs on
//! its workers (parts are shared between actors through the model cache,
//! the weight sibling of each skinned part is read with it), and once a
//! skeleton and a part are resident builds that part's bone palettes; the
//! frame only copies the finished draws and, for animated actors, poses
//! the skeleton and rewrites the palette ([`crate::Scene::set_animation_time`]).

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

/// The Havok files that animate an actor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorAnimation {
    /// The rig: `skeleton.hkx` of the actor's behavior project.
    pub skeleton: String,
    /// The idle played in a loop.
    pub idle: String,
}

/// What an actor is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorRecipe {
    /// Skeleton NIF path.
    pub skeleton: String,
    pub parts: Vec<ActorPart>,
    /// Body weight, 0..=1.
    pub weight: f32,
    /// `None`: the rest pose.
    pub animation: Option<ActorAnimation>,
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
            animation: self.animation.as_ref().map(|a| ActorAnimation {
                skeleton: normalize_path(&a.skeleton),
                idle: normalize_path(&a.idle),
            }),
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
            animation: Some(ActorAnimation {
                skeleton: "Meshes\\Actors\\Skeleton.HKX".into(),
                idle: "meshes\\MT_Idle.hkx".into(),
            }),
        };
        let n = r.normalized();
        let a = n.animation.as_ref().unwrap();
        assert_eq!(a.skeleton, "meshes/actors/skeleton.hkx");
        assert_eq!(a.idle, "meshes/mt_idle.hkx");
        assert_eq!(n.skeleton, "meshes/actors/skeleton.nif");
        assert_eq!(n.parts[0].model, "meshes/a_1.nif");
        assert_eq!(n.parts[0].hidden_slots, 4);
    }
}
