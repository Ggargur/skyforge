//! Crafting over the vanilla masters: the forge's and the grindstone's
//! recipes with their perks, improving with the skill, the alchemy
//! settings and two ingredients mixed, soul gems and their links, and
//! disenchanting and enchanting a vanilla sword. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it crafting_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, ScriptSource};
use sky_runtime::Runtime;
use sky_runtime::crafting::CraftingEvent;
use sky_runtime::enchanting::EnchantBlock;
use sky_runtime::magic::Cast;
use sky_vfs::Vfs;
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

fn open() -> Option<Arc<World<'static>>> {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    Some(Arc::new(World::open(&dir, &MASTERS).expect("world")))
}

/// The record of `sig` whose editor id is `edid`.
fn find(world: &World<'_>, sig: [u8; 4], edid: &str) -> GlobalFormId {
    world
        .ids_with_signature(sig)
        .into_iter()
        .find(|&id| {
            world
                .with_record(id, |_, body| {
                    let d = body.data();
                    d.len() >= 6 && &d[..4] == b"EDID" && {
                        let n = usize::from(u16::from_le_bytes([d[4], d[5]]));
                        d.get(6..6 + n).is_some_and(|name| {
                            name.strip_suffix(&[0])
                                .unwrap_or(name)
                                .eq_ignore_ascii_case(edid.as_bytes())
                        })
                    }
                })
                .is_some_and(|r| r.unwrap_or(false))
        })
        .unwrap_or_else(|| panic!("no {} {edid}", String::from_utf8_lossy(&sig)))
}

fn runtime(world: &Arc<World<'static>>) -> Runtime {
    Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default())
}

/// The forge makes an iron sword of two iron ingots and a leather strip
/// for anyone, a steel one only with Steel Smithing; the grindstone
/// improves the iron sword with an ingot, Fine at skill 15 and better
/// with the perk, and an enchanted sword only with Arcane Blacksmith.
#[test]
#[ignore]
fn smithing_over_the_vanilla_recipes() {
    let Some(world) = open() else { return };
    let mut rt = runtime(&world);
    let me = rt.player();
    let forge = [find(&world, *b"KYWD", "CraftingSmithingForge")];
    let wheel = [find(&world, *b"KYWD", "CraftingSmithingSharpeningWheel")];
    let iron_sword = find(&world, *b"WEAP", "IronSword");
    let steel_sword = find(&world, *b"WEAP", "SteelSword");
    let ingot = find(&world, *b"MISC", "IngotIron");
    let leather = find(&world, *b"MISC", "LeatherStrips");
    let all = rt.bench_recipes(&forge);
    eprintln!("forge recipes: {}", all.len());
    assert!(all.len() > 100, "the forge has the vanilla recipes");
    let recipe = all
        .iter()
        .find(|r| r.created == iron_sword)
        .expect("an iron sword recipe")
        .clone();
    eprintln!("{recipe:?}");
    assert_eq!(recipe.count, 1);
    let mut parts = recipe.components.clone();
    parts.sort();
    let mut want = vec![(ingot, 2), (leather, 1)];
    want.sort();
    assert_eq!(parts, want);

    rt.set_actor_value(me, "smithing", 15.0);
    rt.add_item(me, ingot, 10);
    rt.add_item(me, leather, 10);
    let made = |rt: &Runtime| -> Vec<GlobalFormId> {
        rt.smithing_recipes(&forge)
            .iter()
            .map(|r| r.created)
            .collect()
    };
    assert!(made(&rt).contains(&iron_sword));
    assert!(!made(&rt).contains(&steel_sword));
    let steel = rt.find_perk("SteelSmithing").expect("Steel Smithing");
    rt.add_perk(me, steel);
    assert!(made(&rt).contains(&steel_sword));

    let xp = rt.skill_xp("smithing");
    assert_eq!(rt.craft(&recipe), 1);
    assert_eq!(rt.item_count(me, iron_sword), 1);
    eprintln!(
        "smithing xp for an iron sword: {}",
        rt.skill_xp("smithing") - xp
    );
    assert!(rt.skill_xp("smithing") > xp || !rt.take_skill_ups().is_empty());

    // Iron Sword: no perk improves iron; skill 15 is Fine.
    let rt2 = runtime(&world);
    let me2 = rt2.player();
    let mut rt2 = rt2;
    rt2.set_actor_value(me2, "smithing", 15.0);
    rt2.add_item(me2, iron_sword, 1);
    rt2.add_item(me2, ingot, 1);
    assert!(rt2.temper_recipe(&wheel, iron_sword).is_some());
    assert_eq!(rt2.temper_quality(iron_sword), 1);
    assert_eq!(rt2.temper(&wheel, iron_sword), Some(1));
    assert_eq!(rt2.tempered(me2, iron_sword), vec![1]);
    assert_eq!(rt2.inventory(me2).tempered.get(&iron_sword), Some(&1));
    // Steel Smithing doubles the improvement of steel.
    rt2.set_actor_value(me2, "smithing", 30.0);
    rt2.add_item(me2, steel_sword, 1);
    let plain = rt2.temper_quality(steel_sword);
    rt2.add_perk(me2, steel);
    let perked = rt2.temper_quality(steel_sword);
    eprintln!("steel sword at 30: {plain} without the perk, {perked} with it");
    assert!(perked > plain);

    let fire = find(&world, *b"WEAP", "EnchIronSwordFire01");
    rt2.add_item(me2, fire, 1);
    rt2.add_item(me2, ingot, 1);
    assert!(rt2.can_temper(&wheel, fire).is_err());
    let arcane = rt.find_perk("ArcaneBlacksmith").expect("Arcane Blacksmith");
    rt2.add_perk(me2, arcane);
    assert!(rt2.can_temper(&wheel, fire).is_ok(), "as an iron sword");
}

/// The vanilla settings, the ingredients' four effects, and a potion of
/// Blue Mountain Flower and Wheat (Restore Health and Fortify Health in
/// common) named by its costliest effect.
#[test]
#[ignore]
fn alchemy_over_the_vanilla_ingredients() {
    let Some(world) = open() else { return };
    let mut rt = runtime(&world);
    let me = rt.player();
    let s = rt.crafting_settings();
    eprintln!("{s:?}");
    assert_eq!(s.ingredient_init_mult, 4.0);
    assert_eq!(s.alchemy_skill_factor, 1.5);
    assert_eq!(s.soul_levels, [4, 16, 28, 38]);

    let flower = find(&world, *b"INGR", "MountainFlower01Blue");
    let wheat = find(&world, *b"INGR", "Wheat");
    let f = rt.ingredient(flower).expect("flower");
    let w = rt.ingredient(wheat).expect("wheat");
    assert_eq!((f.effects.len(), w.effects.len()), (4, 4));
    let shared: Vec<GlobalFormId> = f
        .effects
        .iter()
        .map(|e| e.effect)
        .filter(|e| w.effects.iter().any(|x| x.effect == *e))
        .collect();
    assert_eq!(shared.len(), 2, "Restore Health and Fortify Health");

    rt.set_actor_value(me, "alchemy", 15.0);
    rt.add_item(me, flower, 2);
    rt.add_item(me, wheat, 2);
    assert!(rt.eat_ingredient(wheat));
    assert_eq!(rt.known_effects(wheat), 1);
    let plan = rt.mix_plan(&[flower, wheat]).expect("a potion");
    eprintln!("{plan:?}");
    assert!(!plan.poison);
    assert_eq!(plan.effects.len(), 2);
    assert!(shared.contains(&plan.name_effect));
    let (potion, n) = rt.mix(&[flower, wheat]).expect("mixed");
    assert_eq!(n, 1);
    assert_eq!(rt.item_count(me, potion), 1);
    assert_eq!(rt.known_effects(flower).count_ones(), 2);
    assert_eq!(
        rt.item_info(potion).expect("a made potion").value as i64,
        i64::from(plan.value)
    );
}

/// An empty soul gem names its filled form (`NAM0`); disenchanting
/// the vanilla Iron Sword of Embers teaches its enchantment, which then
/// goes on an iron sword with a filled grand soul gem.
#[test]
#[ignore]
fn enchanting_over_the_vanilla_gems() {
    let Some(world) = open() else { return };
    let mut rt = runtime(&world);
    let me = rt.player();
    let petty = find(&world, *b"SLGM", "SoulGemPetty");
    let petty_filled = find(&world, *b"SLGM", "SoulGemPettyFilled");
    let grand_filled = find(&world, *b"SLGM", "SoulGemGrandFilled");
    let black = find(&world, *b"SLGM", "SoulGemBlack");
    let g = rt.soul_gem(petty_filled).expect("a petty soul gem");
    eprintln!("{g:?}");
    assert_eq!((g.soul, g.capacity), (1, 1));
    let e = rt.soul_gem(petty).expect("empty");
    assert_eq!((e.soul, e.capacity), (0, 1));
    let b = rt.soul_gem(black).expect("black");
    eprintln!("{b:?}");
    assert!(b.black && b.capacity == 5);

    let fire = find(&world, *b"WEAP", "EnchIronSwordFire01");
    let iron_sword = find(&world, *b"WEAP", "IronSword");
    rt.add_item(me, fire, 1);
    rt.set_actor_value(me, "enchanting", 15.0);
    let ench = rt.disenchant(fire).expect("disenchanted");
    assert_eq!(rt.item_count(me, fire), 0);
    assert_eq!(rt.known_enchantments(), vec![ench]);
    assert_eq!(rt.disenchant(fire), Err(EnchantBlock::NoItem));

    rt.add_item(me, iron_sword, 1);
    rt.add_item(me, grand_filled, 1);
    let plan = rt
        .enchant_plan(iron_sword, &[ench], grand_filled, 1.0)
        .expect("a plan");
    eprintln!("{plan:?}");
    assert!(plan.weapon);
    assert_eq!(plan.charge, 3000, "a grand soul");
    let made = rt
        .enchant(iron_sword, &[ench], grand_filled, 1.0, "")
        .expect("enchanted");
    assert_eq!(rt.item_count(me, made), 1);
    assert_eq!(rt.item_count(me, iron_sword), 0);
    assert_eq!(rt.item_count(me, grand_filled), 0);
    let info = rt.item_info(made).expect("a made sword");
    assert!(info.enchantment.is_some());
}

/// Vanilla Soul Trap: its effect is a script effect whose
/// `magicSoulTrapFXScript` calls `TrapSoul` when the target dies under
/// it. A person's soul is black and grand: it goes to the black soul
/// gem, not the grand one, stays on the gem's stack, and enchants.
#[test]
#[ignore]
fn soul_trap_runs_the_vanilla_script() {
    let Some(world) = open() else { return };
    let dir = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("data"));
    let vfs = Vfs::builder()
        .archives(
            ["Skyrim - Misc.bsa", "Update.bsa"]
                .iter()
                .map(|n| dir.join(n))
                .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs");
    let mut rt = Runtime::new(
        world.clone(),
        VfsScripts(Arc::new(vfs)),
        MemoryLog::default(),
    );
    let me = rt.player();
    let grand = find(&world, *b"SLGM", "SoulGemGrand");
    let black = find(&world, *b"SLGM", "SoulGemBlack");
    rt.add_item(me, grand, 1);
    rt.add_item(me, black, 1);
    let trap = rt.find_magic_item("SoulTrap").expect("the Soul Trap spell");
    let people: Vec<GlobalFormId> = world
        .ids_with_signature(*b"ACHR")
        .into_iter()
        .filter(|&a| rt.soul_of(a) == (5, true))
        .take(200)
        .collect();
    let victim = people
        .into_iter()
        .find(|&a| {
            let applied = rt.apply_magic(Cast {
                item: &trap,
                target: a,
                caster: Some(me),
                seconds: None,
                splash: false,
            });
            applied.effects > 0
        })
        .expect("a person under Soul Trap");
    let step = |rt: &mut Runtime| {
        for _ in 0..30 {
            rt.tick_magic(1.0 / 30.0);
            rt.advance_time(Duration::from_secs_f64(1.0 / 30.0), false, 0.0);
            rt.run_ops(200_000);
        }
    };
    step(&mut rt);
    assert!(rt.tempered(me, black).is_empty(), "alive yet");
    assert!(rt.kill(victim, Some(me)));
    step(&mut rt);
    assert_eq!(rt.tempered(me, black), vec![5]);
    assert!(rt.tempered(me, grand).is_empty());
    assert!(
        rt.take_crafting_events()
            .iter()
            .any(|e| matches!(e, CraftingEvent::SoulCaptured { gem } if *gem == black))
    );
    // The trapped soul enchants, and goes with the gem.
    let fire = find(&world, *b"WEAP", "EnchIronSwordFire01");
    let sword = find(&world, *b"WEAP", "IronSword");
    rt.add_item(me, fire, 1);
    let ench = rt.disenchant(fire).expect("disenchanted");
    rt.add_item(me, sword, 1);
    let plan = rt.enchant_plan(sword, &[ench], black, 1.0).expect("a plan");
    assert_eq!(plan.charge, 3000);
    let made = rt
        .enchant(sword, &[ench], black, 1.0, "")
        .expect("enchanted");
    assert_eq!(rt.item_count(me, made), 1);
    assert_eq!(rt.item_count(me, black), 0);
    assert!(rt.tempered(me, black).is_empty());
    // A weapon's Soul Trap landing with the killing blow: the death comes
    // before its script has run at all.
    let weapon = rt.find_magic_item("EnchWeaponSoulTrap01").expect("trap");
    rt.add_item(me, black, 1);
    let next = (world.ids_with_signature(*b"ACHR").into_iter())
        .filter(|&a| a != victim && rt.soul_of(a) == (5, true))
        .take(200)
        .collect::<Vec<_>>()
        .into_iter()
        .find(|&a| {
            let applied = rt.apply_magic(Cast {
                item: &weapon,
                target: a,
                caster: Some(me),
                seconds: None,
                splash: false,
            });
            applied.effects > 0
        })
        .expect("another person");
    assert!(rt.kill(next, Some(me)));
    step(&mut rt);
    assert_eq!(rt.tempered(me, black), vec![5]);
}

struct VfsScripts(Arc<Vfs>);

impl ScriptSource for VfsScripts {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
        self.0.read(&path).ok().map(|d| d.into_owned())
    }
}
