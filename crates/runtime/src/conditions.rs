//! Conditions over the game state: the runtime's answers to condition
//! queries, a stage's passing log entries and the alias fill types.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use sky_conditions::{Cond, Param, Persuasion, Queries, Subjects};
use sky_loadorder::GlobalFormId;
use sky_papyrus::Vm;
use sky_records::package::interrupt;
use sky_records::quest::{
    ALIAS_ALLOW_DEAD, ALIAS_ALLOW_DESTROYED, ALIAS_ALLOW_DISABLED, ALIAS_ALLOW_RESERVED,
    ALIAS_ALLOW_REUSE_IN_QUEST, ALIAS_INITIALLY_DISABLED, ALIAS_MATCHING_CLOSEST,
    ALIAS_MATCHING_IN_LOADED_AREA, ALIAS_OPTIONAL, ALIAS_RESERVES, AliasKind,
};
use sky_records::{Lctn, RecordView};

use crate::handle::form_handle;
use crate::inventory::MAX_HELD;
use crate::quest::{AliasDef, AliasFill, QuestDef};
use crate::state::{RefState, State};

/// `GetIsID`.
const GET_IS_ID: u16 = 72;

/// Local id of `GameHour` in `Skyrim.esm`.
pub(crate) const GAME_HOUR: u32 = 0x38;

/// Plugin index of references created at runtime (created reference
/// aliases): never a load-order position, and below the alias handle tag.
pub const CREATED_PLUGIN: u32 = 0x3FFF_FFFF;
/// Longest parent-location chain followed (guards against cycles).
const MAX_LOCATION_DEPTH: usize = 64;
/// Skyrim.esm's `ActorTypeUndead` keyword (the master loads first).
const ACTOR_TYPE_UNDEAD: u32 = 0x13796;

/// A unique actor of a location (`LCUN`/`ACUN`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UniqueActor {
    pub npc: GlobalFormId,
    pub actor: Option<GlobalFormId>,
    pub location: Option<GlobalFormId>,
}

/// An enable point of a location (`LCEP`/`ACEP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocationEnablePoint {
    pub reference: GlobalFormId,
    pub parent: Option<GlobalFormId>,
    pub flags: u8,
}

/// What a `LCTN` gives conditions and fills, merged over every version of
/// the record.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LocationLists {
    /// `PNAM` of the last version that has one.
    pub parent: Option<GlobalFormId>,
    /// Special references as (ref type, reference).
    pub special: Vec<(GlobalFormId, GlobalFormId)>,
    /// Persistent references.
    pub persistent: Vec<GlobalFormId>,
    pub unique: Vec<UniqueActor>,
    pub enable_points: Vec<LocationEnablePoint>,
}

/// One list of one version of a `LCTN`: the `LC..` and `AC..` entries and
/// the keys the `RC..` list removes.
struct ListDelta<T> {
    master: Vec<T>,
    added: Vec<T>,
    removed: Vec<GlobalFormId>,
}

/// One version of a `LCTN`.
struct LctnVersion {
    parent: Option<GlobalFormId>,
    special: ListDelta<(GlobalFormId, GlobalFormId)>,
    persistent: ListDelta<GlobalFormId>,
    unique: ListDelta<UniqueActor>,
    enable_points: ListDelta<LocationEnablePoint>,
}

/// Merges one list over the versions in load order. A version's `RC..`
/// removes entries (by `key`) from the earlier versions only, before the
/// version's own `LC..` and `AC..` entries are added, so a later version
/// can add back what an earlier one removed and an entry a version both
/// adds and removes stays. An entry already present is not repeated.
fn merge_versions<T: Copy + PartialEq>(
    versions: &[LctnVersion],
    list: impl Fn(&LctnVersion) -> &ListDelta<T>,
    key: impl Fn(&T) -> GlobalFormId,
) -> Vec<T> {
    let mut out: Vec<T> = Vec::new();
    for v in versions {
        let d = list(v);
        out.retain(|e| !d.removed.contains(&key(e)));
        for e in d.master.iter().chain(&d.added) {
            if !out.contains(e) {
                out.push(*e);
            }
        }
    }
    out
}

/// Caches built on first use.
#[derive(Default)]
pub(crate) struct Lookups {
    /// Persistent, non-deleted `REFR`/`ACHR`, in FormID order.
    pub(crate) persistent: Option<Arc<Vec<GlobalFormId>>>,
    /// The placed actors among them.
    pub(crate) persistent_actors: Option<Arc<Vec<GlobalFormId>>>,
    /// The factions each of those has by its records, and the level its
    /// templates were picked at.
    pub(crate) base_factions: HashMap<GlobalFormId, (u16, Vec<(GlobalFormId, i8)>)>,
    /// [`State::narrowed_refs`]'s index of the persistent references.
    pub(crate) ref_index: Option<Arc<crate::alias_index::RefIndex>>,
    /// No alias candidate list is narrowed (tests compare).
    pub(crate) scan_all: bool,
    /// Alias candidates whose match conditions were run.
    pub(crate) candidates_tried: u64,
    /// Every `LCTN`, in FormID order.
    pub(crate) all_locations: Option<Arc<Vec<GlobalFormId>>>,
    pub(crate) locations: HashMap<GlobalFormId, Arc<LocationLists>>,
    /// The location of each cell asked about: a cell record may be
    /// compressed, and scenes and packages ask often.
    pub(crate) cell_locations: HashMap<GlobalFormId, Option<GlobalFormId>>,
    /// The dead of each base ([`State::dead_count`]), counted over all
    /// references at the first ask after a death or a return to life.
    pub(crate) dead: Option<HashMap<GlobalFormId, u32>>,
    /// The regions of the last cell asked about.
    pub(crate) regions: Option<(GlobalFormId, Arc<Vec<GlobalFormId>>)>,
    /// References created so far.
    pub(crate) created: u32,
}

/// The condition functions that read a speaker's own fixed traits: `GetIsSex`
/// (70), `GetIsID` (72) and `GetIsVoiceType` (426). Sex and voice follow
/// a leveled actor's pick, so what is kept of them holds for one level of
/// the speaker (`SpeakerCache`). A script can change a
/// form list a voice type is looked up in, which is not allowed for.
pub(crate) const SPEAKER_FIXED: [u16; 3] = [70, 72, 426];

/// Factions one of which `conditions` cannot do without: those of the
/// first OR group (or lone condition) that is nothing but `GetInFaction ==
/// 1` on the reference itself.
fn needed_factions(conditions: &[Cond]) -> Option<Vec<GlobalFormId>> {
    const GET_IN_FACTION: u16 = 71;
    let faction = |c: &Cond| {
        let asks = c.function == GET_IN_FACTION
            && c.run_on == sky_records::condition::RunOn::Subject
            && !c.swap_subject_target
            && c.operator == Some(sky_records::condition::Operator::Equal)
            && c.against == sky_conditions::Against::Float(1.0);
        match c.params[0] {
            sky_conditions::Param::Form(f) if asks => f,
            _ => None,
        }
    };
    // A group runs on to the first condition without the OR flag.
    conditions
        .split_inclusive(|c| !c.or)
        .find_map(|group| group.iter().map(faction).collect())
}

/// Condition queries answered from the state, for conditions of `quest`.
/// With a VM, `GetVMQuestVariable` reads the quest's script variables;
/// without, what [`crate::script_values`] last copied out of it.
pub(crate) struct StateQueries<'a> {
    pub st: &'a mut State,
    pub quest: GlobalFormId,
    pub vm: Option<&'a Vm>,
}

impl StateQueries<'_> {
    fn alias(&mut self, alias: i32, kind: AliasKind) -> Option<GlobalFormId> {
        let alias = u32::try_from(alias).ok()?;
        let slot = self.st.alias_slot(self.quest, alias)?;
        let a = self.st.aliases.get(slot)?;
        (a.kind == kind).then_some(a.filled).flatten()
    }
}

/// The place of `id` in the order drawn with `seed` (a splitmix64 step).
fn drawn(seed: u64, id: GlobalFormId) -> u64 {
    let mut x = seed ^ id.0.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// The number `GetIsObjectType` has for the records of a type (xEdit's
/// `wbFormTypeEnum`; only what can be placed, carried or cast).
fn object_type(sig: &[u8; 4]) -> Option<i32> {
    const TYPES: [&[u8]; 23] = [
        b"ACTI", b"ARMO", b"BOOK", b"CONT", b"DOOR", b"INGR", b"LIGH", b"MISC", b"STAT", b"GRAS",
        b"TREE", b"", b"WEAP", b"NPC_", b"LVLN", b"SPEL", b"ENCH", b"ALCH", b"LVLI", b"KEYM",
        b"AMMO", b"FLOR", b"FURN",
    ];
    let i = TYPES.iter().position(|t| *t == sig.as_slice())?;
    i32::try_from(i).ok()
}

/// The name of the actor value with index `value` (condition parameters
/// carry the index).
pub(crate) fn actor_value_name(value: i32) -> Option<&'static str> {
    /// Indices 45 to 163, after [`crate::actor_values::NAMES`] (xEdit's
    /// actor value enumeration; UESP "Skyrim Mod:Actor Value Indices"
    /// from 78: the skill `Mod`, `PowerMod` and `SkillAdvance` values
    /// that Fortify Smithing, Alchemy and Enchanting change).
    const MORE: [&str; 119] = [
        "diseaseresist",
        "perceptioncondition",
        "endurancecondition",
        "leftattackcondition",
        "rightattackcondition",
        "leftmobilitycondition",
        "rightmobilitycondition",
        "braincondition",
        "paralysis",
        "invisibility",
        "nighteye",
        "detectliferange",
        "waterbreathing",
        "waterwalking",
        "ignorecrippledlimbs",
        "fame",
        "infamy",
        "jumpingbonus",
        "wardpower",
        "rightitemcharge",
        "armorperks",
        "shieldperks",
        "warddeflection",
        "variable01",
        "variable02",
        "variable03",
        "variable04",
        "variable05",
        "variable06",
        "variable07",
        "variable08",
        "variable09",
        "variable10",
        "bowspeedbonus",
        "favoractive",
        "favorsperday",
        "favorsperdaytimer",
        "leftitemcharge",
        "absorbchance",
        "blindness",
        "weaponspeedmult",
        "shoutrecoverymult",
        "bowstaggerbonus",
        "telekinesis",
        "favorpointsbonus",
        "lastbribedintimidated",
        "lastflattered",
        "movementnoisemult",
        "bypassvendorstolencheck",
        "bypassvendorkeywordcheck",
        "waitingforplayer",
        "onehandedmod",
        "twohandedmod",
        "marksmanmod",
        "blockmod",
        "smithingmod",
        "heavyarmormod",
        "lightarmormod",
        "pickpocketmod",
        "lockpickingmod",
        "sneakmod",
        "alchemymod",
        "speechcraftmod",
        "alterationmod",
        "conjurationmod",
        "destructionmod",
        "illusionmod",
        "restorationmod",
        "enchantingmod",
        "onehandedskilladvance",
        "twohandedskilladvance",
        "marksmanskilladvance",
        "blockskilladvance",
        "smithingskilladvance",
        "heavyarmorskilladvance",
        "lightarmorskilladvance",
        "pickpocketskilladvance",
        "lockpickingskilladvance",
        "sneakskilladvance",
        "alchemyskilladvance",
        "speechcraftskilladvance",
        "alterationskilladvance",
        "conjurationskilladvance",
        "destructionskilladvance",
        "illusionskilladvance",
        "restorationskilladvance",
        "enchantingskilladvance",
        "leftweaponspeedmult",
        "dragonsouls",
        "combathealthregenmult",
        "onehandedpowermod",
        "twohandedpowermod",
        "marksmanpowermod",
        "blockpowermod",
        "smithingpowermod",
        "heavyarmorpowermod",
        "lightarmorpowermod",
        "pickpocketpowermod",
        "lockpickingpowermod",
        "sneakpowermod",
        "alchemypowermod",
        "speechcraftpowermod",
        "alterationpowermod",
        "conjurationpowermod",
        "destructionpowermod",
        "illusionpowermod",
        "restorationpowermod",
        "enchantingpowermod",
        "dragonrend",
        "attackdamagemult",
        "healratemult",
        "magickaratemult",
        "staminaratemult",
        "werewolfperks",
        "vampireperks",
        "grabactoroffset",
        "grabbed",
        "deprecated05",
        "reflectdamage",
    ];
    let i = usize::try_from(value).ok()?;
    let names = &crate::actor_values::NAMES;
    names
        .get(i)
        .or_else(|| MORE.get(i.checked_sub(names.len())?))
        .copied()
}

/// The index of the actor value named `name` (canonical, lowercase).
pub(crate) fn actor_value_index(name: &str) -> Option<i32> {
    (0..164).find(|&i| actor_value_name(i) == Some(name))
}

impl Queries for StateQueries<'_> {
    fn crafting(&mut self) -> Option<sky_conditions::Crafting> {
        self.st.crafting.ep
    }
    fn advancing_skill(&mut self) -> Option<i32> {
        self.st.progression.advancing
    }
    fn form_has_keyword(&mut self, form: GlobalFormId, keyword: GlobalFormId) -> bool {
        self.st.keywords(form).contains(&keyword)
    }
    fn global_value(&mut self, global: GlobalFormId) -> Option<f32> {
        self.st.global(global)
    }
    fn game_hour(&mut self) -> Option<f32> {
        // `GameHour` of the player's plugin (Skyrim.esm), which the host
        // keeps up to date.
        self.st.game_hour()
    }
    fn current_weather(&mut self) -> Option<GlobalFormId> {
        self.st.weather.state.current
    }
    fn weather_classification(&mut self) -> Option<i32> {
        self.st.current_weather_class()
    }
    fn is_locked(&mut self, reference: GlobalFormId) -> Option<bool> {
        Some(self.st.reference(reference)?.locked)
    }
    fn has_been_eaten(&mut self, reference: GlobalFormId) -> bool {
        self.st.race_switch.eaten.contains(&reference)
    }
    fn is_unlocked_door(&mut self, reference: GlobalFormId) -> bool {
        let shut = self.st.reference(reference).map(|r| (r.base, r.locked));
        let Some((Some(base), false)) = shut else {
            return false;
        };
        self.st.form_type(base) == "Door"
    }
    fn has_3d(&mut self, reference: GlobalFormId) -> Option<bool> {
        Some(self.st.has_3d(reference))
    }
    fn scene_action_complete(&mut self, scene: GlobalFormId, action: i32) -> Option<bool> {
        self.st
            .scene_action_complete(scene, u32::try_from(action).ok()?)
    }
    fn quest_stage(&mut self, quest: GlobalFormId) -> i32 {
        self.st.quests.get(&quest).map_or(0, |q| q.stage)
    }
    fn quest_stage_done(&mut self, quest: GlobalFormId, stage: i32) -> bool {
        let Ok(stage) = u16::try_from(stage) else {
            return false;
        };
        self.st
            .quests
            .get(&quest)
            .is_some_and(|q| q.stages_done.contains(&stage))
    }
    fn quest_running(&mut self, quest: GlobalFormId) -> bool {
        self.st.quests.get(&quest).is_some_and(|q| q.running)
    }
    fn quest_completed(&mut self, quest: GlobalFormId) -> bool {
        self.st.quests.get(&quest).is_some_and(|q| q.completed)
    }
    fn quest_variable(&mut self, quest: GlobalFormId, name: &str) -> Option<f32> {
        let Some(vm) = self.vm else {
            return self.st.script_values.get(quest, name);
        };
        let def = self.st.quest_def(quest)?;
        def.scripts.iter().find_map(|s| {
            vm.get_variable(form_handle(quest), &s.name, name)
                .map(crate::script_values::number)
        })
    }
    fn alias_ref(&mut self, alias: i32) -> Option<GlobalFormId> {
        self.alias(alias, AliasKind::Reference)
    }
    fn alias_location(&mut self, alias: i32) -> Option<GlobalFormId> {
        self.alias(alias, AliasKind::Location)
    }
    fn event_form(&mut self, member: [u8; 2]) -> Option<GlobalFormId> {
        self.st.event_data(self.quest)?.member(member)
    }
    fn event_value(&mut self, member: [u8; 2]) -> Option<f32> {
        self.st.event_data(self.quest)?.value(member)
    }
    fn base_object(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        self.st.reference(reference)?.base
    }
    fn is_disabled(&mut self, reference: GlobalFormId) -> bool {
        self.st.is_disabled(reference)
    }
    fn map_marker_visible(&mut self, reference: GlobalFormId) -> f32 {
        self.st.map_marker_visible(reference)
    }
    fn is_actor(&mut self, reference: GlobalFormId) -> bool {
        self.st.is_actor(reference)
    }
    fn is_dead(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_dead(actor).unwrap_or(false)
    }
    /// TODO(unverified): the CK wiki's "IsInScene" page says nothing;
    /// read as having a part in a playing scene, a paused one too.
    fn in_scene(&mut self, actor: GlobalFormId) -> bool {
        !self.st.parts_of(actor).is_empty()
    }
    fn dead_count(&mut self, base: GlobalFormId) -> Option<i32> {
        Some(i32::try_from(self.st.dead_count(base)).unwrap_or(i32::MAX))
    }
    fn faction_rank(&mut self, actor: GlobalFormId, faction: GlobalFormId) -> Option<i32> {
        self.st.faction_rank(actor, faction)
    }
    fn race(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.st.actor_race(actor)
    }
    fn is_female(&mut self, actor: GlobalFormId) -> Option<bool> {
        self.st.actor_is_female(actor)
    }
    fn is_child(&mut self, actor: GlobalFormId) -> bool {
        self.st.actor_is_child(actor)
    }
    fn level(&mut self, actor: GlobalFormId) -> Option<i32> {
        self.st.actor_level(actor)
    }
    fn has_keyword(&mut self, form: GlobalFormId, keyword: GlobalFormId) -> bool {
        // A condition also sees the effects of these; a script does not:
        // "HasKeyword - Form" (CK wiki) leaves potions and ingredients out
        // for the script function and names no scroll or enchantment.
        // TODO(unverified): that the condition counts them (perks ask for
        // `MagicAlchBeneficial`, which only magic effects carry).
        self.st.has_keyword(form, keyword)
            || matches!(
                self.st.form_type(form),
                "Scroll" | "Enchantment" | "Potion" | "Ingredient"
            ) && self.st.effects_have_keyword(form, keyword)
    }
    fn location_cleared(&mut self, location: GlobalFormId) -> bool {
        self.st.location_cleared(location)
    }
    fn ref_types(&mut self, reference: GlobalFormId) -> Vec<GlobalFormId> {
        self.st
            .reference(reference)
            .map(|r| r.ref_types.clone())
            .unwrap_or_default()
    }
    fn location_has_ref_type(&mut self, location: GlobalFormId, ref_type: GlobalFormId) -> bool {
        self.st
            .location_info(location)
            .is_some_and(|l| l.special.iter().any(|(t, _)| *t == ref_type))
    }
    fn in_cell(&mut self, reference: GlobalFormId, cell: GlobalFormId) -> bool {
        self.st.standing_cell(reference) == Some(cell)
    }
    fn current_location(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        self.st.current_location(reference)
    }
    fn editor_location(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        match self.st.reference(reference) {
            Some(r) => r.editor_location,
            // A location alias being filled asks it of each location,
            // which is its own.
            None => self.st.location_info(reference).map(|_| reference),
        }
    }
    fn filling_persist_location(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        if !self.st.filling {
            return None;
        }
        self.st.reference(reference)?.persist_location
    }
    fn parent_location(&mut self, location: GlobalFormId) -> Option<GlobalFormId> {
        self.st.parent_location(location)
    }
    fn linked_ref(
        &mut self,
        reference: GlobalFormId,
        keyword: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        self.st.linked_ref(reference, keyword)
    }
    fn random_percent(&mut self) -> i32 {
        (self.st.next_random() % 100) as i32
    }
    fn combat_target(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.st.combat_target(actor)
    }
    fn player(&mut self) -> Option<GlobalFormId> {
        Some(self.st.player)
    }
    fn position(&mut self, reference: GlobalFormId) -> Option<[f32; 3]> {
        self.st.reference(reference).map(|r| r.position)
    }
    fn distance(&mut self, a: GlobalFormId, b: GlobalFormId) -> Option<f32> {
        self.st.distance(a, b)
    }
    fn player_in_region(&mut self, region: GlobalFormId) -> Option<bool> {
        let cell = self.st.parent_cell(self.st.player);
        Some(cell.is_some_and(|c| self.st.regions_of(c).contains(&region)))
    }
    fn is_swimming(&mut self, actor: GlobalFormId) -> Option<bool> {
        // Nobody else swims yet.
        (actor == self.st.player).then_some(self.st.player_swimming)
    }
    fn is_over_encumbered(&mut self, actor: GlobalFormId) -> Option<bool> {
        Some(self.st.is_over_encumbered(actor))
    }
    fn talked_to_player(&mut self, actor: GlobalFormId) -> bool {
        self.st.dialogue.talked.contains(&actor)
    }
    fn current_package(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.st.actors.packages.get(&actor).copied()
    }
    fn in_dialogue_with_player(&mut self, actor: GlobalFormId) -> bool {
        self.st.dialogue.with == Some(actor)
    }
    fn has_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> bool {
        self.st.has_spell(actor, spell).unwrap_or(false)
    }
    fn has_perk(&mut self, actor: GlobalFormId, perk: GlobalFormId) -> bool {
        self.st.has_perk(actor, perk)
    }
    fn is_sneaking(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_sneaking(actor)
    }
    fn is_blocking(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_blocking(actor)
    }
    fn is_dual_casting(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_dual_casting(actor)
    }
    fn effect_was_dual_cast(&mut self) -> bool {
        self.st.effect_was_dual_cast()
    }
    fn is_sprinting(&mut self, actor: GlobalFormId) -> Option<bool> {
        Some(self.st.is_sprinting(actor))
    }
    fn is_attack_type(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> Option<bool> {
        Some(self.st.attack_type(actor) == Some(keyword))
    }
    fn equipped_item_type(&mut self, actor: GlobalFormId, hand: i32) -> Option<f32> {
        let hand = usize::try_from(hand).ok()?;
        Some(self.st.equipped_item_type(actor, hand) as f32)
    }
    fn detects(&mut self, detector: GlobalFormId, target: GlobalFormId) -> bool {
        self.st.detects(detector, target)
    }
    fn weapon_skill(&mut self, weapon: GlobalFormId) -> Option<i32> {
        self.st.weapon_skill(weapon)
    }
    fn spell_skill(&mut self, spell: GlobalFormId) -> Option<i32> {
        let name = self.st.magic_item(spell)?.skill()?;
        actor_value_index(name)
    }
    fn spell_has_keyword(&mut self, spell: GlobalFormId, keyword: GlobalFormId) -> bool {
        self.st.effects_have_keyword(spell, keyword)
    }
    fn spell_casting_perk(&mut self, spell: GlobalFormId) -> Option<GlobalFormId> {
        self.st.magic_item(spell)?.casting_perk
    }
    fn worn_has_keyword(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> bool {
        self.st.worn_has_keyword(actor, keyword)
    }
    fn worn_apparel_keyword_count(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> u32 {
        self.st.worn_apparel_keyword_count(actor, keyword)
    }
    fn has_magic_effect(&mut self, actor: GlobalFormId, effect: GlobalFormId) -> bool {
        self.st.has_magic_effect(actor, effect)
    }
    fn actor_value_percent(&mut self, actor: GlobalFormId, value: i32) -> Option<f32> {
        let name = actor_value_name(value)?;
        self.st.av_percentage(actor, name)
    }
    fn allowed_to_fly(&mut self, actor: GlobalFormId) -> Option<bool> {
        Some(self.st.allowed_to_fly(actor))
    }
    fn is_guard(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_guard(actor)
    }
    fn crime_gold(&mut self, faction: GlobalFormId, kind: u8) -> f32 {
        let b = self.st.crime_gold(faction);
        (match kind {
            1 => b.violent,
            2 => b.nonviolent,
            _ => b.total(),
        }) as f32
    }
    fn crime_faction(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.st.actor_crime_faction(actor)
    }
    fn is_trespassing(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_trespassing(actor)
    }
    fn days_in_jail(&mut self) -> f32 {
        self.st.days_in_jail() as f32
    }
    fn is_alarmed(&mut self, actor: GlobalFormId) -> bool {
        // TODO(unverified): an alarmed actor is any that knows of a
        // crime; here the guard that is arresting the player.
        self.st.arresting() == Some(actor)
    }
    fn can_pay_crime_gold(&mut self, actor: GlobalFormId) -> bool {
        self.st
            .actor_crime_faction(actor)
            .is_some_and(|f| self.st.can_pay_crime_gold(f))
    }
    fn actor_value(&mut self, actor: GlobalFormId, value: i32) -> Option<f32> {
        let name = actor_value_name(value)?;
        self.st.av_get(actor, name)
    }
    fn base_actor_value(&mut self, actor: GlobalFormId, value: i32) -> Option<f32> {
        let name = actor_value_name(value)?;
        self.st.av_base(actor, name)
    }
    fn is_in_interior(&mut self, reference: GlobalFormId) -> bool {
        self.st.standing_cell(reference).is_some_and(|c| {
            matches!(
                self.st.world.cell_space(c),
                Some(sky_world::CellSpace::Interior)
            )
        })
    }
    fn parent_cell(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        self.st.standing_cell(reference)
    }
    fn worldspace(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        let cell = self.st.standing_cell(reference)?;
        match self.st.world.cell_space(cell)? {
            sky_world::CellSpace::Exterior { world, .. } => Some(world),
            sky_world::CellSpace::Interior => None,
        }
    }
    fn form_list(&mut self, list: GlobalFormId) -> Option<Vec<GlobalFormId>> {
        self.st.form_list(list)
    }
    fn relationship_rank(&mut self, a: GlobalFormId, b: GlobalFormId) -> i32 {
        self.st.relationship_rank(a, b).unwrap_or(0)
    }
    fn lowest_relationship_rank(&mut self, actor: GlobalFormId) -> Option<i32> {
        Some(self.st.lowest_relationship_rank(actor))
    }
    fn is_spell_target(&mut self, actor: GlobalFormId, item: GlobalFormId) -> Option<bool> {
        let effects = self.st.active_effects(actor);
        Some(effects.iter().any(|e| e.source == item))
    }
    fn object_type(&mut self, base: GlobalFormId) -> Option<i32> {
        let found = self.st.world.with_record(base, |info, _| info.signature);
        object_type(&found?.ok()?.0)
    }
    fn ref_type_alive(&mut self, location: GlobalFormId, ref_type: GlobalFormId) -> Option<usize> {
        Some(self.st.ref_type_alive(location, ref_type))
    }
    fn has_association(
        &mut self,
        a: GlobalFormId,
        b: GlobalFormId,
        association: GlobalFormId,
    ) -> bool {
        self.st
            .bond(a, b)
            .is_some_and(|r| r.association == Some(association))
    }
    fn has_family_relationship(&mut self, a: GlobalFormId, b: GlobalFormId) -> bool {
        self.st.bond(a, b).is_some_and(|r| r.family)
    }
    fn friend_hits(&mut self, actor: GlobalFormId) -> u32 {
        self.st.friend_hit_count(actor)
    }
    fn voice_type(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.st.voice_type(actor)
    }
    fn keyword_data(&mut self, location: GlobalFormId, keyword: GlobalFormId) -> f32 {
        self.st.keyword_data(location, keyword)
    }
    fn is_bleeding_out(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_bleeding_out(actor)
    }
    fn is_unique(&mut self, actor: GlobalFormId) -> bool {
        self.st.actor_base(actor).is_some() && self.st.actor_facts(actor).is_some_and(|f| f.unique)
    }
    fn lock_level(&mut self, reference: GlobalFormId) -> Option<u8> {
        self.st.lock_level_value(reference)
    }
    fn sleeping(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_sleeping(actor)
    }
    fn furniture_use(&mut self, actor: GlobalFormId) -> Option<sky_conditions::FurnitureUse> {
        self.st.furniture_use(actor)
    }
    fn is_essential(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_essential(actor).unwrap_or(false)
    }
    fn is_poison(&mut self, form: GlobalFormId) -> bool {
        self.st
            .magic_item(form)
            .is_some_and(|i| i.kind == crate::magic::MagicKind::Poison)
    }
    fn item_count(&mut self, reference: GlobalFormId, item: GlobalFormId) -> i32 {
        self.st.count_in(reference, item).min(i32::MAX as u64) as i32
    }
    fn gold(&mut self, actor: GlobalFormId) -> Option<f32> {
        let gold = self.st.gold_form();
        Some(self.st.count_in(actor, gold) as f32)
    }
    fn is_equipped(&mut self, actor: GlobalFormId, item: GlobalFormId) -> Option<bool> {
        Some(self.st.is_item_equipped(actor, item))
    }
    fn shout_equipped(&mut self, actor: GlobalFormId, shout: GlobalFormId) -> Option<bool> {
        // The shout whose words are chosen counts as in the slot.
        Some(match self.st.dialogue.shouting {
            Some((who, said)) if who == actor => said == shout,
            _ => self.st.equipped_shout(actor) == Some(shout),
        })
    }
    fn offers_services_now(&mut self, actor: GlobalFormId) -> Option<bool> {
        self.st.offers_services_now(actor)
    }
    // It fights it, or its aggression against how it regards it makes it
    // attack on sight. TODO(unverified): the wiki also says "can detect
    // the target", which is not asked.
    fn should_attack(&mut self, actor: GlobalFormId, target: GlobalFormId) -> Option<bool> {
        if self.st.combat_target(actor) == Some(target) {
            return Some(true);
        }
        let aggression = self.st.av_get(actor, "aggression").unwrap_or(0.0);
        let calmed = self.st.magic_flags(actor).calmed;
        let regard = self.st.regard(actor, target);
        Some(!calmed && crate::regard::attacks_on_sight(aggression, regard))
    }
    // The CK wiki's "IsActorAVictim" is true of the current crime victim,
    // one actor at a time. TODO(unverified): when a victim stops being the
    // current one; every actor the player attacked first counts here.
    fn is_victim(&mut self, actor: GlobalFormId) -> Option<bool> {
        // The victim of the crime whose lines are chosen counts too (a
        // pickpocketed or robbed one was not assaulted).
        Some(self.st.was_assaulted(actor) || self.st.dialogue.crime_victim == Some(actor))
    }
    fn is_player_teammate(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_teammate(actor)
    }
    // CK wiki "IsUndead": a recently raised dead or `ActorTypeUndead`,
    // and never the player. Nothing raises the dead here yet.
    fn is_undead(&mut self, actor: GlobalFormId) -> Option<bool> {
        if actor == self.st.player {
            return Some(false);
        }
        self.st.npc_base(actor)?;
        let undead = GlobalFormId::new(0, ACTOR_TYPE_UNDEAD);
        Some(self.st.has_keyword(actor, undead))
    }
    fn is_in_favor_state(&mut self, actor: GlobalFormId) -> bool {
        self.st.is_doing_favor(actor)
    }
    // CK wiki "GetAllowWorldInteractions"
    // (<https://ck.uesp.net/wiki/GetAllowWorldInteractions>). For an actor
    // whose package is not known (it is not loaded) it stays unevaluated.
    fn allows_world_interactions(&mut self, reference: GlobalFormId) -> Option<bool> {
        // The player is an actor that runs no package.
        if reference == self.st.player {
            return Some(self.st.is_doing_favor(reference));
        }
        if self.st.npc_base(reference).is_none() || self.st.is_doing_favor(reference) {
            return Some(true);
        }
        let flags = self.st.interrupt_flags(reference)?;
        Some(flags & interrupt::WORLD_INTERACTIONS != 0)
    }
    fn teammate_count(&mut self) -> usize {
        self.st.teammate_count()
    }
    // Nobody befriends the player yet.
    fn in_friend_state_with_player(&mut self, _: GlobalFormId) -> Option<bool> {
        Some(false)
    }
    fn script_variable(&mut self, reference: GlobalFormId, name: &str) -> Option<f32> {
        let v = self.vm?.get_variable_on(form_handle(reference), name)?;
        Some(crate::script_values::number(v))
    }
    fn speech_would_succeed(&mut self, actor: GlobalFormId, how: Persuasion) -> Option<bool> {
        Some(match how {
            Persuasion::Bribe => self.st.will_bribe_succeed(actor),
            Persuasion::Intimidate => self.st.will_intimidate_succeed(actor),
        })
    }
    fn speech_done(&mut self, actor: GlobalFormId, how: Persuasion) -> Option<bool> {
        Some(match how {
            Persuasion::Bribe => self.st.is_bribed(actor),
            Persuasion::Intimidate => self.st.is_intimidated(actor),
        })
    }
}

impl State {
    fn location_info(&mut self, location: GlobalFormId) -> Option<Arc<LocationLists>> {
        if let Some(l) = self.lookups.locations.get(&location) {
            return Some(l.clone());
        }
        // Overrides carry only their own AC../RC.. lists (the LC.. lists
        // stay in the defining plugin's record), so every version is read
        // and merged in load order; PNAM from the last version that has one.
        let order = self.world.load_order();
        let versions = self
            .world
            .with_record_versions(location, |info, body| {
                if info.signature.0 != *b"LCTN" {
                    return None;
                }
                let l = Lctn::decode(body, info.localized).ok()?;
                let res = |f: sky_records::FormRef| {
                    f.resolve(order, info.plugin)
                        .ok()
                        .filter(|g| *g != GlobalFormId::NULL)
                };
                let removed = |v: &[sky_records::FormRef]| -> Vec<GlobalFormId> {
                    v.iter().filter_map(|&r| res(r)).collect()
                };
                let pair = |s: &sky_records::location::SpecialRef| {
                    Some((res(s.ref_type)?, res(s.reference)?))
                };
                let persistent = |p: &sky_records::location::LocationRef| res(p.reference);
                let unique = |u: &sky_records::location::LocationUnique| {
                    Some(UniqueActor {
                        npc: res(u.npc)?,
                        actor: res(u.actor),
                        location: res(u.location),
                    })
                };
                let point = |e: &sky_records::location::EnablePoint| {
                    Some(LocationEnablePoint {
                        reference: res(e.reference)?,
                        parent: res(e.parent),
                        flags: e.flags,
                    })
                };
                Some(LctnVersion {
                    parent: l.parent.and_then(res),
                    special: ListDelta {
                        master: l.master_special.iter().filter_map(pair).collect(),
                        added: l.added_special.iter().filter_map(pair).collect(),
                        removed: removed(&l.removed_special),
                    },
                    persistent: ListDelta {
                        master: l.master_persistent.iter().filter_map(persistent).collect(),
                        added: l.added_persistent.iter().filter_map(persistent).collect(),
                        removed: removed(&l.removed_persistent),
                    },
                    unique: ListDelta {
                        master: l.master_unique.iter().filter_map(unique).collect(),
                        added: l.added_unique.iter().filter_map(unique).collect(),
                        removed: removed(&l.removed_unique),
                    },
                    enable_points: ListDelta {
                        master: l.master_enable_points.iter().filter_map(point).collect(),
                        added: l.added_enable_points.iter().filter_map(point).collect(),
                        removed: Vec::new(),
                    },
                })
            })
            .and_then(Result::ok)?;
        let versions: Vec<LctnVersion> = versions.into_iter().flatten().collect();
        if versions.is_empty() {
            return None;
        }
        let info = Arc::new(LocationLists {
            parent: versions.iter().rev().find_map(|v| v.parent),
            special: merge_versions(&versions, |v| &v.special, |s| s.1),
            persistent: merge_versions(&versions, |v| &v.persistent, |p| *p),
            unique: merge_versions(&versions, |v| &v.unique, |u| u.npc),
            enable_points: merge_versions(&versions, |v| &v.enable_points, |e| e.reference),
        });
        self.lookups.locations.insert(location, info.clone());
        Some(info)
    }

    /// `GetRefTypeAliveCount`: the references of `ref_type` in the
    /// location's `LCSR` list that are enabled and not dead. The list
    /// names those placed in the location's cells (all but one of the
    /// masters' 11,587 entries), whatever location they persist with
    /// (`XLCN`).
    pub(crate) fn ref_type_alive(
        &mut self,
        location: GlobalFormId,
        ref_type: GlobalFormId,
    ) -> usize {
        let Some(lists) = self.location_info(location) else {
            return 0;
        };
        let mut alive = 0;
        for &(_, r) in lists.special.iter().filter(|(t, _)| *t == ref_type) {
            if self.reference(r).is_some_and(|r| !r.dead) && !self.is_disabled(r) {
                alive += 1;
            }
        }
        alive
    }

    /// The merged lists of a location; None when `location` is not a
    /// `LCTN`.
    pub fn location_lists(&mut self, location: GlobalFormId) -> Option<LocationLists> {
        self.location_info(location).map(|l| (*l).clone())
    }

    /// A location's parent (`PNAM`).
    pub fn parent_location(&mut self, location: GlobalFormId) -> Option<GlobalFormId> {
        self.location_info(location)?.parent
    }

    /// Whether `location` is `of` or one of its descendants.
    pub fn location_within(&mut self, location: GlobalFormId, of: GlobalFormId) -> bool {
        let mut cur = location;
        for _ in 0..MAX_LOCATION_DEPTH {
            if cur == of {
                return true;
            }
            match self.parent_location(cur) {
                Some(p) => cur = p,
                None => return false,
            }
        }
        false
    }

    /// Where a reference is now: the location of the cell it is in
    /// ([`State::standing_cell`]; for the player, of the cell the host
    /// says it is in). TODO(unverified): none for a carried reference.
    pub fn current_location(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        let cell = if reference == self.player {
            self.player_cell?
        } else {
            self.standing_cell(reference)?
        };
        self.location_of_cell(cell)
    }

    /// [`sky_world::World::home_location`], when it is a `LCTN`,
    /// remembered.
    pub(crate) fn location_of_cell(&mut self, cell: GlobalFormId) -> Option<GlobalFormId> {
        if let Some(&l) = self.lookups.cell_locations.get(&cell) {
            return l;
        }
        let location = self
            .world
            .home_location(cell)
            .filter(|&l| self.form_type(l) == "Location");
        self.lookups.cell_locations.insert(cell, location);
        location
    }

    /// The linked reference with `keyword` (None: the one without a
    /// keyword).
    pub fn linked_ref(
        &mut self,
        reference: GlobalFormId,
        keyword: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        self.reference(reference)?
            .linked
            .iter()
            .find(|(k, _)| *k == keyword)
            .map(|(_, r)| *r)
    }

    /// The regions `cell` is in; one cell's are remembered (the player's,
    /// asked about by every region condition).
    fn regions_of(&mut self, cell: GlobalFormId) -> Arc<Vec<GlobalFormId>> {
        match &self.lookups.regions {
            Some((at, regions)) if *at == cell => regions.clone(),
            _ => {
                let regions = Arc::new(self.world.cell_regions(cell));
                self.lookups.regions = Some((cell, regions.clone()));
                regions
            }
        }
    }

    pub(crate) fn persistent_refs(&mut self) -> Arc<Vec<GlobalFormId>> {
        if let Some(p) = &self.lookups.persistent {
            return p.clone();
        }
        let mut ids = self.world.persistent_references().to_vec();
        ids.sort_unstable();
        let ids = Arc::new(ids);
        self.lookups.persistent = Some(ids.clone());
        ids
    }

    fn persistent_actors(&mut self) -> Arc<Vec<GlobalFormId>> {
        if let Some(a) = &self.lookups.persistent_actors {
            return a.clone();
        }
        let all = self.persistent_refs();
        let actors = all.iter().copied().filter(|&r| {
            let signature = self.world.with_record(r, |info, _| info.signature.0);
            matches!(signature, Some(Ok(s)) if &s == b"ACHR")
        });
        let actors = Arc::new(actors.collect::<Vec<_>>());
        self.lookups.persistent_actors = Some(actors.clone());
        actors
    }

    /// The factions `actor` has by its records, read once per level:
    /// without the rest of its state, which all actors at once would cost
    /// a frame.
    fn record_factions(&mut self, actor: GlobalFormId) -> &[(GlobalFormId, i8)] {
        let level = self.world.look_level(actor);
        let known = self.lookups.base_factions.get(&actor);
        if known.is_none_or(|k| k.0 != level) {
            let factions = self.actor_base(actor).and_then(|base| {
                sky_world::actor_stats::base_factions(&*self.world, base, actor.0).ok()
            });
            let factions = factions.unwrap_or_default();
            self.lookups.base_factions.insert(actor, (level, factions));
        }
        self.lookups.base_factions.get(&actor).map_or(&[], |k| &k.1)
    }

    /// Reads what [`State::actors_of`] asks of every placed actor, off the
    /// frame.
    pub(crate) fn warm_actor_factions(&mut self) {
        for &r in self.persistent_actors().iter() {
            self.record_factions(r);
        }
    }

    /// The placed actors that are in one of `factions`: by the factions of
    /// their state where one is kept, else by their records'; and those a
    /// quest alias makes members.
    fn actors_of(&mut self, factions: &[GlobalFormId]) -> Vec<GlobalFormId> {
        let mut out = Vec::new();
        for &r in self.persistent_actors().iter() {
            let member = match self.actors.states.get(&r) {
                Some(a) => factions
                    .iter()
                    .any(|f| a.factions.get(f).is_some_and(|&rank| rank >= 0)),
                None => self
                    .record_factions(r)
                    .iter()
                    .any(|f| f.1 >= 0 && factions.contains(&f.0)),
            };
            if member || self.alias_factions(r).iter().any(|f| factions.contains(f)) {
                out.push(r);
            }
        }
        out
    }

    fn all_locations(&mut self) -> Arc<Vec<GlobalFormId>> {
        if let Some(l) = &self.lookups.all_locations {
            return l.clone();
        }
        let l = Arc::new(self.world.ids_with_signature(*b"LCTN"));
        self.lookups.all_locations = Some(l.clone());
        l
    }

    /// Whether `conditions` of `quest` pass for `subject`.
    pub fn evaluate(
        &mut self,
        quest: GlobalFormId,
        conditions: &[Cond],
        subject: Option<GlobalFormId>,
        vm: Option<&Vm>,
    ) -> bool {
        self.evaluate_for(quest, conditions, Subjects::subject(subject), vm)
    }

    /// [`State::evaluate`] with a target.
    pub(crate) fn evaluate_for(
        &mut self,
        quest: GlobalFormId,
        conditions: &[Cond],
        who: Subjects,
        vm: Option<&Vm>,
    ) -> bool {
        if conditions.is_empty() {
            return true;
        }
        let mut ev = std::mem::take(&mut self.evaluator);
        let ok = ev.evaluate(
            conditions,
            who,
            &mut StateQueries {
                st: self,
                quest,
                vm,
            },
        );
        self.evaluator = ev;
        ok
    }

    /// Like [`State::evaluate`] with a target, for dialogue: a condition
    /// whose function is not evaluated fails.
    pub(crate) fn evaluate_strict(
        &mut self,
        quest: GlobalFormId,
        conditions: &[Cond],
        who: Subjects,
        vm: Option<&Vm>,
    ) -> bool {
        if conditions.is_empty() {
            return true;
        }
        let mut ev = std::mem::take(&mut self.evaluator);
        ev.set_strict(true);
        let ok = ev.evaluate(
            conditions,
            who,
            &mut StateQueries {
                st: self,
                quest,
                vm,
            },
        );
        ev.set_strict(false);
        self.evaluator = ev;
        ok
    }

    /// Whether `conditions` fail for `speaker` whatever else the game is
    /// like: the conditions that read the speaker's own fixed traits
    /// ([`SPEAKER_FIXED`]: `GetIsID`, `GetIsSex`, `GetIsVoiceType`, run on
    /// the speaker and compared with a number) are evaluated, any other
    /// stands for "either", and the list fails when a group of OR-ed
    /// conditions has no member that may pass. Never true for a list that
    /// can pass.
    pub(crate) fn fails_for_speaker(
        &mut self,
        quest: GlobalFormId,
        conditions: &[Cond],
        speaker: GlobalFormId,
    ) -> bool {
        use sky_conditions::Against;
        use sky_records::condition::RunOn;
        let who = Subjects {
            subject: Some(speaker),
            target: Some(self.player),
        };
        let mut ev = std::mem::take(&mut self.evaluator);
        ev.set_strict(true);
        let (mut may_pass, mut failed) = (false, false);
        for (i, c) in conditions.iter().enumerate() {
            let fixed = SPEAKER_FIXED.contains(&c.function)
                && matches!(c.run_on, RunOn::Subject)
                && !c.swap_subject_target
                && matches!(c.against, Against::Float(_));
            if !may_pass {
                may_pass = !fixed
                    || ev.evaluate_one(
                        c,
                        who,
                        &mut StateQueries {
                            st: self,
                            quest,
                            vm: None,
                        },
                    );
            }
            if !c.or || i + 1 == conditions.len() {
                if !may_pass {
                    failed = true;
                    break;
                }
                may_pass = false;
            }
        }
        ev.set_strict(false);
        self.evaluator = ev;
        failed
    }

    /// The log entries of `stage` whose conditions pass, run on the
    /// player, in the record's order.
    pub(crate) fn passing_log_entries(
        &mut self,
        quest: GlobalFormId,
        stage: u16,
        vm: Option<&Vm>,
    ) -> Vec<usize> {
        let Some(def) = self.quest_def(quest) else {
            return Vec::new();
        };
        let Some(stage) = def.stage(stage) else {
            return Vec::new();
        };
        let player = self.player;
        (0..stage.log_entries.len())
            .filter(|&i| self.evaluate(quest, &stage.log_entries[i].conditions, Some(player), vm))
            .collect()
    }

    // ------------------------------------------------------------ fills

    /// Fills the aliases of `quest` in order. When a non-optional alias
    /// cannot be filled the quest refuses to start: every alias is cleared,
    /// the failures are counted and false is returned.
    pub fn fill_aliases(&mut self, quest: GlobalFormId, def: &QuestDef) -> bool {
        let slots: Vec<_> = def
            .aliases
            .iter()
            .map(|a| self.alias_slot(quest, a.id))
            .collect();
        for &s in slots.iter().flatten() {
            self.fill_slot(s, None);
        }
        let made_before = self.lookups.created;
        let mut failed = Vec::new();
        for (a, slot) in def.aliases.iter().zip(&slots) {
            let Some(slot) = *slot else {
                continue;
            };
            if self.aliases[slot].filled.is_none() {
                let filled = self.fill_alias(quest, a);
                self.fill_slot(slot, filled);
            }
            let filled = self.aliases[slot].filled;
            if let (Some(r), Some(into)) = (filled, a.force_into) {
                let target = u32::try_from(into)
                    .ok()
                    .and_then(|i| self.alias_slot(quest, i));
                if let Some(t) = target {
                    self.fill_slot(t, Some(r));
                }
            }
            if filled.is_none() && a.flags & ALIAS_OPTIONAL == 0 {
                failed.push(a.fill.name());
            }
        }
        if failed.is_empty() {
            // Only once the quest is sure to start: a refused one leaves
            // nothing in anyone's inventory.
            self.put_made_inside(quest, def, &slots, made_before);
            // Forced-into targets too: every slot, with what it ended up
            // holding.
            for &s in slots.iter().flatten() {
                self.give_alias_items_of(s, def);
            }
            return true;
        }
        self.unfilled_aliases += failed.len();
        for f in failed {
            *self.unfilled_by_fill.entry(f).or_default() += 1;
        }
        for &s in slots.iter().flatten() {
            self.fill_slot(s, None);
        }
        self.unmake_since(made_before);
        // Once: an event tries the same quest again and again.
        if !self.refused_quests.contains(&quest) {
            self.refused_quests.push(quest);
        }
        false
    }

    /// Takes back the references made since `before`: a quest that did not
    /// start leaves none, and nothing has heard of them yet.
    fn unmake_since(&mut self, before: u32) {
        for local in before..self.lookups.created {
            let id = GlobalFormId::new(CREATED_PLUGIN, local + 1);
            self.forget_reference(id);
        }
        self.lookups.created = before;
    }

    /// What this fill made "in" another alias's reference goes into its
    /// inventory.
    fn put_made_inside(
        &mut self,
        quest: GlobalFormId,
        def: &QuestDef,
        slots: &[Option<usize>],
        made_before: u32,
    ) {
        for (a, slot) in def.aliases.iter().zip(slots) {
            if let AliasFill::Create {
                at_alias,
                inside: true,
                ..
            } = a.fill
                && let Some(r) = slot.and_then(|s| self.aliases[s].filled)
                && r.plugin_index() == CREATED_PLUGIN
                && r.local_id() > made_before
                && let Some(holder) = self.alias_filled(quest, i32::from(at_alias))
            {
                self.put_inside(r, holder);
            }
        }
    }

    /// The filled value of alias `alias` of `quest` (any kind).
    fn alias_filled(&mut self, quest: GlobalFormId, alias: i32) -> Option<GlobalFormId> {
        let alias = u32::try_from(alias).ok()?;
        let slot = self.alias_slot(quest, alias)?;
        self.aliases.get(slot)?.filled
    }

    fn fill_alias(&mut self, quest: GlobalFormId, a: &AliasDef) -> Option<GlobalFormId> {
        match a.fill {
            // CK wiki "Quest Alias Tab", "Fill Type Conditions": a
            // specific reference and another quest's alias are asked of
            // what fills them, a unique actor and a created reference of
            // the player.
            AliasFill::Forced(r) => r.filter(|&r| self.asked(quest, &a.conditions, r)),
            AliasFill::Location(r) => r,
            AliasFill::UniqueActor(npc) => {
                let npc = npc?;
                // `DLC2SVDeorYrsaScene02` asks `GetIsID` of the very
                // actor it names, which the player never passes: true of
                // whoever fills it.
                let itself =
                    |c: &&Cond| c.function == GET_IS_ID && c.params[0] == Param::Form(Some(npc));
                let asked: Vec<Cond> =
                    (a.conditions.iter().filter(|c| !itself(c)).cloned()).collect();
                let me = self.player;
                let r = self.unique_ref(npc)?;
                self.asked(quest, &asked, me).then_some(r)
            }
            AliasFill::External {
                quest: other,
                alias,
            } => {
                let r = self.alias_filled(other?, alias)?;
                self.asked(quest, &a.conditions, r).then_some(r)
            }
            AliasFill::Create {
                object, at_alias, ..
            } => {
                let me = self.player;
                if !self.asked(quest, &a.conditions, me) {
                    return None;
                }
                let at = self.alias_filled(quest, i32::from(at_alias));
                let (object, count) = self.object_to_create(object?, at)?;
                let r = self.create_ref(object, at);
                if count > 1 && self.inventories.stacks.len() < MAX_HELD {
                    self.inventories.stacks.insert(r, (count, 0));
                }
                // CK wiki "Quest Alias Tab": only a created reference has
                // the flag.
                if a.flags & ALIAS_INITIALLY_DISABLED != 0
                    && let Some(s) = self.reference(r)
                {
                    s.disabled = true;
                }
                Some(r)
            }
            AliasFill::LocationAliasRef { alias, ref_type } => {
                let loc = self.alias_filled(quest, alias)?;
                let info = self.location_info(loc)?;
                let candidates: Vec<_> = info
                    .special
                    .iter()
                    .filter(|(t, _)| ref_type.is_none_or(|rt| rt == *t))
                    .map(|(_, r)| *r)
                    .collect();
                if let Some(r) = self.pick(quest, a, &candidates) {
                    return Some(r);
                }
                // Fallback: persistent refs carrying the ref type (XLRT)
                // whose editor location is the location or a descendant.
                let rt = ref_type?;
                let typed = if self.lookups.scan_all {
                    self.persistent_refs().to_vec()
                } else {
                    self.ref_index()
                        .ref_type
                        .get(&rt)
                        .cloned()
                        .unwrap_or_default()
                };
                let mut more = Vec::new();
                for r in typed {
                    let Some(state) = self.reference(r) else {
                        continue;
                    };
                    if !state.ref_types.contains(&rt) {
                        continue;
                    }
                    if let Some(l) = state.editor_location
                        && self.location_within(l, loc)
                    {
                        more.push(r);
                    }
                }
                self.pick(quest, a, &more)
            }
            AliasFill::RefAliasLocation { alias, keyword } => {
                let r = self.alias_filled(quest, alias)?;
                let mut loc = self.current_location(r)?;
                if let Some(k) = keyword {
                    let mut found = None;
                    for _ in 0..MAX_LOCATION_DEPTH {
                        if self.keywords(loc).contains(&k) {
                            found = Some(loc);
                            break;
                        }
                        loc = self.parent_location(loc)?;
                    }
                    loc = found?;
                }
                self.pick(quest, a, &[loc])
            }
            AliasFill::FindMatching { near_alias } => {
                // Without conditions the alias is left for scripts or
                // other aliases to fill (see the crate docs).
                if a.conditions.is_empty() && near_alias.is_none() {
                    return None;
                }
                let candidates = match a.kind {
                    AliasKind::Location => self.all_locations().to_vec(),
                    AliasKind::Reference => {
                        let mut c = if a.flags & ALIAS_MATCHING_IN_LOADED_AREA != 0 {
                            let closest = a.flags & ALIAS_MATCHING_CLOSEST != 0;
                            self.loaded_candidates(quest, &a.conditions, closest)
                        } else {
                            let mut c = vec![self.player];
                            // Only the members of a faction the alias
                            // cannot do without, where it names one: an
                            // event must not ask everything placed.
                            match needed_factions(&a.conditions) {
                                Some(f) => c.extend(self.actors_of(&f)),
                                None => match self.narrowed_refs(quest, &a.conditions) {
                                    Some(n) => c.extend(n),
                                    None => c.extend(self.persistent_refs().iter().copied()),
                                },
                            }
                            c
                        };
                        if let Some(n) = near_alias {
                            let near = self.alias_filled(quest, n)?;
                            c.retain(|&r| {
                                self.reference(r)
                                    .is_some_and(|s| s.linked.iter().any(|(_, l)| *l == near))
                            });
                        }
                        c
                    }
                };
                self.pick(quest, a, &candidates)
            }
            AliasFill::FromEvent { event, member } => {
                // Only the story manager fills these: the event it is
                // processing must be the quest's own kind.
                let ev = self.story.current.as_ref()?;
                if ev.kind != event {
                    return None;
                }
                // A reference alias takes a reference member, a location
                // alias a location one.
                let member = member?;
                let fits = matches!(
                    (a.kind, member[0]),
                    (AliasKind::Reference, b'R') | (AliasKind::Location, b'L')
                );
                let m = ev.member(member).filter(|_| fits)?;
                // The one a kill event names dead is the victim, and the
                // masters' victim aliases mostly lack "allow dead"
                // (`WIKill02`, `MGSuspensionQuest`).
                if event == crate::story_events::EVENT_KILL && member == *b"R1" {
                    let mut victim = a.clone();
                    victim.flags |= ALIAS_ALLOW_DEAD;
                    return self.pick(quest, &victim, &[m]);
                }
                self.pick(quest, a, &[m])
            }
        }
    }

    /// Whether the match conditions of a fill pass on `subject`.
    fn asked(&mut self, quest: GlobalFormId, conditions: &[Cond], subject: GlobalFormId) -> bool {
        self.filling = true;
        let passes = self.evaluate(quest, conditions, Some(subject), None);
        self.filling = false;
        passes
    }

    /// The first candidate that the alias may take and whose match
    /// conditions pass; with "closest", the one nearest the player. For
    /// "find matching" without it, one of the matching at random (CK wiki
    /// "Quest Alias Tab"): the first in an order drawn for this fill,
    /// which no candidate left out by an index changes.
    fn pick(
        &mut self,
        quest: GlobalFormId,
        a: &AliasDef,
        candidates: &[GlobalFormId],
    ) -> Option<GlobalFormId> {
        let refs = a.kind == AliasKind::Reference;
        let (taken, reserved) = if refs {
            self.taken_refs(quest)
        } else {
            Default::default()
        };
        // The loaded area's candidates come nearest first: the first that
        // passes is the closest, and no more are tested.
        let sorted = matches!(a.fill, AliasFill::FindMatching { .. })
            && a.flags & ALIAS_MATCHING_IN_LOADED_AREA != 0;
        let closest = refs && !sorted && a.flags & ALIAS_MATCHING_CLOSEST != 0;
        let origin = self.reference(self.player).map(|r| r.position);
        let mut best: Option<(f32, GlobalFormId)> = None;
        let mut order = std::borrow::Cow::Borrowed(candidates);
        if matches!(a.fill, AliasFill::FindMatching { .. }) && a.flags & ALIAS_MATCHING_CLOSEST == 0
        {
            // Drawn even with nothing to order, so that the fills that
            // follow draw the same whoever narrowed this one.
            let seed = self.next_random();
            order.to_mut().sort_by_cached_key(|&c| drawn(seed, c));
        }
        for &c in order.iter() {
            if refs && !self.eligible(a.flags, c, &taken, &reserved) {
                continue;
            }
            self.lookups.candidates_tried += 1;
            self.filling = true;
            let passes = self.evaluate(quest, &a.conditions, Some(c), None);
            self.filling = false;
            if !passes {
                continue;
            }
            if !closest {
                return Some(c);
            }
            let d = match (origin, self.reference(c).map(|r| r.position)) {
                (Some(o), Some(p)) => (0..3).map(|i| (p[i] - o[i]) * (p[i] - o[i])).sum::<f32>(),
                _ => f32::INFINITY,
            };
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, c));
            }
        }
        best.map(|(_, c)| c)
    }

    /// References already in an alias of `quest`, and those reserved by an
    /// alias of another running quest.
    fn taken_refs(&self, quest: GlobalFormId) -> (HashSet<GlobalFormId>, HashSet<GlobalFormId>) {
        let mut taken = HashSet::new();
        let mut reserved = HashSet::new();
        for a in &self.aliases {
            let Some(r) = a.filled else {
                continue;
            };
            if a.quest == quest {
                taken.insert(r);
            } else if a.flags & ALIAS_RESERVES != 0
                && self.quests.get(&a.quest).is_some_and(|q| q.running)
            {
                reserved.insert(r);
            }
        }
        (taken, reserved)
    }

    fn eligible(
        &mut self,
        flags: u32,
        r: GlobalFormId,
        taken: &HashSet<GlobalFormId>,
        reserved: &HashSet<GlobalFormId>,
    ) -> bool {
        let allow = |f: u32| flags & f != 0;
        if taken.contains(&r) && !allow(ALIAS_ALLOW_REUSE_IN_QUEST) {
            return false;
        }
        if reserved.contains(&r) && !allow(ALIAS_ALLOW_RESERVED) {
            return false;
        }
        if !allow(ALIAS_ALLOW_DISABLED) && self.is_disabled(r) {
            return false;
        }
        if !allow(ALIAS_ALLOW_DEAD) && self.is_dead(r) == Some(true) {
            return false;
        }
        !(!allow(ALIAS_ALLOW_DESTROYED) && self.reference(r).is_some_and(|s| s.destroyed))
    }

    /// A runtime-only reference to `object`, placed at the reference `at`
    /// (the origin without one). Nothing is spawned yet.
    pub(crate) fn create_ref(
        &mut self,
        object: GlobalFormId,
        at: Option<GlobalFormId>,
    ) -> GlobalFormId {
        self.lookups.created = self.lookups.created.saturating_add(1);
        let id = GlobalFormId::new(CREATED_PLUGIN, self.lookups.created);
        let actor = self.form_type(object) == "ActorBase";
        let position = at
            .and_then(|r| self.reference(r).map(|s| s.position))
            .unwrap_or([0.0; 3]);
        let mut r = RefState::created(if actor { *b"ACHR" } else { *b"REFR" }, Some(object));
        r.position = position;
        // Where it is made, so that a host finds and shows it.
        r.cell = at.and_then(|a| self.parent_cell(a));
        self.refs.insert(id, Some(Box::new(r)));
        self.types
            .insert(id, if actor { "Actor" } else { "ObjectReference" });
        id
    }
}
