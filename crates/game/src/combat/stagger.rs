//! The player staggered: by what staggers others (a power attack, a bash,
//! a stagger effect, a shout's push, a trap), in either view, as its own
//! graph plays it (`staggerStart` to `staggerStop`). While it lasts it
//! can neither fight, cast, shout, sprint nor jump; it may still walk
//! (UESP "Skyrim:Combat", "Staggering", which marks that as in need of
//! verification).
//!
//! Nothing public says how the original weighs a blow against what the
//! target wears, or what a block does to it (the formula on that page's
//! talk page is from disassembly and is not used): the player follows the
//! others' rule here. TODO(unverified): that every power attack and bash
//! staggers, through a block too, and how strongly.

use super::{Combat, STAGGER_MAX, STAGGER_TIME};
use crate::player_graph::{PlayerAct, PlayerGraph};
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};

/// The player's stagger under way. Not saved: a load ends it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Stagger {
    timer: f32,
    /// What the graphs are still to be told: the block coming down, and
    /// the stagger with its strength.
    lower_block: bool,
    tell: Option<Option<f32>>,
    /// The body's graph took `staggerStart` and has not raised
    /// `staggerStop`.
    playing: bool,
}

impl Combat {
    /// Whether the player reels.
    pub fn player_staggered(&self) -> bool {
        self.player.stagger.is_some()
    }

    /// The player (`player`) is staggered, `magnitude` strong when an
    /// effect says (0 to 1): what it was about ends, and one already
    /// reeling starts over.
    pub(super) fn stagger_player(&mut self, player: GlobalFormId, magnitude: Option<f32>) {
        // A killmove's pair has the graphs.
        if self.in_killmove(player) {
            return;
        }
        // Begun over, the graph may still play the one before.
        let was = self.player.stagger.unwrap_or_default();
        let lower_block = std::mem::take(&mut self.player.blocking) || was.lower_block;
        self.break_player_acts(player);
        let magnitude = magnitude
            .filter(|m| m.is_finite())
            .map(|m| m.clamp(0.0, 1.0));
        self.player.stagger = Some(Stagger {
            lower_block,
            tell: Some(magnitude),
            playing: was.playing,
            timer: 0.0,
        });
    }

    /// Its swing, draw, casts and shout end with nothing loosed: its graph
    /// is owed what breaks them off, as no key will say it.
    pub(super) fn break_player_acts(&mut self, player: GlobalFormId) {
        if self.player.draw.take().is_some() {
            self.spells.owe(player, "attackStop");
        }
        self.player_end_swing();
        self.end_player_cast(player, HAND_LEFT);
        self.end_player_cast(player, HAND_RIGHT);
        if self.spells.player_shout.take().is_some() {
            self.spells.owe(player, "shoutStop");
        }
        self.break_player_power();
    }

    /// What the player's graphs are to be told of a stagger begun since
    /// the last take.
    pub(super) fn take_player_stagger(&mut self) -> Vec<PlayerAct> {
        let Some(s) = self.player.stagger.as_mut() else {
            return Vec::new();
        };
        let block = std::mem::take(&mut s.lower_block).then_some(PlayerAct::Block(false));
        let stagger = (s.tell.take()).map(|magnitude| PlayerAct::Stagger { magnitude });
        block.into_iter().chain(stagger).collect()
    }

    /// Follows the stagger in the body's `graph` after its update.
    pub(crate) fn player_stagger_heard(&mut self, graph: &PlayerGraph) {
        let Some(s) = self.player.stagger.as_mut() else {
            return;
        };
        if graph.took("staggerStart") {
            s.playing = true;
        } else if s.playing
            && graph
                .raised_events()
                .any(|e| e.eq_ignore_ascii_case("staggerStop"))
        {
            self.player.stagger = None;
        }
    }

    /// The stagger goes on `dt` seconds: without a graph that plays it,
    /// [`STAGGER_TIME`]; with one, to its `staggerStop` and at most
    /// [`STAGGER_MAX`].
    pub(super) fn advance_player_stagger(&mut self, dt: f32) {
        let Some(s) = self.player.stagger.as_mut() else {
            return;
        };
        s.timer += dt.max(0.0);
        if s.timer >= STAGGER_MAX || s.timer >= STAGGER_TIME && !s.playing {
            self.player.stagger = None;
        }
    }

    /// Ends the stagger: the player can act no more (dead, paralyzed, in a
    /// killmove), sits or swims. A block its graphs were not told to lower yet
    /// counts as up again: what ends the player's acts lowers it, and
    /// tells them.
    pub(super) fn drop_player_stagger(&mut self) {
        if self.player.stagger.take().is_some_and(|s| s.lower_block) {
            self.player.blocking = true;
        }
    }
}
