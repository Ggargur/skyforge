//! A body wears what is left on it: a guard, a bandit and a corpse placed
//! dead are stripped, saved, loaded and left. Needs SKYRIM_DATA.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it looted_real:: -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::combat::Gear;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_render::ActorRecipe;
use sky_runtime::form_handle;
use sky_world::World;
use sky_world::actors::AppearanceOptions;
use winit::keyboard::KeyCode;

use crate::common::Headless;

/// The biped slots 30 (head), 31 (hair), 42 (circlet): a helmet's.
const HELMET: u32 = 1 | 1 << 1 | 1 << 12;
/// Slot 32.
const CUIRASS: u32 = 1 << 2;
/// Slot 37.
const BOOTS: u32 = 1 << 7;
/// `ArmorEbonyCuirass`.
const BETTER: GlobalFormId = GlobalFormId(0x13961);
/// Gold (`Gold001`).
const GOLD: GlobalFormId = GlobalFormId(0xF);

fn drawn(scene: &RecordingScene, actor: GlobalFormId) -> Option<Arc<ActorRecipe>> {
    let key = sky_game::adapt::actor_key(actor);
    let mut of = scene.instances.iter().filter(|i| i.model == key);
    let recipe = of.next()?.actor.clone();
    assert!(of.next().is_none(), "drawn once");
    recipe
}

fn models(r: &ActorRecipe) -> Vec<String> {
    r.parts
        .iter()
        .map(|p| p.model.to_ascii_lowercase())
        .collect()
}

/// The models only `form` brings to `actor`, among the pieces of `gear`.
fn models_of(
    world: &World<'_>,
    actor: GlobalFormId,
    gear: &Gear,
    form: GlobalFormId,
) -> Vec<String> {
    let base = world.placed_actor(actor).expect("placed").base;
    let look = |skip: Option<GlobalFormId>| {
        let worn = gear.armor.iter().filter_map(|a| a.form);
        let options = AppearanceOptions {
            worn: Some(worn.filter(|&f| Some(f) != skip).collect()),
            ..AppearanceOptions::default()
        };
        let a = world
            .actor_appearance_with(base, actor, &options)
            .expect("look");
        models(&sky_game::adapt::actor_recipe(&a))
    };
    let bare = look(Some(form));
    let mut own = look(None);
    own.retain(|m| !bare.contains(m));
    own
}

/// Whether the skin under slot 32 is drawn (a male's or female's body
/// model has that slot hidden by what covers it).
fn chest_shows(r: &ActorRecipe) -> bool {
    r.parts
        .iter()
        .any(|p| p.model.to_ascii_lowercase().contains("body_") && p.hidden_slots & CUIRASS == 0)
}

fn press(r: &mut Headless, key: KeyCode) {
    r.step(&Input::press(key));
    r.step(&Input::release(key));
}

fn steps(r: &mut Headless) {
    for _ in 0..60 {
        r.step(&Input::default());
    }
}

/// In `name`, the actor `pick` accepts is killed if need be and stripped
/// of its cuirass, boots and helmet (those of them it has). `traded`: a
/// trade has dressed it.
fn strip_one(name: &str, traded: bool, pick: impl Fn(&World<'_>, GlobalFormId) -> bool) {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let cell = sky_game::setup::load_cell(&PathBuf::from(data), None, None, name).expect("cell");
    let world = cell.world.clone();
    let wears = |id| {
        let a = world.placed_actor(id)?;
        let gear = Gear::of(&a.appearance);
        gear.armor
            .iter()
            .any(|a| a.slots & CUIRASS != 0)
            .then_some(gear)
    };
    let (who, gear) = cell
        .refs
        .iter()
        .filter(|r| !r.initially_disabled && r.enable_parent.is_none())
        .find_map(|r| Some((r.id, wears(r.id).filter(|_| pick(&world, r.id))?)))
        .unwrap_or_else(|| panic!("no one to strip in {name}"));
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.ui.on = false;
    config.lod = false;
    let mut r = Headless {
        session: Session::interior(cell, config),
        scene: RecordingScene::default(),
        dir,
    };
    r.until("it drawn", 120, |s, scene| {
        s.stands() && drawn(scene, who).is_some()
    });
    let rt = r.session.runtime_mut().expect("runtime");
    if traded {
        rt.fill_inventory(who);
        rt.set_dressed(who);
        // A better one given and taken back is no loss: it dies in its own.
        rt.add_item(who, BETTER, 1);
        assert_eq!(rt.remove_item(who, BETTER, 1), 1);
    }
    if !rt.is_dead(who) {
        assert!(rt.kill_outright(who, None));
    }
    rt.fill_inventory(who);
    rt.add_item(who, GOLD, 5);
    steps(&mut r);
    let dressed = drawn(&r.scene, who).expect("drawn");
    assert!(dressed.dead);
    let quick = r.save_path();
    press(&mut r, KeyCode::F5);
    r.until("the quicksave", 60, |_, _| quick.exists());
    let before = std::fs::read(&quick).expect("save");

    let count = (r.scene.added, r.scene.removed);
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    assert_eq!(rt.transfer(who, me, GOLD, 5), 5);
    steps(&mut r);
    assert!(
        Arc::ptr_eq(&dressed, &drawn(&r.scene, who).expect("drawn")),
        "gold taken: not rebuilt"
    );

    let mut gone = Vec::new();
    for slot in [CUIRASS, BOOTS, HELMET] {
        let Some(piece) = gear.armor.iter().find(|a| a.slots & slot != 0) else {
            continue;
        };
        let form = piece.form.expect("a record");
        let own = models_of(&world, who, &gear, form);
        let rt = r.session.runtime_mut().expect("runtime");
        assert!(rt.transfer(who, me, form, u32::MAX) > 0, "{form:?}");
        steps(&mut r);
        let now = drawn(&r.scene, who).expect("drawn");
        let parts = models(&now);
        eprintln!("{name} {:x}: took {:x}: {own:?}", who.0, form.0);
        assert!(
            own.iter().all(|m| !parts.contains(m)),
            "{own:?} in {parts:?}"
        );
        gone.extend(own);
    }
    assert!(!gone.is_empty(), "nothing showed");
    let bare = drawn(&r.scene, who).expect("drawn");
    assert!(
        !chest_shows(&dressed) && chest_shows(&bare),
        "{:?}",
        models(&bare)
    );
    assert!(bare.dead);
    assert_eq!(bare.placed_pose.is_some(), dressed.placed_pose.is_some());
    assert_eq!(
        (r.scene.added, r.scene.removed),
        count,
        "it lies where it was: neither taken out nor added"
    );
    // A piece put back is not shown.
    let cuirass = gear.armor.iter().find(|a| a.slots & CUIRASS != 0);
    let cuirass = cuirass.and_then(|a| a.form).expect("a cuirass");
    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.transfer(me, who, cuirass, 1), 1);
    steps(&mut r);
    assert_eq!(models(&drawn(&r.scene, who).expect("drawn")), models(&bare));

    let bare_parts = models(&bare);
    let is_bare = |scene: &RecordingScene| {
        drawn(scene, who).is_some_and(|a| models(&a) == bare_parts && a.dead)
    };
    press(&mut r, KeyCode::F5);
    r.until("the second quicksave", 60, |_, _| {
        std::fs::read(&quick).is_ok_and(|s| s != before)
    });
    let after = std::fs::read(&quick).expect("save");
    // The save from before, over this game: dressed again.
    std::fs::write(&quick, &before).expect("put back");
    press(&mut r, KeyCode::F9);
    let dressed_parts = models(&dressed);
    r.until("the load", 120, |s, scene| {
        s.stands() && drawn(scene, who).is_some_and(|a| models(&a) == dressed_parts)
    });
    steps(&mut r);
    assert_eq!(models(&drawn(&r.scene, who).expect("drawn")), dressed_parts);
    // And the one from after: bare.
    std::fs::write(&quick, &after).expect("put back");
    press(&mut r, KeyCode::F9);
    r.until("the other load", 120, |s, scene| {
        s.stands() && is_bare(scene)
    });
    // Out of the cell and back.
    let inside = r.session.space();
    r.session.use_nearest_door();
    r.until("outside", 180, |s: &mut Session<FakeAudio>, _| {
        s.space() != inside && s.stands()
    });
    r.session.use_nearest_door();
    r.until("back", 180, |s, scene| {
        s.space() == inside && s.stands() && drawn(scene, who).is_some()
    });
    steps(&mut r);
    assert!(
        is_bare(&r.scene),
        "{:?}",
        drawn(&r.scene, who).map(|a| models(&a))
    );
}

fn base_named(world: &World<'_>, actor: GlobalFormId, part: &str) -> bool {
    world
        .placed_actor(actor)
        .and_then(|a| world.edid_of(a.base))
        .is_some_and(|e| e.to_ascii_lowercase().contains(part))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_guards_body_loses_what_is_taken() {
    strip_one("DragonBridgePenitusOculatusOutpost", false, |w, a| {
        base_named(w, a, "guard")
    });
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bandits_body_loses_what_is_taken() {
    strip_one("EmbershardMine01", false, |w, a| base_named(w, a, "bandit"));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_corpse_placed_dead_loses_what_is_taken() {
    strip_one("BleakFallsBarrow01", false, |w, a| {
        w.placed_actor(a).is_some_and(|a| a.flags.starts_dead)
    });
}

/// One a trade dressed, dead: a load from before the looting dresses it
/// again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_traded_body_loses_what_is_taken() {
    strip_one("EmbershardMine01", true, |w, a| base_named(w, a, "bandit"));
}

/// Balgruuf in an outfit a script set: stripped as a body, he puts on no
/// other armor he carries. Stripped alive, a bandit dies bare; brought
/// back, he is drawn as before.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_outfit_a_spare_and_a_living_one() {
    /// `ArmorBalgruufSteelPlateNoHelmetOutfit`, `ArmorIronCuirass`,
    /// `HuntingBow`, `IronArrow`.
    const OUTFIT: GlobalFormId = GlobalFormId(0x101D9F);
    const SPARE: GlobalFormId = GlobalFormId(0x12E49);
    const BOW: GlobalFormId = GlobalFormId(0x13985);
    const ARROW: GlobalFormId = GlobalFormId(0x1397D);
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let cell = sky_game::setup::load_cell(&PathBuf::from(data), None, None, "WhiterunDragonsreach")
        .expect("Dragonsreach");
    let world = cell.world.clone();
    let named = |part: &str| {
        cell.refs
            .iter()
            .find(|r| base_named(&world, r.id, part))
            .unwrap_or_else(|| panic!("{part}"))
            .id
    };
    let (jarl, other) = (named("balgruufthegreater"), named("hrongar"));
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.ui.on = false;
    config.lod = false;
    let mut r = Headless {
        session: Session::interior(cell, config),
        scene: RecordingScene::default(),
        dir,
    };
    r.until("them", 120, |s, scene| {
        s.stands() && drawn(scene, jarl).is_some() && drawn(scene, other).is_some()
    });
    let at_first = models(&drawn(&r.scene, other).expect("drawn"));
    let rt = r.session.runtime_mut().expect("runtime");
    let who = ObjRef::new(form_handle(jarl), "Actor");
    let outfit = Value::Object(ObjRef::new(form_handle(OUTFIT), "Outfit"));
    rt.vm_mut()
        .call_method(who, "SetOutfit", vec![outfit, Value::Bool(false)]);
    steps(&mut r);
    let rt = r.session.runtime_mut().expect("runtime");
    let pieces = rt.outfit_pieces(jarl).expect("set");
    for form in [SPARE, BOW, ARROW] {
        rt.add_item(jarl, form, 1);
    }
    // The other one is stripped by a script while he lives.
    rt.fill_inventory(other);
    let me = rt.player();
    for (form, n) in rt.inventory(other).items {
        rt.transfer(other, me, form, n);
    }
    assert!(rt.kill_outright(jarl, None));
    steps(&mut r);
    let dressed = drawn(&r.scene, jarl).expect("drawn");
    assert_eq!(models(&drawn(&r.scene, other).expect("drawn")), at_first);
    let rt = r.session.runtime_mut().expect("runtime");
    for (form, _) in &pieces {
        rt.transfer(jarl, me, *form, u32::MAX);
    }
    assert_eq!(rt.transfer(jarl, me, ARROW, 1), 1);
    assert!(rt.kill_outright(other, None));
    steps(&mut r);
    let bare = models(&drawn(&r.scene, jarl).expect("drawn"));
    let spare = world
        .actor_appearance_with(
            world.placed_actor(jarl).expect("placed").base,
            jarl,
            &AppearanceOptions {
                worn: Some(vec![SPARE]),
                ..AppearanceOptions::default()
            },
        )
        .expect("look");
    let spare = models(&sky_game::adapt::actor_recipe(&spare));
    assert!(!chest_shows(&dressed));
    assert!(
        chest_shows(&drawn(&r.scene, jarl).expect("drawn")),
        "{bare:?}"
    );
    assert_ne!(bare, spare, "the spare is not put on");
    let bow = |parts: &[String]| parts.iter().any(|m| m.ends_with("bow.nif"));
    assert!(bow(&bare), "without its arrows: {bare:?}");
    let fallen = models(&drawn(&r.scene, other).expect("drawn"));
    assert_ne!(fallen, at_first, "he died as the script left him");
    let who = ObjRef::new(form_handle(other), "Actor");
    let rt = r.session.runtime_mut().expect("runtime");
    rt.vm_mut().call_method(who, "Resurrect", vec![]);
    r.until("up again", 120, |_, scene| {
        drawn(scene, other).is_some_and(|a| !a.dead && models(&a) == at_first)
    });
}
