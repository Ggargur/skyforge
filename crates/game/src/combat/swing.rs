//! A melee swing as a thing that lasts, for the NPCs and the player
//! alike: its hit lands when the attack clip raises `HitFrame`, it ends
//! on `attackStop` (`marks`), and a graph that raises neither is timed
//! out.
//!
//! The player's swing ([`PlayerSwing`]) starts on the press
//! ([`Combat::player_press`]): a power attack's stamina is paid and the
//! killmove picked there, as an NPC's are. The target, reach and facing
//! are those of the hit frame. A press while it lasts does not restart
//! it. The vanilla graph (`1hm_behavior.hkx`, `1HM_AttackBehavior`) has
//! the combo window in its transitions' intervals: `attackStart` from
//! `AttackRight_State` is heard from `weaponSwing` to `AttackWinEnd`
//! and starts the next swing inside `AttackWinStart`..`AttackWinEnd`
//! (the `...Left` events from the backhand and the left hand); the dual
//! attacks are heard from any state of it and start in the same window.
//! Power attacks and bashes hear no such event. Our graph runtime does
//! not run transition intervals, so the rule is applied here.
//!
//! The third-person graph's events count, in both views (the first
//! person graph is told the same attacks): one swing is one hit whatever
//! the camera. TODO(unverified): which graph the engine listens to in
//! first person (its `attackStop` comes some 0.2 s later than the body's)
//! and that nothing chains out of a power attack. The dual power attack
//! hits once a `HitFrame`, three times.
//!
//! A swing is not saved: a load drops it, and a save made in the middle
//! loads with the stamina paid and no hit to come.

use std::collections::HashMap;

use glam::Vec3;
use sky_ai::Ai;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_runtime::Runtime;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use sky_runtime::remarks::Deed;

use super::{
    BASH_HIT, BASH_TIME, Blow, BlowKind, Combat, SWING_HIT, SWING_MAX, Strike, Swing,
    attacks::{self, Blows},
    objects,
};
use crate::player_graph::PlayerGraph;

/// `CriticalCharge`, `GreatCriticalCharge` and `ShieldCharge`
/// (Skyrim.esm).
const CRITICAL_CHARGE: u32 = 0x0c_b406;
const GREAT_CRITICAL_CHARGE: u32 = 0x0c_b407;
const SHIELD_CHARGE: u32 = 0x05_8f6a;

/// Events of a graph are heard from this far into a swing (seconds at
/// the weapon's speed): the last swing's `attackStop` is raised again an
/// update later, and no attack's first event of ours comes this soon.
const SWING_HEARD: f32 = 0.15;

/// Whether a swing (or a `bash`) `timer` seconds old reached its hit,
/// and whether it is over, by what its graph raised (`None`: it has no
/// graph, and time tells). A bash's clip does not play at the weapon's
/// speed, so its `timer` is in real seconds.
pub(super) fn marks(bash: bool, timer: f32, raised: Option<&dyn Fn(&str) -> bool>) -> (bool, bool) {
    let said = |name| raised.is_some_and(|r| r(name));
    if bash {
        return (
            said("HitFrame") || timer >= BASH_HIT,
            timer >= BASH_TIME || said("bashStop"),
        );
    }
    match raised {
        Some(_) => (
            said("HitFrame") || timer > SWING_MAX * 0.5,
            said("attackStop") || timer > SWING_MAX,
        ),
        None => (timer >= SWING_HIT, timer >= SWING_HIT * 2.5),
    }
}

/// `PowerBashPerk` (Skyrim.esm).
const POWER_BASH_PERK: u32 = 0x05_8f67;
/// A power bash does three times a bash's damage (UESP "Skyrim:Block";
/// the races' `ATKD` give `bashPowerStart` 1.5 and `bashStart` 0.5).
const POWER_BASH_MULT: f32 = 3.0;

/// The player's swing under way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerSwing {
    pub swing: Swing,
    pub power: bool,
    pub bash: bool,
    /// The event of an attack made out of a sprint
    /// ([`Combat::sprint_attack`]).
    pub sprint: Option<&'static str>,
    /// The first hit frame passed.
    pub hit: bool,
    blows: Blows,
    /// Seconds at the weapon's speed, as its clip plays (a bash's: real
    /// seconds).
    timer: f32,
    speed: f32,
    /// The weapons it is swung with (right, left): another one ends it.
    weapons: [Option<GlobalFormId>; 2],
    /// Stamina paid, given back when the graph refuses the attack.
    cost: f32,
    /// The graph has not yet said whether it takes the attack.
    asked: bool,
    /// `weaponSwing` passed: the next swing is heard.
    swung: bool,
    /// Inside `AttackWinStart`..`AttackWinEnd`.
    window: bool,
    /// The window closed.
    closed: bool,
    /// The press heard, waiting for the window.
    next: Option<(Swing, bool)>,
}

impl PlayerSwing {
    /// Whether a press of `swing` is heard now (see the module docs).
    fn hears(&self, swing: Swing, power: bool) -> bool {
        if self.bash || self.power || self.closed {
            return false;
        }
        swing == Swing::Dual || (!power && self.swing != Swing::Dual && self.swung)
    }
}

/// What a press of an attack key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// A swing or a bash started ([`Combat::player_swinging`]): its graph
    /// is to be told.
    Started,
    /// The next swing: it starts in the combo window.
    Queued,
    /// Nothing: one is under way, or the player cannot.
    Ignored,
    /// A killmove started instead.
    Killmove,
}

impl Combat {
    /// The player's swing under way.
    pub fn player_swinging(&self) -> Option<&PlayerSwing> {
        self.player.swing.as_ref()
    }

    /// Drops the player's swing: it does not hit (the weapon put away, a
    /// seat taken, a door, a stagger).
    pub fn player_end_swing(&mut self) {
        self.player.swing = None;
        self.player.chained = false;
    }

    /// Whether a queued swing started since the last take: its graph is to
    /// be told.
    pub(crate) fn take_player_chain(&mut self) -> bool {
        std::mem::take(&mut self.player.chained)
    }

    /// The `weaponSpeedMult` and `leftWeaponSpeedMult` of `actor`: each
    /// weapon's speed (`WEAP`) times the actor value (the CK wiki
    /// "Weapon": the speed of its attack animation), and for a two-handed
    /// sword, axe or hammer times `fWeaponTwoHandedAnimationSpeedMult`
    /// (UESP "Skyrim:Two-handed": an attack takes 34/45 s over its
    /// speed, which is the clip's 17/15 s over 1.5). TODO(unverified):
    /// that bows and crossbows are not sped up by it.
    pub fn swing_speeds(&self, rt: &Runtime, actor: GlobalFormId) -> [f32; 2] {
        let gear = self.gear.get(&actor);
        [
            (HAND_RIGHT, "weaponspeedmult"),
            (HAND_LEFT, "leftweaponspeedmult"),
        ]
        .map(|(hand, value)| {
            let held = gear.and_then(|g| g.hand(hand));
            let mut weapon = held
                .map(|w| w.info.speed)
                .filter(|s| s.is_finite() && *s > 0.0)
                .unwrap_or(1.0);
            if held.is_some_and(|w| w.info.two_handed() && !w.info.is_ranged()) {
                weapon *= self.config.two_handed_speed;
            }
            let value = attacks::speed_mult(rt.actor_value(actor, value).unwrap_or(0.0));
            (weapon * value).clamp(0.1, 10.0)
        })
    }

    fn weapons_of(&self, actor: GlobalFormId) -> [Option<GlobalFormId>; 2] {
        let gear = self.gear.get(&actor);
        [HAND_RIGHT, HAND_LEFT].map(|h| gear.and_then(|g| g.hand(h)).map(|w| w.form))
    }

    /// Whether nothing keeps the player from fighting.
    fn player_can_swing(&self, rt: &Runtime) -> bool {
        let player = rt.player();
        !(rt.is_dead(player)
            || self.shooting(player)
            || rt.magic_flags(player).paralyzed
            || rt.is_ragdolled(player)
            || self.in_killmove(player))
    }

    /// The player pressed an attack key with the hands of `swing`, facing
    /// `yaw` from `feet` (the left only with a weapon in it or as the
    /// fist beside a spell, both only with a weapon in each hand, else the
    /// right). Holding its block, it
    /// bashes, and a power bash with the key held and `PowerBashPerk`
    /// (the `PowerBash` idle asks for it, of the player alone). Without
    /// stamina a power attack is a normal one, and a bash nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn player_press(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        at: (Vec3, f32),
        swing: Swing,
        power: bool,
        graph: Option<&crate::animation::Animator>,
        collision: Option<&CollisionWorld>,
    ) -> Press {
        let player = rt.player();
        // The left fist beside a spell or a staff in the right hand.
        let fist = self.player_casts(rt) && rt.equipped_spell(player, HAND_LEFT).is_none();
        let gear = self.gear.get(&player);
        let swing = match swing {
            Swing::Left if gear.is_some_and(|g| g.left.is_some()) => Swing::Left,
            Swing::Left if fist && gear.is_none_or(|g| g.shield().is_none()) => Swing::Left,
            Swing::Dual if gear.is_some_and(|g| g.dual()) => Swing::Dual,
            _ => Swing::Right,
        };
        if !self.player_can_swing(rt) {
            return Press::Ignored;
        }
        let bash = self.player.blocking;
        if let Some(s) = &mut self.player.swing {
            if bash || !s.hears(swing, power) {
                return Press::Ignored;
            }
            if !s.window {
                s.next = Some((swing, power));
                return Press::Queued;
            }
            // The blow of the one left behind is not lost.
            self.land_player_swing(ai, scales, rt, at, collision);
        }
        self.begin_player_swing(ai, scales, rt, at, (swing, power), bash, graph)
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_player_swing(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        (feet, yaw): (Vec3, f32),
        (swing, power): (Swing, bool),
        bash: bool,
        graph: Option<&crate::animation::Animator>,
    ) -> Press {
        let player = rt.player();
        // In god mode nothing is spent, so nothing is needed.
        let able = rt.god() || rt.actor_value(player, "stamina").unwrap_or(0.0) >= 1.0;
        let power =
            power && able && (!bash || rt.has_perk(player, GlobalFormId::new(0, POWER_BASH_PERK)));
        let full = if bash {
            if !able {
                return Press::Ignored;
            }
            if power {
                self.config.bash.power_stamina
            } else {
                self.config.bash.stamina
            }
        } else if power {
            self.swing_cost(rt, player, swing)
        } else {
            0.0
        };
        let cost = rt.spend_stamina(player, full);
        rt.break_invisibility(player);
        rt.end_ethereal(player);
        if !bash {
            let reach = self.swing_reach(rt, player, swing);
            let target = Self::player_target(ai, rt, feet, yaw, reach);
            if let Some(target) = target
                && let Some(foe) = Self::spot(ai, scales, target)
                && let Some(event) = self.start_killmove(
                    ai,
                    rt,
                    (player, feet, yaw),
                    (target, foe.feet, foe.yaw),
                    (swing, power),
                    None,
                    graph,
                )
            {
                if self.player_paired.len() < super::MAX_BLOWS {
                    self.player_paired.push(event);
                }
                self.player.swing = None;
                return Press::Killmove;
            }
        }
        let speed = self.swing_speeds(rt, player)[swing.speed_of()];
        let sprint = self.sprint_attack(rt, swing, power, bash);
        self.player.swing = Some(PlayerSwing {
            swing,
            power,
            bash,
            sprint,
            hit: false,
            blows: Blows::default(),
            timer: 0.0,
            speed,
            weapons: self.weapons_of(player),
            cost,
            asked: true,
            swung: false,
            window: false,
            closed: false,
            next: None,
        });
        Press::Started
    }

    /// The attack the sprinting player makes with `swing`: the event of
    /// the sprint attack idles whose conditions hold (`IDLE`
    /// `AttackRightForwardSprinting_1hand` and `_2hand`,
    /// `AttackRightPowerForwardSprinting`, `...2HW...`, `...2HM...`,
    /// `AttackPowerLeftHandForwardSprinting`). One-handed weapons ask
    /// `CriticalCharge`, two-handed ones `GreatCriticalCharge`. The
    /// left hand's plain one has no event in the last plugin that has
    /// it (`Dragonborn.esm`), and the dual one is the werewolf's.
    fn sprint_attack(
        &self,
        rt: &mut Runtime,
        swing: Swing,
        power: bool,
        bash: bool,
    ) -> Option<&'static str> {
        let player = rt.player();
        if !rt.is_sprinting(player) || self.player.sneaking {
            return None;
        }
        let perk = |rt: &Runtime, id| rt.has_perk(player, GlobalFormId::new(0, id));
        let one = |rt: &Runtime| perk(rt, CRITICAL_CHARGE);
        // `BlockBashSprint`: a bash out of a sprint behind a raised
        // shield, with `ShieldCharge`.
        if bash {
            let shield = rt.equipped_item_type(player, HAND_LEFT) == 10;
            return (shield && perk(rt, SHIELD_CHARGE)).then_some("BlockBashSprint");
        }
        match swing {
            Swing::Right => match rt.equipped_item_type(player, HAND_RIGHT) {
                1..=4 if one(rt) => Some(if power {
                    "attackPowerStart_Sprint"
                } else {
                    "attackStartSprint"
                }),
                t @ 5..=6 if perk(rt, GREAT_CRITICAL_CHARGE) => Some(match (power, t) {
                    (false, _) => "attackStartSprint",
                    (true, 5) => "attackPowerStart_2HMSprint",
                    (true, _) => "attackPowerStart_2HWSprint",
                }),
                _ => None,
            },
            Swing::Left if power && one(rt) => {
                matches!(rt.equipped_item_type(player, HAND_LEFT), 1..=4)
                    .then_some("attackPowerStart_SprintLeftHand")
            }
            _ => None,
        }
    }

    /// What of the player's swing has not landed hits now.
    pub(super) fn land_player_swing(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        at: (Vec3, f32),
        collision: Option<&CollisionWorld>,
    ) -> Option<Blow> {
        let s = self.player.swing.as_mut()?;
        let (swing, power) = (s.swing, s.power);
        let hands = s.blows.rest(swing, power);
        self.player_blow(ai, scales, rt, at, collision, hands)
    }

    /// `hands` of the player's swing hit: the nearest actor in reach in
    /// front of it takes the blows, a breakable thing before it, and with
    /// neither the world ([`super::world_blow`]).
    fn player_blow(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        (feet, yaw): (Vec3, f32),
        collision: Option<&CollisionWorld>,
        hands: &[usize],
    ) -> Option<Blow> {
        let player = rt.player();
        let s = self.player.swing.as_mut().filter(|_| !hands.is_empty())?;
        s.hit = true;
        let (swing, power, bash) = (s.swing, s.power, s.bash);
        let reach = if bash {
            self.config.bash.reach
        } else {
            self.swing_reach(rt, player, swing)
        };
        let target = Self::player_target(ai, rt, feet, yaw, reach);
        // A thing takes the swing where no actor is in reach, or where it
        // stands between.
        let things = objects::Things::of(rt, collision);
        let thing = match target.and_then(|t| ai.actor(t)) {
            Some(a) => things.between(feet, a.feet()),
            None => things.in_reach(feet, yaw, reach),
        };
        // A torch bash sets alight what its flame passes through.
        if bash && objects::torch_held(rt, player).is_some() {
            let swept = things.swept(feet, yaw, reach);
            for other in swept.into_iter().filter(|&t| Some(t) != thing) {
                self.strike_thing(rt, other, (swing, power, bash), hands);
            }
        }
        if let Some(thing) = thing {
            self.strike_thing(rt, thing, (swing, power, bash), hands);
            return None;
        }
        let Some(target) = target else {
            if !self.swing_at_world(rt, collision, (feet, yaw), (swing, bash), reach) {
                eprintln!("attack: nobody in reach");
            }
            return None;
        };
        if bash {
            let (mut raw, source) = self.bash_raw(rt, player);
            if power {
                raw *= POWER_BASH_MULT;
                let list = self.race_attack_list(rt, player);
                let info = super::attacks::attack_info(&list, "bashPowerStart", true);
                rt.set_attack_type(player, info.attack_type);
            }
            let blow = self.apply(
                rt,
                Strike {
                    attacker: player,
                    target,
                    source,
                    hand: sky_runtime::magic::HAND_RIGHT,
                    raw,
                    power,
                    blocking: false,
                    kind: BlowKind::Bash,
                    quiet: false,
                },
            );
            rt.set_attack_type(player, None);
            return Some(blow);
        }
        let blocking = self.blocks(ai, scales, (player, feet), target, feet);
        // The sprint may have ended since the press; its attack's perks
        // ask `IsSprinting` of the blow.
        let sprinting = rt.is_sprinting(player);
        let sprint = self.player.swing.as_ref().and_then(|s| s.sprint);
        rt.set_sprinting(sprinting || sprint.is_some());
        let blow = self.hit_with(rt, player, target, (swing, power, hands), blocking);
        rt.set_sprinting(sprinting);
        blow
    }

    /// The player's swing goes on `dt` seconds: it hits, hears the combo
    /// window, starts the next one and ends by what `graph` (its body's)
    /// raised in its last update, or by time without one.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn advance_player_swing(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        feet: Vec3,
        graph: Option<&PlayerGraph>,
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        let player = rt.player();
        let weapons = self.weapons_of(player);
        let can = self.player_can_swing(rt);
        let Some(s) = self.player.swing.as_mut() else {
            return;
        };
        if !can || s.weapons != weapons {
            self.player_end_swing();
            return;
        }
        if std::mem::take(&mut s.asked) && graph.is_some_and(PlayerGraph::attack_refused) {
            // The graph would not: drawing, in the air, staggered.
            let cost = s.cost;
            self.player_end_swing();
            rt.restore_actor_value(player, "stamina", cost);
            return;
        }
        // The graph leaves the attack for a shout, and a swing's for the
        // block too, with no `HitFrame` or `attackStop` to come.
        if graph.is_some_and(|g| g.took("shoutStart") || (!s.bash && g.took("blockStart"))) {
            self.player_end_swing();
            return;
        }
        s.timer += dt.max(0.0) * if s.bash { 1.0 } else { s.speed };
        let heard = s.timer >= SWING_HEARD;
        let raised = |name: &str| {
            heard && graph.is_some_and(|g| g.raised_events().any(|e| e.eq_ignore_ascii_case(name)))
        };
        let (at_hit, over) = marks(
            s.bash,
            s.timer,
            graph.is_some().then_some(&raised as &dyn Fn(&str) -> bool),
        );
        if graph.is_some() {
            let swung = s.swung;
            s.swung |= raised("weaponSwing") || raised("weaponLeftSwing") || raised("HitFrame");
            if s.swung && !swung && !s.bash {
                rt.remark_on_player(Deed::Swing);
            }
            if raised("AttackWinStart") || raised("AttackWinStartLeft") {
                s.window = true;
            }
            if raised("AttackWinEnd") || raised("AttackWinEndLeft") {
                s.window = false;
                s.closed = true;
            }
        } else {
            s.swung |= at_hit;
            s.window |= at_hit;
        }
        let at = (feet, self.player.yaw);
        // Without a graph to count its blows they land as one.
        let hands = match graph {
            Some(_) => {
                let frame = raised("HitFrame");
                s.blows.step(s.swing, s.power, frame, !s.hit && at_hit)
            }
            None => (at_hit && !s.hit).then(|| s.blows.rest(s.swing, s.power)),
        };
        if let Some(hands) = hands {
            self.player_blow(ai, scales, rt, at, collision, hands);
        }
        let Some(s) = self.player.swing.as_ref() else {
            return;
        };
        if let Some(next) = s.next
            && s.window
            && s.hit
        {
            self.player.swing = None;
            self.player.chained = {
                let graph = graph.map(PlayerGraph::animator);
                self.begin_player_swing(ai, scales, rt, at, next, false, graph)
            } == Press::Started;
        } else if over {
            self.player.swing = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swing_is_marked_by_its_graph_or_by_time() {
        let none = |_: &str| false;
        let hit = |e: &str| e == "HitFrame";
        let stop = |e: &str| e == "attackStop";
        assert_eq!(marks(false, 0.2, Some(&none)), (false, false));
        assert_eq!(marks(false, 0.2, Some(&hit)), (true, false));
        assert_eq!(marks(false, 0.2, Some(&stop)), (false, true));
        assert_eq!(marks(false, SWING_MAX * 0.6, Some(&none)), (true, false));
        assert_eq!(marks(false, SWING_MAX + 0.1, Some(&none)), (true, true));
        assert_eq!(marks(false, SWING_HIT, None), (true, false));
        assert_eq!(marks(false, SWING_HIT * 2.5, None), (true, true));
        assert_eq!(marks(true, BASH_HIT, Some(&none)), (true, false));
        assert_eq!(marks(true, 0.2, Some(&hit)), (true, false));
        assert_eq!(marks(true, BASH_TIME, None), (true, true));
    }
}
