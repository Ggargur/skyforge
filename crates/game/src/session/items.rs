//! The item menus and the character menus in the frame: pickups,
//! containers, barter and pickpocketing ([`crate::item_menus`]), the
//! skills and level-up menus ([`crate::progression_menus`]).

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;

use super::Session;
use crate::audio::AudioOut;
use crate::scripts::CellKey;

/// Frames a pickpocket request waits for the AI to run its victim.
const PICKPOCKET_WAIT_FRAMES: u64 = 1200;

impl<A: AudioOut> Session<A> {
    /// Pickups, the item menus and their events, scripts' item notes
    /// and equips, carry weight ([`crate::item_menus`]); dropped
    /// references are shown.
    pub(super) fn update_items(&mut self) {
        let frame = self.frame;
        let menus_up = self.ui.is_some() || !self.ui_config.on;
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        let world = self.world.clone();
        let Some(rt) = sc.host.runtime_mut() else {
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
        if let Some((target, action)) = self.item_activation.take() {
            let done = items.activate(&mut cx, self.ui.as_mut(), target, &action);
            eprintln!("items: {:08x}: {done:?}", target.local_id());
        }
        if menus_up && let Some(c) = self.smoke.open_container.take() {
            items.open_container(&mut cx, self.ui.as_mut(), c);
            if let Some(t) = items.last_open {
                eprintln!("items: container menu opened in {t:.2?}");
            }
        }
        // What the victim wears comes from the AI, which may not run it
        // yet in the first frames (`--pickpocket`): wait for it a while.
        let victim_unknown = |v: GlobalFormId| {
            frame < PICKPOCKET_WAIT_FRAMES && ai.is_some_and(|ai| ai.gear_of(v).is_none())
        };
        if menus_up
            && let Some(victim) = self.pickpocket_request.take_if(|&mut v| !victim_unknown(v))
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
        // `ShowBarterMenu` (a vendor's barter line), and `--barter-with`.
        let mut barter = cx.rt.take_barter_requests();
        if menus_up && let Some(v) = self.smoke.barter_with.take() {
            barter.push(v);
        }
        for vendor in barter {
            let opened = items.open_barter(&mut cx, self.ui.as_mut(), vendor);
            eprintln!(
                "items: barter with {:08x}: {}",
                vendor.0,
                if opened { "opened" } else { "no trade" }
            );
        }
        let at_frame = self.smoke.inventory_at.is_some_and(|n| frame >= n);
        if (std::mem::take(&mut self.inventory_request) || at_frame)
            && let Some(ui) = self.ui.as_mut()
        {
            items.open_inventory(&mut cx, ui);
            if at_frame {
                // The smoke run goes on into the item list once the menu
                // has come up:
                self.smoke.inventory_at = None;
                // "All", then into its list (as the player would), a
                // few frames apart for the movie to follow.
                self.smoke.ui_keys_at.extend([
                    (frame + 30, sky_ui::UiKey::Down, true),
                    (frame + 32, sky_ui::UiKey::Down, false),
                    (frame + 40, sky_ui::UiKey::Right, true),
                    (frame + 42, sky_ui::UiKey::Right, false),
                ]);
                self.smoke.ui_keys_at.sort_by_key(|k| k.0);
            }
            if let Some(t) = items.last_open {
                eprintln!("items: inventory menu opened in {t:.2?}");
            }
        }
        if let Some(ui) = self.ui.as_mut() {
            while self.smoke.ui_keys_at.first().is_some_and(|k| frame >= k.0) {
                let (_, k, down) = self.smoke.ui_keys_at.remove(0);
                ui.key(k, down);
            }
        }
        let step = items.update(&mut cx, self.ui.as_mut());
        let caught = step.caught;
        // Dropped references the cell does not list are shown as visitors
        // where they lie. TODO: they are not shown again when the player
        // comes back after the cell unloaded.
        let mut shown = Vec::new();
        for r in step.dropped {
            let (Some(base), Some(p)) = (cx.rt.base_of(r), cx.rt.placement(r)) else {
                continue;
            };
            let draw = world.world_model_of(base).map(|model| crate::adapt::Draw {
                model,
                transform: sky_world::Transform {
                    position: p.position,
                    rotation: p.angle,
                    scale: 1.0,
                },
                actor: None,
                emittance: None,
                alternate: world
                    .instance_alternates(base)
                    .as_deref()
                    .map(crate::adapt::alternate_textures),
                water: world.water_type_of(base),
            });
            shown.push((r, base, draw, p.position));
        }
        let exterior = self.travel.exterior().is_some();
        for (r, base, draw, at) in shown {
            let cell = if exterior {
                CellKey::Grid(crate::stream::grid_of(glam::Vec2::new(at[0], at[1])))
            } else {
                CellKey::Interior
            };
            let shown = sc.host.visit(
                cell,
                crate::adapt::CellRef {
                    id: r,
                    draw,
                    light: None,
                    enable_parent: None,
                    initially_disabled: false,
                    pick: crate::pick::PickRole::Activate,
                    base: Some(base),
                    teleport: None,
                    door: false,
                },
            );
            eprintln!("items: dropped {:08x} (shown: {shown})", r.local_id());
        }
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

    /// The skills and level-up menus: K or `--skills-at` opens them.
    pub(super) fn update_progression(&mut self) {
        let frame = self.frame;
        let Some(sc) = self.scripts.as_mut() else {
            return;
        };
        let world = self.world.clone();
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        if let Some((level, xp)) = self.smoke.progression.take() {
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
        }
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        let mut cx = crate::progression_menus::ProgressionContext {
            rt,
            world: &world,
            names: self.names.as_ref(),
        };
        let at_frame = self.smoke.skills_at.is_some_and(|n| frame >= n);
        if std::mem::take(&mut self.skills_request) || at_frame {
            self.smoke.skills_at = None;
            let opened = !ui.wants_input() && self.progression.open(&mut cx, ui);
            eprintln!(
                "progression: skills menu {}",
                if opened { "opened" } else { "not opened" }
            );
        }
        self.progression.update(&mut cx, ui);
    }
}
