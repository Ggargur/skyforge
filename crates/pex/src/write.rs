use crate::model::*;
use crate::parse::MAGIC;

struct W(Vec<u8>);

impl W {
    fn u8(&mut self, x: u8) {
        self.0.push(x);
    }
    fn u16(&mut self, x: u16) {
        self.0.extend_from_slice(&x.to_be_bytes());
    }
    fn u32(&mut self, x: u32) {
        self.0.extend_from_slice(&x.to_be_bytes());
    }
    fn u64(&mut self, x: u64) {
        self.0.extend_from_slice(&x.to_be_bytes());
    }
    fn wstring(&mut self, s: &[u8]) {
        self.u16(s.len() as u16);
        self.0.extend_from_slice(s);
    }
    fn value(&mut self, v: &Value) {
        match *v {
            Value::Null => self.u8(0),
            Value::Identifier(i) => {
                self.u8(1);
                self.u16(i);
            }
            Value::String(i) => {
                self.u8(2);
                self.u16(i);
            }
            Value::Int(i) => {
                self.u8(3);
                self.u32(i as u32);
            }
            Value::Float(f) => {
                self.u8(4);
                self.u32(f.to_bits());
            }
            Value::Bool(b) => {
                self.u8(5);
                self.u8(b as u8);
            }
        }
    }
    fn typed_names(&mut self, v: &[TypedName]) {
        self.u16(v.len() as u16);
        for t in v {
            self.u16(t.name);
            self.u16(t.type_name);
        }
    }
    fn function(&mut self, f: &Function) {
        self.u16(f.return_type);
        self.u16(f.doc_string);
        self.u32(f.user_flags);
        self.u8(f.flags);
        self.typed_names(&f.params);
        self.typed_names(&f.locals);
        if !f.is_native() {
            self.u16(f.instructions.len() as u16);
            for i in &f.instructions {
                self.u8(i.op as u8);
                for a in &i.args {
                    self.value(a);
                }
                if i.op.has_varargs() {
                    self.value(&Value::Int(i.varargs.len() as i32));
                    for a in &i.varargs {
                        self.value(a);
                    }
                }
            }
        }
    }
    fn object(&mut self, o: &Object) {
        self.u16(o.name);
        let mut b = W(Vec::new());
        b.u16(o.parent);
        b.u16(o.doc_string);
        b.u32(o.user_flags);
        b.u16(o.auto_state);
        b.u16(o.variables.len() as u16);
        for v in &o.variables {
            b.u16(v.name);
            b.u16(v.type_name);
            b.u32(v.user_flags);
            b.value(&v.value);
        }
        b.u16(o.properties.len() as u16);
        for p in &o.properties {
            b.u16(p.name);
            b.u16(p.type_name);
            b.u16(p.doc_string);
            b.u32(p.user_flags);
            b.u8(p.flags);
            match &p.body {
                PropertyBody::AutoVar(n) => b.u16(*n),
                PropertyBody::Functions { getter, setter } => {
                    if let Some(g) = getter {
                        b.function(g);
                    }
                    if let Some(s) = setter {
                        b.function(s);
                    }
                }
            }
        }
        b.u16(o.states.len() as u16);
        for s in &o.states {
            b.u16(s.name);
            b.u16(s.functions.len() as u16);
            for f in &s.functions {
                b.u16(f.name);
                b.function(&f.function);
            }
        }
        // The size field counts itself plus the body.
        self.u32(b.0.len() as u32 + 4);
        self.0.extend_from_slice(&b.0);
    }
}

impl Pex {
    /// Serialise to Skyrim big-endian PEX bytes. Counts are written as
    /// `u16`; structures larger than the format allows are truncated in count.
    pub fn write(&self) -> Vec<u8> {
        let mut w = W(Vec::new());
        w.u32(MAGIC);
        w.u8(self.major);
        w.u8(self.minor);
        w.u16(self.game_id);
        w.u64(self.compile_time);
        w.wstring(&self.source);
        w.wstring(&self.user);
        w.wstring(&self.machine);
        w.u16(self.strings.len() as u16);
        for s in &self.strings {
            w.wstring(s);
        }
        match &self.debug {
            None => w.u8(0),
            Some(d) => {
                w.u8(1);
                w.u64(d.modification_time);
                w.u16(d.functions.len() as u16);
                for f in &d.functions {
                    w.u16(f.object);
                    w.u16(f.state);
                    w.u16(f.name);
                    w.u8(f.kind.to_u8());
                    w.u16(f.lines.len() as u16);
                    for l in &f.lines {
                        w.u16(*l);
                    }
                }
            }
        }
        w.u16(self.user_flags.len() as u16);
        for f in &self.user_flags {
            w.u16(f.name);
            w.u8(f.bit);
        }
        w.u16(self.objects.len() as u16);
        for o in &self.objects {
            w.object(o);
        }
        w.0
    }
}
