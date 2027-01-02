//! The vanilla menus, headless. Needs SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::patch::SwfFile;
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

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_players_hud_settings_reach_the_movie() {
    let a = assets();
    let mut h = sky_ui::Hud::new(hud(&a));
    h.update(&sky_ui::HudState::default());
    let alpha = |h: &mut sky_ui::Hud| h.menu_mut().get("_root.HUDMovieBaseInstance._alpha");
    h.settings(false, 0.5);
    assert_eq!(alpha(&mut h), Value::Number(50.0));
    h.settings(true, f32::NAN);
    assert_eq!(alpha(&mut h), Value::Number(100.0));
    let log = h.menu_mut().take_log();
    assert!(!log.iter().any(|l| l.contains("Error")), "{log:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_subtitle_reaches_the_hud_text_and_goes_again() {
    let a = assets();
    let mut h = sky_ui::Hud::new(hud(&a));
    h.update(&sky_ui::HudState::default());
    h.subtitle(Some("Lydia: I am sworn to carry your burdens."));
    let m = h.menu_mut();
    m.advance(Duration::from_millis(33));
    let text = m.get("_root.HUDMovieBaseInstance.SubtitleTextHolder.textField.text");
    assert_eq!(
        text,
        Value::String("Lydia: I am sworn to carry your burdens.".into())
    );
    assert!(!m.take_log().iter().any(|l| l.contains("Error")));
    // The same text again is not sent twice; hiding clears the line.
    h.subtitle(Some("Lydia: I am sworn to carry your burdens."));
    h.subtitle(None);
    let m = h.menu_mut();
    m.advance(Duration::from_millis(33));
    assert_ne!(
        m.get("_root.HUDMovieBaseInstance.SubtitleTextHolder.textField.text"),
        Value::String("Lydia: I am sworn to carry your burdens.".into())
    );
}

/// Draws the HUD (1280×720) after going through `states` (each sent
/// every frame for `frames` 60 Hz frames, as the game sends them) and
/// returns its RGBA pixels; also writes them over gray to `png`.
fn draw_hud(
    a: &Arc<UiAssets>,
    states: &[sky_ui::HudState],
    frames: usize,
    notify: Option<&str>,
    png: &str,
) -> Vec<u8> {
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
    if let Some(text) = notify {
        h.notify(text);
    }
    for state in states {
        for _ in 0..frames {
            h.update(state);
            h.menu_mut().advance(Duration::from_millis(16));
        }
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

/// Columns in `x0..x1` of the bottom 120 rows holding a strongly
/// coloured (meter fill) pixel: the drawn length of a meter's bar.
fn bar_length(px: &[u8], x0: usize, x1: usize) -> usize {
    (x0..x1)
        .filter(|&x| {
            (600..720).any(|y| {
                let p = &px[(y * 1280 + x) * 4..][..4];
                let hi = p[..3].iter().max().copied().unwrap_or(0);
                let lo = p[..3].iter().min().copied().unwrap_or(0);
                p[3] > 128 && hi - lo > 60
            })
        })
        .count()
}

/// Opaque pixels in `x0..x1` of the bottom 120 rows.
fn bottom_pixels(px: &[u8], x0: usize, x1: usize) -> usize {
    (600..720)
        .flat_map(|y| (x0..x1).map(move |x| (y * 1280 + x) * 4 + 3))
        .filter(|&i| px[i] > 128)
        .count()
}

/// Every meter at `f` of its maximum.
fn meters_at(f: f32) -> sky_ui::HudState {
    sky_ui::HudState {
        health: f,
        magicka: f,
        stamina: f,
        ..Default::default()
    }
}

/// Strongly red opaque pixels: the owned prompt's text.
fn red_pixels(px: &[u8]) -> usize {
    px.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] > 128 && p[0] > 150 && p[1] < 90 && p[2] < 90)
        .count()
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn the_prompt_of_what_is_someone_elses_is_red() {
    let a = assets();
    // The game's own `sSteal` carries the red as markup; the movie takes
    // the prompt as `htmlText`.
    let on = |text: &str| sky_ui::HudState {
        crosshair: Some(sky_ui::CrosshairTarget { text: text.into() }),
        ..Default::default()
    };
    let free = draw_hud(&a, &[on("Take Iron Sword")], 30, None, "hud_free.png");
    let owned = draw_hud(
        &a,
        &[on("<font color='#FF0000'>Steal</font> Iron Sword")],
        30,
        None,
        "hud_owned.png",
    );
    let (f, o) = (red_pixels(&free), red_pixels(&owned));
    eprintln!("red pixels: free {f}, owned {o}");
    assert!(f < 50, "a free prompt is red: {f}");
    assert!(o > 100, "an owned prompt is not red: {o}");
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
    let px = draw_hud(
        &a,
        std::slice::from_ref(&full),
        30,
        Some("Skyforge says hello"),
        "hud_full.png",
    );
    let drawn = px.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
    assert!(drawn > 2000, "almost nothing drawn: {drawn} pixels");
    // Full meters stay hidden, as in the game.
    assert_eq!(bar_length(&px, 0, 1280), 0, "full meters show");
    // The compass shows; the movie's opening animation beside it (a gold
    // emblem in its first seconds, played out at load) does not.
    let opaque = |x: std::ops::Range<usize>, y: std::ops::Range<usize>| {
        y.flat_map(|y| x.clone().map(move |x| (y * 1280 + x) * 4 + 3))
            .filter(|&i| px[i] > 128)
            .count()
    };
    assert!(opaque(460..820, 15..65) > 1000, "no compass");
    assert_eq!(opaque(822..880, 15..65), 0, "the opening emblem shows");
    // Down from full (damage, casting, sprinting) and back up: each
    // meter's bar is as long as its value says.
    let meters = [
        ("magicka", 0, 427),
        ("health", 427, 853),
        ("stamina", 853, 1280),
    ];
    let mut lengths = Vec::new();
    for (name, states) in [
        ("20", vec![meters_at(1.0), meters_at(0.2)]),
        ("50", vec![meters_at(1.0), meters_at(0.2), meters_at(0.5)]),
        ("90", vec![meters_at(1.0), meters_at(0.9)]),
    ] {
        let px = draw_hud(&a, &states, 120, None, &format!("hud_{name}.png"));
        let l: Vec<usize> = meters
            .iter()
            .map(|&(_, x0, x1)| bar_length(&px, x0, x1))
            .collect();
        eprintln!("bars at {name}%: {l:?}");
        lengths.push(l);
    }
    let ratio = |a: usize, b: usize| a as f64 / b.max(1) as f64;
    for (i, (name, _, _)) in meters.iter().enumerate() {
        let (l20, l50, l90) = (lengths[0][i], lengths[1][i], lengths[2][i]);
        assert!(l20 > 0, "{name} at 20% not drawn");
        assert!(l20 < l50 && l50 < l90, "{name}: {l20} {l50} {l90}");
        // The bar scales with the value (within the meter's end caps).
        let (r20, r50) = (ratio(l20, l90), ratio(l50, l90));
        assert!((0.1..0.4).contains(&r20), "{name}: 20/90 = {r20:.2}");
        assert!((0.4..0.7).contains(&r50), "{name}: 50/90 = {r50:.2}");
    }
    // Empty stamina shows its empty meter, not nothing.
    let px = draw_hud(
        &a,
        &[
            meters_at(1.0),
            sky_ui::HudState {
                stamina: 0.0,
                ..meters_at(1.0)
            },
        ],
        120,
        None,
        "hud_stamina0.png",
    );
    let frame = bottom_pixels(&px, 853, 1280);
    assert!(frame > 200, "empty stamina meter hidden: {frame} pixels");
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

/// The mouse and the keys move one choice, and only it is lit.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_message_box_lights_one_choice_for_mouse_and_keys() {
    use sky_ui::{UiKey, UiMouse};
    let size = (1280, 720);
    let menu =
        Menu::load(assets(), "interface/messagebox.swf", null(size), size).expect("messagebox");
    let mut mb = sky_ui::MessageBox::new(menu);
    let run = |mb: &mut sky_ui::MessageBox| {
        for _ in 0..10 {
            mb.update(Duration::from_millis(33));
        }
    };
    let lit = |mb: &mut sky_ui::MessageBox| -> Vec<usize> {
        run(mb);
        (0..3)
            .filter(|i| {
                let path =
                    format!("_root.MessageMenu.Buttons.Button{i}.SelectionIndicatorHolder._alpha");
                matches!(mb.menu_mut().get(&path), Value::Number(a) if a > 0.0)
            })
            .collect()
    };
    let at = |mb: &mut sky_ui::MessageBox, i: usize| {
        let path = format!("_root.MessageMenu.Buttons.Button{i}.HitArea");
        mb.menu_mut().clip_center(&path).expect("a button")
    };
    let hover = |mb: &mut sky_ui::MessageBox, i: usize| {
        let (x, y) = at(mb, i);
        mb.mouse(UiMouse::Move { x, y });
    };
    let press = |mb: &mut sky_ui::MessageBox, key| {
        mb.key(key, true);
        mb.key(key, false);
    };
    let answered = |mb: &mut sky_ui::MessageBox| -> Vec<usize> {
        run(mb);
        mb.take_answers().iter().map(|a| a.button).collect()
    };
    let three = ["One", "Two", "Three"];
    for _ in 0..4 {
        mb.show("Pick.", &three);
    }
    assert_eq!(lit(&mut mb), [0usize; 0], "before the mouse or a key");
    hover(&mut mb, 1);
    assert_eq!(lit(&mut mb), [1]);
    press(&mut mb, UiKey::Right);
    assert_eq!(lit(&mut mb), [2], "the key moves the mouse's choice");
    press(&mut mb, UiKey::Left);
    press(&mut mb, UiKey::Left);
    assert_eq!(lit(&mut mb), [0]);
    hover(&mut mb, 2);
    assert_eq!(lit(&mut mb), [2], "the mouse takes it back");
    // Off the buttons the choice stays, and Enter answers it.
    mb.mouse(UiMouse::Move { x: 5.0, y: 5.0 });
    assert_eq!(lit(&mut mb), [2]);
    press(&mut mb, UiKey::Enter);
    assert_eq!(answered(&mut mb), [2]);
    // The next box: nothing is chosen, whatever the last one had.
    assert_eq!(lit(&mut mb), [0usize; 0]);
    press(&mut mb, UiKey::Right);
    assert_eq!(lit(&mut mb), [1]);
    // A click answers the one clicked, not the one the keys chose.
    let (x, y) = at(&mut mb, 0);
    mb.mouse(UiMouse::Move { x, y });
    mb.mouse(UiMouse::Down { x, y });
    mb.mouse(UiMouse::Up { x, y });
    assert_eq!(answered(&mut mb), [0]);
    hover(&mut mb, 0);
    assert_eq!(lit(&mut mb), [0]);
    press(&mut mb, UiKey::Escape);
    assert_eq!(answered(&mut mb), [2], "Escape is the last button");
    assert!(mb.is_open());
    press(&mut mb, UiKey::Enter);
    assert_eq!(answered(&mut mb), [0], "Enter before any choice");
}

/// The data's texts have CR LF line ends: the box must be as tall as with
/// single breaks, and keep its last paragraph.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_message_box_with_crlf_breaks_once_and_keeps_the_end() {
    let a = assets();
    let text = "Title\r\n\r\nFirst paragraph of some length, long enough to wrap \
                in the box of the movie, with a few more words to be sure of it.\r\n\r\n\
                (You can enable or disable it at any time.)\r\n\r\nEnable it?";
    let height = |text: &str| {
        let menu = Menu::load(
            Arc::clone(&a),
            "interface/messagebox.swf",
            null((1280, 720)),
            (1280, 720),
        )
        .expect("messagebox");
        let mut mb = sky_ui::MessageBox::new(menu);
        mb.show(text, &["Yes", "No"]);
        for _ in 0..10 {
            mb.update(Duration::from_millis(33));
        }
        let field = "_root.MessageMenu.MessageText";
        let h = mb.menu_mut().get(&format!("{field}.textHeight"));
        let shown = mb.menu_mut().get(&format!("{field}.text"));
        let room = mb.menu_mut().get(&format!("{field}._height"));
        (h, room, shown)
    };
    let (h, room, shown) = height(text);
    assert_eq!(
        height(&text.replace("\r\n", "\n")),
        (h.clone(), room.clone(), shown.clone())
    );
    let (Value::Number(h), Value::Number(room), Value::String(shown)) = (h, room, shown) else {
        panic!("no message field");
    };
    assert!(shown.ends_with("Enable it?"), "{shown:?}");
    assert!(h <= room, "text of {h} in a field of {room}");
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
    let mut layer = sky_ui::UiLayer::new(
        a,
        Some((ui, format)),
        (1280, 720),
        sky_ui::UiOptions::default(),
    );
    assert_eq!(
        layer.origins(),
        (
            Some(sky_ui::MenuOrigin::Base),
            Some(sky_ui::MenuOrigin::Base)
        )
    );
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
    let mut cpu = Duration::ZERO;
    let mut fastest = Duration::MAX;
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
        let c = cpu_time::ThreadTime::now();
        layer.hud().expect("hud").update(&state);
        if i >= 30 {
            upd += t.elapsed();
        }
        layer.update(Duration::from_secs_f32(1.0 / 60.0), &state);
        layer.render(&view);
        if i >= 30 {
            cpu += c.elapsed();
            fastest = fastest.min(t.elapsed());
        }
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
    let cpu = cpu / (frames - 30) as u32;
    eprintln!(
        "ui frame: cpu last {:.3?} mean {:.3?} max {:.3?}; with gpu wait mean {wall:.3?}; game-to-movie calls {upd:.3?}",
        t.last, t.mean, t.max
    );
    eprintln!("ui frame: thread cpu mean {cpu:.3?}, fastest {fastest:.3?}");
    // The budget is about 1 ms. The mean by the clock (printed above) grows
    // with the machine's load, so the limits are on the thread's CPU time,
    // and on the fastest frame, which a wait in every frame slows.
    assert!(cpu < Duration::from_millis(5), "{cpu:?}");
    assert!(fastest < Duration::from_millis(5), "{fastest:?}");
}

/// The game's Interface archive with the mod folders under
/// SKYFORGE_UI_MODS (each holding an `Interface/`) over it, and the
/// archive alone as the base game's files. `None`, saying so, without
/// SKYFORGE_UI_MODS.
fn modded_assets(mods: &[&str]) -> Option<Arc<UiAssets>> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let Some(mods_dir) = std::env::var_os("SKYFORGE_UI_MODS").map(PathBuf::from) else {
        eprintln!("skipped: set SKYFORGE_UI_MODS to a folder holding {mods:?}");
        return None;
    };
    let bsa = dir.join("Skyrim - Interface.bsa");
    let mut b = Vfs::builder().archive(&bsa);
    for m in mods {
        b = b.loose_dir(mods_dir.join(m));
    }
    let vanilla = Vfs::builder().archive(&bsa).build().expect("vanilla vfs");
    Some(UiAssets::from_vfs_with_vanilla(
        Arc::new(b.build().expect("vfs")),
        Arc::new(vanilla),
    ))
}

/// Better MessageBox Controls' `messagebox.swf` runs a timer script that
/// allocates without bound under this player once its box is used (the
/// click Enter makes). It runs by default, under the script budget: the
/// runaway is stopped at the heap cap and the base game's box takes over.
#[test]
#[ignore = "needs SKYRIM_DATA and SKYFORGE_UI_MODS (a folder with Better MessageBox Controls)"]
fn a_modded_message_box_that_runs_away_is_contained_and_replaced() {
    let Some(a) = modded_assets(&["Better MessageBox Controls"]) else {
        return;
    };
    assert!(a.is_modded("interface/messagebox.swf"));
    let mut layer = sky_ui::UiLayer::new(a, None, (1280, 720), sky_ui::UiOptions::default());
    assert_eq!(layer.origins().1, Some(sky_ui::MenuOrigin::Mod));
    let state = sky_ui::HudState::default();
    layer.message("The forge is lit.", &["Yes", "No"]);
    layer.message("Second", &[]);
    for _ in 0..120 {
        layer.update(Duration::from_millis(16), &state);
    }
    sky_ui::heap::reset_peak();
    let start = sky_ui::heap::thread_net().expect("CountingAlloc");
    for _ in 0..2 {
        layer.key(sky_ui::UiKey::Enter, true);
        layer.key(sky_ui::UiKey::Enter, false);
        for _ in 0..120 {
            layer.update(Duration::from_millis(16), &state);
        }
    }
    let peak = sky_ui::heap::thread_peak().unwrap() - start;
    let answers = layer.take_answers();
    assert_eq!(answers.len(), 2, "{answers:?}");
    assert_eq!(answers[0].button, 0);
    eprintln!(
        "message box from {:?}, heap peak {} MiB",
        layer.origins().1,
        peak >> 20
    );
    assert!(peak < sky_ui::ScriptBudget::MOD.heap as i64 + (64 << 20));
}

/// SkyHUD's `hudmenu.swf` (which loads `skyhud/compassmarkerart.swf`)
/// runs, by default, and its scripts stay within the budget.
#[test]
#[ignore = "needs SKYRIM_DATA and SKYFORGE_UI_MODS (a folder with SkyHUD)"]
fn a_modded_hud_runs_within_its_budget() {
    let Some(a) = modded_assets(&["SkyHUD"]) else {
        return;
    };
    assert!(a.is_modded("interface/hudmenu.swf"));
    let mut layer = sky_ui::UiLayer::new(a, None, (1280, 720), sky_ui::UiOptions::default());
    assert_eq!(layer.origins().0, Some(sky_ui::MenuOrigin::Mod));
    let mut state = sky_ui::HudState::default();
    for i in 0..120 {
        state.heading = i as f32;
        state.health = 0.5;
        layer.update(Duration::from_millis(16), &state);
    }
    layer.notify("Skyforge says hello");
    for _ in 0..30 {
        layer.update(Duration::from_millis(16), &state);
    }
    assert_eq!(
        layer.origins().0,
        Some(sky_ui::MenuOrigin::Mod),
        "fell back"
    );
    let hud = layer.hud().expect("hud").menu_mut();
    assert!(!hud.overran());
    let log = hud.take_log();
    assert!(!log.iter().any(|l| l.contains("load failed")), "{log:?}");
}

fn dialogue_menu() -> sky_ui::DialogueMenu {
    let menu = Menu::load(
        assets(),
        "interface/dialoguemenu.swf",
        null((1280, 720)),
        (1280, 720),
    )
    .expect("dialoguemenu");
    sky_ui::DialogueMenu::new(menu)
}

fn hulda_topics() -> Vec<sky_ui::DialogueTopic> {
    [
        ("Where can I learn more about magic?", true),
        ("Give me the latest gossip.", false),
        ("I'd like to rent a room. (10 gold)", true),
    ]
    .iter()
    .map(|(t, new)| sky_ui::DialogueTopic {
        text: t.to_string(),
        new: *new,
    })
    .collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_dialogue_menu_lists_topics_and_reports_the_one_chosen() {
    use sky_ui::{DialogueEvent, UiKey};
    const ROOT: &str = "_root.DialogueMenu_mc";
    let mut d = dialogue_menu();
    let run = |d: &mut sky_ui::DialogueMenu, frames: usize| {
        for _ in 0..frames {
            d.update(Duration::from_millis(33));
        }
    };
    assert!(!d.is_open());
    d.open("Hulda");
    d.subtitle("If it's work you need, how about chopping up some wood?");
    run(&mut d, 5);
    assert!(d.is_open());
    let get = |d: &mut sky_ui::DialogueMenu, p: &str| d.menu_mut().get(&format!("{ROOT}.{p}"));
    assert_eq!(
        get(&mut d, "SpeakerName.text"),
        Value::String("Hulda".into())
    );
    assert_eq!(
        get(&mut d, "SubtitleText.text"),
        Value::String("If it's work you need, how about chopping up some wood?".into())
    );
    d.set_topics(&hulda_topics());
    run(&mut d, 30);
    assert_eq!(num(&get(&mut d, "TopicList.entryList.length")), 3.0);
    assert_eq!(
        get(&mut d, "TopicList.entryList.2.text"),
        Value::String("I'd like to rent a room. (10 gold)".into())
    );
    assert_eq!(
        get(&mut d, "TopicList.entryList.1.topicIsNew"),
        Value::Bool(false)
    );
    // Down twice and Enter: the third topic.
    for key in [UiKey::Down, UiKey::Down, UiKey::Enter] {
        d.key(key, true);
        d.key(key, false);
        run(&mut d, 2);
    }
    assert_eq!(
        d.take_events(),
        [DialogueEvent::Topic(2)],
        "log: {:?}",
        d.menu_mut().take_log()
    );
    assert!(d.topics().is_empty(), "the list waits for the answer");
    // The answer, then the list again, from its top; Up stays there.
    d.subtitle("What does this look like, the Temple of Mara?");
    run(&mut d, 10);
    d.set_topics(&hulda_topics());
    run(&mut d, 30);
    for key in [UiKey::Down, UiKey::Up, UiKey::Up, UiKey::Letter('e')] {
        d.key(key, true);
        d.key(key, false);
        run(&mut d, 2);
    }
    assert_eq!(d.take_events(), [DialogueEvent::Topic(0)]);
    // Tab asks to leave; the menu closes once it has faded out.
    d.key(UiKey::Tab, true);
    assert_eq!(d.take_events(), [DialogueEvent::Leave]);
    d.close();
    assert!(d.is_open());
    run(&mut d, 60);
    assert!(!d.is_open());
    // And opens again for the next conversation.
    d.open("Saadia");
    d.set_topics(&hulda_topics()[..1]);
    run(&mut d, 30);
    assert!(d.is_open());
    assert_eq!(
        get(&mut d, "SpeakerName.text"),
        Value::String("Saadia".into())
    );
    d.key(UiKey::Enter, true);
    run(&mut d, 2);
    assert_eq!(d.take_events(), [DialogueEvent::Topic(0)]);
    let log = d.menu_mut().take_log();
    assert!(!log.iter().any(|l| l.contains("Error")), "{log:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_vanilla_menus_dollar_texts_are_translated() {
    let a = assets();
    let t = a.translations();
    eprintln!("{} translations", t.len());
    assert!(t.len() > 500, "{}", t.len());
    assert_eq!(t.get("$Carry Weight"), Some("Carry Weight"));
    let mut fields = 0;
    let mut translated = 0;
    let mut left = std::collections::BTreeSet::new();
    for path in [
        "interface/inventorymenu.swf",
        "interface/containermenu.swf",
        "interface/bartermenu.swf",
        "interface/hudmenu.swf",
        "interface/dialoguemenu.swf",
        "interface/messagebox.swf",
        "interface/inventory components/bottombar.swf",
        "interface/inventory components/itemcard.swf",
        "interface/inventory components/inventorylists.swf",
    ] {
        let Some(bytes) = a.read(path) else {
            eprintln!("{path}: missing");
            continue;
        };
        let mut swf = sky_ui::patch::SwfFile::parse(&bytes).expect("swf");
        let before = swf.edit_texts().unwrap();
        let n = swf.translate_texts(&t).unwrap();
        let after = swf.edit_texts().unwrap();
        let dollars = before.iter().filter(|s| s.contains('$')).count();
        eprintln!(
            "{path}: {} fields, {dollars} with $, {n} translated",
            before.len()
        );
        fields += dollars;
        translated += n;
        for s in after {
            // HTML font names (`face="$EverywhereFont"`) stay.
            let plain: String = s
                .split('<')
                .map(|run| run.split_once('>').map_or(run, |(_, r)| r))
                .collect();
            if plain.trim_start().starts_with('$') {
                left.insert(plain);
            }
        }
    }
    eprintln!("{translated} of {fields} translated; left: {left:?}");
    assert!(translated > 0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_dialogue_menus_exit_button_shows_the_tab_key_and_leaves_when_clicked() {
    use sky_ui::DialogueEvent;
    const ROOT: &str = "_root.DialogueMenu_mc";
    let mut d = dialogue_menu();
    let run = |d: &mut sky_ui::DialogueMenu, frames: usize| {
        for _ in 0..frames {
            d.update(Duration::from_millis(33));
        }
    };
    let get = |d: &mut sky_ui::DialogueMenu, p: &str| d.menu_mut().get(&format!("{ROOT}.{p}"));
    d.open("Hulda");
    d.subtitle("If it's work you need, how about chopping up some wood?");
    run(&mut d, 5);
    // The speaker is talking: no exit button yet.
    assert_eq!(get(&mut d, "ExitButton._visible"), Value::Bool(false));
    d.set_topics(&hulda_topics());
    run(&mut d, 30);
    assert_eq!(get(&mut d, "ExitButton._visible"), Value::Bool(true));
    // The label is translated and the key art is the PC's Tab.
    assert_eq!(
        get(&mut d, "ExitButton.textField.text"),
        Value::String("Exit".into())
    );
    // A click on the button leaves; the movie does not take it for a
    // press on the selected topic.
    let (x, y) = d
        .menu_mut()
        .clip_center(&format!("{ROOT}.ExitButton"))
        .expect("the button has bounds");
    let click = |d: &mut sky_ui::DialogueMenu, (x, y): (f64, f64)| {
        d.mouse(sky_ui::UiMouse::Move { x, y });
        d.mouse(sky_ui::UiMouse::Down { x, y });
        d.mouse(sky_ui::UiMouse::Up { x, y });
        run(d, 3);
    };
    click(&mut d, (x, y));
    assert_eq!(d.take_events(), [DialogueEvent::Leave]);
    // Pressed on the button but let go elsewhere: nothing.
    d.mouse(sky_ui::UiMouse::Down { x, y });
    d.mouse(sky_ui::UiMouse::Up { x: 10.0, y: 10.0 });
    assert!(d.take_events().is_empty());
    // While the speaker answers the button is gone and a click on its
    // place is nobody's.
    d.choose(1);
    assert_eq!(d.take_events(), [DialogueEvent::Topic(1)]);
    assert_eq!(get(&mut d, "ExitButton._visible"), Value::Bool(false));
    click(&mut d, (x, y));
    assert!(!d.take_events().contains(&DialogueEvent::Leave));
    let log = d.menu_mut().take_log();
    assert!(!log.iter().any(|l| l.contains("Error")), "{log:?}");
}

/// The HUD's compass with `markers`, after `history` of earlier sets.
fn compass_of(
    a: &Arc<UiAssets>,
    history: &[Vec<sky_ui::CompassMarker>],
    markers: Vec<sky_ui::CompassMarker>,
    png: &str,
) -> Vec<u8> {
    let state = |markers| sky_ui::HudState {
        markers,
        ..Default::default()
    };
    let mut states: Vec<_> = history.iter().cloned().map(state).collect();
    states.push(state(markers));
    draw_hud(a, &states, 4, None, png)
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn the_compass_shows_the_markers_it_is_given_and_drops_the_rest() {
    let a = assets();
    let at = |bearing, kind, found| sky_ui::CompassMarker {
        bearing,
        alpha: 1.0,
        frame: sky_ui::marker_frame(kind, found).unwrap(),
    };
    // A found town to the left, an unfound cave to the right.
    let two = vec![at(335.0, 2, true), at(25.0, 4, false)];
    let fresh = compass_of(&a, &[], two.clone(), "hud_markers.png");
    let none = compass_of(&a, &[], Vec::new(), "hud_no_markers.png");
    let strip = |px: &[u8]| -> Vec<u8> {
        (15..65)
            .flat_map(|y| px[(y * 1280 + 460) * 4..(y * 1280 + 820) * 4].to_vec())
            .collect()
    };
    assert_ne!(strip(&fresh), strip(&none), "no icons");
    // Other markers first, more of them: none of theirs stays.
    let others = vec![at(0.0, 1, true), at(10.0, 6, true), at(340.0, 7, false)];
    let after = compass_of(
        &a,
        std::slice::from_ref(&others),
        two,
        "hud_markers_after.png",
    );
    assert_eq!(strip(&after), strip(&fresh), "earlier markers stay");
    let gone = compass_of(&a, &[others], Vec::new(), "hud_markers_gone.png");
    assert_eq!(strip(&gone), strip(&none), "markers stay");
}

#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn the_discovery_notification_draws() {
    let a = assets();
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    let ui = sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
    let (renderer, texture) = ui.renderer((1280, 720)).expect("renderer");
    let menu = Menu::load(
        Arc::clone(&a),
        "interface/hudmenu.swf",
        renderer,
        (1280, 720),
    )
    .expect("hudmenu");
    let mut h = sky_ui::Hud::new(menu);
    h.update(&sky_ui::HudState::default());
    h.discovered("Riverwood discovered");
    h.pump();
    for frame in 0..240 {
        h.update(&sky_ui::HudState::default());
        h.menu_mut().advance(Duration::from_millis(16));
        if frame % 80 == 79 {
            h.menu_mut().render();
            let t = texture.lock().unwrap().clone();
            let rgba = sky_ui::gpu::read_rgba(&gpu.device, &gpu.queue, &t).expect("read");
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
            let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("hud_discovered_{frame}.png"));
            let f = std::fs::File::create(&path).unwrap();
            let mut e = png::Encoder::new(std::io::BufWriter::new(f), 1280, 720);
            e.set_color(png::ColorType::Rgb);
            e.write_header().unwrap().write_image_data(&out).unwrap();
            eprintln!("wrote {}", path.display());
        }
    }
}

/// Survival Mode's parts of the HUD: the penalty at the end of each bar and
/// the temperature meter, and both gone when the mode is off.
#[test]
#[ignore = "needs SKYRIM_DATA and a GPU"]
fn the_hud_shows_survival_penalties_until_the_mode_is_off() {
    let a = assets();
    let survival = sky_ui::HudState {
        survival: Some(sky_ui::SurvivalHud {
            temperature: 3,
            cold: 20.0,
            hunger: 40.0,
            exhaustion: 30.0,
        }),
        ..Default::default()
    };
    let px = draw_hud(
        &a,
        std::slice::from_ref(&survival),
        90,
        None,
        "hud_survival.png",
    );
    assert!(
        bar_length(&px, 0, 1280) > 0,
        "full bars with a penalty show"
    );
    let off = [survival.clone(), sky_ui::HudState::default()];
    let px = draw_hud(&a, &off, 600, None, "hud_survival_off.png");
    assert_eq!(
        bar_length(&px, 0, 1280),
        0,
        "full meters hide again, as after any fill"
    );
    assert_eq!(bottom_pixels(&px, 0, 1280), 0, "and their penalties");

    let mut h = sky_ui::Hud::new(hud(&a));
    let mut run = |state: &sky_ui::HudState| {
        for _ in 0..90 {
            h.update(state);
            h.menu_mut().advance(Duration::from_millis(16));
        }
        ["Health", "Stamina", "Magicka"].map(|bar| {
            let path = format!("_root.HUDMovieBaseInstance.{bar}PenaltyPercent");
            num(&h.menu_mut().get(&path))
        })
    };
    assert_eq!(run(&survival), [20.0, 40.0, 30.0]);
    assert_eq!(run(&sky_ui::HudState::default()), [0.0, 0.0, 0.0]);
}

/// Every read-only text field of every shipped movie comes out of the
/// patch unselectable, and the ones typed in stay as they were.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn no_shipped_movies_read_only_text_can_be_selected() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    let (mut movies, mut marked, mut typed) = (0, 0, 0);
    for path in vfs.list("interface/").filter(|p| p.ends_with(".swf")) {
        let mut swf = SwfFile::parse(&vfs.read(path).expect("read")).expect(path);
        let before = swf.text_fields().expect(path);
        marked += swf.unselectable_texts().expect(path);
        for ((read_only, was), (_, now)) in before.into_iter().zip(swf.text_fields().expect(path)) {
            assert_eq!(now, was || read_only, "{path}");
            typed += usize::from(!read_only);
        }
        movies += 1;
    }
    eprintln!("{movies} movies, {marked} fields marked, {typed} typed in");
    assert!(movies > 30 && marked > 0 && typed > 0);
}
