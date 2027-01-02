//! Scaleform's `Mouse.getTopMostEntity`, which Flash does not have, in
//! hand-written AVM1 (as the rest of [`crate::bridge`]).
//!
//! Every menu movie of the base game calls it. The tween menu's four
//! entries take a click only when it answers that they are under the
//! pointer, and the CLIK lists take the wheel only when it answers one
//! of their parts.
//!
//! The signatures are those of Scaleform's AS2 extension reference
//! (`Mouse` class): `([mouseIndex])`, `(testAll, [mouseIndex])`,
//! `(x, y)` and `(x, y, testAll)`; `testAll` (the default) considers
//! every character, else only those with button handlers, and the result
//! is the topmost character at the point. There is one mouse here, so
//! `mouseIndex` is ignored.
//!
//! The walk goes down the display list from `_root`, into the clips
//! `hitTest` puts under the point, and takes the highest depth at each
//! level. `_visible = false` hides a clip and all in it. Buttons and text
//! fields have no `hitTest` in AS2: their box (`_x`, `_width`, …) stands
//! for them. `hitTest` counts hidden children, so a clip that covers the
//! point only through one is passed over while anything else is there.
//!
//! A clip's own shapes and static text answer for the clip, and may lie
//! over its children: the journal's stepper compares the answer with its
//! arrow button (an arrow shape over an unnamed clip), while its slider
//! compares the answer's parent with the scroll arrow (an unnamed clip
//! and no shape). AS2 cannot ask what a shape covers, so a shape above
//! counts as covering only when the answer would be an unnamed child
//! that answered nothing below it: art no movie can name. It is looked
//! for [`SHAPE_REACH`] depths up (`getInstanceAtDepth` answers the clip
//! itself for a depth holding a shape).
//! It visits at most [`MAX_VISITS`] characters and [`MAX_NESTING`] levels:
//! mods' movies run it too. TODO(unverified): what Scaleform answers with
//! nothing under the pointer (undefined here).
//!
//! # Sources
//!
//! Which movies ask it, and when, was seen in the running movies and in
//! the compiled ActionScript of the game's `interface/tweenmenu.swf`
//! and item menus (`inventorymenu.swf`, `containermenu.swf`,
//! `bartermenu.swf`, `magicmenu.swf`, `craftingmenu.swf`)
//! (docs/clean-room.md, "The interface movies"). The function itself is
//! in none of them: it is Scaleform's, written here from its reference.

use crate::bridge::{Asm, GET_MEMBER, SET_MEMBER};

/// Characters one call looks into, over all levels.
pub const MAX_VISITS: i32 = 4096;
/// Levels of the display list one call goes down.
pub const MAX_NESTING: i32 = 32;
/// Depths above a clip's unnamed child searched for the clip's own shape
/// (the base game's button glyphs put theirs up to 11 above).
pub const SHAPE_REACH: i32 = 16;

const TOP: &str = "__skyforge_top";
const VISIT: &str = "__skyforge_visit";

const SUBTRACT: u8 = 0x0b;
const NOT: u8 = 0x12;
const SET_VARIABLE: u8 = 0x1d;
const DEFINE_LOCAL: u8 = 0x3c;
const CALL_FUNCTION: u8 = 0x3d;
const RETURN: u8 = 0x3e;
const INIT_OBJECT: u8 = 0x43;
const TYPE_OF: u8 = 0x44;
const ADD2: u8 = 0x47;
const LESS2: u8 = 0x48;
const EQUALS2: u8 = 0x49;
const STACK_SWAP: u8 = 0x4d;
const CALL_METHOD: u8 = 0x52;
const INSTANCE_OF: u8 = 0x54;
const ENUMERATE2: u8 = 0x55;
const STRICT_EQUALS: u8 = 0x66;
const GREATER: u8 = 0x67;
const JUMP: u8 = 0x99;
const PUSH: u8 = 0x96;

/// The clips' button handlers (`testAll` false looks for these).
const HANDLERS: [&str; 7] = [
    "onPress",
    "onRelease",
    "onReleaseOutside",
    "onRollOver",
    "onRollOut",
    "onDragOver",
    "onDragOut",
];

/// The few statement forms the functions below are written in.
impl Asm {
    fn push_undefined(&mut self) -> &mut Self {
        self.long_op(PUSH, &[3])
    }

    /// `name.member` read.
    fn member(&mut self, name: &str, member: &str) -> &mut Self {
        self.var(name).push_str(member).op(GET_MEMBER)
    }

    /// `var name = <value>;`
    fn local(&mut self, name: &str, value: impl FnOnce(&mut Asm)) -> &mut Self {
        self.push_str(name);
        value(self);
        self.op(DEFINE_LOCAL)
    }

    /// `name = <value>;`
    fn assign(&mut self, name: &str, value: impl FnOnce(&mut Asm)) -> &mut Self {
        self.push_str(name);
        value(self);
        self.op(SET_VARIABLE)
    }

    /// `if (<the value on the stack>) { then }`
    fn when(&mut self, then: impl FnOnce(&mut Asm)) -> &mut Self {
        let mut body = Asm::default();
        then(&mut body);
        self.op(NOT).skip_if(body.0.len());
        self.0.extend_from_slice(&body.0);
        self
    }

    /// `if (<the value on the stack>) return <value>;`
    fn return_when(&mut self, value: impl FnOnce(&mut Asm)) -> &mut Self {
        self.when(|a| {
            value(a);
            a.op(RETURN);
        })
    }

    /// `for (var name in <the object on the stack>) { body }`, `body`
    /// without `break` or `return`.
    fn for_in(&mut self, name: &str, body: impl FnOnce(&mut Asm)) -> &mut Self {
        self.op(ENUMERATE2);
        // The next name (null after the last) into the local.
        let mut head = Asm::default();
        head.push_str(name)
            .op(STACK_SWAP)
            .op(DEFINE_LOCAL)
            .var(name)
            .push_null()
            .op(EQUALS2);
        let mut inner = Asm::default();
        body(&mut inner);
        // `If` and `Jump` are five bytes each.
        let back = head.0.len() + 5 + inner.0.len() + 5;
        self.0.extend_from_slice(&head.0);
        self.skip_if(inner.0.len() + 5);
        self.0.extend_from_slice(&inner.0);
        let back = i16::try_from(back).expect("a short loop");
        self.long_op(JUMP, &(-back).to_le_bytes())
    }

    /// `name(args…)`, the arguments given in order.
    fn call(&mut self, name: &str, args: &[&dyn Fn(&mut Asm)]) -> &mut Self {
        for a in args.iter().rev() {
            a(self);
        }
        self.push_int(args.len() as i32)
            .push_str(name)
            .op(CALL_FUNCTION)
    }
}

fn var(name: &'static str) -> impl Fn(&mut Asm) {
    move |a| {
        a.var(name);
    }
}

/// `function top(o, p, level)`: the topmost character at `p` inside the
/// clip `o`, which covers it; `o` itself when none of its children does
/// and `p.all`, unless (`p.strict`) a hidden child covers it.
fn top_body() -> Vec<u8> {
    let mut a = Asm::default();
    a.local("best", |a| {
        a.push_undefined();
    })
    .local("deepest", |a| {
        a.push_undefined();
    })
    .local("hidden", |a| {
        a.push_bool(false);
    })
    .local("c", |a| {
        a.push_undefined();
    })
    .local("h", |a| {
        a.push_undefined();
    })
    .local("d", |a| {
        a.push_undefined();
    });
    a.var("level").push_int(MAX_NESTING).op(LESS2).when(|a| {
        a.var("o").for_in("k", |a| {
            a.assign("c", |a| {
                a.var("o").var("k").op(GET_MEMBER);
            });
            a.assign("h", |a| {
                a.call(VISIT, &[&var("o"), &var("c"), &var("p"), &var("level")]);
            });
            // Hidden, but in the way of `hitTest`.
            a.var("h").push_bool(false).op(STRICT_EQUALS).when(|a| {
                a.assign("hidden", |a| {
                    a.push_bool(true);
                })
                .assign("h", |a| {
                    a.push_undefined();
                });
            });
            a.var("h").op(TYPE_OF).push_str("undefined").op(EQUALS2);
            a.op(NOT).when(|a| {
                a.assign("d", |a| {
                    a.push_int(0).var("c").push_str("getDepth").op(CALL_METHOD);
                });
                // Not below the one held (`!(d < deepest)`).
                a.var("d").var("deepest").op(LESS2).push_bool(true);
                a.op(STRICT_EQUALS).op(NOT).when(|a| {
                    a.assign("best", |a| {
                        a.var("h");
                    })
                    .assign("deepest", |a| {
                        a.var("d");
                    });
                });
            });
        });
    });
    a.var("best").op(TYPE_OF).push_str("undefined").op(EQUALS2);
    a.op(NOT).when(|a| {
        under_shape(a);
        a.var("best").op(RETURN);
    });
    // p.all && !(p.strict && hidden)
    a.member("p", "all").when(|a| {
        a.member("p", "strict").op(NOT).return_when(|a| {
            a.var("o");
        });
        a.var("hidden").op(NOT).return_when(|a| {
            a.var("o");
        });
    });
    a.push_undefined().op(RETURN);
    a.0
}

/// In `top`: `return o` when `best` is an unnamed clip of `o` (Flash
/// names those `instanceN`) and one of `o`'s shapes lies above it.
fn under_shape(a: &mut Asm) {
    // Only a test of everything sees shapes.
    a.member("p", "all").when(|a| {
        a.member("best", "_parent").var("o").op(EQUALS2).when(|a| {
            // best._name.indexOf("instance") == 0
            a.push_str("instance")
                .push_int(1)
                .member("best", "_name")
                .push_str("indexOf")
                .op(CALL_METHOD)
                .push_int(0)
                .op(EQUALS2)
                .when(|a| {
                    for above in 1..=SHAPE_REACH {
                        a.var("deepest")
                            .push_int(above)
                            .op(ADD2)
                            .push_int(1)
                            .var("o")
                            .push_str("getInstanceAtDepth")
                            .op(CALL_METHOD)
                            .var("o")
                            .op(STRICT_EQUALS)
                            .return_when(|a| {
                                a.var("o");
                            });
                    }
                });
        });
    });
}

/// `function visit(o, c, p, level)`: what the child `c` of `o` puts at
/// `p`: a character, false for a hidden one that covers it, else
/// undefined.
fn visit_body() -> Vec<u8> {
    let mut a = Asm::default();
    // Only the display list, not what a variable points at.
    a.member("c", "_parent").var("o").op(EQUALS2).op(NOT);
    a.return_when(|a| {
        a.push_undefined();
    });
    a.local("clip", |a| {
        a.var("c").op(TYPE_OF).push_str("movieclip").op(EQUALS2);
    });
    a.var("clip").op(NOT).when(|a| {
        a.var("c").var("Button").op(INSTANCE_OF).op(NOT).when(|a| {
            a.var("c").var("TextField").op(INSTANCE_OF).op(NOT);
            a.return_when(|a| {
                a.push_undefined();
            });
        });
    });
    a.member("p", "left")
        .push_int(1)
        .op(LESS2)
        .return_when(|a| {
            a.push_undefined();
        });
    a.var("p").push_str("left");
    a.member("p", "left")
        .push_int(1)
        .op(SUBTRACT)
        .op(SET_MEMBER);

    a.var("clip").when(|a| {
        // !c.hitTest(p.x, p.y, true)
        a.push_bool(true);
        a.member("p", "y");
        a.member("p", "x");
        a.push_int(3).var("c").push_str("hitTest").op(CALL_METHOD);
        a.op(NOT).return_when(|a| {
            a.push_undefined();
        });
    });
    a.var("clip").op(NOT).when(|a| {
        // The point in `o`'s space against the box of `c`.
        a.local("q", |a| {
            a.push_str("x");
            a.member("p", "x");
            a.push_str("y");
            a.member("p", "y");
            a.push_int(2).op(INIT_OBJECT);
        });
        a.var("q")
            .push_int(1)
            .var("o")
            .push_str("globalToLocal")
            .op(CALL_METHOD)
            .op(0x17);
        for (axis, at, size) in [("x", "_x", "_width"), ("y", "_y", "_height")] {
            a.member("q", axis).member("c", at).op(LESS2);
            a.return_when(|a| {
                a.push_undefined();
            });
            a.member("q", axis);
            a.member("c", at).member("c", size).op(ADD2).op(GREATER);
            a.return_when(|a| {
                a.push_undefined();
            });
        }
    });
    a.member("c", "_visible").op(NOT).return_when(|a| {
        a.push_bool(false);
    });
    a.member("p", "all").op(NOT).when(|a| {
        for handler in HANDLERS {
            a.member("c", handler).return_when(|a| {
                a.var("c");
            });
        }
    });
    a.var("clip").return_when(|a| {
        a.call(
            TOP,
            &[&var("c"), &var("p"), &|a: &mut Asm| {
                a.var("level").push_int(1).op(ADD2);
            }],
        );
    });
    a.member("p", "all").return_when(|a| {
        a.var("c");
    });
    a.var("c").var("Button").op(INSTANCE_OF).return_when(|a| {
        a.var("c");
    });
    a.push_undefined().op(RETURN);
    a.0
}

/// `Mouse.getTopMostEntity`: reads its arguments, then walks the list.
fn entry_body() -> Vec<u8> {
    let mut a = Asm::default();
    let arg = |a: &mut Asm, i: i32| {
        a.var("arguments").push_int(i).op(GET_MEMBER);
    };
    let is = |a: &mut Asm, i: i32, kind: &str| {
        arg(a, i);
        a.op(TYPE_OF).push_str(kind).op(EQUALS2);
    };
    a.local("p", |a| {
        a.push_str("all")
            .push_bool(true)
            .push_str("strict")
            .push_bool(true)
            .push_str("left")
            .push_int(MAX_VISITS)
            .push_int(3)
            .op(INIT_OBJECT);
    });
    a.local("at", |a| {
        a.push_bool(false);
    });
    // (x, y, [testAll])
    is(&mut a, 0, "number");
    a.when(|a| {
        is(a, 1, "number");
        a.when(|a| {
            a.assign("at", |a| {
                a.push_bool(true);
            });
            a.var("p").push_str("x");
            arg(a, 0);
            a.op(SET_MEMBER);
            a.var("p").push_str("y");
            arg(a, 1);
            a.op(SET_MEMBER);
            is(a, 2, "boolean");
            a.when(|a| {
                a.var("p").push_str("all");
                arg(a, 2);
                a.op(SET_MEMBER);
            });
        });
    });
    // ([testAll], [mouseIndex]): at the pointer, in stage space.
    a.var("at").op(NOT).when(|a| {
        is(a, 0, "boolean");
        a.when(|a| {
            a.var("p").push_str("all");
            arg(a, 0);
            a.op(SET_MEMBER);
        });
        a.local("q", |a| {
            a.push_str("x");
            a.member("_root", "_xmouse");
            a.push_str("y");
            a.member("_root", "_ymouse");
            a.push_int(2).op(INIT_OBJECT);
        });
        a.var("q")
            .push_int(1)
            .var("_root")
            .push_str("localToGlobal")
            .op(CALL_METHOD)
            .op(0x17);
        for axis in ["x", "y"] {
            a.var("p").push_str(axis);
            a.member("q", axis);
            a.op(SET_MEMBER);
        }
    });
    let walk = |a: &mut Asm| {
        a.call(
            TOP,
            &[&var("_root"), &var("p"), &|a: &mut Asm| {
                a.push_int(0);
            }],
        );
    };
    a.local("r", walk);
    // Nothing solid: hidden children no longer stand in the way.
    let nothing = |a: &mut Asm, then: &dyn Fn(&mut Asm)| {
        a.var("r").op(TYPE_OF).push_str("undefined").op(EQUALS2);
        a.when(|a| then(a));
        a.var("r").var("_root").op(EQUALS2).when(|a| then(a));
    };
    nothing(&mut a, &|a| {
        a.var("p")
            .push_str("strict")
            .push_bool(false)
            .op(SET_MEMBER);
        a.var("p")
            .push_str("left")
            .push_int(MAX_VISITS)
            .op(SET_MEMBER);
        a.assign("r", walk);
    });
    a.var("r").var("_root").op(EQUALS2).return_when(|a| {
        a.push_undefined();
    });
    a.var("r").op(RETURN);
    a.0
}

/// Defines `Mouse.getTopMostEntity` and its walk (part of the bridge's
/// init action).
pub(crate) fn mouse_extensions(a: &mut Asm) {
    for (name, params, body) in [
        (TOP, &["o", "p", "level"][..], top_body()),
        (VISIT, &["o", "c", "p", "level"][..], visit_body()),
    ] {
        a.var("_global")
            .push_str(name)
            .function(params, &body)
            .op(SET_MEMBER);
    }
    a.var("Mouse")
        .push_str("getTopMostEntity")
        .function(&[], &entry_body())
        .op(SET_MEMBER);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ruffle_render::backend::ViewportDimensions;
    use ruffle_render::backend::null::NullRenderer;

    use super::*;

    const GET_VARIABLE: u8 = 0x1c;
    use crate::assets::UiAssets;
    use crate::menu::{Menu, UiMouse, Value};
    use crate::patch::{TAG_DO_ACTION, build_movie, tag};

    /// A 640×480 movie with `_root.at(args…)`, the path of what
    /// `getTopMostEntity(args…)` answers, and `_root.arm(clip)`, which
    /// gives a clip a button handler.
    fn movie() -> Menu {
        let mut code = Asm::default();
        for (name, params) in [
            ("at0", &[][..]),
            ("at1", &["a"][..]),
            ("at2", &["a", "b"][..]),
            ("at3", &["a", "b", "c"][..]),
        ] {
            let mut body = Asm::default();
            body.push_str("");
            for p in params.iter().rev() {
                body.var(p);
            }
            body.push_int(params.len() as i32)
                .var("Mouse")
                .push_str("getTopMostEntity")
                .op(CALL_METHOD)
                .op(ADD2)
                .op(RETURN);
            code.var("_root")
                .push_str(name)
                .function(params, &body.0)
                .op(SET_MEMBER);
        }
        let mut arm = Asm::default();
        arm.var("clip")
            .op(GET_VARIABLE)
            .push_str("onRelease")
            .function(&[], &[])
            .op(SET_MEMBER);
        code.var("_root")
            .push_str("arm")
            .function(&["clip"], &arm.0)
            .op(SET_MEMBER);
        code.0.push(0);
        let movie = build_movie(10, 640, 480, &[tag(TAG_DO_ACTION, &code.0)]);
        let assets = UiAssets::new(move |p| (p == "interface/test.swf").then(|| movie.clone()));
        let renderer = NullRenderer::new(ViewportDimensions {
            width: 640,
            height: 480,
            scale_factor: 1.0,
        });
        let mut m =
            Menu::load(assets, "interface/test.swf", Box::new(renderer), (640, 480)).expect("load");
        m.advance(Duration::from_millis(100));
        m
    }

    fn n(v: f64) -> Value {
        Value::Number(v)
    }

    /// A child clip of `parent` with a square of side `size` at `x, y`.
    fn square(m: &mut Menu, parent: &str, name: &str, depth: f64, (x, y, size): (f64, f64, f64)) {
        m.invoke(
            &format!("{parent}.createEmptyMovieClip"),
            &[name.to_string().into(), n(depth)],
        );
        let c = format!("{parent}.{name}");
        m.invoke(&format!("{c}.beginFill"), &[n(255.0), n(100.0)]);
        m.invoke(&format!("{c}.moveTo"), &[n(x), n(y)]);
        for (x, y) in [(x + size, y), (x + size, y + size), (x, y + size), (x, y)] {
            m.invoke(&format!("{c}.lineTo"), &[n(x), n(y)]);
        }
        m.invoke(&format!("{c}.endFill"), &[]);
    }

    fn at(m: &mut Menu, args: &[Value]) -> String {
        match m.invoke(&format!("_root.at{}", args.len()), args) {
            Value::String(s) => s,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_topmost_visible_character_at_the_point_is_answered() {
        let mut m = movie();
        square(&mut m, "_root", "low", 1.0, (10.0, 10.0, 100.0));
        square(&mut m, "_root", "high", 2.0, (50.0, 50.0, 100.0));
        square(&mut m, "_root.low", "inner", 1.0, (20.0, 20.0, 10.0));
        let p = |x: f64, y: f64| [n(x), n(y)];
        assert_eq!(at(&mut m, &p(25.0, 25.0)), "_level0.low.inner");
        assert_eq!(at(&mut m, &p(15.0, 15.0)), "_level0.low");
        assert_eq!(at(&mut m, &p(60.0, 60.0)), "_level0.high");
        assert_eq!(at(&mut m, &p(400.0, 400.0)), "undefined");
        // Depth, not the order they were made in.
        square(&mut m, "_root", "under", 0.0, (50.0, 50.0, 100.0));
        assert_eq!(at(&mut m, &p(60.0, 60.0)), "_level0.high");
        m.set("_root.high._visible", false.into());
        assert_eq!(at(&mut m, &p(60.0, 60.0)), "_level0.low");
        // At the pointer.
        m.mouse(UiMouse::Move { x: 25.0, y: 25.0 });
        assert_eq!(at(&mut m, &[]), "_level0.low.inner");
        assert_eq!(at(&mut m, &[Value::Bool(true)]), "_level0.low.inner");
        assert_eq!(at(&mut m, &[n(0.0)]), "_level0.low.inner");
    }

    #[test]
    fn test_all_false_answers_only_what_takes_a_button() {
        let mut m = movie();
        square(&mut m, "_root", "button", 1.0, (10.0, 10.0, 100.0));
        square(&mut m, "_root.button", "art", 1.0, (20.0, 20.0, 10.0));
        square(&mut m, "_root", "cover", 2.0, (10.0, 10.0, 100.0));
        m.invoke("_root.arm", &["_root.button".into()]);
        let p = [n(25.0), n(25.0), Value::Bool(false)];
        assert_eq!(at(&mut m, &p), "_level0.button");
        assert_eq!(at(&mut m, &[n(25.0), n(25.0)]), "_level0.cover");
    }

    #[test]
    fn a_hidden_child_does_not_put_its_parent_over_what_is_there() {
        let mut m = movie();
        square(&mut m, "_root", "low", 1.0, (10.0, 10.0, 100.0));
        m.invoke("_root.createEmptyMovieClip", &["overlay".into(), n(2.0)]);
        square(&mut m, "_root.overlay", "flash", 1.0, (0.0, 0.0, 300.0));
        m.set("_root.overlay.flash._visible", false.into());
        assert_eq!(at(&mut m, &[n(25.0), n(25.0)]), "_level0.low");
        // With nothing else there it is the clip itself.
        assert_eq!(at(&mut m, &[n(200.0), n(200.0)]), "_level0.overlay");
    }

    #[test]
    fn a_text_field_counts_by_its_box() {
        let mut m = movie();
        square(&mut m, "_root", "low", 1.0, (10.0, 10.0, 100.0));
        m.invoke(
            "_root.createTextField",
            &["label".into(), n(2.0), n(20.0), n(20.0), n(50.0), n(20.0)],
        );
        assert_eq!(at(&mut m, &[n(30.0), n(30.0)]), "_level0.label");
        assert_eq!(at(&mut m, &[n(90.0), n(90.0)]), "_level0.low");
    }

    #[test]
    fn a_movie_with_too_much_to_walk_is_cut_short() {
        let mut m = movie();
        // Deeper than the walk goes: it stops at a parent.
        let mut path = "_root".to_string();
        for _ in 0..MAX_NESTING + 8 {
            square(&mut m, &path, "a", 1.0, (0.0, 0.0, 100.0));
            path.push_str(".a");
        }
        let got = at(&mut m, &[n(50.0), n(50.0)]);
        assert_eq!(got.matches(".a").count() as i32, MAX_NESTING, "{got}");
        assert!(!m.overran());
    }
}
