//! What a placed NPC looks like: its appearance assembled from records.
//!
//! [`resolve_appearance`] works over [`ActorRecords`], a lookup of the few
//! records involved already reduced to owned summaries ([`Form`]), so the
//! rules are unit-tested without plugins; [`World`] implements the lookup
//! by decoding records ([`World::actor_appearance`]).
//!
//! # Rules
//!
//! * **Templates.** An `NPC_` whose `ACBS` template flag "Use Traits" is
//!   set takes race, sex, height, weight, skin and face from its `TPLT`
//!   (followed until an NPC without the flag); "Use Inventory" likewise
//!   gives the default outfit. A template may be a leveled list (`LVLN`).
//! * **Leveled picks** (`LVLN`, and `LVLI` in outfits) are deterministic:
//!   the eligible entries are those at or below the reference's level
//!   ([`crate::leveling`]: its encounter zone's, else the player's; all of
//!   them when "calculate from all levels" is set, else only the highest
//!   such level; the lowest level when none qualifies), and the entry is
//!   chosen by a hash of the placed reference's FormID, so a reference
//!   always looks the same and two bandits of one list may differ. Chance
//!   none is ignored for actors; for outfit and inventory items the same
//!   hash decides (`hash % 100 < chance`).
//! * **Worn items.** The candidates are the default outfit's armors and
//!   the armors of the inventory (`CNTO`, count above 0, leveled items
//!   resolved like the outfit's), both from the NPC the "Use Inventory"
//!   template flag names. NPCs wear the best armor they carry (UESP,
//!   "Followers": the highest armor rating, clothing by value): the
//!   candidates are taken by `DNAM` armor rating, then `DATA` value, then
//!   outfit before inventory and list order, and one whose biped slots
//!   overlap an armor already taken is not worn. The pick is greedy per
//!   item: a multi-slot armor competes with its whole rating, so a
//!   three-slot set rated 35 is worn over a cuirass rated 30 and boots
//!   rated 10 (no public source says how the original weighs multi-slot
//!   items). Shields in the inventory are worn like any armor; one is not
//!   drawn while a weapon that takes both hands is in hand
//!   ([`WeaponInfo::two_handed`]). TODO(unverified): whether the original
//!   unequips it, and what a two-handed weapon's sheathed owner wears.
//! * **Addons.** Per worn `ARMO`, every `ARMA` that fits the actor's race
//!   (`RNAM` or an additional race); when none does, those that fit the
//!   race's armor race (`RACE` `RNAM`). The skin `ARMO` (`NPC_` `WNAM`,
//!   else the race's `WNAM`) adds its addons for the slots nothing worn
//!   covers: an addon whose slots are all covered is dropped.
//! * **Slot masking.** Each part carries the slots worn by *other* items
//!   ([`AppearancePart::hidden_slots`]); the renderer hides the
//!   dismemberment partitions of the part that fall in those slots (the
//!   hair partition under a hood, for instance).
//! * **Head.** The FaceGen head NIF of the NPC that provides the traits:
//!   `meshes/actors/character/facegendata/facegeom/<plugin>/<id>.nif`, the
//!   plugin that defines the NPC and its FormID without the load-order
//!   byte, as eight hex digits. Vanilla FaceGen files live under the plugin
//!   that defines the NPC (the originating master), not the one that last
//!   overrides it, so that path comes first. Trying the overriding
//!   plugins' paths next (the last override first, see
//!   [`facegen_candidates`]) is our own fallback for modded load orders
//!   that ship the files there; unverified against the original.
//! * **Head parts** (when no FaceGen file exists, as for generic and
//!   leveled NPCs): the head is built from `HDPT` records. The NPC's own
//!   `PNAM` parts come first (all of them, two of one type included), then
//!   the race's default parts for the sex (`RACE` head data) of every type
//!   the NPC has no part of; extra parts (`DATA` flag 0x08, the hairlines)
//!   do not count for their type. A part's `HNAM` extra parts follow it
//!   (each part once). A part draws with its `TNAM` texture set; texture
//!   set entry `TX00..TX07` replaces the NIF texture slot `0, 1, 5, 2, 3,
//!   4, 6, 7` (`TX02` is the environment mask of the eyes, `TX03` the
//!   skin's subsurface map, `TX04` the detail map). The face draws with the
//!   NPC's face texture set (`FTST`), else the race's default (`DFTM` /
//!   `DFTF`), else its own, except for the diffuse and specular maps (slots
//!   0 and 7): those come from its own set, else stay the NIF's. Hair
//!   colour is the NPC's `HCLF`, else the race's for the sex. These rules
//!   reproduce the shapes and face textures of every vanilla human FaceGen
//!   head (one Khajiit and Astrid's face aside; see the `faces_real` test of
//!   `sky-game`).
//! * **Face morphs** of a head part built from head parts, added to the
//!   part's vertices in this order (each a [`FaceMorph`]; morph names are
//!   looked up in the part's `.tri` files):
//!   * the race file (`NAM0` 0): the morph named after the morph race, the
//!     `RACE` `NAM8` race's `EDID` (vampires name their living race, the
//!     Dremora the Dark Elf), else the race's own, at weight 1;
//!   * the chargen file (`NAM0` 2): the `NAM9` sliders, each moving toward
//!     one of a pair of morphs by its absolute value (`SLIDERS`, negative
//!     first; the 19th value is unused); the `NAMA` presets `NoseType<n>`,
//!     `EyesType<n>` and `LipType<n>` at weight 1 (the second preset has no
//!     morphs); `VampireMorph` at weight 1 for races with the `Vampire`
//!     keyword;
//!   * the base file (`NAM0` 1): only `SkinnyMorph`, at `1 - NAM7 / 100`
//!     (its other morphs are expressions).
//!
//!   Fitted against the FaceGen heads, which bake the same morphs: over all
//!   vanilla human NPCs the built vertices are within 0.01 units of the
//!   FaceGen ones for 99% of them and within 0.21 units for all. `FMRI` /
//!   `FMRS` face part data is not applied: no vanilla NPC has any.
//! * **Skin tone.** The NPC's `QNAM` (it equals the colour of the skin tone
//!   tint layer, `TINC` of the layer with `TINV` 100, in vanilla NPCs) is
//!   handed to the renderer, which applies it to skin shapes (see
//!   `sky_render::skin`).
//! * **Size.** Height is the NPC's `NAM6` times the race's height for the
//!   sex; weight (`NAM7`, 0..=100) becomes the 0..=1 morph between the
//!   `_0` and `_1` meshes of addons with the weight slider enabled.
//!
//! * **Behavior.** The race names a behavior project per sex (the `MODL`
//!   after `NAM3` and `MNAM`/`FNAM`, e.g. `Actors\Character\DefaultMale.hkx`);
//!   its graph picks the rig and the clips (`sky_hkx::graph`). Every race
//!   has one, creatures included (`Actors\Canine\DogProject.hkx`); only
//!   a first person skeleton (`_1stperson`) is not animated by it.
//!
//! Unverified choices (not checked against the original): the leveled pick
//! (the original rolls at random), the fallback to the
//! lowest level when no entry is at or below it (the original may spawn
//! nothing), ignoring `LVLD` chance none for leveled actors, the equip
//! order (rating, value, outfit first; ties and multi-slot items are not
//! documented), the armor-race fallback order, applying the
//! race height on top of `NAM6`, and the partition-to-slot mapping (see the
//! renderer's `actor` module), the armor addon priority tie-break and the
//! female to male model fallback of addons (see `fitting_addons`).
//! Weapons in the inventory are not drawn.

use std::collections::HashSet;
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_records::actors::{HeadPartType, TriKind, head_part_flags, template_flags};
use sky_records::armature::WEIGHT_SLIDER_ENABLED;
use sky_records::lists::{LVL_FROM_ALL_LEVELS, LVL_USE_ALL};
use sky_records::{
    Achr, Arma, Armo, Clas, Clfm, Dobj, Flst, FormRef, Hdpt, Lvli, Lvln, Lvsp, Npc, Otft, Race,
    RecordBody, RecordView, Refr, Txst, Weap,
};

use crate::face::{self, FaceChoice};
use crate::index::World;
use crate::items::LeveledItems;
use crate::scene::normalize_model_path;
use crate::tints::{
    self, MAX_LAYERS, MAX_PRESETS, NpcTint, Paint, TintChoice, TintLayer, TintPreset,
};

/// The level leveled lists are evaluated at without a player: a new
/// game's player level ([`ActorRecords::pick_level`]).
pub const PICK_LEVEL: u16 = 1;

/// Template chains longer than this are treated as broken (cycles).
const MAX_CHAIN: usize = 16;

/// Entries one spell list entry visits at most (lists of lists).
const MAX_SPELLS: usize = 4096;

/// An `NPC_`, reduced to what its appearance needs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NpcInfo {
    pub template: Option<GlobalFormId>,
    pub template_flags: u16,
    pub female: bool,
    pub race: Option<GlobalFormId>,
    pub skin: Option<GlobalFormId>,
    pub outfit: Option<GlobalFormId>,
    /// `NAM6`, 1.0 when absent.
    pub height: f32,
    /// `NAM7`, 0..=100.
    pub weight: f32,
    /// FaceGen head NIF candidates (normalised paths), the first that
    /// exists is used (see [`facegen_candidates`]).
    pub facegen: Vec<String>,
    /// `PNAM` head parts, in file order.
    pub head_parts: Vec<GlobalFormId>,
    /// `HCLF` (`CLFM`).
    pub hair_color: Option<GlobalFormId>,
    /// `QNAM`: the skin tone.
    pub skin_tone: Option<[f32; 3]>,
    /// `NAM9` face morph values.
    pub face_morphs: Option<[f32; sky_records::actors::FACE_MORPH_COUNT]>,
    /// `NAMA` face presets: nose, unknown, eyes, mouth (`u32::MAX` none).
    pub face_presets: Option<[u32; 4]>,
    /// `FTST`: the face texture set.
    pub face_texture: Option<GlobalFormId>,
    /// `PKID` AI packages, in priority order.
    pub packages: Vec<GlobalFormId>,
    /// `DPLT`: the default package list.
    pub default_packages: Option<GlobalFormId>,
    /// `CNTO` inventory: item (an `ARMO`, `LVLI`, weapon, ...) and count.
    pub inventory: Vec<(GlobalFormId, i32)>,
    /// `ACBS`: level, flags and the attribute offsets.
    pub acbs: Option<sky_records::actors::ActorBase>,
    /// `CNAM` class (`CLAS`).
    pub class: Option<GlobalFormId>,
    /// `DNAM` skills and attributes.
    pub stats: Option<sky_records::actors::NpcStats>,
    /// `AIDT`.
    pub ai: Option<sky_records::actors::AiData>,
    /// `SNAM` faction memberships: faction and rank.
    pub factions: Vec<(GlobalFormId, i8)>,
    /// `ZNAM` combat style.
    pub combat_style: Option<GlobalFormId>,
    /// `VTCK`: its voice type; without one the race's speaks.
    pub voice: Option<GlobalFormId>,
    /// `SPLO`: the spells, powers and abilities it has.
    pub spells: Vec<GlobalFormId>,
    /// `PRKR`: its perks, with the rank of each.
    pub perks: Vec<(GlobalFormId, u8)>,
    /// `CRIF`: its crime faction.
    pub crime_faction: Option<GlobalFormId>,
    /// The tint layers it wears.
    pub tints: Vec<NpcTint>,
}

/// A `RACE`, reduced.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RaceInfo {
    pub skin: Option<GlobalFormId>,
    pub armor_race: Option<GlobalFormId>,
    /// Normalised skeleton paths, male then female (female falls back to
    /// male).
    pub skeletons: [Option<String>; 2],
    /// Normalised behavior project paths, male then female (female falls
    /// back to male).
    pub behaviors: [Option<String>; 2],
    /// Height multipliers, male then female.
    pub height: [f32; 2],
    /// Default head parts (`HDPT`), male then female.
    pub head_parts: [Vec<GlobalFormId>; 2],
    /// Default face texture set (`TXST`), male then female.
    pub face_texture: [Option<GlobalFormId>; 2],
    /// Default hair colour (`CLFM`), male then female.
    pub hair_color: [Option<GlobalFormId>; 2],
    /// Hair colours offered in character creation, male then female.
    pub hair_colors: [Vec<GlobalFormId>; 2],
    /// Complexions (`TXST`) offered there, male then female.
    pub face_textures: [Vec<GlobalFormId>; 2],
    /// Preset heads (`NPC_`) offered there, male then female.
    pub presets: [Vec<GlobalFormId>; 2],
    /// Name of the race morph its head parts use: the `EDID` of the morph
    /// race (`NAM8`), else the race's own.
    pub morph_race: String,
    /// The race has the `Vampire` keyword.
    pub vampire: bool,
    /// `DATA`: starting attributes, regeneration, skill boosts, unarmed
    /// damage and reach.
    pub data: Option<sky_records::actors::RaceData>,
    /// `SPLO`: the abilities and powers of the race.
    pub spells: Vec<GlobalFormId>,
    /// `ATKD`/`ATKE`: its attacks.
    pub attacks: Vec<RaceAttack>,
    /// `DNAM`: the armor a beheaded actor wears, male then female (see
    /// [`decapitation`]).
    pub decapitate_armor: [Option<GlobalFormId>; 2],
    /// `GNAM`: its body part data (`BPTD`).
    pub body_parts: Option<GlobalFormId>,
    /// The tint layers, male then female.
    pub tints: [Vec<TintLayer>; 2],
    /// The nose, eye and mouth types listed ([`face::places`]), male then
    /// female.
    pub face_types: [[u64; 3]; 2],
}

/// One of a race's attacks (`ATKD` + `ATKE`), resolved.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RaceAttack {
    /// The graph event that starts it.
    pub event: String,
    pub damage_mult: f32,
    /// `sky_records::actors::attack_flags`.
    pub flags: u32,
    pub stagger: f32,
    /// Its attack type keyword (`IsAttackType`).
    pub attack_type: Option<GlobalFormId>,
    /// `ATKD` attack spell: put on whoever the attack hits.
    pub spell: Option<GlobalFormId>,
    pub stamina_mult: f32,
    /// `ATKD` attack chance (0..=1).
    pub chance: f32,
    /// `ATKD` attack angle and strike angle, degrees: where the attack
    /// goes, off the attacker's front (positive to its right), and how far
    /// to either side of that it hits.
    pub attack_angle: f32,
    pub strike_angle: f32,
}

/// An `ARMO`, reduced.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ArmorInfo {
    pub slots: u32,
    pub addons: Vec<GlobalFormId>,
    /// `DNAM` armor rating, times 100 (0 for clothing).
    pub rating: i32,
    /// `DATA` value in gold.
    pub value: i32,
    /// `BOD2` armor type: 0 light, 1 heavy, 2 clothing.
    pub armor_type: u32,
    /// `DATA` weight.
    pub weight: f32,
    /// The record itself, when it was read from the load order (perk
    /// conditions look at its keywords).
    pub form: Option<GlobalFormId>,
}

/// An `ARMA`, reduced.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AddonInfo {
    pub slots: u32,
    pub race: Option<GlobalFormId>,
    pub additional_races: Vec<GlobalFormId>,
    /// Normalised third-person models, male then female (female falls back
    /// to male).
    pub models: [Option<String>; 2],
    /// Normalised first-person models (`MOD4`/`MOD5`), male then female
    /// (female falls back to male).
    pub first_person: [Option<String>; 2],
    pub weight_slider: [bool; 2],
    /// `DNAM` priority, male then female.
    pub priority: [u8; 2],
    /// Alternate textures of the models, male then female: (shape name,
    /// `TXST`) (`MO2S`/`MO3S`).
    pub alternate: [Vec<(String, GlobalFormId)>; 2],
}

impl AddonInfo {
    fn fits(&self, race: GlobalFormId) -> bool {
        self.race == Some(race) || self.additional_races.contains(&race)
    }
}

/// A leveled list (`LVLN` or `LVLI`), reduced.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LeveledInfo {
    pub flags: u8,
    pub chance_none: u8,
    /// `(level, form)` in file order.
    pub entries: Vec<(u16, GlobalFormId)>,
}

/// One record an appearance is built from.
#[derive(Debug, Clone, PartialEq)]
pub enum Form {
    Npc(NpcInfo),
    LeveledNpc(LeveledInfo),
    Race(RaceInfo),
    Armor(ArmorInfo),
    Addon(AddonInfo),
    Outfit(Vec<GlobalFormId>),
    LeveledItem(LeveledInfo),
    /// An `LVSP`: entries are spells (or nested lists).
    LeveledSpell(LeveledInfo),
    HeadPart(HeadPartInfo),
    TextureSet(TextureSetInfo),
    /// A `CLFM` colour, RGB 0..=1.
    Color([f32; 3]),
    /// A `CLAS` `DATA`.
    Class(sky_records::actors::ClassData),
    Weapon(WeaponInfo),
    Ammo(AmmoInfo),
    Projectile(ProjectileInfo),
    /// A `CSTY`'s general data.
    CombatStyle(sky_records::magic::CombatStyle),
    /// An `FLST`'s forms.
    List(Vec<GlobalFormId>),
}

/// A `WEAP`, reduced to what equipping and fighting with it need.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WeaponInfo {
    /// Normalised third-person model.
    pub model: Option<String>,
    /// `DATA` base damage.
    pub damage: u16,
    /// `DATA` weight.
    pub weight: f32,
    pub value: u32,
    /// `DNAM` animation type: 0 hand to hand, 1 one-handed sword, 2
    /// dagger, 3 war axe, 4 mace, 5 two-handed sword, 6 two-handed axe or
    /// hammer, 7 bow, 8 staff, 9 crossbow.
    pub animation_type: u8,
    pub speed: f32,
    pub reach: f32,
    /// `DNAM` skill (an actor value index; `u32::MAX` none).
    pub skill: u32,
    /// `DNAM` stagger.
    pub stagger: f32,
    pub flags: u16,
    /// `CRDT` critical damage.
    pub crit_damage: u16,
    /// `CRDT` "% Mult": what the weapon multiplies the critical chance by.
    pub crit_mult: f32,
    /// `CRDT` effect (`SPEL`), and whether it is only for one killed.
    pub crit_effect: Option<GlobalFormId>,
    pub crit_on_death: bool,
    /// `DNAM` range, in units: how near and how far the AI uses a ranged
    /// weapon.
    pub range_min: f32,
    pub range_max: f32,
    /// `EITM`: its enchantment (`ENCH`).
    pub enchantment: Option<GlobalFormId>,
    /// `EAMT`: the charge it holds.
    pub charge: u16,
}

/// `WEAP` animation type of a staff.
pub const ANIM_STAFF: u8 = 8;

/// `WEAP` animation type of a bow.
pub const ANIM_BOW: u8 = 7;
/// `WEAP` animation type of a crossbow.
pub const ANIM_CROSSBOW: u8 = 9;

impl WeaponInfo {
    /// A bow or a crossbow.
    pub fn is_ranged(&self) -> bool {
        matches!(self.animation_type, ANIM_BOW | ANIM_CROSSBOW)
    }

    /// Held in both hands (two-handed, bow, crossbow): no shield beside
    /// it.
    pub fn two_handed(&self) -> bool {
        matches!(self.animation_type, 5 | 6 | ANIM_BOW | ANIM_CROSSBOW)
    }

    /// Whether it shoots `ammo`: bows arrows, crossbows bolts.
    pub fn shoots(&self, ammo: &AmmoInfo) -> bool {
        match self.animation_type {
            ANIM_BOW => !ammo.bolt,
            ANIM_CROSSBOW => ammo.bolt,
            _ => false,
        }
    }
}

/// An `AMMO`, reduced.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AmmoInfo {
    /// Normalised model (as it lies in the world).
    pub model: Option<String>,
    /// `DATA` damage, added to the bow's.
    pub damage: f32,
    pub value: u32,
    /// A bolt (for crossbows); else an arrow.
    pub bolt: bool,
    /// `DATA` flag "non-playable".
    pub non_playable: bool,
    /// The `PROJ` it flies as.
    pub projectile: Option<GlobalFormId>,
}

/// A `PROJ`, reduced to how it flies.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectileInfo {
    /// Normalised model in flight.
    pub model: Option<String>,
    /// `DATA` type (0x40 arrow).
    pub kind: u16,
    /// Share of the world's gravity.
    pub gravity: f32,
    /// Units a second at full draw.
    pub speed: f32,
    /// Units.
    pub range: f32,
    pub collision_radius: f32,
    /// Seconds (0: none of its own).
    pub lifetime: f32,
    /// A cone's spread (`DATA` offset 68).
    pub cone_spread: f32,
    /// The `LIGH` it carries.
    pub light: Option<GlobalFormId>,
    /// The `EXPL` it sets off where it lands.
    pub explosion: Option<GlobalFormId>,
    /// `DATA` flag: it bursts into that explosion.
    pub explodes: bool,
    /// How near a target must be for an alternate trigger (0: none).
    pub proximity: f32,
    /// The `TXST` of its mark on the surface (a rune's circle).
    pub decal: Option<GlobalFormId>,
}

impl ProjectileInfo {
    /// A lobber that waits for someone to come near: a rune (CK wiki
    /// "Projectile": lobbers are "used for runes").
    pub fn lays_rune(&self) -> bool {
        self.kind == 2 && self.proximity.is_finite() && self.proximity > 0.0
    }
}

/// An `HDPT`, reduced.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeadPartInfo {
    /// `EDID` (FaceGen heads name their shapes after it).
    pub edid: String,
    pub part_type: HeadPartType,
    /// Normalised NIF path.
    pub model: Option<String>,
    /// `DATA` flags.
    pub flags: u8,
    pub extra_parts: Vec<GlobalFormId>,
    pub texture_set: Option<GlobalFormId>,
    /// `RNAM`: the `FLST` of the races that may use it.
    pub valid_races: Option<GlobalFormId>,
    /// Normalised race morph file (`.tri`, `meshes/...`).
    pub race_tri: Option<String>,
    /// Normalised base morph file.
    pub tri: Option<String>,
    /// Normalised chargen morph file.
    pub chargen_tri: Option<String>,
}

/// A `TXST`, reduced: normalised `textures/...` paths of `TX00..TX07`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextureSetInfo {
    pub textures: [Option<String>; 8],
}

/// The NIF texture slot a `TXST` entry (`TX00..TX07`) replaces.
pub const TXST_NIF_SLOT: [u8; 8] = [0, 1, 5, 2, 3, 4, 6, 7];

/// Record lookup for [`resolve_appearance`].
pub trait ActorRecords {
    /// The winning record `id`, reduced; `None` when missing, of another
    /// type, or undecodable.
    fn form(&self, id: GlobalFormId) -> Option<Form>;

    /// Whether `id` is a light that can be held (a torch: a `LIGH` with
    /// "Can be carried").
    fn carried_light(&self, _id: GlobalFormId) -> bool {
        false
    }

    /// The leveled item list `id` with its entries' counts; without a way
    /// to know them, one of each.
    fn leveled_items(&self, id: GlobalFormId) -> Option<LeveledItems> {
        let Some(Form::LeveledItem(l)) = self.form(id) else {
            return None;
        };
        Some(LeveledItems {
            flags: l.flags,
            chance_none: l.chance_none,
            chance_none_global: None,
            entries: l.entries.into_iter().map(|(v, f)| (v, f, 1)).collect(),
        })
    }

    /// `id` as the second of a stack: the left hand's when both hands
    /// hold one of it. Items of one form may differ (crafting improves
    /// them one at a time); by default they do not.
    fn second_of_stack(&self, id: GlobalFormId) -> Option<Form> {
        self.form(id)
    }

    /// Whether the asset `path` (normalised) exists; used to tell NPCs with
    /// a FaceGen head from those without. Without a way to know, every
    /// path exists.
    fn exists(&self, _path: &str) -> bool {
        true
    }

    /// The level the leveled lists of the reference `seed` stands for
    /// are picked at (see [`crate::leveling`]); [`PICK_LEVEL`] without a
    /// way to know.
    fn pick_level(&self, _seed: u64) -> u16 {
        PICK_LEVEL
    }
}

/// Where a part comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    /// An addon of the skin (the naked body, hands, feet).
    Skin,
    /// An addon of a worn armor or clothing item.
    Worn,
    /// The FaceGen head.
    Head,
}

/// One skinned NIF of an actor.
#[derive(Debug, Clone, PartialEq)]
pub struct AppearancePart {
    /// Normalised `meshes/...` path as stored (with its `_1`/`_0` suffix
    /// when weighted).
    pub model: String,
    /// The model has `_0`/`_1` weight variants to morph between.
    pub weighted: bool,
    /// Biped slots (bit `n` is slot `30 + n`) worn by other items: the
    /// part's partitions in these slots are hidden.
    pub hidden_slots: u32,
    pub kind: PartKind,
    /// The `ARMA` it comes from (`None` for the head).
    pub addon: Option<GlobalFormId>,
    /// Texture slot replacements `(NIF slot, normalised path)` from the
    /// part's texture set (head parts only).
    pub textures: Vec<(u8, String)>,
    /// Texture slot replacements for the model's shapes of one name (an
    /// armor addon's alternate textures).
    pub shape_textures: Vec<(String, Vec<(u8, String)>)>,
    /// The `HDPT` `EDID` of a head part (FaceGen heads name their shapes
    /// after it).
    pub name: Option<String>,
    /// Morphs to apply to a head part's vertices (see the module docs).
    pub morphs: Vec<FaceMorph>,
}

/// Morphs of one morph file applied to a head part: `(morph name,
/// weight)`, each adding its deltas times the weight.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceMorph {
    /// Normalised `.tri` path.
    pub tri: String,
    pub weights: Vec<(String, f32)>,
}

/// Everything needed to draw an actor in its rest pose.
#[derive(Debug, Clone, PartialEq)]
pub struct Appearance {
    /// The NPC that provides the traits (race, face, size).
    pub traits: GlobalFormId,
    pub race: GlobalFormId,
    pub female: bool,
    /// Normalised skeleton NIF path.
    pub skeleton: String,
    /// Normalised behavior project path, when the actor is animated (see
    /// the module docs).
    pub behavior: Option<String>,
    /// Body morph, 0..=1 (`NAM7` / 100).
    pub weight: f32,
    /// Scale from height: `NAM6` times the race's height.
    pub height: f32,
    pub parts: Vec<AppearancePart>,
    /// The base morph files (`.tri`, normalised `meshes/...`) of the NPC's
    /// head parts, face first: the morphs that move its face (lip sync,
    /// blinks, moods), whether its head is a FaceGen file or built from
    /// parts.
    pub face_tris: Vec<String>,
    /// The NPC's skin tone (`QNAM`), RGB 0..=1.
    pub skin_tone: Option<[f32; 3]>,
    /// The face's place in `parts` and what is painted on its tint map:
    /// only for a head-part head with [`AppearanceOptions::paint_face`].
    pub face_paint: Option<(usize, Vec<Paint>)>,
    /// Hair colour for head-part heads (`None` with a FaceGen head, which
    /// carries it).
    pub hair_color: Option<[f32; 3]>,
    /// The NPC's face morph values (`NAM9`); only for head-part heads.
    pub face_morphs: Option<[f32; sky_records::actors::FACE_MORPH_COUNT]>,
    /// The weapon it carries in its right hand, if any (see
    /// [`crate::actor_stats::pick_weapon`]).
    pub weapon: Option<EquippedWeapon>,
    /// The one-handed weapon in its left hand, when its combat style
    /// allows dual wielding (see [`crate::actor_stats::pick_left_weapon`]).
    pub left: Option<EquippedWeapon>,
    /// The bow or crossbow it carries with ammunition for it, if any (see
    /// [`crate::actor_stats::pick_ranged`]).
    pub ranged: Option<(EquippedWeapon, EquippedAmmo)>,
    /// The armor it wears (not the skin): rating and type.
    pub armor: Vec<WornArmor>,
    /// What a beheading shows ([`decapitation`]); `None` for a race
    /// without it.
    pub decapitation: Option<Decapitation>,
}

/// The arrows or bolts an actor shoots.
#[derive(Debug, Clone, PartialEq)]
pub struct EquippedAmmo {
    /// The `AMMO` record.
    pub form: GlobalFormId,
    pub info: AmmoInfo,
    /// Its `PROJ`, when it has one.
    pub projectile: Option<ProjectileInfo>,
}

/// A weapon an actor equips.
#[derive(Debug, Clone, PartialEq)]
pub struct EquippedWeapon {
    /// The `WEAP` record.
    pub form: GlobalFormId,
    pub info: WeaponInfo,
}

/// A worn armor or clothing item.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WornArmor {
    /// `DNAM` rating, times 100.
    pub rating: i32,
    /// `BOD2` armor type: 0 light, 1 heavy, 2 clothing.
    pub armor_type: u32,
    pub slots: u32,
    /// Its weight (what moving in it sounds like).
    pub weight: f32,
    /// The `ARMO`, when known (perk conditions look at its keywords).
    pub form: Option<GlobalFormId>,
}

/// Biped slot 39 (`BOD2` bit 9): a shield.
pub const SHIELD_SLOT: u32 = 1 << 9;

impl WornArmor {
    pub fn is_shield(&self) -> bool {
        self.slots & SHIELD_SLOT != 0
    }
}

/// Why an actor has no appearance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppearanceError {
    /// The base is not an `NPC_` (or a leveled list of them).
    NotAnNpc(GlobalFormId),
    /// A template chain loops or is longer than allowed.
    TemplateChain(GlobalFormId),
    /// A leveled list without entries.
    EmptyLeveled(GlobalFormId),
    NoRace(GlobalFormId),
    NoSkeleton(GlobalFormId),
}

impl std::fmt::Display for AppearanceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppearanceError::NotAnNpc(id) => write!(f, "{id:?} is not an NPC"),
            AppearanceError::TemplateChain(id) => write!(f, "template chain of {id:?} loops"),
            AppearanceError::EmptyLeveled(id) => write!(f, "leveled list {id:?} is empty"),
            AppearanceError::NoRace(id) => write!(f, "NPC {id:?} has no race"),
            AppearanceError::NoSkeleton(id) => write!(f, "race {id:?} has no skeleton"),
        }
    }
}

impl std::error::Error for AppearanceError {}

/// SplitMix64 finaliser: a well-mixed hash of the seed.
pub(crate) fn mix(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The entry a leveled list gives for `seed` (see the module docs);
/// `None` when the list is empty.
pub fn pick_leveled(list: &LeveledInfo, seed: u64, level: u16) -> Option<GlobalFormId> {
    let lowest = list.entries.iter().map(|e| e.0).min()?;
    let top = list
        .entries
        .iter()
        .map(|e| e.0)
        .filter(|&l| l <= level)
        .max();
    let eligible: Vec<GlobalFormId> = list
        .entries
        .iter()
        .filter(|&&(l, _)| match top {
            None => l == lowest,
            Some(_) if list.flags & LVL_FROM_ALL_LEVELS != 0 => l <= level,
            Some(t) => l == t,
        })
        .map(|e| e.1)
        .collect();
    let n = eligible.len() as u64;
    eligible.get((mix(seed) % n.max(1)) as usize).copied()
}

/// The `NPC_` a base (or a leveled list) stands for, with its id.
fn npc_of(
    db: &impl ActorRecords,
    id: GlobalFormId,
    seed: u64,
) -> Result<(GlobalFormId, NpcInfo), AppearanceError> {
    let mut id = id;
    let mut level = None;
    for _ in 0..MAX_CHAIN {
        match db.form(id) {
            Some(Form::Npc(n)) => return Ok((id, n)),
            Some(Form::LeveledNpc(l)) => {
                let level = *level.get_or_insert_with(|| db.pick_level(seed));
                id = pick_leveled(&l, seed ^ id.0, level)
                    .ok_or(AppearanceError::EmptyLeveled(id))?;
            }
            _ => return Err(AppearanceError::NotAnNpc(id)),
        }
    }
    Err(AppearanceError::TemplateChain(id))
}

/// A walk down the template chain of a base, one record at a time: the
/// step [`template_source`] and [`crate::base_facts`] share.
pub(crate) struct TemplateChain<'a, D: ActorRecords> {
    db: &'a D,
    seed: u64,
    start: GlobalFormId,
    seen: HashSet<GlobalFormId>,
    /// The record the walk stands on.
    pub(crate) id: GlobalFormId,
    pub(crate) npc: NpcInfo,
}

impl<'a, D: ActorRecords> TemplateChain<'a, D> {
    /// Stands on the `NPC_` that `start` leads to.
    pub(crate) fn new(db: &'a D, start: GlobalFormId, seed: u64) -> Result<Self, AppearanceError> {
        let (id, npc) = npc_of(db, start, seed)?;
        Ok(Self {
            db,
            seed,
            start,
            seen: HashSet::from([id]),
            id,
            npc,
        })
    }

    /// Goes on to the template; false when the record has none. A chain
    /// that breaks leaves the walk where it was.
    pub(crate) fn advance(&mut self) -> Result<bool, AppearanceError> {
        let Some(t) = self.npc.template else {
            return Ok(false);
        };
        let (id, npc) = npc_of(self.db, t, self.seed)?;
        if !self.seen.insert(id) || self.seen.len() > MAX_CHAIN {
            return Err(AppearanceError::TemplateChain(self.start));
        }
        (self.id, self.npc) = (id, npc);
        Ok(true)
    }
}

/// Follows the template chain of `start` while `flag` is set: the NPC that
/// provides the data `flag` names.
pub(crate) fn template_source(
    db: &impl ActorRecords,
    start: GlobalFormId,
    flag: u16,
    seed: u64,
) -> Result<(GlobalFormId, NpcInfo), AppearanceError> {
    let mut chain = TemplateChain::new(db, start, seed)?;
    while chain.npc.template_flags & flag != 0 && chain.advance()? {}
    Ok((chain.id, chain.npc))
}

/// Most packages taken from one default package list (vanilla's longest
/// has about a hundred).
const MAX_LIST_PACKAGES: usize = 512;

/// The packages of base `base`, in priority order: its own (`PKID`), then
/// those of its default package list (`DPLT`), then those of the list
/// `last` (the default object "Default Pack List"), each once. The own
/// packages follow the template for the "use AI packages" flag, the list
/// for "use default package list" (CK wiki "Package Stack"; scene and
/// alias packages lie above and are given by the runtime).
pub fn package_stack(
    db: &impl ActorRecords,
    base: GlobalFormId,
    seed: u64,
    last: Option<GlobalFormId>,
) -> Result<Vec<GlobalFormId>, AppearanceError> {
    let mut out = template_source(db, base, template_flags::AI_PACKAGES, seed)?
        .1
        .packages;
    let (_, lists) = template_source(db, base, template_flags::DEF_PACK_LIST, seed)?;
    let mut seen: HashSet<GlobalFormId> = out.iter().copied().collect();
    for list in [lists.default_packages, last].into_iter().flatten() {
        if let Some(Form::List(forms)) = db.form(list) {
            let forms = forms.into_iter().take(MAX_LIST_PACKAGES);
            out.extend(forms.filter(|&p| seen.insert(p)));
        }
    }
    Ok(out)
}

/// The armors an outfit item stands for, in order: an armor itself; a
/// leveled item that passes its chance none (rolled by `seed`) gives one
/// entry picked by `seed`, or with "Use All" ([`LVL_USE_ALL`]) every entry
/// at or below the pick level (else the lowest level's), nested lists
/// alike. TODO(unverified): the level filter of "Use All".
fn armors_of(
    db: &impl ActorRecords,
    id: GlobalFormId,
    seed: u64,
    depth: usize,
    out: &mut Vec<ArmorInfo>,
) {
    let mut items = Vec::new();
    items_of(db, id, seed, depth, &mut items);
    out.extend(items.into_iter().filter_map(|(_, f)| match f {
        Form::Armor(a) => Some(a),
        _ => None,
    }));
}

/// The armors and weapons an item stands for, in order, with their
/// records; leveled items are rolled as [`armors_of`] says.
pub(crate) fn items_of(
    db: &impl ActorRecords,
    id: GlobalFormId,
    seed: u64,
    depth: usize,
    out: &mut Vec<(GlobalFormId, Form)>,
) {
    if depth >= MAX_CHAIN {
        return;
    }
    match db.form(id) {
        Some(f @ (Form::Armor(_) | Form::Weapon(_) | Form::Ammo(_))) => out.push((id, f)),
        Some(Form::LeveledItem(l)) => {
            let roll = mix(seed ^ id.0.rotate_left(17));
            if (roll % 100) < u64::from(l.chance_none) {
                return;
            }
            if l.flags & LVL_USE_ALL != 0 {
                let Some(lowest) = l.entries.iter().map(|e| e.0).min() else {
                    return;
                };
                let cap = db.pick_level(seed).max(lowest);
                for &(level, entry) in &l.entries {
                    if level <= cap {
                        items_of(db, entry, seed, depth + 1, out);
                    }
                }
            } else if let Some(entry) = pick_leveled(&l, seed ^ id.0, db.pick_level(seed)) {
                items_of(db, entry, seed, depth + 1, out);
            }
        }
        _ => {}
    }
}

/// The spells a spell list entry stands for, in order: a spell itself;
/// a leveled spell list (`LVSP`) that passes its chance none (rolled by
/// `seed`) gives one entry picked by `seed` at `level` (the level of the
/// actor that has the list), or with "Use All" ([`LVL_USE_ALL`]) every
/// entry at or below it (else the lowest level's), nested lists alike.
/// `extra` gives the entries scripts added to a list
/// (`LeveledSpell.AddForm`). Sources: the Creation Kit wiki "Leveled
/// Spell" and UESP "Mod File Format/LVSP" (the same flags and entries as
/// `LVLI`). TODO(unverified): the level filter of "Use All", as for
/// items.
pub fn spells_of(
    db: &impl ActorRecords,
    id: GlobalFormId,
    seed: u64,
    level: &dyn Fn() -> u16,
    extra: &dyn Fn(GlobalFormId) -> Vec<(u16, GlobalFormId)>,
    out: &mut Vec<GlobalFormId>,
) {
    let mut pick = SpellPick {
        db,
        seed,
        level,
        extra,
        budget: MAX_SPELLS,
    };
    pick.visit(id, 0, out);
}

/// What one [`spells_of`] call works with.
struct SpellPick<'a, D: ActorRecords> {
    db: &'a D,
    seed: u64,
    level: &'a dyn Fn() -> u16,
    extra: &'a dyn Fn(GlobalFormId) -> Vec<(u16, GlobalFormId)>,
    /// Entries still to visit: every visit counts, so lists of lists
    /// that give nothing cannot multiply without end.
    budget: usize,
}

impl<D: ActorRecords> SpellPick<'_, D> {
    fn visit(&mut self, id: GlobalFormId, depth: usize, out: &mut Vec<GlobalFormId>) {
        if depth >= MAX_CHAIN || self.budget == 0 {
            return;
        }
        self.budget -= 1;
        let Some(Form::LeveledSpell(mut l)) = self.db.form(id) else {
            out.push(id);
            return;
        };
        l.entries.extend((self.extra)(id));
        let roll = mix(self.seed ^ id.0.rotate_left(17));
        if (roll % 100) < u64::from(l.chance_none) {
            return;
        }
        let level = (self.level)();
        if l.flags & LVL_USE_ALL != 0 {
            let Some(lowest) = l.entries.iter().map(|e| e.0).min() else {
                return;
            };
            let cap = level.max(lowest);
            for &(at, entry) in &l.entries {
                if at <= cap {
                    self.visit(entry, depth + 1, out);
                }
            }
        } else if let Some(entry) = pick_leveled(&l, self.seed ^ id.0, level) {
            self.visit(entry, depth + 1, out);
        }
    }
}

/// What an actor wears of `armors` (outfit items first, then inventory,
/// each in list order): the highest armor rating first, then the highest
/// value, then the earliest; an armor whose slots overlap one already
/// worn is not worn. Returned in list order.
fn equip(armors: Vec<ArmorInfo>) -> Vec<ArmorInfo> {
    let mut order: Vec<usize> = (0..armors.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((armors[i].rating, armors[i].value)));
    let mut taken = vec![false; armors.len()];
    let mut slots = 0u32;
    for i in order {
        if armors[i].slots & slots == 0 {
            slots |= armors[i].slots;
            taken[i] = true;
        }
    }
    armors
        .into_iter()
        .zip(taken)
        .filter_map(|(a, t)| t.then_some(a))
        .collect()
}

/// The addons of `armor` that fit `race`, else those that fit its armor
/// race. Of two fitting addons whose biped slots overlap, the one with the
/// higher `DNAM` priority for the sex is kept (the first of equal ones):
/// the CK's description of the priority fields. Unverified against the
/// original, as is the choice to apply it only within one armor.
fn fitting_addons(
    db: &impl ActorRecords,
    armor: &ArmorInfo,
    race: GlobalFormId,
    armor_race: Option<GlobalFormId>,
    sex: usize,
) -> Vec<(GlobalFormId, AddonInfo)> {
    let addons: Vec<(GlobalFormId, AddonInfo)> = armor
        .addons
        .iter()
        .filter_map(|&id| match db.form(id) {
            Some(Form::Addon(a)) => Some((id, a)),
            _ => None,
        })
        .collect();
    let direct: Vec<_> = addons
        .iter()
        .filter(|(_, a)| a.fits(race))
        .cloned()
        .collect();
    let chosen = if !direct.is_empty() {
        direct
    } else {
        match armor_race {
            Some(r) => addons.into_iter().filter(|(_, a)| a.fits(r)).collect(),
            None => Vec::new(),
        }
    };
    drop_outranked(chosen, sex)
}

/// Removes addons whose slots overlap an addon of higher priority (equal
/// priority: the earlier one stays).
fn drop_outranked(
    addons: Vec<(GlobalFormId, AddonInfo)>,
    sex: usize,
) -> Vec<(GlobalFormId, AddonInfo)> {
    let keep: Vec<bool> = addons
        .iter()
        .enumerate()
        .map(|(i, (_, a))| {
            !addons.iter().enumerate().any(|(j, (_, b))| {
                j != i
                    && a.slots & b.slots != 0
                    && (b.priority[sex], std::cmp::Reverse(j))
                        > (a.priority[sex], std::cmp::Reverse(i))
            })
        })
        .collect();
    addons
        .into_iter()
        .zip(keep)
        .filter_map(|(a, k)| k.then_some(a))
        .collect()
}

/// What a beheading shows of an actor (see [`decapitation`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Decapitation {
    /// The blood cap on the neck (normalised model path, and whether it
    /// has `_0`/`_1` weight variants): the addon on biped slot 51
    /// ("Decapitate").
    pub neck: Option<(String, bool)>,
    /// The blood cap of the severed head: the addon on slot 50
    /// ("DecapitateHead").
    pub head: Option<(String, bool)>,
}

/// Biped slot 50, `DecapitateHead` in the vanilla races' slot names.
pub const DECAPITATE_HEAD_SLOT: u32 = 1 << 20;
/// Biped slot 51, `Decapitate`.
pub const DECAPITATE_SLOT: u32 = 1 << 21;

/// The blood caps a beheaded actor of `race` (`female` or not) shows:
/// the addons of the race's decapitation armor (`RACE` `DNAM`, the
/// vanilla `DecapitatedHead` for the humans) that fit the race, by
/// their slot. `None` when the race has no such armor (creatures).
pub fn decapitation(
    db: &impl ActorRecords,
    race: GlobalFormId,
    female: bool,
) -> Option<Decapitation> {
    let Some(Form::Race(r)) = db.form(race) else {
        return None;
    };
    let sex = usize::from(female);
    let armor = r.decapitate_armor[sex].or(r.decapitate_armor[0])?;
    let Some(Form::Armor(a)) = db.form(armor) else {
        return None;
    };
    let mut out = Decapitation::default();
    for (_, addon) in fitting_addons(db, &a, race, r.armor_race, sex) {
        let model = addon.models[sex]
            .clone()
            .or_else(|| addon.models[0].clone())
            .map(|m| (m, addon.weight_slider[sex]));
        if addon.slots & DECAPITATE_SLOT != 0 && out.neck.is_none() {
            out.neck = model.clone();
        }
        if addon.slots & DECAPITATE_HEAD_SLOT != 0 && out.head.is_none() {
            out.head = model;
        }
    }
    (out.neck.is_some() || out.head.is_some()).then_some(out)
}

/// The first person skeleton every race's view model uses (the race
/// records name only third-person skeletons).
pub const FIRST_PERSON_SKELETON: &str = "meshes/actors/character/_1stperson/skeleton.nif";
/// The first person behavior project.
pub const FIRST_PERSON_BEHAVIOR: &str = "meshes/actors/character/_1stperson/firstperson.hkx";

/// Biped slots whose worn addons draw their third-person model in first
/// person when they have no first-person one: the hands (33), the
/// forearms (34), a ring (36) and the shield (39).
pub const FIRST_PERSON_FALLBACK_SLOTS: u32 = (1 << 3) | (1 << 4) | (1 << 6) | (1 << 9);

/// How an appearance is assembled beyond its records.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AppearanceOptions {
    /// The armors (`ARMO`) worn in place of the outfit's and the
    /// inventory's picks: the player's equipped items.
    pub worn: Option<Vec<GlobalFormId>>,
    /// The first person view model: the [`FIRST_PERSON_SKELETON`] and
    /// [`FIRST_PERSON_BEHAVIOR`], each addon's first-person model
    /// (`MOD4`/`MOD5`), no head. A worn addon without one on the
    /// [`FIRST_PERSON_FALLBACK_SLOTS`] (vanilla gauntlets, rings and
    /// shields have none) wears its third-person model; any other addon
    /// without one is not drawn. TODO(unverified): that fallback.
    pub first_person: bool,
    /// A race and sex (female) in place of the record's: character
    /// creation's. When either differs from the record's, the record's
    /// face, hair, skin and tone go with it, for the race's defaults.
    pub look: Option<(GlobalFormId, bool)>,
    /// What character creation chose of the body and head.
    pub features: Features,
    /// Paint the face's tint layers and take the skin tone from them: the
    /// player, who has no FaceGen export.
    pub paint_face: bool,
}

/// What character creation chose over what the records give. A form the
/// race and sex do not offer (or that is gone from the load order) leaves
/// the record's or the race's own.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Features {
    /// The body's weight, 0..=100 as `NPC_` `NAM7`.
    pub weight: Option<u8>,
    /// Head parts (`HDPT`), one of a type at most.
    pub head_parts: Vec<GlobalFormId>,
    /// `CLFM`, of the race's `AHCM`/`AHCF`.
    pub hair_color: Option<GlobalFormId>,
    /// The complexion: a `TXST` of the race's `FTSM`/`FTSF`.
    pub face_texture: Option<GlobalFormId>,
    /// Skin tone, war paint, dirt and make-up.
    pub tints: Vec<TintChoice>,
    /// The face sliders that were moved.
    pub face: Vec<FaceChoice>,
    /// The preset head (`NPC_`, of the race's `RPRM`/`RPRF`) the choices
    /// above are made over, in place of the record's.
    pub preset: Option<GlobalFormId>,
}

/// The preset `id` when `race` lists it for the sex and it is of them.
pub fn preset_head(
    db: &(impl ActorRecords + ?Sized),
    id: GlobalFormId,
    race_id: GlobalFormId,
    race: &RaceInfo,
    female: bool,
) -> Option<NpcInfo> {
    let listed = race.presets[usize::from(female)].contains(&id);
    match db.form(id).filter(|_| listed)? {
        Form::Npc(p) if p.race == Some(race_id) && p.female == female => Some(p),
        _ => None,
    }
}

/// The type of head part `id` when character creation offers it to `race`
/// and the sex: `DATA` playable and not an extra part, flagged for the sex,
/// with the race in its `RNAM` list (flag and field names: xEdit).
/// TODO(unverified): that the original offers nothing without the list, and
/// a part flagged for neither sex to both.
pub fn offered_part(
    db: &impl ActorRecords,
    id: GlobalFormId,
    race: GlobalFormId,
    female: bool,
) -> Option<HeadPartType> {
    let Some(Form::HeadPart(h)) = db.form(id) else {
        return None;
    };
    let sexes = h.flags & (head_part_flags::MALE | head_part_flags::FEMALE);
    let sex = if female {
        head_part_flags::FEMALE
    } else {
        head_part_flags::MALE
    };
    let fits = h.flags & head_part_flags::PLAYABLE != 0
        && h.flags & head_part_flags::EXTRA == 0
        && (sexes == 0 || sexes & sex != 0)
        && matches!(h.valid_races.and_then(|l| db.form(l)), Some(Form::List(l)) if l.contains(&race));
    fits.then_some(h.part_type)
}

/// Puts `chosen` over the record's `traits`. A changed head is built from
/// its parts: the record's FaceGen file has the old one baked in.
fn apply_features(
    db: &impl ActorRecords,
    traits: &mut NpcInfo,
    race_id: GlobalFormId,
    race: &RaceInfo,
    chosen: &Features,
) {
    if let Some(weight) = chosen.weight {
        traits.weight = f32::from(weight.min(100));
    }
    let sex = usize::from(traits.female);
    let mut head = false;
    for &id in &chosen.head_parts {
        let Some(kind) = offered_part(db, id, race_id, traits.female) else {
            continue;
        };
        // The record's part of the type goes, with the extras it lists.
        let mut gone = Vec::new();
        for &own in &traits.head_parts {
            if let Some(Form::HeadPart(h)) = db.form(own)
                && h.part_type == kind
                && h.flags & head_part_flags::EXTRA == 0
            {
                gone.push(own);
                gone.extend(h.extra_parts);
            }
        }
        traits.head_parts.retain(|p| !gone.contains(p));
        traits.head_parts.push(id);
        head = true;
    }
    if let Some(c) = chosen
        .hair_color
        .filter(|c| race.hair_colors[sex].contains(c))
    {
        traits.hair_color = Some(c);
        head = true;
    }
    if let Some(t) = chosen
        .face_texture
        .filter(|t| race.face_textures[sex].contains(t))
    {
        traits.face_texture = Some(t);
        head = true;
    }
    face::apply(
        &chosen.face,
        &mut traits.face_morphs,
        &mut traits.face_presets,
    );
    head |= !chosen.tints.is_empty() || !chosen.face.is_empty();
    if head {
        traits.facegen.clear();
    }
}

/// Assembles the appearance of the actor with base `base`; `seed` (the
/// placed reference's FormID) drives the leveled picks.
pub fn resolve_appearance(
    db: &impl ActorRecords,
    base: GlobalFormId,
    seed: u64,
) -> Result<Appearance, AppearanceError> {
    resolve_appearance_with(db, base, seed, &AppearanceOptions::default())
}

/// [`resolve_appearance`] with `opts`: what it wears, and the first
/// person view model.
pub fn resolve_appearance_with(
    db: &impl ActorRecords,
    base: GlobalFormId,
    seed: u64,
    opts: &AppearanceOptions,
) -> Result<Appearance, AppearanceError> {
    let (traits_id, mut traits) = template_source(db, base, template_flags::TRAITS, seed)?;
    let mut own_record = true;
    if let Some((race, female)) = opts.look
        && (traits.race, traits.female) != (Some(race), female)
    {
        own_record = false;
        traits = NpcInfo {
            race: Some(race),
            female,
            skin: None,
            facegen: Vec::new(),
            head_parts: Vec::new(),
            hair_color: None,
            skin_tone: None,
            face_morphs: None,
            face_presets: None,
            face_texture: None,
            tints: Vec::new(),
            ..traits
        };
    }
    let (_, stock) = template_source(db, base, template_flags::INVENTORY, seed)?;
    let race_id = traits.race.ok_or(AppearanceError::NoRace(traits_id))?;
    let race = match db.form(race_id) {
        Some(Form::Race(r)) => r,
        _ => return Err(AppearanceError::NoRace(traits_id)),
    };
    let preset = opts
        .features
        .preset
        .and_then(|p| preset_head(db, p, race_id, &race, traits.female));
    if let Some(p) = preset {
        // The preset's head and build stand where the record's did.
        own_record = true;
        traits = NpcInfo {
            weight: p.weight,
            facegen: Vec::new(),
            head_parts: p.head_parts,
            hair_color: p.hair_color,
            skin_tone: p.skin_tone,
            face_morphs: p.face_morphs,
            face_presets: p.face_presets,
            face_texture: p.face_texture,
            tints: p.tints,
            ..traits
        };
    }
    apply_features(db, &mut traits, race_id, &race, &opts.features);
    let sex = usize::from(traits.female);
    let layers = (opts.paint_face).then(|| tints::colored(db, &race.tints[sex]));
    let tinted = layers.as_ref().map(|layers| tints::Face {
        layers,
        own: own_record.then_some(tints::Record {
            tints: &traits.tints,
            qnam: traits.skin_tone,
        }),
        chosen: &opts.features.tints,
    });
    let skin_tone = (tinted.as_ref().and_then(tints::Face::skin_tone)).or(traits.skin_tone);
    // A race without layers leaves the face set's map.
    let paint = (tinted.filter(|face| !face.layers.is_empty())).map(|face| face.paint());
    let first_person = opts.first_person;
    let skeleton = if first_person {
        FIRST_PERSON_SKELETON.to_owned()
    } else {
        race.skeletons[sex]
            .clone()
            .or_else(|| race.skeletons[0].clone())
            .ok_or(AppearanceError::NoSkeleton(race_id))?
    };
    let behavior = if first_person {
        Some(FIRST_PERSON_BEHAVIOR.to_owned())
    } else {
        (!skeleton.contains("/_1stperson/"))
            .then(|| {
                race.behaviors[sex]
                    .clone()
                    .or_else(|| race.behaviors[0].clone())
            })
            .flatten()
    };

    // Worn items: the outfit's and the inventory's armor, the best per
    // slot (see the module docs).
    let items: Vec<GlobalFormId> = match stock.outfit.and_then(|o| db.form(o)) {
        Some(Form::Outfit(items)) => items,
        _ => Vec::new(),
    };
    let worn = match &opts.worn {
        // Worn as given: the game keeps two items off one slot.
        Some(list) => list
            .iter()
            .filter_map(|&id| match db.form(id) {
                Some(Form::Armor(a)) => Some(a),
                _ => None,
            })
            .collect(),
        None => {
            let mut armors = Vec::new();
            for item in items {
                armors_of(db, item, seed, 0, &mut armors);
            }
            for &(item, count) in &stock.inventory {
                if count > 0 {
                    armors_of(db, item, seed, 0, &mut armors);
                }
            }
            equip(armors)
        }
    };
    let worn_slots = worn.iter().fold(0, |s, a| s | a.slots);
    let armor = worn
        .iter()
        .map(|a| WornArmor {
            rating: a.rating,
            armor_type: a.armor_type,
            slots: a.slots,
            weight: a.weight,
            form: a.form,
        })
        .collect();
    let weapon = crate::actor_stats::pick_weapon(db, &stock, seed);
    let ranged = crate::actor_stats::pick_ranged(db, &stock, seed);
    // The left hand: a second one-handed weapon when its combat style
    // allows dual wielding and no shield takes the hand.
    let dual = crate::base_facts::base_facts(db, base, seed)
        .and_then(|f| f.combat_style)
        .is_some_and(
            |s| matches!(db.form(s), Some(Form::CombatStyle(c)) if c.allows_dual_wielding()),
        );
    let left = weapon
        .as_ref()
        .filter(|_| dual && worn_slots & SHIELD_SLOT == 0)
        .and_then(|w| crate::actor_stats::pick_left_weapon(db, &stock, seed, w));

    let mut parts = Vec::new();
    let part = |id: GlobalFormId, a: &AddonInfo, hidden: u32, kind: PartKind| {
        // A female with no model of her own wears the male one, and its
        // alternate textures. In first person a worn addon without a
        // first-person model wears its third-person one when it is on
        // the hands, forearms, a ring or the shield
        // ([`FIRST_PERSON_FALLBACK_SLOTS`]); otherwise (a helmet, boots,
        // the skin) it is not drawn.
        let own_first = a.first_person.iter().any(Option::is_some);
        let fallback =
            kind == PartKind::Worn && a.slots != 0 && a.slots & !FIRST_PERSON_FALLBACK_SLOTS == 0;
        let models = if first_person && (own_first || !fallback) {
            &a.first_person
        } else {
            &a.models
        };
        let own = if models[sex].is_some() { sex } else { 0 };
        let model = models[own].clone()?;
        let shape_textures = a.alternate[own]
            .iter()
            .map(|(name, set)| (name.clone(), texture_overrides(db, *set)))
            .filter(|(_, t)| !t.is_empty())
            .collect();
        Some(AppearancePart {
            model,
            weighted: a.weight_slider[sex],
            hidden_slots: hidden,
            kind,
            addon: Some(id),
            textures: Vec::new(),
            shape_textures,
            name: None,
            morphs: Vec::new(),
        })
    };
    for a in &worn {
        let others = worn_slots & !a.slots;
        for (id, addon) in fitting_addons(db, a, race_id, race.armor_race, sex) {
            parts.extend(part(id, &addon, others, PartKind::Worn));
        }
    }
    let skin = traits.skin.or(race.skin);
    if let Some(Form::Armor(skin)) = skin.and_then(|s| db.form(s)) {
        for (id, addon) in fitting_addons(db, &skin, race_id, race.armor_race, sex) {
            if addon.slots != 0 && addon.slots & !worn_slots == 0 {
                continue;
            }
            parts.extend(part(id, &addon, worn_slots, PartKind::Skin));
        }
    }
    let facegen = traits.facegen.iter().find(|p| db.exists(p)).cloned();
    let mut hair_color = None;
    let mut face_morphs = None;
    let mut face_paint = None;
    if first_person {
        // No head in first person.
    } else if let Some(head) = facegen {
        parts.push(AppearancePart {
            model: head,
            weighted: false,
            hidden_slots: worn_slots,
            kind: PartKind::Head,
            addon: None,
            textures: Vec::new(),
            shape_textures: Vec::new(),
            name: None,
            morphs: Vec::new(),
        });
    } else {
        let at = parts.len();
        parts.extend(head_parts(db, &traits, &race, sex, worn_slots));
        let is_face = |h: HeadPartInfo| h.model.is_some().then_some(h.part_type);
        let face = head_part_list(db, &traits, &race, sex)
            .into_iter()
            .filter_map(is_face)
            .position(|kind| kind == HeadPartType::Face);
        face_paint = face.zip(paint).map(|(i, paint)| (at + i, paint));
        let color_of = |id: Option<GlobalFormId>| match id.and_then(|c| db.form(c)) {
            Some(Form::Color(c)) => Some(c),
            _ => None,
        };
        hair_color = color_of(traits.hair_color).or_else(|| color_of(race.hair_color[sex]));
        face_morphs = traits.face_morphs;
    }
    Ok(Appearance {
        traits: traits_id,
        race: race_id,
        female: traits.female,
        skeleton,
        behavior,
        weight: (traits.weight / 100.0).clamp(0.0, 1.0),
        height: traits.height * race.height[sex],
        parts,
        face_tris: face_tri_files(db, &traits, &race, sex),
        skin_tone,
        hair_color,
        face_paint,
        face_morphs,
        weapon,
        left,
        ranged,
        armor,
        decapitation: decapitation(db, race_id, traits.female),
    })
}

/// The head parts of an NPC: its own, the race's for the types it has
/// none of, each followed by its extras (a loop, or more than 64 parts, is
/// cut).
fn head_part_list(
    db: &impl ActorRecords,
    traits: &NpcInfo,
    race: &RaceInfo,
    sex: usize,
) -> Vec<HeadPartInfo> {
    let part_of = |id: GlobalFormId| match db.form(id) {
        Some(Form::HeadPart(h)) => Some(h),
        _ => None,
    };
    let mut ids: Vec<GlobalFormId> = traits.head_parts.clone();
    // Extra parts (hairlines) do not stand in for a type.
    let own: Vec<HeadPartType> = ids
        .iter()
        .filter_map(|&i| part_of(i))
        .filter(|h| h.flags & head_part_flags::EXTRA == 0)
        .map(|h| h.part_type)
        .collect();
    for &d in &race.head_parts[sex] {
        if let Some(h) = part_of(d)
            && !own.contains(&h.part_type)
        {
            ids.push(d);
        }
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut queue: std::collections::VecDeque<GlobalFormId> = ids.into();
    // Each part, then its extras, depth first; `seen` ends loops.
    let mut stack: Vec<GlobalFormId> = Vec::new();
    while let Some(next) = queue.pop_front() {
        stack.push(next);
        while let Some(id) = stack.pop() {
            if !seen.insert(id) || seen.len() > 64 {
                continue;
            }
            let Some(h) = part_of(id) else { continue };
            stack.extend(h.extra_parts.iter().rev());
            out.push(h);
        }
    }
    out
}

/// The base morph files (`.tri`) of an NPC's head parts: what its face
/// moves with (the phonemes, blinks and moods of a spoken line), whether
/// its head is a FaceGen file or built from parts.
fn face_tri_files(
    db: &impl ActorRecords,
    traits: &NpcInfo,
    race: &RaceInfo,
    sex: usize,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in head_part_list(db, traits, race, sex)
        .into_iter()
        .filter_map(|h| h.tri)
    {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// The head of an NPC without a FaceGen file (see the module docs).
fn head_parts(
    db: &impl ActorRecords,
    traits: &NpcInfo,
    race: &RaceInfo,
    sex: usize,
    hidden: u32,
) -> Vec<AppearancePart> {
    let mut out = Vec::new();
    for h in head_part_list(db, traits, race, sex) {
        let Some(model) = h.model.clone() else {
            continue;
        };
        let textures = if h.part_type == HeadPartType::Face {
            face_textures(
                db,
                traits
                    .face_texture
                    .or(race.face_texture[sex])
                    .or(h.texture_set),
                h.texture_set,
            )
        } else {
            h.texture_set
                .map(|s| texture_overrides(db, s))
                .unwrap_or_default()
        };
        out.push(AppearancePart {
            model,
            weighted: false,
            hidden_slots: hidden,
            kind: PartKind::Head,
            addon: None,
            textures,
            shape_textures: Vec::new(),
            morphs: part_morphs(&h, traits, race),
            name: Some(h.edid.clone()),
        });
    }
    out
}

/// NIF slots of the face that keep the part NIF's own textures: the
/// diffuse and specular maps.
const FACE_NIF_SLOTS: [u8; 2] = [0, 7];

/// The face's textures: those of `face_set` (the NPC's face texture set,
/// else the race default, else the face part's) but for the diffuse and
/// specular maps, which are the face part's own set's (`part_set`), else
/// the face NIF's (as in FaceGen heads).
fn face_textures(
    db: &impl ActorRecords,
    face_set: Option<GlobalFormId>,
    part_set: Option<GlobalFormId>,
) -> Vec<(u8, String)> {
    let mut out = face_set
        .map(|s| texture_overrides(db, s))
        .unwrap_or_default();
    out.retain(|(slot, _)| !FACE_NIF_SLOTS.contains(slot));
    let own = part_set
        .map(|s| texture_overrides(db, s))
        .unwrap_or_default();
    out.extend(
        own.into_iter()
            .filter(|(slot, _)| FACE_NIF_SLOTS.contains(slot)),
    );
    out
}

/// `NAM9` sliders: the morphs a negative and a positive value move toward
/// (fitted against FaceGen heads; the 19th value is unused).
const SLIDERS: [(&str, &str); 18] = [
    ("NoseShort", "NoseLong"),
    ("NoseDown", "NoseUp"),
    ("JawUp", "JawDown"),
    ("JawNarrow", "JawWide"),
    ("JawBack", "JawForward"),
    ("CheeksDown", "CheeksUp"),
    ("CheeksIn", "CheeksOut"),
    ("EyesMoveDown", "EyesMoveUp"),
    ("EyesMoveIn", "EyesMoveOut"),
    ("BrowDown", "BrowUp"),
    ("BrowIn", "BrowOut"),
    ("BrowBack", "BrowForward"),
    ("LipMoveDown", "LipMoveUp"),
    ("LipMoveIn", "LipMoveOut"),
    ("ChinThin", "ChinWide"),
    ("ChinMoveUp", "ChinMoveDown"),
    ("Overbite", "Underbite"),
    ("EyesBack", "EyesForward"),
];

/// `NAMA` presets with morphs: (index, morph name prefix).
const PRESETS: [(usize, &str); 3] = [(0, "NoseType"), (2, "EyesType"), (3, "LipType")];

/// The morphs of head part `h` for the NPC `npc` of race `race` (see the
/// module docs).
fn part_morphs(h: &HeadPartInfo, npc: &NpcInfo, race: &RaceInfo) -> Vec<FaceMorph> {
    let mut out = Vec::new();
    let mut push = |tri: &Option<String>, weights: Vec<(String, f32)>| {
        if let Some(tri) = tri
            && !weights.is_empty()
        {
            out.push(FaceMorph {
                tri: tri.clone(),
                weights,
            });
        }
    };
    let race_morph = (!race.morph_race.is_empty())
        .then(|| (race.morph_race.clone(), 1.0))
        .into_iter()
        .collect();
    push(&h.race_tri, race_morph);
    let mut chargen = Vec::new();
    for (v, (neg, pos)) in npc.face_morphs.iter().flatten().zip(SLIDERS) {
        if v.is_finite() && *v != 0.0 {
            let name = if *v > 0.0 { pos } else { neg };
            chargen.push((name.to_owned(), v.abs()));
        }
    }
    for (i, prefix) in PRESETS {
        if let Some(n) = npc.face_presets.map(|p| p[i]).filter(|&n| n != u32::MAX) {
            chargen.push((format!("{prefix}{n}"), 1.0));
        }
    }
    if race.vampire {
        chargen.push(("VampireMorph".to_owned(), 1.0));
    }
    push(&h.chargen_tri, chargen);
    let thin = 1.0 - (npc.weight / 100.0).clamp(0.0, 1.0);
    let skinny = (thin > 0.0)
        .then(|| ("SkinnyMorph".to_owned(), thin))
        .into_iter()
        .collect();
    push(&h.tri, skinny);
    out
}

/// The slot replacements of a texture set.
fn texture_overrides(db: &impl ActorRecords, set: GlobalFormId) -> Vec<(u8, String)> {
    let Some(Form::TextureSet(t)) = db.form(set) else {
        return Vec::new();
    };
    t.textures
        .iter()
        .zip(TXST_NIF_SLOT)
        .filter_map(|(path, slot)| Some((slot, path.clone()?)))
        .collect()
}

/// `textures/...` path of a texture set entry (they are stored relative to
/// `textures`, with backslashes).
pub fn normalize_texture_path(raw: &str) -> String {
    let mut p: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c == '\\' {
                '/'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    while p.starts_with('/') {
        p.remove(0);
    }
    if !p.starts_with("textures/") {
        p.insert_str(0, "textures/");
    }
    p
}

/// A placed actor (`ACHR`) with its appearance.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorInstance {
    pub reference: GlobalFormId,
    pub base: GlobalFormId,
    pub appearance: Arc<Appearance>,
    /// The level `appearance` was picked at ([`World::look_level`] at the
    /// assembly).
    pub level: u16,
    pub transform: crate::scene::Transform,
    pub flags: crate::scene::RefFlags,
    /// `XRGD`: the pose a corpse placed dead lies in (empty: none).
    pub ragdoll: Arc<[sky_records::world::RagdollBone]>,
}

impl World<'_> {
    /// The appearance of an actor with base `base` placed as `reference`
    /// (see the module docs).
    pub fn actor_appearance(
        &self,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Result<Appearance, AppearanceError> {
        resolve_appearance(self, base, reference.0)
    }

    /// [`World::actor_appearance`] with `opts` (the player's equipment,
    /// the first person view model).
    pub fn actor_appearance_with(
        &self,
        base: GlobalFormId,
        reference: GlobalFormId,
        opts: &AppearanceOptions,
    ) -> Result<Appearance, AppearanceError> {
        resolve_appearance_with(self, base, reference.0, opts)
    }

    /// The AI packages of an actor with base `base` placed as `reference`,
    /// in priority order ([`package_stack`]), the default object `PLST`
    /// ("Default Pack List") at the bottom.
    ///
    /// The lists are left out for a reference without a record (summoned
    /// or placed at play: its editor location, which the lists' packages
    /// send it to, is not known) and for one without a package of its own
    /// that waits where it was put: its scripts have "ambush" in their
    /// name, an activate parent wakes it (`XAPR`), or it is linked without
    /// a keyword to a furniture (a wall pod, a coffin, a chair), which the
    /// master package's patrol branch would walk it out to, and a patrol
    /// uses no furniture. TODO(unverified): what the original does with a
    /// summoned actor's lists, and with an ambusher's.
    pub fn actor_packages(
        &self,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Result<Vec<GlobalFormId>, AppearanceError> {
        self.actor_package_stack(base, reference).map(|s| s.0)
    }

    /// [`World::actor_packages`], and how many of them, at the top, are the
    /// actor's own (the rest come from the default lists).
    pub fn actor_package_stack(
        &self,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Result<(Vec<GlobalFormId>, usize), AppearanceError> {
        let own = template_source(self, base, template_flags::AI_PACKAGES, reference.0)?;
        let own = own.1.packages;
        let count = own.len();
        let placed = self.reference_cell(reference).is_some();
        if !placed || (own.is_empty() && self.waits_where_put(base, reference)) {
            return Ok((own, count));
        }
        let all = package_stack(self, base, reference.0, self.default_object(*b"PLST"))?;
        Ok((all, count))
    }

    /// Whether the placed actor is to stay where it is until something
    /// wakes it ([`World::actor_packages`]).
    fn waits_where_put(&self, base: GlobalFormId, reference: GlobalFormId) -> bool {
        let order = self.load_order();
        let placed = self.with_record(reference, |info, body| {
            let r = Achr::decode(body, info.localized).ok()?.0;
            let resolve = |f: FormRef| order.resolve(info.plugin, f.raw()).ok();
            let unkeyed = (r.linked_refs.iter()).filter(|l| l.0.is_none_or(FormRef::is_null));
            let linked: Vec<_> = unkeyed.filter_map(|l| resolve(l.1)).collect();
            Some((!r.activate_parents.is_empty(), linked))
        });
        let (woken, linked) = placed.and_then(Result::ok).flatten().unwrap_or_default();
        woken
            || linked.into_iter().any(|l| self.is_furniture(l))
            || self.has_ambush_script(base, reference)
    }

    /// Whether `reference` places a furniture.
    fn is_furniture(&self, reference: GlobalFormId) -> bool {
        let base = self.with_record(reference, |info, body| {
            let r = Refr::decode(body, info.localized).ok()?.0;
            self.load_order().resolve(info.plugin, r.base?.raw()).ok()
        });
        base.and_then(Result::ok).flatten().is_some_and(|base| {
            let furniture = self.with_record(base, |info, _| info.signature.0 == *b"FURN");
            matches!(furniture, Some(Ok(true)))
        })
    }

    /// Whether the reference, or any record whose scripts its base runs
    /// ([`crate::base_facts::script_records`]), has one with "ambush" in
    /// the name.
    fn has_ambush_script(&self, base: GlobalFormId, reference: GlobalFormId) -> bool {
        let records = crate::base_facts::script_records(self, base, reference.0);
        [reference].into_iter().chain(records).any(|id| {
            let found = self.with_record(id, |_, body| {
                let vmad = sky_records::vmad::vmad_of(body).ok().flatten();
                vmad.is_some_and(|v| {
                    v.scripts.iter().any(|s| {
                        !s.is_removed() && s.name.as_str().to_ascii_lowercase().contains("ambush")
                    })
                })
            });
            matches!(found, Some(Ok(true)))
        })
    }

    /// The default object `key` (`DOBJ`). Every version of every record
    /// counts, a later one replacing the keys it sets: the DLC versions
    /// leave some out.
    pub fn default_object(&self, key: [u8; 4]) -> Option<GlobalFormId> {
        let order = self.load_order();
        let mut found = None;
        for id in self.ids_with_signature(*b"DOBJ") {
            let versions = self.with_record_versions(id, |info, body| {
                let d = Dobj::decode(body, info.localized).ok()?;
                order.resolve(info.plugin, d.get(&key)?.raw()).ok()
            });
            let versions = versions.and_then(Result::ok).unwrap_or_default();
            found = versions.into_iter().flatten().last().or(found);
        }
        found
    }

    /// The FaceGen head paths to try for `npc`: under the plugin that
    /// defines it, then under each plugin that overrides it, the last one
    /// first (see [`facegen_candidates`]).
    pub fn facegen_paths(&self, npc: GlobalFormId) -> Vec<String> {
        let plugins = self.load_order().plugins();
        let mut names: Vec<&str> = plugins
            .get(npc.plugin_index() as usize)
            .map(|p| p.name.as_str())
            .into_iter()
            .collect();
        if let Some(Ok(versions)) = self.with_record_versions(npc, |info, _| info.plugin) {
            names.extend(
                versions
                    .iter()
                    .filter_map(|&i| plugins.get(i))
                    .map(|p| p.name.as_str()),
            );
        }
        names.dedup();
        facegen_candidates(&names, npc.local_id())
    }

    /// The `EDID` of the winning record `id`.
    pub fn edid_of(&self, id: GlobalFormId) -> Option<String> {
        self.with_record(id, |_, body| {
            sky_esp::Subrecords::new(body.data())
                .map_while(Result::ok)
                .find(|s| &s.signature.0 == b"EDID")
                .map(|s| sky_esp::decode_zstring(s.data))
        })?
        .ok()
        .flatten()
    }

    /// The FaceGen head path of `npc`: the plugin that defines it and its
    /// FormID without the load-order byte.
    pub fn facegen_path(&self, npc: GlobalFormId) -> Option<String> {
        let plugin = self
            .load_order()
            .plugins()
            .get(npc.plugin_index() as usize)?;
        Some(format!(
            "meshes/actors/character/facegendata/facegeom/{}/{:08x}.nif",
            plugin.name.to_ascii_lowercase(),
            npc.local_id() & 0x00FF_FFFF
        ))
    }

    /// The record reduced for appearance assembly.
    fn reduce(&self, id: GlobalFormId) -> Option<Form> {
        self.with_record(id, |info, body| {
            let resolve = |r: FormRef| -> Option<GlobalFormId> {
                if r.is_null() {
                    return None;
                }
                self.load_order().resolve(info.plugin, r.raw()).ok()
            };
            let resolve_all = |v: &[FormRef]| -> Vec<GlobalFormId> {
                v.iter().filter_map(|&r| resolve(r)).collect()
            };
            let leveled = |flags: Option<u8>,
                           chance: Option<u8>,
                           entries: &[sky_records::lists::LeveledEntry]| {
                LeveledInfo {
                    flags: flags.unwrap_or(0),
                    chance_none: chance.unwrap_or(0),
                    entries: entries
                        .iter()
                        .filter_map(|e| Some((e.level, resolve(e.form)?)))
                        .collect(),
                }
            };
            // `SPLO` entries, which the views leave raw.
            let spells = || -> Vec<GlobalFormId> {
                sky_esp::Subrecords::new(body.data())
                    .filter_map(std::result::Result::ok)
                    .filter(|s| s.signature.0 == *b"SPLO")
                    .filter_map(|s| <[u8; 4]>::try_from(s.data).ok())
                    .filter_map(|b| resolve(FormRef(u32::from_le_bytes(b))))
                    .collect()
            };
            let model = |m: &Option<std::borrow::Cow<'_, str>>| {
                m.as_deref()
                    .filter(|p| !p.trim().is_empty())
                    .map(normalize_model_path)
            };
            Some(match &info.signature.0 {
                b"NPC_" => {
                    let n = decode::<Npc>(body)?;
                    Form::Npc(NpcInfo {
                        template: n.template.and_then(resolve),
                        template_flags: n.template_flags(),
                        female: n.is_female(),
                        race: n.race.and_then(resolve),
                        skin: n.skin.and_then(resolve),
                        outfit: n.default_outfit.and_then(resolve),
                        height: n.height.unwrap_or(1.0),
                        weight: n.weight.unwrap_or(0.0),
                        facegen: self.facegen_paths(id),
                        head_parts: resolve_all(&n.head_parts),
                        hair_color: n.hair_color.and_then(resolve),
                        skin_tone: n.texture_lighting,
                        face_morphs: n.face_morphs,
                        face_presets: n.face_presets,
                        face_texture: n.face_texture.and_then(resolve),
                        packages: resolve_all(&n.packages),
                        default_packages: n.default_packages.and_then(resolve),
                        inventory: n
                            .inventory
                            .iter()
                            .filter_map(|i| Some((resolve(i.item)?, i.count)))
                            .collect(),
                        acbs: n.base,
                        class: n.class.and_then(resolve),
                        stats: n.stats,
                        ai: n.ai_data,
                        factions: n
                            .factions
                            .iter()
                            .filter_map(|m| Some((resolve(m.faction)?, m.rank)))
                            .collect(),
                        combat_style: n.combat_style.and_then(resolve),
                        spells: spells(),
                        perks: n
                            .perks
                            .iter()
                            .filter_map(|&(p, rank)| Some((resolve(p)?, rank)))
                            .collect(),
                        crime_faction: n.crime_faction.and_then(resolve),
                        voice: n.voice.and_then(resolve),
                        tints: (n.tints.iter().take(MAX_LAYERS))
                            .map(|t| NpcTint {
                                index: t.index,
                                rgb: [t.color[0], t.color[1], t.color[2]],
                                value: t.value.min(100) as u8,
                            })
                            .collect(),
                    })
                }
                b"HDPT" => {
                    let h = decode::<Hdpt>(body)?;
                    let tri = |k| h.tri_file(k).map(normalize_model_path);
                    Form::HeadPart(HeadPartInfo {
                        edid: h.edid.to_string(),
                        part_type: h.part_type.unwrap_or_default(),
                        model: model(&h.model),
                        flags: h.flags.unwrap_or(0),
                        extra_parts: resolve_all(&h.extra_parts),
                        texture_set: h.texture_set.and_then(resolve),
                        valid_races: h.valid_races.and_then(resolve),
                        race_tri: tri(TriKind::Race),
                        tri: tri(TriKind::Tri),
                        chargen_tri: tri(TriKind::Chargen),
                    })
                }
                b"FLST" => Form::List(resolve_all(&decode::<Flst>(body)?.forms)),
                b"TXST" => {
                    let t = decode::<Txst>(body)?;
                    let path = |i: usize| {
                        t.textures[i]
                            .as_deref()
                            .filter(|p| !p.trim().is_empty())
                            .map(normalize_texture_path)
                    };
                    Form::TextureSet(TextureSetInfo {
                        textures: std::array::from_fn(path),
                    })
                }
                b"CLFM" => Form::Color(decode::<Clfm>(body)?.rgb()?),
                b"LVLN" => {
                    let l = decode::<Lvln>(body)?;
                    Form::LeveledNpc(leveled(l.flags, l.chance_none, &l.entries))
                }
                b"LVLI" => {
                    let l = decode::<Lvli>(body)?;
                    Form::LeveledItem(leveled(l.flags, l.chance_none, &l.entries))
                }
                b"LVSP" => {
                    let l = decode::<Lvsp>(body)?;
                    Form::LeveledSpell(leveled(l.flags, l.chance_none, &l.entries))
                }
                b"RACE" => {
                    let r = decode::<Race>(body)?;
                    let tints = r.head_data.each_ref().map(|h| {
                        (h.tints.iter().take(MAX_LAYERS))
                            .map(|l| TintLayer {
                                index: l.index,
                                kind: l.mask,
                                mask: match l.file.trim() {
                                    "" => String::new(),
                                    file => normalize_texture_path(file),
                                },
                                default: l.default.and_then(resolve),
                                presets: (l.presets.iter().take(MAX_PRESETS))
                                    .filter_map(|p| {
                                        Some(TintPreset {
                                            color: resolve(p.color)?,
                                            // [`tints::colored`] reads it.
                                            rgb: [0; 3],
                                            value: (p.value.clamp(0.0, 1.0) * 100.0).round() as u8,
                                        })
                                    })
                                    .collect(),
                            })
                            .collect()
                    });
                    Form::Race(RaceInfo {
                        tints,
                        skin: r.skin.and_then(resolve),
                        armor_race: r.armor_race.and_then(resolve),
                        skeletons: [model(&r.skeletons[0]), model(&r.skeletons[1])],
                        behaviors: [model(&r.behaviors[0]), model(&r.behaviors[1])],
                        height: [r.height(false), r.height(true)],
                        head_parts: [
                            resolve_all(r.head_parts(false)),
                            resolve_all(r.head_parts(true)),
                        ],
                        face_texture: [
                            r.default_face_texture(false).and_then(resolve),
                            r.default_face_texture(true).and_then(resolve),
                        ],
                        hair_color: [
                            r.hair_color(false).and_then(resolve),
                            r.hair_color(true).and_then(resolve),
                        ],
                        hair_colors: r.head_data.each_ref().map(|h| resolve_all(&h.hair_colors)),
                        face_textures: r
                            .head_data
                            .each_ref()
                            .map(|h| resolve_all(&h.face_textures)),
                        presets: r.head_data.each_ref().map(|h| resolve_all(&h.presets)),
                        morph_race: match r.morph_race.and_then(resolve) {
                            Some(m) => self.edid_of(m).unwrap_or_default(),
                            None => r.edid.to_string(),
                        },
                        face_types: r
                            .head_data
                            .each_ref()
                            .map(|h| [h.face_types[0], h.face_types[2], h.face_types[3]]),
                        vampire: r.keywords.forms.iter().any(|&k| {
                            resolve(k).and_then(|k| self.edid_of(k)).as_deref() == Some("Vampire")
                        }),
                        data: r.data,
                        spells: spells(),
                        attacks: r
                            .attacks
                            .iter()
                            .map(|a| RaceAttack {
                                event: a.event.clone(),
                                damage_mult: a.damage_mult,
                                flags: a.flags,
                                stagger: a.stagger,
                                attack_type: a.attack_type.and_then(resolve),
                                spell: a.spell.and_then(resolve),
                                stamina_mult: a.stamina_mult,
                                chance: a.chance,
                                attack_angle: a.attack_angle,
                                strike_angle: a.strike_angle,
                            })
                            .collect(),
                        decapitate_armor: r.decapitate_armors.map(|a| a.and_then(resolve)),
                        body_parts: r.body_part_data.and_then(resolve),
                    })
                }
                b"ARMO" => {
                    let a = decode::<Armo>(body)?;
                    Form::Armor(ArmorInfo {
                        slots: a.body.map_or(0, |b| b.slots),
                        addons: resolve_all(&a.addons),
                        rating: a.armor_rating.unwrap_or(0),
                        value: a.data.map_or(0, |d| d.value),
                        armor_type: a.body.map_or(0, |b| b.armor_type),
                        weight: a
                            .data
                            .map(|d| d.weight)
                            .filter(|w| w.is_finite() && *w > 0.0)
                            .unwrap_or(0.0),
                        form: Some(id),
                    })
                }
                b"ARMA" => {
                    let a = decode::<Arma>(body)?;
                    let slider = |i: usize| {
                        a.data
                            .is_some_and(|d| d.weight_slider[i] & WEIGHT_SLIDER_ENABLED != 0)
                    };
                    Form::Addon(AddonInfo {
                        slots: a.body.map_or(0, |b| b.slots),
                        race: a.race.and_then(resolve),
                        additional_races: resolve_all(&a.additional_races),
                        models: [model(&a.models[0]), model(&a.models[1])],
                        first_person: [model(&a.first_person[0]), model(&a.first_person[1])],
                        weight_slider: [slider(0), slider(1)],
                        priority: [a.priority(false), a.priority(true)],
                        alternate: a.alternate_textures.clone().map(|list| {
                            list.into_iter()
                                .filter_map(|t| {
                                    Some((t.name.into_owned(), resolve(t.texture_set)?))
                                })
                                .collect()
                        }),
                    })
                }
                b"OTFT" => Form::Outfit(resolve_all(&decode::<Otft>(body)?.items)),
                b"CLAS" => Form::Class(decode::<Clas>(body)?.data?),
                b"WEAP" => {
                    let w = decode::<Weap>(body)?;
                    let st = w.stats.unwrap_or_default();
                    Form::Weapon(WeaponInfo {
                        model: model(&w.model),
                        damage: w.data.map_or(0, |d| d.damage),
                        weight: w.data.map_or(0.0, |d| d.weight),
                        value: w.data.map_or(0, |d| d.value),
                        animation_type: st.animation_type,
                        speed: st.speed,
                        reach: st.reach,
                        skill: st.skill,
                        stagger: st.stagger,
                        flags: st.flags,
                        crit_damage: w.crit.map_or(0, |c| c.damage),
                        crit_mult: w.crit.map_or(0.0, |c| c.percent_mult),
                        crit_effect: w.crit.and_then(|c| resolve(c.effect)),
                        crit_on_death: w.crit.is_some_and(|c| c.flags & 1 != 0),
                        range_min: st.range_min,
                        range_max: st.range_max,
                        enchantment: w.enchantment.and_then(resolve),
                        charge: w.enchantment_amount.unwrap_or(0),
                    })
                }
                b"AMMO" => {
                    let a = decode::<sky_records::Ammo>(body)?;
                    let d = a.data.unwrap_or_default();
                    Form::Ammo(AmmoInfo {
                        model: model(&a.model),
                        damage: d.damage,
                        value: d.value,
                        bolt: d.is_bolt(),
                        non_playable: d.flags & sky_records::ranged::AMMO_NON_PLAYABLE != 0,
                        projectile: resolve(d.projectile),
                    })
                }
                b"PROJ" => {
                    let p = decode::<sky_records::Proj>(body)?;
                    let d = p.data.unwrap_or_default();
                    Form::Projectile(ProjectileInfo {
                        model: model(&p.model),
                        kind: d.kind,
                        gravity: d.gravity,
                        speed: d.speed,
                        range: d.range,
                        collision_radius: d.collision_radius,
                        lifetime: d.lifetime,
                        cone_spread: d.cone_spread,
                        light: resolve(d.light),
                        explosion: resolve(d.explosion),
                        explodes: d.flags & sky_records::ranged::PROJ_EXPLOSION != 0,
                        proximity: d.proximity,
                        decal: resolve(d.decal),
                    })
                }
                b"CSTY" => Form::CombatStyle(decode::<sky_records::Csty>(body)?.style()),
                _ => return None,
            })
        })?
        .ok()
        .flatten()
    }
}

/// FaceGen head paths for the record `local_id` (its FormID; the
/// load-order byte is dropped) known to `plugins`, the defining plugin
/// first: the file under the defining plugin, then under the overriding
/// plugins from the last one back. Vanilla files sit under the defining
/// plugin; the override fallback is our own choice (unverified).
pub fn facegen_candidates(plugins: &[&str], local_id: u32) -> Vec<String> {
    let path = |p: &str| {
        format!(
            "meshes/actors/character/facegendata/facegeom/{}/{:08x}.nif",
            p.to_ascii_lowercase(),
            local_id & 0x00FF_FFFF
        )
    };
    let mut out: Vec<String> = plugins.first().map(|p| path(p)).into_iter().collect();
    for p in plugins.iter().skip(1).rev() {
        let c = path(p);
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

fn decode<'a, V: RecordView<'a>>(body: &'a RecordBody<'_>) -> Option<V> {
    V::decode(body, false).ok()
}

impl ActorRecords for World<'_> {
    fn form(&self, id: GlobalFormId) -> Option<Form> {
        self.reduce(id)
    }

    fn carried_light(&self, id: GlobalFormId) -> bool {
        self.item_info(id)
            .is_some_and(|i| i.kind == crate::items::ItemType::Light)
    }

    fn leveled_items(&self, id: GlobalFormId) -> Option<LeveledItems> {
        World::leveled_items(self, id)
    }

    fn exists(&self, path: &str) -> bool {
        self.asset_probe.as_ref().is_none_or(|probe| probe(path))
    }

    fn pick_level(&self, seed: u64) -> u16 {
        // A look: reading who an actor is decides nothing (see
        // [`crate::leveling`]).
        self.look_level(GlobalFormId(seed))
    }
}

#[cfg(test)]
#[path = "actors_tests.rs"]
mod tests;
