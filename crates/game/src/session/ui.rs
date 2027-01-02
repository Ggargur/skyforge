//! The menus over the frame: starting them, the HUD, the scripts'
//! notifications and message boxes, and the display names.

use sky_runtime::Message;

use crate::help::with_key_names;
use std::time::{Duration, Instant};

use sky_ui::{StealthHud, UiAssets, UiLayer};
use sky_vfs::Vfs;
use std::sync::Arc;

use super::{Session, UiConfig};
use crate::audio::AudioOut;
use crate::combat::Combat;
use crate::keys::apply_key;
use crate::names::Names;
use crate::physics::Mode;
use crate::settings::{CROSSHAIR, HUD_OPACITY};
use crate::sink::UiTarget;
use crate::ui::{hud_sound, hud_state, ui_messages};

/// The files the menus read: `vfs`'s, the base game's to fall back to,
/// and the interface translations for `plugins`.
pub(crate) fn ui_assets(vfs: &Arc<Vfs>, config: &UiConfig, plugins: &[String]) -> Arc<UiAssets> {
    // The base game's menus, for when a mod's are off or fail.
    let vanilla = Vfs::builder()
        .archive(config.data_dir.join("Skyrim - Interface.bsa"))
        .build();
    let assets = match vanilla {
        Ok(v) => UiAssets::from_vfs_with_vanilla(Arc::clone(vfs), Arc::new(v)),
        Err(e) => {
            eprintln!("ui: no base game menus to fall back to ({e})");
            UiAssets::from_vfs(Arc::clone(vfs))
        }
    };
    // The interface translations: the base game's file, then the
    // plugins' and other mods' (theirs win), in the game's language.
    let plugins: Vec<&str> = plugins.iter().map(String::as_str).collect();
    let files = sky_ui::translations::translation_files(
        &config.language,
        &plugins,
        vfs.list("interface/translations/"),
    );
    let translations =
        sky_ui::Translations::load(|f| vfs.read(f).ok().map(|d| d.into_owned()), &files);
    eprintln!(
        "ui: {} interface translations ({}) from {} files",
        translations.len(),
        config.language,
        files.len()
    );
    if !assets.set_translations(translations) {
        eprintln!("ui: interface translations were read already; the menus keep those");
    }
    assets
}

impl<A: AudioOut> Session<A> {
    /// Runs on menus made by the caller (a headless one has no GPU).
    pub fn set_ui(&mut self, ui: UiLayer) {
        self.ui = Some(ui);
    }

    /// The menus, to render and to resize.
    pub fn ui_mut(&mut self) -> Option<&mut sky_ui::UiLayer> {
        self.ui.as_mut()
    }

    /// Reads the plugins' string tables on a worker, and the activation
    /// reach (`fActivatePickLength`).
    pub(super) fn start_names(&mut self) {
        let reach = crate::pick::activate_reach(&self.world);
        eprintln!("activate: reach {reach:.0} units (fActivatePickLength)");
        if let Some(sc) = self.scripts.as_mut() {
            sc.host.set_activate_reach(reach);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (world, vfs) = (Arc::clone(&self.world), Arc::clone(&self.vfs));
        let language = self.ui_config.language.to_ascii_lowercase();
        std::thread::spawn(move || {
            let _ = tx.send(Names::load(&world, &vfs, &language));
        });
        self.pending_names = Some(rx);
    }

    /// The string tables are still being read: until they are in, what
    /// shows a name shows the editor id.
    pub fn names_pending(&self) -> bool {
        self.pending_names.is_some()
    }

    pub(super) fn poll_names(&mut self) {
        let Some(rx) = &self.pending_names else {
            return;
        };
        match rx.try_recv() {
            Ok((names, problems)) => {
                eprintln!("names: string tables of {} plugins", names.plugins());
                for p in problems {
                    eprintln!("names: {p}");
                }
                self.crime_texts = crate::crime::CrimeTexts::read(&names, &self.world);
                self.discovered_text = names
                    .setting_texts(&self.world, &["sDiscoveredText"])
                    .pop()
                    .flatten();
                self.names = Some(names);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => eprintln!("names: the string table thread died"),
        }
        self.pending_names = None;
    }

    /// Whether the menus should be started: they run, and are not up.
    pub fn wants_ui(&self) -> bool {
        self.ui_config.on && self.ui.as_ref().is_none_or(|u| !u.complete())
    }

    /// The files this session's menus read.
    pub(super) fn menu_assets(&self) -> Arc<UiAssets> {
        let plugins: Vec<String> = self
            .world
            .load_order()
            .plugins()
            .iter()
            .map(|p| p.name.clone())
            .collect();
        ui_assets(&self.vfs, &self.ui_config, &plugins)
    }

    /// Starts the menus once the window and the game's files are there
    /// (the first step after the session is made). Does nothing when they
    /// are up or off.
    pub fn start_ui(&mut self, target: UiTarget) {
        if !self.wants_ui() {
            return;
        }
        let UiTarget { gpu, format, size } = target;
        let t = Instant::now();
        let mut ui = self.ui.take().unwrap_or_else(|| {
            let options = self.ui_config.options;
            UiLayer::stepped(self.menu_assets(), Some((gpu, format)), size, options)
        });
        while !ui.load_next() {}
        let (hud, message_box) = ui.origins();
        eprintln!(
            "ui: menus loaded in {:.2?} (HUD {hud:?}, message box {message_box:?})",
            t.elapsed()
        );
        self.ui = Some(ui);
    }

    /// The last line the game itself put on the HUD.
    pub fn last_notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// A line of the game's own on the HUD (logged without menus).
    pub(super) fn notify(&mut self, text: &str) {
        self.notice = Some(text.to_owned());
        self.note(|_| format!("message: {text}"));
        match self.ui.as_mut() {
            Some(ui) => ui.notify(text),
            None => eprintln!("notification: {text}"),
        }
    }

    /// The scripts' notifications and message boxes, to the menus (or the
    /// log without them).
    pub(super) fn update_ui_messages(&mut self) {
        // Kept by the runtime until there are menus to say them.
        if self.ui.as_ref().is_some_and(|u| !u.complete()) {
            return;
        }
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let m = ui_messages(rt.take_messages());
        let names = self.names.as_ref();
        for update in crate::journal::quest_updates(rt, &self.world, names, &m.quests) {
            match self.ui.as_mut() {
                Some(ui) => ui.announce(update),
                None => eprintln!("quest update: {update:?}"),
            }
        }
        for text in m.notifications.iter().chain(&m.message_boxes) {
            self.note(|_| format!("message: {text}"));
        }
        for text in &m.notifications {
            match self.ui.as_mut() {
                Some(ui) => ui.notify(text),
                None => eprintln!("notification: {text}"),
            }
        }
        for text in &m.message_boxes {
            match self.ui.as_mut() {
                Some(ui) => ui.message(text, &[]),
                None => eprintln!("message box: {text}"),
            }
        }
        for name in m.settings {
            let text = self
                .names
                .as_ref()
                .and_then(|n| n.setting_texts(&self.world, &[name]).pop().flatten());
            // Without string tables, the setting's name.
            self.notify(text.as_deref().unwrap_or(name));
        }
        for (name, form) in m.settings_of {
            let names = self.names.as_ref();
            let text = names.and_then(|n| n.setting_texts(&self.world, &[name]).pop().flatten());
            let of = names.and_then(|n| n.full(&self.world, form));
            let (Some(text), Some(of)) = (text, of) else {
                self.notify(name);
                continue;
            };
            // The masters' `sContractedDisease` has no `%s`: the name
            // follows it. TODO(unverified): what the original puts between
            // and after them.
            self.notify(&format!("{} {of}", text.trim_end()));
        }
        for request in m.help {
            self.help_request(request);
        }
        for shown in m.shown {
            if let Message::Shown {
                message,
                args,
                quest,
            } = shown
            {
                let text = self.message_text(message, &args, quest);
                self.notify(&text);
            }
        }
        self.update_questions();
    }

    /// Runs the help messages' clocks and puts the one due on the HUD.
    pub(super) fn update_help(&mut self, dt: f32) {
        // Held, clocks and all, until there is a HUD to show it.
        if self.ui.as_ref().is_some_and(|u| !u.complete()) {
            return;
        }
        let text = self.help.update(dt);
        if text != self.help_shown.as_deref() {
            self.help_shown = text.map(str::to_owned);
            match self.ui.as_mut() {
                Some(ui) => ui.help(self.help_shown.as_deref()),
                None => eprintln!("help message: {:?}", self.help_shown),
            }
        }
    }

    /// The prompt of what the crosshair is on.
    pub fn crosshair_prompt(&self) -> Option<&str> {
        self.prompt.as_deref()
    }

    /// The help message on screen.
    pub fn help_message(&self) -> Option<&str> {
        self.help_shown.as_deref()
    }

    fn help_request(&mut self, request: Message) {
        match request {
            Message::Help {
                message,
                event,
                duration,
                interval,
                times,
            } => {
                let names = self.names.as_ref();
                let text = names.and_then(|n| n.description(&self.world, message));
                let Some(text) = text else {
                    eprintln!("help message: {message:?} has no text");
                    return;
                };
                let text = with_key_names(&text, self.binds.map());
                self.help.show(&event, &text, duration, interval, times);
            }
            Message::ResetHelp(event) => self.help.reset(&event),
            _ => {}
        }
    }

    /// The skills menu's 3D sky: the camera follows the skill faced and,
    /// in a tree, the star chosen; the menu is told where the stars show.
    /// Without the sky's models in the data the movie draws the open tree
    /// flat instead.
    fn update_constellation(&mut self, dt: f32) {
        let have = *self.sky_models.get_or_insert_with(|| {
            crate::constellation::MODELS
                .iter()
                .all(|m| self.vfs.exists(m))
        });
        let Some(ui) = self.ui.as_mut() else {
            self.sky_menu = None;
            return;
        };
        let (w, h) = ui.size();
        let up = ui.stats_open();
        let Some(menu) = ui.stats().filter(|_| up) else {
            self.sky_menu = None;
            self.sky_menu_was_open = false;
            return;
        };
        menu.set_flat_sky(!have);
        if !have {
            self.sky_menu = None;
            return;
        }
        let skill = menu.skill_index();
        if self.sky_menu_was_open {
            self.constellation.face(skill);
        } else {
            self.constellation.open(skill);
        }
        self.sky_menu_was_open = true;
        let trees = self.progression.sky();
        let shown = menu
            .focus_index()
            .zip(menu.selected_index())
            .map(|(focus, selected)| crate::constellation::Shown {
                skill,
                focus,
                selected,
            });
        let chosen = shown.and_then(|v| {
            let tree = trees.get(v.skill)?;
            let star = tree.stars.get(v.focus)?;
            Some(crate::constellation::star_position(
                v.skill,
                tree.columns,
                star.grid,
            ))
        });
        self.constellation.aim(chosen);
        self.constellation.update(dt);
        menu.set_sky_places(self.constellation.places(w as f32 / h.max(1) as f32, trees));
        self.sky_menu = Some(self.constellation.frame(skill, trees, shown));
    }

    /// The sneaking player's eye and word, from what the actors detect;
    /// none standing or dead.
    fn hud_stealth(&mut self) -> Option<StealthHud> {
        if !self.sneaking || self.turn.is_dead() {
            return None;
        }
        if self.stealth_words.is_none()
            && let Some(names) = self.names.as_ref()
        {
            let settings = ["sSneakHidden", "sSneakDetected"];
            let mut texts = names.setting_texts(&self.world, &settings).into_iter();
            let mut next = || Arc::<str>::from(texts.next().flatten().unwrap_or_default());
            self.stealth_words = Some([next(), next()]);
        }
        let combat = self.ai.as_ref().map(|ai| &ai.driver.combat);
        let detected = combat.is_some_and(Combat::eye_detected);
        Some(StealthHud {
            meter: combat.map_or(0.0, Combat::stealth_meter),
            detected,
            // No words until the string tables are read; the eye shows.
            text: (self.stealth_words.as_ref())
                .map_or_else(|| "".into(), |w| Arc::clone(&w[usize::from(detected)])),
        })
    }

    /// The HUD follows the game; the menus run for `dt`.
    pub(super) fn update_ui(&mut self, dt: f32) {
        if self.ui.is_none() {
            return;
        }
        let markers = self.hud_compass();
        let stealth = self.hud_stealth();
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        let runtime = self.scripts.as_ref().and_then(|s| s.host.runtime());
        let mut state = hud_state(runtime, self.camera.yaw, self.prompt.as_deref());
        state.markers = markers;
        state.mode = runtime.and_then(|rt| rt.player_controls().hud_mode);
        state.stealth = stealth;
        // TODO(unverified): that the original shows no crosshair over the
        // body.
        state.filmed = self.killcam.takes_view() || self.killcam.in_pair() || self.turn.is_dead();
        ui.update(Duration::from_secs_f32(dt), &state);
        let sounds = ui.take_hud_sounds();
        if let Some(audio) = self.audio.as_mut() {
            for id in sounds.iter().filter_map(|s| hud_sound(s)) {
                audio.play_ui(id);
            }
        }
        for a in ui.take_answers() {
            if let Some(ticket) = a.request.ticket {
                if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
                    rt.answer_message(ticket, Some(a.button));
                }
                continue;
            }
            eprintln!(
                "message box: {:?} answered {:?}",
                a.request.text,
                a.request.buttons[a.button.min(a.request.buttons.len() - 1)]
            );
            self.play.answers.push(a);
        }
        self.update_console();
        self.update_journal();
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        ui.hud_settings(self.settings.on(CROSSHAIR), self.settings.get(HUD_OPACITY));
        if ui.wants_input() {
            // Movement keys and the buttons held when the menu opened
            // are let go.
            self.let_go();
        } else {
            // Keys the menu did not use, still held as it closed, are
            // the game's again (as held: no one-off action fires).
            let walking = self.rig.mode() == Mode::Walk;
            for code in self.keys.resume(false) {
                let _ = apply_key(&mut self.binds, &mut self.input, code, true, true, walking);
            }
        }
        self.update_constellation(dt);
    }
}
