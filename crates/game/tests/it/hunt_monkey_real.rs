//! Bug hunt of 2 January 2027: seeded random play with invariants, over the
//! real data. HUNT_SEEDS="1,2", HUNT_FRAMES, HUNT_PLACE, HUNT_OUT (a folder
//! for the state before and after a load, 100 MB each), HUNT_HARD=1 (mortal,
//! trips between cells, time steps from 1/240 to 0.1 s).

use std::collections::VecDeque;
use std::time::Instant;

use sky_game::session::{Input, Key, Pointer, PointerButton};
use winit::keyboard::KeyCode as K;

use crate::common::Headless;
use crate::common::real::{Place, start};

struct Rng(u64);
impl Rng {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
    fn f(&mut self) -> f32 {
        self.n(10_000) as f32 / 10_000.0
    }
}

const PLAYER: sky_loadorder::GlobalFormId = sky_loadorder::GlobalFormId(0x14);

const KEYS: &[K] = &[
    K::KeyW,
    K::KeyW,
    K::KeyW,
    K::KeyA,
    K::KeyS,
    K::KeyD,
    K::Space,
    K::KeyE,
    K::KeyE,
    K::KeyE,
    K::KeyR,
    K::ControlLeft,
    K::AltLeft,
    K::ShiftLeft,
    K::KeyF,
    K::KeyQ,
    K::KeyI,
    K::KeyP,
    K::KeyJ,
    K::KeyM,
    K::KeyT,
    K::KeyZ,
    K::KeyC,
    K::Tab,
    K::Escape,
    K::Enter,
    K::ArrowUp,
    K::ArrowDown,
    K::ArrowLeft,
    K::ArrowRight,
    K::Digit1,
    K::Digit2,
    K::KeyX,
    K::F2,
    K::F3,
    K::F4,
    K::F6,
    K::F7,
    K::F8,
];

const GIFTS: &[&str] = &[
    "player.additem f 2000",
    "player.additem a 20",
    "player.additem 1d4ec 3",
    "player.additem 1397e 2",
    "player.additem 13982 1",
    "player.additem 3b562 1",
    "player.additem 1397d 60",
    "player.additem 3eadd 5",
    "player.additem 64b33 3",
    "player.additem 2e4ff 3",
    "player.additem 5ace4 8",
    "player.addspell 12fcd",
    "player.addspell 211eb",
    "player.addspell 211ec",
    "player.addspell 211ee",
    "player.addspell 12fcc",
    "player.addspell 204c3",
    "player.addspell 1c789",
    "player.setav health 100000",
];

fn key(code: K, pressed: bool) -> Key {
    Key {
        code,
        pressed,
        repeat: false,
        text: None,
    }
}

/// One thing that cannot be right in any game.
fn check(r: &mut Headless, wide: bool) -> Result<(), String> {
    let at = r.session.camera().position;
    if !at.is_finite() || at.length() > 1.0e6 {
        return Err(format!("the eye is at {at}"));
    }
    let Some(rt) = r.session.runtime_mut() else {
        return Ok(());
    };
    for av in ["Health", "Magicka", "Stamina"] {
        if let Some(v) = rt.actor_value(PLAYER, av)
            && !v.is_finite()
        {
            return Err(format!("{av} {v}"));
        }
    }
    if wide {
        let hands = rt.hands_of(PLAYER);
        let inv = rt.inventory(PLAYER);
        for h in hands.into_iter().flatten() {
            let n = rt.item_count(PLAYER, h);
            if n == 0 && rt.has_spell(PLAYER, h) != Some(true) {
                return Err(format!("holds {h:?} and has none of it"));
            }
            if inv.stolen_count(h) > n {
                return Err(format!("{h:?}: more stolen than carried"));
            }
        }
    }
    Ok(())
}

fn play(place: Place<'_>, name: &str, seed: u64, frames: usize) -> Result<(), String> {
    let Some(mut r) = start(place, |c| c.ui.on = true) else {
        return Ok(());
    };
    let mut g = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let hard = std::env::var_os("HUNT_HARD").is_some();
    let mut deaths = 0usize;
    let mut trips = 0usize;
    if hard {
        r.quicksave();
    }
    for line in GIFTS {
        if hard && line.contains("setav health") {
            continue;
        }
        if let Err(e) = r.session.console_checked(line) {
            eprintln!("gift {line}: {e}");
        }
    }
    let mut log: VecDeque<String> = VecDeque::new();
    let mut slow: Vec<(f32, usize)> = Vec::new();
    let mut down: Vec<(K, usize)> = Vec::new();
    let mut mouse: Vec<(PointerButton, usize)> = Vec::new();
    let mut paused_for = 0usize;
    let mut dead_for = 0usize;
    for f in 0..frames {
        let mut i = Input::default();
        down.retain(|(k, until)| {
            *until > f || {
                i.keys.push(key(*k, false));
                false
            }
        });
        mouse.retain(|(b, until)| {
            *until > f || {
                i.pointer.push(Pointer::Button {
                    button: *b,
                    pressed: false,
                });
                false
            }
        });
        let mut say = |s: String| {
            if log.len() == 40 {
                log.pop_front();
            }
            log.push_back(format!("{f}: {s}"));
        };
        if g.n(9) == 0 {
            let k = KEYS[g.n(KEYS.len())];
            if !down.iter().any(|(d, _)| *d == k) {
                let long = if g.n(3) == 0 { 90 } else { 8 };
                i.keys.push(key(k, true));
                down.push((k, f + 1 + g.n(long)));
                say(format!("{k:?}"));
            }
        }
        if g.n(25) == 0 {
            let b = if g.n(3) == 0 {
                PointerButton::Right
            } else {
                PointerButton::Left
            };
            if !mouse.iter().any(|(d, _)| *d == b) {
                let (x, y) = (f64::from(g.f()) * 1280.0, f64::from(g.f()) * 720.0);
                i.pointer.push(Pointer::Cursor { x, y });
                i.pointer.push(Pointer::Button {
                    button: b,
                    pressed: true,
                });
                mouse.push((b, f + 1 + g.n(60)));
                say(format!("{b:?} at {x:.0},{y:.0}"));
            }
        }
        if g.n(4) == 0 {
            i.pointer.push(Pointer::Motion {
                dx: (g.f() - 0.5) * 60.0,
                dy: (g.f() - 0.5) * 12.0,
            });
        }
        if g.n(900) == 0 {
            let k = if g.n(2) == 0 { K::F5 } else { K::F9 };
            i.keys.push(key(k, true));
            down.push((k, f + 2));
            say(format!("{k:?}"));
        }
        if g.n(700) == 0 {
            i.acts.push(sky_game::player::Act::Meet);
            i.acts.push(sky_game::player::Act::Provoke);
            say("provoke".into());
        }
        if g.n(2500) == 0 {
            i.pointer.push(Pointer::FocusLost);
            say("focus lost".into());
        }
        if hard && g.n(1300) == 0 && !r.session.is_dead() {
            let to = [
                "WhiterunBanneredMare",
                "BleakFallsBarrow01",
                "RiftenRaggedFlagon",
                "WhiterunDragonsreach",
                "Riverwood",
                "WhiterunJorrvaskr",
                "RiverwoodSleepingGiantInn",
            ][g.n(7)];
            let got = r.session.console_checked(&format!("coc {to}"));
            trips += usize::from(got.is_ok());
            say(format!("coc {to}: {got:?}"));
        }
        let dt = if hard {
            [1.0 / 240.0, 1.0 / 60.0, 1.0 / 60.0, 1.0 / 20.0, 0.1][(f / 400) % 5]
        } else {
            crate::common::DT
        };
        let t = Instant::now();
        r.session
            .step(dt, &i, &mut r.scene, &mut sky_game::sink::NoRender);
        r.session
            .presented(sky_game::sink::SceneSink::load_stats(&r.scene));
        slow.push((t.elapsed().as_secs_f32() * 1000.0, f));
        std::thread::sleep(std::time::Duration::from_millis(1));
        let told = |log: &VecDeque<String>, e: String| {
            format!(
                "{name} seed {seed} frame {f}: {e}\n  {}",
                log.iter().cloned().collect::<Vec<_>>().join("\n  ")
            )
        };
        check(&mut r, f % 30 == 0).map_err(|e| told(&log, e))?;
        paused_for = if r.session.world_paused() {
            paused_for + 1
        } else {
            0
        };
        if r.session.is_dead() && dead_for == 0 {
            deaths += 1;
        }
        dead_for = if r.session.is_dead() { dead_for + 1 } else { 0 };
        if dead_for > 3600 {
            return Err(told(&log, "dead for a minute and no load".into()));
        }
        // A menu up for long: can a player get out of it?
        if paused_for > 1500 {
            for (k, _) in down.drain(..) {
                r.step(&Input::release(k));
            }
            for (b, _) in mouse.drain(..) {
                r.step(&Input {
                    pointer: vec![Pointer::Button {
                        button: b,
                        pressed: false,
                    }],
                    ..Input::default()
                });
            }
            let mut out = false;
            for t in 0..40 {
                let k = [K::Escape, K::Tab, K::Enter, K::KeyE][if t < 12 { t % 2 } else { t % 4 }];
                r.tap(k);
                r.wait(45);
                if !r.session.world_paused() {
                    out = true;
                    break;
                }
            }
            if !out {
                return Err(told(&log, "no key leaves the menu".into()));
            }
            paused_for = 0;
        }
    }
    slow.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mid = slow[slow.len() / 2].0;
    println!(
        "HUNT {name} seed {seed}: {frames} frames, {deaths} deaths, {trips} trips, median {mid:.1} ms, worst {:?}",
        &slow[..5]
    );
    // What a load changes at once.
    for _ in 0..12 {
        if !r.session.world_paused() && !r.session.is_dead() && r.session.stands() {
            break;
        }
        r.tap(K::Escape);
        r.wait(60);
    }
    if let Some(out) = std::env::var_os("HUNT_OUT")
        && r.session.stands()
        && !r.session.is_dead()
    {
        let dump = |r: &mut Headless, n: &str| {
            r.quicksave();
            let b = std::fs::read(r.save_path()).expect("the save");
            let (s, _) = sky_save::read(&b, r.session.world().load_order()).expect("reads");
            std::fs::write(
                std::path::Path::new(&out).join(format!("{name}-{seed}-{n}.txt")),
                format!("{s:#?}"),
            )
            .expect("dump");
        };
        dump(&mut r, "a");
        r.quickload();
        dump(&mut r, "b");
    }
    Ok(())
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn random_play_breaks_nothing() {
    let env = |n: &str, d: &str| std::env::var(n).unwrap_or_else(|_| d.into());
    let frames = env("HUNT_FRAMES", "3000").parse().expect("frames");
    let name = env("HUNT_PLACE", "WhiterunBanneredMare");
    let mut bad = Vec::new();
    for seed in env("HUNT_SEEDS", "1")
        .split(',')
        .map(|s| s.trim().parse::<u64>().expect("seed"))
    {
        let place = match name.as_str() {
            "Whiterun" => Place::Grid("WhiterunWorld", (5, -3)),
            "Riverwood" => Place::Grid("Tamriel", (4, -12)),
            n => Place::Cell(n),
        };
        let n = name.clone();
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            play(place, &n, seed, frames)
        }));
        match got {
            Ok(Ok(())) => {}
            Ok(Err(e)) => bad.push(e),
            Err(p) => bad.push(format!(
                "{name} seed {seed} PANIC: {}",
                p.downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_default()
            )),
        }
    }
    for b in &bad {
        println!("HUNT BAD {b}");
    }
    assert!(bad.is_empty(), "{} of the seeds", bad.len());
}
