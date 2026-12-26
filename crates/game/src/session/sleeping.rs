//! Sleeping and waiting ([`crate::sleep_wait`] has the rules), and the one
//! function that lets game time pass at once ([`Session::pass_time`],
//! also a sentence served and fast travel).
//!
//! Time passes hour by hour. Each hour moves the game clock (the sky's
//! too) and tells the runtime at once, so `GameHour`, `GameDaysPassed`,
//! cell resets and vendor restocking follow; effects, voice recovery and
//! regeneration run for the hour's seconds at the `TimeScale`; the
//! weather counts toward its next change. Game-time update registrations
//! wait for the end (`sky_runtime`'s `time_skip`), and then the actors
//! the AI knows are put where their packages have them at the new hour
//! ([`crate::live::LiveAi::skip_time`]), without walking there.
//!
//! The menu (`sleepwaitmenu.swf`) stops the world while it is up. A save
//! made then holds the clock as far as it went; the menu is not saved, so
//! a load finds it closed (a sleep cut short that way sends no
//! `OnSleepStop`; in the game the keys that save do nothing under the
//! menu).

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_ui::SleepWaitEvent;

use super::Session;
use crate::audio::AudioOut;
use crate::physics::Mode;
use crate::sleep_wait::{Dangers, ENEMY_RADIUS, HOUR_SECONDS, Refusal};

/// The `TimeScale` taken when the game's is zero.
const DEFAULT_TIME_SCALE: f64 = 20.0;

/// The most hours one call of [`Session::pass_time`] passes (ten years).
const MAX_PASS_HOURS: f64 = 24.0 * 365.0 * 10.0;

/// The menu up: asking how long, or the hours passing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rest {
    sleeping: bool,
    passing: Option<Passing>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Passing {
    /// Hours still to pass.
    left: u32,
    /// Seconds since the last one.
    since: f32,
}

impl<A: AudioOut> Session<A> {
    /// Lets `hours` of game time pass at once, hour by hour (see the
    /// module docs). No sleep or wait rule applies.
    pub fn pass_time(&mut self, hours: f64) {
        if !hours.is_finite() || hours <= 0.0 {
            return;
        }
        let mut left = hours.min(MAX_PASS_HOURS);
        self.begin_time_skip();
        while left > 0.0 {
            let step = left.min(1.0);
            self.pass_hour(step);
            left -= step;
        }
        self.end_time_skip();
    }

    fn runtime_in_play(&mut self) -> Option<&mut Runtime> {
        self.scripts.as_mut().and_then(|s| s.host.runtime_mut())
    }

    fn begin_time_skip(&mut self) {
        if let Some(rt) = self.runtime_in_play() {
            rt.hold_game_updates(true);
        }
    }

    fn pass_hour(&mut self, hours: f64) {
        let mut clock = self.sky.as_ref().map_or(self.clock, |s| s.clock);
        // What the last frames ran is told first, so only this hour is new.
        if let Some(sc) = self.scripts.as_mut() {
            sc.host.sync_clock(&clock);
        }
        clock.game_seconds += hours * 3600.0;
        clock.hour = sky_world::sky::wrap_hour(clock.hour + (hours % 24.0) as f32);
        self.clock = clock;
        if let Some(sky) = self.sky.as_mut() {
            sky.clock = clock;
        }
        let scale = Some(f64::from(clock.time_scale))
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(DEFAULT_TIME_SCALE);
        if let Some(sc) = self.scripts.as_mut() {
            sc.host.sync_clock(&clock);
            if let Some(rt) = sc.host.runtime_mut() {
                let seconds = (hours * 3600.0 / scale) as f32;
                rt.pass_effects(seconds);
                if let Some(ai) = self.ai.as_mut() {
                    ai.pass_summons(&mut sc.host, seconds);
                }
            }
        }
        self.pass_weather(hours as f32);
    }

    /// The game days passed, as the runtime has them.
    pub fn game_days(&self) -> f64 {
        self.scripts
            .as_ref()
            .and_then(|s| s.host.game_days())
            .unwrap_or_else(|| {
                (f64::from(self.clock.hour) + self.clock.game_seconds / 3600.0) / 24.0
            })
    }

    fn end_time_skip(&mut self) {
        let days = self.game_days();
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        if let Some(rt) = sc.host.runtime_mut() {
            rt.hold_game_updates(false);
        }
        if let Some(ai) = self.ai.as_mut() {
            let moved = ai.skip_time(
                &self.world,
                Some(&mut sc.host),
                &sky_ai::GameTime::from_days_since_start(days),
            );
            if moved > 0 {
                eprintln!("time passed: {moved} actors are at their new places");
            }
        }
    }

    /// What refuses sleeping and waiting right now.
    pub(super) fn dangers(&mut self) -> Dangers {
        let in_air = self.rig.mode() == Mode::Walk
            && !self.furniture.busy()
            && !self.rig.player().grounded();
        let feet = self.camera.position - glam::Vec3::Z * crate::adapt::EYE_HEIGHT;
        let alarm = self.turn.law.arresting().is_some();
        let ai = self.ai.as_ref();
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return Dangers {
                in_air,
                alarm,
                ..Dangers::default()
            };
        };
        let me = rt.player();
        Dangers {
            in_air,
            taking_damage: rt.taking_health_damage(me),
            enemies_near: ai.is_some_and(|a| a.threatened(rt, feet, ENEMY_RADIUS)),
            alarm,
            trespassing: rt.is_trespassing(me),
        }
    }

    /// Says why the player may not sleep or wait.
    fn refuse(&mut self, refusal: Refusal, sleeping: bool) -> String {
        let text = refusal.text(sleeping, &self.world, self.names.as_ref());
        eprintln!("rest refused: {text}");
        match self.ui.as_mut() {
            Some(ui) => ui.notify(&text),
            None => eprintln!("notification: {text}"),
        }
        text
    }

    /// Sleeps (in a bed) or waits `hours` at once, without the menu, with
    /// the same rules: the refusal's message when the game refuses.
    pub fn rest(&mut self, sleeping: bool, hours: u32) -> Result<(), String> {
        if let Some(r) = self.dangers().refusal() {
            return Err(self.refuse(r, sleeping));
        }
        let hours = hours.clamp(1, sky_ui::sleep_wait_menu::MAX_HOURS);
        self.begin_rest(sleeping, hours);
        let interrupted = (0..hours).any(|_| self.rest_hour(sleeping));
        self.finish_rest(sleeping, interrupted);
        Ok(())
    }

    fn begin_rest(&mut self, sleeping: bool, hours: u32) {
        let now = self.game_days();
        self.begin_time_skip();
        if sleeping && let Some(rt) = self.runtime_in_play() {
            let end = now + f64::from(hours) / 24.0;
            rt.send_sleep_start(now as f32, end as f32);
        }
    }

    /// One hour of rest; whether it was broken off by an enemy or harm.
    fn rest_hour(&mut self, sleeping: bool) -> bool {
        // Damage taken, not the current value: a fortify effect that
        // ends lowers both it and the maximum.
        let damage = |s: &mut Self| {
            s.runtime_in_play().and_then(|rt| {
                let me = rt.player();
                Some(rt.actor_value_max(me, "Health")? - rt.actor_value(me, "Health")?)
            })
        };
        let before = damage(self);
        // Killed between two hours (a script): no more pass.
        let down = self.runtime_in_play().is_some_and(|rt| {
            let me = rt.player();
            rt.actor_value(me, "Health").is_some_and(|h| h <= 0.0)
        });
        self.pass_hour(1.0);
        if let Some(rt) = self.runtime_in_play() {
            let stat = if sleeping {
                "Hours Slept"
            } else {
                "Hours Waiting"
            };
            rt.increment_stat(stat, 1);
        }
        // The margin is for the rounding of the difference.
        let hurt = before.zip(damage(self)).is_some_and(|(a, b)| b > a + 0.01);
        let dangers = self.dangers();
        let woken = down || hurt || dangers.taking_damage || dangers.enemies_near;
        if woken {
            let why = if dangers.enemies_near {
                Refusal::EnemiesNear
            } else {
                Refusal::TakingDamage
            };
            self.refuse(why, sleeping);
        }
        woken
    }

    fn finish_rest(&mut self, sleeping: bool, interrupted: bool) {
        self.end_time_skip();
        if sleeping && let Some(rt) = self.runtime_in_play() {
            rt.send_sleep_stop(interrupted);
        }
    }

    /// Asks how long to sleep or wait, unless the game refuses.
    pub(super) fn ask_rest(&mut self, sleeping: bool) {
        if self.rest.is_some() || self.turn.is_dead() {
            return;
        }
        // TODO(unverified): that character generation's lock on waiting
        // holds beds too.
        let c = self.player_controls();
        if !c.waiting {
            eprintln!("rest: waiting is turned off for now");
            // As for any control: said only where the script asks for it.
            if c.say_disabled {
                self.say_disabled();
            }
            return;
        }
        if let Some(r) = self.dangers().refusal() {
            self.refuse(r, sleeping);
            return;
        }
        let time = self.rest_time_text();
        let Some(menu) = self.ui.as_mut().and_then(|u| u.sleep_wait()) else {
            eprintln!("rest: no sleep and wait menu");
            return;
        };
        menu.open(sleeping, &time);
        self.rest = Some(Rest {
            sleeping,
            passing: None,
        });
        self.let_go();
        eprintln!("rest: asking how long to {}", verb(sleeping));
    }

    fn rest_time_text(&mut self) -> String {
        let date = *self
            .rest_date
            .get_or_insert_with(|| crate::calendar::StartDate::from_world(&self.world));
        crate::sleep_wait::time_text(date, self.game_days(), self.clock.hour)
    }

    /// The menu's frame: what the player chose, and the hours passing (one
    /// a frame at most).
    pub(super) fn update_sleep_wait(&mut self, dt: f32) {
        if std::mem::take(&mut self.play.wait_request)
            && !self.ui.as_ref().is_some_and(sky_ui::UiLayer::wants_input)
        {
            self.ask_rest(false);
        }
        let Some(mut rest) = self.rest else {
            return;
        };
        let events = self
            .ui
            .as_mut()
            .map(sky_ui::UiLayer::take_sleep_wait_events)
            .unwrap_or_default();
        for event in events {
            match (event, rest.passing) {
                (SleepWaitEvent::Start(hours), None) => {
                    eprintln!("rest: {} {hours} hours", verb(rest.sleeping));
                    self.begin_rest(rest.sleeping, hours);
                    rest.passing = Some(Passing {
                        left: hours,
                        since: 0.0,
                    });
                }
                (SleepWaitEvent::Cancel, passing) => {
                    // Cut short counts as interrupted.
                    // TODO(unverified): what the game sends then.
                    if passing.is_some() {
                        self.finish_rest(rest.sleeping, true);
                    }
                    self.close_rest_menu();
                    return;
                }
                (SleepWaitEvent::Start(_), Some(_)) => {}
            }
        }
        if let Some(mut p) = rest.passing {
            p.since += dt;
            if p.since >= HOUR_SECONDS {
                p.since = 0.0;
                let interrupted = self.rest_hour(rest.sleeping);
                p.left -= 1;
                let time = self.rest_time_text();
                if let Some(menu) = self.ui.as_mut().and_then(|u| u.sleep_wait()) {
                    menu.set_time(&time);
                    menu.set_hours(p.left);
                }
                if interrupted || p.left == 0 {
                    self.finish_rest(rest.sleeping, interrupted);
                    self.close_rest_menu();
                    return;
                }
            }
            rest.passing = Some(p);
        }
        self.rest = Some(rest);
    }

    /// Whether the menu is up (asking, or the hours passing).
    pub fn resting(&self) -> bool {
        self.rest.is_some()
    }

    /// Takes the menu down.
    pub(super) fn close_rest_menu(&mut self) {
        self.rest = None;
        if let Some(menu) = self.ui.as_mut().and_then(|u| u.sleep_wait()) {
            menu.close();
        }
    }

    /// A save is loading: what the menu was doing belongs to the game left
    /// behind.
    pub(super) fn forget_rest(&mut self) {
        self.close_rest_menu();
        self.play.wait_request = false;
        self.play.bed_activation = None;
        if let Some(rt) = self.runtime_in_play() {
            rt.hold_game_updates(false);
        }
    }

    /// Activates the bed or bedroll `bed` once its cell's furniture is
    /// read, as the activate key does: the sleep menu (a scripted run's
    /// call; [`Session::sit`] lies on a bed without asking).
    pub fn sleep_in(&mut self, bed: GlobalFormId) {
        self.sit(bed);
        self.play.bed_activation = Some(bed);
    }
}

fn verb(sleeping: bool) -> &'static str {
    if sleeping { "sleep" } else { "wait" }
}
