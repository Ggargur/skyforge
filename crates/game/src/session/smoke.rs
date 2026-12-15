//! What a smoke run asks of the game besides the player's input: the
//! `--give` family of setup calls after boot, acts and menu keys at given
//! frames, and menus opened on given references. Carried over from the
//! viewer's flags unchanged; a later change turns them into a scripted
//! input driver.

use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::magic::HAND_RIGHT;
use sky_world::World;

use crate::live::LiveAi;
use crate::player::Act;

/// `--give`, `--equip`, `--spell`, `--spell-left`, `--perk` and
/// `--bounty`.
#[derive(Debug, Default)]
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

/// The smoke run's own state.
#[derive(Debug)]
pub struct SmokeHooks {
    /// `--give` and `--equip`, until the scripts run.
    pub gifts: Option<Gifts>,
    /// `--act`, by frame.
    pub acts: Vec<(u64, Act)>,
    /// `--meet-distance`.
    pub meet_distance: f32,
    /// `--meet-ref`.
    pub meet_ref: Option<GlobalFormId>,
    /// `--quicksave-at`, `--quickload-at` and `--door-at`.
    pub save_at: Option<u64>,
    pub load_at: Option<u64>,
    pub door_at: Option<u64>,
    /// `--skills-at` and `--inventory-at`, until done.
    pub skills_at: Option<u64>,
    pub inventory_at: Option<u64>,
    /// Keys the smoke run presses in the menus: frame, key, down.
    pub ui_keys_at: Vec<(u64, sky_ui::UiKey, bool)>,
    /// `--ui-message`, shown once the menus are up.
    pub ui_message: Option<String>,
    /// `--talk-to` and `--talk-topic`, until done.
    pub talk_to: Option<GlobalFormId>,
    pub talk_topic: Option<usize>,
    /// `--player-level` and `--player-xp`, until given.
    pub progression: Option<(Option<u16>, Option<f32>)>,
    /// `--open-container` and `--barter-with`, until done.
    pub open_container: Option<GlobalFormId>,
    pub barter_with: Option<GlobalFormId>,
    /// `--lockpick`, `--craft`, `--read` and `--pickpocket`: handed to the
    /// requests the player's own activations set.
    pub lockpick: Option<GlobalFormId>,
    pub craft: Option<GlobalFormId>,
    pub read: Option<GlobalFormId>,
    pub pickpocket: Option<GlobalFormId>,
}

impl Default for SmokeHooks {
    fn default() -> SmokeHooks {
        SmokeHooks {
            gifts: None,
            acts: Vec::new(),
            meet_distance: 200.0,
            meet_ref: None,
            save_at: None,
            load_at: None,
            door_at: None,
            skills_at: None,
            inventory_at: None,
            ui_keys_at: Vec::new(),
            ui_message: None,
            talk_to: None,
            talk_topic: None,
            progression: None,
            open_container: None,
            barter_with: None,
            lockpick: None,
            craft: None,
            read: None,
            pickpocket: None,
        }
    }
}

impl Gifts {
    /// Puts everything in the player's hands.
    pub(super) fn give(self, world: &Arc<World<'static>>, rt: &mut Runtime, ai: &mut LiveAi) {
        let Gifts {
            give,
            equip,
            equip_left,
            spells,
            shout,
            perks,
            globals,
            bounties,
            craft,
        } = self;
        let me = rt.player();
        for (name, value) in globals {
            let id = world.ids_with_signature(*b"GLOB").into_iter().find(|&g| {
                world
                    .edid_of(g)
                    .is_some_and(|e| e.eq_ignore_ascii_case(&name))
            });
            match id {
                Some(g) if rt.set_global(g, value) => eprintln!("global: {name} = {value}"),
                _ => eprintln!("global: no global named {name}"),
            }
        }
        for name in perks {
            match rt.find_perk(&name) {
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
        for (name, gold) in bounties {
            match rt.find_faction(&name) {
                Some(f) if rt.mod_crime_gold(f, gold.min(i32::MAX as u32) as i32, true) => {
                    eprintln!("bounty: {gold} with {name} ({:08x})", f.local_id());
                }
                _ => eprintln!("bounty: no faction named {name}"),
            }
        }
        for (name, count) in give {
            match crate::player::find_item(world, &name) {
                Some(item) => {
                    let n = rt.add_item(me, item, count);
                    eprintln!("give: {n} {name} ({:08x})", item.local_id());
                }
                None => eprintln!("give: no item named {name}"),
            }
        }
        if craft {
            for line in crate::crafting::smoke(world, rt) {
                eprintln!("craft: {line}");
            }
        }
        for name in equip {
            let Some(item) = crate::player::find_item(world, &name) else {
                eprintln!("equip: no weapon, armor or ammunition named {name}");
                continue;
            };
            if rt.item_count(me, item) == 0 {
                rt.add_item(me, item, 1);
            }
            match crate::inventory::equip(&**world, rt, me, item) {
                Ok(off) => eprintln!("equip: {name} (took off {} other)", off.len()),
                Err(e) => eprintln!("equip: {name}: {e}"),
            }
        }
        if let Some(name) = equip_left {
            match crate::player::find_item(world, &name) {
                Some(item) => {
                    let right = rt.hands_of(me)[sky_runtime::magic::HAND_RIGHT];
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
        for (hand, name) in spells.into_iter().enumerate() {
            let Some(name) = name else { continue };
            match rt.find_magic_item(&name) {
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
        if let Some(name) = shout {
            match rt.find_shout(&name) {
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
                None => eprintln!("shout: no shout named {name}"),
            }
        }
    }
}
