//! Summoned creatures: what a summon effect brought stays at its
//! caster's side for the effect's duration, fights whoever fights the
//! caster, and then goes.
//!
//! The host places the creature ([`Combat::take_summons`]) and hands it
//! back with [`Combat::summoned`]. From then on:
//!
//! - It fights the caster's foe: an NPC caster's target, or the nearest
//!   one that fights the caster or the creature. It never fights its
//!   caster.
//! - Out of a fight it follows: farther than
//!   `fSummonedCreatureMaxFollowDist` (400) from the caster it runs back
//!   to within `fSummonedCreatureMinFollowDist` (250).
//! - It goes when its time is up, when its caster dies, or
//!   `fSummonedCreatureFadeOutSeconds` (1.5) after it dies
//!   ([`Combat::take_dismissed`]: the host takes it out of the world).
//! - A caster has one summon at a time (UESP "Skyrim:Conjuration"), or
//!   what its perks make of that: two with Twin Souls (the "Mod
//!   Commanded Actor Limit" entry point, `limit`). A new one
//!   beyond the limit sends the oldest away.
//!
//! TODO(unverified): the follow distances are the game settings'
//! names; how the original picks the creature's foe is not documented;
//! that Twin Souls' limit counts creatures of any spell (it is checked
//! per caster, not per spell).

use super::*;

/// `fSummonedCreatureMaxFollowDist`, vanilla.
pub const FOLLOW_MAX: f32 = 400.0;
/// `fSummonedCreatureMinFollowDist`, vanilla.
pub const FOLLOW_MIN: f32 = 250.0;
/// `fSummonedCreatureFadeOutSeconds`, vanilla.
pub const FADE_OUT: f32 = 1.5;
/// Summons a caster keeps at once.
pub const SUMMONS_PER_CASTER: usize = 1;
/// Summons kept at most in all.
const MAX_SUMMONED: usize = sky_save::MAX_SUMMONS;

/// A creature at its caster's side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summoned {
    pub creature: GlobalFormId,
    pub caster: GlobalFormId,
    /// Seconds it has left.
    pub left: f32,
}

impl Combat {
    /// The host placed `creature` for `caster` for `seconds`: it is that
    /// caster's from now on (the caster's oldest beyond
    /// [`SUMMONS_PER_CASTER`] goes).
    pub fn summoned(&mut self, creature: GlobalFormId, caster: GlobalFormId, seconds: f32) {
        self.summoned_up_to(creature, caster, seconds, SUMMONS_PER_CASTER);
    }

    /// [`Combat::summoned`] for a caster that keeps `limit` summons at
    /// once (what the perks of `limit` make of
    /// [`SUMMONS_PER_CASTER`]; a load puts back what the save kept).
    pub fn summoned_up_to(
        &mut self,
        creature: GlobalFormId,
        caster: GlobalFormId,
        seconds: f32,
        limit: usize,
    ) {
        let mine: Vec<GlobalFormId> = self
            .summoned
            .iter()
            .filter(|s| s.caster == caster)
            .map(|s| s.creature)
            .collect();
        let over = (mine.len() + 1).saturating_sub(limit.max(1));
        for old in mine.into_iter().take(over) {
            self.dismiss(old);
        }
        if self.summoned.len() >= MAX_SUMMONED {
            // No room to keep track of it: it goes, so that the host
            // takes its reference out of the game.
            self.dismissed.push(creature);
            return;
        }
        let left = if seconds.is_finite() && seconds > 0.0 {
            seconds
        } else {
            FADE_OUT
        };
        self.summoned.push(Summoned {
            creature,
            caster,
            left,
        });
    }

    /// The creatures summoned and at their caster's side.
    pub fn summons(&self) -> &[Summoned] {
        &self.summoned
    }

    /// The summoned creatures that went since the last take, for the
    /// host to take out of the world.
    pub fn take_dismissed(&mut self) -> Vec<GlobalFormId> {
        std::mem::take(&mut self.dismissed)
    }

    /// Every summoned creature, and those that went and the host has
    /// not taken yet: all go now (a load, [`Combat::loaded`]).
    pub fn drop_summons(&mut self) -> Vec<GlobalFormId> {
        let mut gone = std::mem::take(&mut self.dismissed);
        gone.extend(self.summoned.drain(..).map(|s| s.creature));
        gone
    }

    /// `creature` goes now.
    pub fn dismiss(&mut self, creature: GlobalFormId) {
        let before = self.summoned.len();
        self.summoned.retain(|s| s.creature != creature);
        if self.summoned.len() < before && self.dismissed.len() < MAX_SUMMONED {
            self.dismissed.push(creature);
        }
    }

    /// The summoner of `creature`, while it is summoned.
    pub fn summoner(&self, creature: GlobalFormId) -> Option<GlobalFormId> {
        self.summoned
            .iter()
            .find(|s| s.creature == creature)
            .map(|s| s.caster)
    }

    /// Time passes for the summoned: they go when their time is up, or
    /// their caster is dead, or a while after they die.
    pub(crate) fn age_summons(&mut self, rt: &Runtime, dt: f32) {
        let mut gone = Vec::new();
        for s in &mut self.summoned {
            if rt.is_dead(s.creature) {
                s.left = s.left.min(FADE_OUT);
            }
            s.left -= dt;
            if s.left <= 0.0 || rt.is_dead(s.caster) || rt.is_disabled(s.creature) {
                gone.push(s.creature);
            }
        }
        for c in gone {
            self.dismiss(c);
        }
    }

    /// The foe the summoned `creature` of `caster` should fight: its
    /// caster's target, else the nearest one fighting the caster or it.
    pub(super) fn summon_foe(
        &self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        creature: GlobalFormId,
        caster: GlobalFormId,
    ) -> Option<GlobalFormId> {
        let alive = |o: GlobalFormId| {
            o != caster
                && o != creature
                && !rt.is_dead(o)
                && !rt.is_disabled(o)
                && self.summoner(o) != Some(caster)
        };
        if let Some(t) = self
            .fighters
            .get(&caster)
            .and_then(|f| f.target)
            .filter(|&t| alive(t))
        {
            return Some(t);
        }
        let at = Self::spot_of(ai, scales, player, creature)?.feet;
        self.fighters
            .iter()
            .filter(|(id, f)| {
                alive(**id) && (f.target == Some(caster) || f.target == Some(creature))
            })
            .filter_map(|(&id, _)| {
                Some((Self::spot_of(ai, scales, player, id)?.feet.distance(at), id))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)
    }

    /// The summoned this think, before the others: each takes its
    /// caster's foe (never its caster).
    pub(super) fn aim_summons(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
    ) {
        let list = self.summoned.clone();
        for s in list {
            if rt.is_dead(s.creature) {
                continue;
            }
            let foe = self.summon_foe(ai, scales, rt, player, s.creature, s.caster);
            let f = self
                .fighters
                .entry(s.creature)
                .or_insert_with(|| Fighter::new(0.0));
            let bad = f.target.is_some_and(|t| {
                t == s.caster
                    || rt.is_dead(t)
                    || self
                        .summoned
                        .iter()
                        .any(|o| o.creature == t && o.caster == s.caster)
            });
            if bad || (f.target.is_none() && foe.is_some()) {
                f.target = foe;
            }
            // Never sought out again by its own look.
            f.look_in = DETECT_EVERY;
        }
    }

    /// The summoned out of a fight follow their caster (after the
    /// think's orders, which they override).
    pub(super) fn lead_summons(
        &self,
        ai: &mut Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
    ) {
        for s in &self.summoned {
            if rt.is_dead(s.creature)
                || self
                    .fighters
                    .get(&s.creature)
                    .is_some_and(|f| f.target.is_some())
            {
                continue;
            }
            let (Some(me), Some(lead)) = (
                Self::spot_of(ai, scales, player, s.creature),
                Self::spot_of(ai, scales, player, s.caster),
            ) else {
                continue;
            };
            let far = me.feet.distance(lead.feet);
            let going = matches!(ai.combat(s.creature), Some(Order::Go { .. }));
            if far > FOLLOW_MAX || (going && far > FOLLOW_MIN) {
                ai.set_combat(
                    s.creature,
                    Some(Order::Go {
                        goal: lead.feet,
                        gait: Gait::Run,
                        tolerance: FOLLOW_MIN * 0.8,
                    }),
                );
            } else {
                let to = lead.feet - me.feet;
                ai.set_combat(s.creature, Some(Order::Face(to.y.atan2(to.x))));
            }
        }
    }
}
