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
//! - A caster has one summon at a time, of any spell (UESP
//!   "Skyrim:Conjuration": "one summoned creature or reanimated zombie"),
//!   or what its perks make of that: two with Twin Souls (the "Mod
//!   Commanded Actor Limit" entry point, `limit`). A new one
//!   beyond the limit sends the oldest away.
//!
//! A raised corpse (a Reanimate effect, `sky_runtime`) is one of these
//! too, with the same limit, but its time is its effect's: it is not
//! saved with the summons, it leaves the list when the effect does, and
//! to send it away is to end the effect (it dies), never to delete it.
//!
//! TODO(unverified): the follow distances are the game settings'
//! names; how the original picks the creature's foe is not documented.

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
    /// A raised corpse, not a creature made for the summon.
    pub raised: bool,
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
        self.make_room(caster, limit);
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
            raised: false,
        });
    }

    /// The caster's oldest go until one more fits `limit`.
    fn make_room(&mut self, caster: GlobalFormId, limit: usize) {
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
    }

    /// A banishing reached `target`: a summoned creature goes, one that
    /// lives in the world stays (UESP "Skyrim:Banish",
    /// <https://en.uesp.net/wiki/Skyrim:Banish>).
    pub(super) fn banish(&mut self, target: GlobalFormId) {
        if self
            .summoned
            .iter()
            .any(|s| s.creature == target && !s.raised)
        {
            self.dismiss(target);
        }
    }

    /// `caster` takes the summoned `target` for its own, for the time the
    /// summon has left (UESP "Skyrim:Command Daedra",
    /// <https://en.uesp.net/wiki/Skyrim:Command_Daedra>).
    /// TODO(unverified): what the command's own duration ends.
    pub(super) fn command(&mut self, target: GlobalFormId, caster: GlobalFormId, limit: usize) {
        let mine = |s: &Summoned| s.creature == target && !s.raised && s.caster != caster;
        if !self.summoned.iter().any(mine) {
            return;
        }
        self.make_room(caster, limit);
        if let Some(s) = self.summoned.iter_mut().find(|s| s.creature == target) {
            s.caster = caster;
        }
        // Whom it fought for its old master is not its foe now.
        self.fighters.remove(&target);
    }

    /// A reanimation raised `corpse` for `caster`, who keeps `limit`.
    pub(super) fn raised(&mut self, corpse: GlobalFormId, caster: GlobalFormId, limit: usize) {
        self.summoned.retain(|s| s.creature != corpse);
        self.make_room(caster, limit);
        // It starts over: whom it fought alive is not its foe now.
        self.fighters.remove(&corpse);
        self.push_raised(corpse, caster);
    }

    fn push_raised(&mut self, creature: GlobalFormId, caster: GlobalFormId) {
        if self.summoned.len() >= MAX_SUMMONED {
            self.released.push(creature);
            return;
        }
        self.summoned.push(Summoned {
            creature,
            caster,
            left: 0.0,
            raised: true,
        });
    }

    /// Ends the effects of the raised sent away, and brings the list to
    /// what the effects say (a load has only those).
    pub(super) fn sync_raised(&mut self, rt: &mut Runtime) {
        for id in std::mem::take(&mut self.released) {
            rt.end_reanimation(id);
        }
        self.summoned
            .retain(|s| !s.raised || rt.raised_by(s.creature) == Some(s.caster));
        for (id, caster) in rt.raised() {
            if self.summoner(id).is_none() {
                self.fighters.remove(&id);
                self.push_raised(id, caster);
            }
        }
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
        // The raised are not deleted: their effects say what they are.
        self.released.clear();
        gone.extend(
            self.summoned
                .drain(..)
                .filter(|s| !s.raised)
                .map(|s| s.creature),
        );
        gone
    }

    /// `creature` goes now.
    pub fn dismiss(&mut self, creature: GlobalFormId) {
        let Some(i) = self.summoned.iter().position(|s| s.creature == creature) else {
            return;
        };
        if self.summoned.remove(i).raised {
            self.released.push(creature);
        } else if self.dismissed.len() < MAX_SUMMONED {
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

    /// Whether `id` was made for a summon, so that the summon list, not its
    /// cell or its packages, brings it into the world. A raised corpse is
    /// an actor of the world like any other.
    pub(crate) fn made_summon(&self, id: GlobalFormId) -> bool {
        self.summoned.iter().any(|s| s.creature == id && !s.raised)
    }

    /// Time passes for the summoned: they go when their time is up, or
    /// their caster is dead, or a while after they die.
    pub(crate) fn age_summons(&mut self, rt: &Runtime, dt: f32) {
        let mut gone = Vec::new();
        for s in &mut self.summoned {
            if s.raised {
                if rt.is_dead(s.caster) || rt.is_disabled(s.caster) || rt.is_disabled(s.creature) {
                    gone.push(s.creature);
                }
                continue;
            }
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
                        face: None,
                    }),
                );
            } else {
                let to = lead.feet - me.feet;
                ai.set_combat(s.creature, Some(Order::Face(to.y.atan2(to.x))));
            }
        }
    }
}
