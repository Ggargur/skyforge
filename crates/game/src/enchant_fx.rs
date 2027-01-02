//! The look of enchanted weapons: the shader of the enchantment (an
//! `EFSH`, "Enchant Shader" of the effect) drawn over the weapon's blade as
//! a membrane, and its art object (`ARTO`, "Enchant Art") hung from the
//! weapon, on every actor that holds one, in the hand or sheathed.
//! Weapons lying on the ground play the art where they are
//! ([`crate::spell_art::SpellArt::ground_art`]).
//!
//! The enchantment is the one the weapon carries now
//! (`WeaponInfo::enchantment`: the base's, or one made at play); what it
//! shows is its first effects' shader and art
//! ([`sky_runtime::magic::MagicItem::enchant_look`]). Staves show
//! nothing (their model has its own glow).
//!
//! Everything shown is asked for each frame and diffed against the last,
//! so what is no longer held, near or enchanted ends with it; a save
//! loaded or a space changed ends it all ([`EnchantFx::clear`]).

use std::collections::{HashMap, HashSet};

use glam::Mat4;
use sky_loadorder::GlobalFormId;
use sky_render::WeaponAttach;
use sky_world::actors::{ANIM_STAFF, EquippedWeapon};

use crate::adapt::actor_key;
use crate::player_body::{PLAYER_KEY, VIEW_MODEL_KEY};
use crate::sink::SceneSink;
use crate::spell_art::{self, EnchantLook};
use crate::spell_fx::{FxFrame, fx_key};

/// Effect key tags of the art and of the glow (see `spell_fx`).
const TAG_ART: u64 = 0xA9;
const TAG_GLOW: u64 = 0xAA;
/// Weapons shown at most at once (the nearest).
pub const MAX_SHOWN: usize = 32;
/// How far from the player (units) another actor's weapon shows its
/// look.
pub const DISTANCE: f32 = 3000.0;

/// The enchanted weapons shown.
#[derive(Debug, Default)]
pub struct EnchantFx {
    /// What each enchantment shows (None: nothing), by `ENCH`.
    looks: HashMap<GlobalFormId, Option<EnchantLook>>,
    /// The art effects and glow entries drawn last frame.
    art: HashSet<u64>,
    glows: HashSet<u64>,
    /// When each glow started (seconds of play): its curves run from it.
    started: HashMap<u64, f32>,
    /// The actors with an enchanted weapon, found again when the gear
    /// changes ([`crate::combat::Combat::gear_stamp`]), not every frame.
    holders: Vec<GlobalFormId>,
    stamp: Option<u64>,
}

/// A weapon of an actor that may show a look: its slot (0 melee, 1 left
/// hand, 2 bow), where it hangs and what it is.
struct Held<'a> {
    slot: u64,
    attach: WeaponAttach,
    weapon: &'a EquippedWeapon,
}

/// The weapons of `gear` that can show an enchantment: enchanted, with a
/// model and somewhere to hang (not a staff, not fists).
fn enchanted(gear: &crate::combat::Gear) -> Vec<Held<'_>> {
    fn add<'a>(out: &mut Vec<Held<'a>>, slot: u64, w: Option<&'a EquippedWeapon>, left: bool) {
        let Some(w) = w else { return };
        if w.info.enchantment.is_none()
            || w.info.model.is_none()
            || w.info.animation_type == ANIM_STAFF
        {
            return;
        }
        let attach = if left {
            WeaponAttach::left_hand(w.info.animation_type)
        } else {
            WeaponAttach::for_animation_type(w.info.animation_type)
        };
        if let Some(attach) = attach {
            out.push(Held {
                slot,
                attach,
                weapon: w,
            });
        }
    }
    let mut out = Vec::new();
    add(&mut out, 0, gear.weapon.as_ref(), false);
    add(&mut out, 1, gear.left.as_ref(), true);
    add(&mut out, 2, gear.ranged.as_ref(), false);
    out
}

/// The time a weapon's glow is drawn at, `t` seconds after it started. An
/// enchantment's shader goes on for as long as the weapon is enchanted,
/// but the curves of many vanilla ones fade to nothing (a persistent
/// ratio of 0: what lasts is their particles, which are not born over a
/// weapon yet), so those start over: the glow pulses once per cycle.
/// TODO(unverified): the original's persistent flames are particles; this
/// cycle stands in for them.
fn glow_time(def: &spell_art::MembraneDef, t: f32) -> f32 {
    let d = &def.data;
    let lasts = d.fill_alpha.persistent_ratio > 0.0 || d.edge_alpha.persistent_ratio > 0.0;
    let cycle = spell_art::curve_length(&d.fill_alpha).max(spell_art::curve_length(&d.edge_alpha));
    if lasts || !cycle.is_finite() || cycle <= 0.05 || !t.is_finite() {
        t
    } else {
        t % cycle
    }
}

/// Where a weapon is (see [`weapon_place`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place<'a> {
    /// The node, node → world, as last posed.
    pub at: Mat4,
    /// On the first person view model.
    pub view_model: bool,
    /// The actor and node it is, for the scene to follow.
    pub key: &'a str,
    pub node: &'a str,
}

/// Where a weapon is: its node on the actor `key` (the player's first
/// person view model when its body is not posed). The node is the hand's when the weapon is drawn
/// (`drawn`: the actor's weapon in hand), else its sheath; a weapon
/// shown only drawn (the left hand's) has no place sheathed.
pub fn weapon_place<'a>(
    node: impl Fn(&str, &str) -> Option<Mat4>,
    drawn: impl Fn(&str) -> Option<u8>,
    key: &'a str,
    player: bool,
    attach: &'a WeaponAttach,
) -> Option<Place<'a>> {
    let keys = [(key, false)]
        .into_iter()
        .chain(player.then_some((VIEW_MODEL_KEY, true)));
    for (k, in_view) in keys {
        let name = if drawn(k) == Some(attach.slot) {
            attach.drawn.as_str()
        } else {
            attach.sheathed.as_str()
        };
        if name.is_empty() {
            continue;
        }
        if let Some(at) = node(k, name) {
            return Some(Place {
                at,
                view_model: in_view,
                key: k,
                node: name,
            });
        }
    }
    None
}

impl EnchantFx {
    /// What the enchantment `ench` shows.
    fn look(
        &mut self,
        f: &mut FxFrame<'_, '_>,
        rt: &sky_runtime::Runtime,
        ench: GlobalFormId,
    ) -> Option<EnchantLook> {
        if let Some(l) = self.looks.get(&ench) {
            return l.clone();
        }
        let look = rt.magic_item(ench).and_then(|item| {
            let (shader, art) = item.enchant_look();
            let l = f.art.enchant_look(f.world, shader, art);
            (l.shader.is_some() || l.art.is_some()).then_some(l)
        });
        if self.looks.len() < 4096 {
            self.looks.insert(ench, look.clone());
        }
        look
    }

    /// Draws the frame's enchanted weapons.
    pub fn update(
        &mut self,
        f: &mut FxFrame<'_, '_>,
        rt: &sky_runtime::Runtime,
        scene: &mut dyn SceneSink,
    ) {
        let me = rt.player();
        let eye = f.combat.player.eye;
        // Who may show: the player, and those near it.
        let mut near: Vec<(f32, GlobalFormId)> = Vec::new();
        if self.stamp != Some(f.combat.gear_stamp()) {
            self.stamp = Some(f.combat.gear_stamp());
            self.holders = f
                .combat
                .gears()
                .filter(|(_, g)| enchanted_any(g))
                .map(|(id, _)| id)
                .collect();
        }
        for &id in &self.holders {
            let d = if id == me {
                0.0
            } else {
                match ((f.place)(id), eye) {
                    (Some((feet, _, _)), Some(e)) => feet.distance(e),
                    (Some(_), None) => 0.0,
                    (None, _) => continue,
                }
            };
            if d <= DISTANCE {
                near.push((d, id));
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.0.cmp(&b.1.0)));
        near.truncate(MAX_SHOWN);
        let mut art = HashSet::new();
        let mut glows = HashSet::new();
        for (_, id) in near {
            let key = if id == me {
                PLAYER_KEY.to_owned()
            } else {
                actor_key(id)
            };
            let Some(gear) = f.combat.gear(id) else {
                continue;
            };
            let held: Vec<(u64, WeaponAttach, GlobalFormId, String)> = enchanted(gear)
                .into_iter()
                .filter_map(|h| {
                    Some((
                        h.slot,
                        h.attach,
                        h.weapon.info.enchantment?,
                        h.weapon.info.model.clone()?,
                    ))
                })
                .collect();
            for (slot, attach, ench, model) in held {
                let Some(look) = self.look(f, rt, ench) else {
                    continue;
                };
                let Some(place) = weapon_place(
                    |k, n| scene.actor_node_world(k, n),
                    |k| scene.actor_weapon_drawn(k),
                    &key,
                    id == me,
                    &attach,
                ) else {
                    continue;
                };
                if let Some(art_model) = &look.art {
                    let k = fx_key(TAG_ART, id.0, slot);
                    if place.view_model {
                        scene.set_view_model_effect(k, art_model, place.at, None);
                    } else {
                        scene.set_effect(k, art_model, place.at, None);
                    }
                    // The actor is posed later in the frame.
                    scene.hang_effect(k, place.key, place.node);
                    art.insert(k);
                }
                if let Some(def) = &look.shader {
                    let k = fx_key(TAG_GLOW, id.0, slot);
                    let started = *self.started.entry(k).or_insert(f.clock);
                    let t = glow_time(def, (f.clock - started).max(0.0));
                    if let Some(mat) = spell_art::membrane_material(def, t, None) {
                        scene.set_model_membrane(k, &model, place.at, place.view_model, mat);
                        scene.hang_model_membrane(k, place.key, place.node);
                        glows.insert(k);
                    }
                }
            }
        }
        for k in self.art.difference(&art) {
            scene.remove_effect(*k, true);
        }
        for k in self.glows.difference(&glows) {
            scene.remove_model_membrane(*k);
            self.started.remove(k);
        }
        self.art = art;
        self.glows = glows;
    }

    /// Stops drawing everything and forgets what was read (a save was
    /// loaded, the space changed: the enchantments of the old game are
    /// not those of the new).
    pub fn clear(&mut self, scene: &mut dyn SceneSink) {
        for k in self.art.drain() {
            scene.remove_effect(k, false);
        }
        for k in self.glows.drain() {
            scene.remove_model_membrane(k);
        }
        self.started.clear();
        self.looks.clear();
        self.holders.clear();
        self.stamp = None;
    }

    /// Effects and glows drawn.
    pub fn shown(&self) -> (usize, usize) {
        (self.art.len(), self.glows.len())
    }
}

/// Whether any weapon in `gear` is enchanted (the cheap test before the
/// rest).
fn enchanted_any(gear: &crate::combat::Gear) -> bool {
    [
        gear.weapon.as_ref(),
        gear.left.as_ref(),
        gear.ranged.as_ref(),
    ]
    .into_iter()
    .flatten()
    .any(|w| w.info.enchantment.is_some())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sky_papyrus::{MemoryLog, MemorySource};
    use sky_runtime::Runtime;
    use sky_world::World;
    use sky_world::actors::WeaponInfo;

    use super::*;
    use crate::combat::{Combat, Gear};
    use crate::sink::RecordingScene;
    use crate::spell_art::{MembraneDef, SpellArt};

    fn sword(ench: Option<u32>, animation_type: u8) -> EquippedWeapon {
        EquippedWeapon {
            form: GlobalFormId(0x0001_0100),
            info: WeaponInfo {
                model: Some("meshes/weapons/sword.nif".into()),
                animation_type,
                enchantment: ench.map(|e| GlobalFormId(u64::from(e))),
                ..Default::default()
            },
        }
    }

    fn gear(weapon: EquippedWeapon) -> Gear {
        Gear {
            weapon: Some(weapon),
            ..Default::default()
        }
    }

    fn glow() -> EnchantLook {
        let mut data = sky_records::shout::EffectShaderData::default();
        data.fill_alpha.persistent_ratio = 0.5;
        EnchantLook {
            shader: Some(Arc::new(MembraneDef {
                edid: "Glow".into(),
                fill: None,
                palette: None,
                holes: None,
                data,
            })),
            art: Some("meshes/effects/enchantfire.nif".into()),
        }
    }

    /// A shader whose curves fade to nothing starts over every cycle; one
    /// that settles at something lasts as it is; nonsense is left alone.
    #[test]
    fn a_glow_that_fades_to_nothing_starts_over_each_cycle() {
        let mut def = (*glow().shader.unwrap()).clone();
        // Persistent: time goes on.
        assert_eq!(glow_time(&def, 7.0), 7.0);
        def.data.fill_alpha.persistent_ratio = 0.0;
        def.data.fill_alpha.fade_in = 0.5;
        def.data.fill_alpha.full = 1.0;
        def.data.fill_alpha.fade_out = 0.5;
        assert_eq!(glow_time(&def, 0.25), 0.25);
        assert!((glow_time(&def, 2.25) - 0.25).abs() < 1e-5);
        assert!(glow_time(&def, f32::NAN).is_nan());
        // No curve at all: nothing to cycle.
        def.data.fill_alpha = Default::default();
        assert_eq!(glow_time(&def, 9.0), 9.0);
    }

    #[test]
    fn only_enchanted_weapons_with_a_model_and_a_place_to_hang_show_a_look() {
        let mut g = gear(sword(Some(5), 1));
        g.left = Some(sword(Some(6), 2));
        g.ranged = Some(sword(Some(7), 7));
        let slots: Vec<u64> = enchanted(&g).iter().map(|h| h.slot).collect();
        assert_eq!(slots, [0, 1, 2]);
        // Not enchanted, a staff, fists, or a two handed one in the left.
        assert!(enchanted(&gear(sword(None, 1))).is_empty());
        assert!(enchanted(&gear(sword(Some(5), ANIM_STAFF))).is_empty());
        assert!(enchanted(&gear(sword(Some(5), 0))).is_empty());
        let mut two = gear(sword(None, 1));
        two.left = Some(sword(Some(5), 5));
        assert!(enchanted(&two).is_empty());
        let mut bare = sword(Some(5), 1);
        bare.info.model = None;
        assert!(enchanted(&gear(bare)).is_empty());
    }

    fn placed(
        node: impl Fn(&str, &str) -> Option<Mat4>,
        drawn: impl Fn(&str) -> Option<u8>,
        key: &str,
        player: bool,
        attach: &WeaponAttach,
    ) -> Option<(Mat4, bool, String)> {
        weapon_place(node, drawn, key, player, attach)
            .map(|p| (p.at, p.view_model, p.node.to_owned()))
    }

    #[test]
    fn a_weapon_is_at_the_hand_drawn_and_on_its_sheath_away() {
        let at = |x: f32| Mat4::from_translation(glam::Vec3::X * x);
        let node = |_: &str, n: &str| match n {
            "weapon" => Some(at(1.0)),
            "weaponsword" => Some(at(2.0)),
            "shield" => Some(at(3.0)),
            _ => None,
        };
        let sword = WeaponAttach::for_animation_type(1).unwrap();
        let drawn = |_: &str| Some(0u8);
        let away = |_: &str| None;
        assert_eq!(
            placed(node, drawn, "actors/1", false, &sword),
            Some((at(1.0), false, "weapon".into()))
        );
        assert_eq!(
            placed(node, away, "actors/1", false, &sword),
            Some((at(2.0), false, "weaponsword".into()))
        );
        // The bow in hand is the other slot: the sword stays sheathed.
        let bow_drawn = |_: &str| Some(1u8);
        assert_eq!(
            placed(node, bow_drawn, "actors/1", false, &sword),
            Some((at(2.0), false, "weaponsword".into()))
        );
        // The left hand's weapon shows only drawn.
        let left = WeaponAttach::left_hand(1).unwrap();
        assert_eq!(
            placed(node, drawn, "actors/1", false, &left),
            Some((at(3.0), false, "shield".into()))
        );
        assert_eq!(placed(node, away, "actors/1", false, &left), None);
    }

    #[test]
    fn the_player_s_weapon_is_the_view_model_s_when_her_body_is_not_posed() {
        let at = |x: f32| Mat4::from_translation(glam::Vec3::X * x);
        let sword = WeaponAttach::for_animation_type(1).unwrap();
        let first = |k: &str, n: &str| (k == VIEW_MODEL_KEY && n == "weapon").then(|| at(5.0));
        let drawn = |k: &str| (k == VIEW_MODEL_KEY).then_some(0u8);
        assert_eq!(
            placed(first, drawn, PLAYER_KEY, true, &sword),
            Some((at(5.0), true, "weapon".into()))
        );
        // An NPC never takes the view model.
        assert_eq!(placed(first, drawn, "actors/9", false, &sword), None);
    }

    fn world_and_runtime() -> (Arc<World<'static>>, Runtime) {
        let world: Arc<World<'static>> = sky_world::item_fixture::items_world().expect("world");
        let rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        (world, rt)
    }

    /// Glow and art are asked for while a weapon of the player's is
    /// enchanted, at its hand or sheath, and end when it is swapped for
    /// another, when a save loads, and the look of an enchantment is read
    /// again after.
    #[test]
    fn an_enchanted_weapon_glows_and_ends_with_the_enchantment() {
        let (world, rt) = world_and_runtime();
        let me = rt.player();
        let mut combat = Combat::new(Default::default());
        combat.set_gear(me, gear(sword(Some(5), 1)));
        let mut art = SpellArt::default();
        let mut scene = RecordingScene::default();
        scene.nodes.insert(
            (PLAYER_KEY.to_owned(), "weaponsword".to_owned()),
            Mat4::from_translation(glam::Vec3::X * 2.0),
        );
        scene.nodes.insert(
            (PLAYER_KEY.to_owned(), "weapon".to_owned()),
            Mat4::from_translation(glam::Vec3::X),
        );
        let mut fx = EnchantFx::default();
        fx.looks.insert(GlobalFormId(5), Some(glow()));
        fn frame<'a, 'w>(
            world: &'a World<'w>,
            rt: &'a Runtime,
            combat: &'a mut Combat,
            art: &'a mut SpellArt,
            clock: f32,
        ) -> FxFrame<'a, 'w> {
            FxFrame {
                world,
                rt: Some(rt),
                combat,
                art,
                place: &|_| None,
                thing: &|_| None,
                clock,
            }
        }
        let mut f = frame(&world, &rt, &mut combat, &mut art, 1.0);
        fx.update(&mut f, &rt, &mut scene);
        assert_eq!(fx.shown(), (1, 1));
        let (model, m, view) = scene.model_membranes.values().next().unwrap().clone();
        assert_eq!(model, "meshes/weapons/sword.nif");
        assert_eq!((m.w_axis.x, view), (2.0, false), "on its sheath");
        // And hung there, for the scene to follow as it poses.
        let at = |node: &str| (PLAYER_KEY.to_owned(), node.to_owned());
        assert_eq!(
            scene.hung_membranes.values().next(),
            Some(&at("weaponsword"))
        );
        assert_eq!(scene.hung_effects.values().next(), Some(&at("weaponsword")));
        let (fx_model, ..) = scene.effects.values().next().unwrap();
        assert_eq!(fx_model, "meshes/effects/enchantfire.nif");
        // Drawn: at the hand.
        scene.weapons_drawn.insert(PLAYER_KEY.to_owned(), 0);
        let mut f = frame(&world, &rt, &mut combat, &mut art, 1.1);
        fx.update(&mut f, &rt, &mut scene);
        assert_eq!(
            scene.model_membranes.values().next().unwrap().1.w_axis.x,
            1.0
        );
        assert_eq!(scene.hung_membranes.values().next(), Some(&at("weapon")));
        assert_eq!(scene.effects.len(), 1, "the same art effect moves");
        // Another weapon, not enchanted: both end.
        combat.set_gear(me, gear(sword(None, 1)));
        let mut f = frame(&world, &rt, &mut combat, &mut art, 1.2);
        fx.update(&mut f, &rt, &mut scene);
        assert_eq!(fx.shown(), (0, 0));
        assert!(scene.model_membranes.is_empty());
        assert!(scene.effects_removed.iter().any(|(_, linger)| *linger));
        // Enchanted again; a save loads: everything goes and is read anew.
        combat.set_gear(me, gear(sword(Some(5), 1)));
        let mut f = frame(&world, &rt, &mut combat, &mut art, 1.3);
        fx.update(&mut f, &rt, &mut scene);
        assert_eq!(fx.shown(), (1, 1));
        fx.clear(&mut scene);
        assert_eq!(fx.shown(), (0, 0));
        assert!(scene.model_membranes.is_empty());
        assert!(fx.looks.is_empty() && fx.started.is_empty());
    }

    #[test]
    fn others_show_a_look_only_near_the_player_and_at_most_so_many() {
        let (world, rt) = world_and_runtime();
        let mut combat = Combat::new(Default::default());
        let mut art = SpellArt::default();
        let mut scene = RecordingScene::default();
        let mut fx = EnchantFx::default();
        fx.looks.insert(GlobalFormId(5), Some(glow()));
        combat.player.eye = Some(glam::Vec3::ZERO);
        // Many enchanted NPCs: those 100 units apart from the player, then
        // one far away.
        for i in 0..(MAX_SHOWN as u32 + 8) {
            let id = GlobalFormId(0x0002_0000 + u64::from(i));
            combat.set_gear(id, gear(sword(Some(5), 1)));
            scene.nodes.insert(
                (actor_key(id), "weaponsword".to_owned()),
                Mat4::from_translation(glam::Vec3::X * i as f32),
            );
        }
        let far = GlobalFormId(0x0003_0000);
        combat.set_gear(far, gear(sword(Some(5), 1)));
        scene
            .nodes
            .insert((actor_key(far), "weaponsword".to_owned()), Mat4::IDENTITY);
        let place = |id: GlobalFormId| {
            let x = if id == far { DISTANCE * 2.0 } else { 100.0 };
            Some((glam::Vec3::new(x, 0.0, 0.0), 0.0, 180.0))
        };
        let mut f = FxFrame {
            world: &world,
            rt: Some(&rt),
            combat: &mut combat,
            art: &mut art,
            place: &place,
            thing: &|_| None,
            clock: 0.0,
        };
        fx.update(&mut f, &rt, &mut scene);
        assert_eq!(fx.shown(), (MAX_SHOWN, MAX_SHOWN));
        assert!(
            !scene
                .model_membranes
                .values()
                .any(|m| m.1.w_axis.x == 0.0 && m.0.is_empty()),
            "sane"
        );
    }
}
