//! Barter over `sky_world::barter_fixture`: vendors and what they buy,
//! prices with Speech and perks, trades, raw deals, fences, restocking,
//! Speech experience, `ShowBarterMenu` and saves.
use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::{game_scripts, library};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef};
use sky_runtime::PackagePhase;
use sky_runtime::barter::{BYPASS_KEYWORDS, BYPASS_STOLEN, SPEECH, Trade, Vendor};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;
use sky_world::barter_fixture::*;

fn world() -> Arc<World<'static>> {
    common::world_of(vec![("Barter.esm", barter_plugin())])
}

fn runtime() -> Runtime {
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world(), src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
    let me = rt.player();
    rt.set_actor_value(me, SPEECH, 15.0);
    rt.add_to_faction(bid(MERCHANT_REF), bid(OTHER_FACTION));
    rt.add_to_faction(bid(MERCHANT_REF), bid(MERCHANT_FACTION));
    rt.add_to_faction(bid(FENCE_REF), bid(FENCE_FACTION));
    rt
}

fn merchant(rt: &mut Runtime) -> Vendor {
    let v = rt.vendor_of(bid(MERCHANT_REF)).expect("a vendor");
    rt.stock_vendor(&v).expect("a chest");
    v
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn a_vendor_trades_through_its_vendor_faction_and_chest() {
    let mut rt = runtime();
    let v = rt.vendor_of(bid(MERCHANT_REF)).expect("vendor");
    assert_eq!(v.faction.faction, bid(MERCHANT_FACTION));
    assert_eq!(v.chest(), Some(bid(MERCHANT_CHEST)));
    assert_eq!(rt.vendor_of(rt.player()), None);
    // In no vendor faction: none.
    assert_eq!(rt.vendor_of(bid(MERCHANT_CHEST)), None);
    // The chest fills from its record when trading starts.
    assert!(!rt.is_filled(bid(MERCHANT_CHEST)));
    rt.stock_vendor(&v);
    let chest = rt.inventory(bid(MERCHANT_CHEST));
    assert_eq!(chest.items.get(&bid(GOLD)), Some(&500));
    assert_eq!(chest.items.get(&bid(SWORD)), Some(&2));
    assert_eq!(rt.vendor_gold(&v), 500);
}

#[test]
fn vendors_buy_by_keyword_and_only_fences_buy_stolen_goods() {
    let mut rt = runtime();
    let m = merchant(&mut rt);
    assert!(rt.vendor_buys(&m, bid(SWORD), false));
    assert!(rt.vendor_buys(&m, bid(POTION), false));
    assert!(
        !rt.vendor_buys(&m, bid(GEM), false),
        "no keyword of the list"
    );
    assert!(!rt.vendor_buys(&m, bid(GOLD), false), "gold is not traded");
    assert!(!rt.vendor_buys(&m, bid(SWORD), true), "stolen");
    let f = rt.vendor_of(bid(FENCE_REF)).expect("fence");
    // The fence's list is inverted: anything without its keywords.
    assert!(rt.vendor_buys(&f, bid(GEM), false));
    assert!(rt.vendor_buys(&f, bid(GEM), true));
    assert!(!rt.vendor_buys(&f, bid(SWORD), false));
    // What the player may sell: the clean ones to a merchant.
    let me = rt.player();
    rt.add_item(me, bid(SWORD), 3);
    rt.add_item(bid(FENCE_CHEST), bid(SWORD), 1);
    rt.transfer_stolen(bid(FENCE_CHEST), me, bid(SWORD), 1);
    assert_eq!(rt.inventory(me).stolen_count(bid(SWORD)), 1);
    assert_eq!(rt.sellable(&m, bid(SWORD)), 3, "four, one stolen");
    // The whole inventory at once (the barter menu's list) agrees.
    rt.add_item(me, bid(GEM), 2);
    rt.add_item(me, bid(POTION), 5);
    rt.add_item(me, bid(GOLD), 100);
    assert_eq!(
        rt.sellable_items(&m),
        vec![(bid(SWORD), 3), (bid(POTION), 5)]
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>()
    );
    let f = rt.vendor_of(bid(FENCE_REF)).expect("fence");
    assert_eq!(rt.sellable_items(&f), [(bid(GEM), 2)].into_iter().collect());
}

#[test]
fn prices_follow_speech_and_the_barter_perks_within_their_caps() {
    let mut rt = runtime();
    let m = merchant(&mut rt);
    let me = rt.player();
    // Speech 15: factor 3.3 - 1.3 × 0.15 = 3.105.
    let p = rt.barter_prices(&m);
    assert!(close(p.buy, 3.105), "{p:?}");
    assert!(close(p.sell, 1.0 / 3.105), "{p:?}");
    assert_eq!(p.buy_price(100), 311);
    assert_eq!(p.sell_price(100), 32);
    assert_eq!(p.buy_price(0), 1, "never free");
    // The perk: buy × 0.8, sell × 1.25.
    rt.add_perk(me, bid(HAGGLING));
    let p = rt.barter_prices(&m);
    assert!(close(p.buy, 3.105 * 0.8), "{p:?}");
    assert!(close(p.sell, 1.25 / 3.105), "{p:?}");
    // A perk whose conditions are on the vendor: the merchant is in the
    // faction, the fence is not.
    rt.add_perk(me, bid(CHARMER));
    let p = rt.barter_prices(&m);
    assert!(close(p.buy, 3.105 * 0.8 * 0.5), "{p:?}");
    let f = rt.vendor_of(bid(FENCE_REF)).expect("fence");
    let p = rt.barter_prices(&f);
    assert!(close(p.buy, 3.105 * 0.8), "{p:?}");
    // Speech 100 (and past it): factor 2; 2 × 0.8 × 0.5 is under the
    // floor of 1.05.
    rt.set_actor_value(me, SPEECH, 150.0);
    let p = rt.barter_prices(&m);
    assert_eq!(p.buy, 1.05, "{p:?}");
    assert!(close(p.sell, 0.625), "{p:?}");
}

#[test]
fn the_merchant_perk_sells_anything_to_a_vendor_with_a_list() {
    let mut rt = runtime();
    let m = merchant(&mut rt);
    let me = rt.player();
    rt.add_item(me, bid(GEM), 2);
    rt.add_item(me, bid(GOLD), 100);
    assert!(!rt.vendor_buys(&m, bid(GEM), false));
    assert_eq!(rt.sellable(&m, bid(GEM)), 0);
    // The perk's ability sets this actor value on the player.
    rt.set_actor_value(me, BYPASS_KEYWORDS, 1.0);
    assert!(rt.vendor_buys(&m, bid(GEM), false));
    assert_eq!(rt.sellable(&m, bid(GEM)), 2);
    assert_eq!(rt.sellable_items(&m).get(&bid(GEM)), Some(&2));
    // Still not gold, and not stolen goods to a vendor that refuses them.
    assert!(!rt.vendor_buys(&m, bid(GOLD), false));
    assert!(!rt.vendor_buys(&m, bid(GEM), true));
    // The fence's inverted list: the perk lets it buy swords too.
    let f = rt.vendor_of(bid(FENCE_REF)).expect("fence");
    assert!(rt.vendor_buys(&f, bid(SWORD), false));
    // Sold for gold like any item.
    let before = rt.item_count(me, bid(GOLD));
    let p = rt.barter_prices(&m);
    assert!(matches!(
        rt.sell_to(&m, p, bid(GEM), 2),
        Trade::Done { count: 2, .. }
    ));
    assert!(rt.item_count(me, bid(GOLD)) > before);
    // Without the perk it is refused again.
    rt.set_actor_value(me, BYPASS_KEYWORDS, 0.0);
    rt.add_item(me, bid(GEM), 1);
    assert_eq!(rt.sell_to(&m, p, bid(GEM), 1), Trade::Refused);
}

#[test]
fn a_list_whose_chance_none_is_a_global_follows_the_global() {
    // The Master Trader perk's extra vendor gold: a leveled list of gold
    // whose chance none is the perk's global (percent).
    let mut rt = runtime();
    let at = |rt: &mut Runtime, r: u32| {
        rt.fill_inventory(bid(r));
        rt.item_count(bid(r), bid(GOLD))
    };
    // 100: never.
    assert_eq!(at(&mut rt, BONUS_REF_A), 0);
    // 0: always (the perk sets it).
    assert!(rt.set_global(bid(BONUS_GLOBAL), 0.0));
    assert_eq!(at(&mut rt, BONUS_REF_B), 1000);
    // A hostile value is a percent too: NaN leaves the record's own 0.
    let mut rt = runtime();
    assert!(rt.set_global(bid(BONUS_GLOBAL), f32::NAN));
    assert_eq!(at(&mut rt, BONUS_REF_A), 1000);
}

#[test]
fn buying_takes_what_the_player_can_pay_for() {
    let mut rt = runtime();
    let m = merchant(&mut rt);
    let me = rt.player();
    rt.add_item(me, bid(GOLD), 400);
    let p = rt.barter_prices(&m);
    let t = rt.buy_from(&m, p, bid(SWORD), 2);
    assert_eq!(
        t,
        Trade::Done {
            count: 1,
            gold: 311
        }
    );
    assert_eq!(rt.item_count(me, bid(SWORD)), 1);
    assert_eq!(rt.item_count(me, bid(GOLD)), 89);
    assert_eq!(rt.vendor_gold(&m), 811);
    assert_eq!(rt.buy_from(&m, p, bid(SWORD), 1), Trade::TooDear);
    assert_eq!(rt.buy_from(&m, p, bid(GEM), 1), Trade::Nothing);
    // Speech experience from the base value: 0.36 × 100.
    assert!(close(rt.skill_xp(SPEECH), 36.0), "{}", rt.skill_xp(SPEECH));
}

#[test]
fn selling_pays_what_the_vendor_has_and_refuses_what_it_does_not_buy() {
    let mut rt = runtime();
    let m = merchant(&mut rt);
    let me = rt.player();
    rt.add_item(me, bid(SWORD), 2);
    rt.add_item(me, bid(GEM), 1);
    let p = rt.barter_prices(&m);
    assert_eq!(rt.sell_to(&m, p, bid(GEM), 1), Trade::Refused);
    assert_eq!(
        rt.sell_to(&m, p, bid(SWORD), 1),
        Trade::Done { count: 1, gold: 32 }
    );
    assert_eq!(rt.item_count(bid(MERCHANT_CHEST), bid(SWORD)), 3);
    assert_eq!(rt.item_count(me, bid(GOLD)), 32);
    // A raw deal: the vendor has 20 gold left; the player gets those.
    rt.remove_item(bid(MERCHANT_CHEST), bid(GOLD), 468 + 32);
    rt.add_item(bid(MERCHANT_CHEST), bid(GOLD), 20);
    assert_eq!(
        rt.sell_to(&m, p, bid(SWORD), 1),
        Trade::Done { count: 1, gold: 20 }
    );
    assert_eq!(rt.vendor_gold(&m), 0);
    assert_eq!(
        rt.sell_to(&m, p, bid(SWORD), 1),
        Trade::Nothing,
        "none left"
    );
}

#[test]
fn a_fence_buys_stolen_goods_and_they_stay_stolen() {
    let mut rt = runtime();
    let f = rt.vendor_of(bid(FENCE_REF)).expect("fence");
    rt.stock_vendor(&f);
    let me = rt.player();
    // A stolen gem.
    rt.add_item(bid(FENCE_CHEST), bid(GEM), 1);
    rt.transfer_stolen(bid(FENCE_CHEST), me, bid(GEM), 1);
    assert_eq!(rt.inventory(me).stolen_count(bid(GEM)), 1);
    let p = rt.barter_prices(&f);
    assert_eq!(
        rt.sell_to(&f, p, bid(GEM), 1),
        Trade::Done { count: 1, gold: 16 }
    );
    assert_eq!(rt.inventory(bid(FENCE_CHEST)).stolen_count(bid(GEM)), 1);
}

#[test]
fn a_vendors_chest_restocks_after_two_game_days() {
    let mut rt = runtime();
    let m = merchant(&mut rt);
    let me = rt.player();
    rt.add_item(me, bid(GOLD), 1000);
    let p = rt.barter_prices(&m);
    rt.buy_from(&m, p, bid(SWORD), 2);
    rt.add_item(me, bid(GEM), 1);
    rt.transfer(me, bid(MERCHANT_CHEST), bid(GEM), 1);
    assert_eq!(rt.item_count(bid(MERCHANT_CHEST), bid(SWORD)), 0);
    let hour = |rt: &mut Runtime, h: f64| rt.advance_time(Duration::ZERO, false, h);
    hour(&mut rt, 47.0);
    rt.stock_vendor(&m);
    assert_eq!(rt.item_count(bid(MERCHANT_CHEST), bid(SWORD)), 0, "not yet");
    hour(&mut rt, 1.0);
    rt.stock_vendor(&m);
    let chest = rt.inventory(bid(MERCHANT_CHEST));
    assert_eq!(chest.items.get(&bid(SWORD)), Some(&2));
    assert_eq!(chest.items.get(&bid(GOLD)), Some(&500));
    assert_eq!(chest.items.get(&bid(GEM)), None, "what was sold is gone");
    // The next restock counts from this one.
    hour(&mut rt, 24.0);
    rt.buy_from(&m, p, bid(SWORD), 1);
    rt.stock_vendor(&m);
    assert_eq!(rt.item_count(bid(MERCHANT_CHEST), bid(SWORD)), 1);
}

#[test]
fn speech_goes_up_with_enough_experience_and_keeps_the_rest() {
    let mut rt = runtime();
    let me = rt.player();
    // From 15: 2 × 15^1.95 ≈ 393.2 to 16, 2 × 16^1.95 ≈ 446.4 to 17.
    let need15 = 2.0 * 15f32.powf(1.95);
    let need16 = 2.0 * 16f32.powf(1.95);
    let base = (need15 + need16 + 10.0) / 0.36;
    assert_eq!(rt.advance_skill(me, SPEECH, base), 2);
    assert_eq!(rt.actor_value(me, SPEECH), Some(17.0));
    assert!((rt.skill_xp(SPEECH) - 10.0).abs() < 0.01);
    let ups = rt.take_skill_ups();
    assert_eq!(ups.len(), 1);
    assert_eq!((ups[0].skill.as_str(), ups[0].level), (SPEECH, 17));
    // NPCs do not learn; nothing for nothing.
    assert_eq!(rt.advance_skill(bid(MERCHANT_REF), SPEECH, 1e6), 0);
    assert_eq!(rt.advance_skill(me, SPEECH, f32::NAN), 0);
    // Capped at 100, however much.
    rt.advance_skill(me, SPEECH, f32::MAX);
    assert_eq!(rt.actor_value(me, SPEECH), Some(100.0));
}

#[test]
fn show_barter_menu_asks_the_game_for_the_menu() {
    let mut rt = runtime();
    let this = ObjRef::new(form_handle(bid(MERCHANT_REF)), "Actor");
    common::call(&mut rt, this, "ShowBarterMenu", vec![]);
    assert_eq!(rt.take_barter_requests(), [bid(MERCHANT_REF)]);
    assert!(rt.take_barter_requests().is_empty());
}

#[test]
fn restock_days_and_skill_experience_survive_a_save() {
    let mut rt = runtime();
    merchant(&mut rt);
    let me = rt.player();
    rt.advance_skill(me, SPEECH, 100.0);
    rt.advance_time(Duration::ZERO, false, 30.0);
    let snap = rt.snapshot();
    assert_eq!(snap.barter.restocked, [(bid(MERCHANT_CHEST), 0.0)]);
    assert_eq!(snap.barter.skill_xp.len(), 1);
    let mut back = runtime();
    back.restore(&snap);
    assert_eq!(back.snapshot().barter, snap.barter);
    assert!(close(back.skill_xp(SPEECH), 36.0));
    // The chest restocks on the saved schedule: not at 47 hours, at 48.
    let v = back.vendor_of(bid(MERCHANT_REF)).expect("vendor");
    back.remove_item(bid(MERCHANT_CHEST), bid(SWORD), 2);
    back.advance_time(Duration::ZERO, false, 17.0);
    back.stock_vendor(&v);
    assert_eq!(back.item_count(bid(MERCHANT_CHEST), bid(SWORD)), 0);
    back.advance_time(Duration::ZERO, false, 1.0);
    back.stock_vendor(&v);
    assert_eq!(back.item_count(bid(MERCHANT_CHEST), bid(SWORD)), 2);
}

#[test]
fn a_restocked_sword_is_plain() {
    let mut rt = runtime();
    let m = merchant(&mut rt);
    let me = rt.player();
    rt.add_item(me, bid(SWORD), 1);
    let mut snap = rt.snapshot();
    snap.crafting.tempered.push((me, bid(SWORD), vec![6]));
    rt.restore(&snap);
    assert_eq!(rt.best_temper(me, bid(SWORD)), 6);
    rt.transfer(me, bid(MERCHANT_CHEST), bid(SWORD), 1);
    assert!(!rt.tempered(bid(MERCHANT_CHEST), bid(SWORD)).is_empty());
    rt.advance_time(Duration::ZERO, false, 49.0);
    rt.stock_vendor(&m);
    assert!(rt.tempered(bid(MERCHANT_CHEST), bid(SWORD)).is_empty());
}

/// CK wiki "Faction": "a vendor will not sell items in this container
/// unless they also match the vendor's buy/sell list".
#[test]
fn only_what_the_list_allows_is_for_sale_unless_the_merchant_perk() {
    let mut rt = runtime();
    let me = rt.player();
    let v = merchant(&mut rt);
    rt.add_item(bid(MERCHANT_CHEST), bid(GEM), 1);
    rt.add_item(me, bid(GOLD), 10_000);
    let p = rt.barter_prices(&v);
    let wares = rt.for_sale(&v);
    let listed: Vec<_> = wares.keys().copied().collect();
    assert_eq!(listed, [bid(SWORD), bid(POTION)]);
    assert_eq!(rt.buy_from(&v, p, bid(GEM), 1), Trade::Refused);
    assert_eq!(rt.item_count(bid(MERCHANT_CHEST), bid(GEM)), 1);
    assert_eq!(rt.item_count(me, bid(GOLD)), 10_000);
    // UESP "Skyrim:Merchants": the Merchant perk makes the rest for sale.
    rt.set_actor_value(me, BYPASS_KEYWORDS, 1.0);
    assert_eq!(rt.for_sale(&v).get(&bid(GEM)), Some(&1));
    assert!(!rt.for_sale(&v).contains_key(&bid(GOLD)), "never the gold");
    let got = rt.buy_from(&v, p, bid(GEM), 1);
    assert!(matches!(got, Trade::Done { count: 1, .. }), "{got:?}");
}

#[test]
fn a_not_in_list_vendor_sells_what_is_not_on_its_list() {
    let mut rt = runtime();
    let v = rt.vendor_of(bid(FENCE_REF)).expect("a fence");
    rt.stock_vendor(&v).expect("a chest");
    assert!(rt.for_sale(&v).is_empty(), "swords and potions are listed");
    rt.add_item(bid(FENCE_CHEST), bid(GEM), 2);
    assert_eq!(
        rt.for_sale(&v).into_iter().collect::<Vec<_>>(),
        [(bid(GEM), 2)]
    );
}

/// UESP "Skyrim:Merchants": "their personal pocket change is added to the
/// merchant-specific gold"; the Investor perk's 500 go there too.
#[test]
fn the_vendors_own_gold_is_part_of_its_purse() {
    let mut rt = runtime();
    let me = rt.player();
    let v = merchant(&mut rt);
    rt.add_item(bid(MERCHANT_REF), bid(GOLD), 40);
    assert_eq!(rt.vendor_gold(&v), 540);
    // Selling takes the pocket's first, the chest's for the rest.
    rt.add_item(me, bid(SWORD), 20);
    let p = rt.barter_prices(&v);
    let each = p.sell_price(100);
    let got = rt.sell_to(&v, p, bid(SWORD), 2);
    assert_eq!(
        got,
        Trade::Done {
            count: 2,
            gold: 2 * each
        }
    );
    assert_eq!(rt.item_count(bid(MERCHANT_REF), bid(GOLD)), 0);
    assert_eq!(rt.vendor_gold(&v), 540 - 2 * each);
    assert_eq!(rt.item_count(me, bid(GOLD)), 2 * each);
    // And never more than both hold.
    let got = rt.sell_to(&v, p, bid(SWORD), 18);
    assert_eq!(
        got,
        Trade::Done {
            count: 18,
            gold: 540 - 2 * each
        }
    );
    assert_eq!(rt.vendor_gold(&v), 0);
}

/// The Fence perk's ability sets the actor value on the player.
#[test]
fn the_fence_perks_value_sells_stolen_goods_to_any_vendor() {
    let mut rt = runtime();
    let me = rt.player();
    let v = merchant(&mut rt);
    assert!(!rt.vendor_buys(&v, bid(SWORD), true));
    rt.set_actor_value(me, BYPASS_STOLEN, 1.0);
    assert!(rt.vendor_buys(&v, bid(SWORD), true));
    // The list still counts: that is the Merchant perk's to lift.
    assert!(!rt.vendor_buys(&v, bid(GEM), true));
}

/// CK wiki "GetOffersServicesNow": the current package offers services.
#[test]
fn a_package_that_offers_services_does_for_an_actor_of_no_vendor_faction() {
    let mut rt = runtime();
    let who = bid(PLAIN_ACTOR_REF);
    assert_eq!(rt.offers_services_now(who), Some(false));
    rt.package_event(who, PackagePhase::Begin, bid(PLAIN_PACKAGE));
    assert_eq!(rt.offers_services_now(who), Some(false));
    rt.package_event(who, PackagePhase::Change, bid(PLAIN_PACKAGE));
    rt.package_event(who, PackagePhase::Begin, bid(SERVICES_PACKAGE));
    assert_eq!(rt.offers_services_now(who), Some(true));
    // It is in the save with the current package.
    let save = rt.snapshot();
    let mut again = runtime();
    again.restore(&save);
    assert_eq!(again.offers_services_now(who), Some(true));
    rt.package_event(who, PackagePhase::Change, bid(SERVICES_PACKAGE));
    assert_eq!(rt.offers_services_now(who), Some(false));
}
