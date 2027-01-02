//! The scripts in the frame: the game clock, cell work, the VM, what
//! scripts changed in the scene, the activate key and the crosshair's
//! prompt.

use crate::audio::objects::Act;
use crate::travel::SpaceKey;
use sky_runtime::Approach;
use std::time::{Duration, Instant};

use glam::Vec3;

use sky_loadorder::GlobalFormId;
use sky_runtime::DefaultAction;
use sky_world::World;
use sky_world::items::ItemSound;

use super::favor;
use super::furniture::SIT_WAIT;
use super::{ScriptState, Session};
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::boot::spawn_boot;
use crate::physics::{Mode, PhysicsSink};
use crate::pick::CollisionRays;
use crate::scripts::FrameInput;
use crate::sink::SceneSink;

/// How much farther than what the crosshair is on a stuck arrow may be
/// and still be the one taken: it stands in what it hit.
const ARROW_SLACK: f32 = 16.0;

/// The crosshair prompt is picked again at least this often while the
/// view stands still.
const PROMPT_REFRESH: Duration = Duration::from_millis(250);

impl ScriptState {
    pub(super) fn start(
        &mut self,
        world: std::sync::Arc<sky_world::World<'static>>,
        vfs: std::sync::Arc<sky_vfs::Vfs>,
    ) {
        self.boot = Some(spawn_boot(world, vfs, self.log.clone()));
    }

    /// A save was loaded before the new game was up: the startup under way
    /// is dropped, so it never replaces the loaded game.
    pub(super) fn drop_boot(&mut self) {
        self.boot = None;
    }

    /// Takes the started runtime from the worker, if it is ready.
    pub(super) fn poll_boot(&mut self) {
        let Some(rx) = &self.boot else { return };
        match rx.try_recv() {
            Ok(Ok(b)) => {
                eprintln!(
                    "scripts: new game started in {:.2?} ({:.2?} after launch): {:?}",
                    b.elapsed,
                    self.started.elapsed(),
                    b.report
                );
                self.host.set_runtime(b.runtime);
            }
            Ok(Err(e)) => eprintln!("scripts disabled: {e}"),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => eprintln!("scripts disabled: the startup thread died"),
        }
        self.boot = None;
    }
}

/// The setting with what the HUD says of an actor a scene keeps to itself.
const BUSY: &str = "sSceneBlockingActorActivation";
/// The line for a workbench another is at.
const IN_USE: &str = "sObjectInUse";

fn base_is_bench(world: &World<'_>, base: Option<GlobalFormId>) -> bool {
    base.and_then(|b| crate::crafting::bench_of(world, b))
        .is_some()
}

/// What the default processing of an activation did, for the log.
pub(super) fn describe(action: &DefaultAction) -> String {
    match action {
        DefaultAction::None => "nothing".into(),
        DefaultAction::Blocked => "blocked by script".into(),
        DefaultAction::Locked { level } => {
            format!("locked ({})", crate::names::lock_level_name(*level))
        }
        DefaultAction::Opened => "opened".into(),
        DefaultAction::Closed => "closed".into(),
        DefaultAction::Teleport(t) => format!("load door to {:?}", t.destination),
        DefaultAction::Container => "container".into(),
        DefaultAction::Talk => "talk".into(),
        DefaultAction::Busy => "busy in a scene".into(),
        DefaultAction::PickUp => "pick up".into(),
        DefaultAction::Read => "read".into(),
        DefaultAction::UseFurniture => "furniture (not used yet)".into(),
        DefaultAction::Harvest => "harvest".into(),
    }
}

impl<A: AudioOut> Session<A> {
    /// One frame of scripts, within its budget: game clock, cell work, the
    /// VM, what scripts changed in the scene, and the activate key.
    /// `paused` (a menu that pauses is up) holds the game clock, the waits
    /// and updates that do not count in menus, and the doors; the scripts
    /// themselves run on, so the events a menu raises are handled.
    pub(super) fn update_scripts(&mut self, dt: f32, paused: bool, scene: &mut dyn SceneSink) {
        // The ray through the crosshair ([`crate::view::crosshair_origin`]).
        let origin = crate::view::crosshair_origin(
            self.view_camera().position,
            self.drawn_eye(),
            self.camera.forward(),
        );
        let stopped = self.world_paused_under_console();
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        sc.poll_boot();
        let cell = match self.travel.current() {
            SpaceKey::Interior(cell) => Some(cell),
            SpaceKey::Exterior(ws) => {
                let grid = |v: f32| (v / crate::stream::CELL_SIZE).floor() as i32;
                let p = self.camera.position;
                self.world.exterior_id(ws, grid(p.x), grid(p.y))
            }
        };
        // On a trip this is still the place left, which a load's runtime
        // was never in: told, it would be a change of location.
        if !self.travel.is_waiting()
            && let Some(rt) = sc.host.runtime_mut()
        {
            rt.set_player_cell(cell);
        }
        let clock = match &self.sky {
            Some(sky) => sky.clock,
            None => {
                if !paused {
                    self.clock.advance(dt);
                }
                self.clock
            }
        };
        let input = FrameInput {
            dt: Duration::from_secs_f32(dt),
            clock,
            // His feet, as every actor's position is: the camera is his
            // eye (the free camera's too, as saves take it).
            player: self.camera.position - Vec3::Z * EYE_HEIGHT,
            yaw: self.camera.yaw,
        };
        // What the actors' graphs raised at their benches last frame.
        if let Some(ai) = self.ai.as_mut() {
            for call in ai.driver.bench.take() {
                sc.host.bench_call(&call);
            }
        }
        let reshowing = sc.host.reshow_pending() > 0;
        let t = Instant::now();
        sc.host.set_menu_mode(paused);
        sc.host.frame(
            &mut PhysicsSink {
                scene: &mut *scene,
                world: Some(&mut self.rig.world),
            },
            &input,
        );
        // A script's `Activate` of furniture: seated in the same frame.
        if let (Some(ai), Some(rt)) = (self.ai.as_mut(), sc.host.runtime_mut()) {
            ai.driver.seat_activators(rt);
        }
        // A script's `GameHour.SetValue` (the opening's morning).
        if let Some(hour) = sc.host.take_hour_set() {
            self.clock.hour = hour;
            if let Some(sky) = self.sky.as_mut() {
                sky.clock.hour = hour;
            }
        }
        if reshowing {
            let (frames, longest) = self.saves.reshow.get_or_insert_default();
            *frames += 1;
            *longest = (*longest).max(t.elapsed());
            if sc.host.reshow_pending() == 0
                && let Some((frames, longest)) = self.saves.reshow.take()
            {
                eprintln!(
                    "load: references shown again over {frames} frames, longest script frame {longest:.2?}"
                );
            }
        }
        let timeouts = sc.host.stats().held_timeouts;
        if timeouts > self.held_timeouts {
            eprintln!(
                "warning: {} actors held for the AI past the timeout were shown unplaced",
                timeouts - self.held_timeouts
            );
            self.held_timeouts = timeouts;
        }
        // Simulated clutter and triggers report to the scene and scripts.
        let poses = self.rig.sync(scene);
        sc.host.bodies_moved(&poses);
        let nav = self.ai.as_ref().map(|a| &a.driver.nav);
        for id in self.rig.take_rested() {
            if let Some(rt) = sc.host.runtime_mut() {
                crate::live::corpse_lies(rt, &self.rig.world, nav, id);
            }
        }
        let events = self.rig.take_trigger_events();
        sc.host.trigger_events(&events);
        sc.host.tick_triggers(if paused { 0.0 } else { dt });
        if let Some(points) = sc.host.take_lights() {
            self.lighting.points = points;
        }
        let collision: &dyn CollisionRays = &self.rig.world;
        let waiting = self.travel.is_waiting();
        let mut talk_to = None;
        let may_activate = sc
            .host
            .runtime()
            .is_none_or(|rt| rt.player_controls().activate);
        // The dead have no crosshair to activate with, nor has one in a
        // killmove.
        let may_activate = may_activate && !self.turn.is_dead() && !self.killcam.in_pair();
        if !may_activate {
            self.play.activate = None;
            self.prompt = None;
            self.prompt_view = None;
        }
        // A follower awaiting an order takes it from the crosshair.
        let aim = (origin, self.camera.forward());
        let limits = *self
            .favor_limits
            .get_or_insert_with(|| favor::Limits::of(&self.world));
        // The console's `activate` goes on as the key's does.
        // Dropped when he has died, a menu has stopped the world or a trip
        // has begun since the line was answered; the console it was typed
        // in is not that menu.
        let dead =
            self.turn.is_dead() || sc.host.runtime().is_some_and(|rt| rt.is_dead(rt.player()));
        let free_to = !stopped && !waiting && !dead && self.play.teleport.is_none();
        let mut activation = self.play.console_activation.take().filter(|_| free_to);
        // A stuck arrow under the crosshair, nearer than anything else it
        // is on, give or take what the arrow stands in.
        let forward = self.camera.forward();
        let arrow = self.ai.as_ref().and_then(|ai| {
            let reach = sc.host.activate_reach();
            let (id, ammo, at) = ai.driver.combat.arrow_under(origin, forward, reach)?;
            let other = sc.host.pick_with(origin, forward, scene, collision);
            other
                .is_none_or(|(_, d)| at <= d + ARROW_SLACK)
                .then_some((id, ammo))
        });
        // Not a trap's dart or bolt, which no inventory shows.
        let arrow = arrow.filter(|&(_, ammo)| {
            let info = self.world.item_info(ammo);
            info.is_some_and(|i| i.playable)
                && !(sc.host.runtime_mut()).is_some_and(|rt| rt.is_bound_arrow(ammo))
        });
        let mut arrow_taken = false;
        if activation.is_none()
            && let Some(pressed) = self.play.activate.take()
            && !paused
            && !waiting
            && !self.turn.is_dead()
            // Thrown down or paralysed, he opens, takes, sits at and
            // talks to nothing (UESP "Skyrim:Combat": thrown off a horse
            // he can do nothing until he has his footing again; CK wiki
            // "Magic Effect": paralysis prevents movement).
            && !sc.host.runtime().is_some_and(|rt| {
                let me = rt.player();
                rt.is_ragdolled(me) || rt.magic_flags(me).paralyzed
            })
            && !favor::command(&mut sc.host, limits, aim, scene, &self.rig.world)
        {
            if let Some((id, ammo)) = arrow
                && let Some(ai) = self.ai.as_mut()
                && let Some(rt) = sc.host.runtime_mut()
                && rt.add_item(rt.player(), ammo, 1) > 0
            {
                ai.driver.combat.take_arrow(id);
                arrow_taken = true;
                // The prompt is picked again at once.
                self.prompt_view = None;
                if let Some(audio) = self.audio.as_mut()
                    && let Some(sound) = self.world.item_sound(ammo, ItemSound::PickUp)
                {
                    audio.play_ui(sound);
                }
            }
            if arrow.is_none() {
                let picked = sc.host.activate_with(origin, forward, scene, collision);
                activation = picked.map(|a| (a, pressed));
                if activation.is_none() {
                    eprintln!("activate: nothing in reach");
                }
            }
        }
        if let Some((a, pressed)) = activation {
            eprintln!(
                "activate {:08x}: {:.0} units away, {} OnActivate handlers: {}",
                a.target.local_id(),
                a.distance,
                a.handlers,
                describe(&a.action)
            );
            if let Some(r) = self.recording.as_mut() {
                r.note(format!(
                    "activate {:08x}: {}",
                    a.target.local_id(),
                    describe(&a.action)
                ));
            }
            // A body is searched like a container; a living actor
            // the player sneaks up on is pickpocketed.
            let rt = sc.host.runtime();
            let body = rt.is_some_and(|rt| rt.is_dead(a.target));
            // A living actor: the same choice as the prompt's.
            let approach = rt.and_then(|rt| rt.approach(a.target));
            match a.action {
                DefaultAction::Busy => {
                    let text = (self.names.as_ref())
                        .and_then(|n| n.setting_texts(&self.world, &[BUSY]).pop()?)
                        .unwrap_or_else(|| "This actor is busy".to_owned());
                    eprintln!("activate: {text}");
                    if let Some(ui) = self.ui.as_mut() {
                        ui.notify(&text);
                    }
                }
                // Nothing by default: a perk's choices are asked first.
                _ if body && a.action != DefaultAction::None => {
                    self.play.item_activation = Some((a.target, a.action));
                }
                DefaultAction::Teleport(t) => {
                    // A load door does not swing: its open sound, as for
                    // one walked into.
                    let base = sc.host.base_of(a.target);
                    if let (Some(audio), Some(base)) = (self.audio.as_mut(), base) {
                        audio.play_object(base, Act::Open, None);
                    }
                    self.play.teleport = Some((t, pressed));
                }
                DefaultAction::Talk => match approach {
                    Some(Approach::Pickpocket) => {
                        self.play.pickpocket_request = Some(a.target);
                    }
                    Some(Approach::Talk) => talk_to = Some(a.target),
                    None => {}
                },
                DefaultAction::PickUp
                | DefaultAction::Harvest
                | DefaultAction::Read
                | DefaultAction::Container => {
                    self.play.item_activation = Some((a.target, a.action));
                }
                DefaultAction::Locked { .. } => self.play.lock_activation = Some(a.target),
                // A forge, grindstone or table another is at opens no
                // menu, with the game's own line for it.
                DefaultAction::UseFurniture
                    if base_is_bench(&self.world, sc.host.base_of(a.target))
                        && self.ai.as_ref().is_some_and(|ai| {
                            let me = crate::player_body::PLAYER_REF;
                            (ai.driver.users_of(a.target, me))
                                .any(|who| !sc.host.runtime().is_some_and(|rt| rt.is_dead(who)))
                        }) =>
                {
                    let text = (self.names.as_ref())
                        .and_then(|n| n.setting_texts(&self.world, &[IN_USE]).pop()?)
                        .unwrap_or_else(|| "This object is already in use by someone else.".into());
                    eprintln!("activate: {text}");
                    if let Some(ui) = self.ui.as_mut() {
                        ui.notify(&text);
                    }
                }
                // A workbench: its crafting menu (its type and
                // keywords pick the recipes).
                DefaultAction::UseFurniture => {
                    self.play.bench_activation = Some(a.target);
                    // A lever or chain he does not animate on: its
                    // scripts have run, and he stays as he is.
                    let rt = sc.host.runtime_mut();
                    if !rt.is_some_and(|rt| rt.player_stays_off(a.target)) {
                        self.furniture.sit_request = Some((a.target, SIT_WAIT));
                    }
                    self.play.bed_activation = Some(a.target);
                }
                _ => {}
            }
        }
        // A load door the player walked into: activated, whether or not he
        // may activate by hand.
        let on_foot = self.rig.mode() == Mode::Walk
            && self.ride_heading.is_none()
            && self.furniture.seated.is_none();
        if !on_foot {
            self.auto_doors.forget();
        } else if !paused
            && !waiting
            && !self.turn.is_dead()
            && self.play.teleport.is_none()
            && let feet = self.rig.player().feet()
            && let Some(door) = self
                .auto_doors
                .step(&self.world, feet, sc.host.shown_doors())
        {
            let base = sc.host.base_of(door);
            let action = sc.host.walk_into(door);
            if let Some(action) = &action {
                eprintln!("walked into {:08x}: {}", door.local_id(), describe(action));
            }
            match action {
                Some(DefaultAction::Teleport(t)) => {
                    if let (Some(audio), Some(base)) = (self.audio.as_mut(), base) {
                        audio.play_object(base, Act::Open, None);
                    }
                    self.play.teleport = Some((t, Instant::now()));
                }
                Some(DefaultAction::Locked { .. }) => self.play.lock_activation = Some(door),
                _ => {}
            }
        }
        // A script had the player activate someone, or a talking activator.
        if let Some(t) = sc.host.take_player_talk() {
            let rt = sc.host.runtime();
            if rt.and_then(|rt| rt.approach(t)) == Some(Approach::Talk) {
                talk_to = talk_to.or(Some(t));
            }
        }
        // A script activated a load door for the player.
        // (One still to be gone through keeps the rest queued.)
        if self.play.teleport.is_none()
            && let Some(t) = sc.host.take_player_teleport()
        {
            self.play.teleport = Some((t, Instant::now()));
        }
        self.play.talk_request = self.play.talk_request.or(talk_to);
        // The crosshair's prompt: picked again only when the view changed
        // (or every PROMPT_REFRESH, for state such as a lock changing).
        let view = (origin, self.camera.yaw, self.camera.pitch);
        let stale = self.prompt_view.is_none_or(|(p, y, pi, at)| {
            p.distance_squared(view.0) > 1.0
                || (y - view.1).abs() > 1e-3
                || (pi - view.2).abs() > 1e-3
                || at.elapsed() >= PROMPT_REFRESH
        });
        if may_activate
            && stale
            && let Some(names) = &self.names
        {
            self.prompt_view = Some((view.0, view.1, view.2, Instant::now()));
            let started = Instant::now();
            let order = favor::aimed(&sc.host, limits, aim, scene, &self.rig.world);
            let target = match order {
                Some(favor::Aimed::Place(_)) => None,
                Some(favor::Aimed::Item(id)) => sc.host.prompt_of(id, &self.world, names),
                None => sc.host.prompt_with(
                    origin,
                    self.camera.forward(),
                    scene,
                    collision,
                    &self.world,
                    names,
                ),
            };
            crate::frame_parts::note("crosshair prompt", started.elapsed(), 0);
            let target_id = target.as_ref().map(|p| p.target);
            let prompt = match order {
                Some(favor::Aimed::Place(_)) => Some(names.wait_here_text(&self.world).to_owned()),
                _ => target.map(|p| p.text),
            };
            let prompt = match arrow.filter(|_| !arrow_taken) {
                Some((_, ammo)) => names.activate_text(&self.world, ammo, None, false, None),
                None => prompt,
            };
            // An actor the crosshair lands on has what its conversation
            // reads built now (its dialogue, its face's morph files), not
            // in the frame it is activated.
            if target_id != self.play.prepared_talk {
                self.play.prepared_talk = target_id;
                if let Some(id) = target_id
                    && let Some(rt) = sc.host.runtime_mut()
                {
                    rt.dialogue_prepare(id);
                    scene.warm_actor_face(&crate::adapt::actor_key(id));
                }
            }
            if prompt != self.prompt {
                if let Some(p) = &prompt {
                    eprintln!("crosshair: {p}");
                }
                self.prompt = prompt;
            }
        }
    }
}
