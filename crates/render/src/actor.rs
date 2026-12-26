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
    /// `meshes/...` path; after [`ActorRecipe::normalized`], the key the
    /// part loads under (a morph key for a morphed part, see
    /// [`parse_morph_key`]).
    pub model: String,
    /// Biped slots (bit `n` is slot `30 + n`) whose partitions are hidden.
    pub hidden_slots: u32,
    /// Morph between the `_0`/`_1` variants by [`ActorRecipe::weight`].
    pub weighted: bool,
    /// A part of the head (the FaceGen head, a head part, a severed
    /// head's blood cap): its shapes without dismemberment partitions go
    /// with the head when it is cut off ([`ActorRecipe::decapitated`]).
    pub head: bool,
    /// Texture replacements `(NIF texture slot 0..=7, path)`: the part
    /// draws with these in place of its NIF's textures (head parts with a
    /// texture set).
    pub textures: Vec<(u8, String)>,
    /// Texture replacements for the shapes of one name (an armor addon's
    /// alternate textures, `MO2S`): `(shape name, replacements)`. A
    /// trailing `:n` on the name (the nth shape of that name, as the CK
    /// writes it) is ignored.
    pub shape_textures: Vec<(String, Vec<(u8, String)>)>,
    /// Morphs added to the part's vertices before it is drawn (a head
    /// part built from morph files; see `sky_tri`).
    pub morphs: Vec<PartMorph>,
    /// Key of the textured variant ([`ActorPart::variant_key`]), worked
    /// out by [`ActorRecipe::normalized`] so the scene does not rebuild it
    /// every frame.
    pub variant: Option<String>,
    /// A weapon: the skeleton nodes it hangs from sheathed and drawn
    /// (its scabbard stays sheathed; see [`crate::Scene::set_actor_weapon_drawn`]).
    pub attach: Option<WeaponAttach>,
    /// Ammunition: see [`Ammunition`].
    pub ammo: Option<Ammunition>,
    /// A shield: the weapons that take both hands (bit `n`: the one of
    /// [`WeaponAttach::slot`] `n`). While one of them is in hand the part
    /// is not drawn.
    pub stowed_for: u8,
}

/// What an ammunition model holds: its quiver, which hangs on the
/// skeleton's `QUIVER`, and outside the model's `ArrowQuiver` node one
/// arrow or bolt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ammunition {
    /// The single arrow is on `WEAPON` while the bow is in hand and the
    /// pose has it on the string ([`ClipMix::nocked`]): the bow clips
    /// move that node to where the arrow's point is.
    Arrows,
    /// The single one is not drawn: arrows with no bow for them (beside a
    /// crossbow, say, whose graph has something on it when equipped), and
    /// bolts. TODO(unverified): where the original puts a bolt on a
    /// crossbow. `WEAPON` carries the crossbow there, and neither the
    /// crossbow's model nor the skeleton has a node for it.
    QuiverOnly,
}

/// Where a weapon hangs: lowercase skeleton node names.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WeaponAttach {
    /// On the body (`WeaponSword`, `WeaponBack`, ...).
    pub sheathed: String,
    /// In the hand (`WEAPON`; a bow's `SHIELD`, the left hand).
    pub drawn: String,
    /// Which of the actor's weapons it is: 0 its melee weapon, 1 its bow
    /// or crossbow (see [`crate::Scene::set_actor_weapon_drawn`]).
    pub slot: u8,
}

impl WeaponAttach {
    /// The vanilla skeleton's nodes for a `WEAP` animation type (1 sword,
    /// 2 dagger, 3 axe, 4 mace, 5 and 6 two-handed, 7 bow, 8 staff, 9
    /// crossbow); None for anything else (hand to hand). A bow is held in
    /// the left hand. TODO: vanilla weapon models name their sheath node
    /// in a `Prn` extra data, which would be the data-driven source (worn
    /// models hang by theirs, [`crate::Model::hangs_from`]).
    /// The left hand's node is `SHIELD` (seen in the rendered draw pose).
    pub fn for_animation_type(animation_type: u8) -> Option<WeaponAttach> {
        let sheathed = match animation_type {
            1 => "weaponsword",
            2 => "weapondagger",
            3 => "weaponaxe",
            4 => "weaponmace",
            5 | 6 => "weaponback",
            8 => "weaponstaff",
            7 | 9 => "weaponbow",
            _ => return None,
        };
        Some(WeaponAttach {
            sheathed: sheathed.to_owned(),
            drawn: if animation_type == 7 {
                "shield"
            } else {
                "weapon"
            }
            .to_owned(),
            slot: u8::from(matches!(animation_type, 7 | 9)),
        })
    }

    /// A one-handed weapon (1 to 4) in the left hand: drawn on `SHIELD`
    /// (the left hand's node), not shown sheathed: the vanilla skeleton
    /// has no left sheath and the game draws none ([`Self::sheathed`] is
    /// empty). Drawn with the melee weapon (slot 0).
    pub fn left_hand(animation_type: u8) -> Option<WeaponAttach> {
        (1..=4).contains(&animation_type).then(|| WeaponAttach {
            sheathed: String::new(),
            drawn: "shield".to_owned(),
            slot: 0,
        })
    }

    /// Shown only in the hand ([`Self::left_hand`]).
    pub fn hidden_sheathed(&self) -> bool {
        self.sheathed.is_empty()
    }

    /// The node a shape of the weapon hangs from.
    pub fn node(&self, scabbard: bool, drawn: bool) -> &str {
        if drawn && !scabbard {
            &self.drawn
        } else {
            &self.sheathed
        }
    }
}

/// Named morphs of one `.tri` file at their weights.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PartMorph {
    /// `meshes/...` path of the morph file.
    pub tri: String,
    /// `(morph name, weight)`.
    pub weights: Vec<(String, f32)>,
}

/// Separates the model of a morph key from its morphs.
const MORPH_MARK: &str = "#morph";

/// Characters escaped (as `%xx`, lowercase hex) in the parts of a morph
/// key: its delimiters, the escape itself, and the path separators that
/// normalising would rewrite.
const KEY_ESCAPED: &[char] = &['#', ':', ';', ',', '=', '%', '/', '\\'];

/// `s` with the key delimiters escaped; `/` stays when `path` (paths are
/// normalised already).
fn escape_key(s: &str, path: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if KEY_ESCAPED.contains(&c) && !(path && c == '/') {
            out.push_str(&format!("%{:02x}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

fn unescape_key(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '%' {
            let hex: String = chars.by_ref().take(2).collect();
            out.push(char::from(u8::from_str_radix(&hex, 16).ok()?));
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// The key a part with `morphs` loads under: the model, then each file
/// with its `name=weight` pairs (`{model}#morph{tri}:{name}={w},...;`),
/// delimiters inside paths and names escaped as `%xx`.
pub fn morph_key(model: &str, morphs: &[PartMorph]) -> String {
    let mut key = format!("{}{MORPH_MARK}", escape_key(model, true));
    for m in morphs {
        key.push_str(&escape_key(&m.tri, true));
        key.push(':');
        for (i, (name, w)) in m.weights.iter().enumerate() {
            if i > 0 {
                key.push(',');
            }
            key.push_str(&format!("{}={w}", escape_key(name, false)));
        }
        key.push(';');
    }
    key
}

/// The model and the morphs of a [`morph_key`]; `None` for any other key.
pub fn parse_morph_key(key: &str) -> Option<(String, Vec<PartMorph>)> {
    let (model, rest) = key.split_once(MORPH_MARK)?;
    let mut out = Vec::new();
    for file in rest.split(';').filter(|f| !f.is_empty()) {
        let (tri, list) = file.split_once(':')?;
        let mut weights = Vec::new();
        for pair in list.split(',').filter(|p| !p.is_empty()) {
            let (name, w) = pair.split_once('=')?;
            weights.push((unescape_key(name)?, w.parse().ok()?));
        }
        out.push(PartMorph {
            tri: unescape_key(tri)?,
            weights,
        });
    }
    Some((unescape_key(model)?, out))
}

/// A shape name without the CK's `:n` suffix.
fn base_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((base, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => name,
    }
}

impl ActorPart {
    /// The key the part loads under: its normalised model, or for a
    /// morphed part the morph key (as [`ActorRecipe::normalized`] sets it).
    pub fn load_key(&self) -> String {
        self.key_for(&self.normalized_morphs())
    }

    fn normalized_morphs(&self) -> Vec<PartMorph> {
        self.morphs
            .iter()
            .map(|m| PartMorph {
                tri: normalize_path(&m.tri),
                weights: m
                    .weights
                    .iter()
                    .map(|(n, w)| (n.to_ascii_lowercase(), *w))
                    .collect(),
            })
            .collect()
    }

    fn key_for(&self, morphs: &[PartMorph]) -> String {
        // An already normalised morph key keeps its model.
        let model = match parse_morph_key(&self.model) {
            Some((m, _)) => normalize_path(&m),
            None => normalize_path(&self.model),
        };
        if morphs.is_empty() {
            model
        } else {
            morph_key(&model, morphs)
        }
    }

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
///
/// A paired animation (`sky_hkx::paired`) poses the actor by its side of
/// the pair: the second character's tracks (`2_...`) when it is the one
/// acted on ([`ClipMix::with_support`]), else the first's.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClipMix {
    len: u8,
    clips: [ClipSample; MAX_CLIPS],
    support: bool,
    nocked: bool,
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

    /// The same clips, the actor playing the second character's side of
    /// a paired animation (`support`) or the first's.
    pub fn with_support(self, support: bool) -> ClipMix {
        ClipMix { support, ..self }
    }

    /// Whether the actor plays the second character's side of a pair.
    pub fn support(&self) -> bool {
        self.support
    }

    /// The same clips, with an arrow or bolt on the bow or not
    /// ([`Ammunition`]).
    pub fn with_nocked(self, nocked: bool) -> ClipMix {
        ClipMix { nocked, ..self }
    }

    /// Whether an arrow or bolt is on the bow.
    pub fn nocked(&self) -> bool {
        self.nocked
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
    /// The base morph files (`meshes/...` `.tri`) of its head parts: what
    /// its face moves with ([`crate::Scene::set_actor_face`]).
    pub face_tris: Vec<String>,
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
    /// The head is cut off: the partitions that go with it
    /// ([`crate::skin::severed_with_head`]) and the head parts' other
    /// shapes are drawn where the severed head is
    /// ([`crate::Scene::set_severed_head`]), the rest where the body is;
    /// [`ActorRecipe::beheaded`] is drawn too.
    pub decapitated: bool,
    /// The parts a beheading adds: the blood caps of the neck and of the
    /// severed head (the race's decapitation armor). Drawn only when
    /// [`ActorRecipe::decapitated`] ([`ActorRecipe::normalized`] moves
    /// them into `parts` then).
    pub beheaded: Vec<ActorPart>,
    /// The first person view model: drawn after the world in its own
    /// depth range with its own field of view
    /// ([`crate::Renderer::set_view_model_fov`]), so it never goes into a
    /// wall. One actor at a time is the view model.
    pub view_model: bool,
    /// A corpse placed dead with a ragdoll pose (`XRGD`): each body's
    /// offset (game units) and turn from its parent body, the first from
    /// the placement. The physics starts the ragdoll from it.
    pub placed_pose: Option<std::sync::Arc<[(glam::Vec3, glam::Quat)]>>,
}

/// Bones of an actor by name: world transforms (game units) of the
/// bones `names` lists (lowercase), in its order. The names are shared
/// between frames, so a pose that moves allocates no strings: the scene
/// matches them to its skeleton's nodes once per name list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BonePose {
    pub names: std::sync::Arc<[String]>,
    pub bones: Vec<glam::Mat4>,
}

impl BonePose {
    /// The transform of the bone `name` (lowercase), if listed.
    pub fn get(&self, name: &str) -> Option<glam::Mat4> {
        let i = self.names.iter().position(|n| n == name)?;
        self.bones.get(i).copied()
    }
}

impl ActorRecipe {
    /// The same recipe with every path normalised like the asset caches'
    /// keys.
    pub fn normalized(&self) -> ActorRecipe {
        let beheaded = if self.decapitated {
            &self.beheaded[..]
        } else {
            &[]
        };
        ActorRecipe {
            skeleton: normalize_path(&self.skeleton),
            parts: self
                .parts
                .iter()
                .chain(beheaded)
                .map(|p| {
                    let morphs = p.normalized_morphs();
                    let model = p.key_for(&morphs);
                    let mut part = ActorPart {
                        model,
                        morphs,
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
                    };
                    part.variant = part.variant_key();
                    part
                })
                .collect(),
            face_tris: self.face_tris.iter().map(|t| normalize_path(t)).collect(),
            weight: self.weight,
            animation: self.animation.as_ref().map(|a| ActorAnimation {
                project: normalize_path(&a.project),
            }),
            skin_tone: self.skin_tone,
            hair_color: self.hair_color,
            dead: self.dead,
            view_model: self.view_model,
            decapitated: self.decapitated,
            beheaded: if self.decapitated {
                Vec::new()
            } else {
                self.beheaded.clone()
            },
            placed_pose: self.placed_pose.clone(),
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
                ..ActorPart::default()
            }],
            face_tris: vec!["Meshes\\Actors\\Head.TRI".into()],
            weight: 0.5,
            animation: Some(ActorAnimation {
                project: "Meshes\\Actors\\Character\\DefaultMale.HKX".into(),
            }),
            skin_tone: Some([0.5, 0.4, 0.3]),
            hair_color: None,
            dead: true,
            decapitated: false,
            beheaded: Vec::new(),
            view_model: true,
            placed_pose: None,
        };
        let n = r.normalized();
        let a = n.animation.as_ref().unwrap();
        assert_eq!(a.project, "meshes/actors/character/defaultmale.hkx");
        assert_eq!(n.skeleton, "meshes/actors/skeleton.nif");
        assert_eq!(n.face_tris, ["meshes/actors/head.tri"]);
        assert!(n.view_model, "kept");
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

    fn morphed(model: &str, nose: f32) -> ActorPart {
        ActorPart {
            model: model.into(),
            morphs: vec![
                PartMorph {
                    tri: "Meshes\\Head Races.tri".into(),
                    weights: vec![("NordRace".into(), 1.0)],
                },
                PartMorph {
                    tri: "meshes/headchargen.tri".into(),
                    weights: vec![("NoseLong".into(), nose), ("EyesType16".into(), 1.0)],
                },
            ],
            ..ActorPart::default()
        }
    }

    fn recipe(parts: Vec<ActorPart>) -> ActorRecipe {
        ActorRecipe {
            skeleton: "meshes/skeleton.nif".into(),
            parts,
            face_tris: Vec::new(),
            weight: 0.0,
            animation: None,
            skin_tone: None,
            hair_color: None,
            dead: false,
            decapitated: false,
            beheaded: Vec::new(),
            view_model: false,
            placed_pose: None,
        }
    }

    /// A morphed part loads under a key naming its morphs: two NPCs with
    /// one head part and different faces get different models.
    #[test]
    fn morphed_parts_load_under_a_key_naming_their_morphs() {
        let n = recipe(vec![
            morphed("Meshes\\Head.nif", 0.5),
            morphed("meshes/head.nif", 0.25),
            ActorPart {
                model: "meshes/head.nif".into(),
                ..ActorPart::default()
            },
        ])
        .normalized();
        let keys: Vec<&str> = n.parts.iter().map(|p| p.model.as_str()).collect();
        assert_ne!(keys[0], keys[1]);
        assert_eq!(keys[2], "meshes/head.nif", "no morphs, the plain model");
        let (model, files) = parse_morph_key(keys[0]).expect("a morph key");
        assert_eq!(model, "meshes/head.nif");
        assert_eq!(
            files,
            [
                PartMorph {
                    tri: "meshes/head races.tri".into(),
                    weights: vec![("nordrace".into(), 1.0)],
                },
                PartMorph {
                    tri: "meshes/headchargen.tri".into(),
                    weights: vec![("noselong".into(), 0.5), ("eyestype16".into(), 1.0)],
                },
            ]
        );
        // Keys are normalised paths (prefetch lists normalise theirs).
        assert_eq!(normalize_path(keys[0]), keys[0]);
        assert_eq!(parse_morph_key("meshes/head.nif"), None);
        // Normalising twice keeps the key.
        assert_eq!(n.normalized().parts[0].model, n.parts[0].model);
    }

    /// Delimiters in paths and morph names are escaped: the key still
    /// parses back to the same morphs and survives normalising.
    #[test]
    fn morph_keys_escape_their_delimiters() {
        let odd = "a#b:c;d,e=f%g/h\\i";
        let part = ActorPart {
            model: "meshes/odd#morph;head.nif".into(),
            morphs: vec![PartMorph {
                tri: "meshes/odd:a,b=c;.tri".into(),
                weights: vec![(odd.into(), -0.5), ("plain".into(), 1.0)],
            }],
            ..ActorPart::default()
        };
        let n = recipe(vec![part]).normalized();
        let key = &n.parts[0].model;
        assert_eq!(&normalize_path(key), key);
        let (model, files) = parse_morph_key(key).expect("a morph key");
        assert_eq!(model, "meshes/odd#morph;head.nif");
        assert_eq!(
            files,
            [PartMorph {
                tri: "meshes/odd:a,b=c;.tri".into(),
                weights: vec![(odd.to_ascii_lowercase(), -0.5), ("plain".into(), 1.0)],
            }]
        );
        assert_eq!(n.normalized().parts[0].model, *key);
    }

    /// A part's load key alone matches what `normalized` gives it.
    #[test]
    fn a_parts_load_key_is_its_normalized_model() {
        let r = recipe(vec![
            morphed("Meshes\\Head.nif", 0.5),
            ActorPart {
                model: "Meshes\\Hair.nif".into(),
                ..ActorPart::default()
            },
        ]);
        let n = r.normalized();
        for (p, np) in r.parts.iter().zip(&n.parts) {
            assert_eq!(p.load_key(), np.model);
            assert_eq!(np.load_key(), np.model, "normalised twice");
        }
    }

    /// The textured variant key is worked out once, by `normalized`.
    #[test]
    fn normalized_parts_carry_their_variant_key() {
        let mut p = morphed("meshes/head.nif", 0.5);
        p.textures = vec![(0, "textures/a.dds".into())];
        let n = recipe(vec![p]).normalized();
        let v = n.parts[0].variant.clone().expect("textured");
        assert!(v.starts_with(&n.parts[0].model), "{v}");
        assert_eq!(n.parts[0].variant_key().as_ref(), Some(&v));
    }

    #[test]
    fn variant_keys_name_the_replacements() {
        let mut p = ActorPart {
            model: "meshes/head.nif".into(),
            hidden_slots: 0,
            weighted: false,
            textures: Vec::new(),
            shape_textures: Vec::new(),
            ..ActorPart::default()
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
            ..ActorPart::default()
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
