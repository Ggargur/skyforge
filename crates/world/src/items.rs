//! Items: what a form is when carried (its kind, value, weight, damage
//! and armor rating), what a container or an NPC starts with, and
//! leveled item lists rolled into items.
//!
//! # Kinds (UESP "Skyrim Mod:Mod File Format")
//!
//! `WEAP`, `ARMO`, `AMMO`, `ALCH` (a poison with `ENIT` flag `0x20000`,
//! food with `0x2`), `INGR`, `BOOK`, `SCRL`, `KEYM`, `MISC`, `SLGM` and
//! `LIGH` with the "can be carried" flag (`DATA` flag `0x2`) are items;
//! any other form is not ([`World::item_info`] says `None`).
//!
//! # Leveled lists (UESP "Skyrim:Leveled Lists")
//!
//! A `CNTO` entry of a leveled list (`LVLI`) is rolled into items with
//! [`resolve_items`]:
//!
//! - The list gives nothing with its chance none (`LVLD`, percent).
//! - Otherwise it gives the entries at or below the level asked for:
//!   with "Use All" ([`LVL_USE_ALL`]) every one, else one picked from
//!   those of the highest such level, or from all of them with
//!   "Calculate from all levels <= PC's level" ([`LVL_FROM_ALL_LEVELS`]).
//! - Each entry gives its own count times the count asked for, and a
//!   nested list is rolled the same way.
//! - With "Calculate for each item in count" ([`LVL_EACH_ITEM`]) a count
//!   of `n` rolls the list `n` times, one item each time.
//!
//! The rolls are not random: each is a hash of the seed, the list and
//! the roll, so the same seed always gives the same items. A container
//! is rolled once, with a seed kept in the save (`sky-runtime`), so it
//! holds the same things after a load. With the seed and level an NPC's
//! appearance is assembled with (the reference's level, see
//! [`crate::leveling`], and the
//! reference id), an NPC's inventory gives the very weapon and armor it
//! is drawn with.
//!
//! TODO(unverified): a list with no entry at or below the level gives
//! its lowest level's entries (as [`crate::actors::pick_leveled`] does
//! for actors) rather than nothing; the global that may stand for a
//! list's chance none (`LVLG`) is read into [`LeveledItems`] but only
//! the runtime, which knows the globals' values, applies it.

use std::collections::{BTreeMap, HashMap};

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_records::lists::{LVL_FROM_ALL_LEVELS, LVL_USE_ALL};
use sky_records::{
    Alch, Ammo, Armo, Book, BookTeaches, Cont, FormRef, Ingr, Keym, Ligh, Lvli, Misc, RecordView,
    Scrl, Slgm, Weap,
};

use crate::World;
use crate::actors::{ActorRecords, Form, mix, template_source};

/// `LVLF` flag: a count of `n` rolls the list `n` times (UESP "Calculate
/// for each item in count").
pub const LVL_EACH_ITEM: u8 = 0x02;

/// What happens to an item that is heard ([`World::item_sound`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemSound {
    PickUp,
    PutDown,
    /// Eaten, drunk or put on a weapon.
    Use,
}

/// `ALCH` `ENIT` flags (UESP).
pub const ALCH_FOOD: u32 = 0x0000_0002;
pub const ALCH_POISON: u32 = 0x0002_0000;

/// `LIGH` `DATA` flag: the light can be carried (a torch).
pub const LIGH_CARRIED: u32 = 0x0000_0002;

/// `WEAP` `DNAM` flag: not playable (creature weapons).
pub const WEAP_NON_PLAYABLE: u16 = 0x0080;

/// `ARMO` record flag: not playable (skins, creature armor).
pub const ARMO_NON_PLAYABLE: u32 = 0x0000_0004;

/// Nested lists followed at most.
const MAX_DEPTH: usize = 16;

/// Items one roll gives at most (huge counts stop here).
pub const MAX_ROLLED: u32 = 100_000;

/// Lists and forms one roll looks at at most (each a record read): what
/// bounds a fan-out of lists.
pub const MAX_VISITS: u32 = 10_000;

/// What kind of item a form is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemType {
    Weapon,
    Armor,
    Ammo,
    Potion,
    Poison,
    Food,
    Ingredient,
    Book,
    Scroll,
    Key,
    Misc,
    SoulGem,
    /// A torch.
    Light,
}

/// An item, as the inventory shows and weighs it.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemInfo {
    pub kind: ItemType,
    pub value: i32,
    pub weight: f32,
    /// Base damage (a weapon's, an arrow's).
    pub damage: Option<f32>,
    /// Armor rating (`DNAM` / 100).
    pub armor: Option<f32>,
    /// Apparel: `BOD2`'s armor type (0 light, 1 heavy, 2 clothing).
    pub armor_type: Option<u32>,
    /// The player may carry and use it (creature weapons and skins may
    /// not).
    pub playable: bool,
    /// `EDID`.
    pub edid: String,
    /// Weapons and apparel: `EITM`, the enchantment it carries.
    pub enchantment: Option<GlobalFormId>,
    /// Weapons and apparel: `EAMT`, the charge it holds.
    pub charge: u16,
    /// `KWDA`: its keywords (weapons, apparel, ingredients, soul gems).
    pub keywords: Vec<GlobalFormId>,
}

/// What reading a book teaches the first time ([`World::book_info`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookLesson {
    Nothing,
    /// One level in the skill with this actor value index.
    Skill(u32),
    /// The spell (a spell tome).
    Spell(GlobalFormId),
}

/// A book as reading it sees it (`BOOK`).
#[derive(Debug, Clone, PartialEq)]
pub struct BookInfo {
    pub teaches: BookLesson,
    /// `DATA` flag: it cannot be taken, only read where it lies.
    pub cant_be_taken: bool,
    /// `INAM`: the static drawn while it is read.
    pub inventory_art: Option<GlobalFormId>,
    /// The load-order position of the winning record's plugin: the
    /// string tables its texts are ids into.
    pub plugin: usize,
    /// `DESC`: the text, in the book markup.
    pub text: Option<sky_records::LString<'static>>,
    /// `CNAM`: the item card's description.
    pub description: Option<sky_records::LString<'static>>,
}

/// What a container starts with.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ContainerInfo {
    /// `CNTO`: item or leveled list and count, in file order.
    pub items: Vec<(GlobalFormId, i32)>,
    /// Its contents come back when its cell resets.
    pub respawns: bool,
}

/// A leveled item list (`LVLI`), with the counts of its entries.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LeveledItems {
    pub flags: u8,
    pub chance_none: u8,
    /// `LVLG`: a global whose value stands for the chance none.
    pub chance_none_global: Option<GlobalFormId>,
    /// `(level, form, count)` in file order.
    pub entries: Vec<(u16, GlobalFormId, u16)>,
}

impl World<'_> {
    /// The item `id` is; `None` when it is no item (or a light that
    /// cannot be carried). Decodes the record: for a menu or a pickup,
    /// not every frame.
    pub fn item_info(&self, id: GlobalFormId) -> Option<ItemInfo> {
        let order = self.load_order();
        self.with_record(id, |info, body| {
            let loc = info.localized;
            let flags = info.flags;
            let res = |f: FormRef| {
                f.resolve(order, info.plugin)
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            };
            let kw = |k: &sky_records::Keywords| k.forms.iter().filter_map(|f| res(*f)).collect();
            let vw = |v: i64, w: f32, kind: ItemType| ItemInfo {
                kind,
                value: v.clamp(i32::MIN.into(), i32::MAX.into()) as i32,
                weight: w,
                damage: None,
                armor: None,
                armor_type: None,
                playable: true,
                edid: String::new(),
                enchantment: None,
                charge: 0,
                keywords: Vec::new(),
            };
            let item = match &info.signature.0 {
                b"WEAP" => {
                    let w = Weap::decode(body, loc).ok()?;
                    let d = w.data.unwrap_or_default();
                    ItemInfo {
                        damage: Some(f32::from(d.damage)),
                        playable: w.stats.is_none_or(|s| s.flags & WEAP_NON_PLAYABLE == 0),
                        enchantment: w.enchantment.and_then(res),
                        charge: w.enchantment_amount.unwrap_or(0),
                        keywords: kw(&w.keywords),
                        edid: w.edid.into_owned(),
                        ..vw(d.value.into(), d.weight, ItemType::Weapon)
                    }
                }
                b"ARMO" => {
                    let a = Armo::decode(body, loc).ok()?;
                    let d = a.data.map_or((0, 0.0), |d| (d.value, d.weight));
                    ItemInfo {
                        armor: Some(a.armor_rating.unwrap_or(0) as f32 / 100.0),
                        armor_type: a.body.map(|b| b.armor_type),
                        playable: flags & ARMO_NON_PLAYABLE == 0,
                        enchantment: a.enchantment.and_then(res),
                        charge: a.enchantment_amount.unwrap_or(0),
                        keywords: kw(&a.keywords),
                        edid: a.edid.into_owned(),
                        ..vw(d.0.into(), d.1, ItemType::Armor)
                    }
                }
                b"AMMO" => {
                    let a = Ammo::decode(body, loc).ok()?;
                    let d = a.data?;
                    ItemInfo {
                        damage: Some(d.damage),
                        playable: d.flags & sky_records::ranged::AMMO_NON_PLAYABLE == 0,
                        edid: a.edid.into_owned(),
                        ..vw(d.value.into(), d.weight.unwrap_or(0.0), ItemType::Ammo)
                    }
                }
                b"ALCH" => {
                    let a = Alch::decode(body, loc).ok()?;
                    let d = a.data.unwrap_or_default();
                    let kind = if d.flags & ALCH_POISON != 0 {
                        ItemType::Poison
                    } else if d.flags & ALCH_FOOD != 0 {
                        ItemType::Food
                    } else {
                        ItemType::Potion
                    };
                    ItemInfo {
                        edid: a.edid.into_owned(),
                        ..vw(d.value.into(), a.weight.unwrap_or(0.0), kind)
                    }
                }
                b"INGR" => {
                    let i = Ingr::decode(body, loc).ok()?;
                    let d = i.data.map_or((0, 0.0), |d| (d.value, d.weight));
                    ItemInfo {
                        keywords: kw(&i.keywords),
                        edid: i.edid.into_owned(),
                        ..vw(d.0.into(), d.1, ItemType::Ingredient)
                    }
                }
                b"BOOK" => {
                    let b = Book::decode(body, loc).ok()?;
                    let d = b.data.unwrap_or_default();
                    ItemInfo {
                        edid: b.edid.into_owned(),
                        ..vw(d.value.into(), d.weight, ItemType::Book)
                    }
                }
                b"SCRL" => {
                    let s = Scrl::decode(body, loc).ok()?;
                    let d = s.item.map_or((0, 0.0), |d| (d.value, d.weight));
                    ItemInfo {
                        edid: s.edid.into_owned(),
                        ..vw(d.0.into(), d.1, ItemType::Scroll)
                    }
                }
                b"KEYM" => {
                    let k = Keym::decode(body, loc).ok()?;
                    let d = k.data.map_or((0, 0.0), |d| (d.value, d.weight));
                    ItemInfo {
                        edid: k.edid.into_owned(),
                        ..vw(d.0.into(), d.1, ItemType::Key)
                    }
                }
                b"MISC" => {
                    let m = Misc::decode(body, loc).ok()?;
                    let d = m.data.map_or((0, 0.0), |d| (d.value, d.weight));
                    ItemInfo {
                        edid: m.edid.into_owned(),
                        ..vw(d.0.into(), d.1, ItemType::Misc)
                    }
                }
                b"SLGM" => {
                    let g = Slgm::decode(body, loc).ok()?;
                    let d = g.data.map_or((0, 0.0), |d| (d.value, d.weight));
                    ItemInfo {
                        keywords: kw(&g.keywords),
                        edid: g.edid.into_owned(),
                        ..vw(d.0.into(), d.1, ItemType::SoulGem)
                    }
                }
                b"LIGH" => {
                    let l = Ligh::decode(body, loc).ok()?;
                    let d = l.data?;
                    if d.flags & LIGH_CARRIED == 0 {
                        return None;
                    }
                    ItemInfo {
                        edid: l.edid.into_owned(),
                        ..vw(d.value.into(), d.weight, ItemType::Light)
                    }
                }
                _ => return None,
            };
            Some(item)
        })?
        .ok()
        .flatten()
    }

    /// The normalised model an item (or any base) shows as when it lies
    /// in the world (an armor's ground model).
    pub fn world_model_of(&self, id: GlobalFormId) -> Option<String> {
        self.with_record(id, |_, body| {
            sky_records::world_model(body)
                .ok()
                .flatten()
                .map(|m| crate::normalize_model_path(&m))
        })?
        .ok()
        .flatten()
        .filter(|m| !m.is_empty())
    }

    /// What the item `id` sounds like when `act` happens to it: its own
    /// `YNAM` (picked up) or `ZNAM` (put down), else the default object for
    /// its record (`DOBJ` `PUSW`/`PDSW` weapons, `PUSA`/`PDSA` armor,
    /// `PUSB`/`PDSB` books, `PUSI`/`PDSI` ingredients, `PUSG`/`PDSG` the
    /// rest; CK wiki "DefaultObjectManager Script" names them). Eaten or
    /// drunk, an `ALCH`'s use sound (`ENIT`, xEdit "Sound - Consume"; CK
    /// wiki "Potion"). None for what is no item.
    pub fn item_sound(&self, id: GlobalFormId, act: ItemSound) -> Option<GlobalFormId> {
        const ITEMS: [&[u8; 4]; 12] = [
            b"ALCH", b"AMMO", b"APPA", b"ARMO", b"BOOK", b"INGR", b"KEYM", b"LIGH", b"MISC",
            b"SCRL", b"SLGM", b"WEAP",
        ];
        let (signature, own) = self
            .with_record(id, |info, body| {
                let signature = info.signature.0;
                let raw = Subrecords::new(body.data())
                    .filter_map(Result::ok)
                    .find_map(|s| {
                        let v = match act {
                            ItemSound::PickUp if s.signature.0 == *b"YNAM" => s.data.get(..4),
                            ItemSound::PutDown if s.signature.0 == *b"ZNAM" => s.data.get(..4),
                            // Value, flags, addiction, its chance, the sound.
                            ItemSound::Use
                                if s.signature.0 == *b"ENIT" && signature == *b"ALCH" =>
                            {
                                s.data.get(16..20)
                            }
                            _ => None,
                        };
                        Some(u32::from_le_bytes(v?.try_into().ok()?))
                    });
                let own = raw
                    .filter(|&raw| raw != 0)
                    .and_then(|raw| self.load_order().resolve(info.plugin, raw).ok());
                (signature, own)
            })?
            .ok()?;
        if !ITEMS.contains(&&signature) {
            return None;
        }
        let up = match act {
            ItemSound::PickUp => true,
            ItemSound::PutDown => false,
            ItemSound::Use => return own,
        };
        let kind = match &signature {
            b"WEAP" => b'W',
            b"ARMO" => b'A',
            b"BOOK" => b'B',
            b"INGR" => b'I',
            _ => b'G',
        };
        let head = if up { *b"PUS" } else { *b"PDS" };
        own.or_else(|| self.default_object([head[0], head[1], head[2], kind]))
    }

    /// Whether `id` is a spell tome. It cannot be read (CK wiki "Book"),
    /// so activating one picks it up.
    pub fn is_spell_tome(&self, id: GlobalFormId) -> bool {
        let info = self.book_info(id);
        info.is_some_and(|b| matches!(b.teaches, BookLesson::Spell(_)))
    }

    /// What reading the book `id` does and what it shows; None when it is
    /// no `BOOK`.
    pub fn book_info(&self, id: GlobalFormId) -> Option<BookInfo> {
        self.with_record(id, |info, body| {
            if info.signature.0 != *b"BOOK" {
                return None;
            }
            let b = Book::decode(body, info.localized).ok()?;
            let res = |f: FormRef| {
                (!f.is_null())
                    .then(|| self.load_order().resolve(info.plugin, f.raw()).ok())
                    .flatten()
            };
            let d = b.data.unwrap_or_default();
            let teaches = match d.teaches() {
                BookTeaches::Nothing => BookLesson::Nothing,
                BookTeaches::Skill(av) => BookLesson::Skill(av),
                BookTeaches::Spell(f) => res(f).map_or(BookLesson::Nothing, BookLesson::Spell),
            };
            let owned = |s: sky_records::LString<'_>| match s {
                sky_records::LString::Inline(t) => {
                    sky_records::LString::Inline(t.into_owned().into())
                }
                sky_records::LString::Id { id, table } => sky_records::LString::Id { id, table },
            };
            Some(BookInfo {
                teaches,
                cant_be_taken: d.cant_be_taken(),
                inventory_art: b.inventory_art.and_then(res),
                plugin: info.plugin,
                text: b.text.map(owned),
                description: b.description.map(owned),
            })
        })?
        .ok()
        .flatten()
    }

    /// What container base `id` starts with; `None` when it is no
    /// `CONT`.
    pub fn container_info(&self, id: GlobalFormId) -> Option<ContainerInfo> {
        self.with_record(id, |info, body| {
            if info.signature.0 != *b"CONT" {
                return None;
            }
            let c = Cont::decode(body, info.localized).ok()?;
            let res = |f: FormRef| {
                (!f.is_null())
                    .then(|| self.load_order().resolve(info.plugin, f.raw()).ok())
                    .flatten()
            };
            Some(ContainerInfo {
                items: c
                    .items
                    .iter()
                    .filter_map(|&(f, n)| Some((res(f)?, n)))
                    .collect(),
                respawns: c.flags.unwrap_or(0) & sky_records::items::CONT_RESPAWNS != 0,
            })
        })?
        .ok()
        .flatten()
    }

    /// The leveled item list `id`; `None` when it is no `LVLI`.
    pub fn leveled_items(&self, id: GlobalFormId) -> Option<LeveledItems> {
        self.with_record(id, |info, body| {
            if info.signature.0 != *b"LVLI" {
                return None;
            }
            let l = Lvli::decode(body, info.localized).ok()?;
            Some(LeveledItems {
                flags: l.flags.unwrap_or(0),
                chance_none: l.chance_none.unwrap_or(0),
                chance_none_global: l
                    .chance_none_global
                    .and_then(|g| g.resolve(self.load_order(), info.plugin).ok())
                    .filter(|g| *g != GlobalFormId::NULL),
                entries: l
                    .entries
                    .iter()
                    .filter(|e| !e.form.is_null())
                    .filter_map(|e| {
                        let f = self.load_order().resolve(info.plugin, e.form.raw()).ok()?;
                        Some((e.level, f, e.count))
                    })
                    .collect(),
            })
        })?
        .ok()
        .flatten()
    }

    /// What the default outfit of `reference` (of base `base`) holds, one
    /// of each, as [`World::npc_items`] rolls it.
    pub fn npc_outfit(&self, base: GlobalFormId, reference: GlobalFormId) -> Vec<GlobalFormId> {
        self.record_outfit_items(base, reference)
            .into_iter()
            .map(|(f, _)| f)
            .collect()
    }

    /// [`World::npc_outfit`] with how many of each.
    pub fn record_outfit_items(
        &self,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Vec<(GlobalFormId, u32)> {
        let flags = sky_records::actors::template_flags::INVENTORY;
        let Ok((_, npc)) = template_source(self, base, flags, reference.0) else {
            return Vec::new();
        };
        npc.outfit
            .and_then(|o| self.outfit_items(o, reference))
            .unwrap_or_default()
    }

    /// What the outfit `outfit` (`OTFT`) gives `reference`, its leveled
    /// items rolled at the reference's level and seed. None: no outfit.
    pub fn outfit_items(
        &self,
        outfit: GlobalFormId,
        reference: GlobalFormId,
    ) -> Option<Vec<(GlobalFormId, u32)>> {
        let Some(Form::Outfit(list)) = self.form(outfit) else {
            return None;
        };
        let entries: Vec<_> = list.into_iter().map(|i| (i, 1)).collect();
        Some(resolve_items(
            &|id| self.leveled_items(id),
            &entries,
            self.pick_level(reference.0),
            reference.0,
        ))
    }

    /// [`World::npc_items`] without the outfit's: the `CNTO` alone.
    pub fn npc_carried(
        &self,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Vec<(GlobalFormId, u32)> {
        let flags = sky_records::actors::template_flags::INVENTORY;
        let Ok((_, npc)) = template_source(self, base, flags, reference.0) else {
            return Vec::new();
        };
        resolve_items(
            &|id| self.leveled_items(id),
            &npc.inventory,
            self.pick_level(reference.0),
            reference.0,
        )
    }

    /// What an NPC with base `base` placed as `reference` carries: the
    /// items of its outfit, then its `CNTO`, from the NPC its template
    /// chain gives for the inventory, rolled as its appearance is (see
    /// the module docs). Sorted by form. Empty when `base` is no NPC.
    pub fn npc_items(
        &self,
        base: GlobalFormId,
        reference: GlobalFormId,
    ) -> Vec<(GlobalFormId, u32)> {
        let Ok((_, npc)) = template_source(
            self,
            base,
            sky_records::actors::template_flags::INVENTORY,
            reference.0,
        ) else {
            return Vec::new();
        };
        let mut entries: Vec<(GlobalFormId, i32)> = Vec::new();
        if let Some(Form::Outfit(list)) = npc.outfit.and_then(|o| self.form(o)) {
            entries.extend(list.into_iter().map(|i| (i, 1)));
        }
        entries.extend(npc.inventory.iter().copied());
        resolve_items(
            &|id| self.leveled_items(id),
            &entries,
            self.pick_level(reference.0),
            reference.0,
        )
    }
}

/// Rolls `entries` (item or leveled list, count) into items at `level`
/// with `seed` (see the module docs); `leveled` gives a list by id
/// (`None`: the form is an item). Entries of no count or less are
/// skipped. Sorted by form, one count each.
///
/// The work is bounded whatever the lists hold: a list met again inside
/// itself (directly or through others) gives nothing there, at most
/// [`MAX_VISITS`] lists and forms are looked at and [`MAX_ROLLED`] items
/// given.
pub fn resolve_items(
    leveled: &impl Fn(GlobalFormId) -> Option<LeveledItems>,
    entries: &[(GlobalFormId, i32)],
    level: u16,
    seed: u64,
) -> Vec<(GlobalFormId, u32)> {
    let mut r = Roller {
        leveled,
        level,
        seed,
        items: MAX_ROLLED,
        visits: MAX_VISITS,
        path: Vec::new(),
        seen: HashMap::new(),
        out: BTreeMap::new(),
    };
    for &(id, count) in entries {
        if let Ok(n) = u32::try_from(count)
            && n > 0
        {
            r.roll(id, n);
        }
    }
    r.out.into_iter().collect()
}

/// One [`resolve_items`].
struct Roller<'a, F> {
    leveled: &'a F,
    level: u16,
    seed: u64,
    /// Items still to give.
    items: u32,
    /// Lists and forms still to look at.
    visits: u32,
    /// The lists being rolled, outermost first.
    path: Vec<GlobalFormId>,
    /// How often each list was rolled so far: a list met again rolls
    /// anew (the first time hashes as the actors' appearance does).
    seen: HashMap<GlobalFormId, u64>,
    out: BTreeMap<GlobalFormId, u32>,
}

impl<F: Fn(GlobalFormId) -> Option<LeveledItems>> Roller<'_, F> {
    fn roll(&mut self, id: GlobalFormId, count: u32) {
        if self.path.len() >= MAX_DEPTH
            || self.items == 0
            || self.visits == 0
            || self.path.contains(&id)
        {
            return;
        }
        self.visits -= 1;
        let Some(list) = (self.leveled)(id) else {
            let n = count.min(self.items);
            self.items -= n;
            *self.out.entry(id).or_insert(0) += n;
            return;
        };
        let Some(lowest) = list.entries.iter().map(|e| e.0).min() else {
            return;
        };
        let (rolls, each) = if list.flags & LVL_EACH_ITEM != 0 {
            (count.min(self.items), 1)
        } else {
            (1, count)
        };
        let level = self.level;
        let top = list
            .entries
            .iter()
            .map(|e| e.0)
            .filter(|&l| l <= level)
            .max();
        let cap = top.map_or(lowest, |_| level);
        let eligible: Vec<(GlobalFormId, u16)> = list
            .entries
            .iter()
            .filter(|&&(l, _, _)| match top {
                None => l == lowest,
                Some(_) if list.flags & LVL_FROM_ALL_LEVELS != 0 => l <= level,
                Some(t) => l == t,
            })
            .map(|&(_, f, n)| (f, n))
            .collect();
        let time = self.seen.entry(id).or_insert(0);
        let again = *time << 32;
        *time += 1;
        self.path.push(id);
        for r in 0..rolls {
            if self.visits == 0 || self.items == 0 {
                break;
            }
            // Roll 0 of a list's first time hashes as the actors'
            // appearance does.
            let salt = (u64::from(r) ^ again).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let chance = mix(self.seed ^ id.0.rotate_left(17) ^ salt);
            if (chance % 100) < u64::from(list.chance_none) {
                continue;
            }
            if list.flags & LVL_USE_ALL != 0 {
                for &(l, entry, n) in &list.entries {
                    if l <= cap {
                        self.roll(entry, u32::from(n.max(1)).saturating_mul(each));
                    }
                }
                continue;
            }
            let pick = mix(self.seed ^ id.0 ^ salt) % (eligible.len() as u64).max(1);
            if let Some(&(entry, n)) = eligible.get(pick as usize) {
                self.roll(entry, u32::from(n.max(1)).saturating_mul(each));
            }
        }
        self.path.pop();
    }
}

#[cfg(test)]
#[path = "items_tests.rs"]
mod tests;
