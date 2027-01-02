//! What a scripted run does to the session that a player's input cannot:
//! gifts after boot, menus opened on a given reference, a conversation
//! started, a weather asked for. Plain calls the [scripted
//! input](crate::scripted) makes at the frame it wants; none of them
//! looks at the frame itself.
//!
//! A call that needs something not up yet (the scripts, the AI, the
//! menus) does nothing and returns `false`: the caller asks again on a
//! later frame.

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::magic::HAND_RIGHT;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::item_menus::ItemsContext;

/// `--give`, `--equip`, `--spell`, `--spell-left`, `--shout`, `--perk`,
/// `--global` and `--bounty`: what the player starts the run with.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Gifts {
    pub give: Vec<(String, u32)>,
    pub equip: Vec<String>,
    pub equip_left: Option<String>,
    /// By hand ([`sky_runtime::magic::HAND_LEFT`] first).
    pub spells: [Option<String>; 2],
    pub shout: Option<String>,
    pub perks: Vec<String>,
    /// `--global`.
    pub globals: Vec<(String, f32)>,
    pub bounties: Vec<(String, u32)>,
    /// `--craft-smoke`.
    pub craft: bool,
}

impl<A: AudioOut> Session<A> {
    /// Whether the menus are all loaded (not before the window has the GPU
    /// for them, never with `--no-ui`).
    pub fn has_menus(&self) -> bool {
        self.ui.as_ref().is_some_and(sky_ui::UiLayer::complete)
    }

    /// Puts `gifts` in the player's hands, once the scripts and the AI
    /// run. `false`: not yet.
    pub fn give(&mut self, gifts: &Gifts) -> bool {
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return false;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return false;
        };
        let world = &self.world;
        let me = rt.player();
        for (name, value) in &gifts.globals {
            let id = world.ids_with_signature(*b"GLOB").into_iter().find(|&g| {
                world
                    .edid_of(g)
                    .is_some_and(|e| e.eq_ignore_ascii_case(name))
            });
            match id {
                Some(g) if rt.set_global(g, *value) => eprintln!("global: {name} = {value}"),
                _ => eprintln!("global: no global named {name}"),
            }
        }
        for name in &gifts.perks {
            match rt.find_perk(name) {
                Some(perk) => {
                    let new = rt.add_perk(me, perk);
                    eprintln!(
                        "perk: {name} ({:08x}){}",
                        perk.local_id(),
                        if new { "" } else { ", had already" }
                    );
                }
                None => eprintln!("perk: no perk named {name}"),
            }
        }
        for (name, gold) in &gifts.bounties {
            match rt.find_faction(name) {
                Some(f) if rt.mod_crime_gold(f, (*gold).min(i32::MAX as u32) as i32, true) => {
                    eprintln!("bounty: {gold} with {name} ({:08x})", f.local_id());
                }
                _ => eprintln!("bounty: no faction named {name}"),
            }
        }
        for (name, count) in &gifts.give {
            match crate::player::find_item(world, name) {
                Some(item) => {
                    let n = rt.add_item(me, item, *count);
                    eprintln!("give: {n} {name} ({:08x})", item.local_id());
                }
                None => eprintln!("give: no item named {name}"),
            }
        }
        if gifts.craft {
            for line in crate::crafting::smoke(world, rt) {
                eprintln!("craft: {line}");
            }
        }
        for name in &gifts.equip {
            let Some(item) = crate::player::find_item(world, name) else {
                eprintln!("equip: no weapon, armor, ammunition or torch named {name}");
                continue;
            };
            match crate::inventory::equip_given(&**world, rt, me, item) {
                Ok(off) => eprintln!("equip: {name} (took off {} other)", off.len()),
                Err(e) => eprintln!("equip: {name}: {e}"),
            }
        }
        if let Some(name) = &gifts.equip_left {
            match crate::player::find_item(world, name) {
                Some(item) => {
                    let right = rt.hands_of(me)[HAND_RIGHT];
                    let need = if right == Some(item) { 2 } else { 1 };
                    let have = rt.item_count(me, item);
                    if have < need {
                        rt.add_item(me, item, need - have);
                    }
                    match crate::inventory::equip_left(&**world, rt, me, item) {
                        Ok(off) => {
                            eprintln!("equip left: {name} (took off {} other)", off.len())
                        }
                        Err(e) => eprintln!("equip left: {name}: {e}"),
                    }
                }
                None => eprintln!("equip left: no weapon named {name}"),
            }
        }
        ai.sync_player_gear(&**world, rt);
        for (hand, name) in gifts.spells.iter().enumerate() {
            let Some(name) = name else { continue };
            match rt.find_magic_item(name) {
                Some(item) if ai.equip_player_spell(rt, hand, item.id) => {
                    eprintln!(
                        "spell: {name} ({:08x}) in the {} hand, {:.1} magicka{}",
                        item.id.local_id(),
                        if hand == HAND_RIGHT { "right" } else { "left" },
                        rt.spell_cost(me, &item),
                        if item.concentration() {
                            " a second"
                        } else {
                            ""
                        },
                    );
                }
                _ => eprintln!("spell: no spell named {name}"),
            }
        }
        if let Some(name) = &gifts.shout {
            match rt.find_shout(name) {
                Some(def) => {
                    for w in def.words.iter().filter_map(|w| w.word) {
                        rt.unlock_word(w);
                    }
                    rt.equip_shout(me, def.id);
                    eprintln!(
                        "shout: {name} ({:08x}), {} words",
                        def.id.local_id(),
                        rt.shout_words(me, def.id)
                    );
                }
                // A power goes in the voice slot the same way.
                None => match rt.find_magic_item(name) {
                    Some(power) => {
                        rt.add_spell(me, power.id);
                        let held = rt.equip_voice_power(me, power.id);
                        eprintln!("shout: power {name} in the voice slot: {held}");
                    }
                    None => eprintln!("shout: no shout or power named {name}"),
                },
            }
        }
        true
    }

    /// The player's level and experience (`--player-level`,
    /// `--player-xp`). `false`: the scripts are not up yet.
    pub fn set_progression(&mut self, level: Option<u16>, xp: Option<f32>) -> bool {
        let Some(rt) = self.runtime_mut() else {
            return false;
        };
        if let Some(l) = level {
            rt.set_player_level(l);
        }
        if let Some(xp) = xp {
            rt.add_player_xp(xp);
        }
        eprintln!(
            "progression: level {}, {:.0} xp ({:.0}% of the next level)",
            rt.player_level(),
            rt.player_xp(),
            rt.level_meter() * 100.0
        );
        true
    }

    /// The player trains with this actor (`--train-with`): the training
    /// menu opens when the menus are up and nothing else is.
    pub fn train_with(&mut self, trainer: GlobalFormId) {
        self.play.train_request = Some(trainer);
    }

    /// The player activates this locked door or container: its key
    /// opens it, or the lockpicking menu does (when the menus are up).
    pub fn lockpick(&mut self, target: GlobalFormId) {
        self.play.lock_activation = Some(target);
    }

    /// The player uses this workbench: its crafting menu opens (when the
    /// menus are up). With `stand_at`, the player is first put in front
    /// of it, facing it.
    pub fn use_bench(&mut self, bench: GlobalFormId, stand_at: bool) {
        self.play.bench_activation = Some(bench);
        self.play.craft_flag = stand_at;
    }

    /// The player reads this book, taking one into its inventory first
    /// when it has none (when the menus are up).
    pub fn read_book(&mut self, book: GlobalFormId) {
        self.play.read_request = Some(book);
    }

    /// The player picks this actor's pockets (when the menus are up and
    /// the AI has dressed it).
    pub fn pickpocket(&mut self, victim: GlobalFormId) {
        self.play.pickpocket_request = Some(victim);
    }

    /// Opens the container menu on this reference (a chest or a body).
    /// `false`: the scripts or the menus are not up yet.
    pub fn open_container(&mut self, container: GlobalFormId) -> bool {
        self.with_items(|items, cx, ui| {
            items.open_container(cx, ui, container);
            if let Some(t) = items.last_open {
                eprintln!("items: container menu opened in {t:.2?}");
            }
        })
        .is_some()
    }

    /// What `actor` wears and holds now.
    pub fn worn_by(&self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        self.ai.as_ref().map_or_else(Vec::new, |ai| ai.worn(actor))
    }

    /// Opens the barter menu with this vendor. `false`: the scripts or
    /// the menus are not up yet.
    pub fn open_barter(&mut self, vendor: GlobalFormId) -> bool {
        self.with_items(|items, cx, ui| {
            let opened = items.open_barter(cx, ui, vendor);
            eprintln!(
                "items: barter with {:08x}: {}",
                vendor.0,
                if opened { "opened" } else { "no trade" }
            );
        })
        .is_some()
    }

    /// Runs `f` on the items, the runtime and the menus; none while the
    /// scripts or the menus are not up.
    pub(super) fn with_items<R>(
        &mut self,
        f: impl FnOnce(
            &mut crate::item_menus::ItemsView,
            &mut ItemsContext<'_>,
            Option<&mut sky_ui::UiLayer>,
        ) -> R,
    ) -> Option<R> {
        if !self.has_menus() && self.ui_config.on {
            return None;
        }
        let rt = self.scripts.as_mut()?.host.runtime_mut()?;
        let ai = self.ai.as_ref();
        let witnesses = |rt: &Runtime| ai.map_or_else(Vec::new, |ai| ai.witnesses(rt));
        let mut cx = ItemsContext {
            rt,
            world: &self.world,
            names: self.names.as_ref(),
            witnesses: &witnesses,
        };
        Some(f(&mut self.items, &mut cx, self.ui.as_mut()))
    }

    /// Takes the player on trip `t` this frame, as a door would.
    pub fn take_trip(&mut self, t: sky_runtime::Teleport) {
        self.play.teleport = Some((t, std::time::Instant::now()));
    }

    /// Turns the view (radians), for a run without a mouse.
    pub fn look(&mut self, yaw: f32, pitch: f32) {
        self.camera.yaw = yaw;
        self.camera.pitch = pitch;
    }

    /// Starts a conversation with this actor reference. `false`: the
    /// names, the dialogue menu, the scripts or the actor are not up yet.
    pub fn talk_to(&mut self, speaker: GlobalFormId) -> bool {
        let ready = self.names.is_some()
            && self.ui.as_mut().is_some_and(|u| u.dialogue().is_some())
            && self
                .scripts
                .as_ref()
                .is_some_and(|s| s.host.runtime().is_some() && s.host.base_of(speaker).is_some());
        if ready {
            self.stand_by(speaker);
            self.start_dialogue(speaker);
        }
        ready
    }

    /// Puts a player too far from `speaker` to talk in front of it, where
    /// there is room: the conversation would end as walked away from.
    fn stand_by(&mut self, speaker: GlobalFormId) {
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        let Some(p) = rt.and_then(|rt| rt.placement(speaker)) else {
            return;
        };
        let at = Vec3::from(p.position);
        let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        if !super::talk::out_of_range(feet, at) || !at.is_finite() || !p.angle[2].is_finite() {
            return;
        }
        // Straight ahead of it, or else the first way round with room:
        // a brazier may stand before a guard.
        let cfg = self.rig.player().config();
        let spot = |turn: f32| {
            let angle = p.angle[2] + turn;
            at + Vec3::new(angle.sin(), angle.cos(), 0.0) * 100.0
        };
        let (radius, height, step) = (cfg.radius, cfg.height, cfg.step_height);
        let feet = [0.0, 45.0, -45.0, 90.0, -90.0, 135.0, -135.0, 180.0]
            .into_iter()
            .map(|turn: f32| spot(turn.to_radians()))
            .find(|&f| {
                let world = &self.rig.world;
                world.has_room(f, radius, height, step, Some(sky_physics::PLAYER))
            })
            .unwrap_or_else(|| spot(0.0));
        self.rig.teleport(feet);
        self.camera.position = feet + Vec3::Z * EYE_HEIGHT;
        let back = at - feet;
        self.camera.yaw = back.y.atan2(back.x);
        self.camera.pitch = 0.0;
    }

    /// Chooses topic `index` (from 0, the last when there are fewer) of
    /// the list the dialogue menu shows. `false`: no list is shown.
    pub fn choose_topic(&mut self, index: usize) -> bool {
        let Some(menu) = self.ui.as_mut().and_then(|u| u.dialogue()) else {
            return false;
        };
        let shown = menu.topic_count();
        if shown == 0 {
            return false;
        }
        menu.choose(index.min(shown - 1));
        true
    }

    /// Shows a message box with this text. `false`: the menus are not up.
    pub fn show_message(&mut self, text: &str) -> bool {
        match self.ui.as_mut() {
            Some(ui) => {
                ui.message(text, &[]);
                true
            }
            None => false,
        }
    }

    /// The weather goes to this one (by editor id) at the next sky
    /// update, over the transition or at once (`--weather-fast`).
    pub fn set_weather(&mut self, edid: &str) {
        self.weather_view.requested = Some(edid.to_owned());
    }

    /// The editor id of the weather on screen; none indoors.
    pub fn shown_weather(&self) -> Option<&str> {
        self.sky.as_ref().map(crate::sky::Sky::shown_edid)
    }
}
