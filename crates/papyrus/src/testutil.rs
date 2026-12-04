//! Tiny script builder for synthetic tests: assembles text code into a
//! `sky_pex::Pex` and writes it with sky-pex's writer.

use crate::{MemoryLog, MemorySource, Value, Vm};
use sky_pex::{
    DebugFunction, DebugFunctionKind, DebugInfo, Function, Instruction, NamedFunction, Object,
    Opcode, Pex, Property, PropertyBody, State, TypedName, Variable,
};
use std::collections::HashMap;

#[derive(Default)]
struct Strings {
    list: Vec<Vec<u8>>,
    map: HashMap<String, u16>,
}

impl Strings {
    fn id(&mut self, s: &str) -> u16 {
        if let Some(&i) = self.map.get(s) {
            return i;
        }
        let i = self.list.len() as u16;
        self.list.push(s.as_bytes().to_vec());
        self.map.insert(s.to_owned(), i);
        i
    }
}

/// A function: return type, params, locals, assembly text, flags.
#[derive(Clone)]
pub struct Func {
    ret: String,
    params: Vec<(String, String)>,
    locals: Vec<(String, String)>,
    code: String,
    flags: u8,
}

impl Func {
    pub fn new(ret: &str) -> Self {
        Self {
            ret: ret.into(),
            params: vec![],
            locals: vec![],
            code: String::new(),
            flags: 0,
        }
    }
    pub fn params(mut self, p: &[(&str, &str)]) -> Self {
        self.params = p
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        self
    }
    pub fn locals(mut self, l: &[(&str, &str)]) -> Self {
        self.locals = l
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        self
    }
    pub fn code(mut self, c: &str) -> Self {
        self.code = c.into();
        self
    }
    pub fn global(mut self) -> Self {
        self.flags |= sky_pex::FUNC_GLOBAL;
        self
    }
    pub fn native(mut self) -> Self {
        self.flags |= sky_pex::FUNC_NATIVE;
        self
    }
}

enum Prop {
    Auto(String),
    Fns(Option<Func>, Option<Func>),
}

pub struct Script {
    name: String,
    parent: String,
    auto_state: String,
    vars: Vec<(String, String, String)>,
    props: Vec<(String, String, Prop)>,
    funcs: Vec<(String, String, Func)>,
}

fn tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut s = String::from("\"");
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                s.push(c);
            }
            out.push(s);
        } else {
            let mut s = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                s.push(c);
                chars.next();
            }
            out.push(s);
        }
    }
    out
}

fn literal(tok: &str, st: &mut Strings) -> sky_pex::Value {
    use sky_pex::Value as V;
    if let Some(s) = tok.strip_prefix('"') {
        return V::String(st.id(s));
    }
    match tok.to_ascii_lowercase().as_str() {
        "true" => return V::Bool(true),
        "false" => return V::Bool(false),
        "none" => return V::Null,
        _ => {}
    }
    let first = tok.chars().next().unwrap_or(' ');
    if first.is_ascii_digit() || (first == '-' && tok.len() > 1) {
        if tok.contains('.') {
            return V::Float(tok.parse().expect("float literal"));
        }
        return V::Int(tok.parse().expect("int literal"));
    }
    V::Identifier(st.id(tok))
}

fn assemble(code: &str, st: &mut Strings) -> Vec<Instruction> {
    code.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with(';'))
        .map(|l| {
            let t = tokens(l);
            let op = *Opcode::ALL
                .iter()
                .find(|o| o.mnemonic().eq_ignore_ascii_case(&t[0]))
                .unwrap_or_else(|| panic!("unknown mnemonic {}", t[0]));
            let vals: Vec<_> = t[1..].iter().map(|a| literal(a, st)).collect();
            let n = op.fixed_args();
            assert!(vals.len() >= n, "too few args in `{l}`");
            Instruction {
                op,
                args: vals[..n].to_vec(),
                varargs: vals[n..].to_vec(),
            }
        })
        .collect()
}

impl Script {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            parent: String::new(),
            auto_state: String::new(),
            vars: vec![],
            props: vec![],
            funcs: vec![],
        }
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn extends(mut self, parent: &str) -> Self {
        self.parent = parent.into();
        self
    }
    pub fn auto_state(mut self, s: &str) -> Self {
        self.auto_state = s.into();
        self
    }
    /// Object variable with an initial literal (`none` for no value).
    pub fn var(mut self, name: &str, ty: &str, init: &str) -> Self {
        self.vars.push((name.into(), ty.into(), init.into()));
        self
    }
    pub fn auto_prop(mut self, name: &str, ty: &str, var: &str) -> Self {
        self.props
            .push((name.into(), ty.into(), Prop::Auto(var.into())));
        self
    }
    pub fn prop(mut self, name: &str, ty: &str, get: Option<Func>, set: Option<Func>) -> Self {
        self.props
            .push((name.into(), ty.into(), Prop::Fns(get, set)));
        self
    }
    pub fn func(mut self, state: &str, name: &str, f: Func) -> Self {
        self.funcs.push((state.into(), name.into(), f));
        self
    }
    /// The GetState/GotoState pair the compiler generates in root scripts.
    pub fn with_state_functions(self) -> Self {
        self.func("", "GetState", Func::new("String").code("Return ::State"))
            .func(
                "",
                "GotoState",
                Func::new("None")
                    .params(&[("newState", "String")])
                    .locals(&[("::NoneVar", "None")])
                    .code(
                        "CallMethod onEndState self ::NoneVar\n\
                     Assign ::State newState\n\
                     CallMethod onBeginState self ::NoneVar",
                    ),
            )
    }

    pub fn build(&self) -> Vec<u8> {
        let mut st = Strings::default();
        let mut dbg = Vec::new();
        let name = st.id(&self.name);
        let empty = st.id("");
        let mut mk = |f: &Func, st: &mut Strings, fname: &str, state: &str, kind| {
            let instructions = assemble(&f.code, st);
            let tn = |v: &Vec<(String, String)>, st: &mut Strings| {
                v.iter()
                    .map(|(n, t)| TypedName {
                        name: st.id(n),
                        type_name: st.id(t),
                    })
                    .collect::<Vec<_>>()
            };
            let func = Function {
                return_type: st.id(&f.ret),
                doc_string: 0,
                user_flags: 0,
                flags: f.flags,
                params: tn(&f.params, st),
                locals: tn(&f.locals, st),
                instructions,
            };
            dbg.push(DebugFunction {
                object: 0,
                state: st.id(state),
                name: st.id(fname),
                kind,
                lines: (1..=func.instructions.len() as u16).collect(),
            });
            func
        };
        let variables = self
            .vars
            .iter()
            .map(|(n, t, init)| Variable {
                name: st.id(n),
                type_name: st.id(t),
                user_flags: 0,
                value: literal(init, &mut st),
            })
            .collect();
        let mut properties = Vec::new();
        for (n, t, p) in &self.props {
            let body = match p {
                Prop::Auto(v) => PropertyBody::AutoVar(st.id(v)),
                Prop::Fns(g, s) => PropertyBody::Functions {
                    getter: g
                        .as_ref()
                        .map(|f| mk(f, &mut st, n, "", DebugFunctionKind::Getter)),
                    setter: s
                        .as_ref()
                        .map(|f| mk(f, &mut st, n, "", DebugFunctionKind::Setter)),
                },
            };
            properties.push(Property {
                name: st.id(n),
                type_name: st.id(t),
                doc_string: 0,
                user_flags: 0,
                flags: 3,
                body,
            });
        }
        let mut states: Vec<State> = Vec::new();
        for (sname, fname, f) in &self.funcs {
            let func = mk(f, &mut st, fname, sname, DebugFunctionKind::Method);
            let sid = st.id(sname);
            let nf = NamedFunction {
                name: st.id(fname),
                function: func,
            };
            match states.iter_mut().find(|s| s.name == sid) {
                Some(s) => s.functions.push(nf),
                None => states.push(State {
                    name: sid,
                    functions: vec![nf],
                }),
            }
        }
        let object = Object {
            name,
            parent: st.id(&self.parent),
            doc_string: empty,
            user_flags: 0,
            auto_state: st.id(&self.auto_state),
            variables,
            properties,
            states,
        };
        let pex = Pex {
            major: 3,
            minor: 2,
            game_id: 1,
            compile_time: 0,
            source: format!("{}.psc", self.name).into_bytes(),
            user: vec![],
            machine: vec![],
            strings: st.list,
            debug: Some(DebugInfo {
                modification_time: 0,
                functions: dbg,
            }),
            user_flags: vec![],
            objects: vec![object],
        };
        pex.write().expect("write pex")
    }
}

/// A VM over the given scripts with a memory log.
pub fn vm_with(scripts: &[Script]) -> (Vm, MemoryLog) {
    let mut src = MemorySource::default();
    for s in scripts {
        src.insert(&s.name, s.build());
    }
    let log = MemoryLog::default();
    (Vm::new(src, log.clone()), log)
}

/// Run a global `T.F` whose body is `code` (return type `ret`, locals
/// `locals`) to completion and return its result.
pub fn eval(ret: &str, locals: &[(&str, &str)], code: &str) -> (Value, MemoryLog) {
    let s = Script::new("T").func("", "F", Func::new(ret).locals(locals).code(code).global());
    let (mut vm, log) = vm_with(&[s]);
    let id = vm.call_static("T", "F", vec![]).expect("call");
    vm.run_ops(1_000_000);
    let v = vm.take_result(id).expect("finished");
    (v, log)
}
