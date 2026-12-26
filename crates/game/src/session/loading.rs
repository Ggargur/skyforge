//! The loading screen over a session's long waits ([`crate::loading`]):
//! the menus still loading, a new game starting, a save being loaded, a
//! destination not resident yet, also one far off in the same worldspace
//! (fast travel), where the camera is moved at once and the ground follows:
//! the picture is black until it is there. Under it the world stands still, the input
//! does nothing and the sounds of the place left stop. A script's black
//! ([`super::controls`]) goes on under it and after it.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use sky_runtime::load_screens::{LoadScreen, load_screens};
use sky_ui::UiLayer;

use crate::audio::AudioOut;
use crate::loading::Gate;
use crate::session::Session;
use crate::sink::{SceneSink, UiTarget};

/// The ground of an arrival is waited for this long at most, as a trip is
/// ([`crate::travel::TravelConfig::give_up`]).
const SETTLE_CAP: f32 = 10.0;

#[derive(Default)]
pub(super) struct Loading {
    /// Seconds waited for the ground around an arrival.
    pub(super) settling: Option<f32>,
    gate: Gate,
    pub(super) up: bool,
    /// The records, read on a worker at the session's start.
    reading: Option<Receiver<Vec<LoadScreen>>>,
    screens: Vec<LoadScreen>,
    /// The tip of the screen up, once one is picked.
    tip: Option<String>,
}

impl<A: AudioOut> Session<A> {
    pub(super) fn start_load_screens(&mut self) {
        let (tx, rx) = channel();
        let world = Arc::clone(&self.world);
        std::thread::spawn(move || {
            let _ = tx.send(load_screens(&world));
        });
        self.loading.reading = Some(rx);
    }

    /// Whether the loading screen is up.
    pub fn loading_screen_up(&self) -> bool {
        self.loading.up
    }

    /// The tip the loading screen shows.
    pub fn loading_tip(&self) -> Option<&str> {
        self.loading.tip.as_deref()
    }

    /// One frame of the menus' start: the loading screen first, then one
    /// menu a frame, so that the picture goes on.
    pub fn step_ui(&mut self, target: UiTarget) {
        if !self.wants_ui() {
            return;
        }
        match self.ui.as_mut() {
            Some(ui) => {
                ui.load_next();
                if ui.complete() {
                    eprintln!(
                        "ui: all menus loaded ({:.2?} after launch)",
                        self.started.elapsed()
                    );
                }
            }
            None => {
                let UiTarget { gpu, format, size } = target;
                let assets = self.menu_assets();
                let options = self.ui_config.options;
                self.ui = Some(UiLayer::stepped(assets, Some((gpu, format)), size, options));
            }
        }
    }

    /// Whether the player waits for the world.
    fn waiting_for_world(&self) -> bool {
        self.play.opening_wanted
            || self.covered
            || self.saves.load_next.is_some()
            || self.saves.loading.is_some()
            || self.travel.is_waiting()
            || self.loading.settling.is_some()
            || self.ui.as_ref().is_some_and(|u| !u.complete())
    }

    /// The player was put at `at`: whether the ground there is yet to come.
    pub(super) fn await_ground(&mut self, at: glam::Vec3) {
        let ready = self.travel.exterior().is_none_or(|e| e.ready_around(at, 1));
        self.loading.settling = (!ready).then_some(0.0);
    }

    fn settle(&mut self, dt: f32, scene: &dyn SceneSink) {
        let Some(waited) = self.loading.settling else {
            return;
        };
        let at = self.camera.position;
        let ready = self
            .travel
            .exterior()
            .is_none_or(|e| e.ready_around(at, 1) && scene.load_stats().drawn_pending == 0);
        let waited = waited + dt;
        self.loading.settling = (!ready && waited < SETTLE_CAP).then_some(waited);
        if self.loading.settling.is_none() {
            eprintln!("arrival: the ground there after {waited:.2} s of frames");
        }
    }

    /// At the end of a frame of `dt` seconds: the screen comes, is filled
    /// or goes.
    pub(super) fn update_loading(&mut self, dt: f32, scene: &dyn SceneSink) {
        self.settle(dt, scene);
        if let Some(rx) = &self.loading.reading
            && let Ok(screens) = rx.try_recv()
        {
            self.loading.screens = screens;
            self.loading.reading = None;
        }
        let busy = self.waiting_for_world();
        let up = self.loading.gate.step(busy, dt);
        if up && !self.loading.up {
            self.let_go();
            // Its release would go unread under the screen.
            self.map.turning = false;
            if let Some(a) = self.audio.as_mut() {
                a.leave();
            }
        } else if !up {
            self.loading.tip = None;
        }
        self.loading.up = up;
        if let Some(l) = self.ui.as_mut().and_then(UiLayer::loading) {
            if up {
                l.open();
            } else {
                l.close();
            }
        }
        if up && self.loading.tip.is_none() {
            self.fill_loading_screen();
        }
    }

    /// A tip whose conditions hold and the player's level, once the
    /// scripts and the names are there.
    fn fill_loading_screen(&mut self) {
        let Some(rt) = self.scripts.as_ref().and_then(|s| s.host.runtime()) else {
            return;
        };
        let Some(names) = &self.names else {
            return;
        };
        if self.loading.screens.is_empty() {
            return;
        }
        let tip = rt
            .pick_load_screen(&self.loading.screens)
            .and_then(|id| names.loading_tip(&self.world, id))
            .unwrap_or_default();
        let level = (rt.player_level(), rt.level_meter());
        if let Some(l) = self.ui.as_mut().and_then(UiLayer::loading) {
            l.set(&tip, Some(level));
        }
        self.loading.tip = Some(tip);
    }
}
