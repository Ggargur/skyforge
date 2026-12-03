//! VM object handles and the Papyrus type of each record type.

use sky_loadorder::GlobalFormId;
use sky_papyrus::Handle;

/// The player's reference (`PlayerRef`, `00000014`).
pub const PLAYER_REF: GlobalFormId = GlobalFormId(0x14);
/// The player's base actor (`Player`, `00000007`).
pub const PLAYER_BASE: GlobalFormId = GlobalFormId(0x7);

/// Bit marking a quest alias handle; the low bits index the alias table.
/// Form handles are the `GlobalFormId` itself, whose top bits (the plugin
/// position) never reach bit 62.
const ALIAS_TAG: u64 = 1 << 62;

/// What a VM handle stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Form(GlobalFormId),
    /// Index into the runtime's alias table.
    Alias(usize),
}

/// The handle of a form or reference.
pub fn form_handle(id: GlobalFormId) -> Handle {
    Handle(id.0)
}

pub(crate) fn alias_handle(index: usize) -> Handle {
    Handle(ALIAS_TAG | index as u64)
}

pub(crate) fn target(h: Handle) -> Target {
    if h.0 & ALIAS_TAG != 0 {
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
        b"SNDR" => "Sound",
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
