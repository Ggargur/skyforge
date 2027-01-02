//! Barter: vendors, what they buy, prices, trades, restocking, and the
//! Speech experience a trade gives.
//!
//! Sources: UESP "Skyrim:Speech" (prices), "Skyrim:Leveling" (skill
//! experience), "Skyrim:Merchants" and "Skyrim:Fence"; the xEdit `FACT`
//! definitions; the Creation Kit wiki (`Actor.ShowBarterMenu`). One item's
//! price is rounded as the card of `interface/bartermenu.swf` rounds it
//! (to the nearest, at least 1 when buying), so that the card shows what
//! is charged; that was checked in the movie's compiled ActionScript
//! (docs/clean-room.md, "The interface movies").
//!
//! # Vendors
//!
//! An actor trades through a faction it belongs to that has the vendor
//! flag (`FACT` `DATA` 0x4000): the faction's merchant chest (`VENC`, a
//! placed container) holds what the vendor sells. It buys and sells items
//! with a keyword in the faction's `VEND` form list (with `VENV`'s "not in
//! list", items with none of them); what else its chest holds is not for
//! sale (CK wiki "Faction"; UESP "Skyrim:Orgnar": his chest's recipes are
//! not offered). The vanilla data has such goods: spell tomes and
//! enchanted jewelry at blacksmiths, a dozen ingredients without keywords
//! at apothecaries (UESP "Skyrim:Merchants"). Only the chest is sold, not
//! what the vendor carries. Stolen items it buys only when it buys stolen
//! goods (the fences). Gold itself is not traded. TODO(unverified): an
//! actor in several vendor factions trades through the first that has a
//! chest.
//!
//! The vendor's gold is the gold in its chest and its own (UESP
//! "Skyrim:Merchants": "their personal pocket change is added to the
//! merchant-specific gold"), where the Investor perk's dialogue puts what
//! the player invests. It pays its own first. TODO(unverified): the order.
//!
//! # Services
//!
//! `GetOffersServicesNow` (the condition that decides whether the
//! barter, training, repair and other service topics are offered) is
//! true for an actor whose current package has the "Offers Services" flag
//! (`PKDT` 0x1; CK wiki "GetOffersServicesNow", xEdit), and for one in a
//! vendor faction that is open: the game hour is within the faction's
//! `VENV` hours (UESP "Mod File Format/FACT", xEdit) and the actor is
//! where its `PLVD` vendor location says (in a cell, or within the `VENV`
//! radius of a reference; the other location kinds are not checked). A
//! dead actor offers nothing. The package alone is not enough for vanilla:
//! most vendors (Belethor, Arcadia, Hulda among them) have no package with
//! the flag, and their topics ask this condition. TODO(unverified): that a
//! flagged package also counts outside a member's faction hours.
//! TODO(unverified): that the hours' end is exclusive and that equal
//! hours mean all day (vanilla's Bannered Mare faction has 0 and 0 and no
//! cell) are readings of the data.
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
//! `round(value × sell)` each, as the barter menu shows them.
//!
//! Fortify Barter (potions, elixirs, enchantments: "You haggle for
//! `<mag>`% better prices") raises the actor value `SpeechcraftPowerMod`
//! by `p`. The game data applies it through the entry points, in the
//! `AlchemySkillBoosts` perk the player has from the start: "Mod Buy
//! Prices" times `1 + SpeechcraftPowerMod × -0.01` and "Mod Sell Prices"
//! times `1 + SpeechcraftPowerMod × 0.01`, so nothing more is done here
//! (a test on the vanilla data pins it).
//!
//! The Merchant perk (the ability sets [`BYPASS_KEYWORDS`] on the player,
//! "Can sell any type of item to any kind of merchant") makes every vendor
//! trade in any playable item, both ways (UESP "Skyrim:Merchants": the
//! perk makes more items available for purchase), but still no gold and no
//! stolen goods to a vendor that refuses them. The Fence perk (its ability
//! sets [`BYPASS_STOLEN`]) makes every vendor buy stolen goods: its
//! description says invested ones only, UESP "Skyrim:Speech" reports any
//! merchant as a confirmed bug.
//!
//! Only the player's Speech counts: the vendor's own skills do not
//! (UESP "Skyrim:Speech": the base rate is "based solely on your Speech
//! skill", unlike Oblivion's Mercantile). A vendor's level and skills
//! are its record's, leveled like any actor's ([`sky_world::leveling`]),
//! but they do not move its prices.
//!
//! # Trades
//!
//! Buying moves the items for sale from the chest to the player and the price in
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
//! sold is gone with it. What the vendor carries is not emptied: invested
//! gold it has not paid out is still there after a restock, when the
//! chest's lists add the Investor's 500 too, so it has 1000 more than
//! before investing (UESP "Skyrim:Merchants" and "Skyrim:Speech" give
//! 500). TODO(unverified): whether the original's vendor still has it then.
//!
//! # Speech
//!
//! A trade gives the player Speech experience: base XP the items' base
//! value (UESP: Speech uses the base value, not the price), learned as
//! [`crate::progression`] says. TODO(unverified): the base XP per trade.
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
use sky_records::{Fact, Pack, RecordView};

use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// `ShowBarterMenu` requests waiting for the game, at most.
pub const MAX_REQUESTS: usize = 16;
/// Chests whose fill time is kept, at most.
pub const MAX_RESTOCKS: usize = 4096;
/// Skills whose experience a save keeps, at most.
pub const MAX_SKILLS: usize = 64;
pub use crate::progression::{MAX_SKILL, MAX_SKILL_UPS, SkillUp};
/// Speech's actor value name.
pub const SPEECH: &str = "speechcraft";
/// The actor value the Merchant perk's ability (`PerkMerchantEffect`) sets
/// on the player: vendors buy any item, whatever their list says.
pub const BYPASS_KEYWORDS: &str = "bypassvendorkeywordcheck";
/// The actor value the Fence perk sets on the player: vendors buy stolen
/// goods.
pub const BYPASS_STOLEN: &str = "bypassvendorstolencheck";
/// The `PKDT` general flag of a package that offers services (xEdit).
const PACKAGE_OFFERS_SERVICES: u32 = 0x1;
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
    /// `VENV`: the hours its vendors serve, from the start to the end
    /// hour (equal: all day; the start after the end: through midnight).
    pub hours: (u16, u16),
    /// Where its vendors serve (see the module docs).
    pub place: VendorPlace,
}

/// Where a vendor faction's members serve (`PLVD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorPlace {
    /// Anywhere (no place, or one kind this crate does not check).
    Anywhere,
    /// Within `radius` units of a reference (0: no limit).
    Near {
        reference: GlobalFormId,
        radius: u32,
    },
    /// In a cell.
    InCell(GlobalFormId),
}

impl VendorFaction {
    /// Whether the faction's vendors serve at game hour `hour`.
    pub fn open_at(&self, hour: f32) -> bool {
        let (start, end) = (f32::from(self.hours.0), f32::from(self.hours.1));
        if self.hours.0 == self.hours.1 {
            true
        } else if start < end {
            hour >= start && hour < end
        } else {
            hour >= start || hour < end
        }
    }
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
}

impl Default for BarterSettings {
    /// The vanilla values (UESP).
    fn default() -> Self {
        BarterSettings {
            barter_min: 2.0,
            barter_max: 3.3,
            days_to_respawn: 2.0,
        }
    }
}

impl BarterSettings {
    pub fn from_world(world: &sky_world::World<'_>) -> BarterSettings {
        let d = BarterSettings::default();
        let raw = sky_world::settings::raw_settings(
            world,
            &["fBarterMin", "fBarterMax", "iDaysToRespawnVendor"],
        );
        let float = |i: usize, d: f32| {
            raw[i]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite())
                .unwrap_or(d)
        };
        BarterSettings {
            barter_min: float(0, d.barter_min),
            barter_max: float(1, d.barter_max),
            days_to_respawn: raw[2]
                .map(|b| i32::from_le_bytes(b) as f32)
                .unwrap_or(d.days_to_respawn),
        }
    }
}

/// Saved barter state ([`crate::RuntimeSnapshot::barter`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BarterSnapshot {
    /// Chest and the game day it was last filled, by chest.
    pub restocked: Vec<(GlobalFormId, f64)>,
    /// The player's experience towards each skill's next level, by name.
    pub skill_xp: Vec<(String, f32)>,
}

impl BarterSnapshot {
    /// Whether a game day a chest was filled on may be saved: a finite,
    /// non-negative number.
    pub fn check_day(day: f64) -> Result<(), String> {
        if !day.is_finite() || day < 0.0 {
            return Err(format!("a chest restocked on day {day}"));
        }
        Ok(())
    }

    /// Whether experience towards a skill's next level may be saved.
    pub fn check_xp(xp: f32) -> Result<(), String> {
        if !xp.is_finite() || xp < 0.0 {
            return Err(format!("{xp} experience"));
        }
        Ok(())
    }

    /// Whether a save may hold this: what a decoder refuses. Days and
    /// experience that are not finite non-negative numbers, a chest or a
    /// skill listed twice (both lists are by chest and by name, in
    /// order) and more of them than [`MAX_RESTOCKS`] and [`MAX_SKILLS`].
    /// [`crate::Runtime::restore`] drops what does not pass instead.
    pub fn check(&self) -> Result<(), String> {
        for &(_, day) in &self.restocked {
            Self::check_day(day)?;
        }
        if self.restocked.len() > MAX_RESTOCKS {
            return Err(format!("{} chests", self.restocked.len()));
        }
        if self.restocked.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err("a chest restocked twice".into());
        }
        for (_, xp) in &self.skill_xp {
            Self::check_xp(*xp)?;
        }
        if self.skill_xp.len() > MAX_SKILLS {
            return Err(format!("{} skills", self.skill_xp.len()));
        }
        if self.skill_xp.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err("a skill's experience twice".into());
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(crate) struct BarterData {
    settings: Option<BarterSettings>,
    factions: HashMap<GlobalFormId, Option<Arc<VendorFaction>>>,
    /// Whether a package offers services, read from its record once.
    services: HashMap<GlobalFormId, bool>,
    /// Game day each chest was last filled (saved).
    pub(crate) restocked: BTreeMap<GlobalFormId, f64>,
    /// The player's skill experience (saved).
    pub(crate) skill_xp: BTreeMap<String, f32>,
    /// `ShowBarterMenu` actors, for the game; not saved.
    requests: VecDeque<GlobalFormId>,
    /// For the HUD; not saved.
    pub(crate) skill_ups: VecDeque<SkillUp>,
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
    pub(crate) fn game_days(&self) -> f64 {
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
                let place = match f.vendor_location {
                    Some(l) if l.kind == sky_records::social::VENDOR_IN_CELL => {
                        res(Some(l.value)).map_or(VendorPlace::Anywhere, VendorPlace::InCell)
                    }
                    Some(l) if l.kind == sky_records::social::VENDOR_NEAR_REFERENCE => {
                        res(Some(l.value)).map_or(VendorPlace::Anywhere, |reference| {
                            VendorPlace::Near {
                                reference,
                                radius: if v.radius > 0 {
                                    u32::from(v.radius)
                                } else {
                                    l.radius
                                },
                            }
                        })
                    }
                    _ => VendorPlace::Anywhere,
                };
                Some(Arc::new(VendorFaction {
                    faction: id,
                    chest: res(f.vendor_chest),
                    list: res(f.vendor_list),
                    buys_stolen: v.buys_stolen,
                    not_in_list: v.not_in_list,
                    hours: (v.start_hour, v.end_hour),
                    place,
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

    /// Whether `package`'s flags say it offers services.
    fn package_offers_services(&mut self, package: GlobalFormId) -> bool {
        if let Some(&offers) = self.barter.services.get(&package) {
            return offers;
        }
        let offers = self
            .world
            .with_record(package, |info, body| {
                if info.signature.0 != *b"PACK" {
                    return false;
                }
                let general = Pack::decode(body, info.localized)
                    .ok()
                    .and_then(|p| p.general);
                general.is_some_and(|g| g.flags & PACKAGE_OFFERS_SERVICES != 0)
            })
            .and_then(Result::ok)
            .unwrap_or(false);
        if self.barter.services.len() < crate::actors::MAX_ENTRIES {
            self.barter.services.insert(package, offers);
        }
        offers
    }

    /// `GetOffersServicesNow`: whether `actor`'s current package offers
    /// services, or it is in a vendor faction whose hours include the game
    /// hour and is at its place (see the module docs). None while there is
    /// no clock and the package does not say.
    pub fn offers_services_now(&mut self, actor: GlobalFormId) -> Option<bool> {
        if self.is_dead(actor).unwrap_or(false) {
            return Some(false);
        }
        if let Some(&package) = self.actors.packages.get(&actor)
            && self.package_offers_services(package)
        {
            return Some(true);
        }
        let hour = self.game_hour()?;
        for (faction, _) in self.actor_factions(actor) {
            let Some(def) = self.vendor_faction(faction) else {
                continue;
            };
            if def.open_at(hour) && self.at_vendor_place(actor, def.place) {
                return Some(true);
            }
        }
        Some(false)
    }

    /// Whether `actor` stands where a vendor faction serves.
    fn at_vendor_place(&mut self, actor: GlobalFormId, place: VendorPlace) -> bool {
        match place {
            VendorPlace::Anywhere => true,
            VendorPlace::InCell(cell) => self.parent_cell(actor) == Some(cell),
            VendorPlace::Near { reference, radius } => {
                let (Some(a), Some(r)) = (
                    self.reference(actor).map(|r| r.position),
                    self.reference(reference).map(|r| r.position),
                ) else {
                    return false;
                };
                // Interiors are separate spaces: a reference in another
                // interior is far away whatever its coordinates say.
                let (ca, cr) = (self.parent_cell(actor), self.parent_cell(reference));
                if ca != cr {
                    let interior = |st: &mut State, c: Option<GlobalFormId>| {
                        c.is_some_and(|c| {
                            matches!(st.world.cell_space(c), Some(sky_world::CellSpace::Interior))
                        })
                    };
                    if interior(self, ca) || interior(self, cr) {
                        return false;
                    }
                }
                if radius == 0 {
                    return true;
                }
                let d = [a[0] - r[0], a[1] - r[1], a[2] - r[2]];
                d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= (radius as f32) * (radius as f32)
            }
        }
    }

    /// The game hour (the global the host keeps), None without it.
    pub(crate) fn game_hour(&mut self) -> Option<f32> {
        let hour = GlobalFormId::new(self.player.plugin_index(), crate::conditions::GAME_HOUR);
        self.global(hour)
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
        if stolen && !vendor.faction.buys_stolen && !self.player_bypasses(BYPASS_STOLEN) {
            return false;
        }
        self.trades_in(vendor, list, form)
    }

    /// Whether a perk set the actor value `name` on the player.
    fn player_bypasses(&mut self, name: &str) -> bool {
        let player = self.player;
        self.ensure_abilities(player);
        self.av_get(player, name).is_some_and(|v| v > 0.0)
    }

    /// Whether `vendor` trades in `form` at all, either way: a playable
    /// item its list allows (any with the Merchant perk), never gold.
    fn trades_in(
        &mut self,
        vendor: &Vendor,
        list: Option<&[GlobalFormId]>,
        form: GlobalFormId,
    ) -> bool {
        if form == self.gold_form() || !self.item_info(form).is_some_and(|i| i.playable) {
            return false;
        }
        if self.player_bypasses(BYPASS_KEYWORDS) {
            return true;
        }
        let in_list = list.is_some_and(|list| {
            let kws = self.keywords(form);
            kws.iter().any(|k| list.contains(k))
        });
        in_list != vendor.faction.not_in_list
    }

    /// What of `vendor`'s chest is for sale (see the module docs): how
    /// many of each, the chest filled or not.
    pub fn for_sale(&mut self, vendor: &Vendor) -> BTreeMap<GlobalFormId, u32> {
        let Some(chest) = vendor.chest() else {
            return BTreeMap::new();
        };
        let list = self.vendor_list(vendor);
        let mut wares = self.inventory(chest).items;
        wares.retain(|&form, n| *n > 0 && self.trades_in(vendor, list.as_deref(), form));
        wares
    }

    /// The prices the player gets from `vendor` now.
    pub fn barter_prices(&mut self, vendor: &Vendor) -> BarterPrices {
        use sky_records::perk::entry_point as ep;
        let s = self.barter_settings();
        let player = self.player;
        // What its abilities add counts from the first time it is asked.
        self.ensure_abilities(player);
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

    /// What `vendor` can pay with: the gold in its chest and its own.
    pub fn vendor_gold(&mut self, vendor: &Vendor) -> u32 {
        let Some(chest) = vendor.chest() else {
            return 0;
        };
        let gold = self.gold_form();
        let own = self.peek_count(vendor.actor, &[gold]);
        let own = u32::try_from(own).unwrap_or(u32::MAX);
        self.item_count(chest, gold).saturating_add(own)
    }

    /// `vendor` pays the player up to `price`: its own gold first, so that
    /// what a perk put there is spent and the chest's comes back with the
    /// next restock. TODO(unverified): the order.
    fn vendor_pays(&mut self, vendor: &Vendor, chest: GlobalFormId, price: u32) -> u32 {
        let gold = self.gold_form();
        let player = self.player;
        let mut paid = 0;
        if price > 0 && self.peek_count(vendor.actor, &[gold]) > 0 {
            self.fill_inventory(vendor.actor);
            paid = self.transfer(vendor.actor, player, gold, price);
        }
        paid + self.transfer(chest, player, gold, price - paid)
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
                self.forget_inventory(chest);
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
        let list = self.vendor_list(vendor);
        if !self.trades_in(vendor, list.as_deref(), form) {
            return Trade::Refused;
        }
        let n = count.min(stock).min(self.item_count(player, gold) / each);
        if n == 0 {
            return Trade::TooDear;
        }
        let moved = self.transfer(chest, player, form, n);
        let paid = self.transfer(player, chest, gold, moved * each);
        self.award_speech(info.value.max(0) as f32 * moved as f32);
        if moved > 0 {
            self.story_bought(vendor.actor, chest, form);
        }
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
        // A quest object is not sold ([`crate::quest_objects`]), and a
        // stolen mark on its stack is its own.
        let free = inv.unbound(form, have);
        let clean = (have - stolen.min(have)).min(free);
        let mut n = 0;
        if clean > 0 && self.buys_with(vendor, list, form, false) {
            n += clean;
        }
        if stolen > 0 && self.buys_with(vendor, list, form, true) {
            n += stolen.min(have);
        }
        n.min(free)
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
        let moved = self.transfer(player, chest, form, n);
        let price = prices.sell_price(info.value).saturating_mul(moved);
        let paid = self.vendor_pays(vendor, chest, price);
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
            .filter(|(_, v)| BarterSnapshot::check_xp(*v).is_ok())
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

    /// What of `vendor`'s chest is for sale.
    pub fn for_sale(&mut self, vendor: &Vendor) -> BTreeMap<GlobalFormId, u32> {
        lock(&self.shared).for_sale(vendor)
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

    /// What `vendor` can pay with.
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

    /// Actors scripts asked to trade with (`ShowBarterMenu`) since the
    /// last take, oldest first.
    pub fn take_barter_requests(&mut self) -> Vec<GlobalFormId> {
        lock(&self.shared).barter.requests.drain(..).collect()
    }
}
