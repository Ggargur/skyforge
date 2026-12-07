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
//!
//! # Dead actors
//!
//! A dead actor ([`ActorRecipe::dead`]) lies on its back where it is
//! placed: its draw is turned by [`dead_pose`] and posed once with the
//! first frame of its idle (arms down; the rest pose without a rig), and
//! never animated again. The original lies ragdolled: a corpse placed in
//! the editor carries the pose its ragdoll settled in (`ACHR` `XRGD`, on
//! 993 of the 1043 vanilla interior corpses), which is not read yet.
//! TODO(unverified): lying on the back, centred on the placement, and the
//! idle's first frame stand in for that pose.

use sky_hkx::graph::{ClipSample, MAX_CLIPS};
use sky_vfs::normalize_path;

use crate::material::texture_path;

/// One skinned NIF of an actor.
#[derive(Debug, Clone, PartialEq, Default)]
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

/// What animates an actor (see [`crate::anim`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorAnimation {
    /// The behavior project (e.g. `meshes/actors/character/defaultmale.hkx`):
    /// its character names the rig and the animations, its graph the
    /// idle.
    pub project: String,
}

/// The clips an AI-driven actor is posed with this frame: animations of
/// its behavior project at a time (seconds) and weight, as its graph
/// plays them (`sky_hkx::graph`). At most [`MAX_CLIPS`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClipMix {
    len: u8,
    clips: [ClipSample; MAX_CLIPS],
}

impl ClipMix {
    /// The first [`MAX_CLIPS`] of `clips`.
    pub fn new(clips: &[ClipSample]) -> ClipMix {
        let mut m = ClipMix::default();
        for (slot, c) in m.clips.iter_mut().zip(clips) {
            *slot = *c;
            m.len += 1;
        }
        m
    }

    pub fn clips(&self) -> &[ClipSample] {
        &self.clips[..usize::from(self.len)]
    }
}

/// Height (model units, before the actor's scale) around which a dead
/// actor is turned to lie down: about the pelvis, so the body lies
/// centred on its placement.
pub const DEAD_PIVOT: f32 = 64.0;
/// How far a lying body's spine is raised off the floor (model units):
/// about the depth of the back behind the spine.
pub const DEAD_LIFT: f32 = 12.0;

/// Model-space turn of a dead actor (see the module docs): the body, which
/// stands along +z facing +y, lies along -y facing up, its pelvis over
/// the placement and its back on the floor.
pub fn dead_pose() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, DEAD_PIVOT, DEAD_LIFT))
        * glam::Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2)
}

/// What an actor is made of.
#[derive(Debug, Clone, PartialEq, Default)]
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
    /// The actor is dead: drawn lying down, not animated (see
    /// [`dead_pose`]).
    pub dead: bool,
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
                project: normalize_path(&a.project),
            }),
            skin_tone: self.skin_tone,
            hair_color: self.hair_color,
            dead: self.dead,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn a_dead_actor_lies_on_its_back_centred_on_its_placement() {
        let m = dead_pose();
        let feet = m.transform_point3(Vec3::ZERO);
        let pelvis = m.transform_point3(Vec3::Z * DEAD_PIVOT);
        let head = m.transform_point3(Vec3::Z * 120.0);
        for p in [feet, pelvis, head] {
            assert!((p.z - DEAD_LIFT).abs() < 1e-3, "flat: {p}");
            assert!(p.x.abs() < 1e-3);
        }
        assert!(
            pelvis.truncate().length() < 1e-3,
            "pelvis over the placement"
        );
        assert!(feet.y > 0.0 && head.y < 0.0, "head where its back was");
        // The face (+y) looks up; the back (-y, a hand deep) is on the floor.
        let up = m.transform_vector3(Vec3::Y);
        assert!((up - Vec3::Z).length() < 1e-5, "{up}");
        let back = m.transform_point3(Vec3::new(0.0, -DEAD_LIFT, DEAD_PIVOT));
        assert!(back.z.abs() < 1e-3, "{back}");
    }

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
                project: "Meshes\\Actors\\Character\\DefaultMale.HKX".into(),
            }),
            skin_tone: Some([0.5, 0.4, 0.3]),
            hair_color: None,
            dead: true,
        };
        let n = r.normalized();
        let a = n.animation.as_ref().unwrap();
        assert_eq!(a.project, "meshes/actors/character/defaultmale.hkx");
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
