//! VM object handles and the Papyrus type of each record type.

use sky_loadorder::{GlobalFormId, LoadOrder};
use sky_papyrus::Handle;

/// Local id of the player's reference (`PlayerRef`, `00000014`).
const PLAYER_REF_ID: u32 = 0x14;
/// Local id of the player's base actor (`Player`, `00000007`).
const PLAYER_BASE_ID: u32 = 0x7;

/// Position of `Skyrim.esm`, which defines the player; plugin 0 when it is
/// not loaded (test setups).
fn player_plugin(order: &LoadOrder) -> u32 {
    order
        .index_of("Skyrim.esm")
        .and_then(|i| u32::try_from(i).ok())
        .unwrap_or(0)
}

/// The player's reference (`PlayerRef`, `Skyrim.esm:000014`).
pub fn player_ref(order: &LoadOrder) -> GlobalFormId {
    GlobalFormId::new(player_plugin(order), PLAYER_REF_ID)
}

/// The player's base actor (`Player`, `Skyrim.esm:000007`).
pub fn player_base(order: &LoadOrder) -> GlobalFormId {
    GlobalFormId::new(player_plugin(order), PLAYER_BASE_ID)
}

/// Bit marking a quest alias handle; the low bits index the alias table.
/// Form handles are the `GlobalFormId` itself, whose top bits (the plugin
/// position) never reach bit 62.
const ALIAS_TAG: u64 = 1 << 62;
/// Bit marking the handle of an effect on an actor (an
/// `ActiveMagicEffect`); the low 32 bits are the effect's id.
const EFFECT_TAG: u64 = 1 << 63;

/// What a VM handle stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Form(GlobalFormId),
    /// Index into the runtime's alias table.
    Alias(usize),
    /// The id of an effect on an actor ([`crate::magic::ActiveEffect`]).
    Effect(u32),
}

/// The handle of a form or reference.
pub fn form_handle(id: GlobalFormId) -> Handle {
    Handle(id.0)
}

pub fn alias_handle(index: usize) -> Handle {
    Handle(ALIAS_TAG | index as u64)
}

/// The handle of an effect on an actor.
pub fn effect_handle(id: u32) -> Handle {
    Handle(EFFECT_TAG | u64::from(id))
}

pub fn handle_target(h: Handle) -> Target {
    if h.0 & EFFECT_TAG != 0 {
        Target::Effect(h.0 as u32)
    } else if h.0 & ALIAS_TAG != 0 {
        Target::Alias((h.0 & !ALIAS_TAG) as usize)
    } else {
        Target::Form(GlobalFormId(h.0))
    }
}

/// The Papyrus script type of a record type (`Form` when unknown). Names
/// follow the vanilla script library (`Activator.psc`, `Static.psc`, ...).
pub fn papyrus_type(sig: [u8; 4]) -> &'static str {
    match &sig {
        b"REFR" => "ObjectReference",
        b"ACHR" => "Actor",
        b"QUST" => "Quest",
        b"GLOB" => "GlobalVariable",
        b"NPC_" => "ActorBase",
        b"ACTI" => "Activator",
        b"TACT" => "TalkingActivator",
        b"FURN" => "Furniture",
        b"FLOR" => "Flora",
        b"DOOR" => "Door",
        b"CONT" => "Container",
        b"STAT" | b"MSTT" => "Static",
        b"LIGH" => "Light",
        b"MISC" => "MiscObject",
        b"KEYM" => "Key",
        b"WEAP" => "Weapon",
        b"ARMO" => "Armor",
        b"AMMO" => "Ammo",
        b"BOOK" => "Book",
        b"ALCH" => "Potion",
        b"INGR" => "Ingredient",
        b"SLGM" => "SoulGem",
        b"SCRL" => "Scroll",
        b"SPEL" => "Spell",
        b"SHOU" => "Shout",
        b"WOOP" => "WordOfPower",
        b"MGEF" => "MagicEffect",
        b"ENCH" => "Enchantment",
        b"PERK" => "Perk",
        b"KYWD" => "Keyword",
        b"LCRT" => "LocationRefType",
        b"FACT" => "Faction",
        b"CLAS" => "Class",
        b"RACE" => "Race",
        b"OTFT" => "Outfit",
        b"LCTN" => "Location",
        b"CELL" => "Cell",
        b"WRLD" => "WorldSpace",
        b"MESG" => "Message",
        b"SCEN" => "Scene",
        b"DIAL" => "Topic",
        b"INFO" => "TopicInfo",
        b"PACK" => "Package",
        b"IDLE" => "Idle",
        b"SOUN" => "Sound",
        b"SNDR" => "SoundDescriptor",
        b"SNCT" => "SoundCategory",
        b"MUSC" => "MusicType",
        b"FLST" => "FormList",
        b"LVLI" => "LeveledItem",
        b"LVLN" => "LeveledActor",
        b"LVSP" => "LeveledSpell",
        b"EXPL" => "Explosion",
        b"PROJ" => "Projectile",
        b"HAZD" => "Hazard",
        b"IMAD" => "ImageSpaceModifier",
        b"EFSH" => "EffectShader",
        b"ARTO" => "Art",
        b"RFCT" => "VisualEffect",
        b"IPDS" => "ImpactDataSet",
        b"VTYP" => "VoiceType",
        b"WTHR" => "Weather",
        b"ECZN" => "EncounterZone",
        b"EQUP" => "EquipSlot",
        b"ASTP" => "AssociationType",
        b"TREE" => "TreeObject",
        b"COBJ" => "ConstructibleObject",
        b"SPGD" => "ShaderParticleGeometry",
        _ => "Form",
    }
}
