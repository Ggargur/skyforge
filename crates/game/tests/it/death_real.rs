//! Death and blood over the vanilla data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it death_real:: -- --ignored --nocapture`
//!
//! - every impact data set (`IPDS`) and impact (`IPCT`) resolves, their
//!   decal textures, effect models and sounds exist;
//! - every race's struck material (`NAM4`) resolves to an impact for a
//!   blade;
//! - the settings of the blood on the screen are the masters', and its
//!   two pictures are there and decode;
//! - corpses placed "starts dead" with a ragdoll pose (`XRGD`) start
//!   lying in it;
//! - a body in a cell it walked into stays there while that cell is shown.

use std::path::PathBuf;

use glam::Vec3;
use sky_game::adapt;
use sky_game::impacts::{Impacts, Striker};
use sky_game::physics::vfs_source;
use sky_game::setup::load_cell;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_physics::{CollisionWorld, PlacedBone};
use sky_world::World;

use crate::common::Headless;
use crate::common::real::{Place, start};

fn data() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

fn by_edid(world: &World<'_>, sig: [u8; 4], edid: &str) -> GlobalFormId {
    world
        .ids_with_signature(sig)
        .into_iter()
        .find(|&id| {
            world
                .edid_of(id)
                .is_some_and(|e| e.eq_ignore_ascii_case(edid))
        })
        .unwrap_or_else(|| panic!("{edid}"))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_vanilla_impact_resolves() {
    let Some(data) = data() else { return };
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let (world, vfs) = (setup.world, setup.vfs);
    let mut impacts = Impacts::new(world.clone());
    let sets = world.ids_with_signature(*b"IPDS");
    assert!(sets.len() > 50, "{} impact sets", sets.len());
    let (mut entries, mut decals, mut models, mut sounds) = (0, 0, 0, 0);
    let mut missing = Vec::new();
    for set in &sets {
        let s = impacts
            .set(*set)
            .unwrap_or_else(|| panic!("set {set:?} reads"));
        for (&material, &impact) in s.iter() {
            entries += 1;
            assert!(
                impacts.parent(material).is_some() || world.edid_of(material).is_some(),
                "material {material:?}"
            );
            let i = impacts
                .impact(impact)
                .unwrap_or_else(|| panic!("impact {impact:?} of {set:?}"));
            if let Some(d) = &i.decal {
                decals += 1;
                let p = format!("textures\\{}", d.diffuse);
                if !vfs.exists(&p) {
                    missing.push(p);
                }
            }
            if let Some(m) = &i.model {
                models += 1;
                let p = format!("meshes\\{m}");
                if !vfs.exists(&p) {
                    missing.push(p);
                }
            }
            if let Some(s) = i.sound {
                sounds += 1;
                assert!(
                    sky_game::audio::bank::read_sound(&world, s).is_some(),
                    "{}: sound {s:?}",
                    i.edid
                );
            }
        }
    }
    println!(
        "{} sets, {entries} entries: {decals} with decals, {models} with models, {sounds} with sounds",
        sets.len()
    );
    missing.sort();
    missing.dedup();
    // The vanilla data names one effect model it does not ship.
    const KNOWN_MISSING: [&str; 1] = ["meshes\\Effects\\ImpactEffects\\FootImpactDust01.nif"];
    missing.retain(|m| !KNOWN_MISSING.iter().any(|k| k.eq_ignore_ascii_case(m)));
    assert!(missing.is_empty(), "missing files: {missing:?}");
    assert!(decals > 0 && models > 0 && sounds > 0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_blade_on_every_race_has_an_impact() {
    let Some(data) = data() else { return };
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let (world, vfs) = (setup.world, setup.vfs);
    let mut impacts = Impacts::new(world.clone());
    let sword = by_edid(&world, *b"WEAP", "IronSword");
    let nord = by_edid(&world, *b"RACE", "NordRace");
    // The iron sword on a Nord: the blade on flesh, with its blood.
    let hit = impacts
        .blow(Striker::Weapon(sword), Some(nord), Some(nord), None)
        .expect("a blade on a Nord");
    assert_eq!(hit.edid, "WPNBlade1HandVsFleshImpact");
    let decal = hit.decal.as_ref().expect("blood");
    assert!(
        decal.diffuse.to_ascii_lowercase().contains("blood"),
        "{decal:?}"
    );
    assert!(decal.data.max_width > 0.0, "{decal:?}");
    assert!(hit.sound.is_some(), "{hit:?}");
    // Its spray: a particle system with a texture that exists.
    let model = hit.model.as_deref().expect("a spray");
    let mut fx = sky_game::hit_effects::HitEffects::default();
    let addons = impacts.addons();
    assert!(addons.len() > 50, "{} addon nodes", addons.len());
    let spray = fx.spray_blocking(model, &addons, |p| vfs.read(p).ok().map(|b| b.into_owned()));
    assert!(!spray.is_empty(), "{model}: no particle system");
    for e in spray.iter() {
        let texture = sky_render::material::texture_path(&e.texture).expect("a texture");
        assert!(vfs.exists(&texture), "{e:?}");
        assert!(e.cells.iter().all(|c| c[2] > c[0] && c[3] > c[1]), "{e:?}");
        assert!(e.life_span > 0.0 && e.count > 0, "{e:?}");
        // Read from the model: its birth rate, scale and colour
        // modifiers, and gravity that pulls down.
        assert!(e.rate > 0.0, "{e:?}");
        assert!(e.scale.len() > 2, "{e:?}");
        assert!(e.fade.fade_out > 0.0, "{e:?}");
        assert!(e.gravity.z <= 0.0, "{e:?}");
    }
    // A blade's blow plays 0.11 s: some tens of particles in all, not
    // every system's pool at once.
    let emitted: f32 = spray.iter().map(|e| e.rate * hit.data.duration).sum();
    println!("a blade's blow emits {emitted} particles");
    assert!((20.0..=120.0).contains(&emitted), "{emitted}");
    println!("{model}: {spray:#?}");
    // Blocked by a shield: the shield's material.
    let shield = by_edid(&world, *b"ARMO", "ArmorIronShield");
    let blocked = impacts
        .blow(Striker::Weapon(sword), Some(nord), Some(nord), Some(shield))
        .expect("a blade on a shield");
    assert!(blocked.edid.contains("Shield"), "{}", blocked.edid);
    // Every race with a struck material has an impact for a blade, but
    // for a few that are never struck (InvisibleRace).
    let (mut races, mut without, mut unstruck) = (0, Vec::new(), Vec::new());
    for race in world.ids_with_signature(*b"RACE") {
        let r = impacts.race(race);
        let name = world.edid_of(race).unwrap_or_default();
        if r.material.is_none() {
            without.push(name);
            continue;
        }
        races += 1;
        if impacts
            .blow(Striker::Weapon(sword), Some(nord), Some(race), None)
            .is_none()
        {
            unstruck.push(name);
        }
    }
    println!(
        "{races} races with a material; without: {}; no blade impact: {}",
        without.join(", "),
        unstruck.join(", ")
    );
    for must in [
        "NordRace",
        "ImperialRace",
        "BretonRace",
        "RedguardRace",
        "HighElfRace",
        "DarkElfRace",
        "WoodElfRace",
        "OrcRace",
        "ArgonianRace",
        "KhajiitRace",
        "DraugrRace",
        "WolfRace",
        "SkeeverRace",
        "SkeletonRace",
    ] {
        assert!(
            !unstruck.iter().chain(&without).any(|r| r == must),
            "{must}"
        );
    }
    assert!(unstruck.len() * 20 < races, "{unstruck:?}");
    assert!(races > 50, "{races}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn starts_dead_corpses_lie_in_their_ragdoll_pose() {
    let Some(data) = data() else { return };
    let setup = load_cell(&data, None, None, "BleakFallsBarrow01").expect("cell");
    let records = setup
        .world
        .interior("BleakFallsBarrow01")
        .expect("assemble");
    let corpses: Vec<_> = records
        .actors
        .iter()
        .filter(|a| a.flags.starts_dead && !a.ragdoll.is_empty())
        .collect();
    // The two dead bandits and Thomas, and the skeletons and skeevers.
    assert!(corpses.len() >= 10, "{} corpses", corpses.len());
    let mut w = CollisionWorld::with_layers(vfs_source(setup.vfs.clone()), 2, Default::default());
    let mut humans = 0;
    for (n, a) in corpses.iter().enumerate() {
        let skeleton = a.appearance.skeleton.clone();
        if !skeleton.contains("actors/character/character assets") {
            continue;
        }
        humans += 1;
        let xf = adapt::model_matrix(&a.transform);
        let placed: Vec<PlacedBone> = adapt::placed_pose(&a.ragdoll)
            .expect("a pose")
            .iter()
            .map(|&(position, rotation)| PlacedBone { position, rotation })
            .collect();
        let key = 100 + n as u64;
        assert_eq!(w.add_placed_ragdoll(key, &skeleton, xf, &placed), 18);
        // Standing, every body's up is the world's up; lying, the trunk's
        // and the legs' are near level.
        let ups: Vec<f32> = w
            .ragdoll(key)
            .expect("ragdoll")
            .iter()
            .map(|b| b.transform.transform_vector3(Vec3::Z).normalize().z.abs())
            .collect();
        let mut sorted = ups.clone();
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];
        println!(
            "{:?} at {:?}: median |up.z| {median:.2} ({ups:.2?})",
            a.reference, a.transform.position
        );
        assert!(median < 0.7, "{:?} stands: {ups:?}", a.reference);
    }
    assert!(humans >= 3, "{humans} human corpses");
}

/// The blood on the screen over the vanilla data: the settings read from
/// the masters, and the colour and alpha atlases exist and decode.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_screen_blood_settings_and_pictures_are_there() {
    use sky_game::screen_blood::{ALPHA_TEXTURE, COLOR_TEXTURE, ScreenBlood, ScreenBloodSettings};
    let Some(data) = data() else { return };
    let setup = load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let s = ScreenBloodSettings::read(&setup.world);
    assert_eq!(s, ScreenBloodSettings::default(), "the masters' values");
    assert_eq!(s.max_count, 25);
    for path in [COLOR_TEXTURE, ALPHA_TEXTURE] {
        let bytes = setup
            .vfs
            .read(path)
            .unwrap_or_else(|e| panic!("{path}: {e}"));
        let dds = sky_dds::Dds::parse(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert!(dds.width() >= 256 && dds.height() >= 256, "{path}");
        sky_render::TextureUpload::from_dds(&dds).unwrap_or_else(|e| panic!("{path}: {e}"));
    }
    // A hit puts a splat on the screen; it fades away in the duration.
    let mut blood = ScreenBlood::new(s);
    blood.hit();
    assert_eq!(blood.count(), 1);
    assert!(blood.frame().is_some());
    blood.update(s.duration + 1.0);
    assert_eq!(blood.count(), 0);
}

/// One killed in a cell it walked into stays there to be seen while that
/// cell is shown, whatever the cell of its record does.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_body_outlasts_the_cell_it_walked_out_of() {
    // A cow of the exterior cell (5, -12), Riverwood.
    const COW: GlobalFormId = GlobalFormId(0x0006_0B22);
    let Some(mut r) = start(Place::Grid("Tamriel", (5, -12)), |_| {}) else {
        return;
    };
    r.console("tgm");
    let key = adapt::actor_key(COW);
    r.until("the cow", 600, |_, scene| scene.count(&key) == 1);
    // The player to `x` units east of where the cow's record has it,
    // from above the ground (Riverwood's map marker is the anchor).
    let go = |r: &mut Headless, x: f32| {
        let object = |id| ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
        let rt = r.session.runtime_mut().expect("runtime");
        let player = rt.player();
        let args = vec![
            Value::Object(object(GlobalFormId(0x0001_62A4))),
            Value::Float(711.0 + x),
            Value::Float(-1948.0),
            Value::Float(4000.0),
            Value::Bool(false),
        ];
        rt.vm_mut().call_method(object(player), "MoveTo", args);
        r.wait(400);
    };
    // The cow comes into the cell east of its own, and is killed there.
    go(&mut r, 4096.0);
    let object = |id| ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
    let rt = r.session.runtime_mut().expect("runtime");
    let player = Value::Object(object(rt.player()));
    let off = [200.0, 0.0, 20.0].map(Value::Float);
    let args = [player].into_iter().chain(off).collect();
    rt.vm_mut().call_method(object(COW), "MoveTo", args);
    r.wait(120);
    // With the world held, as under the console: the AI is not told, and
    // goes on listing the dead.
    r.session.pause_world(true);
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.kill_outright(COW, None));
    r.wait(5);
    r.session.pause_world(false);
    r.wait(120);
    // Its own cell goes (the one it lies in stays), and comes back.
    go(&mut r, 5.0 * 4096.0);
    assert_eq!(r.scene.count(&key), 1, "its record's cell gone");
    go(&mut r, 4096.0);
    assert_eq!(r.scene.count(&key), 1, "its record's cell back");
    r.quicksave();
    r.wait(30);
    r.quickload();
    r.wait(400);
    assert_eq!(r.scene.count(&key), 1, "after a load");
    // The cell it lies in goes (its own stays), and comes back.
    go(&mut r, -4.0 * 4096.0);
    assert_eq!(r.scene.count(&key), 0, "far from it");
    go(&mut r, 4096.0);
    assert_eq!(r.scene.count(&key), 1, "the cell it lies in back");
}
