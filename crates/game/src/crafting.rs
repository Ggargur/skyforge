//! Crafting between the runtime ([`sky_runtime::smithing`],
//! [`sky_runtime::alchemy`], [`sky_runtime::enchanting`]) and the game:
//! the names of what the player made and improved, the records the
//! gear is made from, the workbenches, and what the player is told.
//!
//! # Names
//!
//! A made potion is `sCreatedPotionNamePrefix` (or
//! `sCreatedPoisonNamePrefix`) and the name of its costliest effect
//! ("Potion of Restore Health"); an enchanted item has the name the
//! player gave it, else its base's. An improved item is shown as
//! "Steel Sword (Fine)": `sHealthDataPrefixWeap1..6` /
//! `sHealthDataPrefixArmo1..6`, the sixth past it. An empty soul gem
//! with a soul trapped in it shows the soul: "Grand Soul Gem (Petty)"
//! (`sSoulLevelNamePetty` .. `sSoulLevelNameGrand`).
//!
//! # Gear
//!
//! [`MadeRecords`] reads an item enchanted at play as its base with the
//! enchantment and charge made, and adds an improved item's bonus to
//! its damage or armor rating (rounded to the nearest for a weapon, up
//! for armor, as UESP says the game shows them). A stack stands for its
//! copy worn or in the right hand, else its best
//! ([`sky_runtime::ItemCopy`]); with one of a weapon in each hand, the
//! left has its own copy's quality.
//!
//! # Workbenches
//!
//! A furniture whose `WBDT` names a bench type is a workbench
//! ([`Bench`]); its keywords pick the recipes. Using one opens the
//! crafting menu ([`crate::crafting_menu`]).

use std::collections::{BTreeMap, HashMap};

use sky_loadorder::GlobalFormId;
use sky_runtime::magic::HAND_LEFT;
use sky_runtime::Runtime;
use sky_runtime::crafting::{CraftingEvent, CreatedItem};
use sky_runtime::smithing::{BODY_SLOT, NAMED_QUALITIES, temper_bonus};
use sky_world::World;
use sky_world::actors::{ActorRecords, Form};

use crate::names::Names;

/// The bench types of `WBDT` (UESP "Skyrim Mod:Mod File Format/FURN").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bench {
    /// Forge, tanning rack, smelter, cooking pot (1).
    CreateObject,
    /// Grindstone (2).
    SmithingWeapon,
    /// Arcane enchanter (3, and 4 "experiment").
    Enchanting,
    /// Alchemy lab (5, and 6 "experiment").
    Alchemy,
    /// Workbench (7).
    SmithingArmor,
}

impl Bench {
    /// The bench of `WBDT` type `t`.
    pub fn of(t: u8) -> Option<Bench> {
        Some(match t {
            1 => Bench::CreateObject,
            2 => Bench::SmithingWeapon,
            3 | 4 => Bench::Enchanting,
            5 | 6 => Bench::Alchemy,
            7 => Bench::SmithingArmor,
            _ => return None,
        })
    }

    /// The menu's title setting.
    pub fn title_setting(self) -> &'static str {
        match self {
            Bench::CreateObject => "sCraft",
            Bench::SmithingWeapon => "sWeaponSmithing",
            Bench::SmithingArmor => "sArmorSmithing",
            Bench::Enchanting => "sEnchanting",
            Bench::Alchemy => "sAlchemy",
        }
    }
}

/// A workbench furniture: its type and keywords.
pub fn bench_of(world: &World<'_>, base: GlobalFormId) -> Option<(Bench, Vec<GlobalFormId>)> {
    use sky_records::{Furn, RecordView};
    world
        .with_record(base, |info, body| {
            if &info.signature.0 != b"FURN" {
                return None;
            }
            let f = Furn::decode(body, false).ok()?;
            let bench = Bench::of(f.workbench?.0)?;
            let order = world.load_order();
            let keywords = f
                .keywords
                .forms
                .iter()
                .filter_map(|k| order.resolve(info.plugin, k.raw()).ok())
                .collect();
            Some((bench, keywords))
        })?
        .ok()
        .flatten()
}

/// The game settings crafting shows.
#[derive(Debug, Clone, PartialEq)]
pub struct CraftTexts {
    pub potion_prefix: String,
    pub poison_prefix: String,
    /// Fine to Legendary, weapons then armor.
    pub weapon_quality: [String; 6],
    pub armor_quality: [String; 6],
    /// `sDiscoveredIngredientEffectEating` ("%s discovered from %s").
    pub discovered: String,
    /// `sEnchantmentsLearned`.
    pub learned: String,
    /// `sSoulCaptured`.
    pub soul_captured: String,
    /// `sSoulLevelNamePetty` .. `sSoulLevelNameGrand`.
    pub soul_names: [String; 5],
}

impl Default for CraftTexts {
    fn default() -> CraftTexts {
        let q = [
            "Fine",
            "Superior",
            "Exquisite",
            "Flawless",
            "Epic",
            "Legendary",
        ]
        .map(String::from);
        CraftTexts {
            potion_prefix: "Potion of ".into(),
            poison_prefix: "Poison of ".into(),
            weapon_quality: q.clone(),
            armor_quality: q,
            discovered: "%s discovered from %s".into(),
            learned: "You learned the %s enchantment from destroying this item.".into(),
            soul_captured: "Soul captured!".into(),
            soul_names: ["Petty", "Lesser", "Common", "Greater", "Grand"].map(String::from),
        }
    }
}

impl CraftTexts {
    /// The texts from the load order (the defaults are the English ones).
    pub fn read(world: &World<'_>, names: Option<&Names>) -> CraftTexts {
        let mut t = CraftTexts::default();
        let Some(names) = names else {
            return t;
        };
        let weap: Vec<String> = (1..=6)
            .map(|i| format!("sHealthDataPrefixWeap{i}"))
            .collect();
        let armo: Vec<String> = (1..=6)
            .map(|i| format!("sHealthDataPrefixArmo{i}"))
            .collect();
        let souls =
            ["Petty", "Lesser", "Common", "Greater", "Grand"].map(|s| format!("sSoulLevelName{s}"));
        let mut keys = vec![
            "sCreatedPotionNamePrefix",
            "sCreatedPoisonNamePrefix",
            "sDiscoveredIngredientEffectEating",
            "sEnchantmentsLearned",
            "sSoulCaptured",
        ];
        keys.extend(weap.iter().map(String::as_str));
        keys.extend(armo.iter().map(String::as_str));
        keys.extend(souls.iter().map(String::as_str));
        let found = names.setting_texts(world, &keys);
        let mut slots: Vec<&mut String> = vec![
            &mut t.potion_prefix,
            &mut t.poison_prefix,
            &mut t.discovered,
            &mut t.learned,
            &mut t.soul_captured,
        ];
        slots.extend(t.weapon_quality.iter_mut());
        slots.extend(t.armor_quality.iter_mut());
        slots.extend(t.soul_names.iter_mut());
        for (slot, text) in slots.into_iter().zip(found) {
            if let Some(text) = text.filter(|s| !s.is_empty()) {
                *slot = text;
            }
        }
        t
    }

    /// The quality name of level `q` (None for 0).
    pub fn quality(&self, q: u16, weapon: bool) -> Option<&str> {
        if q == 0 {
            return None;
        }
        let i = usize::from(q.min(NAMED_QUALITIES)) - 1;
        Some(if weapon {
            &self.weapon_quality[i]
        } else {
            &self.armor_quality[i]
        })
    }

    /// The name of soul size `s` (1 petty .. 5 grand; None for 0).
    pub fn soul(&self, s: u16) -> Option<&str> {
        let i = usize::from(s).checked_sub(1)?;
        self.soul_names.get(i.min(4)).map(String::as_str)
    }

    /// What the player is told of `e`.
    pub fn event_text(
        &self,
        e: &CraftingEvent,
        world: &World<'_>,
        names: Option<&Names>,
    ) -> Option<String> {
        let name = |id: GlobalFormId| {
            names
                .and_then(|n| n.full(world, id))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("{:08X}", id.0))
        };
        match *e {
            CraftingEvent::EffectLearned {
                ingredient,
                effect,
                eaten: true,
            } => Some(sky_ui::item_menu::printf(
                &self.discovered,
                &[name(effect), name(ingredient)],
            )),
            CraftingEvent::EffectLearned { .. } => None,
            CraftingEvent::EnchantmentLearned { enchantment, .. } => Some(
                sky_ui::item_menu::printf(&self.learned, &[name(enchantment)]),
            ),
            CraftingEvent::SoulCaptured { .. } => Some(self.soul_captured.clone()),
        }
    }
}

/// The names of the potions and items the player made, by form.
pub fn made_names(
    rt: &Runtime,
    world: &World<'_>,
    names: Option<&Names>,
    texts: &CraftTexts,
) -> HashMap<GlobalFormId, String> {
    let full = |id: GlobalFormId| {
        names
            .and_then(|n| n.full(world, id))
            .filter(|n| !n.is_empty())
    };
    let mut out = HashMap::new();
    for p in rt.created_potions() {
        let prefix = if p.poison {
            &texts.poison_prefix
        } else {
            &texts.potion_prefix
        };
        let effect = full(p.name_effect).unwrap_or_default();
        out.insert(p.id, format!("{prefix}{effect}"));
    }
    for i in rt.created_items() {
        let name = if i.name.is_empty() {
            full(i.base).unwrap_or_default()
        } else {
            i.name.clone()
        };
        out.insert(i.id, name);
    }
    out
}

/// Debug (`--craft-smoke`): improves each weapon and armor the player
/// carries once at the load order's grindstones and workbenches (the
/// components given), and mixes the ingredients it carries (the first
/// three) into a potion. What happened, for the log.
pub fn smoke(world: &World<'_>, rt: &mut Runtime) -> Vec<String> {
    let mut keywords = Vec::new();
    for id in world.ids_with_signature(*b"FURN") {
        if let Some((Bench::SmithingWeapon | Bench::SmithingArmor, k)) = bench_of(world, id) {
            keywords.extend(k);
        }
    }
    keywords.sort_unstable();
    keywords.dedup();
    let me = rt.player();
    let mut out = Vec::new();
    for item in rt.temper_items(&keywords) {
        if let Some(r) = rt.temper_recipe(&keywords, item) {
            for &(f, n) in &r.components {
                rt.add_item(me, f, n);
            }
        }
        let q = rt.temper(&keywords, item);
        out.push(format!("improved {:08x}: {q:?}", item.local_id()));
    }
    let ingredients: Vec<GlobalFormId> = rt
        .inventory(me)
        .items
        .keys()
        .copied()
        .filter(|&f| rt.ingredient(f).is_some())
        .take(3)
        .collect();
    if ingredients.len() >= 2 {
        out.push(format!("mixed: {:?}", rt.mix(&ingredients)));
    }
    out
}

/// The records an actor's gear is made from, with what crafting made
/// of them (see the module docs).
pub struct MadeRecords<'a, D: ?Sized> {
    db: &'a D,
    items: HashMap<GlobalFormId, CreatedItem>,
    tempered: BTreeMap<GlobalFormId, u16>,
    /// The left hand's of each stack (0: not improved).
    second: BTreeMap<GlobalFormId, u16>,
}

impl<'a, D: ActorRecords + ?Sized> MadeRecords<'a, D> {
    /// `db` with `rt`'s made items and `holder`'s improvements.
    pub fn new(db: &'a D, rt: &Runtime, holder: GlobalFormId) -> MadeRecords<'a, D> {
        let tempered = rt.inventory(holder).tempered;
        let inv = rt.inventory(holder);
        let second = inv
            .items
            .keys()
            // Every stack: the left hand's copy may be a plain one beside
            // an improved one, or the other way round.
            .map(|&f| (f, rt.hand_temper(holder, f, HAND_LEFT)))
            .collect();
        MadeRecords::of(db, rt.created_items(), tempered).with_second(second)
    }

    /// `db` with the items made and the quality of each form improved.
    pub fn of(
        db: &'a D,
        items: Vec<CreatedItem>,
        tempered: BTreeMap<GlobalFormId, u16>,
    ) -> MadeRecords<'a, D> {
        MadeRecords {
            db,
            items: items.into_iter().map(|i| (i.id, i)).collect(),
            tempered,
            second: BTreeMap::new(),
        }
    }

    /// With the quality of the second item of each stack (what the left
    /// hand holds when both hold one of it).
    pub fn with_second(mut self, second: BTreeMap<GlobalFormId, u16>) -> Self {
        self.second = second;
        self
    }

    /// `id` made and improved to quality `q`.
    fn made_form(&self, id: GlobalFormId, q: u16) -> Option<Form> {
        let made = self.items.get(&id);
        let mut f = self.db.form(made.map_or(id, |m| m.base))?;
        match &mut f {
            Form::Weapon(w) => {
                if let Some(m) = made {
                    w.enchantment = Some(m.enchantment);
                    w.charge = u16::try_from(m.charge).unwrap_or(u16::MAX);
                }
                if q > 0 {
                    let d = f32::from(w.damage) + temper_bonus(q, false);
                    w.damage = d.round().clamp(0.0, f32::from(u16::MAX)) as u16;
                }
            }
            Form::Armor(a) if q > 0 => {
                let bonus = temper_bonus(q, a.slots & BODY_SLOT != 0).ceil() as i32;
                a.rating = a.rating.saturating_add(bonus.saturating_mul(100));
            }
            _ => {}
        }
        Some(f)
    }
}

impl<D: ActorRecords + ?Sized> ActorRecords for MadeRecords<'_, D> {
    /// The stack's best: the one worn, or held in the right hand.
    fn form(&self, id: GlobalFormId) -> Option<Form> {
        self.made_form(id, self.tempered.get(&id).copied().unwrap_or(0))
    }

    /// The one held in the left hand when both hands hold one.
    fn second_of_stack(&self, id: GlobalFormId) -> Option<Form> {
        self.made_form(id, self.second.get(&id).copied().unwrap_or(0))
    }

    fn exists(&self, path: &str) -> bool {
        self.db.exists(path)
    }

    fn pick_level(&self, seed: u64) -> u16 {
        self.db.pick_level(seed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bench_types_and_quality_names() {
        assert_eq!(Bench::of(1), Some(Bench::CreateObject));
        assert_eq!(Bench::of(4), Some(Bench::Enchanting));
        assert_eq!(Bench::of(6), Some(Bench::Alchemy));
        assert_eq!(Bench::of(7), Some(Bench::SmithingArmor));
        assert_eq!(Bench::of(0), None);
        let t = CraftTexts::default();
        assert_eq!(t.quality(0, true), None);
        assert_eq!(t.quality(1, true), Some("Fine"));
        assert_eq!(t.quality(6, false), Some("Legendary"));
        assert_eq!(t.quality(40, false), Some("Legendary"));
        assert_eq!(
            (t.soul(0), t.soul(1), t.soul(5)),
            (None, Some("Petty"), Some("Grand"))
        );
    }

    struct Db(HashMap<GlobalFormId, Form>);

    impl ActorRecords for Db {
        fn form(&self, id: GlobalFormId) -> Option<Form> {
            self.0.get(&id).cloned()
        }
    }

    /// An improved sword hits harder by the quality's bonus (rounded),
    /// an improved cuirass counts the body's double bonus and a helmet
    /// the single one (rounded up); a sword enchanted at play is its
    /// base with the enchantment and the charge made.
    #[test]
    fn made_records_add_the_bonus_and_the_enchantment() {
        use sky_world::actors::{ArmorInfo, WeaponInfo};
        const SWORD: GlobalFormId = GlobalFormId(1);
        const CUIRASS: GlobalFormId = GlobalFormId(2);
        const HELMET: GlobalFormId = GlobalFormId(3);
        const MADE: GlobalFormId = GlobalFormId(4);
        const ENCH: GlobalFormId = GlobalFormId(5);
        let armor = |slots, rating| {
            Form::Armor(ArmorInfo {
                slots,
                rating,
                ..ArmorInfo::default()
            })
        };
        let db = Db(HashMap::from([
            (
                SWORD,
                Form::Weapon(WeaponInfo {
                    damage: 7,
                    ..WeaponInfo::default()
                }),
            ),
            (CUIRASS, armor(BODY_SLOT, 2500)),
            (HELMET, armor(1 << 1, 1500)),
        ]));
        let made = CreatedItem {
            id: MADE,
            base: SWORD,
            enchantment: ENCH,
            charge: 1500,
            name: String::new(),
            value: 0,
        };
        let tempered = BTreeMap::from([(SWORD, 1), (CUIRASS, 1), (HELMET, 1)]);
        let r = MadeRecords::of(&db, vec![made], tempered);
        // Fine: 3.6 - 1.6 = 2 on the body, 1 elsewhere.
        let Some(Form::Weapon(w)) = r.form(SWORD) else {
            panic!("a weapon")
        };
        assert_eq!(w.damage, 8);
        let Some(Form::Armor(a)) = r.form(CUIRASS) else {
            panic!("armor")
        };
        assert_eq!(a.rating, 2700);
        let Some(Form::Armor(a)) = r.form(HELMET) else {
            panic!("armor")
        };
        assert_eq!(a.rating, 1600);
        let Some(Form::Weapon(w)) = r.form(MADE) else {
            panic!("a weapon")
        };
        assert_eq!((w.enchantment, w.charge, w.damage), (Some(ENCH), 1500, 7));
        assert!(r.form(GlobalFormId(9)).is_none());
    }

    /// Two of one sword, a Legendary one and a Fine one, held one in each
    /// hand: the right hand holds the best, the left the second best.
    #[test]
    fn with_a_sword_in_each_hand_the_left_holds_the_second_best() {
        use sky_runtime::inventory::Inventory;
        use sky_world::actors::WeaponInfo;
        const SWORD: GlobalFormId = GlobalFormId(1);
        let db = Db(HashMap::from([(
            SWORD,
            Form::Weapon(WeaponInfo {
                animation_type: 1,
                damage: 7,
                ..WeaponInfo::default()
            }),
        )]));
        let r = MadeRecords::of(&db, Vec::new(), BTreeMap::from([(SWORD, 6)]))
            .with_second(BTreeMap::from([(SWORD, 1)]));
        let inv = Inventory {
            items: BTreeMap::from([(SWORD, 2)]),
            equipped: [SWORD].into_iter().collect(),
            stolen: Default::default(),
            tempered: BTreeMap::from([(SWORD, 6)]),
            hands: [Some(SWORD), Some(SWORD)],
        };
        let g = crate::inventory::gear_of(&r, &inv);
        // A weapon gets half of 3.6 × quality − 1.6: 10 at Legendary, 1
        // at Fine.
        assert_eq!(g.weapon.map(|w| w.info.damage), Some(17));
        assert_eq!(g.left.map(|w| w.info.damage), Some(8));
        // One in hand, the other carried: the one held is the best.
        let mut one = inv.clone();
        one.hands = [None, Some(SWORD)];
        let g = crate::inventory::gear_of(&r, &one);
        assert_eq!(g.weapon.map(|w| w.info.damage), Some(17));
        assert!(g.left.is_none());
    }
}
