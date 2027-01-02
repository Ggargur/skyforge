//! The evaluator: grouping, run-on targets, comparison and the functions.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_records::condition::RunOn;

use crate::cond::{Against, Cond, Param};

/// Longest parent-location chain followed (guards against cycles).
const MAX_LOCATION_DEPTH: usize = 64;

/// What conditions ask of the game. Every method has a default (no data:
/// false, 0, None), so an implementor answers only what it models; the
/// defaults are the documented results until the engine part exists.
#[allow(unused_variables)]
pub trait Queries {
    /// A global variable's current value.
    fn global_value(&mut self, global: GlobalFormId) -> Option<f32> {
        None
    }
    /// `GetCurrentTime`: the game hour, 0 to 24 (`None`: not known).
    fn game_hour(&mut self) -> Option<f32> {
        None
    }
    /// `GetIsCurrentWeather`: the weather the sky shows (`None`: not
    /// known, or no sky).
    fn current_weather(&mut self) -> Option<GlobalFormId> {
        None
    }
    /// The classification of the weather the sky shows, as
    /// `Weather.GetClassification` has it: 0 pleasant, 1 cloudy, 2
    /// rainy, 3 snow (`WTHR` `DATA` flags); None: no weather or one
    /// without a classification.
    fn weather_classification(&mut self) -> Option<i32> {
        None
    }
    /// `GetLocked`: whether the reference's lock is shut. None: unknown
    /// (no such reference).
    fn is_locked(&mut self, reference: GlobalFormId) -> Option<bool> {
        None
    }
    /// `HasBeenEaten`.
    fn has_been_eaten(&mut self, reference: GlobalFormId) -> bool {
        false
    }
    /// `IsUnlockedDoor`: a door with no shut lock.
    fn is_unlocked_door(&mut self, reference: GlobalFormId) -> bool {
        false
    }
    /// A quest's current stage (0 before any).
    fn quest_stage(&mut self, quest: GlobalFormId) -> i32 {
        0
    }
    fn quest_stage_done(&mut self, quest: GlobalFormId, stage: i32) -> bool {
        false
    }
    /// Whether the action numbered `action` of a scene is complete; None
    /// when that cannot be told.
    fn scene_action_complete(&mut self, scene: GlobalFormId, action: i32) -> Option<bool> {
        None
    }
    /// Whether the reference has its 3D (`HasLoaded3D`).
    fn has_3d(&mut self, reference: GlobalFormId) -> Option<bool> {
        None
    }
    fn quest_running(&mut self, quest: GlobalFormId) -> bool {
        false
    }
    fn quest_completed(&mut self, quest: GlobalFormId) -> bool {
        false
    }
    /// A variable of the quest's attached scripts (`GetVMQuestVariable`;
    /// the name as stored, e.g. `::Done_var`), as a number.
    fn quest_variable(&mut self, quest: GlobalFormId, name: &str) -> Option<f32> {
        None
    }
    /// The reference in alias `alias` of the quest being evaluated.
    fn alias_ref(&mut self, alias: i32) -> Option<GlobalFormId> {
        None
    }
    /// The location in location alias `alias` of the quest being evaluated.
    fn alias_location(&mut self, alias: i32) -> Option<GlobalFormId> {
        None
    }
    /// A form of the story manager event in force (the event being
    /// processed, or the one that started the quest being evaluated) by
    /// its member code: `R1` and `R2` the references, `L1` and `L2` the
    /// locations, `K1` the keyword, `F1` the form. None when there is no
    /// event or it has no such member.
    fn event_form(&mut self, member: [u8; 2]) -> Option<GlobalFormId> {
        None
    }
    /// A number of the event in force: `V1` and `V2`.
    fn event_value(&mut self, member: [u8; 2]) -> Option<f32> {
        None
    }
    /// The base object of a reference; None for anything else.
    fn base_object(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        None
    }
    fn is_disabled(&mut self, reference: GlobalFormId) -> bool {
        false
    }
    /// `GetMapMarkerVisible`: 0 off the map, 1 on it, 2 open to fast
    /// travel; 0 for a reference that is no map marker.
    fn map_marker_visible(&mut self, reference: GlobalFormId) -> f32 {
        0.0
    }
    /// `IsActor`: whether the reference is an actor.
    fn is_actor(&mut self, reference: GlobalFormId) -> bool {
        false
    }
    fn is_dead(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    /// Rank in `faction`; None (or a negative rank) when not a member.
    fn faction_rank(&mut self, actor: GlobalFormId, faction: GlobalFormId) -> Option<i32> {
        None
    }
    fn race(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        None
    }
    fn is_female(&mut self, actor: GlobalFormId) -> Option<bool> {
        None
    }
    /// Whether the actor's race is a child race.
    fn is_child(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    fn level(&mut self, actor: GlobalFormId) -> Option<i32> {
        None
    }
    /// Keywords of a form; a reference has its base object's.
    fn has_keyword(&mut self, form: GlobalFormId, keyword: GlobalFormId) -> bool {
        false
    }
    /// Whether a location is marked cleared.
    fn location_cleared(&mut self, location: GlobalFormId) -> bool {
        false
    }
    /// Location ref types of a reference (`XLRT`).
    fn ref_types(&mut self, reference: GlobalFormId) -> Vec<GlobalFormId> {
        Vec::new()
    }
    /// Whether a location has a special reference of `ref_type`.
    fn location_has_ref_type(&mut self, location: GlobalFormId, ref_type: GlobalFormId) -> bool {
        false
    }
    fn item_count(&mut self, reference: GlobalFormId, item: GlobalFormId) -> i32 {
        0
    }
    fn actor_value(&mut self, actor: GlobalFormId, value: i32) -> Option<f32> {
        None
    }
    /// `GetDeadCount`: the dead actors of the base `base`. None: the
    /// host cannot tell.
    fn dead_count(&mut self, base: GlobalFormId) -> Option<i32> {
        None
    }
    /// `IsInScene`: whether a playing scene has the actor in it. None in
    /// a host that plays no scenes.
    fn in_scene(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    /// Whether a reference is in `cell`.
    fn in_cell(&mut self, reference: GlobalFormId, cell: GlobalFormId) -> bool {
        false
    }
    fn current_location(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        None
    }
    /// Where a reference was placed; of a location, itself.
    fn editor_location(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        None
    }
    /// The location a reference persists with, while it counts beside the
    /// current one: when an alias is filled (CK wiki "GetInCurrentLoc").
    fn filling_persist_location(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        let _ = reference;
        None
    }
    fn parent_location(&mut self, location: GlobalFormId) -> Option<GlobalFormId> {
        None
    }
    /// The linked reference (`XLKR`) with `keyword` (None: without one).
    fn linked_ref(
        &mut self,
        reference: GlobalFormId,
        keyword: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        None
    }
    fn combat_target(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        None
    }
    /// `GetRandomPercent`: 0 to 99.
    fn random_percent(&mut self) -> i32 {
        0
    }
    /// The player's reference.
    fn player(&mut self) -> Option<GlobalFormId> {
        None
    }
    fn position(&mut self, reference: GlobalFormId) -> Option<[f32; 3]> {
        let _ = reference;
        None
    }
    /// `GetDistance` and `GetWithinDistance`: how far apart two references
    /// are. The default is the straight line between their positions; a
    /// host that knows of places apart answers for them.
    fn distance(&mut self, a: GlobalFormId, b: GlobalFormId) -> Option<f32> {
        let (a, b) = (self.position(a)?, self.position(b)?);
        Some((0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt())
    }
    /// `GetTalkedToPC`: the actor and the player have talked.
    fn talked_to_player(&mut self, actor: GlobalFormId) -> bool {
        let _ = actor;
        false
    }
    fn current_package(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        let _ = actor;
        None
    }
    fn in_dialogue_with_player(&mut self, actor: GlobalFormId) -> bool {
        let _ = actor;
        false
    }
    fn has_spell(&mut self, actor: GlobalFormId, spell: GlobalFormId) -> bool {
        let _ = (actor, spell);
        false
    }
    fn has_perk(&mut self, actor: GlobalFormId, perk: GlobalFormId) -> bool {
        let _ = (actor, perk);
        false
    }
    /// `GetBaseActorValue`; None while actor values are not modelled.
    fn base_actor_value(&mut self, actor: GlobalFormId, value: i32) -> Option<f32> {
        let _ = (actor, value);
        None
    }
    fn in_combat(&mut self, actor: GlobalFormId) -> bool {
        self.combat_target(actor).is_some()
    }
    fn is_in_interior(&mut self, reference: GlobalFormId) -> bool {
        let _ = reference;
        false
    }
    /// The cell a reference is in; None while unknown.
    fn parent_cell(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        let _ = reference;
        None
    }
    /// The worldspace a reference is in; None inside or while unknown.
    fn worldspace(&mut self, reference: GlobalFormId) -> Option<GlobalFormId> {
        let _ = reference;
        None
    }
    /// The forms of a form list; None when `list` is not one.
    fn form_list(&mut self, list: GlobalFormId) -> Option<Vec<GlobalFormId>> {
        let _ = list;
        None
    }
    /// `GetRelationshipRank`: 4 lover to -4 archnemesis, 0 acquaintance.
    fn relationship_rank(&mut self, a: GlobalFormId, b: GlobalFormId) -> i32 {
        let _ = (a, b);
        0
    }
    /// `HasAssociationType`: a relationship of the two has the type (CK
    /// wiki "HasAssociationType").
    fn has_association(
        &mut self,
        a: GlobalFormId,
        b: GlobalFormId,
        association: GlobalFormId,
    ) -> bool {
        let _ = (a, b, association);
        false
    }
    /// `HasFamilyRelationship`: a relationship of the two has a family
    /// association type (CK wiki "HasFamilyRelationship").
    fn has_family_relationship(&mut self, a: GlobalFormId, b: GlobalFormId) -> bool {
        let _ = (a, b);
        false
    }
    /// `GetFriendHit`: the friendly blows the player has dealt `actor`.
    fn friend_hits(&mut self, actor: GlobalFormId) -> u32 {
        let _ = actor;
        0
    }
    fn voice_type(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        let _ = actor;
        None
    }
    /// `GetKeywordDataForLocation`.
    fn keyword_data(&mut self, location: GlobalFormId, keyword: GlobalFormId) -> f32 {
        let _ = (location, keyword);
        0.0
    }
    fn is_bleeding_out(&mut self, actor: GlobalFormId) -> bool {
        let _ = actor;
        false
    }
    /// `GetPlayerTeammate`.
    fn is_player_teammate(&mut self, actor: GlobalFormId) -> bool {
        let _ = actor;
        false
    }
    /// `IsUndead`. None: not an actor, or unknown.
    fn is_undead(&mut self, actor: GlobalFormId) -> Option<bool> {
        let _ = actor;
        None
    }
    /// `IsInFavorState`.
    fn is_in_favor_state(&mut self, actor: GlobalFormId) -> bool {
        let _ = actor;
        false
    }
    /// `GetAllowWorldInteractions`; None while it cannot be said.
    fn allows_world_interactions(&mut self, reference: GlobalFormId) -> Option<bool> {
        let _ = reference;
        None
    }
    /// `GetPlayerTeammateCount`.
    fn teammate_count(&mut self) -> usize {
        0
    }
    fn is_unique(&mut self, actor: GlobalFormId) -> bool {
        let _ = actor;
        false
    }
    fn is_sneaking(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    fn is_blocking(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    /// `IsPlayerInRegion`: whether the player's cell is in `region`. None:
    /// unknown.
    fn player_in_region(&mut self, region: GlobalFormId) -> Option<bool> {
        let _ = region;
        None
    }
    /// `IsSwimming`. None: unknown.
    fn is_swimming(&mut self, actor: GlobalFormId) -> Option<bool> {
        let _ = actor;
        None
    }
    /// `IsOverEncumbered`. None: unknown.
    fn is_over_encumbered(&mut self, actor: GlobalFormId) -> Option<bool> {
        let _ = actor;
        None
    }
    /// `IsDualCasting`: whether the actor is casting a spell with both
    /// hands at once.
    fn is_dual_casting(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    /// `EffectWasDualCast`: whether the magic effect the condition is
    /// checked for came from a dual cast.
    fn effect_was_dual_cast(&mut self) -> bool {
        false
    }
    /// Whether `detector` has detected `target`.
    fn detects(&mut self, detector: GlobalFormId, target: GlobalFormId) -> bool {
        false
    }
    /// The skill (actor value index) a weapon uses; None for a form
    /// that is not a weapon.
    fn weapon_skill(&mut self, weapon: GlobalFormId) -> Option<i32> {
        None
    }
    /// The school (actor value index) of a spell's costliest effect.
    fn spell_skill(&mut self, spell: GlobalFormId) -> Option<i32> {
        None
    }
    /// Whether one of a spell's effects has the keyword.
    fn spell_has_keyword(&mut self, spell: GlobalFormId, keyword: GlobalFormId) -> bool {
        false
    }
    /// The perk that halves a spell's cost (`SPIT`).
    fn spell_casting_perk(&mut self, spell: GlobalFormId) -> Option<GlobalFormId> {
        None
    }
    /// Whether something the actor wears has the keyword.
    fn worn_has_keyword(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> bool {
        false
    }
    /// How many pieces of apparel the actor wears with the keyword.
    fn worn_apparel_keyword_count(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> u32 {
        0
    }
    fn has_magic_effect(&mut self, actor: GlobalFormId, effect: GlobalFormId) -> bool {
        false
    }
    /// `GetActorValuePercent`: 0 to 1.
    fn actor_value_percent(&mut self, actor: GlobalFormId, value: i32) -> Option<f32> {
        None
    }
    fn is_guard(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    /// `IsAllowedToFly`.
    fn allowed_to_fly(&mut self, actor: GlobalFormId) -> Option<bool> {
        None
    }
    /// The player's bounty with `faction`: all of it (`kind` 0), for
    /// violent crimes (1) or for the others (2).
    fn crime_gold(&mut self, faction: GlobalFormId, kind: u8) -> f32 {
        0.0
    }
    fn crime_faction(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        None
    }
    /// `GetAlarmed`: `actor` is after someone for a crime.
    fn is_alarmed(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    /// `CanPayCrimeGold`: the player has the gold of its bounty with
    /// `actor`'s crime faction.
    fn can_pay_crime_gold(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    fn is_trespassing(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    /// `GetDaysInJail`: the days of the sentence the player is serving
    /// (0 before any).
    fn days_in_jail(&mut self) -> f32 {
        0.0
    }
    /// `GetLockLevel`: the lock level of a reference (0 to 100, 255 for
    /// one that needs a key); None when it has no lock.
    fn lock_level(&mut self, reference: GlobalFormId) -> Option<u8> {
        None
    }
    /// `GetSleeping`: 0 awake, 3 asleep (the function's documented
    /// values).
    fn sleeping(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    /// `IsEssential`.
    fn is_essential(&mut self, actor: GlobalFormId) -> bool {
        false
    }
    /// `IsPoison`: an ingredient or potion form that is a poison.
    fn is_poison(&mut self, form: GlobalFormId) -> bool {
        false
    }
    /// What `actor` does with furniture (`GetSitting`, `GetSleeping`,
    /// `IsFurnitureAnimType`, `IsFurnitureEntryType`,
    /// `IsEnteringInteractionQuick`, `IsExitingInteractionQuick`): None
    /// when the game does not say (the functions are then unknown), the
    /// default when it uses none.
    fn furniture_use(&mut self, actor: GlobalFormId) -> Option<FurnitureUse> {
        None
    }

    // A fight, as the attack and killmove idles ask it. None: the game
    // does not say (the function is then unknown).

    /// `GetEquippedItemType(hand)` (0 left, 1 right): 0 fists, 1 sword,
    /// 2 dagger, 3 war axe, 4 mace, 5 greatsword, 6 battleaxe or
    /// warhammer, 7 bow, 8 staff, 9 spell, 10 shield, 11 torch, 12
    /// crossbow (the CK wiki).
    fn equipped_item_type(&mut self, actor: GlobalFormId, hand: i32) -> Option<f32> {
        None
    }
    /// `IsWeaponMagicOut`.
    fn is_weapon_out(&mut self, actor: GlobalFormId) -> Option<bool> {
        None
    }
    /// `GetPairedAnimation`: it plays a paired animation (a killmove).
    fn paired_animation(&mut self, actor: GlobalFormId) -> Option<bool> {
        None
    }
    /// `IsPC1stPerson`: the player sees from its own eyes.
    fn first_person(&mut self) -> Option<bool> {
        None
    }
    /// `GetVATSValue(kind, value)`, the camera of a killing blow (the CK
    /// wiki "GetVATSValue" lists the kinds).
    fn vats_value(&mut self, kind: i32, value: i32) -> Option<f32> {
        None
    }
    /// `GetVATS{Front,Back,Left,Right}AreaFree`: how far that camera can
    /// move away from that side of `actor`, the one the condition runs on.
    /// The CK wiki says "the target"; the masters ask it of both, for one
    /// place: the killer's left with the victim's right.
    fn vats_area_free(&mut self, actor: GlobalFormId, side: Side) -> Option<f32> {
        None
    }
    /// `GetAttackState`: 0 none, 1 drawing, 2 swinging, 3 hitting, 6
    /// bashing, 8.. the bow's states (as the engine numbers them).
    fn attack_state(&mut self, actor: GlobalFormId) -> Option<f32> {
        None
    }
    /// Where a reference faces, in degrees (for `GetRelativeAngle`).
    fn heading(&mut self, reference: GlobalFormId) -> Option<f32> {
        None
    }
    /// `IsLastHostileActor`: the actor is the last one fighting the
    /// player.
    fn is_last_hostile_actor(&mut self, actor: GlobalFormId) -> Option<bool> {
        None
    }
    /// A variable of the actor's behavior graph (`GetGraphVariableInt`).
    fn graph_variable(&mut self, actor: GlobalFormId, name: &str) -> Option<f32> {
        None
    }
    /// `ShouldAttackKill`: the attacker's blow would kill the target.
    fn should_attack_kill(&mut self, attacker: GlobalFormId, target: GlobalFormId) -> Option<bool> {
        None
    }
    /// `IsSprinting`.
    fn is_sprinting(&mut self, actor: GlobalFormId) -> Option<bool> {
        None
    }
    /// `IsAttackType`: the attack the actor makes is of this type (its
    /// attack data's keyword).
    fn is_attack_type(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> Option<bool> {
        None
    }
    /// `IsStaggered`.
    fn is_staggered(&mut self, actor: GlobalFormId) -> Option<bool> {
        None
    }

    /// What is being crafted while a crafting perk entry point is asked
    /// (`EPAlchemyGetMakingPoison`, `EPAlchemyEffectHasKeyword`,
    /// `EPTemperingItemIsEnchanted`, `EPTemperingItemHasKeyword`): None
    /// outside one (the functions are then unknown).
    fn crafting(&mut self) -> Option<Crafting> {
        None
    }
    /// The skill (its actor value) that learns from a use while the "Mod
    /// Skill Use" perk entry point is asked (`EPMagic_IsAdvanceSkill`):
    /// None outside one (the function is then unknown).
    fn advancing_skill(&mut self) -> Option<i32> {
        None
    }
    /// Whether `form` (an effect or an item) has `keyword`, for the
    /// crafting functions.
    fn form_has_keyword(&mut self, form: GlobalFormId, keyword: GlobalFormId) -> bool {
        false
    }
    /// `GetGold`: the gold the actor carries. None: unknown.
    fn gold(&mut self, actor: GlobalFormId) -> Option<f32> {
        None
    }
    /// `GetEquipped`: whether the actor has `item` (or an item of the
    /// form list `item`) equipped. None: unknown.
    fn is_equipped(&mut self, actor: GlobalFormId, item: GlobalFormId) -> Option<bool> {
        None
    }
    /// `GetEquippedShout`: whether `shout` is the actor's equipped shout.
    /// None: unknown.
    fn shout_equipped(&mut self, actor: GlobalFormId, shout: GlobalFormId) -> Option<bool> {
        None
    }
    /// `GetOffersServicesNow`: whether the actor trades and serves at
    /// this hour and place. None: unknown.
    fn offers_services_now(&mut self, actor: GlobalFormId) -> Option<bool> {
        None
    }
    /// `GetShouldAttack`: `actor` wants to attack `target` (CK wiki
    /// "GetShouldAttack"). None: unknown.
    fn should_attack(&mut self, actor: GlobalFormId, target: GlobalFormId) -> Option<bool> {
        None
    }
    /// `IsActorAVictim`. None: unknown.
    fn is_victim(&mut self, actor: GlobalFormId) -> Option<bool> {
        None
    }
    /// `IsInFriendStateWithPlayer`. None: unknown.
    fn in_friend_state_with_player(&mut self, actor: GlobalFormId) -> Option<bool> {
        None
    }
    /// `IsSpellTarget`: whether an effect of `item` (a spell,
    /// enchantment, potion or ingredient) is on `actor`. None: unknown.
    fn is_spell_target(&mut self, actor: GlobalFormId, item: GlobalFormId) -> Option<bool> {
        None
    }
    /// The form type of a base object as `GetIsObjectType` numbers them.
    /// None: unknown.
    fn object_type(&mut self, base: GlobalFormId) -> Option<i32> {
        None
    }
    /// The living references of `ref_type` placed in `location`. None:
    /// unknown.
    fn ref_type_alive(&mut self, location: GlobalFormId, ref_type: GlobalFormId) -> Option<usize> {
        None
    }
    /// The lowest relationship rank the actor has with anyone, 0 with no
    /// relationship. None: unknown.
    fn lowest_relationship_rank(&mut self, actor: GlobalFormId) -> Option<i32> {
        None
    }
    /// `GetVMScriptVariable`: a variable (as stored, e.g. `::Done_var`)
    /// of a script attached to `reference`, as a number. None: no such
    /// variable or no VM.
    fn script_variable(&mut self, reference: GlobalFormId, name: &str) -> Option<f32> {
        None
    }
    /// `GetBribeSuccess`, `GetIntimidateSuccess`: whether the attempt on
    /// `actor` would succeed now. None: unknown.
    fn speech_would_succeed(&mut self, actor: GlobalFormId, how: Persuasion) -> Option<bool> {
        None
    }
    /// `IsBribedbyPlayer`, `IsIntimidatedbyPlayer`: whether the player
    /// has done it to `actor` (`SetBribed`, `SetIntimidated`). None:
    /// unknown.
    fn speech_done(&mut self, actor: GlobalFormId, how: Persuasion) -> Option<bool> {
        None
    }
}

/// A side of an actor ([`Queries::vats_area_free`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Front,
    Back,
    Left,
    Right,
}

/// The two speech attempts the engine decides
/// ([`Queries::speech_would_succeed`]). Persuasion is not one: its
/// checks are conditions on the Speech skill in the dialogue's data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Persuasion {
    Bribe,
    Intimidate,
}

/// What a crafting entry point is asked about ([`Queries::crafting`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Crafting {
    /// Mixing a potion or poison: the effect being worked out.
    Alchemy { effect: GlobalFormId, poison: bool },
    /// Improving an item at a grindstone or workbench.
    Tempering { item: GlobalFormId, enchanted: bool },
}

/// What an actor does with furniture ([`Queries::furniture_use`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FurnitureUse {
    /// The marker's animation type: 1 sit, 2 sleep, 4 lean (0 none).
    pub anim_type: u16,
    /// The side it gets in from, as `IsFurnitureEntryType` takes it:
    /// `0x10000` front, `0x20000` behind, `0x40000` right, `0x80000`
    /// left, `0x100000` up (0 none).
    pub entry_type: u32,
    /// How far it is in using the marker: 0 not, 2 getting in, 3 in, 4
    /// getting out. `GetSitting` reads it on sit and lean markers,
    /// `GetSleeping` on beds (animation type 2); the other reads 0.
    pub sitting: i32,
    /// Getting in or out at once or in a hurry; `sitting` says which of
    /// the two is under way.
    pub quick: bool,
}

/// The subject and target of an evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Subjects {
    pub subject: Option<GlobalFormId>,
    pub target: Option<GlobalFormId>,
}

impl Subjects {
    pub fn subject(subject: Option<GlobalFormId>) -> Subjects {
        Subjects {
            subject,
            target: None,
        }
    }
}

/// The condition functions this crate evaluates, by index.
pub const IMPLEMENTED: &[u16] = &[
    1, 5, 6, 14, 18, 32, 35, 45, 46, 47, 48, 49, 50, 56, 58, 59, 61, 62, 65, 66, 67, 69, 70, 71,
    72, 73, 74, 75, 77, 80, 84, 101, 102, 103, 109, 116, 117, 125, 127, 130, 131, 132, 136, 145,
    149, 152, 159, 161, 181, 182, 185, 214, 223, 226, 249, 250, 255, 258, 259, 263, 264, 266, 274,
    277, 286, 288, 289, 300, 310, 313, 314, 353, 354, 359, 360, 362, 365, 372, 375, 376, 391, 402,
    403, 407, 426, 430, 432, 448, 453, 454, 459, 491, 497, 499, 500, 501, 503, 515, 516, 517, 518,
    543, 550, 555, 560, 561, 562, 563, 565, 566, 567, 568, 569, 574, 576, 579, 580, 584, 590, 597,
    601, 605, 606, 610, 612, 613, 614, 616, 627, 629, 630, 631, 635, 638, 639, 640, 641, 650, 651,
    654, 655, 659, 660, 674, 675, 678, 681, 682, 693, 696, 697, 698, 700, 701, 703, 707, 713, 715,
    718, 720, 721, 722, 724, 726, 730, 734,
];

/// Evaluates condition lists and counts the functions it does not know.
#[derive(Debug, Clone, Default)]
pub struct Evaluator {
    unknown: BTreeMap<String, usize>,
    strict: bool,
    unknown_value: Option<f32>,
}

impl Evaluator {
    pub fn new() -> Evaluator {
        Evaluator::default()
    }

    /// Strict: a condition whose function is not evaluated fails instead
    /// of passing (it is counted either way). Dialogue uses it: a line
    /// nobody should say is worse than a missing one.
    pub fn set_strict(&mut self, strict: bool) {
        self.strict = strict;
    }

    /// What a function this crate does not evaluate reads: `Some(v)`
    /// compares `v` with the condition's value (overriding
    /// [`set_strict`](Self::set_strict)); `None` passes or fails it. The
    /// idle tree reads unknown functions as 0: the state nobody asked
    /// for (not jumping, not carrying, not on a mount).
    pub fn set_unknown_value(&mut self, value: Option<f32>) {
        self.unknown_value = value;
    }

    /// Unknown functions met, by name, with how often each was evaluated.
    pub fn unknown_functions(&self) -> &BTreeMap<String, usize> {
        &self.unknown
    }

    /// Whether `conditions` pass. Consecutive conditions with the OR flag
    /// form a group with the condition after them; a group passes when
    /// one member does, and the list passes when every group does (OR
    /// binds tighter than AND). An empty list passes. Evaluation stops as
    /// soon as the result is known.
    pub fn evaluate(&mut self, conditions: &[Cond], who: Subjects, q: &mut dyn Queries) -> bool {
        let mut group = false;
        for (i, c) in conditions.iter().enumerate() {
            if !group {
                group = self.evaluate_one(c, who, q);
            }
            let last = i + 1 == conditions.len();
            if !c.or || last {
                if !group {
                    return false;
                }
                group = false;
            }
        }
        true
    }

    /// One condition on its own (its OR flag is ignored).
    pub fn evaluate_one(&mut self, c: &Cond, who: Subjects, q: &mut dyn Queries) -> bool {
        let Some(op) = c.operator else {
            return false;
        };
        let (subject, target) = if c.swap_subject_target {
            (who.target, who.subject)
        } else {
            (who.subject, who.target)
        };
        let on = match c.run_on {
            RunOn::Subject => subject,
            RunOn::Target => target,
            RunOn::Reference => c.reference,
            RunOn::CombatTarget => subject.and_then(|s| q.combat_target(s)),
            RunOn::LinkedReference => subject.and_then(|s| q.linked_ref(s, c.link_keyword)),
            RunOn::QuestAlias => q.alias_ref(c.param3).or_else(|| q.alias_location(c.param3)),
            RunOn::EventData => q.event_form(event_member(c.param3)),
            RunOn::PackageData | RunOn::Unknown(_) => None,
        };
        // A linked reference a package input names is the subject's,
        // whoever the condition runs on.
        let bound;
        let c = match c.params[0] {
            Param::Linked(keyword) => {
                let linked = who.subject.and_then(|s| q.linked_ref(s, keyword));
                bound = Cond {
                    params: [Param::Form(linked), c.params[1].clone()],
                    ..c.clone()
                };
                &bound
            }
            _ => c,
        };
        // The other one of the two: what a reference parameter left
        // empty stands for (`ShouldAttackKill`, `GetRelativeAngle`,
        // `GetTargetHeight` in the killmove idles).
        let other = if on.is_some() && on == target {
            subject
        } else {
            target
        };
        let Some(value) = function(c, on, other, q).or_else(|| {
            *self.unknown.entry(c.function_name()).or_default() += 1;
            self.unknown_value
        }) else {
            return !self.strict;
        };
        let against = match c.against {
            Against::Float(f) => f,
            Against::Global(g) => g.and_then(|g| q.global_value(g)).unwrap_or(0.0),
        };
        op.compare(value, against)
    }
}

/// The event member a condition names: two ASCII characters in the low
/// bytes of a parameter (`R1`, `L2`, ...).
fn event_member(code: i32) -> [u8; 2] {
    let c = code as u32;
    [(c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8]
}

fn b(v: bool) -> f32 {
    if v { 1.0 } else { 0.0 }
}

fn form(p: &Param) -> Option<GlobalFormId> {
    match p {
        Param::Form(f) => *f,
        _ => None,
    }
}

fn number(p: &Param) -> i32 {
    match p {
        Param::Number(n) | Param::Alias(n) | Param::Packdata(n) => *n,
        Param::Raw(r) => *r as i32,
        _ => 0,
    }
}

/// A form parameter, or the reference in an alias parameter.
fn reference(p: &Param, q: &mut dyn Queries) -> Option<GlobalFormId> {
    match p {
        Param::Alias(a) => q.alias_ref(*a),
        _ => form(p),
    }
}

/// "Actor" among the form types `GetIsObjectType` takes (xEdit's
/// `wbFormTypeEnum`).
const OBJECT_TYPE_ACTOR: i32 = 13;

/// `location` or the nearest parent of it that has `keyword`.
fn with_keyword(
    q: &mut dyn Queries,
    location: GlobalFormId,
    keyword: GlobalFormId,
) -> Option<GlobalFormId> {
    let mut cur = location;
    for _ in 0..MAX_LOCATION_DEPTH {
        if q.has_keyword(cur, keyword) {
            return Some(cur);
        }
        cur = q.parent_location(cur)?;
    }
    None
}

/// `GetInCurrentLoc` and its alias form.
fn currently_in(
    q: &mut dyn Queries,
    on: Option<GlobalFormId>,
    target: Option<GlobalFormId>,
) -> bool {
    let loc = on.and_then(|s| q.current_location(s));
    let persist = on.and_then(|s| q.filling_persist_location(s));
    within(q, loc, target) || within(q, persist, target)
}

/// Whether `loc` is `target` or one of its descendants.
fn within(q: &mut dyn Queries, loc: Option<GlobalFormId>, target: Option<GlobalFormId>) -> bool {
    let (Some(mut cur), Some(target)) = (loc, target) else {
        return false;
    };
    for _ in 0..MAX_LOCATION_DEPTH {
        if cur == target {
            return true;
        }
        match q.parent_location(cur) {
            Some(p) => cur = p,
            None => return false,
        }
    }
    false
}

/// The function's value on `on`; None for a function this crate does not
/// evaluate. Functions of the subject give 0 when there is none.
fn function(
    c: &Cond,
    on: Option<GlobalFormId>,
    other: Option<GlobalFormId>,
    q: &mut dyn Queries,
) -> Option<f32> {
    let [p1, p2] = &c.params;
    let on_ref = |q: &mut dyn Queries, f: &dyn Fn(&mut dyn Queries, GlobalFormId) -> f32| {
        on.map_or(0.0, |s| f(q, s))
    };
    Some(match c.function {
        // GetActorValue: stubbed until actor values exist (the default
        // query gives None, so it passes and is counted as unknown).
        1 => match (on, reference(p1, q)) {
            (Some(s), Some(r)) => q.distance(s, r)?,
            _ => 0.0,
        },
        // GetWithinDistance: "less than the desired cap" (CK wiki). A
        // distance that is not a value is the raw number of a record.
        639 => {
            let cap = match p2 {
                Param::Value(v) => *v,
                Param::Number(n) => f32::from_bits(*n as u32),
                _ => 0.0,
            };
            b(match (on, reference(p1, q)) {
                (Some(s), Some(r)) => q.distance(s, r)? < cap,
                _ => false,
            })
        }
        32 => b(match (on, reference(p1, q)) {
            (Some(s), Some(r)) => {
                let cell = q.parent_cell(s);
                cell.is_some() && cell == q.parent_cell(r)
            }
            _ => false,
        }),
        14 => match on {
            Some(s) => q.actor_value(s, number(p1))?,
            None => 0.0,
        },
        35 => on_ref(q, &|q, s| b(q.is_disabled(s))),
        // IsActor.
        353 => on_ref(q, &|q, s| b(q.is_actor(s))),
        // IsLinkedTo: whether the linked reference with the keyword is
        // the one named (CK wiki "IsLinkedTo").
        650 => {
            let (argument, keyword) = (reference(p1, q), form(p2));
            let linked = on.and_then(|s| q.linked_ref(s, keyword));
            b(argument.is_some() && linked == argument)
        }
        // GetNumericPackageData: the value, put in the parameter where
        // the package was loaded; one that was not is not known.
        612 => match p1 {
            Param::Value(v) => *v,
            _ => return None,
        },
        // HasLinkedRef: with the keyword, without one when it is empty.
        362 => {
            let keyword = form(p1);
            on_ref(q, &|q, s| b(q.linked_ref(s, keyword).is_some()))
        }
        491 => on_ref(q, &|q, s| q.map_marker_visible(s)),
        65 => on_ref(q, &|q, s| q.lock_level(s).map_or(0.0, f32::from)),
        // GetLocked: a lock that is shut (a reference with no lock is not
        // locked, as for GetLockLevel's 0).
        5 => match on {
            Some(s) => b(q.is_locked(s).unwrap_or(false)),
            None => 0.0,
        },
        // IsRaining, IsSnowing, IsPleasant: the sky's weather by its
        // classification (CK wiki "Weather" script page: 0 pleasant, 1
        // cloudy, 2 rainy, 3 snow). TODO(unverified): the original reads
        // the weather the player is under; here it is the current one,
        // indoors too.
        62 | 75 | 266 => {
            let class = q.weather_classification()?;
            b(class
                == match c.function {
                    62 => 2,
                    75 => 3,
                    _ => 0,
                })
        }
        // GetHealthPercentage: health over its maximum (0 to 1).
        430 => match on {
            Some(s) => q.actor_value_percent(s, 24)?,
            None => 0.0,
        },
        // GetPCInFaction: the player is in the faction, whoever the
        // subject is.
        132 => b(match (q.player(), form(p1)) {
            (Some(p), Some(f)) => q.faction_rank(p, f).is_some_and(|r| r >= 0),
            _ => false,
        }),
        354 => on_ref(q, &|q, s| b(q.is_essential(s))),
        721 => on_ref(q, &|q, s| b(q.is_poison(s))),
        // The furniture functions: unknown when the game does not say the
        // furniture use (the idle tree's queries and the runtime's, as the
        // AI tells it each tick); `GetSleeping` also has the game's word
        // on whether the actor sleeps.
        49 | 159 | 613 | 614 | 631 | 703 => {
            let u = match on {
                // Asleep by the game's word (`GetSleeping` 3); the
                // furniture use, when known, says whether it is still
                // getting into the bed.
                Some(s) if c.function == 49 && q.sleeping(s) => {
                    return Some(match q.furniture_use(s) {
                        Some(u) if u.anim_type == 2 => u.sitting as f32,
                        _ => 3.0,
                    });
                }
                Some(s) => match q.furniture_use(s) {
                    Some(u) => u,
                    // Not asleep by the game's word and no furniture
                    // use known: awake.
                    None if c.function == 49 => crate::FurnitureUse::default(),
                    None => return None,
                },
                None => crate::FurnitureUse::default(),
            };
            match c.function {
                49 if u.anim_type == 2 => u.sitting as f32,
                159 if u.anim_type != 2 => u.sitting as f32,
                49 | 159 => 0.0,
                613 => b(u.anim_type != 0 && i32::from(u.anim_type) == number(p1)),
                614 => b(u.entry_type != 0 && u.entry_type as i32 == number(p1)),
                // In or out at once: whichever is under way (4 is
                // getting out).
                631 => b(u.quick && u.sitting != 4),
                _ => b(u.quick && u.sitting == 4),
            }
        }
        46 => on_ref(q, &|q, s| b(q.is_dead(s))),
        127 => on_ref(q, &|q, s| b(q.has_been_eaten(s))),
        718 => on_ref(q, &|q, s| b(q.is_unlocked_door(s))),
        // `GetVampireFeed`: nobody is seen feeding here yet (#516).
        226 => 0.0,
        47 => match form(p1) {
            Some(item) => on_ref(q, &|q, s| q.item_count(s, item) as f32),
            None => 0.0,
        },
        50 => on_ref(q, &|q, s| b(q.talked_to_player(s))),
        56 => b(form(p1).is_some_and(|quest| q.quest_running(quest))),
        58 => form(p1).map_or(0.0, |quest| q.quest_stage(quest) as f32),
        59 => b(form(p1).is_some_and(|quest| q.quest_stage_done(quest, number(p2)))),
        550 => b(q.scene_action_complete(form(p1)?, number(p2))?),
        555 => b(q.has_3d(on?)?),
        67 => b(match (on, form(p1)) {
            (Some(s), Some(cell)) => q.in_cell(s, cell),
            _ => false,
        }),
        69 => {
            let race = form(p1);
            b(race.is_some() && on.and_then(|s| q.race(s)) == race)
        }
        70 => {
            let female = on.and_then(|s| q.is_female(s));
            b(female.is_some_and(|f| i32::from(f) == number(p1)))
        }
        71 => b(match (on, form(p1)) {
            (Some(s), Some(f)) => q.faction_rank(s, f).is_some_and(|r| r >= 0),
            _ => false,
        }),
        698 => match on {
            Some(s) => b(q.allowed_to_fly(s)?),
            None => 0.0,
        },
        // GetIsID: the subject's base object (or the subject itself).
        72 => b(match (on, form(p1)) {
            (Some(s), Some(id)) => s == id || q.base_object(s) == Some(id),
            _ => false,
        }),
        73 => match (on, form(p1)) {
            (Some(s), Some(f)) => q.faction_rank(s, f).filter(|r| *r >= 0).unwrap_or(-1) as f32,
            _ => -1.0,
        },
        74 => form(p1).and_then(|g| q.global_value(g)).unwrap_or(0.0),
        18 => q.game_hour()?,
        149 => {
            let w = q.current_weather()?;
            b(form(p1) == Some(w))
        }
        // GetCombatTargetHasKeyword: the subject's combat target has it (0
        // out of combat).
        707 => b(match (on.and_then(|s| q.combat_target(s)), form(p1)) {
            (Some(t), Some(k)) => q.has_keyword(t, k),
            _ => false,
        }),
        77 => q.random_percent() as f32,
        80 => on_ref(q, &|q, s| q.level(s).unwrap_or(0) as f32),
        84 => match form(p1) {
            Some(base) => q.dead_count(base)? as f32,
            None => 0.0,
        },
        130 => b(match (q.player(), form(p1)) {
            (Some(p), Some(race)) => q.race(p) == Some(race),
            _ => false,
        }),
        131 => b(q
            .player()
            .and_then(|p| q.is_female(p))
            .is_some_and(|f| i32::from(f) == number(p1))),
        161 => b(match (on, form(p1)) {
            (Some(s), Some(p)) => q.current_package(s) == Some(p),
            _ => false,
        }),
        249 => on_ref(q, &|q, s| b(q.in_dialogue_with_player(s))),
        264 => match form(p1) {
            Some(spell) => on_ref(q, &|q, s| b(q.has_spell(s, spell))),
            None => 0.0,
        },
        277 => match on {
            Some(s) => q.base_actor_value(s, number(p1))?,
            None => 0.0,
        },
        // Drawing a weapon is not modelled apart from fighting.
        263 => on_ref(q, &|q, s| b(q.in_combat(s))),
        286 => on_ref(q, &|q, s| b(q.is_sneaking(s))),
        568 => match on {
            Some(s) => b(q.is_sprinting(s)?),
            None => 0.0,
        },
        // GetPos: the axis is its letter.
        6 => {
            let axis = usize::try_from(number(p1).checked_sub(i32::from(b'X'))?).ok()?;
            *q.position(on?)?.get(axis)?
        }
        117 => b(q.player_in_region(form(p1)?)?),
        185 => b(q.is_swimming(on?)?),
        // IsOnFlyingMount: nothing here rides a dragon.
        730 => 0.0,
        734 => b(q.is_over_encumbered(on?)?),
        569 => on_ref(q, &|q, s| b(q.is_blocking(s))),
        // IsDualCasting (the subject) and EffectWasDualCast (the effect
        // the condition is part of: its `MGEF`'s or its spell's).
        627 => on_ref(q, &|q, s| b(q.is_dual_casting(s))),
        724 => b(q.effect_was_dual_cast()),
        // GetDetected: the subject has detected the actor named (CK wiki
        // "GetDetected").
        45 => b(match (on, reference(p1, q)) {
            (Some(s), Some(r)) => q.detects(s, r),
            _ => false,
        }),
        109 => b(on
            .and_then(|s| q.weapon_skill(s))
            .is_some_and(|skill| skill == number(p1))),
        696 => b(on
            .and_then(|s| q.spell_skill(s))
            .is_some_and(|skill| skill == number(p1))),
        681 => b(q.advancing_skill()? == number(p1)),
        // The crafting entry points' own functions, on what is being
        // crafted (unknown outside one).
        500 => match q.crafting()? {
            Crafting::Alchemy { poison, .. } => b(poison),
            Crafting::Tempering { .. } => 0.0,
        },
        659 => match q.crafting()? {
            Crafting::Tempering { enchanted, .. } => b(enchanted),
            Crafting::Alchemy { .. } => 0.0,
        },
        501 | 660 => {
            let subject = match (c.function, q.crafting()?) {
                (501, Crafting::Alchemy { effect, .. }) => Some(effect),
                (660, Crafting::Tempering { item, .. }) => Some(item),
                _ => None,
            };
            b(match (subject, form(p1)) {
                (Some(s), Some(k)) => q.form_has_keyword(s, k),
                _ => false,
            })
        }
        693 => match form(p1) {
            Some(k) => on_ref(q, &|q, s| b(q.spell_has_keyword(s, k))),
            None => 0.0,
        },
        713 => {
            let perk = form(p1);
            b(perk.is_some() && on.and_then(|s| q.spell_casting_perk(s)) == perk)
        }
        682 => match form(p1) {
            Some(k) => on_ref(q, &|q, s| b(q.worn_has_keyword(s, k))),
            None => 0.0,
        },
        722 => match form(p1) {
            Some(k) => on_ref(q, &|q, s| q.worn_apparel_keyword_count(s, k) as f32),
            None => 0.0,
        },
        214 => match form(p1) {
            Some(e) => on_ref(q, &|q, s| b(q.has_magic_effect(s, e))),
            None => 0.0,
        },
        640 => match on {
            Some(s) => q.actor_value_percent(s, number(p1))?,
            None => 0.0,
        },
        125 => on_ref(q, &|q, s| b(q.is_guard(s))),
        145 => on_ref(q, &|q, s| b(q.is_trespassing(s))),
        499 => q.days_in_jail(),
        61 => on_ref(q, &|q, s| b(q.is_alarmed(s))),
        497 => on_ref(q, &|q, s| b(q.can_pay_crime_gold(s))),
        152 => {
            let faction = form(p1);
            b(faction.is_some() && on.and_then(|s| q.crime_faction(s)) == faction)
        }
        // The player's bounty with a faction; with none named, with the
        // subject's crime faction (the guards' arrest dialogue).
        459 | 375 | 376 => {
            let kind = match c.function {
                459 => 0,
                375 => 1,
                _ => 2,
            };
            form(p1)
                .or_else(|| on.and_then(|s| q.crime_faction(s)))
                .map_or(0.0, |f| q.crime_gold(f, kind))
        }
        289 => on_ref(q, &|q, s| b(q.in_combat(s))),
        300 => on_ref(q, &|q, s| b(q.is_in_interior(s))),
        310 => b(match (on.and_then(|s| q.worldspace(s)), form(p1)) {
            (Some(w), Some(f)) => f == w || q.form_list(f).is_some_and(|l| l.contains(&w)),
            _ => false,
        }),
        372 => b(match (on, form(p1).and_then(|l| q.form_list(l))) {
            (Some(s), Some(list)) => {
                list.contains(&s) || q.base_object(s).is_some_and(|b| list.contains(&b))
            }
            _ => false,
        }),
        // The masters' conditions name no one: the blows are the player's.
        288 => on_ref(q, &|q, s| q.friend_hits(s) as f32),
        403 => match (on, reference(p1, q)) {
            (Some(s), Some(r)) => q.relationship_rank(s, r) as f32,
            _ => 0.0,
        },
        258 => b(match (on, reference(p1, q), form(p2)) {
            (Some(s), Some(r), Some(t)) => q.has_association(s, r, t),
            _ => false,
        }),
        259 => b(match (on, reference(p1, q)) {
            (Some(s), Some(r)) => q.has_family_relationship(s, r),
            _ => false,
        }),
        // GetKeywordDataForCurrentLocation: 0 with no location (CK wiki).
        651 => match (on.and_then(|s| q.current_location(s)), form(p1)) {
            (Some(l), Some(k)) => q.keyword_data(l, k),
            _ => 0.0,
        },
        426 => b(match (on.and_then(|s| q.voice_type(s)), form(p1)) {
            (Some(v), Some(f)) => v == f || q.form_list(f).is_some_and(|l| l.contains(&v)),
            _ => false,
        }),
        448 => match form(p1) {
            Some(perk) => on_ref(q, &|q, s| b(q.has_perk(s, perk))),
            None => 0.0,
        },
        // `GetLocationCleared`: the location is the parameter.
        250 => b(form(p1).is_some_and(|l| q.location_cleared(l))),
        453 => on_ref(q, &|q, s| b(q.is_player_teammate(s))),
        715 => b(q.is_undead(on?)?),
        503 => match on {
            Some(s) => b(q.allows_world_interactions(s)?),
            None => 0.0,
        },
        635 => on_ref(q, &|q, s| b(q.is_in_favor_state(s))),
        454 => q.teammate_count() as f32,
        590 => on_ref(q, &|q, s| b(q.in_scene(s))),
        // No summons yet.
        700 => 0.0,
        580 => on_ref(q, &|q, s| b(q.is_bleeding_out(s))),
        606 => match (form(p1), form(p2)) {
            (Some(l), Some(k)) => q.keyword_data(l, k),
            _ => 0.0,
        },
        641 => on_ref(q, &|q, s| b(q.is_unique(s))),
        136 => {
            let r = reference(p1, q);
            b(r.is_some() && on == r)
        }
        359 => b(currently_in(q, on, form(p1))),
        // GetEventData: parameter 1 is the event function in its low
        // 16 bits and the member in the next two bytes; parameter 2 the
        // form the function needs. The order of the functions is read
        // off the data and matches the order of the editor's enum:
        // GetIsID (0), IsInList (1, only ever used with a form list),
        // GetValue (2, on `V1`, `V2`) and HasKeyword (3, only ever used
        // with a keyword).
        576 => {
            let raw = number(p1) as u32;
            let member = event_member((raw >> 16) as i32);
            let m = q.event_form(member);
            match raw & 0xFFFF {
                0 => b(match (m, form(p2)) {
                    (Some(m), Some(f)) => m == f || q.base_object(m) == Some(f),
                    _ => false,
                }),
                1 => b(match (m, form(p2)) {
                    (Some(m), Some(list)) => q.form_list(list).is_some_and(|l| {
                        l.contains(&m) || q.base_object(m).is_some_and(|b| l.contains(&b))
                    }),
                    _ => false,
                }),
                2 => q.event_value(member).unwrap_or(0.0),
                3 => b(match (m, form(p2)) {
                    (Some(m), Some(k)) => q.has_keyword(m, k),
                    _ => false,
                }),
                _ => return None,
            }
        }
        360 => {
            let target = q.alias_location(number(p1));
            b(currently_in(q, on, target))
        }
        365 => on_ref(q, &|q, s| b(q.is_child(s))),
        543 => b(form(p1).is_some_and(|quest| q.quest_completed(quest))),
        560 => match form(p1) {
            Some(k) => on_ref(q, &|q, s| b(q.has_keyword(s, k))),
            None => 0.0,
        },
        // CK wiki "LocationHasKeyword": a reference's current location;
        // a location (the candidate of a location alias) is tested itself.
        562 => match form(p1) {
            Some(k) => on_ref(q, &|q, s| {
                let at = q.current_location(s).unwrap_or(s);
                b(q.has_keyword(at, k))
            }),
            None => 0.0,
        },
        561 => match form(p1) {
            Some(t) => on_ref(q, &|q, s| b(q.ref_types(s).contains(&t))),
            None => 0.0,
        },
        563 => match form(p1) {
            Some(t) => on_ref(q, &|q, s| b(q.location_has_ref_type(s, t))),
            None => 0.0,
        },
        565 => {
            let loc = on.and_then(|s| q.editor_location(s));
            b(within(q, loc, form(p1)))
        }
        566 => {
            let r = q.alias_ref(number(p1));
            b(r.is_some() && on == r)
        }
        567 => {
            let loc = on.and_then(|s| q.editor_location(s));
            let target = q.alias_location(number(p1));
            b(within(q, loc, target))
        }
        605 => {
            let loc = q.alias_location(number(p1));
            b(loc.is_some() && loc == form(p2))
        }
        610 => match (q.alias_location(number(p1)), form(p2)) {
            (Some(l), Some(k)) => b(q.has_keyword(l, k)),
            _ => 0.0,
        },
        629 => match (form(p1), p2) {
            (Some(quest), Param::String(name)) => q.quest_variable(quest, name).unwrap_or(0.0),
            _ => 0.0,
        },
        102 => match on {
            // CK wiki "IsTorchOut": a carried light is equipped (type 11).
            Some(s) => b(q.equipped_item_type(s, 0)? == 11.0),
            None => 0.0,
        },
        // CK wiki "IsShieldOut": a shield is in the left hand (type 10),
        // which a torch there is not.
        103 => match on {
            Some(s) => b(q.equipped_item_type(s, 0)? == 10.0),
            None => 0.0,
        },
        597 => match on {
            Some(s) => q.equipped_item_type(s, number(p1))?,
            None => 0.0,
        },
        101 => b(match on {
            Some(s) => q.is_weapon_out(s)?,
            None => false,
        }),
        313 => b(match on {
            Some(s) => q.paired_animation(s)?,
            None => false,
        }),
        574 => match on {
            Some(s) => q.attack_state(s)?,
            None => 0.0,
        },
        391 => b(q.first_person()?),
        407 => match (p1, p2) {
            (&Param::Number(kind), &Param::Number(value)) => q.vats_value(kind, value)?,
            _ => return None,
        },
        515 => q.vats_area_free(on?, Side::Right)?,
        516 => q.vats_area_free(on?, Side::Left)?,
        517 => q.vats_area_free(on?, Side::Back)?,
        518 => q.vats_area_free(on?, Side::Front)?,
        674 => b(match on {
            Some(s) => q.is_last_hostile_actor(s)?,
            None => false,
        }),
        701 => b(match on {
            Some(s) => q.is_staggered(s)?,
            None => false,
        }),
        675 => match (on, p1) {
            (Some(s), Param::String(name)) => q.graph_variable(s, name)?,
            _ => 0.0,
        },
        697 => b(match (on, form(p1)) {
            (Some(s), Some(k)) => q.is_attack_type(s, k)?,
            _ => false,
        }),
        // An empty reference parameter: the other one of the two.
        678 => b(match (on, reference(p1, q).or(other)) {
            (Some(s), Some(t)) => q.should_attack_kill(s, t)?,
            _ => false,
        }),
        // The subject's heading less the other's, in degrees within
        // 0..360 (CK wiki "GetRelativeAngle", by its two examples; 180:
        // they face each other).
        // TODO(unverified): the axis (X, Y, Z) is not read and taken as
        // Z, which is all the masters' conditions name.
        584 => match (on, reference(p1, q).or(other)) {
            (Some(s), Some(r)) => (q.heading(s)? - q.heading(r)?).rem_euclid(360.0),
            _ => 0.0,
        },
        // How much higher the other stands, in units.
        // TODO(unverified): feet to feet.
        720 => match (on, reference(p1, q).or(other)) {
            (Some(s), Some(r)) => q.position(r)?[2] - q.position(s)?[2],
            _ => 0.0,
        },
        // The functions below answer None when the host cannot tell:
        // the condition is then unknown, as before.
        48 => match on {
            Some(s) => q.gold(s)?,
            None => 0.0,
        },
        // GetEquipped / GetEquippedShout take the form itself or a form
        // list holding it (GetIsVoiceType does the same).
        // TODO(unverified): the CK wiki "GetEquipped" names no list
        // form; that is a reading of how vanilla uses it. Not done: the
        // page says the condition does not see the left hand (#484).
        182 => match (on, form(p1)) {
            (Some(s), Some(item)) => {
                let mut any = q.is_equipped(s, item)?;
                if !any && let Some(list) = q.form_list(item) {
                    for i in list {
                        if q.is_equipped(s, i)? {
                            any = true;
                            break;
                        }
                    }
                }
                b(any)
            }
            _ => 0.0,
        },
        579 => match (on, form(p1)) {
            (Some(s), Some(shout)) => b(q.shout_equipped(s, shout)?),
            _ => 0.0,
        },
        255 => match on {
            Some(s) => b(q.offers_services_now(s)?),
            None => 0.0,
        },
        66 => match (on, reference(p1, q)) {
            (Some(s), Some(t)) => b(q.should_attack(s, t)?),
            _ => 0.0,
        },
        // `IsSmallBump`: only the masters' bump remarks ask it, and the
        // host's bumps are all walk-ins (CK wiki "IsSmallBump").
        274 => b(on.is_some()),
        314 => match on {
            Some(s) => b(q.is_victim(s)?),
            None => 0.0,
        },
        638 => match on {
            Some(s) => b(q.in_friend_state_with_player(s)?),
            None => 0.0,
        },
        // DoesNotExist: nothing to run on (CK wiki "DoesNotExist").
        726 => b(on.is_none()),
        223 => match (on, form(p1)) {
            (Some(s), Some(item)) => b(q.is_spell_target(s, item)?),
            _ => 0.0,
        },
        // GetIsObjectType: the class of the reference's base, or of the
        // form itself where the subject is no reference.
        432 => match on {
            Some(s) if q.is_actor(s) => b(number(p1) == OBJECT_TYPE_ACTOR),
            Some(s) => {
                let base = q.base_object(s).unwrap_or(s);
                b(q.object_type(base)? == number(p1))
            }
            None => 0.0,
        },
        601 => match (q.alias_location(number(p1)), form(p2)) {
            (Some(l), Some(t)) => q.ref_type_alive(l, t)? as f32,
            _ => 0.0,
        },
        616 => match on {
            Some(s) => q.lowest_relationship_rank(s)? as f32,
            None => 0.0,
        },
        // HasSameEditorLocAsRefAlias: one editor location, or (with the
        // keyword) both within one location that has it (CK wiki
        // "HasSameEditorLocAsRef").
        181 => {
            let other = q.alias_ref(number(p1));
            let mine = on.and_then(|s| q.editor_location(s));
            let theirs = other.and_then(|r| q.editor_location(r));
            b(match (mine, theirs) {
                (Some(m), Some(t)) => {
                    m == t
                        || form(p2).is_some_and(|k| {
                            let around = with_keyword(q, m, k);
                            within(q, Some(t), around)
                        })
                }
                _ => false,
            })
        }
        // GetVMScriptVariable: parameter 1 is the reference whose
        // script is read (the subject when empty).
        // TODO(unverified): the parameter order is the function table's.
        630 => match (reference(p1, q).or(on), p2) {
            (Some(r), Param::String(name)) => q.script_variable(r, name)?,
            _ => 0.0,
        },
        654 | 655 => match on {
            Some(s) => b(q.speech_would_succeed(
                s,
                if c.function == 654 {
                    Persuasion::Bribe
                } else {
                    Persuasion::Intimidate
                },
            )?),
            None => 0.0,
        },
        402 | 116 => match on {
            Some(s) => b(q.speech_done(
                s,
                if c.function == 402 {
                    Persuasion::Bribe
                } else {
                    Persuasion::Intimidate
                },
            )?),
            None => 0.0,
        },
        _ => return None,
    })
}
