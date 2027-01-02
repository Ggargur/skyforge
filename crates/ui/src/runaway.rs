//! Test movies whose scripts run away, as mods' menus have been seen to
//! (Better MessageBox Controls' `messagebox.swf` allocates gigabytes
//! from a `setInterval` callback within one frame under Ruffle). Hand
//! assembled AVM1 (SWF spec chapter 5), for the [`crate::menu`] and
//! [`crate::layer`] tests.

use crate::bridge::{Asm, GET_MEMBER, SET_MEMBER};
use crate::patch::{TAG_DO_ACTION, build_movie, tag};

pub const POP: u8 = 0x17;
const SET_VARIABLE: u8 = 0x1d;
const ADD2: u8 = 0x47;
const INIT_ARRAY: u8 = 0x42;
pub const INIT_OBJECT: u8 = 0x43;
const DEFINE_LOCAL: u8 = 0x3c;
const CALL_FUNCTION: u8 = 0x3d;
const CALL_METHOD: u8 = 0x52;
pub const JUMP: u8 = 0x99;

/// A 640×480 movie whose frame 1 runs `code`.
pub fn movie(code: &Asm) -> Vec<u8> {
    let mut action = code.0.clone();
    action.push(0);
    build_movie(10, 640, 480, &[tag(TAG_DO_ACTION, &action)])
}

/// `body` followed by a jump back to its start: `for (;;) { body }`.
fn forever(body: &Asm) -> Asm {
    let mut a = Asm::default();
    a.0.extend_from_slice(&body.0);
    let back = -i16::try_from(body.0.len() + 5).expect("a short loop");
    a.long_op(JUMP, &back.to_le_bytes());
    a
}

/// `for (;;) {}`.
pub fn spin() -> Asm {
    forever(&Asm::default())
}

/// `var a = []; for (;;) a.push(<30 000 x> + a.length);`: keeps every
/// string, about 30 KB an iteration.
pub fn hoard() -> Asm {
    let big = "x".repeat(30_000);
    let mut body = Asm::default();
    body.push_str(&big)
        .var("a")
        .push_str("length")
        .op(GET_MEMBER)
        .op(ADD2)
        .push_int(1)
        .var("a")
        .push_str("push")
        .op(CALL_METHOD)
        .op(POP);
    let mut a = Asm::default();
    a.push_str("a").push_int(0).op(INIT_ARRAY).op(DEFINE_LOCAL);
    a.0.extend_from_slice(&forever(&body).0);
    a
}

/// `_root.s = "x";` doubled to 8 MiB: something for [`scan`] to read.
pub fn long_string() -> Asm {
    let mut a = Asm::default();
    a.var("_root").push_str("s").push_str("x").op(SET_MEMBER);
    for _ in 0..23 {
        a.var("_root").push_str("s");
        for _ in 0..2 {
            a.var("_root").push_str("s").op(GET_MEMBER);
        }
        a.op(ADD2).op(SET_MEMBER);
    }
    a
}

/// `_root.s.indexOf("z");`, `times` over: few actions, each slow on
/// [`long_string`].
pub fn scan(times: usize) -> Asm {
    let mut a = Asm::default();
    for _ in 0..times {
        a.push_str("z")
            .push_int(1)
            .var("_root")
            .push_str("s")
            .op(GET_MEMBER)
            .push_str("indexOf")
            .op(CALL_METHOD)
            .op(POP);
    }
    a
}

/// `fscommand("buttonPress");`: a message box answering by itself.
pub fn press_button() -> Asm {
    const GET_URL: u8 = 0x83;
    let mut a = Asm::default();
    a.long_op(GET_URL, b"FSCommand:buttonPress\0\0");
    a
}

/// `var s = "x"; for (;;) s = s + s;`: the heap doubles every few
/// actions.
pub fn double() -> Asm {
    let mut body = Asm::default();
    body.push_str("s")
        .var("s")
        .var("s")
        .op(ADD2)
        .op(SET_VARIABLE);
    let mut a = Asm::default();
    a.push_str("s").push_str("x").op(DEFINE_LOCAL);
    a.0.extend_from_slice(&forever(&body).0);
    a
}

/// `var i = 0, s = ""; while (i < n) { s = "y" + i; i++; }`: honest
/// work, `n` short-lived strings (garbage the player collects after the
/// call).
pub fn honest(n: i32) -> Asm {
    let mut step = Asm::default();
    step.push_str("s")
        .push_str("y")
        .var("i")
        .op(ADD2)
        .op(SET_VARIABLE);
    times(n, &step)
}

/// `var i = 0; while (i < n) { step; i++; }`.
fn times(n: i32, step: &Asm) -> Asm {
    // while (!(i >= n)) is the compiler's shape; this is the same with
    // Less2 and If.
    const LESS2: u8 = 0x48;
    const NOT: u8 = 0x12;
    const IF: u8 = 0x9d;
    const INCREMENT: u8 = 0x50;
    let mut body = Asm::default();
    body.0.extend_from_slice(&step.0);
    body.push_str("i").var("i").op(INCREMENT).op(SET_VARIABLE);
    let mut cond = Asm::default();
    cond.var("i").push_int(n).op(LESS2).op(NOT);
    // if (!(i < n)) skip the body and the jump back.
    let skip = i16::try_from(body.0.len() + 5).expect("short");
    cond.long_op(IF, &skip.to_le_bytes());
    let mut lp = Asm::default();
    lp.0.extend_from_slice(&cond.0);
    lp.0.extend_from_slice(&body.0);
    let back = -i16::try_from(lp.0.len() + 5).expect("short");
    lp.long_op(JUMP, &back.to_le_bytes());
    let mut a = Asm::default();
    a.push_str("i").push_int(0).op(DEFINE_LOCAL);
    a.push_str("s").push_str("").op(DEFINE_LOCAL);
    a.0.extend_from_slice(&lp.0);
    a
}

/// `_root.<name> = function () { body };`
pub fn define(code: &mut Asm, name: &str, body: &Asm) {
    code.var("_root")
        .push_str(name)
        .function(&[], &body.0)
        .op(SET_MEMBER);
}

/// `setInterval(_root.<name>, ms);`
pub fn set_interval(code: &mut Asm, name: &str, ms: i32) {
    code.push_int(ms)
        .var("_root")
        .push_str(name)
        .op(GET_MEMBER)
        .push_int(2)
        .push_str("setInterval")
        .op(CALL_FUNCTION)
        .op(POP);
}

/// A message box (`_root.MessageMenu`) whose set-up starts `script`
/// every millisecond on an interval, as Better MessageBox Controls'
/// does once its box is used: the box loads and opens normally, and the
/// script runs on the next frame.
pub fn message_box_with_interval(script: &Asm) -> Vec<u8> {
    let mut init = Asm::default();
    set_interval(&mut init, "runaway", 1);
    let mut code = Asm::default();
    define(&mut code, "runaway", script);
    code.var("_root")
        .push_str("MessageMenu")
        .push_str("InitExtensions")
        .function(&[], &init.0)
        .push_int(1)
        .op(INIT_OBJECT)
        .op(SET_MEMBER);
    movie(&code)
}

/// A movie whose frame 1 starts `script` on a 1 ms interval: it runs
/// on every frame from the first.
pub fn interval_movie(script: &Asm) -> Vec<u8> {
    let mut code = Asm::default();
    define(&mut code, "runaway", script);
    set_interval(&mut code, "runaway", 1);
    movie(&code)
}

/// `Mouse.addListener({onMouseDown: function () { setInterval(_root.runaway, 1); }})`
/// with `_root.runaway = function () { script }`: added to a movie, the
/// first click starts `script` on every frame.
pub fn on_first_click(script: &Asm) -> Asm {
    const CALL_METHOD: u8 = 0x52;
    let mut start = Asm::default();
    set_interval(&mut start, "runaway", 1);
    let mut code = Asm::default();
    define(&mut code, "runaway", script);
    code.push_str("onMouseDown")
        .function(&[], &start.0)
        .push_int(1)
        .op(INIT_OBJECT)
        .push_int(1)
        .var("Mouse")
        .push_str("addListener")
        .op(CALL_METHOD)
        .op(POP);
    code
}

#[cfg(test)]
mod real_data {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::patch::SwfFile;
    use crate::{HudState, MenuOrigin, ScriptBudget, UiAssets, UiKey, UiLayer, UiOptions};

    const MESSAGE_BOX: &str = "interface/messagebox.swf";

    /// With `SKYFORGE_RUNAWAY_MOD` set to a folder, writes a mod there for
    /// trying the budget in the viewer: `Interface/messagebox.swf`, the
    /// base game's with [`hoard`] started 2 s after it loads (the box is
    /// up by then with `--ui-message`).
    fn write_viewer_mod(base: &[u8]) {
        let Some(dir) = std::env::var_os("SKYFORGE_RUNAWAY_MOD") else {
            return;
        };
        let mut code = Asm::default();
        define(&mut code, "runaway", &hoard());
        set_interval(&mut code, "runaway", 2000);
        code.op(0);
        let mut swf = SwfFile::parse(base).expect("parse");
        swf.insert_at_start(&tag(TAG_DO_ACTION, &code.0))
            .expect("insert");
        let dir = PathBuf::from(dir).join("Interface");
        std::fs::create_dir_all(&dir).expect("mod folder");
        std::fs::write(dir.join("messagebox.swf"), swf.to_bytes()).expect("write");
    }

    /// The base game's message box with [`on_first_click`]`(hoard)` added
    /// before its own code: a mod's box that works until clicked, then
    /// allocates without end, as Better MessageBox Controls' does.
    #[test]
    #[ignore = "needs SKYRIM_DATA"]
    fn a_runaway_added_to_the_base_games_message_box_is_contained_and_swapped() {
        let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
        let vfs = Arc::new(
            sky_vfs::Vfs::builder()
                .archive(dir.join("Skyrim - Interface.bsa"))
                .build()
                .expect("vfs"),
        );
        let base = vfs.read(MESSAGE_BOX).expect("messagebox.swf").into_owned();
        let mut swf = SwfFile::parse(&base).expect("parse");
        let mut action = on_first_click(&hoard()).0;
        action.push(0);
        swf.insert_at_start(&tag(TAG_DO_ACTION, &action))
            .expect("insert");
        let modded = swf.to_bytes();
        write_viewer_mod(&base);
        let (mods, vanilla) = (Arc::clone(&vfs), vfs);
        let assets = UiAssets::with_vanilla(
            move |p| match p {
                MESSAGE_BOX => Some(modded.clone()),
                _ => mods.read(p).ok().map(|d| d.into_owned()),
            },
            move |p| vanilla.read(p).ok().map(|d| d.into_owned()),
        );
        let mut l = UiLayer::new(assets, None, (1280, 720), UiOptions::default());
        assert_eq!(l.origins().1, Some(MenuOrigin::Mod));
        let state = HudState::default();
        let run = |l: &mut UiLayer, n: usize| {
            for _ in 0..n {
                l.update(Duration::from_millis(16), &state);
            }
        };
        l.message("The forge is lit.", &["Yes", "No"]);
        l.message("Second", &[]);
        run(&mut l, 10);
        // The mod's box works: a click answers it.
        crate::heap::reset_peak();
        let start = crate::heap::thread_net().expect("CountingAlloc in tests");
        let t = cpu_time::ThreadTime::now();
        let clicked = l
            .message_box()
            .unwrap()
            .menu_mut()
            .click("_root.MessageMenu.Buttons.Button0");
        assert!(clicked);
        run(&mut l, 10);
        let took = t.elapsed();
        let peak = crate::heap::thread_peak().unwrap() - start;
        eprintln!("contained in {took:?}, heap peak {} MiB", peak >> 20);
        let answers = l.take_answers();
        assert_eq!(answers.len(), 1, "{answers:?}");
        assert_eq!(answers[0].button, 0);
        // The runaway started; the base game's box took over with the
        // queued message.
        assert_eq!(l.origins().1, Some(MenuOrigin::Base));
        assert_eq!(l.message_box().unwrap().current().unwrap().text, "Second");
        let cap = ScriptBudget::MOD.heap as i64;
        assert!(peak < cap + (64 << 20), "peak {} MiB", peak >> 20);
        assert!(took < Duration::from_secs(10), "{took:?}");
        // And it answers.
        run(&mut l, 5);
        l.key(UiKey::Enter, true);
        l.key(UiKey::Enter, false);
        run(&mut l, 5);
        let answers = l.take_answers();
        assert_eq!(answers.len(), 1, "{answers:?}");
        assert_eq!(answers[0].request.text, "Second");
    }
}
