//! Harvesting on the game's own records: a mountain flower, a mushroom, a
//! snowberry bush, a Thieves Guild coin purse and an owned garlic braid,
//! each with the activate key; then a save and a load, and the cell's
//! reset. The masters' crops have no owner of their own, so the braid
//! stands for one. Needs SKYRIM_DATA.

use glam::Vec3;
use sky_game::sink::RecordingScene;
use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;
use sky_render::{Aabb, ModelLoader, ModelOptions, PickMesh, harvested_key};
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

const FLOWER: u32 = 0x0007_BF99;
const MUSHROOM: u32 = 0x0009_FB22;
const SNOWBERRY: u32 = 0x0002_AD89;
/// `TGCoinPurseLargeNEW` in Greywater Grotto.
const PURSE: u32 = 0x0008_F13A;
/// A `HangingGarlicBraid` of the Orcs of Largashbur.
const BRAID: u32 = 0x0002_EB99;
/// The meshes. The headless scene reads none by itself, and some plants
/// have no collision for the crosshair to meet, so those of everything
/// around are read here.
struct Meshes(ModelLoader);

impl Meshes {
    fn new() -> Meshes {
        let data = std::path::PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("data"));
        let setup = sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare")
            .expect("the archives");
        Meshes(ModelLoader::new(setup.vfs, ModelOptions::default()))
    }

    fn around(&self, r: &mut Headless, at: Vec3) {
        // One local box for every model, big enough for any: the
        // triangles decide.
        r.scene.bounds = Some(Aabb {
            min: Vec3::splat(-600.0),
            max: Vec3::splat(600.0),
        });
        let near: Vec<String> = r
            .scene
            .instances
            .iter()
            .filter(|i| i.transform.w_axis.truncate().distance(at) < 600.0)
            .map(|i| i.model.clone())
            .collect();
        for key in near {
            if !r.scene.picks.contains_key(&key)
                && let Ok(model) = self.0.load(&key)
            {
                let pick = PickMesh::from_model(&model, false);
                r.scene.picks.insert(key, pick);
            }
        }
    }

    /// What a harvest leaves: the mushroom's switched mesh, no flower.
    fn check_harvested(&self) {
        let shapes = |key: &str| self.0.load(key).expect("the mesh").shapes;
        let flower = harvested_key("meshes/plants/floramountainflower01blue.nif", true);
        assert_eq!(shapes(&flower).len(), 0);
        let whole = "meshes/plants/floramushroom01.nif";
        let picked = shapes(&harvested_key(whole, false));
        assert_ne!(picked[0].block, shapes(whole)[0].block);
    }
}

const GREEN_THUMB: u32 = 0x0010_5F2E;
const GOLD: u32 = 0x0000_000F;

fn id(r: u32) -> GlobalFormId {
    GlobalFormId(r.into())
}

fn at(r: &Headless, what: GlobalFormId) -> Vec3 {
    let rt = r.session.runtime().expect("runtime");
    rt.placement(what).expect("placed").position.into()
}

fn harvested(r: &Headless, what: u32) -> bool {
    let rt = r.session.runtime().expect("runtime");
    rt.is_harvested(id(what))
}

fn count(r: &Headless, form: GlobalFormId) -> u32 {
    let rt = r.session.runtime().expect("runtime");
    rt.item_count(rt.player(), form)
}

/// What the player carries, all told.
fn carried(r: &Headless) -> u64 {
    let rt = r.session.runtime().expect("runtime");
    let all = rt.peek_inventory(rt.player());
    all.items.values().map(|&n| u64::from(n)).sum()
}

fn stat(r: &Headless, name: &str) -> i32 {
    r.session.runtime().expect("runtime").query_stat(name)
}

/// Whether the scene shows a picked mushroom.
fn picked(r: &Headless) -> bool {
    shows_picked(&r.scene)
}

fn shows_picked(scene: &RecordingScene) -> bool {
    let picked = harvested_key("meshes/plants/floramushroom01.nif", false);
    scene.instances.iter().any(|i| i.model == picked)
}

/// Puts the player by `what`.
fn go(r: &mut Headless, what: u32, (x, y, z): (i32, i32, i32)) {
    let said = r
        .session
        .console(&format!("player.moveto {what:08x} {x} {y} {z}"));
    let target = id(what);
    r.until(&format!("by {what:08x}: {said}"), 180, |s, _| {
        let near = s.runtime().is_some_and(|rt| {
            let to = rt.placement(target).map(|p| Vec3::from(p.position));
            to.is_some_and(|to| to.distance(s.camera().position) < 400.0)
        });
        near && s.stands()
    });
    r.wait(90);
}

/// Looks at `what` from where the player stands, at the first height
/// above its origin that the crosshair has words for (a plant's leaves
/// have gaps), and presses the activate key. The words before the press.
fn activate(r: &mut Headless, meshes: &Meshes, what: u32, name: &str) -> Option<String> {
    let origin = at(r, id(what));
    meshes.around(r, origin);
    let mut prompt = None;
    let sides = [0.0, 6.0, -6.0, 14.0, -14.0, 24.0, -24.0, 36.0, -36.0];
    'aim: for side in sides {
        for up in (-44..80).step_by(5) {
            r.face(origin + Vec3::new(0.0, side, up as f32));
            r.wait(1);
            prompt = r.session.crosshair_prompt().map(str::to_owned);
            if prompt.as_ref().is_some_and(|p| p.contains(name)) {
                break 'aim;
            }
        }
    }
    if prompt.as_ref().is_some_and(|p| p.contains(name)) {
        r.tap(KeyCode::KeyE);
        r.wait(10);
    }
    prompt
}

/// Harvests `what` and returns how many things the player gained.
fn harvest(r: &mut Headless, meshes: &Meshes, what: u32, name: &str) -> u64 {
    let before = carried(r);
    // From whichever side has it in the open.
    let mut prompt = String::new();
    // Level with it, then from below (the braid hangs head high).
    let sides = [(-90, 0), (90, 0), (0, -90), (0, 90)];
    for from in sides
        .map(|(x, y)| (x, y, 0))
        .into_iter()
        .chain(sides.map(|(x, y)| (x, y, -120)))
    {
        go(r, what, from);
        prompt = activate(r, meshes, what, name).unwrap_or_default();
        if harvested(r, what) {
            break;
        }
    }
    assert!(harvested(r, what), "{what:08x} not harvested ({prompt:?})");
    eprintln!("{what:08x}: {prompt:?}");
    // The prompt is picked again within a quarter of a second, and is
    // the harvested plant's no more.
    r.until("no prompt", 30, |s, _| {
        s.crosshair_prompt() != Some(prompt.as_str())
    });
    carried(r) - before
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn plants_and_purses_are_harvested_saved_and_grow_back() {
    let Some(mut r) = start(Place::Cell("WhiterunDragonsreachBasement"), |_| {}) else {
        return;
    };
    let meshes = Meshes::new();
    meshes.check_harvested();
    // A save from before, loaded over the harvest, has the plant whole.
    r.quicksave();
    assert_eq!(harvest(&mut r, &meshes, MUSHROOM, "Fly Amanita"), 1);
    assert!(picked(&r), "the picked mesh");
    r.quickload();
    assert!(!harvested(&r, MUSHROOM), "whole again");
    // The runtime is swapped at once; what the scene shows of it follows
    // over the next frames, fewer a frame on a busy machine.
    r.until("the whole mushroom", 30, |_, scene| !shows_picked(scene));
    let ingredients = stat(&r, "Ingredients Harvested");
    assert_eq!(harvest(&mut r, &meshes, MUSHROOM, "Fly Amanita"), 1);
    assert_eq!(stat(&r, "Ingredients Harvested"), ingredients + 1);
    // Harvested: nothing more to take.
    let rt = r.session.runtime_mut().expect("runtime");
    let player = rt.player();
    assert_eq!(rt.harvest(id(MUSHROOM), player, 2), None);

    assert_eq!(harvest(&mut r, &meshes, FLOWER, "Mountain Flower"), 1);
    assert_eq!(harvest(&mut r, &meshes, SNOWBERRY, "Snowberry"), 1);
    let gold = count(&r, id(GOLD));
    harvest(&mut r, &meshes, PURSE, "Coin Purse");
    assert!(count(&r, id(GOLD)) > gold + 1, "a purse of gold");
    let stolen = stat(&r, "Items Stolen");
    assert!(harvest(&mut r, &meshes, BRAID, "Garlic") >= 1);
    assert!(stat(&r, "Items Stolen") > stolen, "an owned braid");

    r.quicksave();
    let all = [MUSHROOM, FLOWER, SNOWBERRY, PURSE, BRAID];
    r.quickload();
    for what in all {
        assert!(harvested(&r, what), "{what:08x} after the load");
    }

    // Time alone, with the player there, grows nothing back.
    go(&mut r, MUSHROOM, (-90, 0, 0));
    r.session.pass_time(24.0 * 31.0);
    r.wait(10);
    assert!(harvested(&r, MUSHROOM) && picked(&r), "still picked");

    // Away while the respawn time passes, and back. A place left is kept
    // as it was, so that its cell is not assembled and does not reset,
    // for 30 s or until more places than are kept have been left since:
    // three are, the basement the first.
    go(&mut r, FLOWER, (-90, 0, 0));
    go(&mut r, PURSE, (-90, 0, 0));
    r.console("coc WhiterunBanneredMare");
    let inn = r.session.world().interior_id("WhiterunBanneredMare");
    let inn = SpaceKey::Interior(inn.expect("the inn"));
    r.until("the inn", 180, |s, _| s.space() == inn && s.stands());
    r.wait(10);
    r.session.pass_time(24.0 * 31.0);
    go(&mut r, MUSHROOM, (-90, 0, 0));
    assert!(!harvested(&r, MUSHROOM), "grown back");
    // Grown again, and Green Thumb gathers two.
    let rt = r.session.runtime_mut().expect("runtime");
    let player = rt.player();
    assert!(rt.add_perk(player, id(GREEN_THUMB)), "the perk");
    assert_eq!(harvest(&mut r, &meshes, MUSHROOM, "Fly Amanita"), 2);
}
