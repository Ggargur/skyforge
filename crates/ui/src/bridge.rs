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
//! - [`FONT_SIZE`]`(path)` and [`SET_FONT_SIZE`]`(path, size)`: a text
//!   field's font size, read and set over all its text
//!   ([`crate::Menu::fit_text`])
//!
//! It also sets up what Scaleform gives every movie before its first
//! frame runs and the menus' constructors test for: `_global.gfxExtensions`
//! and `Stage.visibleRect`/`Stage.safeRect` (corrected for the scale mode
//! once the movie has set it).
//!
//! `Mouse.getTopMostEntity`, which every menu movie calls, is defined in
//! `mouse_extensions`.
//!
//! The bytecode is written by hand from the public AVM1 action reference
//! (SWF File Format Specification v19, chapter 5).

use crate::mouse_extensions::mouse_extensions;
use crate::patch::{TAG_DO_INIT_ACTION, tag};

pub const INVOKE: &str = "__skyforge_invoke";
pub const GET: &str = "__skyforge_get";
pub const BOUNDS: &str = "__skyforge_bounds";
pub const SET: &str = "__skyforge_set";
pub const FONT_SIZE: &str = "__skyforge_font_size";
pub const SET_FONT_SIZE: &str = "__skyforge_set_font_size";
/// The `ExternalInterface.call` name text fields translate `$` strings
/// through ([`crate::translations`]); answered by the player's
/// interface provider, never passed to the game.
pub const TRANSLATE: &str = "__skyforge_tr";
/// The `ExternalInterface.call` name a text field's `htmlText` goes
/// through when it has an `<IMG>` ([`without_image_spaces`]); answered
/// by the player's interface provider, never passed to the game.
pub const IMAGE_SPACES: &str = "__skyforge_img";
/// `_global` members holding the text field prototypes: the one with the
/// player's own `text`/`htmlText` (see [`translation_hooks`]) and the
/// movies' own.
const NATIVE_PROTO: &str = "__skyforge_tf";
const MOVIE_PROTO: &str = "__skyforge_tp";

// Action codes (SWF spec chapter 5).
const NOT: u8 = 0x12;
const POP: u8 = 0x17;
const SET_VARIABLE: u8 = 0x1d;
const NEW_OBJECT: u8 = 0x40;
const TYPE_OF: u8 = 0x44;
const EQUALS2: u8 = 0x49;
const JUMP_IF: u8 = 0x9d;
const GET_VARIABLE: u8 = 0x1c;
pub(crate) const SET_MEMBER: u8 = 0x4f;
const DEFINE_LOCAL: u8 = 0x3c;
const RETURN: u8 = 0x3e;
const INIT_OBJECT: u8 = 0x43;
const ADD: u8 = 0x47;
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

    /// `If`: pops a condition and, when true, skips the next `skip`
    /// bytes.
    pub(crate) fn skip_if(&mut self, skip: usize) -> &mut Self {
        let skip = i16::try_from(skip).expect("a short branch");
        self.long_op(JUMP_IF, &skip.to_le_bytes())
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

/// `return eval(path).getTextFormat().size;` (null when the text has
/// more than one size).
fn font_size_body() -> Vec<u8> {
    let mut a = Asm::default();
    a.push_int(0)
        .var("path")
        .op(GET_VARIABLE)
        .push_str("getTextFormat")
        .op(CALL_METHOD)
        .push_str("size")
        .op(GET_MEMBER)
        .op(RETURN);
    a.0
}

/// `var t = new TextFormat(); t.size = size; eval(path).setTextFormat(t);`
/// A format with only the size set changes nothing else (colours set
/// on parts of the text stay).
fn set_font_size_body() -> Vec<u8> {
    let mut a = Asm::default();
    a.push_str("t")
        .push_int(0)
        .push_str("TextFormat")
        .op(NEW_OBJECT)
        .op(DEFINE_LOCAL)
        .var("t")
        .push_str("size")
        .var("size")
        .op(SET_MEMBER)
        .var("t")
        .push_int(1)
        .var("path")
        .op(GET_VARIABLE)
        .push_str("setTextFormat")
        .op(CALL_METHOD)
        .op(POP);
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
    // TextField.prototype.getCharBoundaries = function (i) {
    //     return {bottom: this.textHeight + 2};
    // };
    // Only the last line's bottom is asked for (the journal puts the
    // objectives under it): the text's height and its 2-pixel gutter.
    let mut bounds = Asm::default();
    bounds.push_str("bottom");
    this_member(&mut bounds, "textHeight");
    bounds
        .push_int(2)
        .op(ADD)
        .push_int(1)
        .op(INIT_OBJECT)
        .op(RETURN);
    a.var("TextField")
        .push_str("prototype")
        .op(GET_MEMBER)
        .push_str("getCharBoundaries")
        .function(&["i"], &bounds.0)
        .op(SET_MEMBER);
    line_extensions(a);
}

/// The text field member holding the character offsets the host laid
/// the lines out at (see the `line_extensions` shim the bridge installs).
pub const LINES: &str = "__skyforge_lines";

/// Scaleform's `getLineOffset(line)` and `getLineIndexAtPoint(x, y)`,
/// which a Flash player lacks, answered from a table the host lays out
/// instead: `getLineIndexAtPoint` takes `y` as the line's index and
/// `getLineOffset(i)` reads `this.__skyforge_lines[i]`. The book's page
/// renderer cuts its pages with them ([`crate::book_menu`]); the host
/// sets the table and the page tops it asks about.
fn line_extensions(a: &mut Asm) {
    // getLineOffset = function (i) { return this.__skyforge_lines[i]; }
    let mut offset = Asm::default();
    this_member(&mut offset, LINES);
    offset.var("i").op(GET_MEMBER).op(RETURN);
    // getLineIndexAtPoint = function (x, y) { return y; }
    let mut index = Asm::default();
    index.var("y").op(RETURN);
    for (name, params, body) in [
        ("getLineOffset", &["i"][..], offset.0),
        ("getLineIndexAtPoint", &["x", "y"][..], index.0),
    ] {
        a.var("TextField")
            .push_str("prototype")
            .op(GET_MEMBER)
            .push_str(name)
            .function(params, &body)
            .op(SET_MEMBER);
    }
}

/// `var s = this.__proto__; this.__proto__ = _global.<NATIVE_PROTO>;`:
/// the player's own `text`/`htmlText` answer for `this` until
/// [`restore_proto`].
fn swap_to_native_proto(a: &mut Asm) {
    a.push_str("s");
    this_member(a, "__proto__");
    a.op(DEFINE_LOCAL);
    a.var("this")
        .push_str("__proto__")
        .var("_global")
        .push_str(NATIVE_PROTO)
        .op(GET_MEMBER)
        .op(SET_MEMBER);
}

/// `this.__proto__ = s;`
fn restore_proto(a: &mut Asm) {
    a.var("this").push_str("__proto__").var("s").op(SET_MEMBER);
}

/// The getter of `prop` over the player's own: `swap; var r =
/// this[prop]; restore; return r;`. For `htmlText`, before the return:
///
/// ```text
/// if (r.indexOf("<IMG ") != -1)
///     r = flash.external.ExternalInterface.call(IMAGE_SPACES, r);
/// ```
fn text_getter(prop: &str) -> Vec<u8> {
    let mut a = Asm::default();
    swap_to_native_proto(&mut a);
    a.push_str("r");
    this_member(&mut a, prop);
    a.op(DEFINE_LOCAL);
    restore_proto(&mut a);
    // if (r == null) r = this[DETACHED prop];
    let mut detached = Asm::default();
    detached.push_str("r");
    this_member(&mut detached, &format!("{DETACHED}{prop}"));
    detached.op(SET_VARIABLE);
    a.var("r")
        .push_null()
        .op(EQUALS2)
        .op(NOT)
        .skip_if(detached.0.len());
    a.0.extend_from_slice(&detached.0);
    if prop == "htmlText" {
        let mut call = Asm::default();
        call.push_str("r")
            .var("r")
            .push_str(IMAGE_SPACES)
            .push_int(2)
            .var("flash")
            .push_str("external")
            .op(GET_MEMBER)
            .push_str("ExternalInterface")
            .op(GET_MEMBER)
            .push_str("call")
            .op(CALL_METHOD)
            .op(SET_VARIABLE);
        a.push_str("<IMG ")
            .push_int(1)
            .var("r")
            .push_str("indexOf")
            .op(CALL_METHOD)
            .push_int(-1)
            .op(EQUALS2)
            .skip_if(call.0.len());
        a.0.extend_from_slice(&call.0);
    }
    a.var("r").op(RETURN);
    a.0
}

/// `html` as a text field's `htmlText` getter gives it, less the space
/// Ruffle writes after each `<IMG>` tag. The image is one character of
/// the field's text (a space) and its tag makes it anew when the HTML is
/// read in, but Ruffle's getter writes that character out too, so text
/// read back in would have one space more per image each time (a book's
/// pages, copied out of one field into another, would drift). Scaleform
/// reads back what was read in.
pub fn without_image_spaces(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find("<IMG ") {
        let Some(close) = tag_end(&rest[i..]) else {
            break;
        };
        let after = i + close + 1;
        out.push_str(&rest[..after]);
        rest = &rest[after..];
        rest = rest.strip_prefix(' ').unwrap_or(rest);
    }
    out.push_str(rest);
    out
}

/// The offset of the `>` that ends the tag `tag` starts with, past any
/// `>` in a quoted attribute value (a `SRC` is written unescaped).
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in tag.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// What a text field made with `new TextField()` keeps its text under:
/// it is no display object, so the player's own `text` of it is nothing.
/// `hudmenu.swf` has Scaleform translate a word so (read from its
/// ActionScript), and reads it back.
const DETACHED: &str = "__skyforge_";

/// The setter of `prop` over the player's own:
///
/// ```text
/// if (typeof v == "string" && v.charAt(0) == "$" && !this.noTranslate)
///     v = flash.external.ExternalInterface.call(TRANSLATE, v);
/// swap; this[prop] = v; restore;
/// ```
fn text_setter(prop: &str) -> Vec<u8> {
    // v = ExternalInterface.call(TRANSLATE, v)
    let mut call = Asm::default();
    call.push_str("v")
        .var("v")
        .push_str(TRANSLATE)
        .push_int(2)
        .var("flash")
        .push_str("external")
        .op(GET_MEMBER)
        .push_str("ExternalInterface")
        .op(GET_MEMBER)
        .push_str("call")
        .op(CALL_METHOD)
        .op(SET_VARIABLE);
    // if (this.noTranslate) skip the call
    let mut no_translate = Asm::default();
    this_member(&mut no_translate, "noTranslate");
    no_translate.skip_if(call.0.len());
    no_translate.0.extend_from_slice(&call.0);
    // if (v.charAt(0) != "$") skip
    let mut dollar = Asm::default();
    dollar
        .push_int(0)
        .push_int(1)
        .var("v")
        .push_str("charAt")
        .op(CALL_METHOD)
        .push_str("$")
        .op(EQUALS2)
        .op(NOT)
        .skip_if(no_translate.0.len());
    dollar.0.extend_from_slice(&no_translate.0);
    // if (typeof v != "string") skip
    let mut a = Asm::default();
    a.var("v")
        .op(TYPE_OF)
        .push_str("string")
        .op(EQUALS2)
        .op(NOT)
        .skip_if(dollar.0.len());
    a.0.extend_from_slice(&dollar.0);
    swap_to_native_proto(&mut a);
    a.var("this").push_str(prop).var("v").op(SET_MEMBER);
    restore_proto(&mut a);
    a.var("this")
        .push_str(&format!("{DETACHED}{prop}"))
        .var("v")
        .op(SET_MEMBER);
    a.0
}

/// Scaleform translates a text field's text that starts with `$` when
/// a script sets it (`text`, `htmlText`), unless the field's
/// `noTranslate` is set. A Flash player does not, so `TextField`'s
/// `text` and `htmlText` are wrapped:
///
/// - The player defines its own `text`/`htmlText` on a text field
///   prototype the first time a `TextField` is made with it. Making one
///   with a spare object as the prototype puts a copy of them there
///   (`_global.__skyforge_tf`); making one with the real prototype puts
///   them on it, so the wrappers below are not overwritten later.
/// - The wrappers, set with `addProperty` on the real prototype,
///   translate what is set through [`TRANSLATE`], then point the field's
///   `__proto__` at the spare prototype for the moment the player's own
///   property is read or written.
fn translation_hooks(a: &mut Asm) {
    let text_field_proto = |a: &mut Asm| {
        a.var("TextField").push_str("prototype");
    };
    // _global.MOVIE_PROTO = TextField.prototype;
    a.var("_global").push_str(MOVIE_PROTO);
    text_field_proto(a);
    a.op(GET_MEMBER).op(SET_MEMBER);
    // _global.NATIVE_PROTO = new Object();
    a.var("_global")
        .push_str(NATIVE_PROTO)
        .push_int(0)
        .push_str("Object")
        .op(NEW_OBJECT)
        .op(SET_MEMBER);
    // TextField.prototype = _global.NATIVE_PROTO; new TextField();
    text_field_proto(a);
    a.var("_global")
        .push_str(NATIVE_PROTO)
        .op(GET_MEMBER)
        .op(SET_MEMBER)
        .push_int(0)
        .push_str("TextField")
        .op(NEW_OBJECT)
        .op(POP);
    // TextField.prototype = _global.MOVIE_PROTO; new TextField();
    text_field_proto(a);
    a.var("_global")
        .push_str(MOVIE_PROTO)
        .op(GET_MEMBER)
        .op(SET_MEMBER)
        .push_int(0)
        .push_str("TextField")
        .op(NEW_OBJECT)
        .op(POP);
    for prop in ["text", "htmlText"] {
        // TextField.prototype.addProperty(prop, getter, setter);
        a.function(&["v"], &text_setter(prop))
            .function(&[], &text_getter(prop))
            .push_str(prop)
            .push_int(3);
        text_field_proto(a);
        a.op(GET_MEMBER)
            .push_str("addProperty")
            .op(CALL_METHOD)
            .op(POP);
    }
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
    a.function(&["path"], &font_size_body())
        .add_callback(FONT_SIZE);
    a.function(&["path", "size"], &set_font_size_body())
        .add_callback(SET_FONT_SIZE);
    text_field_extensions(&mut a);
    translation_hooks(&mut a);
    selection_extensions(&mut a);
    mouse_extensions(&mut a);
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
    fn the_space_written_after_an_image_is_dropped() {
        let html = "<P><IMG SRC=\"a.png\" WIDTH=\"4\"> <FONT>Ab <IMG SRC='b>c.png'>  x</FONT></P>";
        assert_eq!(
            without_image_spaces(html),
            "<P><IMG SRC=\"a.png\" WIDTH=\"4\"><FONT>Ab <IMG SRC='b>c.png'> x</FONT></P>"
        );
        assert_eq!(without_image_spaces("no images "), "no images ");
        assert_eq!(without_image_spaces("<IMG SRC=\"x>"), "<IMG SRC=\"x>");
    }

    #[test]
    fn the_space_after_an_image_tag_read_back_is_dropped() {
        let read = "<P>ab<FONT SIZE=\"2\"><IMG SRC=\"img://a.png\">  </FONT>cd \
                    <IMG SRC=\"img://b.png\"></P>";
        assert_eq!(
            without_image_spaces(read),
            "<P>ab<FONT SIZE=\"2\"><IMG SRC=\"img://a.png\"> </FONT>cd \
             <IMG SRC=\"img://b.png\"></P>"
        );
        assert_eq!(without_image_spaces("<P>a  b</P>"), "<P>a  b</P>");
    }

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
