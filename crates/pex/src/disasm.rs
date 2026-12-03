//! Text listing of a [`Pex`], in an assembly style modelled on the common
//! Papyrus assembler layout (`.info`, `.object`, `.function`, `.code`, ...).

use crate::model::*;
use std::fmt::Write;

fn quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn value(p: &Pex, v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Identifier(i) => p.name(*i).into_owned(),
        Value::String(i) => quote(&p.name(*i)),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => format!("{f:?}"),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
    }
}

fn typed_value(p: &Pex, v: &Value) -> String {
    match v {
        Value::Null => "Null".into(),
        Value::Identifier(_) => format!("Identifier {}", value(p, v)),
        Value::String(_) => format!("String {}", value(p, v)),
        Value::Int(_) => format!("Int {}", value(p, v)),
        Value::Float(_) => format!("Float {}", value(p, v)),
        Value::Bool(_) => format!("Bool {}", value(p, v)),
    }
}

struct D<'a> {
    p: &'a Pex,
    out: String,
}

impl D<'_> {
    fn line(&mut self, depth: usize, text: impl AsRef<str>) {
        for _ in 0..depth {
            self.out.push_str("  ");
        }
        self.out.push_str(text.as_ref().trim_end());
        self.out.push('\n');
    }

    fn lines_for(
        &self,
        object: u16,
        state: Option<u16>,
        name: u16,
        kind: DebugFunctionKind,
    ) -> Option<&[u16]> {
        let d = self.p.debug.as_ref()?;
        d.functions
            .iter()
            .find(|f| {
                f.object == object
                    && f.name == name
                    && f.kind == kind
                    && state.is_none_or(|s| f.state == s)
            })
            .map(|f| f.lines.as_slice())
    }

    fn function(&mut self, depth: usize, header: String, f: &Function, lines: Option<&[u16]>) {
        let mut h = header;
        if f.is_global() {
            h.push_str(" static");
        }
        if f.is_native() {
            h.push_str(" native");
        }
        self.line(depth, h);
        let p = self.p;
        self.line(depth + 1, format!(".userFlags {}", f.user_flags));
        self.line(
            depth + 1,
            format!(".docString {}", quote(&p.name(f.doc_string))),
        );
        self.line(depth + 1, format!(".return {}", p.name(f.return_type)));
        self.line(depth + 1, ".paramTable");
        for t in &f.params {
            self.line(
                depth + 2,
                format!(".param {} {}", p.name(t.name), p.name(t.type_name)),
            );
        }
        self.line(depth + 1, ".endParamTable");
        self.line(depth + 1, ".localTable");
        for t in &f.locals {
            self.line(
                depth + 2,
                format!(".local {} {}", p.name(t.name), p.name(t.type_name)),
            );
        }
        self.line(depth + 1, ".endLocalTable");
        self.line(depth + 1, ".code");
        for (n, ins) in f.instructions.iter().enumerate() {
            let mut s = ins.op.mnemonic().to_string();
            for a in ins.args.iter().chain(&ins.varargs) {
                s.push(' ');
                s.push_str(&value(p, a));
            }
            if let Some(l) = lines.and_then(|l| l.get(n)) {
                let _ = write!(s, " ; line {l}");
            }
            self.line(depth + 2, s);
        }
        self.line(depth + 1, ".endCode");
        self.line(depth, ".endFunction");
    }
}

/// Render `pex` as a readable listing.
pub fn disassemble(pex: &Pex) -> String {
    let mut d = D {
        p: pex,
        out: String::new(),
    };
    let p = pex;
    d.line(0, ".info");
    d.line(1, format!(".source {}", quote(&p.source_name())));
    d.line(
        1,
        format!(".version {}.{} game {}", p.major, p.minor, p.game_id),
    );
    if let Some(dbg) = &p.debug {
        d.line(1, format!(".modifyTime {}", dbg.modification_time));
    }
    d.line(1, format!(".compileTime {}", p.compile_time));
    d.line(1, format!(".user {}", quote(&p.user_name())));
    d.line(1, format!(".computer {}", quote(&p.machine_name())));
    d.line(0, ".endInfo");
    d.line(0, ".userFlagsRef");
    for f in &p.user_flags {
        d.line(1, format!(".flag {} {}", p.name(f.name), f.bit));
    }
    d.line(0, ".endUserFlagsRef");
    d.line(0, ".objectTable");
    for o in &p.objects {
        d.line(
            1,
            format!(".object {} {}", p.name(o.name), p.name(o.parent)),
        );
        d.line(2, format!(".userFlags {}", o.user_flags));
        d.line(2, format!(".docString {}", quote(&p.name(o.doc_string))));
        d.line(2, format!(".autoState {}", p.name(o.auto_state)));
        d.line(2, ".variableTable");
        for v in &o.variables {
            d.line(
                3,
                format!(".variable {} {}", p.name(v.name), p.name(v.type_name)),
            );
            d.line(4, format!(".userFlags {}", v.user_flags));
            d.line(4, format!(".initialValue {}", typed_value(p, &v.value)));
            d.line(3, ".endVariable");
        }
        d.line(2, ".endVariableTable");
        d.line(2, ".propertyTable");
        for pr in &o.properties {
            d.line(
                3,
                format!(".property {} {}", p.name(pr.name), p.name(pr.type_name)),
            );
            d.line(4, format!(".userFlags {}", pr.user_flags));
            d.line(4, format!(".docString {}", quote(&p.name(pr.doc_string))));
            match &pr.body {
                PropertyBody::AutoVar(n) => d.line(4, format!(".autoVar {}", p.name(*n))),
                PropertyBody::Functions { getter, setter } => {
                    if let Some(g) = getter {
                        let l = d
                            .lines_for(o.name, None, pr.name, DebugFunctionKind::Getter)
                            .map(<[u16]>::to_vec);
                        d.function(4, ".getter".into(), g, l.as_deref());
                    }
                    if let Some(s) = setter {
                        let l = d
                            .lines_for(o.name, None, pr.name, DebugFunctionKind::Setter)
                            .map(<[u16]>::to_vec);
                        d.function(4, ".setter".into(), s, l.as_deref());
                    }
                }
            }
            d.line(3, ".endProperty");
        }
        d.line(2, ".endPropertyTable");
        d.line(2, ".stateTable");
        for s in &o.states {
            d.line(3, format!(".state {}", p.name(s.name)));
            for f in &s.functions {
                let l = d
                    .lines_for(o.name, Some(s.name), f.name, DebugFunctionKind::Method)
                    .map(<[u16]>::to_vec);
                d.function(
                    4,
                    format!(".function {}", p.name(f.name)),
                    &f.function,
                    l.as_deref(),
                );
            }
            d.line(3, ".endState");
        }
        d.line(2, ".endStateTable");
        d.line(1, ".endObject");
    }
    d.line(0, ".endObjectTable");
    d.out
}
