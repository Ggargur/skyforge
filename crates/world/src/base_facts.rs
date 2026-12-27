//! What an actor's base gives it: its level, race, sex, voice type, combat
//! style, AI data and base data (essential, protected, respawn, stealth
//! meter, name), each read from the record of its template chain that
//! governs that kind of data (`ACBS` template flags), and which scripts it
//! runs. Ghost, invulnerable, unique and "doesn't bleed" are the own
//! record's. What scripts and aliases set lies on top and is not among
//! them.
//!
//! Sources: the Creation Kit wiki "Template Data" (Use Traits: race, sex,
//! voice type; Use Stats: level; Use AI Data: aggression and combat
//! style; Use Keywords: keywords), UESP "Skyrim Mod:Mod File Format/NPC" (the `ACBS` bits; "Use
//! Base Data" covers the name and the Essential, Protected, Respawn and
//! "Doesn't affect stealth meter" flags), and "Stats Tab" for the level of
//! an actor that scales with the player.
//!
//! The Creation Kit writes inherited values into the child, so the
//! masters show what follows a template. Of their 2,988 records with a
//! template and "Use Base Data", essential differs from the template's in
//! none, protected in 2, respawn in 3 and the stealth meter in none, but
//! unique in 12, ghost in 12, "doesn't bleed" in 14 and invulnerable in
//! 19 (`MQ206Alduin` is invulnerable and `AlduinBase` is not): those four
//! are never taken from a template.
//!
//! TODO(unverified): whether Unique follows "Use Base Data" (UESP does not
//! list it); here it is the own record's, and for respawning the
//! base-data record's.
//!
//! TODO(unverified): the level the original's `GetLevel` reports for a
//! leveled actor, and when it changes: no page says. Here it is the level
//! its stats are computed at.

use sky_loadorder::GlobalFormId;
use sky_records::actors::{AiData, template_flags};

use crate::actor_stats::level_of;
use crate::actors::{ActorRecords, Form, NpcInfo, PICK_LEVEL, TemplateChain};

/// `ACBS` flags (UESP "Skyrim Mod:Mod File Format/NPC"; "Doesn't affect
/// stealth meter" is CK wiki "Actor"'s name and xEdit's bit).
const ESSENTIAL: u32 = 0x2;
const RESPAWN: u32 = 0x8;
const UNIQUE: u32 = 0x20;
const OFF_STEALTH_METER: u32 = 0x40;
const PROTECTED: u32 = 0x800;
const DOESNT_BLEED: u32 = 0x0001_0000;
const GHOST: u32 = 0x2000_0000;
const INVULNERABLE: u32 = 0x8000_0000;

/// The facts of one reference of a base ([`base_facts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BaseFacts {
    /// Use Stats, at the reference's pick level; never 0.
    pub level: u16,
    /// Use Traits, as are `female` and `voice`.
    pub race: Option<GlobalFormId>,
    pub female: bool,
    /// None: the race's voice for the sex.
    pub voice: Option<GlobalFormId>,
    /// That of "Use Keywords": the actor has its keywords.
    pub keywords_from: GlobalFormId,
    /// Use AI Data, as is `ai`.
    pub combat_style: Option<GlobalFormId>,
    pub ai: Option<AiData>,
    /// Use Base Data, as are `protected`, `comes_back`,
    /// `off_stealth_meter` and `data_from`.
    pub essential: bool,
    pub protected: bool,
    /// That record has Respawn and is not unique.
    pub comes_back: bool,
    /// "Doesn't affect stealth meter".
    pub off_stealth_meter: bool,
    /// That record: it names the actor.
    pub data_from: GlobalFormId,
    /// The first record's own marks, whatever its template says.
    pub ghost: bool,
    pub invulnerable: bool,
    pub bleeds: bool,
    pub unique: bool,
}

/// What the base data settling record gives.
#[derive(Clone, Copy)]
struct BaseData {
    essential: bool,
    protected: bool,
    comes_back: bool,
    off_stealth_meter: bool,
    data_from: GlobalFormId,
}

fn acbs_flags(n: &NpcInfo) -> u32 {
    n.acbs.map_or(0, |a| a.flags)
}

fn base_data(id: GlobalFormId, n: &NpcInfo) -> BaseData {
    let has = |flag| acbs_flags(n) & flag != 0;
    BaseData {
        essential: has(ESSENTIAL),
        protected: has(PROTECTED),
        comes_back: has(RESPAWN) && !has(UNIQUE),
        off_stealth_meter: has(OFF_STEALTH_METER),
        data_from: id,
    }
}

type Traits = (Option<GlobalFormId>, bool, Option<GlobalFormId>);
type Ai = (Option<GlobalFormId>, Option<AiData>);

fn traits_of(n: &NpcInfo) -> Traits {
    (n.race, n.female, n.voice)
}

fn ai_of(n: &NpcInfo) -> Ai {
    (n.combat_style, n.ai)
}

/// The facts of a first record with the `ACBS` flags `own`, from the kinds
/// of data as they were settled.
fn facts(
    own: u32,
    level: u16,
    (race, female, voice): Traits,
    (combat_style, ai): Ai,
    data: BaseData,
    keywords_from: GlobalFormId,
) -> BaseFacts {
    BaseFacts {
        level,
        race,
        female,
        voice,
        keywords_from,
        combat_style,
        ai,
        essential: data.essential,
        protected: data.protected,
        comes_back: data.comes_back,
        off_stealth_meter: data.off_stealth_meter,
        data_from: data.data_from,
        ghost: own & GHOST != 0,
        invulnerable: own & INVULNERABLE != 0,
        bleeds: own & DOESNT_BLEED == 0,
        unique: own & UNIQUE != 0,
    }
}

/// The facts of the actor with base `base` placed as `seed`, its leveled
/// lists picked as its appearance's are, in one walk of the template
/// chain. None when `base` leads to no `NPC_`. Where the chain breaks
/// later, what is not settled by then comes from the first record. A
/// look: it keeps no level (see [`crate::leveling`]).
pub fn base_facts(db: &impl ActorRecords, base: GlobalFormId, seed: u64) -> Option<BaseFacts> {
    const FLAGS: [u16; 5] = [
        template_flags::STATS,
        template_flags::TRAITS,
        template_flags::AI_DATA,
        template_flags::BASE_DATA,
        template_flags::KEYWORDS,
    ];
    let mut chain = TemplateChain::new(db, base, seed).ok()?;
    let level = |n: &NpcInfo| level_of(&n.acbs.unwrap_or_default(), db.pick_level(seed));
    let first = &chain.npc;
    let first_id = chain.id;
    let own = (
        first.acbs,
        traits_of(first),
        ai_of(first),
        base_data(chain.id, first),
    );
    let (mut stats, mut traits, mut ai, mut data, mut keywords) = (None, None, None, None, None);
    loop {
        let n = &chain.npc;
        // A record settles a kind of data that it does not take from a
        // template.
        let [here_stats, here_traits, here_ai, here_data, here_keywords] =
            FLAGS.map(|flag| n.template.is_none() || n.template_flags & flag == 0);
        if here_stats {
            stats.get_or_insert_with(|| level(n));
        }
        if here_traits {
            traits.get_or_insert_with(|| traits_of(n));
        }
        if here_ai {
            ai.get_or_insert_with(|| ai_of(n));
        }
        if here_data {
            data.get_or_insert_with(|| base_data(chain.id, n));
        }
        if here_keywords {
            keywords.get_or_insert(chain.id);
        }
        if [
            stats.is_some(),
            traits.is_some(),
            ai.is_some(),
            data.is_some(),
            keywords.is_some(),
        ] == [true; 5]
        {
            break;
        }
        if !matches!(chain.advance(), Ok(true)) {
            break;
        }
    }
    Some(facts(
        own.0.map_or(0, |a| a.flags),
        stats.unwrap_or_else(|| level_of(&own.0.unwrap_or_default(), db.pick_level(seed))),
        traits.unwrap_or(own.1),
        ai.unwrap_or(own.2),
        data.unwrap_or(own.3),
        keywords.unwrap_or(first_id),
    ))
}

/// The facts of the record alone, no template followed: what
/// `ActorBase.*` answers. It knows no reference, so its `level` is the one
/// at [`PICK_LEVEL`]; its `data_from` is `base`. None when `base` is no
/// `NPC_`.
pub fn record_facts(db: &impl ActorRecords, base: GlobalFormId) -> Option<BaseFacts> {
    let Some(Form::Npc(n)) = db.form(base) else {
        return None;
    };
    let level = level_of(&n.acbs.unwrap_or_default(), PICK_LEVEL);
    let data = base_data(base, &n);
    let (traits, ai) = (traits_of(&n), ai_of(&n));
    Some(facts(acbs_flags(&n), level, traits, ai, data, base))
}

/// The records whose scripts the actor runs, the farthest template first,
/// its own last: the chain while a record has "Use Script", lists picked
/// for `seed`. A chain that breaks gives the records reached before; what
/// leads to no `NPC_` gives none.
pub fn script_records(db: &impl ActorRecords, base: GlobalFormId, seed: u64) -> Vec<GlobalFormId> {
    let Ok(mut chain) = TemplateChain::new(db, base, seed) else {
        return Vec::new();
    };
    let mut records = vec![chain.id];
    while chain.npc.template_flags & template_flags::SCRIPT != 0
        && matches!(chain.advance(), Ok(true))
    {
        records.push(chain.id);
    }
    records.reverse();
    records
}

#[cfg(test)]
#[path = "base_facts_tests.rs"]
mod tests;
