//! `Game.SetPlayerAIDriven`: the player walked by the packages of its
//! quest aliases and scenes (the opening's line-up and block). The flag
//! lets packages run on the player (the Creation Kit wiki's page of the
//! function, read as a web search's excerpt).
//!
//! The player is run by an [`Ai`] of its own: the actors' one draws,
//! fights, senses and saves what it runs, and the player has all of that
//! already. It shares the navmeshes and the furniture, and walks without
//! a capsule; the host puts the player where it got to.
//!
//! Nothing of the walk is saved: after a load the package is chosen again
//! from where the player stands, and its start fragment runs again.
//!
//! Once a package has it on a marker of furniture, the walk ends and the
//! player takes the furniture as if it had activated it (its graph plays
//! the enter clip), then activates it itself so the furniture's scripts
//! hear it ([`super::seated`]). It gets up when its own graph raises
//! `IdleFurnitureExit`.
//!
//! TODO(unverified): the player's own `NPC_` packages are not read, so
//! without an alias or scene package it stands. It does not go round other
//! actors, and its walk follows no door into another space.

use glam::Vec3;
use sky_ai::{ActorSpec, Ai, AiConfig, Frame, GameTime};
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_world::World;

use super::{AiDriver, GameHost, Ways, load_package, send_package_events};

/// Past this, level and in height, the player was moved by something else
/// (a script's `MoveTo`, a trip) and the walk goes on from there.
const MOVED: (f32, f32) = (64.0, 256.0);

#[derive(Debug, Default)]
pub(super) struct Driven {
    pub(super) ai: Ai,
    /// The alias packages it was given, each with its quest.
    given: Vec<(GlobalFormId, GlobalFormId)>,
    /// Where the host left the player.
    left: Vec3,
    /// The heading the host was last told.
    yaw: f32,
    /// The last one walked on foot: furniture turns the body at once.
    walking: f32,
    /// The player took furniture itself since the walk began: the seats
    /// it holds are not the walk's to give up.
    pub(super) taken: bool,
}

impl AiDriver {
    /// The player to walk, as it stands now, or `None` when its packages
    /// do not move it (any more).
    pub fn drive_player(&mut self, player: Option<ActorSpec>) {
        let now = self.driven.ai.actors().first().map(|a| a.reference);
        let Some(spec) = player else {
            if let Some(me) = now {
                // Its seat is given up where it was taken, unless the
                // player is on furniture of its own by now.
                let mine = !self.driven.taken;
                if mine {
                    std::mem::swap(&mut self.ai.furniture, &mut self.driven.ai.furniture);
                }
                self.driven.ai.remove(me);
                if mine {
                    std::mem::swap(&mut self.ai.furniture, &mut self.driven.ai.furniture);
                }
                self.driven = Driven::default();
                self.aliases.remove(&me);
                // The runtime forgets its package, as for an actor gone.
                self.departed.push(me);
            }
            return;
        };
        // The walk stays on the navmesh and never drops to it: a player
        // moved to a little above it would stand in the air for good.
        let on_nav = |feet: Vec3| match self.nav.locate(feet) {
            Some((_, p)) if p.truncate().distance(feet.truncate()) < 1.0 => {
                let near = (feet.z - p.z).abs() <= MOVED.1;
                if near { feet.with_z(p.z) } else { feet }
            }
            _ => feet,
        };
        let off = spec.feet - self.driven.left;
        if now.is_none() {
            self.driven = Driven::default();
            self.driven.ai = Ai::new(AiConfig::default());
            self.driven.left = spec.feet;
            (self.driven.yaw, self.driven.walking) = (spec.yaw, spec.yaw);
            let feet = on_nav(spec.feet);
            self.driven.ai.add(ActorSpec { feet, ..spec });
        } else if off.truncate().length() > MOVED.0 || off.z.abs() > MOVED.1 {
            self.driven.ai.teleport(spec.reference, on_nav(spec.feet));
            self.driven.left = spec.feet;
        }
    }

    /// The AI that runs `actor`: the player's own for `player`.
    pub fn ai_of(&mut self, actor: GlobalFormId, player: GlobalFormId) -> &mut Ai {
        if actor == player {
            &mut self.driven.ai
        } else {
            &mut self.ai
        }
    }

    /// Where the walk has the player's feet, and how far its heading
    /// turned since the last call. None on furniture: the walk gives the
    /// body its marker's heading at once, and the view turns with the body
    /// as it gets on.
    pub fn player_walked(&mut self) -> Option<(Vec3, f32)> {
        let a = self.driven.ai.actors().first()?;
        let (feet, yaw, on) = (a.feet(), a.yaw(), a.using().is_some());
        let turn = yaw - std::mem::replace(&mut self.driven.yaw, yaw);
        if on {
            return Some((feet, 0.0));
        }
        self.driven.walking = yaw;
        Some((feet, turn))
    }

    /// Where the walk headed on foot, last.
    pub fn player_walk_heading(&self) -> Option<f32> {
        self.driven.ai.actors().first()?;
        Some(self.driven.walking)
    }

    /// The furniture the walk has got the player onto, for the player to
    /// take a marker of with its own graph.
    pub fn player_package_seat(&self) -> Option<GlobalFormId> {
        let seat = self.driven.ai.actors().first()?.using()?;
        Some(seat.furniture)
    }

    /// The package the walk runs.
    pub fn player_package(&self) -> Option<GlobalFormId> {
        Some(self.driven.ai.actors().first()?.package()?.id)
    }

    /// The host put the player at `feet`.
    pub fn player_put(&mut self, feet: Vec3) {
        self.driven.left = feet;
    }

    /// One frame of the player's walk, after the actors'.
    pub(super) fn walk_player(
        &mut self,
        world: &World<'_>,
        runtime: Option<&mut Runtime>,
        ways: Option<&Ways>,
        dt: f32,
        time: GameTime,
    ) {
        let Some(a) = self.driven.ai.actors().first() else {
            return;
        };
        let (me, feet) = (a.reference, a.feet());
        if let Some(rt) = runtime.as_deref() {
            let given = rt.alias_packages(me);
            let ids: Vec<_> = given.iter().map(|g| (g.quest, g.package)).collect();
            if ids != self.driven.given {
                let list: Vec<_> = given
                    .iter()
                    .filter_map(|g| {
                        let mut p = load_package(world, g.package)?;
                        p.bind_aliases(&|a| rt.alias_ref(g.quest, u32::try_from(a).ok()?));
                        Some((g.quest, p))
                    })
                    .collect();
                let packages = list.iter().map(|(_, p)| p.clone()).collect();
                self.driven.ai.set_alias_packages(me, packages);
                self.aliases.insert(me, list);
                self.driven.given = ids;
            }
        }
        let mut host = GameHost {
            world,
            runtime: runtime.as_deref(),
            refs: &mut self.refs,
            ways,
            nav: Some(&self.nav),
            owners: Some(&self.aliases),
        };
        std::mem::swap(&mut self.ai.furniture, &mut self.driven.ai.furniture);
        let (events, _) = self.driven.ai.tick(
            Frame {
                dt,
                time,
                nav: &self.nav,
                collision: None,
                player: feet,
                ground_ready: &|_| true,
            },
            &mut host,
        );
        std::mem::swap(&mut self.ai.furniture, &mut self.driven.ai.furniture);
        if let Some(rt) = runtime {
            send_package_events(rt, &events);
        }
    }
}
