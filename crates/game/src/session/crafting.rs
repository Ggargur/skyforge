//! The crafting menu ([`crate::crafting_menu`]) and the lockpicking game
//! ([`crate::lockpicking`]) in the frame.

use std::time::Instant;

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_runtime::{DefaultAction, Runtime};

use super::Session;
use super::scripting::describe;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::sink::SceneSink;

impl<A: AudioOut> Session<A> {
    /// The crafting menu ([`crate::crafting_menu`]): opens it on a
    /// workbench the player used, and makes, improves, mixes and
    /// enchants what the player chooses in it.
    pub(super) fn update_crafting(&mut self) {
        use crate::crafting_menu::{CraftContext, CraftingSession, MenuTexts};
        let menus_up = self.has_menus() || !self.ui_config.on;
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        let world = self.world.clone();
        let names = self.names.as_ref();
        // Read once the string tables are in (until then, the English
        // defaults).
        if self.craft_texts.is_none() && names.is_some() {
            self.craft_texts = Some(MenuTexts::read(&world, names));
        }
        let english;
        let texts = match &self.craft_texts {
            Some(t) => t,
            None => {
                english = MenuTexts::default();
                &english
            }
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let mut cx = CraftContext {
            rt,
            world: &world,
            names,
            catalog: &mut self.items.catalog,
            texts,
        };
        if menus_up
            && self.crafting.is_none()
            && let Some(target) = self.play.bench_activation.take()
        {
            let bench = cx
                .rt
                .base_of(target)
                .and_then(|b| crate::crafting::bench_of(&world, b));
            match (bench, self.ui.as_mut().and_then(|u| u.crafting())) {
                (Some((bench, keywords)), Some(menu)) => {
                    // A scripted run stands at the bench, facing it.
                    if std::mem::take(&mut self.play.craft_flag)
                        && let Some(at) = cx.rt.position(target).map(Vec3::from)
                    {
                        let player = self.camera.position - Vec3::Z * EYE_HEIGHT;
                        let away = (player - at).truncate().normalize_or(glam::Vec2::X);
                        let feet = at + away.extend(0.0) * 150.0;
                        self.rig.teleport(feet + Vec3::Z * 8.0);
                        self.camera.position = feet + Vec3::Z * (EYE_HEIGHT + 8.0);
                        self.camera.yaw = (-away.y).atan2(-away.x);
                        self.camera.pitch = -0.3;
                    }
                    let mut session = CraftingSession::new(bench, keywords);
                    session.at = target;
                    let t = Instant::now();
                    let view = session.view(&mut cx);
                    let lines = view.items.len();
                    menu.open(session.kind(), view);
                    menu.set_confirm_leave(false);
                    eprintln!(
                        "crafting: {bench:?} at {:08x}: {lines} lines, opened in {:.2?}",
                        target.0,
                        t.elapsed()
                    );
                    self.crafting = Some(session);
                }
                (Some((bench, _)), None) => eprintln!("crafting: {bench:?}: no crafting menu"),
                (None, _) => {}
            }
        }
        let Some(session) = self.crafting.as_mut() else {
            // Nothing is listening for the rest of the answers.
            self.play.answers.clear();
            return;
        };
        let Some(ui) = self.ui.as_mut() else {
            self.crafting = None;
            return;
        };
        let mut changed = false;
        let mut notes = Vec::new();
        let mut closed = false;
        // The answers of the message box: the confirmations this session
        // asked (the others were taken by the menus before it).
        for a in std::mem::take(&mut self.play.answers) {
            let done = session.answer(&a, &mut cx);
            if done.mine {
                changed = true;
                notes.extend(done.notes);
                if done.close
                    && let Some(menu) = ui.crafting()
                {
                    menu.close();
                }
            }
        }
        for e in ui.take_crafting_events() {
            match e {
                sky_ui::CraftingEvent::Closed => closed = true,
                sky_ui::CraftingEvent::Highlight { .. } => {}
                e => {
                    notes.extend(session.handle(e, &mut cx));
                    changed = true;
                }
            }
        }
        if changed {
            let view = session.view(&mut cx);
            let result = session.result(&mut cx);
            if let Some(menu) = ui.crafting() {
                menu.update_view(view);
                menu.show_result(result);
                menu.set_confirm_leave(session.has_picks());
            }
        }
        // What the session asks next: the slider and the name box on the
        // menu's card (up to date by now), a yes or no in the box.
        if let Some(ask) = session.take_ask() {
            match ask {
                crate::crafting_menu::Ask::Slider { min, max, current } => {
                    if let Some(menu) = ui.crafting() {
                        menu.show_slider(min, max, current);
                    }
                }
                crate::crafting_menu::Ask::Name { text, max_chars } => {
                    if let Some(menu) = ui.crafting() {
                        menu.edit_name(&text, max_chars);
                    }
                }
                crate::crafting_menu::Ask::Confirm { text } => {
                    let (yes, no) = (texts.yes.clone(), texts.no.clone());
                    ui.message(&text, &[&yes, &no]);
                }
            }
        }
        for n in notes {
            ui.notify(&n);
        }
        // What crafting taught (effects, enchantments) the items' step
        // tells.
        if closed {
            eprintln!("crafting: closed");
            self.crafting = None;
            // Leaving the menu leaves the bench: the exit plays.
            self.furniture.sit_request = None;
            self.stand_up();
        }
    }

    /// A number in 0..1 for the lockpicking game (xorshift).
    fn lock_random(&mut self) -> f32 {
        let mut x = self.lock_random;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.lock_random = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }

    /// A locked door or container activated, and the lock being picked:
    /// the menu's input, the runtime's answer, the lock and the pick
    /// drawn ([`crate::lockpicking`]).
    pub(super) fn update_lockpicking(&mut self, dt: f32, scene: &mut dyn SceneSink) {
        use crate::lockpicking::{Begin, LockInput, LockStep, LockTexts, Lockpicking};
        let menus_up = self.has_menus() || !self.ui_config.on;
        let rand = [self.lock_random(), self.lock_random()];
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        let world = self.world.clone();
        let names = self.names.as_ref();
        let texts = self
            .lock_texts
            .get_or_insert_with(|| LockTexts::read(&world, names))
            .clone();
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let mut reactivate = None;
        if menus_up
            && self.lockpicking.is_none()
            && let Some(target) = self.play.lock_activation.take()
        {
            match Lockpicking::begin(rt, target, &texts, rand) {
                Begin::Unlocked => reactivate = Some(target),
                Begin::OpenedWithKey(key) => {
                    eprintln!("lock {:08x}: opened with {:08x}", target.0, key.0);
                    reactivate = Some(target);
                }
                Begin::Refused(text) => match self.ui.as_mut() {
                    Some(ui) => ui.notify(&text),
                    None => eprintln!("notification: {text}"),
                },
                Begin::Picking(l) => match self.ui.as_mut().and_then(|u| u.lockpicking()) {
                    Some(menu) => {
                        eprintln!(
                            "lock {:08x}: picking, sweet spot {:.1}° at {:.1}°",
                            target.0, l.game.geometry.sweet, l.game.center
                        );
                        menu.open(&l.info(rt));
                        // Read ahead: the loop is wanted the frame it starts.
                        if let Some(audio) = self.audio.as_mut() {
                            let id = GlobalFormId::new(0, crate::lockpicking::TENSION_SOUND);
                            audio.bank.sound(id);
                        }
                        self.lockpicking = Some(l);
                    }
                    None => eprintln!("lock {:08x}: no lockpicking menu", target.0),
                },
            }
        }
        let mut done = false;
        if let Some(l) = self.lockpicking.as_mut() {
            let ai = self.ai.as_ref();
            let witnesses = |rt: &Runtime| ai.map_or_else(Vec::new, |ai| ai.witnesses(rt));
            let mut input = LockInput::default();
            if let Some(ui) = self.ui.as_mut() {
                input.exit = ui
                    .take_lockpicking_events()
                    .contains(&sky_ui::LockpickingEvent::Exit);
                if let Some(menu) = ui.lockpicking() {
                    input.mouse_dx = menu.take_mouse();
                    input.arrows = menu.arrow_turn();
                    input.turning = menu.turning();
                }
            }
            let step = l.step(rt, input, dt, &texts, &witnesses);
            let mut message = None;
            match &step {
                LockStep::Picking => {}
                LockStep::Broke { picks_left } => {
                    eprintln!("lock {:08x}: a pick broke, {picks_left} left", l.target.0);
                    if let Some(menu) = self.ui.as_mut().and_then(|u| u.lockpicking()) {
                        menu.set_info(&l.info(rt));
                    }
                }
                LockStep::Opened { key, crime } => {
                    eprintln!(
                        "lock {:08x}: opened (key {key:?}, crime {crime:?})",
                        l.target.0
                    );
                    done = true;
                    // A container opens; a door stays as it is, unlocked.
                    let container = sc
                        .host
                        .base_of(l.target)
                        .and_then(|b| world.with_record(b, |info, _| info.signature.0))
                        .and_then(Result::ok)
                        .is_some_and(|sig| &sig == b"CONT");
                    if container {
                        reactivate = Some(l.target);
                    }
                }
                LockStep::Left { message: m, crime } => {
                    eprintln!("lock {:08x}: left (crime {crime:?})", l.target.0);
                    message = m.clone();
                    done = true;
                }
            }
            if let Some(menu) = self.ui.as_mut().and_then(|u| u.lockpicking()) {
                if done {
                    menu.close();
                } else {
                    menu.set_state(l.game.pick, l.game.lock, l.game.health);
                }
            }
            if let (Some(text), Some(ui)) = (message, self.ui.as_mut()) {
                ui.notify(&text);
            }
            let cues = l.take_cues();
            if let Some(audio) = self.audio.as_mut() {
                for cue in cues {
                    audio.play_ui(GlobalFormId::new(0, cue.sound()));
                }
                if done || !l.straining() {
                    if let Some(voice) = l.tension.take() {
                        audio.out.stop(voice, 0.05);
                    }
                } else if l.tension.is_none() {
                    let id = GlobalFormId::new(0, crate::lockpicking::TENSION_SOUND);
                    l.tension = audio.start_ui(id);
                }
            }
            {
                use crate::lockpicking::{LOCK_DRAW_KEY, PICK_DRAW_KEY};
                if done {
                    scene.remove_moving(LOCK_DRAW_KEY);
                    scene.remove_moving(PICK_DRAW_KEY);
                } else {
                    let (lock_model, pick_model) = self
                        .lock_models
                        .get_or_insert_with(|| crate::lockpicking::models(&world));
                    let eye = self.camera.position + Vec3::Z * self.player_body.eye_drop;
                    let (lock, pick) = l.transforms(eye, self.camera.forward());
                    scene.set_moving(LOCK_DRAW_KEY, lock_model, lock);
                    scene.set_moving(PICK_DRAW_KEY, pick_model, pick);
                    for key in [LOCK_DRAW_KEY, PICK_DRAW_KEY] {
                        scene.set_moving_close_up(key, crate::lockpicking::VIEW_CLOSE_UP);
                    }
                    let [(a, at), (b, bt)] = l.poses();
                    scene.set_moving_sequence(LOCK_DRAW_KEY, a, at);
                    scene.set_moving_sequence(PICK_DRAW_KEY, b, bt);
                }
            }
        }
        if done {
            self.lockpicking = None;
        }
        if let Some(target) = reactivate {
            self.activate_again(target);
        }
    }

    /// Activates `target` again for the player (a lock its key or a pick
    /// opened): the container menu opens, a door opens or leads on.
    fn activate_again(&mut self, target: GlobalFormId) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let me = rt.player();
        let action = rt.activate(target, Some(me)).action;
        eprintln!(
            "activate {:08x} again: {}",
            target.local_id(),
            describe(&action)
        );
        match action {
            DefaultAction::Teleport(t) => self.play.teleport = Some((t, Instant::now())),
            DefaultAction::Container => self.play.item_activation = Some((target, action)),
            _ => {}
        }
    }
}
