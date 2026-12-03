//! Hand-built PEX bytes (big-endian, Skyrim) used by the synthetic tests.
#![allow(dead_code)]

pub fn u8b(v: &mut Vec<u8>, x: u8) {
    v.push(x);
}
pub fn u16b(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}
pub fn u32b(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}
pub fn u64b(v: &mut Vec<u8>, x: u64) {
    v.extend_from_slice(&x.to_be_bytes());
}
pub fn wstr(v: &mut Vec<u8>, s: &str) {
    u16b(v, s.len() as u16);
    v.extend_from_slice(s.as_bytes());
}
pub fn var_int(v: &mut Vec<u8>, x: i32) {
    u8b(v, 3);
    u32b(v, x as u32);
}
pub fn var_ident(v: &mut Vec<u8>, s: u16) {
    u8b(v, 1);
    u16b(v, s);
}
pub fn var_str(v: &mut Vec<u8>, s: u16) {
    u8b(v, 2);
    u16b(v, s);
}

/// String table indices used by `sample()`.
/// 0 "Sample" 1 "ObjectReference" 2 "" 3 "GetState" 4 "Int" 5 "x" 6 "::x_var"
/// 7 "None" 8 "Prop" 9 "OnActivate" 10 "Debug" 11 "Notification" 12 "hello" 13 "::temp"
pub const STRINGS: [&str; 14] = [
    "Sample",
    "ObjectReference",
    "",
    "GetState",
    "Int",
    "x",
    "::x_var",
    "None",
    "Prop",
    "OnActivate",
    "Debug",
    "Notification",
    "hello",
    "::temp",
];

fn function(v: &mut Vec<u8>, ret: u16, native: bool) {
    u16b(v, ret);
    u16b(v, 2); // doc
    u32b(v, 0); // user flags
    u8b(v, if native { 2 } else { 0 });
    u16b(v, 1); // params
    u16b(v, 5);
    u16b(v, 4);
    u16b(v, 1); // locals
    u16b(v, 13);
    u16b(v, 4);
    if native {
        u16b(v, 0); // natives still carry an (empty) instruction count
    } else {
        u16b(v, 4); // instructions
        u8b(v, 1); // IAdd
        var_ident(v, 13);
        var_ident(v, 5);
        var_int(v, 7);
        u8b(v, 25); // CallStatic Debug Notification ::temp, 1 arg
        var_ident(v, 10);
        var_ident(v, 11);
        var_ident(v, 13);
        var_int(v, 1);
        var_str(v, 12);
        u8b(v, 23); // CallMethod GetState self dest, 0 args
        var_ident(v, 3);
        var_ident(v, 5);
        var_ident(v, 13);
        var_int(v, 0);
        u8b(v, 26); // Return
        var_int(v, 5);
    }
}

pub fn sample() -> Vec<u8> {
    let mut v = Vec::new();
    u32b(&mut v, 0xFA57C0DE);
    u8b(&mut v, 3);
    u8b(&mut v, 2);
    u16b(&mut v, 1);
    u64b(&mut v, 1_600_000_000);
    wstr(&mut v, "Sample.psc");
    wstr(&mut v, "user");
    wstr(&mut v, "machine");
    u16b(&mut v, STRINGS.len() as u16);
    for s in STRINGS {
        wstr(&mut v, s);
    }
    // debug info
    u8b(&mut v, 1);
    u64b(&mut v, 1_500_000_000);
    u16b(&mut v, 1);
    u16b(&mut v, 0);
    u16b(&mut v, 7);
    u16b(&mut v, 9);
    u8b(&mut v, 0);
    u16b(&mut v, 4);
    for l in [10u16, 11, 11, 12] {
        u16b(&mut v, l);
    }
    // user flags
    u16b(&mut v, 1);
    u16b(&mut v, 8);
    u8b(&mut v, 0);
    // objects
    u16b(&mut v, 1);
    u16b(&mut v, 0); // name
    let mut body = Vec::new();
    u16b(&mut body, 1); // parent
    u16b(&mut body, 2); // doc
    u32b(&mut body, 0); // user flags
    u16b(&mut body, 7); // auto state
    u16b(&mut body, 1); // variables
    u16b(&mut body, 6);
    u16b(&mut body, 4);
    u32b(&mut body, 0);
    var_int(&mut body, 42);
    u16b(&mut body, 2); // properties
    // autovar property
    u16b(&mut body, 8);
    u16b(&mut body, 4);
    u16b(&mut body, 2);
    u32b(&mut body, 0);
    u8b(&mut body, 7);
    u16b(&mut body, 6);
    // read/write property with getter and setter
    u16b(&mut body, 5);
    u16b(&mut body, 4);
    u16b(&mut body, 2);
    u32b(&mut body, 1);
    u8b(&mut body, 3);
    function(&mut body, 4, false);
    function(&mut body, 7, false);
    u16b(&mut body, 2); // states
    u16b(&mut body, 7);
    u16b(&mut body, 1);
    u16b(&mut body, 9);
    function(&mut body, 7, false);
    u16b(&mut body, 3);
    u16b(&mut body, 1);
    u16b(&mut body, 3);
    function(&mut body, 4, true);
    u32b(&mut v, body.len() as u32 + 4);
    v.extend_from_slice(&body);
    v
}

/// Bytes of a function body (no name) with the given flags and raw
/// instruction bytes (`n` instructions).
pub fn fn_bytes(flags: u8, n: u16, instrs: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    u16b(&mut v, 0); // return
    u16b(&mut v, 0); // doc
    u32b(&mut v, 0);
    u8b(&mut v, flags);
    u16b(&mut v, 0); // params
    u16b(&mut v, 0); // locals
    u16b(&mut v, n);
    v.extend_from_slice(instrs);
    v
}

/// A one-object file; `after_auto` is everything after the auto-state field
/// (variable count, variables, property count, ..., states). The object size
/// is computed unless `size_override` is given.
pub fn object_file(after_auto: &[u8], size_override: Option<u32>) -> Vec<u8> {
    let mut v = Vec::new();
    u32b(&mut v, 0xFA57C0DE);
    u8b(&mut v, 3);
    u8b(&mut v, 2);
    u16b(&mut v, 1);
    u64b(&mut v, 0);
    wstr(&mut v, "");
    wstr(&mut v, "");
    wstr(&mut v, "");
    u16b(&mut v, 1);
    wstr(&mut v, "a");
    u8b(&mut v, 0); // no debug
    u16b(&mut v, 0); // no user flags
    u16b(&mut v, 1); // one object
    u16b(&mut v, 0);
    let mut body = Vec::new();
    u16b(&mut body, 0);
    u16b(&mut body, 0);
    u32b(&mut body, 0);
    u16b(&mut body, 0);
    body.extend_from_slice(after_auto);
    u32b(&mut v, size_override.unwrap_or(body.len() as u32 + 4));
    v.extend_from_slice(&body);
    v
}

/// After-auto bytes: no variables, no properties, one state "a" with one
/// function "a" whose body is `f`.
pub fn one_function(f: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    u16b(&mut v, 0); // vars
    u16b(&mut v, 0); // props
    u16b(&mut v, 1); // states
    u16b(&mut v, 0);
    u16b(&mut v, 1);
    u16b(&mut v, 0);
    v.extend_from_slice(f);
    v
}

/// After-auto bytes: one property (name/type/doc 0, flags, then `rest`) and no
/// states.
pub fn one_property(flags: u8, rest: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    u16b(&mut v, 0);
    u16b(&mut v, 1);
    u16b(&mut v, 0);
    u16b(&mut v, 0);
    u16b(&mut v, 0);
    u32b(&mut v, 0);
    u8b(&mut v, flags);
    v.extend_from_slice(rest);
    u16b(&mut v, 0); // states
    v
}
