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

use crate::material::texture_path;

/// One skinned NIF of an actor.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorPart {
    /// `meshes/...` path.
    pub model: String,
    /// Biped slots (bit `n` is slot `30 + n`) whose partitions are hidden.
    pub hidden_slots: u32,
    /// Morph between the `_0`/`_1` variants by [`ActorRecipe::weight`].
    pub weighted: bool,
    /// Texture replacements `(NIF texture slot 0..=7, path)`: the part
    /// draws with these in place of its NIF's textures (head parts with a
    /// texture set).
    pub textures: Vec<(u8, String)>,
    /// Texture replacements for the shapes of one name (an armor addon's
    /// alternate textures, `MO2S`): `(shape name, replacements)`. A
    /// trailing `:n` on the name (the nth shape of that name, as the CK
    /// writes it) is ignored.
    pub shape_textures: Vec<(String, Vec<(u8, String)>)>,
}

/// A shape name without the CK's `:n` suffix.
fn base_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((base, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => name,
    }
}

impl ActorPart {
    /// Key of the textured variant of this part's model; `None` without
    /// replacements (the plain model is drawn).
    pub fn variant_key(&self) -> Option<String> {
        if self.textures.is_empty() && self.shape_textures.is_empty() {
            return None;
        }
        let mut key = format!("{}#", self.model);
        for (slot, path) in &self.textures {
            key.push_str(&format!("{slot}={path};"));
        }
        for (shape, textures) in &self.shape_textures {
            key.push_str(&format!("[{shape}]"));
            for (slot, path) in textures {
                key.push_str(&format!("{slot}={path};"));
            }
        }
        Some(key)
    }

    /// The replacements for a shape named `shape`: the whole part's, then
    /// those its name has.
    pub fn textures_for<'a>(
        &'a self,
        shape: Option<&'a str>,
    ) -> impl Iterator<Item = &'a (u8, String)> + 'a {
        let named = self
            .shape_textures
            .iter()
            .filter(move |(name, _)| shape.is_some_and(|s| base_name(s) == base_name(name)));
        self.textures
            .iter()
            .chain(named.flat_map(|(_, t)| t.iter()))
    }
}

/// The Havok files that animate an actor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorAnimation {
    /// The rig: `skeleton.hkx` of the actor's behavior project.
    pub skeleton: String,
    /// The idle played in a loop.
    pub idle: String,
    /// Forward walk and run clips, blended in by [`LocomotionPose`] when
    /// the actor is driven ([`crate::Scene::set_actor_motion`]).
    pub walk: Option<String>,
    pub run: Option<String>,
    /// Clips held in place of the others while the actor uses furniture
    /// (sitting, sleeping, leaning): [`LocomotionPose::pose`] picks one.
    pub poses: Vec<String>,
}

/// The clips an AI-driven actor is posed with this frame: clip times in
/// seconds (unwrapped: each is wrapped by its clip's length) and the
/// weights of idle, walk and run (summing to 1). See [`crate::anim`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LocomotionPose {
    pub idle_time: f64,
    pub walk_time: f64,
    pub run_time: f64,
    pub weights: [f32; 3],
    /// One of [`ActorAnimation::poses`] played alone at a time (seconds,
    /// unwrapped), when the rig has it.
    pub pose: Option<(u8, f64)>,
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
    /// The NPC's skin tone (RGB 0..=1, gamma-encoded): applied to skin
    /// shapes (see [`crate::skin`]).
    pub skin_tone: Option<[f32; 3]>,
    /// Hair colour for hair, beard and eyebrow shapes; `None` keeps the
    /// colour their NIF carries (FaceGen heads bake it in).
    pub hair_color: Option<[f32; 3]>,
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
                    textures: p
                        .textures
                        .iter()
                        .filter_map(|(slot, t)| Some((*slot, texture_path(t)?)))
                        .collect(),
                    shape_textures: p
                        .shape_textures
                        .iter()
                        .map(|(name, list)| {
                            let list = list
                                .iter()
                                .filter_map(|(slot, t)| Some((*slot, texture_path(t)?)))
                                .collect();
                            (name.clone(), list)
                        })
                        .collect(),
                    ..p.clone()
                })
                .collect(),
            weight: self.weight,
            animation: self.animation.as_ref().map(|a| ActorAnimation {
                skeleton: normalize_path(&a.skeleton),
                idle: normalize_path(&a.idle),
                walk: a.walk.as_deref().map(normalize_path),
                run: a.run.as_deref().map(normalize_path),
                poses: a.poses.iter().map(|p| normalize_path(p)).collect(),
            }),
            skin_tone: self.skin_tone,
            hair_color: self.hair_color,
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
                textures: vec![(0, "Actors\\Character\\Eyes\\EyeBlue.dds".into())],
                shape_textures: vec![("Cloak".into(), vec![(0, "Armor\\W.dds".into())])],
            }],
            weight: 0.5,
            animation: Some(ActorAnimation {
                skeleton: "Meshes\\Actors\\Skeleton.HKX".into(),
                idle: "meshes\\MT_Idle.hkx".into(),
                walk: Some("Meshes\\MT_WalkForward.hkx".into()),
                run: None,
                poses: vec!["Meshes\\Chair.HKX".into()],
            }),
            skin_tone: Some([0.5, 0.4, 0.3]),
            hair_color: None,
        };
        let n = r.normalized();
        let a = n.animation.as_ref().unwrap();
        assert_eq!(a.skeleton, "meshes/actors/skeleton.hkx");
        assert_eq!(a.idle, "meshes/mt_idle.hkx");
        assert_eq!(a.walk.as_deref(), Some("meshes/mt_walkforward.hkx"));
        assert_eq!(a.poses, ["meshes/chair.hkx"]);
        assert_eq!(n.skeleton, "meshes/actors/skeleton.nif");
        assert_eq!(n.parts[0].model, "meshes/a_1.nif");
        assert_eq!(n.parts[0].hidden_slots, 4);
        assert_eq!(
            n.parts[0].textures,
            [(0, "textures/actors/character/eyes/eyeblue.dds".to_owned())]
        );
        assert_eq!(
            n.parts[0].shape_textures,
            [(
                "Cloak".to_owned(),
                vec![(0, "textures/armor/w.dds".to_owned())]
            )]
        );
        assert_eq!(n.skin_tone, Some([0.5, 0.4, 0.3]));
    }

    #[test]
    fn variant_keys_name_the_replacements() {
        let mut p = ActorPart {
            model: "meshes/head.nif".into(),
            hidden_slots: 0,
            weighted: false,
            textures: Vec::new(),
            shape_textures: Vec::new(),
        };
        assert_eq!(p.variant_key(), None);
        p.textures = vec![(0, "textures/a.dds".into()), (7, "textures/b.dds".into())];
        let k = p.variant_key().unwrap();
        assert_eq!(k, "meshes/head.nif#0=textures/a.dds;7=textures/b.dds;");
        p.textures[1].1 = "textures/c.dds".into();
        assert_ne!(
            p.variant_key().unwrap(),
            k,
            "different textures, different key"
        );
    }

    /// Alternate textures replace those of the shapes of one name (the
    /// CK's `:n` suffix names the nth of that name).
    #[test]
    fn shape_textures_apply_to_the_shapes_they_name() {
        let mut p = ActorPart {
            model: "meshes/cuirass_1.nif".into(),
            hidden_slots: 0,
            weighted: true,
            textures: Vec::new(),
            shape_textures: Vec::new(),
        };
        assert_eq!(p.variant_key(), None);
        p.shape_textures = vec![
            ("StormCloak".into(), vec![(0, "textures/w.dds".into())]),
            ("HelmetGO:0".into(), vec![(1, "textures/h_n.dds".into())]),
        ];
        let k = p.variant_key().expect("a variant");
        assert!(
            k.contains("StormCloak") && k.contains("textures/w.dds"),
            "{k}"
        );
        let of =
            |p: &ActorPart, name: Option<&str>| p.textures_for(name).cloned().collect::<Vec<_>>();
        assert_eq!(
            of(&p, Some("StormCloak")),
            [(0, "textures/w.dds".to_owned())]
        );
        assert_eq!(
            of(&p, Some("HelmetGO")),
            [(1, "textures/h_n.dds".to_owned())]
        );
        assert!(of(&p, Some("Belt")).is_empty());
        assert!(of(&p, None).is_empty());
        // The whole part's come first.
        p.textures = vec![(7, "textures/s.dds".into())];
        assert_eq!(
            of(&p, Some("StormCloak")),
            [
                (7, "textures/s.dds".to_owned()),
                (0, "textures/w.dds".to_owned())
            ]
        );
    }
}
