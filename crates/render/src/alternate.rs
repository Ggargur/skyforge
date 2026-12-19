//! Alternate textures: a base record's per-shape texture sets.
//!
//! A placed model may draw some of its shapes with other textures than its
//! NIF names: the base record's `MODS` (UESP "Mod File Format/MODS Field")
//! lists, per entry, a shape by its NIF name ("3D name") and by its place
//! among the model's shapes ("3D index", [`sky_nif::Nif::shape_blocks`]),
//! and the texture set (`TXST`) that replaces the shape's own. Vanilla uses
//! them to dress one rock or mountain mesh for many grounds:
//! `MountainTrim01RiverbedEdge01` draws `mountaintrim01.nif`'s `RockSkirt`
//! with `LandscapeRocks01` instead of the snow rocks of the NIF.
//!
//! The whole texture set is replaced: a slot the `TXST` leaves empty is
//! empty on the shape (the set is the shape's `BSShaderTextureSet`).
//!
//! The scene draws such an instance from a variant of its model: the
//! model's meshes with the swapped materials (see
//! [`crate::Scene::add_instances`]).

use crate::material::{Material, TextureSlots};

/// One shape's replacement texture set.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ShapeTextureSet {
    /// The shape's NIF name, as stored (matched case-insensitively).
    pub shape: String,
    /// The shape's place among the model's shapes ([`crate::model::ModelShape::index`]).
    pub index: u32,
    /// Texture paths by NIF texture slot (0 diffuse, 1 normal, 2 glow, 3
    /// height, 4 environment, 5 environment mask, 6 inner layer, 7
    /// backlight), normalised `textures/...`; the record's `TX00..TX07`
    /// in this order are TX00, TX01, TX03, TX04, TX05, TX02, TX06, TX07.
    pub textures: [Option<String>; 8],
    /// `TXST` flag "No Specular Map": the shape draws without specular.
    pub no_specular: bool,
}

impl ShapeTextureSet {
    /// Puts this set on `m`: every slot, the empty ones included.
    pub fn apply(&self, m: &mut Material) {
        let mut slots = TextureSlots::default();
        for (slot, path) in (0u8..).zip(&self.textures) {
            if let Some(p) = path {
                slots.set_slot(slot, p.clone());
            }
        }
        m.textures = slots;
        if self.no_specular {
            m.specular = false;
        }
    }
}

/// What an entry knows a shape of a model by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapeKey<'a> {
    /// The shape's NIF name.
    pub name: Option<&'a str>,
    /// Its 3D index ([`crate::model::ModelShape::index`]).
    pub index: u32,
    /// The names of the nodes above it, nearest first.
    pub nodes: &'a [String],
}

/// The alternate textures of one placed model, in record order (a later
/// entry for the same shape wins).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct AlternateTextures {
    pub sets: Vec<ShapeTextureSet>,
    /// A model played as an effect at each instance with these (an
    /// enchanted weapon's art object on the ground); it hangs from the
    /// instance, and goes with it.
    pub attach: Option<std::sync::Arc<str>>,
}

impl AlternateTextures {
    /// The key the scene keeps the variant of `model` with these textures
    /// under: the model, then every entry.
    pub fn variant_key(&self, model: &str) -> String {
        let mut key = format!("{model}#alt");
        for s in &self.sets {
            key.push_str(&format!("[{}@{}]", s.shape, s.index));
            for (slot, path) in (0..).zip(&s.textures) {
                if let Some(p) = path {
                    key.push_str(&format!("{slot}={p};"));
                }
            }
            if s.no_specular {
                key.push_str("!spec;");
            }
        }
        key
    }

    /// The set each of a model's shapes draws with; `None` keeps the
    /// shape's own textures.
    ///
    /// An entry takes the shapes of its name (case-insensitive), or, when
    /// no shape has the name, the shapes under the node of that name (the
    /// Dawnguard wayshrine portals name the node `PORTAL` over the shape
    /// `Portal:0`). When it takes several, the 3D index picks one (all of
    /// them if none is at it). An entry whose name nothing in the model
    /// has applies to none: the index alone does not pick a shape (in a
    /// mesh re-exported after the record was made it picks a stranger).
    pub fn assign<'a>(&'a self, shapes: &[ShapeKey<'_>]) -> Vec<Option<&'a ShapeTextureSet>> {
        let mut out = vec![None; shapes.len()];
        for set in &self.sets {
            let is = |n: &str| n.eq_ignore_ascii_case(&set.shape);
            let pick = |f: &dyn Fn(&ShapeKey<'_>) -> bool| -> Vec<usize> {
                (0..shapes.len()).filter(|&i| f(&shapes[i])).collect()
            };
            let mut named = pick(&|k| k.name.is_some_and(is));
            if named.is_empty() {
                named = pick(&|k| k.nodes.iter().any(|n| is(n)));
            }
            let at_index: Vec<usize> = named
                .iter()
                .copied()
                .filter(|&i| shapes[i].index == set.index)
                .collect();
            let targets = if named.len() > 1 && !at_index.is_empty() {
                at_index
            } else {
                named
            };
            for i in targets {
                out[i] = Some(set);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(shape: &str, index: u32, diffuse: &str) -> ShapeTextureSet {
        let mut textures: [Option<String>; 8] = Default::default();
        textures[0] = Some(diffuse.to_owned());
        textures[1] = Some(diffuse.replace(".dds", "_n.dds"));
        ShapeTextureSet {
            shape: shape.into(),
            index,
            textures,
            no_specular: false,
        }
    }

    fn keys<'a>(shapes: &[(Option<&'a str>, u32)]) -> Vec<ShapeKey<'a>> {
        shapes
            .iter()
            .map(|&(name, index)| ShapeKey {
                name,
                index,
                nodes: &[],
            })
            .collect()
    }

    /// `mountaintrim01.nif`: `MountainTrim01_Rocks` (0), `RockSkirt` (1),
    /// `MountainTrim01:4` (2), `MountainTrim01_Rocks:0 - L2_Rocks:0` (3).
    fn trim() -> Vec<ShapeKey<'static>> {
        keys(&[
            (Some("MountainTrim01_Rocks"), 0),
            (Some("RockSkirt"), 1),
            (Some("MountainTrim01:4"), 2),
            (Some("MountainTrim01_Rocks:0 - L2_Rocks:0"), 3),
        ])
    }

    /// `MountainTrim01RiverbedEdge01`: the skirt and the trim take their
    /// sets by name; the other shapes keep their own.
    #[test]
    fn entries_take_the_shapes_they_name() {
        let alt = AlternateTextures {
            sets: vec![
                set("RockSkirt", 1, "textures/landscape/rocks01.dds"),
                set(
                    "MountainTrim01:4",
                    2,
                    "textures/landscape/riverbededge01.dds",
                ),
            ],
            ..Default::default()
        };
        let got: Vec<Option<&str>> = alt
            .assign(&trim())
            .into_iter()
            .map(|s| s.map(|s| s.shape.as_str()))
            .collect();
        assert_eq!(
            got,
            [None, Some("RockSkirt"), Some("MountainTrim01:4"), None]
        );
    }

    /// Names match without regard to case; the exporter's `:n` suffix is
    /// part of the name (`RockPileM03:0` and `RockPileM03:8` are different
    /// shapes).
    #[test]
    fn names_match_whole_and_without_case() {
        let shapes = keys(&[
            (Some("RockPileM03:0"), 0),
            (Some("RockPileM03:8"), 1),
            (Some("RockPileM03:9"), 2),
        ]);
        let alt = AlternateTextures {
            sets: vec![set("rockpilem03:8", 1, "textures/a.dds")],
            ..Default::default()
        };
        let got = alt.assign(&shapes);
        assert!(got[0].is_none() && got[2].is_none());
        assert_eq!(got[1].unwrap().shape, "rockpilem03:8");
    }

    /// Shapes sharing a name: the 3D index picks one; an index that none
    /// of them has leaves the entry on all of them. An unknown name picks
    /// nothing, whatever its index.
    #[test]
    fn the_3d_index_picks_among_shapes_of_one_name() {
        let shapes = keys(&[(Some("Rock"), 0), (Some("Rock"), 1), (None, 2)]);
        let one = AlternateTextures {
            sets: vec![set("Rock", 1, "textures/a.dds")],
            ..Default::default()
        };
        let got = one.assign(&shapes);
        assert!(got[0].is_none() && got[1].is_some() && got[2].is_none());
        let stray = AlternateTextures {
            sets: vec![set("Rock", 7, "textures/a.dds")],
            ..Default::default()
        };
        assert!(stray.assign(&shapes)[..2].iter().all(Option::is_some));
        let unknown = AlternateTextures {
            sets: vec![set("Skirt", 2, "textures/a.dds")],
            ..Default::default()
        };
        assert!(unknown.assign(&shapes).iter().all(Option::is_none));
    }

    /// An entry naming a node takes the shapes under it, unless a shape
    /// has the name (`sewayshrineportal01.nif`: the node `PORTAL` over
    /// `Portal:0`).
    #[test]
    fn a_node_name_takes_the_shapes_under_it() {
        let portal = ["PORTAL".to_owned(), "SEWayShrinePortal01".to_owned()];
        let root = ["SEWayShrinePortal01".to_owned()];
        let shapes = [
            ShapeKey {
                name: Some("Portal:0"),
                index: 0,
                nodes: &portal,
            },
            ShapeKey {
                name: Some("Refraction"),
                index: 1,
                nodes: &root,
            },
        ];
        let alt = AlternateTextures {
            sets: vec![set("PORTAL", 0, "textures/blue.dds")],
            ..Default::default()
        };
        let got = alt.assign(&shapes);
        assert!(got[0].is_some() && got[1].is_none());
        // A shape of the name wins over the node.
        let named = [
            shapes[0],
            ShapeKey {
                name: Some("portal"),
                ..shapes[1]
            },
        ];
        let got = alt.assign(&named);
        assert!(got[0].is_none() && got[1].is_some());
    }

    /// A later entry for the same shape wins.
    #[test]
    fn later_entries_win() {
        let alt = AlternateTextures {
            sets: vec![
                set("RockSkirt", 1, "textures/a.dds"),
                set("RockSkirt", 1, "textures/b.dds"),
            ],
            ..Default::default()
        };
        let got = alt.assign(&trim());
        assert_eq!(
            got[1].unwrap().textures[0].as_deref(),
            Some("textures/b.dds")
        );
    }

    /// The set replaces every slot, emptying those it leaves empty; "No
    /// Specular Map" turns specular off. Other material state stays.
    #[test]
    fn a_set_replaces_the_whole_texture_set() {
        let mut m = Material {
            specular: true,
            decal: true,
            vertex_alpha: true,
            ..Material::default()
        };
        m.textures.diffuse = Some("textures/landscape/snowrocks01.dds".into());
        m.textures.normal = Some("textures/landscape/snowrocks01_n.dds".into());
        m.textures.envmap = Some("textures/cubemaps/ice.dds".into());
        let mut s = set("RockSkirt", 1, "textures/landscape/rocks01.dds");
        s.apply(&mut m);
        assert_eq!(
            m.textures.diffuse.as_deref(),
            Some("textures/landscape/rocks01.dds")
        );
        assert_eq!(
            m.textures.normal.as_deref(),
            Some("textures/landscape/rocks01_n.dds")
        );
        assert_eq!(
            m.textures.envmap, None,
            "a slot the set leaves empty is empty"
        );
        assert!(m.specular && m.decal && m.vertex_alpha);
        s.no_specular = true;
        s.textures[7] = Some("textures/b.dds".into());
        s.apply(&mut m);
        assert!(!m.specular);
        assert_eq!(m.textures.backlight.as_deref(), Some("textures/b.dds"));
    }

    /// The shape keeps its shader type, so a set's cube map, mask and
    /// height map are reflected and offset by as the base shape's type
    /// says; a set without them turns the effect off.
    #[test]
    fn a_set_feeds_the_shader_types_envmap_and_height_slots() {
        use crate::material::{Parallax, SHADER_ENVMAP, SHADER_PARALLAX};
        let mut s = set("Blade", 0, "textures/weapons/steel.dds");
        s.textures[4] = Some("textures/cubemaps/shinydull_e.dds".into());
        s.textures[5] = Some("textures/weapons/steel_m.dds".into());
        let mut m = Material {
            shader_type: SHADER_ENVMAP,
            envmap_scale: 1.0,
            ..Material::default()
        };
        s.apply(&mut m);
        assert_eq!(
            m.env_map(),
            Some((
                "textures/cubemaps/shinydull_e.dds",
                Some("textures/weapons/steel_m.dds")
            ))
        );
        let plain = set("Blade", 0, "textures/weapons/iron.dds");
        plain.apply(&mut m);
        assert_eq!(m.env_map(), None, "the set drops the cube map");

        let mut wall = Material {
            shader_type: SHADER_PARALLAX,
            ..Material::default()
        };
        let mut s = set("Wall", 0, "textures/dungeons/wall.dds");
        s.textures[3] = Some("textures/dungeons/wall_p.dds".into());
        s.apply(&mut wall);
        assert_eq!(wall.parallax(), Some(Parallax::Offset));
        assert_eq!(wall.height_texture(), Some("textures/dungeons/wall_p.dds"));
    }

    /// Variant keys tell the model and every replacement apart.
    #[test]
    fn variant_keys_name_model_and_sets() {
        let a = AlternateTextures {
            sets: vec![set("RockSkirt", 1, "textures/a.dds")],
            ..Default::default()
        };
        let k = a.variant_key("meshes/landscape/mountains/mountaintrim01.nif");
        assert!(
            k.starts_with("meshes/landscape/mountains/mountaintrim01.nif#"),
            "{k}"
        );
        assert!(
            k.contains("RockSkirt") && k.contains("textures/a.dds"),
            "{k}"
        );
        let mut b = a.clone();
        b.sets[0].index = 2;
        assert_ne!(b.variant_key("m"), a.variant_key("m"));
        let mut c = a.clone();
        c.sets[0].no_specular = true;
        assert_ne!(c.variant_key("m"), a.variant_key("m"));
        assert_ne!(a.variant_key("m"), a.variant_key("n"));
    }
}
