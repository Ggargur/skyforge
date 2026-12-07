//! The vanilla menus, headless. Needs SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::{Menu, UiAssets, Value};
use sky_vfs::Vfs;

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    UiAssets::from_vfs(Arc::new(vfs))
}

fn null(size: (u32, u32)) -> Box<NullRenderer> {
    Box::new(NullRenderer::new(ViewportDimensions {
        width: size.0,
        height: size.1,
        scale_factor: 1.0,
    }))
}

fn hud(assets: &Arc<UiAssets>) -> Menu {
    let mut m = Menu::load(
        Arc::clone(assets),
        "interface/hudmenu.swf",
        null((1280, 720)),
        (1280, 720),
    )
    .expect("hudmenu");
    for _ in 0..10 {
        m.advance(Duration::from_millis(33));
    }
    m
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => *n,
        other => panic!("not a number: {other:?}"),
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_bridge_reads_writes_and_calls_into_the_hud() {
    let a = assets();
    let mut m = hud(&a);
    // A variable the bridge sets and reads back.
    m.set("_root.skyforgeProbe", Value::Number(42.0));
    assert_eq!(num(&m.get("_root.skyforgeProbe")), 42.0);
    // The HUD's instance (a movie clip: read through its properties) and
    // one of its functions exist.
    assert_eq!(
        m.get("_root.HUDMovieBaseInstance._name"),
        Value::String("HUDMovieBaseInstance".into())
    );
    assert!(
        matches!(
            m.get("_root.HUDMovieBaseInstance.SetHealthMeterPercent"),
            Value::Object(_)
        ),
        "no SetHealthMeterPercent"
    );
    // A built-in through invoke: Math.max(3, 7).
    assert_eq!(
        num(&m.invoke("Math.max", &[Value::Number(3.0), Value::Number(7.0)])),
        7.0
    );
    let log = m.take_log();
    assert!(
        !log.iter().any(|l| l.contains("Error")),
        "movie errors: {log:?}"
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_font_library_maps_every_vanilla_alias() {
    let a = assets();
    let lib = a.font_library();
    let names: Vec<&str> = lib.exports.iter().map(|(n, _)| n.as_str()).collect();
    for alias in [
        "$EverywhereFont",
        "$EverywhereBoldFont",
        "$EverywhereMediumFont",
        "$DragonFont",
        "$ConsoleFont",
    ] {
        assert!(names.contains(&alias), "{alias} missing from {names:?}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn notifications_reach_the_hud_message_queue() {
    let a = assets();
    let mut h = sky_ui::Hud::new(hud(&a));
    h.update(&sky_ui::HudState::default());
    h.notify("Skyforge says hello");
    let m = h.menu_mut();
    m.advance(Duration::from_millis(33));
    let queued = [
        m.get("_root.HUDMovieBaseInstance.MessagesInstance.MessageArray"),
        m.get("_root.HUDMovieBaseInstance.MessagesInstance.ShownMessageArray"),
    ];
    let text = format!("{queued:?}");
    assert!(text.contains("Skyforge says hello"), "{text}");
    let log = m.take_log();
    assert!(!log.iter().any(|l| l.contains("Error")), "{log:?}");
}

/// Draws the HUD (1280×720) with `state` and returns its RGBA pixels.
fn draw_hud(a: &Arc<UiAssets>, state: &sky_ui::HudState, frames: usize, png: &str) -> Vec<u8> {
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    let ui = sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
    let (renderer, texture) = ui.renderer((1280, 720)).expect("renderer");
    let menu = Menu::load(
        Arc::clone(a),
        "interface/hudmenu.swf",
        renderer,
        (1280, 720),
    )
    .expect("hudmenu");
    let mut h = sky_ui::Hud::new(menu);
    h.update(state);
    h.notify("Skyforge says hello");
    for _ in 0..frames {
        h.menu_mut().advance(Duration::from_millis(33));
    }
    h.menu_mut().render();
    let t = texture.lock().unwrap().clone();
    let rgba = sky_ui::gpu::read_rgba(&gpu.device, &gpu.queue, &t).expect("read");
    // Over mid gray (premultiplied), for looking at.
    let out: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = u32::from(p[3]);
            let over = |c: u8| (u32::from(c) + 96 * (255 - a) / 255).min(255) as u8;
            [over(p[0]), over(p[1]), over(p[2])]
        })
        .collect();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let f = std::fs::File::create(dir.join(png)).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), 1280, 720);
    e.set_color(png::ColorType::Rgb);
    e.write_header().unwrap().write_image_data(&out).unwrap();
    eprintln!("wrote {}", dir.join(png).display());
    rgba
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn the_hud_draws_and_its_meters_follow_the_state() {
    let a = assets();
    let full = sky_ui::HudState {
        crosshair: Some(sky_ui::CrosshairTarget {
            text: "Open Breezehome".into(),
        }),
        ..Default::default()
    };
    let low = sky_ui::HudState {
        health: 0.2,
        magicka: 0.5,
        stamina: 0.0,
        heading: 90.0,
        crosshair: None,
    };
    let a_px = draw_hud(&a, &full, 30, "hud_full.png");
    let b_px = draw_hud(&a, &low, 30, "hud_low.png");
    let drawn = a_px.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
    assert!(drawn > 2000, "almost nothing drawn: {drawn} pixels");
    // The bottom strip (meters) differs between full and low.
    let strip = |px: &[u8]| -> u64 {
        px.as_chunks::<4>()
            .0
            .iter()
            .skip(1280 * 620)
            .map(|p| u64::from(p[3]))
            .sum()
    };
    assert_ne!(strip(&a_px), strip(&b_px), "meters did not change");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_message_box_shows_its_text_and_answers_the_key() {
    let a = assets();
    let menu = Menu::load(
        Arc::clone(&a),
        "interface/messagebox.swf",
        null((1280, 720)),
        (1280, 720),
    )
    .expect("messagebox");
    let mut mb = sky_ui::MessageBox::new(menu);
    mb.show("The forge is lit.", &["Yes", "No"]);
    mb.show("Second message", &[]);
    for _ in 0..10 {
        mb.update(Duration::from_millis(33));
    }
    assert!(mb.is_open());
    let text = mb.menu_mut().get("_root.MessageMenu.MessageText.text");
    assert_eq!(text, Value::String("The forge is lit.".into()));
    // Enter chooses the focused (first) button.
    mb.key(sky_ui::UiKey::Enter, true);
    mb.key(sky_ui::UiKey::Enter, false);
    for _ in 0..5 {
        mb.update(Duration::from_millis(33));
    }
    let answers = mb.take_answers();
    assert_eq!(answers.len(), 1, "log: {:?}", mb.menu_mut().take_log());
    assert_eq!(answers[0].button, 0);
    assert_eq!(answers[0].request.buttons, vec!["Yes", "No"]);
    // The queued one is up next; Escape takes its last (only) button.
    assert_eq!(mb.current().unwrap().text, "Second message");
    for _ in 0..5 {
        mb.update(Duration::from_millis(33));
    }
    mb.key(sky_ui::UiKey::Escape, true);
    mb.update(Duration::from_millis(33));
    let answers = mb.take_answers();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].request.buttons, vec!["Ok"]);
    assert!(!mb.is_open());
}

/// The layer over a 1280×720 frame for `frames` frames, waiting for the
/// GPU each frame: (UI CPU timings, mean wall time per frame with the GPU
/// work finished).
#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn ui_layer_frame_time() {
    let a = assets();
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let ui = sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
    let t = std::time::Instant::now();
    a.font_library();
    let fonts = t.elapsed();
    let mut layer = sky_ui::UiLayer::new(a, Some((ui, format)), (1280, 720)).expect("layer");
    eprintln!(
        "load: font library {fonts:.2?}, menus {:.2?}",
        t.elapsed() - fonts
    );
    let frame = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 1280,
            height: 720,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = frame.create_view(&Default::default());
    let mut state = sky_ui::HudState::default();
    layer.notify("Timing run");
    let frames = 240;
    let mut wall = Duration::ZERO;
    let mut upd = Duration::ZERO;
    for i in 0..frames {
        // Something changes every frame: the compass turns, a meter moves.
        state.heading = i as f32 * 1.5;
        state.health = 0.5 + 0.5 * ((i as f32) * 0.05).sin();
        state.crosshair = (i % 60 < 30).then(|| sky_ui::CrosshairTarget {
            text: "Open Breezehome".into(),
        });
        if i == 120 {
            layer.message("Timing a message box.", &["Ok"]);
        }
        let t = std::time::Instant::now();
        layer.hud().update(&state);
        if i >= 30 {
            upd += t.elapsed();
        }
        layer.update(Duration::from_secs_f32(1.0 / 60.0), &state);
        layer.render(&view);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        if i >= 30 {
            wall += t.elapsed();
        }
    }
    let t = layer.timings();
    let wall = wall / (frames - 30) as u32;
    let upd = upd / (frames - 30) as u32;
    eprintln!(
        "ui frame: cpu last {:.3?} mean {:.3?} max {:.3?}; with gpu wait mean {wall:.3?}; game-to-movie calls {upd:.3?}",
        t.last, t.mean, t.max
    );
    assert!(t.mean < Duration::from_millis(50), "{t:?}");
}
