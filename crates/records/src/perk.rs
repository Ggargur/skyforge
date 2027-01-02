//! Typed view of perks (`PERK`).
//!
//! Layout from UESP "Skyrim Mod:Mod File Format/PERK" and the xEdit
//! record definitions. A perk has its own conditions (what the actor
//! must meet to take it), a 5-byte `DATA` (trait, level, number of
//! ranks, playable, hidden), the next perk of its chain (`NNAM`), and a
//! list of effects. Each effect runs from a `PRKE` header to a `PRKF`
//! end marker:
//!
//! - `PRKE`: type (0 quest stage, 1 ability, 2 entry point), rank,
//!   priority.
//! - `DATA`: by type, a quest and stage; a spell; or the entry point,
//!   its function and how many condition tabs it has.
//! - `PRKC` (a tab index) followed by that tab's `CTDA`s, any number of
//!   times. What a tab runs on depends on the entry point (the perk
//!   owner, the weapon, the target, the spell...).
//! - `EPFT` (the type of the function's parameters) and `EPFD` (the
//!   parameters); `EPF2` and `EPF3` label an activate choice.

use std::borrow::Cow;

use sky_esp::Subrecord;

use crate::condition::Condition;
use crate::error::{ErrorKind, Result};
use crate::field::*;
use crate::items::{RecordView, decode_with, view_accessors};
use crate::strings::{LString, StringTable};

/// `PRKE` type: the perk sets a quest stage when taken.
pub const EFFECT_QUEST: u8 = 0;
/// `PRKE` type: the perk gives an ability (a spell).
pub const EFFECT_ABILITY: u8 = 1;
/// `PRKE` type: the perk changes an entry point.
pub const EFFECT_ENTRY_POINT: u8 = 2;

/// Entry points, by index (xEdit "Entry Point"; the names are the
/// Creation Kit's).
pub mod entry_point {
    pub const CALCULATE_WEAPON_DAMAGE: u8 = 0;
    pub const CALCULATE_MY_CRITICAL_HIT_CHANCE: u8 = 1;
    pub const CALCULATE_MY_CRITICAL_HIT_DAMAGE: u8 = 2;
    pub const MOD_BUY_PRICES: u8 = 8;
    pub const ACTIVATE: u8 = 14;
    pub const FILTER_ACTIVATION: u8 = 74;
    pub const IGNORE_RUNNING_DURING_DETECTION: u8 = 15;
    pub const MOD_SNEAK_ATTACK_MULT: u8 = 18;
    pub const MOD_RECOVER_ARROW_CHANCE: u8 = 21;
    pub const MOD_SKILL_USE: u8 = 22;
    pub const MOD_BASHING_DAMAGE: u8 = 26;
    pub const MOD_POWER_ATTACK_STAMINA: u8 = 27;
    pub const MOD_POWER_ATTACK_DAMAGE: u8 = 28;
    pub const MOD_SPELL_MAGNITUDE: u8 = 29;
    pub const MOD_SPELL_DURATION: u8 = 30;
    pub const MOD_ARMOR_WEIGHT: u8 = 32;
    pub const SET_BOOLEAN_GRAPH_VARIABLE: u8 = 54;
    pub const MOD_INCOMING_STAGGER: u8 = 33;
    pub const MOD_TARGET_STAGGER: u8 = 34;
    pub const MOD_ATTACK_DAMAGE: u8 = 35;
    pub const MOD_INCOMING_DAMAGE: u8 = 36;
    pub const MOD_TARGET_DAMAGE_RESISTANCE: u8 = 37;
    pub const MOD_SPELL_COST: u8 = 38;
    pub const MOD_PERCENT_BLOCKED: u8 = 39;
    pub const MOD_SHIELD_DEFLECT_ARROW_CHANCE: u8 = 40;
    pub const MOD_INCOMING_SPELL_MAGNITUDE: u8 = 41;
    pub const MOD_INCOMING_SPELL_DURATION: u8 = 42;
    pub const MOD_PLAYER_INTIMIDATION: u8 = 43;
    pub const MOD_BRIBE_AMOUNT: u8 = 46;
    pub const MOD_DETECTION_LIGHT: u8 = 47;
    pub const MOD_DETECTION_MOVEMENT: u8 = 48;
    pub const APPLY_COMBAT_HIT_SPELL: u8 = 51;
    pub const APPLY_BASHING_SPELL: u8 = 52;
    pub const MOD_DETECTION_SNEAK_SKILL: u8 = 57;
    pub const MOD_FALLING_DAMAGE: u8 = 58;
    pub const MOD_PICKPOCKET_CHANCE: u8 = 56;
    pub const MOD_LOCKPICK_SWEET_SPOT: u8 = 59;
    pub const MOD_SELL_PRICES: u8 = 60;
    pub const CAN_PICKPOCKET_EQUIPPED_ITEM: u8 = 61;
    pub const SET_LOCKPICK_STARTING_ARC: u8 = 63;
    pub const MAKE_LOCKPICKS_UNBREAKABLE: u8 = 65;
    pub const SHOULD_APPLY_PLACED_ITEM: u8 = 84;
    pub const MOD_LOCKPICKING_CRIME_CHANCE: u8 = 86;
    pub const MOD_INGREDIENTS_HARVESTED: u8 = 87;
    pub const MOD_LOCKPICKING_KEY_REWARD_CHANCE: u8 = 90;
    pub const MOD_COMMANDED_ACTOR_LIMIT: u8 = 68;
    pub const APPLY_SNEAKING_SPELL: u8 = 69;
    pub const MOD_ARMOR_RATING: u8 = 85;
    pub const MOD_SOUL_GEM_RECHARGE: u8 = 49;
    pub const CAN_DUAL_CAST_SPELL: u8 = 75;
    pub const MOD_ALCHEMY_EFFECTIVENESS: u8 = 66;
    pub const MOD_INITIAL_INGREDIENT_EFFECTS_LEARNED: u8 = 72;
    pub const PURIFY_ALCHEMY_INGREDIENTS: u8 = 73;
    pub const MOD_TEMPERING_HEALTH: u8 = 76;
    pub const MOD_ENCHANTMENT_POWER: u8 = 77;
    pub const MOD_SOUL_PCT_CAPTURED_TO_WEAPON: u8 = 78;
    pub const MOD_SOUL_GEM_ENCHANTING: u8 = 79;
    pub const MOD_APPLIED_ENCHANTMENTS_ALLOWED: u8 = 80;
    pub const MOD_POTIONS_CREATED: u8 = 89;

    /// Every name, by index. The vanilla perks agree with the list: the
    /// armor perks use 85, the dual casting perks 75, and so on.
    pub const NAMES: [&str; 92] = [
        "Calculate Weapon Damage",
        "Calculate My Critical Hit Chance",
        "Calculate My Critical Hit Damage",
        "Calculate Mine Explode Chance",
        "Adjust Limb Damage",
        "Adjust Book Skill Points",
        "Mod Recovered Health",
        "Get Should Attack",
        "Mod Buy Prices",
        "Add Leveled List On Death",
        "Get Max Carry Weight",
        "Mod Addiction Chance",
        "Mod Addiction Duration",
        "Mod Positive Chem Duration",
        "Activate",
        "Ignore Running During Detection",
        "Ignore Broken Lock",
        "Mod Enemy Critical Hit Chance",
        "Mod Sneak Attack Mult",
        "Mod Max Placeable Mines",
        "Mod Bow Zoom",
        "Mod Recover Arrow Chance",
        "Mod Skill Use",
        "Mod Telekinesis Distance",
        "Mod Telekinesis Damage Mult",
        "Mod Telekinesis Damage",
        "Mod Bashing Damage",
        "Mod Power Attack Stamina",
        "Mod Power Attack Damage",
        "Mod Spell Magnitude",
        "Mod Spell Duration",
        "Mod Secondary Value Weight",
        "Mod Armor Weight",
        "Mod Incoming Stagger",
        "Mod Target Stagger",
        "Mod Attack Damage",
        "Mod Incoming Damage",
        "Mod Target Damage Resistance",
        "Mod Spell Cost",
        "Mod Percent Blocked",
        "Mod Shield Deflect Arrow Chance",
        "Mod Incoming Spell Magnitude",
        "Mod Incoming Spell Duration",
        "Mod Player Intimidation",
        "Mod Player Reputation",
        "Mod Favor Points",
        "Mod Bribe Amount",
        "Mod Detection Light",
        "Mod Detection Movement",
        "Mod Soul Gem Recharge",
        "Set Sweep Attack",
        "Apply Combat Hit Spell",
        "Apply Bashing Spell",
        "Apply Reanimate Spell",
        "Set Boolean Graph Variable",
        "Mod Spell Casting Sound Event",
        "Mod Pickpocket Chance",
        "Mod Detection Sneak Skill",
        "Mod Falling Damage",
        "Mod Lockpick Sweet Spot",
        "Mod Sell Prices",
        "Can Pickpocket Equipped Item",
        "Mod Lockpick Level Allowed",
        "Set Lockpick Starting Arc",
        "Set Progression Picking",
        "Make Lockpicks Unbreakable",
        "Mod Alchemy Effectiveness",
        "Apply Weapon Swing Spell",
        "Mod Commanded Actor Limit",
        "Apply Sneaking Spell",
        "Mod Player Magic Slowdown",
        "Mod Ward Magicka Absorption Pct",
        "Mod Initial Ingredient Effects Learned",
        "Purify Alchemy Ingredients",
        "Filter Activation",
        "Can Dual Cast Spell",
        "Mod Tempering Health",
        "Mod Enchantment Power",
        "Mod Soul Pct Captured to Weapon",
        "Mod Soul Gem Enchanting",
        "Mod # Applied Enchantments Allowed",
        "Set Activate Label",
        "Mod Shout OK",
        "Mod Poison Dose Count",
        "Should Apply Placed Item",
        "Mod Armor Rating",
        "Mod Lockpicking Crime Chance",
        "Mod Ingredients Harvested",
        "Mod Spell Range (Target Loc.)",
        "Mod Potions Created",
        "Mod Lockpicking Key Reward Chance",
        "Allow Mount Actor",
    ];

    pub fn name(index: u8) -> Option<&'static str> {
        NAMES.get(index as usize).copied()
    }
    pub const MOD_PLAYER_MAGIC_SLOWDOWN: u8 = 70;
}

/// What an entry point effect does to the value (xEdit "Function").
pub mod function {
    pub const SET_VALUE: u8 = 1;
    pub const ADD_VALUE: u8 = 2;
    pub const MULTIPLY_VALUE: u8 = 3;
    pub const ADD_RANGE_TO_VALUE: u8 = 4;
    pub const ADD_ACTOR_VALUE_MULT: u8 = 5;
    pub const ABSOLUTE_VALUE: u8 = 6;
    pub const NEGATIVE_ABSOLUTE_VALUE: u8 = 7;
    pub const ADD_LEVELED_LIST: u8 = 8;
    pub const ADD_ACTIVATE_CHOICE: u8 = 9;
    pub const SELECT_SPELL: u8 = 10;
    pub const SELECT_TEXT: u8 = 11;
    pub const SET_TO_ACTOR_VALUE_MULT: u8 = 12;
    pub const MULTIPLY_ACTOR_VALUE_MULT: u8 = 13;
    pub const MULTIPLY_ONE_PLUS_ACTOR_VALUE_MULT: u8 = 14;
    pub const SET_TEXT: u8 = 15;
}

/// `PERK` `DATA` (5 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PerkData {
    pub is_trait: bool,
    /// The level it asks for.
    pub level: u8,
    pub ranks: u8,
    pub playable: bool,
    pub hidden: bool,
}

/// What a perk effect is (`PRKE` type and its `DATA`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerkEffectKind {
    /// Sets `stage` of `quest` when the perk is taken.
    Quest { quest: FormRef, stage: u8 },
    /// Gives the ability.
    Ability { spell: FormRef },
    EntryPoint {
        /// See [`entry_point`].
        entry_point: u8,
        /// See [`function`].
        function: u8,
        /// Condition tabs the entry point has.
        tabs: u8,
    },
    /// A `PRKE` type this crate does not know, with its `DATA` unread.
    Unknown(u8),
}

/// The parameters of an entry point's function (`EPFT` and `EPFD`).
#[derive(Debug, Clone, PartialEq, Default)]
pub enum PerkParam<'a> {
    #[default]
    None,
    Float(f32),
    /// Two floats: a range, or (for the "actor value mult" functions)
    /// the actor value's index and a factor.
    Floats(f32, f32),
    /// A leveled item or a spell.
    Form(FormRef),
    Text(Cow<'a, str>),
    LText(LString<'a>),
    /// A type this crate does not know: `EPFT` and the raw `EPFD`.
    Raw(u8, &'a [u8]),
}

/// One effect of a perk.
#[derive(Debug, Clone, PartialEq)]
pub struct PerkEffect<'a> {
    pub kind: PerkEffectKind,
    /// The perk rank it belongs to (0 for the first).
    pub rank: u8,
    /// Effects on one entry point apply by priority, lowest first.
    pub priority: u8,
    /// Conditions by tab (`PRKC`), in file order.
    pub conditions: Vec<(i8, Vec<Condition<'a>>)>,
    /// `EPFT`.
    pub param_type: Option<u8>,
    pub param: PerkParam<'a>,
    /// `EPF2`: the label of an activate choice.
    pub label: Option<LString<'a>>,
    /// `EPF3`: flags of an activate choice.
    pub choice_flags: Option<u32>,
}

impl PerkEffect<'_> {
    /// The conditions of tab `tab`.
    pub fn tab(&self, tab: i8) -> &[Condition<'_>] {
        self.conditions
            .iter()
            .find(|(t, _)| *t == tab)
            .map_or(&[], |(_, c)| c.as_slice())
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Perk<'a> {
    pub form_id: u32,
    pub edid: Cow<'a, str>,
    pub full: Option<LString<'a>>,
    pub description: Option<LString<'a>>,
    /// What an actor must meet to take the perk.
    pub conditions: Vec<Condition<'a>>,
    pub data: Option<PerkData>,
    /// `NNAM`: the next perk of the chain.
    pub next: Option<FormRef>,
    pub effects: Vec<PerkEffect<'a>>,
    pub subrecords: Vec<Subrecord<'a>>,
    pub unknown: Vec<Unknown<'a>>,
}

fn decode_effect_data(kind: u8, d: &[u8]) -> std::result::Result<PerkEffectKind, ErrorKind> {
    parse(d, |c| {
        Ok(match kind {
            EFFECT_QUEST => {
                let quest = c.form()?;
                let stage = c.u8()?;
                // Three bytes of padding.
                let rest = c.remaining();
                c.skip(rest)?;
                PerkEffectKind::Quest { quest, stage }
            }
            EFFECT_ABILITY => PerkEffectKind::Ability { spell: c.form()? },
            EFFECT_ENTRY_POINT => PerkEffectKind::EntryPoint {
                entry_point: c.u8()?,
                function: c.u8()?,
                tabs: c.u8()?,
            },
            other => {
                let rest = c.remaining();
                c.skip(rest)?;
                PerkEffectKind::Unknown(other)
            }
        })
    })
}

fn decode_param<'a>(
    kind: u8,
    d: &'a [u8],
    loc: bool,
) -> std::result::Result<PerkParam<'a>, ErrorKind> {
    Ok(match kind {
        1 => PerkParam::Float(parse(d, |c| c.f32())?),
        2 => {
            let (a, b) = parse(d, |c| Ok((c.f32()?, c.f32()?)))?;
            PerkParam::Floats(a, b)
        }
        3..=5 => PerkParam::Form(parse(d, |c| c.form())?),
        6 => PerkParam::Text(text(d)),
        7 => PerkParam::LText(decode_lstring(d, loc, StringTable::Strings)?),
        other => PerkParam::Raw(other, d),
    })
}

impl<'a> RecordView<'a> for Perk<'a> {
    const SIGNATURE: [u8; 4] = *b"PERK";
    view_accessors!();
    fn decode(body: &'a RecordBody<'_>, loc: bool) -> Result<Self> {
        // The effect being read: between its `PRKE` and `PRKF`.
        let mut open: Option<(u8, PerkEffect<'a>, bool)> = None;
        decode_with!(Perk, b"PERK", body, v, |sig, d| {
            match sig {
                b"EDID" => v.edid = text(d),
                b"FULL" => v.full = Some(decode_lstring(d, loc, StringTable::Strings)?),
                b"DESC" => v.description = Some(decode_lstring(d, loc, StringTable::DlStrings)?),
                b"NNAM" => v.next = Some(parse(d, |c| c.form())?),
                b"PRKE" => {
                    if let Some((_, e, _)) = open.take() {
                        v.effects.push(e);
                    }
                    let (kind, rank, priority) = parse(d, |c| Ok((c.u8()?, c.u8()?, c.u8()?)))?;
                    open = Some((
                        kind,
                        PerkEffect {
                            kind: PerkEffectKind::Unknown(kind),
                            rank,
                            priority,
                            conditions: Vec::new(),
                            param_type: None,
                            param: PerkParam::None,
                            label: None,
                            choice_flags: None,
                        },
                        false,
                    ));
                }
                b"DATA" => match &mut open {
                    Some((kind, e, seen)) if !*seen => {
                        e.kind = decode_effect_data(*kind, d)?;
                        *seen = true;
                    }
                    Some(_) => return Err(ErrorKind::Invalid("two DATA in one perk effect")),
                    None => {
                        check_size(d, &[5])?;
                        v.data = Some(parse(d, |c| {
                            Ok(PerkData {
                                is_trait: c.u8()? != 0,
                                level: c.u8()?,
                                ranks: c.u8()?,
                                playable: c.u8()? != 0,
                                hidden: c.u8()? != 0,
                            })
                        })?);
                    }
                },
                b"PRKC" => {
                    let tab = parse(d, |c| c.i8())?;
                    let (_, e, _) = open
                        .as_mut()
                        .ok_or(ErrorKind::Invalid("PRKC outside a perk effect"))?;
                    e.conditions.push((tab, Vec::new()));
                }
                b"CTDA" | b"CIS1" | b"CIS2" => {
                    return match &mut open {
                        Some((_, e, _)) => {
                            let (_, list) = e
                                .conditions
                                .last_mut()
                                .ok_or(ErrorKind::Invalid("perk effect CTDA without PRKC"))?;
                            crate::condition::condition_field(list, sig, d)
                        }
                        None => crate::condition::condition_field(&mut v.conditions, sig, d),
                    };
                }
                b"EPFT" => {
                    let (_, e, _) = open
                        .as_mut()
                        .ok_or(ErrorKind::Invalid("EPFT outside a perk effect"))?;
                    e.param_type = Some(parse(d, |c| c.u8())?);
                }
                b"EPFD" => {
                    let (_, e, _) = open
                        .as_mut()
                        .ok_or(ErrorKind::Invalid("EPFD outside a perk effect"))?;
                    e.param = decode_param(e.param_type.unwrap_or(0), d, loc)?;
                }
                b"EPF2" => {
                    let (_, e, _) = open
                        .as_mut()
                        .ok_or(ErrorKind::Invalid("EPF2 outside a perk effect"))?;
                    e.label = Some(decode_lstring(d, loc, StringTable::Strings)?);
                }
                b"EPF3" => {
                    let (_, e, _) = open
                        .as_mut()
                        .ok_or(ErrorKind::Invalid("EPF3 outside a perk effect"))?;
                    // Two 16-bit fields in the masters; kept as one value.
                    e.choice_flags = Some(match d.len() {
                        2 => u32::from(parse(d, |c| c.u16())?),
                        _ => parse(d, |c| c.u32())?,
                    });
                }
                b"PRKF" => {
                    if let Some((_, e, _)) = open.take() {
                        v.effects.push(e);
                    }
                }
                _ => return Ok(false),
            }
            Ok(true)
        })
        .map(|mut v: Perk<'a>| {
            // A last effect without its end marker.
            if let Some((_, e, _)) = open.take() {
                v.effects.push(e);
            }
            v
        })
    }
}
