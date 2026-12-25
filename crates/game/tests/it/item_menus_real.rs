//! The item menus over the vanilla masters and movies. Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_game::item_menus::{ItemsContext, ItemsView};
use sky_game::names::Names;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_ui::{HudState, UiAssets, UiKey, UiLayer, UiOptions};
use sky_world::World;

/// `WhiterunBanneredMare`'s wardrobe.
const WARDROBE: u64 = 0x616DF;

struct Fixture {
    world: Arc<World<'static>>,
    names: Names,
    rt: Runtime,
    view: ItemsView,
    ui: UiLayer,
}

fn fixture() -> Fixture {
    let dir = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let setup = sky_game::setup::load_cell(&dir, None, None, "WhiterunBanneredMare").expect("cell");
    let world = setup.world.clone();
    let (names, _) = Names::load(&world, &setup.vfs, "english");
    let ui = UiLayer::new(
        UiAssets::from_vfs(setup.vfs.clone()),
        None,
        (1280, 720),
        UiOptions::default(),
    );
    let rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
    Fixture {
        world,
        names,
        rt,
        view: ItemsView::default(),
        ui,
    }
}

impl Fixture {
    /// The game's frames: the movies, then what they asked for.
    fn frames(&mut self, n: usize) {
        let nobody = |_: &Runtime| Vec::new();
        let state = HudState::default();
        for _ in 0..n {
            self.ui.update(Duration::from_millis(33), &state);
            let mut cx = ItemsContext {
                rt: &mut self.rt,
                world: &self.world,
                names: Some(&self.names),
                witnesses: &nobody,
            };
            self.view.update(&mut cx, Some(&mut self.ui));
        }
    }

    fn tap(&mut self, key: UiKey) {
        self.ui.key(key, true);
        self.frames(1);
        self.ui.key(key, false);
        self.frames(2);
    }

    fn open_container(&mut self, container: GlobalFormId) {
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut self.rt,
            world: &self.world,
            names: Some(&self.names),
            witnesses: &nobody,
        };
        self.view
            .open_container(&mut cx, Some(&mut self.ui), container);
        self.frames(30);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn take_all_closes_the_containers_menu() {
    let mut f = fixture();
    let wardrobe = GlobalFormId(WARDROBE);
    let me = f.rt.player();
    for round in 0..2 {
        f.open_container(wardrobe);
        assert!(f.ui.open_item_menu().is_some(), "round {round}");
        let held = f.rt.inventory(wardrobe).items;
        if round == 0 {
            assert!(!held.is_empty(), "the wardrobe holds something");
        }
        let had = f.rt.inventory(me).items;
        f.tap(UiKey::Letter('r'));
        f.frames(5);
        assert_eq!(f.ui.open_item_menu(), None, "round {round}");
        assert_eq!(f.view.container(), None, "round {round}");
        assert!(f.rt.inventory(wardrobe).items.is_empty(), "round {round}");
        for (form, n) in held {
            let before = had.get(&form).copied().unwrap_or(0);
            assert_eq!(f.rt.item_count(me, form), before + n, "{:08x}", form.0);
        }
    }
}
