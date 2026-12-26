//! Favours: the follower in the favour state ([`sky_runtime::favor`])
//! takes the player's order from the crosshair and carries it out.
//!
//! - The activate key, while it awaits one: on an item, pick it up (into
//!   the follower's inventory; theft by the port's rules, the player's
//!   crime); on a place, go there and wait (`sWaitHere`,
//!   `WaitingForPlayer`). On anything else the key does what it does.
//! - It walks there by the navmesh. It says its agreeing line when it
//!   sets out, its refusing one when it cannot get there, and its leaving
//!   one when the state ends without an order (the dialogue topics
//!   `AGRE`, `REFU` and `FEXT`).
//! - The state ends: the order carried out or given up; Tab or Escape
//!   while it awaits one; the follower dead, down, disabled or no
//!   teammate; a fight; a load door; the player farther than
//!   `fFavorRequestRadius`; no order within `fFavorRequestWaitTimer`; a
//!   load.
//!
//! Commands: players' accounts of command mode (the UESP and Creation Kit
//! wiki pages refused the fetch). TODO(unverified): what the three
//! `fFavorRequest*` settings do (their names are followed; the wait timer
//! also bounds the walk), how near is there, the lines said when, that one
//! order ends the state, and the ordinary prompt for an item.

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_runtime::favor::{Favor, FavorOrder};
use sky_world::World;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::physics::game_setting_f32;
use crate::scripts::ScriptHost;
use crate::sink::SceneSink;
use crate::travel::SpaceKey;

/// How near its goal a follower has arrived, over the ground and up or
/// down.
const NEAR: f32 = 150.0;
const NEAR_UP: f32 = 160.0;

/// The `fFavorRequest*` settings.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    pick: f32,
    radius: f32,
    wait: f32,
}

impl Limits {
    /// The load order's, else the masters' values.
    pub(super) fn of(world: &World<'_>) -> Limits {
        let get = |name, or| {
            game_setting_f32(world, name)
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(or)
        };
        Limits {
            pick: get("fFavorRequestPickDistance", 2100.0),
            radius: get("fFavorRequestRadius", 4000.0),
            wait: get("fFavorRequestWaitTimer", 40.0),
        }
    }
}

/// What the crosshair would have the follower do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Aimed {
    Item(GlobalFormId),
    Place(Vec3),
}

/// What the crosshair (`aim`: origin and direction) orders, while a
/// follower awaits an order.
pub(super) fn aimed(
    host: &ScriptHost,
    limits: Limits,
    (origin, dir): (Vec3, Vec3),
    scene: &dyn SceneSink,
    collision: &CollisionWorld,
) -> Option<Aimed> {
    let rt = host.runtime()?;
    if rt.favor()?.order.is_some() {
        return None;
    }
    match host.pick_reaching(limits.pick, origin, dir, scene, collision) {
        Some((id, _)) => {
            rt.item_info(rt.base_of(id)?)?;
            Some(Aimed::Item(id))
        }
        None => {
            let far = collision.camera_ray(origin, dir, limits.pick)?;
            Some(Aimed::Place(origin + dir * far))
        }
    }
}

/// The activate key: gives the awaiting follower what [`aimed`] says.
/// Whether it did.
pub(super) fn command(
    host: &mut ScriptHost,
    limits: Limits,
    aim: (Vec3, Vec3),
    scene: &dyn SceneSink,
    collision: &CollisionWorld,
) -> bool {
    let Some(what) = aimed(host, limits, aim, scene, collision) else {
        return false;
    };
    if let Some(rt) = host.runtime_mut() {
        rt.order_favor(match what {
            Aimed::Item(id) => FavorOrder::PickUp(id),
            Aimed::Place(at) => FavorOrder::Go(at.to_array()),
        });
    }
    true
}

/// The favour being carried out.
pub(super) struct Run {
    favor: Favor,
    /// Where it began: a load door ends it.
    space: SpaceKey,
    /// Seconds waited, for the order or for the walk.
    waited: f32,
    /// Where the follower was sent.
    goal: Option<Vec3>,
}

/// How a frame of it ends.
enum End {
    Silent,
    Leaves,
    Cannot,
    Done(FavorOrder),
}

impl<A: AudioOut> Session<A> {
    /// Tab or Escape while a follower awaits an order. Whether one did.
    pub(super) fn cancel_favor(&mut self) -> bool {
        let Some(rt) = self.runtime_mut() else {
            return false;
        };
        let Some(f) = rt.favor().filter(|f| f.order.is_none()) else {
            return false;
        };
        rt.favor_line(f.actor, *b"FEXT");
        rt.set_doing_favor(f.actor, false);
        true
    }

    /// See the module docs.
    pub(super) fn update_favor(&mut self, dt: f32) {
        let favor = self.runtime().and_then(|rt| rt.favor());
        // What ended or changed it (a script, a load) stops the walk.
        if let Some(run) = self.play.favor_run.take_if(|r| Some(r.favor) != favor)
            && run.goal.is_some()
            && let Some(ai) = self.ai.as_mut()
        {
            ai.driver.ai.detour(run.favor.actor, None);
        }
        let Some(favor) = favor else {
            return;
        };
        let space = self.travel.current();
        let mut run = self.play.favor_run.take().unwrap_or(Run {
            favor,
            space,
            waited: 0.0,
            goal: None,
        });
        let Some(end) = self.favor_step(&mut run, dt) else {
            self.play.favor_run = Some(run);
            return;
        };
        let actor = favor.actor;
        if run.goal.is_some()
            && let Some(ai) = self.ai.as_mut()
        {
            ai.driver.ai.detour(actor, None);
        }
        if let End::Done(FavorOrder::PickUp(item)) = end {
            let taken = self.with_items(|items, cx, _| {
                let sent = cx.rt.activate(item, Some(actor));
                // A book would open for the player: it is taken too.
                use sky_runtime::DefaultAction::{PickUp, Read};
                matches!(sent.action, PickUp | Read) && items.fetch(cx, item, actor)
            });
            eprintln!("favor: {:08x} fetched {taken:?}", actor.0);
        }
        let Some(rt) = self.runtime_mut() else {
            return;
        };
        match end {
            End::Done(FavorOrder::Go(_)) => {
                rt.set_actor_value(actor, "waitingforplayer", 1.0);
            }
            End::Leaves => {
                rt.favor_line(actor, *b"FEXT");
            }
            End::Cannot => {
                rt.favor_line(actor, *b"REFU");
            }
            End::Silent | End::Done(FavorOrder::PickUp(_)) => {}
        }
        rt.set_doing_favor(actor, false);
        if let Some(ai) = self.ai.as_mut() {
            ai.driver.ai.evaluate_package(actor);
        }
    }

    fn favor_step(&mut self, run: &mut Run, dt: f32) -> Option<End> {
        let limits = *self
            .favor_limits
            .get_or_insert_with(|| Limits::of(&self.world));
        let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        let talking = self.talk.is_some();
        let fought = self.ai.as_ref().is_some_and(|ai| {
            let me = self.scripts.as_ref().and_then(|s| s.host.runtime());
            me.is_some_and(|rt| !ai.driver.combat.attackers(rt.player()).is_empty())
        });
        let rt = self.scripts.as_mut()?.host.runtime_mut()?;
        let actor = run.favor.actor;
        let Some(at) = rt.position(actor).map(Vec3::from) else {
            return Some(End::Silent);
        };
        if fought
            || rt.is_dead(actor)
            || rt.is_disabled(actor)
            || rt.is_bleeding_out(actor)
            || rt.combat_target(actor).is_some()
            || self.travel.current() != run.space
        {
            return Some(End::Silent);
        }
        if at.distance(feet) > limits.radius {
            return Some(End::Leaves);
        }
        // The time it is talked to does not count.
        if !talking {
            run.waited += dt;
        }
        let late = run.waited > limits.wait;
        let Some(order) = run.favor.order else {
            return late.then_some(End::Leaves);
        };
        let target = match order {
            FavorOrder::Go(p) => Vec3::from(p),
            // A quest's thing no teammate fetches (`SetNoFavorAllowed`).
            FavorOrder::PickUp(item)
                if rt.reference_info(item).is_some_and(|i| i.no_favor_allowed) =>
            {
                return Some(End::Cannot);
            }
            FavorOrder::PickUp(item) => match rt.position(item) {
                Some(p) if !rt.is_disabled(item) && !rt.is_held(item) => Vec3::from(p),
                _ => return Some(End::Cannot),
            },
        };
        let near = |p: Vec3| {
            p.truncate().distance(target.truncate()) < NEAR && (p.z - target.z).abs() < NEAR_UP
        };
        let ai = self.ai.as_mut()?;
        let Some(body) = ai.driver.ai.actor(actor).map(|a| a.feet()) else {
            return Some(End::Cannot);
        };
        if run.goal.is_none() {
            // Where on the navmesh it can stand to do it.
            let spot = ai.driver.nav.locate(target + Vec3::Z * 32.0);
            let Some(goal) = spot.map(|(_, q)| q).filter(|&q| near(q)) else {
                return Some(End::Cannot);
            };
            run.goal = Some(goal);
            run.waited = 0.0;
            ai.driver.ai.detour(actor, Some(goal));
            rt.favor_line(actor, *b"AGRE");
            return None;
        }
        if ai.driver.ai.on_detour(actor) {
            return late.then_some(End::Cannot);
        }
        Some(if near(body) {
            End::Done(order)
        } else {
            End::Cannot
        })
    }
}
