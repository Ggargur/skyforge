//! The item view ([`sky_game::item_menus`], `Scene::set_item_view`) over
//! the game's models. Needs a GPU and SKYRIM_DATA. PNGs go to
//! `$SKY_RENDER_OUT` when it is set.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::item_menus::{ItemModel, ItemsView};
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::{RecordingScene, UiTarget};
use sky_loadorder::GlobalFormId;
use sky_render::{FlyCamera, Gpu, Lighting, Offscreen, Renderer, Scene, ShadingSpace};
use winit::keyboard::KeyCode;

use crate::common::Headless;

const SIZE: (u32, u32) = (1280, 720);

/// Iron sword, potion of healing, a book, hide helmet, gold, the iron
/// shield and the steel greatsword (which has no marker).
const ITEMS: [(&str, u32); 7] = [
    ("sword", 0x12EB7),
    ("potion", 0x3EADE),
    ("book", 0x1B22B),
    ("helmet", 0x13913),
    ("gold", 0xF),
    ("shield", 0x12EB6),
    ("greatsword", 0x13987),
];

struct View {
    gpu: Gpu,
    renderer: Renderer,
    target: Offscreen,
    scene: Scene,
}

impl View {
    fn frame(&mut self) -> Vec<u8> {
        let camera = FlyCamera::default();
        let plan = self.scene.frame_plan(camera.position);
        let lighting = Lighting::default();
        let black = wgpu::Color::BLACK;
        self.renderer
            .render(&self.target.view, SIZE, &camera, &lighting, &plan, black);
        let px = self.target.read_rgba8(&self.gpu.device, &self.gpu.queue);
        px.expect("readback")
    }

    /// Shows `item`, loaded.
    fn show(&mut self, item: Option<&ItemModel>) -> Vec<u8> {
        sky_game::sink::SceneSink::set_item_view(&mut self.scene, item);
        let wait = Duration::from_secs(120);
        assert!(self.scene.wait_idle(&mut self.renderer, wait));
        self.frame()
    }
}

/// The box of the pixels of `a` that differ from `b`: min and max, in
/// parts of the screen.
fn drawn(a: &[u8], b: &[u8]) -> Option<([f32; 2], [f32; 2])> {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    let pixels = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0);
    for (i, _) in pixels.enumerate().filter(|(_, (p, q))| p != q) {
        let i = i as u32;
        let at = [
            (i % SIZE.0) as f32 / SIZE.0 as f32,
            (i / SIZE.0) as f32 / SIZE.1 as f32,
        ];
        for k in 0..2 {
            lo[k] = lo[k].min(at[k]);
            hi[k] = hi[k].max(at[k]);
        }
    }
    (lo[0] <= hi[0]).then_some((lo, hi))
}

fn save_png(name: &str, px: &[u8]) {
    let Some(dir) = std::env::var_os("SKY_RENDER_OUT").map(PathBuf::from) else {
        return;
    };
    let file = std::fs::File::create(dir.join(format!("{name}.png"))).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), SIZE.0, SIZE.1);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(px).expect("png data");
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn each_item_stands_at_one_place_beside_the_list_and_goes_with_it() {
    let dir = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let setup = sky_game::setup::load_cell(&dir, None, None, "WhiterunBanneredMare").expect("cell");
    let world = setup.world.clone();
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut v = View {
        gpu,
        renderer,
        target,
        scene: Scene::new(setup.vfs.clone(), 4),
    };
    let mut items = ItemsView::default();
    let blank = v.show(None);
    let ndc = sky_render::item_view::camera()
        .view_projection(SIZE.0 as f32 / SIZE.1 as f32)
        .project_point3(sky_render::item_view::POSITION);
    let place = Vec3::new(0.5 + ndc.x / 2.0, 0.5 - ndc.y / 2.0, 0.0);
    for (name, id) in ITEMS {
        let model = items.model(&world, GlobalFormId(id.into())).cloned();
        let px = v.show(model.as_ref());
        save_png(name, &px);
        let (lo, hi) = drawn(&px, &blank).unwrap_or_else(|| panic!("{name} not drawn"));
        println!("{name}: {lo:?} {hi:?} {model:?}");
        for k in 0..2 {
            let middle = (lo[k] + hi[k]) / 2.0;
            assert!(
                (middle - place[k]).abs() < 0.08,
                "{name}: {middle} of {place}"
            );
        }
        // Inside its part of the screen: right of the list, above the card.
        assert!(lo[0] > 0.45 && hi[0] < 0.85, "{name}: {lo:?} {hi:?}");
        assert!(lo[1] > 0.02 && hi[1] < 0.72, "{name}: {lo:?} {hi:?}");
    }
    // A base with alternate textures shows them.
    let mut alternates = 0;
    for id in world.ids_with_signature(*b"ARMO") {
        if world.instance_alternates(id).is_none() {
            continue;
        }
        let Some(model) = items.model(&world, id).cloned() else {
            continue;
        };
        let plain = ItemModel {
            alternate: None,
            ..model.clone()
        };
        let (own, other) = (v.show(Some(&plain)), v.show(Some(&model)));
        if drawn(&other, &blank).is_some() && own != other {
            alternates += 1;
            save_png("alternate_off", &own);
            save_png("alternate_on", &other);
            break;
        }
    }
    assert_eq!(alternates, 1, "no armour drawn with its alternate textures");
    assert!(drawn(&v.show(None), &blank).is_none(), "gone when closed");
    let missing = ItemModel {
        model: "meshes\\no\\such.nif".into(),
        alternate: None,
    };
    assert!(drawn(&v.show(Some(&missing)), &blank).is_none());
    // A form with no record has no model.
    assert_eq!(items.model(&world, GlobalFormId(0xFF00_0001)), None);

    // 400 items scrolled through, one a frame, with what arrives uploaded
    // as the viewer does.
    let mut ids = Vec::new();
    for sig in [*b"WEAP", *b"ARMO", *b"BOOK", *b"MISC"] {
        ids.extend(world.ids_with_signature(sig).into_iter().take(100));
    }
    let mut worst = Duration::ZERO;
    for id in ids {
        let start = Instant::now();
        let model = items.model(&world, id).cloned();
        sky_game::sink::SceneSink::set_item_view(&mut v.scene, model.as_ref());
        v.scene.update(&mut v.renderer, 8 << 20);
        let _ = v.scene.frame_plan(Vec3::ZERO);
        worst = worst.max(start.elapsed());
        std::thread::sleep(Duration::from_millis(16));
    }
    println!("worst frame's share over 400 items: {worst:?}");
    assert!(worst < Duration::from_millis(100), "{worst:?}");
}

/// The session hands the scene the highlighted item's model and takes it
/// back when the menu closes.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_session_shows_the_highlighted_item_in_the_scene() {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let cell = sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.ui.data_dir = data;
    config.lod = false;
    let mut r = Headless {
        session: Session::interior(cell, config),
        scene: RecordingScene::default(),
        dir,
    };
    let gpu = pollster::block_on(Gpu::headless()).expect("gpu");
    r.session.start_ui(UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: SIZE,
    });
    r.until("the start", 180, |s, _| s.runtime().is_some() && s.stands());
    let rt = r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.add_item(me, GlobalFormId(ITEMS[0].1.into()), 1);
    let tap = |r: &mut Headless, key: KeyCode| {
        r.step(&Input::press(key));
        for _ in 0..30 {
            r.step(&Input::default());
        }
        r.step(&Input::release(key));
    };
    tap(&mut r, KeyCode::KeyI);
    assert_eq!(r.scene.item_view, None, "on the categories");
    tap(&mut r, KeyCode::ArrowRight);
    let shown = r.scene.item_view.clone().expect("the sword's model");
    assert!(shown.ends_with("longsword.nif"), "{shown}");
    tap(&mut r, KeyCode::Tab);
    r.until("the inventory gone", 10, |s, _| !s.world_paused());
    assert_eq!(r.scene.item_view, None);
}
