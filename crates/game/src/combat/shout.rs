//! Shouts in a fight: the player's shout key and the NPCs' (dragons')
//! shouts. Which words go and what the voice then needs is the runtime's
//! ([`sky_runtime::shouts`]); the spell of the last word goes from the
//! shouter's mouth along its aim like any other (the combat magic module), paid
//! by nothing.
//!
//! The player holds the shout key: the longer it holds, the more words
//! ([`ShoutSettings::words_held`]); the shout goes when the key is let go,
//! or at once when the hold reaches the last word it can use. While its
//! voice recovers the key does nothing. A power in the voice slot goes at
//! once on the key, without words or recovery (TODO: a greater power's
//! once a day).
//!
//! An NPC with a shout (one in its spell list) and its voice recovered
//! shouts all its words at its foe when it is within reach of the shout's
//! spell: it aims for `fAIShoutMinAimSeconds` (2 s), then the shout goes
//! ([`NPC_SHOUT_CHANCE`] of the times it could).
//!
//! Its graph is sent `shoutStart` when it begins and `shoutRelease` when
//! the shout goes. The dragon and draugr graphs exhale on that and end the
//! shout themselves; the human ones leave the inhale by other events only
//! (`MT_BreathExhaleShort` and the like), so they get `shoutStop`
//! ([`send_owed`]), as does any graph whose shout is broken off.
//! TODO(unverified): when the original sends the human exhale's events.
//!
//! TODO(unverified): how often an NPC shouts when it can, and that its
//! aim is `fAIShoutMinAimSeconds` long (the setting's name says it is the
//! least).

use std::sync::Arc;

use sky_runtime::magic::MagicItem;
use sky_runtime::shouts::{NoShout, ShoutSettings, Shouted};

use super::*;

/// How often an NPC that can shout does, when it would cast.
pub const NPC_SHOUT_CHANCE: f32 = 0.5;
/// `fAIShoutMinAimSeconds`, vanilla.
pub const NPC_SHOUT_AIM: f32 = 2.0;

/// Sends an NPC's graph the `event` its cast owes. A graph that does not
/// take `shoutRelease` where it is would inhale for good, and take no
/// attack: its shout is stopped.
pub fn send_owed(a: &mut Animator, event: &str) {
    let stuck = event == "shoutRelease" && !a.would_take(event);
    a.send_event(if stuck { "shoutStop" } else { event });
}

/// The player's shout key, held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PlayerShout {
    pub(super) shout: GlobalFormId,
    /// Seconds held.
    pub(super) held: f32,
    /// Words it can use.
    pub(super) words: usize,
}

/// A shout an NPC knows: the shout, its words, and the spell of its last.
#[derive(Debug, Clone)]
pub(super) struct KnownShout {
    pub(super) shout: GlobalFormId,
    pub(super) words: usize,
    pub(super) item: Arc<MagicItem>,
}

/// The shouts `actor` has whose last word casts a hostile spell aimed at
/// another, with all their words (an NPC's are whole).
pub(super) fn known_shouts(rt: &Runtime, actor: GlobalFormId) -> Vec<KnownShout> {
    rt.actor_shouts(actor)
        .into_iter()
        .filter_map(|shout| {
            let words = rt.shout_words(actor, shout);
            let def = rt.shout_def(shout)?;
            let spell = def.words.get(words.checked_sub(1)?)?.spell?;
            let item = rt.magic_item(spell)?;
            item.hostile().then_some(KnownShout { shout, words, item })
        })
        .collect()
}

/// A shout that went.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShoutReport {
    pub shout: Shouted,
}

impl Combat {
    /// The shout the player holds its key for, if any.
    pub fn player_shouting(&self) -> Option<GlobalFormId> {
        self.spells.player_shout.map(|s| s.shout)
    }

    /// The player presses the shout key: the shout in its voice slot
    /// starts, unless its voice recovers or it knows none of its words.
    pub fn player_shout(&mut self, rt: &Runtime) -> Result<GlobalFormId, NoShout> {
        let player = rt.player();
        if rt.is_dead(player) || rt.magic_flags(player).paralyzed {
            return Err(NoShout::NoShout);
        }
        let shout = rt.equipped_shout(player).ok_or(NoShout::NoShout)?;
        if rt.voice_power(player) == Some(shout) {
            // It goes at the next tick ([`Combat::player_shout_tick`]).
            self.spells.player_shout = Some(PlayerShout {
                shout,
                held: 0.0,
                words: 0,
            });
            return Ok(shout);
        }
        if rt.voice_recovery(player) > 0.0 {
            return Err(NoShout::Recovering);
        }
        let words = rt.shout_words(player, shout);
        if words == 0 {
            return Err(NoShout::NoWords);
        }
        self.spells.player_shout = Some(PlayerShout {
            shout,
            held: 0.0,
            words,
        });
        self.spells.owe(player, "shoutStart");
        Ok(shout)
    }

    /// The player lets go of the shout key: the words its hold reached
    /// go, from `from` along `dir`.
    #[allow(clippy::too_many_arguments)]
    pub fn player_shout_release(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        collision: Option<&CollisionWorld>,
        feet: Vec3,
        from: Vec3,
        dir: Vec3,
    ) -> Result<ShoutReport, NoShout> {
        let s = self.spells.player_shout.take().ok_or(NoShout::NoShout)?;
        let settings = rt.shout_settings();
        let player = rt.player();
        if s.words == 0 {
            let power = Shouted {
                shout: s.shout,
                words: 0,
                spell: s.shout,
                recovery: 0.0,
            };
            if let Some(item) = rt.magic_item(s.shout) {
                magic::spell_sound(rt, &item, sky_records::magic::sound_type::RELEASE, player);
                self.deliver(
                    ai,
                    scales,
                    rt,
                    (player, feet),
                    collision,
                    magic::Delivery {
                        caster: player,
                        item: &item,
                        from,
                        dir,
                        aim: None,
                        seconds: None,
                    },
                );
            }
            return Ok(ShoutReport { shout: power });
        }
        let words = settings.words_held(s.held, s.words);
        let shouted = rt.shout(player, s.shout, words)?;
        self.shout_goes(
            ai,
            scales,
            rt,
            (player, feet),
            collision,
            player,
            shouted,
            from,
            dir,
            None,
        );
        Ok(ShoutReport { shout: shouted })
    }

    /// The player's shout key this frame: held long enough for the last
    /// word it can use, the shout goes.
    pub(super) fn player_shout_tick(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        feet: Vec3,
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        let Some(s) = &mut self.spells.player_shout else {
            return;
        };
        let player = rt.player();
        if rt.is_dead(player) || rt.magic_flags(player).paralyzed {
            self.spells.player_shout = None;
            return;
        }
        s.held += dt;
        let settings: ShoutSettings = rt.shout_settings();
        if s.held < settings.hold_for(s.words) {
            return;
        }
        let from = self.player_eye(feet);
        let dir = self.player_aim();
        // A shout that cannot go now ends all the same.
        let _ = self.player_shout_release(ai, scales, rt, collision, feet, from, dir);
    }

    /// `shouter`'s `shouted` goes: its spell along `dir` from `from`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shout_goes(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        shouter: GlobalFormId,
        shouted: Shouted,
        from: Vec3,
        dir: Vec3,
        aim: Option<GlobalFormId>,
    ) {
        self.spells.owe(shouter, "shoutRelease");
        let Some(item) = rt.magic_item(shouted.spell) else {
            return;
        };
        magic::spell_sound(rt, &item, sky_records::magic::sound_type::RELEASE, shouter);
        self.deliver(
            ai,
            scales,
            rt,
            player,
            collision,
            magic::Delivery {
                caster: shouter,
                item: &item,
                from,
                dir,
                aim,
                seconds: None,
            },
        );
    }
}
