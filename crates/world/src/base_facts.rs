//! What an actor's base gives it: its level, race, sex, voice type, combat
//! style and AI data, each read from the record of its template chain that
//! governs that kind of data (`ACBS` template flags). What scripts and
//! aliases set lies on top and is not among them.
//!
//! Sources: the Creation Kit wiki "Template Data" (Use Traits: race, sex,
//! voice type; Use Stats: level; Use AI Data: aggression and combat
//! style), UESP "Skyrim Mod:Mod File Format/NPC_", and "Stats Tab" for
//! the level of an actor that scales with the player.
//!
//! TODO(unverified): the level the original's `GetLevel` reports for a
//! leveled actor, and when it changes: no page says. Here it is the level
//! its stats are computed at.

use sky_loadorder::GlobalFormId;
use sky_records::actors::{AiData, template_flags};

use crate::actor_stats::level_of;
use crate::actors::{ActorRecords, NpcInfo, TemplateChain};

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
    /// Use AI Data, as is `ai`.
    pub combat_style: Option<GlobalFormId>,
    pub ai: Option<AiData>,
}

/// The facts of the actor with base `base` placed as `seed`, its leveled
/// lists picked as its appearance's are, in one walk of the template
/// chain. None when `base` leads to no `NPC_`. Where the chain breaks
/// later, what is not settled by then comes from the first record. A
/// look: it keeps no level (see [`crate::leveling`]).
pub fn base_facts(db: &impl ActorRecords, base: GlobalFormId, seed: u64) -> Option<BaseFacts> {
    const FLAGS: [u16; 3] = [
        template_flags::STATS,
        template_flags::TRAITS,
        template_flags::AI_DATA,
    ];
    let mut chain = TemplateChain::new(db, base, seed).ok()?;
    let level = |n: &NpcInfo| level_of(&n.acbs.unwrap_or_default(), db.pick_level(seed));
    let traits_of = |n: &NpcInfo| (n.race, n.female, n.voice);
    let ai_of = |n: &NpcInfo| (n.combat_style, n.ai);
    let first = &chain.npc;
    let own = (first.acbs, traits_of(first), ai_of(first));
    let (mut stats, mut traits, mut ai) = (None, None, None);
    loop {
        let n = &chain.npc;
        // A record settles a kind of data that it does not take from a
        // template.
        let [here_stats, here_traits, here_ai] =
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
        if stats.is_some() && traits.is_some() && ai.is_some() {
            break;
        }
        if !matches!(chain.advance(), Ok(true)) {
            break;
        }
    }
    let (race, female, voice) = traits.unwrap_or(own.1);
    let (combat_style, ai) = ai.unwrap_or(own.2);
    Some(BaseFacts {
        level: stats
            .unwrap_or_else(|| level_of(&own.0.unwrap_or_default(), db.pick_level(seed))),
        race,
        female,
        voice,
        combat_style,
        ai,
    })
}

#[cfg(test)]
#[path = "base_facts_tests.rs"]
mod tests;
