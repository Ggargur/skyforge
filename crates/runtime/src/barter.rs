//! Barter: vendors, what they buy, prices, trades, restocking, and the
//! Speech experience a trade gives.
//!
//! Sources: UESP "Skyrim:Speech" (prices), "Skyrim:Leveling" (skill
//! experience), "Skyrim:Merchants" and "Skyrim:Fence"; the xEdit `FACT`
//! definitions; the Creation Kit wiki (`Actor.ShowBarterMenu`).
//!
//! # Vendors
//!
//! An actor trades through a faction it belongs to that has the vendor
//! flag (`FACT` `DATA` 0x4000): the faction's merchant chest (`VENC`, a
//! placed container) holds what the vendor sells, and the gold in it is
//! the vendor's gold. What the vendor buys: items with a keyword in the
//! faction's `VEND` form list (with `VENV`'s "not in list", items with
//! none of them); stolen items only when it buys stolen goods (the
//! fences). Gold itself is not traded. TODO(unverified): what the
//! vendor sells is the whole chest, whatever the list says, and an
//! actor in several vendor factions trades through the first that has
//! a chest.
//!
//! # Prices
//!
//! ```text
//! factor = fBarterMax - (fBarterMax - fBarterMin) × min(Speech, 100) / 100
//! buy    = max(factor × Mod Buy Prices, 1.05)
//! sell   = min(Mod Sell Prices / factor, 1.0)
//! ```
//!
//! `Mod Buy Prices` and `Mod Sell Prices` are the player's perk entry
//! points, from 1 (the vendor on the second tab: Allure's sex check). A
//! line costs `round(value × buy)` each (at least 1) and fetches
//! `round(value × sell)` each, as the barter menu shows them. TODO: the
//! Fortify Barter effects are not applied.
//!
//! # Trades
//!
//! Buying moves the items from the chest to the player and the price in
//! gold the other way; the player must have it. Selling moves them from
//! the player to the chest and the price back, but never more gold than
//! the vendor has: the menu warns first (a "raw deal"). Stolen items stay
//! stolen. TODO(unverified): whether items bought back from a fence stay
//! stolen.
//!
//! # Restocking
//!
//! A chest is filled from its record when the vendor first trades. Once
//! `iDaysToRespawnVendor` game days (2) have passed since, the next trade
//! empties it and fills it anew, rolled with a new seed; what the player
//! sold is gone with it.
//!
//! # Speech
//!
//! A trade gives the player Speech experience: base XP the items' base
//! value (UESP: Speech uses the base value, not the price), times the
//! skill's `Skill Use Mult`, plus its `Skill Use Offset` (`AVIF` `AVSK`).
//! The skill goes up when the experience reaches `Skill Improve Mult ×
//! level^fSkillUseCurve + Skill Improve Offset`, the rest carried over,
//! up to 100. TODO(unverified): the base XP per trade; the player's level
//! does not follow its skills yet (#156).
//!
//! # Bounds
//!
//! Requests from scripts wait in a queue of [`MAX_REQUESTS`]; at most
//! [`MAX_RESTOCKS`] chests remember when they were filled; a trade's
//! experience raises a skill at most [`MAX_SKILL_UPS`] times.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_records::social::FACT_VENDOR;
use sky_records::{Fact, RecordView};
use sky_world::settings::SkillLearning;

use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// `ShowBarterMenu` requests waiting for the game, at most.
pub const MAX_REQUESTS: usize = 16;
/// Chests whose fill time is kept, at most.
pub const MAX_RESTOCKS: usize = 4096;
/// Skill increases from one award of experience, at most.
pub const MAX_SKILL_UPS: u32 = 100;
/// The highest a skill goes by use.
pub const MAX_SKILL: f32 = 100.0;
/// Speech's actor value name.
pub const SPEECH: &str = "speechcraft";
/// The cheapest a vendor sells: this × the value.
const MIN_BUY: f32 = 1.05;
/// The dearest a vendor buys: this × the value.
const MAX_SELL: f32 = 1.0;

/// A vendor faction's trade data (`FACT`).
#[derive(Debug, Clone, PartialEq)]
pub struct VendorFaction {
    pub faction: GlobalFormId,
    /// `VENC`: the merchant chest.
    pub chest: Option<GlobalFormId>,
    /// `VEND`: the form list of keywords.
    pub list: Option<GlobalFormId>,
    pub buys_stolen: bool,
    /// The list names what it does not trade in.
    pub not_in_list: bool,
}

/// An actor that trades, through its vendor faction.
#[derive(Debug, Clone, PartialEq)]
pub struct Vendor {
    pub actor: GlobalFormId,
    pub faction: Arc<VendorFaction>,
}

impl Vendor {
    /// The merchant chest.
    pub fn chest(&self) -> Option<GlobalFormId> {
        self.faction.chest
    }
}

/// What prices are, as multipliers of an item's value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarterPrices {
    /// What the player pays.
    pub buy: f32,
    /// What the player gets.
    pub sell: f32,
}

impl BarterPrices {
    /// One item of `value` bought.
    pub fn buy_price(&self, value: i32) -> u32 {
        ((value.max(0) as f32 * self.buy).round() as u32).max(1)
    }

    /// One item of `value` sold.
    pub fn sell_price(&self, value: i32) -> u32 {
        (value.max(0) as f32 * self.sell).round() as u32
    }
}

/// What a trade came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trade {
    /// `count` items for `gold`.
    Done { count: u32, gold: u32 },
    /// The player cannot pay for one.
    TooDear,
    /// The vendor does not buy it.
    Refused,
    /// No such item to trade, or no chest.
    Nothing,
}

/// The game settings barter reads, once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarterSettings {
    pub barter_min: f32,
    pub barter_max: f32,
    pub days_to_respawn: f32,
    pub skill_use_curve: f32,
    pub speech: SkillLearning,
}

impl Default for BarterSettings {
    /// The vanilla values (UESP).
    fn default() -> Self {
        BarterSettings {
            barter_min: 2.0,
            barter_max: 3.3,
            days_to_respawn: 2.0,
            skill_use_curve: 1.95,
            speech: SkillLearning {
                use_mult: 0.36,
                use_offset: 0.0,
                improve_mult: 2.0,
                improve_offset: 0.0,
            },
        }
    }
}

impl BarterSettings {
    pub fn from_world(world: &sky_world::World<'_>) -> BarterSettings {
        let d = BarterSettings::default();
        let raw = sky_world::settings::raw_settings(
            world,
            &[
                "fBarterMin",
                "fBarterMax",
                "iDaysToRespawnVendor",
                "fSkillUseCurve",
            ],
        );
        let float = |i: usize, d: f32| {
            raw[i]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite())
                .unwrap_or(d)
        };
        let speech = sky_world::settings::skill_learning(world, &["AVSpeechcraft", "Speechcraft"])
            .into_iter()
            .flatten()
            .next()
            .unwrap_or(d.speech);
        BarterSettings {
            barter_min: float(0, d.barter_min),
            barter_max: float(1, d.barter_max),
            days_to_respawn: raw[2]
                .map(|b| i32::from_le_bytes(b) as f32)
                .unwrap_or(d.days_to_respawn),
            skill_use_curve: float(3, d.skill_use_curve),
            speech,
        }
    }
}

/// A skill that went up.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillUp {
    /// The actor value name (`speechcraft`).
    pub skill: String,
    pub level: u32,
}

/// Saved barter state ([`crate::RuntimeSnapshot::barter`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BarterSnapshot {
    /// Chest and the game day it was last filled, by chest.
    pub restocked: Vec<(GlobalFormId, f64)>,
    /// The player's experience towards each skill's next level, by name.
    pub skill_xp: Vec<(String, f32)>,
}

#[derive(Debug, Default)]
pub(crate) struct BarterData {
    settings: Option<BarterSettings>,
    /// Learning values of the skills other than Speech, read once each.
    learning: HashMap<String, Option<SkillLearning>>,
    factions: HashMap<GlobalFormId, Option<Arc<VendorFaction>>>,
    /// Game day each chest was last filled (saved).
    pub(crate) restocked: BTreeMap<GlobalFormId, f64>,
    /// The player's skill experience (saved).
    pub(crate) skill_xp: BTreeMap<String, f32>,
    /// `ShowBarterMenu` actors, for the game; not saved.
    requests: VecDeque<GlobalFormId>,
    /// For the HUD; not saved.
    skill_ups: VecDeque<SkillUp>,
}

impl BarterData {
    /// What a save keeps (see [`BarterSnapshot`]).
    pub(crate) fn snapshot(&self) -> BarterSnapshot {
        BarterSnapshot {
            restocked: self.restocked.iter().map(|(&c, &d)| (c, d)).collect(),
            skill_xp: self.skill_xp.iter().map(|(k, &v)| (k.clone(), v)).collect(),
        }
    }
}

fn hash(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl State {
    /// The barter game settings (read from the load order once).
    pub fn barter_settings(&mut self) -> BarterSettings {
        if let Some(s) = self.barter.settings {
            return s;
        }
        let s = BarterSettings::from_world(&self.world);
        self.barter.settings = Some(s);
        s
    }

    /// Game days passed (the clock update registrations count on).
    fn game_days(&self) -> f64 {
        self.clock_game / 24.0
    }

    /// The trade data of faction `id`: None when it is no vendor faction.
    pub fn vendor_faction(&mut self, id: GlobalFormId) -> Option<Arc<VendorFaction>> {
        if let Some(f) = self.barter.factions.get(&id) {
            return f.clone();
        }
        let world = self.world.clone();
        let order = world.load_order();
        let def = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"FACT" {
                    return None;
                }
                let f = Fact::decode(body, info.localized).ok()?;
                if f.flags.unwrap_or(0) & FACT_VENDOR == 0 {
                    return None;
                }
                let res = |r: Option<sky_records::FormRef>| {
                    r?.resolve(order, info.plugin)
                        .ok()
                        .filter(|g| *g != GlobalFormId::NULL)
                };
                let v = f.vendor.unwrap_or_default();
                Some(Arc::new(VendorFaction {
                    faction: id,
                    chest: res(f.vendor_chest),
                    list: res(f.vendor_list),
                    buys_stolen: v.buys_stolen,
                    not_in_list: v.not_in_list,
                }))
            })
            .and_then(Result::ok)
            .flatten();
        if self.barter.factions.len() < crate::actors::MAX_ENTRIES {
            self.barter.factions.insert(id, def.clone());
        }
        def
    }

    /// Whom `actor` trades as (see the module docs); None for one in no
    /// vendor faction.
    pub fn vendor_of(&mut self, actor: GlobalFormId) -> Option<Vendor> {
        let mut first = None;
        for (faction, rank) in self.actor_factions(actor) {
            if rank < 0 {
                continue;
            }
            let Some(def) = self.vendor_faction(faction) else {
                continue;
            };
            if def.chest.is_some() {
                return Some(Vendor {
                    actor,
                    faction: def,
                });
            }
            first.get_or_insert(def);
        }
        first.map(|faction| Vendor { actor, faction })
    }

    /// Whether `vendor` buys `form`, stolen or not.
    pub fn vendor_buys(&mut self, vendor: &Vendor, form: GlobalFormId, stolen: bool) -> bool {
        let list = self.vendor_list(vendor);
        self.buys_with(vendor, list.as_deref(), form, stolen)
    }

    /// The keywords of `vendor`'s buy/sell list.
    fn vendor_list(&mut self, vendor: &Vendor) -> Option<Vec<GlobalFormId>> {
        vendor.faction.list.and_then(|l| self.form_list(l))
    }

    /// [`State::vendor_buys`] with the vendor's list read already.
    fn buys_with(
        &mut self,
        vendor: &Vendor,
        list: Option<&[GlobalFormId]>,
        form: GlobalFormId,
        stolen: bool,
    ) -> bool {
        if form == self.gold_form() || (stolen && !vendor.faction.buys_stolen) {
            return false;
        }
        if !self.item_info(form).is_some_and(|i| i.playable) {
            return false;
        }
        let in_list = list.is_some_and(|list| {
            let kws = self.keywords(form);
            kws.iter().any(|k| list.contains(k))
        });
        in_list != vendor.faction.not_in_list
    }

    /// The prices the player gets from `vendor` now.
    pub fn barter_prices(&mut self, vendor: &Vendor) -> BarterPrices {
        use sky_records::perk::entry_point as ep;
        let s = self.barter_settings();
        let player = self.player;
        let speech = self
            .av_get(player, SPEECH)
            .unwrap_or(15.0)
            .clamp(0.0, MAX_SKILL);
        let factor = (s.barter_max - (s.barter_max - s.barter_min) * speech / 100.0).max(0.01);
        // The entry points' second tab is the vendor (Allure's sex
        // conditions run on it in the vanilla data).
        let tabs = [Some(vendor.actor), None];
        let buy_mod = self.perk_value(player, ep::MOD_BUY_PRICES, 1.0, tabs);
        let sell_mod = self.perk_value(player, ep::MOD_SELL_PRICES, 1.0, tabs);
        BarterPrices {
            buy: (factor * buy_mod).max(MIN_BUY),
            sell: (sell_mod / factor).clamp(0.0, MAX_SELL),
        }
    }

    /// The gold in `vendor`'s chest.
    pub fn vendor_gold(&mut self, vendor: &Vendor) -> u32 {
        let gold = self.gold_form();
        vendor.chest().map_or(0, |c| self.item_count(c, gold))
    }

    /// The vendor's chest, filled from its record the first time and
    /// again once it is due (see the module docs). None without a chest.
    pub fn stock_vendor(&mut self, vendor: &Vendor) -> Option<GlobalFormId> {
        let chest = vendor.chest()?;
        let now = self.game_days();
        let days = f64::from(self.barter_settings().days_to_respawn.max(0.0));
        match self.barter.restocked.get(&chest) {
            Some(&at) if now - at >= days => {
                // Empty it and roll it anew, with the day in the seed.
                self.inventories.by_holder.remove(&chest);
                self.inventories.filled.remove(&chest);
                self.inventories.revision = crate::inventory::next_revision();
                let salt = hash(now.to_bits());
                self.fill_inventory_salted(chest, salt);
                self.barter.restocked.insert(chest, now);
            }
            Some(_) => self.fill_inventory(chest),
            None => {
                self.fill_inventory(chest);
                if self.barter.restocked.len() < MAX_RESTOCKS {
                    self.barter.restocked.insert(chest, now);
                }
            }
        }
        Some(chest)
    }

    /// The player buys `count` of `form` from `vendor`'s chest at
    /// `prices`: as many as there are and the player can pay for.
    pub fn buy_from(
        &mut self,
        vendor: &Vendor,
        prices: BarterPrices,
        form: GlobalFormId,
        count: u32,
    ) -> Trade {
        let Some(chest) = vendor.chest() else {
            return Trade::Nothing;
        };
        let Some(info) = self.item_info(form) else {
            return Trade::Nothing;
        };
        let gold = self.gold_form();
        let player = self.player;
        let each = prices.buy_price(info.value);
        let stock = self.item_count(chest, form);
        if stock == 0 || form == gold {
            return Trade::Nothing;
        }
        let n = count.min(stock).min(self.item_count(player, gold) / each);
        if n == 0 {
            return Trade::TooDear;
        }
        let moved = self.transfer(chest, player, form, n);
        let paid = self.transfer(player, chest, gold, moved * each);
        self.award_speech(info.value.max(0) as f32 * moved as f32);
        Trade::Done {
            count: moved,
            gold: paid,
        }
    }

    /// How many of the player's `form` `vendor` would buy: all of them
    /// for a fence, else those not stolen.
    pub fn sellable(&mut self, vendor: &Vendor, form: GlobalFormId) -> u32 {
        let inv = self.inventory(self.player);
        let list = self.vendor_list(vendor);
        self.sellable_in(vendor, list.as_deref(), &inv, form)
    }

    /// [`State::sellable`] for every item of the player's `vendor` buys
    /// any of, reading the inventory and the vendor's list once.
    pub fn sellable_items(&mut self, vendor: &Vendor) -> BTreeMap<GlobalFormId, u32> {
        let inv = self.inventory(self.player);
        let list = self.vendor_list(vendor);
        let mut out = BTreeMap::new();
        for &form in inv.items.keys() {
            let n = self.sellable_in(vendor, list.as_deref(), &inv, form);
            if n > 0 {
                out.insert(form, n);
            }
        }
        out
    }

    fn sellable_in(
        &mut self,
        vendor: &Vendor,
        list: Option<&[GlobalFormId]>,
        inv: &crate::inventory::Inventory,
        form: GlobalFormId,
    ) -> u32 {
        let have = inv.items.get(&form).copied().unwrap_or(0);
        let stolen = inv.stolen_count(form);
        let clean = have - stolen.min(have);
        let mut n = 0;
        if clean > 0 && self.buys_with(vendor, list, form, false) {
            n += clean;
        }
        if stolen > 0 && self.buys_with(vendor, list, form, true) {
            n += stolen.min(have);
        }
        n
    }

    /// The player sells `count` of `form` to `vendor` at `prices`; the
    /// vendor pays what gold it has.
    pub fn sell_to(
        &mut self,
        vendor: &Vendor,
        prices: BarterPrices,
        form: GlobalFormId,
        count: u32,
    ) -> Trade {
        let Some(chest) = vendor.chest() else {
            return Trade::Nothing;
        };
        let Some(info) = self.item_info(form) else {
            return Trade::Nothing;
        };
        let player = self.player;
        if self.item_count(player, form) == 0 {
            return Trade::Nothing;
        }
        let n = count.min(self.sellable(vendor, form));
        if n == 0 {
            return Trade::Refused;
        }
        let gold = self.gold_form();
        let moved = self.transfer(player, chest, form, n);
        let price = prices.sell_price(info.value).saturating_mul(moved);
        let paid = self.transfer(chest, player, gold, price);
        self.award_speech(info.value.max(0) as f32 * moved as f32);
        Trade::Done {
            count: moved,
            gold: paid,
        }
    }

    /// Speech experience for a trade of `base_xp` (see the module docs).
    fn award_speech(&mut self, base_xp: f32) {
        let player = self.player;
        self.advance_skill(player, SPEECH, base_xp);
    }

    /// Gives `actor` (only the player learns) experience in `skill` for
    /// a use worth `base_xp`; returns how many levels it went up.
    pub fn advance_skill(&mut self, actor: GlobalFormId, skill: &str, base_xp: f32) -> u32 {
        if actor != self.player || !base_xp.is_finite() || base_xp <= 0.0 {
            return 0;
        }
        let s = self.barter_settings();
        let Some(learn) = self.skill_learning(skill) else {
            return 0;
        };
        let gained = learn.use_mult * base_xp + learn.use_offset;
        if !gained.is_finite() || gained <= 0.0 {
            return 0;
        }
        let mut level = self.av_base(actor, skill).unwrap_or(15.0).max(0.0);
        let xp = self.barter.skill_xp.entry(skill.to_string()).or_insert(0.0);
        *xp = (*xp + gained).min(f32::MAX / 2.0);
        let mut ups = 0;
        while level < MAX_SKILL && ups < MAX_SKILL_UPS {
            let need = learn.improve_mult * level.powf(s.skill_use_curve) + learn.improve_offset;
            if !need.is_finite() || need <= 0.0 || *xp < need {
                break;
            }
            *xp -= need;
            level += 1.0;
            ups += 1;
        }
        if level >= MAX_SKILL {
            *xp = 0.0;
        }
        if ups > 0 {
            self.av_set_base(actor, skill, level);
            self.push_skill_up(SkillUp {
                skill: skill.to_string(),
                level: level as u32,
            });
        }
        ups
    }

    /// Queues `up` for the game to announce ([`crate::Runtime::take_skill_ups`]).
    pub(crate) fn push_skill_up(&mut self, up: SkillUp) {
        if self.barter.skill_ups.len() >= MAX_REQUESTS {
            self.barter.skill_ups.pop_front();
        }
        self.barter.skill_ups.push_back(up);
    }

    /// The learning values (`AVSK`) of `skill`: Speech, Lockpicking,
    /// Pickpocket, Smithing, Alchemy and Enchanting so far (the defaults UESP lists where the load order
    /// has none); None for the others.
    fn skill_learning(&mut self, skill: &str) -> Option<SkillLearning> {
        let (record, default) = match skill {
            SPEECH => return Some(self.barter_settings().speech),
            crate::lockpicking::LOCKPICKING => {
                ("AVLockpicking", crate::lockpicking::LOCKPICKING_LEARNING)
            }
            crate::pickpocket::PICKPOCKET => {
                ("AVPickpocket", crate::pickpocket::PICKPOCKET_LEARNING)
            }
            // UESP "Skyrim:Leveling": use 1, 0.75, 900; improve 0.25 + 300,
            // 1.6 + 65, 1 + 170.
            crate::crafting::SMITHING => ("AVSmithing", learning(1.0, 0.25, 300.0)),
            crate::crafting::ALCHEMY => ("AVAlchemy", learning(0.75, 1.6, 65.0)),
            crate::crafting::ENCHANTING => ("AVEnchanting", learning(900.0, 1.0, 170.0)),
            _ => return None,
        };
        if let Some(l) = self.barter.learning.get(skill) {
            return *l;
        }
        let read = sky_world::settings::skill_learning(&self.world, &[record])
            .into_iter()
            .flatten()
            .next()
            .unwrap_or(default);
        self.barter.learning.insert(skill.to_string(), Some(read));
        Some(read)
    }

    /// The player's experience towards `skill`'s next level.
    pub fn skill_xp(&self, skill: &str) -> f32 {
        self.barter.skill_xp.get(skill).copied().unwrap_or(0.0)
    }

    /// The player's share (0 to 1) of the way to `skill`'s next level
    /// (the skill meters); 0 for a skill it does not learn by use yet.
    pub fn skill_progress(&mut self, skill: &str) -> f32 {
        let Some(learn) = self.skill_learning(skill) else {
            return 0.0;
        };
        let s = self.barter_settings();
        let player = self.player;
        let level = self.av_base(player, skill).unwrap_or(15.0).max(0.0);
        let need = learn.improve_mult * level.powf(s.skill_use_curve) + learn.improve_offset;
        if level >= MAX_SKILL || !need.is_finite() || need <= 0.0 {
            return 0.0;
        }
        (self.skill_xp(skill) / need).clamp(0.0, 1.0)
    }

    /// `ShowBarterMenu` on `actor`: queued for the game.
    pub(crate) fn request_barter(&mut self, actor: GlobalFormId) {
        let q = &mut self.barter.requests;
        if q.len() >= MAX_REQUESTS {
            q.pop_front();
        }
        q.push_back(actor);
    }

    pub(crate) fn restore_barter(&mut self, s: &BarterSnapshot) {
        self.barter.restocked = s
            .restocked
            .iter()
            .take(MAX_RESTOCKS)
            .filter(|(_, d)| d.is_finite())
            .copied()
            .collect();
        self.barter.skill_xp = s
            .skill_xp
            .iter()
            .filter(|(_, v)| v.is_finite() && *v >= 0.0)
            .take(crate::actor_values::NAMES.len())
            .cloned()
            .collect();
        self.barter.requests.clear();
        self.barter.skill_ups.clear();
    }
}

impl Runtime {
    /// Whom `actor` trades as; None for one that does not.
    pub fn vendor_of(&mut self, actor: GlobalFormId) -> Option<Vendor> {
        lock(&self.shared).vendor_of(actor)
    }

    /// The vendor's chest, filled or restocked as due ([`crate::barter`]).
    pub fn stock_vendor(&mut self, vendor: &Vendor) -> Option<GlobalFormId> {
        lock(&self.shared).stock_vendor(vendor)
    }

    /// Whether `vendor` buys `form` (stolen or not).
    pub fn vendor_buys(&mut self, vendor: &Vendor, form: GlobalFormId, stolen: bool) -> bool {
        lock(&self.shared).vendor_buys(vendor, form, stolen)
    }

    /// How many of the player's `form` `vendor` would buy.
    pub fn sellable(&mut self, vendor: &Vendor, form: GlobalFormId) -> u32 {
        lock(&self.shared).sellable(vendor, form)
    }

    /// How many of each of the player's items `vendor` would buy (those
    /// it buys none of left out): [`Runtime::sellable`] for the whole
    /// inventory at once.
    pub fn sellable_items(&mut self, vendor: &Vendor) -> BTreeMap<GlobalFormId, u32> {
        lock(&self.shared).sellable_items(vendor)
    }

    /// The prices the player gets from `vendor` now.
    pub fn barter_prices(&mut self, vendor: &Vendor) -> BarterPrices {
        lock(&self.shared).barter_prices(vendor)
    }

    /// The gold in `vendor`'s chest.
    pub fn vendor_gold(&mut self, vendor: &Vendor) -> u32 {
        lock(&self.shared).vendor_gold(vendor)
    }

    /// The player buys from `vendor` ([`crate::barter`]).
    pub fn buy_from(
        &mut self,
        vendor: &Vendor,
        prices: BarterPrices,
        form: GlobalFormId,
        count: u32,
    ) -> Trade {
        lock(&self.shared).buy_from(vendor, prices, form, count)
    }

    /// The player sells to `vendor` ([`crate::barter`]).
    pub fn sell_to(
        &mut self,
        vendor: &Vendor,
        prices: BarterPrices,
        form: GlobalFormId,
        count: u32,
    ) -> Trade {
        lock(&self.shared).sell_to(vendor, prices, form, count)
    }

    /// Experience for the player in `skill`; how many levels it gained.
    pub fn advance_skill(&mut self, actor: GlobalFormId, skill: &str, base_xp: f32) -> u32 {
        lock(&self.shared).advance_skill(actor, skill, base_xp)
    }

    /// The player's experience towards `skill`'s next level.
    pub fn skill_xp(&self, skill: &str) -> f32 {
        lock(&self.shared).skill_xp(skill)
    }

    /// The player's share of the way to `skill`'s next level.
    pub fn skill_progress(&self, skill: &str) -> f32 {
        lock(&self.shared).skill_progress(skill)
    }

    /// Actors scripts asked to trade with (`ShowBarterMenu`) since the
    /// last take, oldest first.
    pub fn take_barter_requests(&mut self) -> Vec<GlobalFormId> {
        lock(&self.shared).barter.requests.drain(..).collect()
    }

    /// Skills that went up since the last take ("Speech has increased to
    /// 16").
    pub fn take_skill_ups(&mut self) -> Vec<SkillUp> {
        lock(&self.shared).barter.skill_ups.drain(..).collect()
    }
}

/// `AVSK` values with no use offset.
const fn learning(use_mult: f32, improve_mult: f32, improve_offset: f32) -> SkillLearning {
    SkillLearning {
        use_mult,
        use_offset: 0.0,
        improve_mult,
        improve_offset,
    }
}
