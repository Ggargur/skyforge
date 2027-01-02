//! The item menus and the character menus in the frame: pickups,
//! containers, barter and pickpocketing ([`crate::item_menus`]), the
//! skills and level-up menus ([`crate::progression_menus`]).

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_ui::UiLayer;
use sky_world::items::ItemSound;

use super::Session;
use crate::audio::AudioOut;
use crate::loose::record_of;
use crate::sink::SceneSink;

/// A dropped item appears this far ahead of the player's feet and this
/// high above them, clear of a wall by the margin. TODO(unverified): the
/// original's numbers.
const DROP_AHEAD: f32 = 60.0;
const DROP_HEIGHT: f32 = 90.0;
const DROP_MARGIN: f32 = 30.0;

/// Where what the player drops appears: ahead of `feet` toward `heading`
/// (radians from north, clockwise), no farther than what never moves
/// allows.
fn drop_point(world: &sky_physics::CollisionWorld, feet: Vec3, heading: f32) -> Vec3 {
    let from = feet + Vec3::Z * DROP_HEIGHT;
    let ahead = Vec3::new(heading.sin(), heading.cos(), 0.0);
    let ahead = if ahead.is_finite() { ahead } else { Vec3::Y };
    let reach = world
        .camera_ray(from, ahead, DROP_AHEAD + DROP_MARGIN)
        .map_or(DROP_AHEAD, |wall| {
            (wall - DROP_MARGIN).clamp(0.0, DROP_AHEAD)
        });
    from + ahead * reach
}

/// Frames a pickpocket request waits for the AI to run its victim.
const PICKPOCKET_WAIT_FRAMES: u64 = 1200;

impl<A: AudioOut> Session<A> {
    /// Pickups, the item menus and their events, scripts' item notes
    /// and equips, carry weight ([`crate::item_menus`]); dropped
    /// references are shown.
    pub(super) fn update_items(&mut self) {
        let frame = self.frame;
        let menus_up = self.has_menus() || !self.ui_config.on;
        // Without a script runtime hotkeys do nothing: dropped, not kept
        // for when there is one.
        let Some(sc) = self.scripts.as_mut() else {
            self.play.hotkey_requests.clear();
            return;
        };
        let days = sc.host.game_days().unwrap_or(0.0);
        let world = self.world.clone();
        let Some(rt) = sc.host.runtime_mut() else {
            self.play.hotkey_requests.clear();
            return;
        };
        let ai = self.ai.as_ref();
        let witnesses = |rt: &Runtime| ai.map_or_else(Vec::new, |ai| ai.witnesses(rt));
        let mut cx = crate::item_menus::ItemsContext {
            rt,
            world: &world,
            names: self.names.as_ref(),
            witnesses: &witnesses,
        };
        let items = &mut self.items;
        if let Some((target, action)) = self.play.item_activation.take() {
            if action == sky_runtime::DefaultAction::Harvest {
                let date = *self
                    .rest_date
                    .get_or_insert_with(|| crate::calendar::StartDate::from_world(&world));
                items.season = date.season(days);
            }
            let at = cx.rt.placement(target).map(|p| Vec3::from(p.position));
            let done = items.activate(&mut cx, self.ui.as_mut(), target, &action);
            if let crate::item_menus::Activated::Harvested { sound: Some(sound) } = done
                && let Some(audio) = self.audio.as_mut()
                && let Some(at) = at
            {
                audio.play_at(sound, at);
            }
            eprintln!("items: {:08x}: {done:?}", target.local_id());
        }
        // What the victim wears comes from the AI, which may not run it
        // yet in the first frames (`--pickpocket`): wait for it a while.
        let victim_unknown = |v: GlobalFormId| {
            frame < PICKPOCKET_WAIT_FRAMES && ai.is_some_and(|ai| ai.gear_of(v).is_none())
        };
        if menus_up
            && let Some(victim) = self
                .play
                .pickpocket_request
                .take_if(|&mut v| !victim_unknown(v))
        {
            let worn = ai.map_or_else(Vec::new, |ai| ai.worn(victim));
            let opened = items.open_pickpocket(&mut cx, self.ui.as_mut(), victim, &worn);
            eprintln!(
                "items: pickpocket {:08x}: {} ({} worn)",
                victim.0,
                if opened { "opened" } else { "refused" },
                worn.len(),
            );
        }
        // `OpenInventory` (a follower's trade line).
        for actor in cx.rt.take_inventory_requests() {
            let opened = items.open_actor_inventory(&mut cx, self.ui.as_mut(), actor);
            eprintln!("items: inventory of {:08x}: {opened}", actor.0);
        }
        // `ShowBarterMenu` (a vendor's barter line).
        for vendor in cx.rt.take_barter_requests() {
            let opened = items.open_barter(&mut cx, self.ui.as_mut(), vendor);
            eprintln!(
                "items: barter with {:08x}: {}",
                vendor.0,
                if opened { "opened" } else { "no trade" }
            );
        }
        if std::mem::take(&mut self.play.inventory_request)
            && let Some(ui) = self.ui.as_mut()
        {
            items.open_inventory(&mut cx, ui);
            if let Some(t) = items.last_open {
                eprintln!("items: inventory menu opened in {t:.2?}");
            }
        }
        if std::mem::take(&mut self.play.magic_request)
            && let Some(ui) = self.ui.as_mut()
        {
            items.open_magic(&mut cx, ui);
            if let Some(t) = items.last_open {
                eprintln!("items: magic menu opened in {t:.2?}");
            }
        }
        let alive = !self.turn.is_dead() && !cx.rt.is_dead(cx.rt.player());
        if std::mem::take(&mut self.play.favorites_request)
            && alive
            && let Some(ui) = self.ui.as_mut()
        {
            items.open_favorites(&mut cx, ui);
            if let Some(t) = items.last_open {
                eprintln!("items: favorites menu opened in {t:.2?}");
            }
        }
        // Not from furniture, a killmove's grip, the ground or paralysis.
        let slots = std::mem::take(&mut self.play.hotkey_requests);
        if !slots.is_empty() {
            let me = cx.rt.player();
            let free = alive
                && !self.furniture.busy()
                && ai.and_then(|a| a.player_held()).is_none()
                && !cx.rt.is_ragdolled(me)
                && !cx.rt.magic_flags(me).paralyzed;
            for slot in slots {
                if free && !self.ui.as_ref().is_some_and(UiLayer::wants_input) {
                    items.hotkey(&mut cx, self.ui.as_mut(), slot);
                }
            }
        }
        let step = items.update(&mut cx, self.ui.as_mut());
        let caught = step.caught;
        // The player's items are heard where he is: no place. Taken with
        // or without an output, so that nothing waits for one.
        for (form, act) in items.take_sounds() {
            if let Some(audio) = self.audio.as_mut()
                && let Some(id) = world.item_sound(record_of(cx.rt, form), act)
            {
                audio.play_ui(id);
            }
        }
        let me = cx.rt.player();
        for r in step.dropped {
            self.place_dropped(me, r);
        }
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        // Caught pickpocketing where no crime faction answers: the
        // victim fights.
        if let Some((victim, crime)) = caught {
            eprintln!("pickpocket: caught by {:08x}: {crime:?}", victim.0);
            if crime.is_none()
                && let Some(ai) = self.ai.as_mut()
            {
                let me = sc.host.runtime().map(Runtime::player);
                if let Some(me) = me {
                    ai.provoke(victim, me);
                }
            }
        }
    }

    /// The chosen item's model beside the open item menu's list, or none.
    pub(super) fn update_item_view(&mut self, scene: &mut dyn SceneSink) {
        let shown = self.ui.as_mut().and_then(UiLayer::item_model);
        let base = shown.and_then(|id| {
            let rt = self.scripts.as_mut()?.host.runtime_mut()?;
            Some(rt.base_item(GlobalFormId(id)))
        });
        let model = base.and_then(|b| self.items.model(&self.world, b));
        scene.set_item_view(model);
    }

    /// The player drops `count` of `form` as from the inventory menu: the
    /// reference standing for them, or None when there are none to drop.
    pub fn drop_item(&mut self, form: GlobalFormId, count: u32) -> Option<GlobalFormId> {
        let rt = self.scripts.as_mut()?.host.runtime_mut()?;
        let count = rt.player_may_part(form, count, None);
        let r = rt.drop_item(rt.player(), form, count)?;
        let me = self.runtime()?.player();
        self.place_dropped(me, r);
        Some(r)
    }

    /// Puts what `holder` just dropped in front of it, in sight, shows
    /// it to fall from there and plays its drop sound.
    pub(super) fn place_dropped(&mut self, holder: GlobalFormId, r: GlobalFormId) {
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let Some(player) = rt.placement(holder) else {
            return;
        };
        let under = Vec3::from(player.position);
        let at = drop_point(&self.rig.world, under, player.angle[2]);
        rt.set_reference_placement(r, at.into(), player.angle);
        let sound = rt.base_of(r).and_then(|base| {
            self.world
                .item_sound(record_of(rt, base), ItemSound::PutDown)
        });
        let shown = sc.host.drop_in(r);
        if let (Some(a), Some(sound)) = (self.audio.as_mut(), sound) {
            a.play_at(sound, at);
        }
        eprintln!(
            "items: dropped {:08x} at {at:.0} (shown: {shown})",
            r.local_id()
        );
    }

    /// The skills and level-up menus: K opens them.
    pub(super) fn update_progression(&mut self) {
        // Without scripts, a runtime or menus nothing is listening for
        // the answers: they are let go, not kept for later.
        let Some(sc) = self.scripts.as_mut() else {
            self.play.answers.clear();
            return;
        };
        let world = self.world.clone();
        let days = sc.host.game_days().unwrap_or(0.0);
        let Some(rt) = sc.host.runtime_mut() else {
            self.play.answers.clear();
            return;
        };
        let Some(ui) = self.ui.as_mut() else {
            self.play.answers.clear();
            return;
        };
        let mut cx = crate::progression_menus::ProgressionContext {
            rt,
            world: &world,
            names: self.names.as_ref(),
            days,
        };
        if std::mem::take(&mut self.play.skills_request) {
            let opened = !ui.wants_input() && self.progression.open(&mut cx, ui);
            eprintln!(
                "progression: skills menu {}",
                if opened { "opened" } else { "not opened" }
            );
        }
        if std::mem::take(&mut self.play.tween_request) {
            let opened = self.progression.open_tween(&mut cx, ui);
            eprintln!(
                "progression: tween menu {}",
                if opened { "opened" } else { "not opened" }
            );
        }
        if let Some(actor) = self.play.train_request
            && !ui.wants_input()
        {
            self.play.train_request = None;
            let opened = self.progression.open_training(&mut cx, ui, actor);
            eprintln!(
                "training: menu with {:08x} {}",
                actor.0,
                if opened { "opened" } else { "not opened" }
            );
        }
        // The answers of other menus' confirmations (the crafting menu's)
        // stay for them.
        let mut rest = Vec::new();
        for a in std::mem::take(&mut self.play.answers) {
            if self.progression.owns(&a) {
                self.progression.answer(&mut cx, ui, &a);
            } else {
                rest.push(a);
            }
        }
        self.play.answers = rest;
        self.progression.update(&mut cx, ui);
        for open in self.progression.update_tween(&mut cx, ui) {
            match open {
                crate::progression_menus::TweenOpen::Items => self.play.inventory_request = true,
                crate::progression_menus::TweenOpen::Magic => self.play.magic_request = true,
                crate::progression_menus::TweenOpen::Map => self.map.request = true,
            }
        }
    }
}
