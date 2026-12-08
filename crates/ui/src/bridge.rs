//! The game-to-movie bridge, run before anything else in each menu's
//! first frame.
//!
//! Scaleform lets the game call any AS2 function by its path from the
//! movie root (`_root.HUDMovieBaseInstance.SetHealthMeterPercent`) and get
//! or set any variable. A Flash player only offers the functions a movie
//! registered with `ExternalInterface.addCallback`, so the bridge registers
//! three that do this inside the movie:
//!
//! - [`INVOKE`]`(objectPath, method, args)`: `eval(objectPath)[method].apply(…, args)`
//! - [`GET`]`(path)`: `eval(path)`
//! - [`BOUNDS`]`(path)`: `eval(path).getBounds(_root)`, for clicking a clip
//! - [`SET`]`(objectPath, member, value)`: `eval(objectPath)[member] = value`
//!
//! It also sets up what Scaleform gives every movie before its first
//! frame runs and the menus' constructors test for: `_global.gfxExtensions`
//! and `Stage.visibleRect`/`Stage.safeRect` (corrected for the scale mode
//! once the movie has set it).
//!
//! The bytecode is written by hand from the public AVM1 action reference
//! (SWF File Format Specification v19, chapter 5).

use crate::patch::{TAG_DO_INIT_ACTION, tag};

pub const INVOKE: &str = "__skyforge_invoke";
pub const GET: &str = "__skyforge_get";
pub const BOUNDS: &str = "__skyforge_bounds";
pub const SET: &str = "__skyforge_set";

// Action codes (SWF spec chapter 5).
const POP: u8 = 0x17;
const GET_VARIABLE: u8 = 0x1c;
pub(crate) const SET_MEMBER: u8 = 0x4f;
const DEFINE_LOCAL: u8 = 0x3c;
const RETURN: u8 = 0x3e;
const INIT_OBJECT: u8 = 0x43;
pub(crate) const GET_MEMBER: u8 = 0x4e;
const CALL_METHOD: u8 = 0x52;
const PUSH: u8 = 0x96;
const DEFINE_FUNCTION: u8 = 0x9b;

/// A tiny AVM1 assembler.
#[derive(Default)]
pub(crate) struct Asm(pub(crate) Vec<u8>);

impl Asm {
    pub(crate) fn op(&mut self, code: u8) -> &mut Self {
        self.0.push(code);
        self
    }

    pub(crate) fn long_op(&mut self, code: u8, payload: &[u8]) -> &mut Self {
        self.0.push(code);
        self.0
            .extend_from_slice(&(payload.len() as u16).to_le_bytes());
        self.0.extend_from_slice(payload);
        self
    }

    pub(crate) fn push_str(&mut self, s: &str) -> &mut Self {
        let mut p = vec![0u8];
        p.extend_from_slice(s.as_bytes());
        p.push(0);
        self.long_op(PUSH, &p)
    }

    pub(crate) fn push_null(&mut self) -> &mut Self {
        self.long_op(PUSH, &[2])
    }

    pub(crate) fn push_int(&mut self, v: i32) -> &mut Self {
        let mut p = vec![7u8];
        p.extend_from_slice(&v.to_le_bytes());
        self.long_op(PUSH, &p)
    }

    pub(crate) fn push_bool(&mut self, v: bool) -> &mut Self {
        self.long_op(PUSH, &[5, u8::from(v)])
    }

    /// `name` pushed and read as a variable.
    pub(crate) fn var(&mut self, name: &str) -> &mut Self {
        self.push_str(name).op(GET_VARIABLE)
    }

    /// An anonymous `function (params) { body }`, left on the stack.
    pub(crate) fn function(&mut self, params: &[&str], body: &[u8]) -> &mut Self {
        let mut p = vec![0u8]; // empty name
        p.extend_from_slice(&(params.len() as u16).to_le_bytes());
        for name in params {
            p.extend_from_slice(name.as_bytes());
            p.push(0);
        }
        p.extend_from_slice(&(body.len() as u16).to_le_bytes());
        self.long_op(DEFINE_FUNCTION, &p);
        self.0.extend_from_slice(body);
        self
    }

    /// `flash.external.ExternalInterface.addCallback(name, null, <fn on stack>)`.
    pub(crate) fn add_callback(&mut self, name: &str) -> &mut Self {
        self.push_null()
            .push_str(name)
            .push_int(3)
            .var("flash")
            .push_str("external")
            .op(GET_MEMBER)
            .push_str("ExternalInterface")
            .op(GET_MEMBER)
            .push_str("addCallback")
            .op(CALL_METHOD)
            .op(POP)
    }
}

/// `var o = eval(objPath); return o[method].apply(o, args);`
fn invoke_body() -> Vec<u8> {
    let mut a = Asm::default();
    a.push_str("o")
        .var("objPath")
        .op(GET_VARIABLE)
        .op(DEFINE_LOCAL)
        // apply's arguments, last first: args, o; then the count.
        .var("args")
        .var("o")
        .push_int(2)
        .var("o")
        .var("method")
        .op(GET_MEMBER)
        .push_str("apply")
        .op(CALL_METHOD)
        .op(RETURN);
    a.0
}

/// `return eval(path);`
fn get_body() -> Vec<u8> {
    let mut a = Asm::default();
    a.var("path").op(GET_VARIABLE).op(RETURN);
    a.0
}

/// `return eval(path).getBounds(_root);`
fn bounds_body() -> Vec<u8> {
    let mut a = Asm::default();
    a.var("_root")
        .push_int(1)
        .var("path")
        .op(GET_VARIABLE)
        .push_str("getBounds")
        .op(CALL_METHOD)
        .op(RETURN);
    a.0
}

/// `eval(objPath)[member] = value;`
fn set_body() -> Vec<u8> {
    let mut a = Asm::default();
    a.var("objPath")
        .op(GET_VARIABLE)
        .var("member")
        .var("value")
        .op(SET_MEMBER);
    a.0
}

/// `this.<name>`.
fn this_member(a: &mut Asm, name: &str) {
    a.var("this").push_str(name).op(GET_MEMBER);
}

/// Scaleform's AS2 `TextField` extensions that menus size their boxes
/// with (`numLines`, `getLineMetrics`), approximated from the standard
/// `textWidth`/`textHeight`: one line as wide as the widest. Without
/// them a message box is sized for its buttons only.
fn text_field_extensions(a: &mut Asm) {
    // TextField.prototype.getLineMetrics = function (i) {
    //     return {x: 0, width: this.textWidth, height: this.textHeight};
    // };
    let mut body = Asm::default();
    body.push_str("x").push_int(0).push_str("width");
    this_member(&mut body, "textWidth");
    body.push_str("height");
    this_member(&mut body, "textHeight");
    body.push_int(3).op(INIT_OBJECT).op(RETURN);
    a.var("TextField")
        .push_str("prototype")
        .op(GET_MEMBER)
        .push_str("getLineMetrics")
        .function(&["i"], &body.0)
        .op(SET_MEMBER);
    // TextField.prototype.addProperty("numLines", function () { return 1; }, null);
    let mut getter = Asm::default();
    getter.push_int(1).op(RETURN);
    a.push_null()
        .function(&[], &getter.0)
        .push_str("numLines")
        .push_int(3)
        .var("TextField")
        .push_str("prototype")
        .op(GET_MEMBER)
        .push_str("addProperty")
        .op(CALL_METHOD)
        .op(POP);
}

/// Scaleform's per-controller focus groups on `Selection`, as one
/// controller in group 0. `gfx.managers.FocusHandler` routes a key to the
/// focused clip's `handleInput` through the group of the controller that
/// pressed it; without these it finds no focus and drops every key.
fn selection_extensions(a: &mut Asm) {
    for (name, value) in [
        ("getControllerFocusGroup", 0),
        ("getControllerMaskByFocusGroup", 1),
    ] {
        let mut body = Asm::default();
        body.push_int(value).op(RETURN);
        a.var("Selection")
            .push_str(name)
            .function(&[], &body.0)
            .op(SET_MEMBER);
    }
}

/// `Stage.<name> = {x, y, width, height}`.
fn stage_rect(a: &mut Asm, name: &str, r: (i32, i32, i32, i32)) {
    a.var("Stage").push_str(name);
    for (k, v) in [("x", r.0), ("y", r.1), ("width", r.2), ("height", r.3)] {
        a.push_str(k).push_int(v);
    }
    a.push_int(4).op(INIT_OBJECT).op(SET_MEMBER);
}

/// The `DoInitAction` tag that registers the bridge and sets up the
/// Scaleform globals for a `movie`-sized stage (`Stage.visibleRect`
/// the whole stage, `Stage.safeRect` inset by `safe`). Init actions run
/// as soon as the player reads them, so as the first tag of frame 1 this
/// runs before the movie's own frame-1 code and constructors.
pub fn init_action_tag(movie: (i32, i32), safe: (i32, i32)) -> Vec<u8> {
    let mut a = Asm::default();
    a.var("_global")
        .push_str("gfxExtensions")
        .push_bool(true)
        .op(SET_MEMBER);
    stage_rect(&mut a, "visibleRect", (0, 0, movie.0, movie.1));
    stage_rect(&mut a, "safeRect", (safe.0, safe.1, 0, 0));
    a.function(&["objPath", "method", "args"], &invoke_body())
        .add_callback(INVOKE);
    a.function(&["path"], &get_body()).add_callback(GET);
    a.function(&["path"], &bounds_body()).add_callback(BOUNDS);
    a.function(&["objPath", "member", "value"], &set_body())
        .add_callback(SET);
    text_field_extensions(&mut a);
    selection_extensions(&mut a);
    a.0.push(0); // ActionEndFlag
    // The sprite id an init action is for: none in particular.
    let mut data = 0u16.to_le_bytes().to_vec();
    data.extend_from_slice(&a.0);
    tag(TAG_DO_INIT_ACTION, &data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_encodes_strings_null_terminated() {
        let mut a = Asm::default();
        a.push_str("ab");
        assert_eq!(a.0, vec![PUSH, 4, 0, 0, b'a', b'b', 0]);
    }

    #[test]
    fn function_records_params_and_body_size() {
        let mut a = Asm::default();
        a.function(&["x"], &[RETURN]);
        // code, length (2), name "", 1 param, "x\0", body size 1, body.
        assert_eq!(
            a.0,
            vec![DEFINE_FUNCTION, 7, 0, 0, 1, 0, b'x', 0, 1, 0, RETURN]
        );
    }

    #[test]
    fn the_tag_is_an_init_action_ending_in_the_end_flag() {
        let t = init_action_tag((1280, 720), (24, 18));
        assert_eq!(u16::from_le_bytes([t[0], t[1]]) >> 6, TAG_DO_INIT_ACTION);
        let len = u32::from_le_bytes(t[2..6].try_into().unwrap()) as usize;
        assert_eq!(len + 6, t.len());
        assert_eq!(*t.last().unwrap(), 0);
    }
}
