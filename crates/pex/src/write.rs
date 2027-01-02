use crate::error::WriteError;
use crate::model::*;
use crate::parse::MAGIC;

struct W(Vec<u8>, Option<WriteError>);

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
    /// Write a count, recording an error if it exceeds `u16`.
    fn count(&mut self, what: &'static str, len: usize) {
        match u16::try_from(len) {
            Ok(n) => self.u16(n),
            Err(_) => {
                self.1.get_or_insert(WriteError::TooLarge { what, len });
                self.u16(0);
            }
        }
    }
    fn wstring(&mut self, what: &'static str, s: &[u8]) {
        self.count(what, s.len());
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
        self.count("parameter or local list", v.len());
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
        self.count("instruction list", f.instructions.len());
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
    fn object(&mut self, o: &Object) {
        self.u16(o.name);
        let mut b = W(Vec::new(), None);
        b.u16(o.parent);
        b.u16(o.doc_string);
        b.u32(o.user_flags);
        b.u16(o.auto_state);
        b.count("variable list", o.variables.len());
        for v in &o.variables {
            b.u16(v.name);
            b.u16(v.type_name);
            b.u32(v.user_flags);
            b.value(&v.value);
        }
        b.count("property list", o.properties.len());
        for p in &o.properties {
            b.u16(p.name);
            b.u16(p.type_name);
            b.u16(p.doc_string);
            b.u32(p.user_flags);
            // Flags are normalised from the body so they always match it.
            match &p.body {
                PropertyBody::AutoVar(n) => {
                    b.u8((p.flags & (PROP_READ | PROP_WRITE)) | PROP_AUTOVAR);
                    b.u16(*n);
                }
                PropertyBody::Functions { getter, setter } => {
                    let mut flags = 0;
                    if getter.is_some() {
                        flags |= PROP_READ;
                    }
                    if setter.is_some() {
                        flags |= PROP_WRITE;
                    }
                    b.u8(flags);
                    if let Some(g) = getter {
                        b.function(g);
                    }
                    if let Some(s) = setter {
                        b.function(s);
                    }
                }
            }
        }
        b.count("state list", o.states.len());
        for s in &o.states {
            b.u16(s.name);
            b.count("function list", s.functions.len());
            for f in &s.functions {
                b.u16(f.name);
                b.function(&f.function);
            }
        }
        // The size field counts itself plus the body.
        if let Some(e) = b.1.take() {
            self.1.get_or_insert(e);
        }
        self.u32((b.0.len() as u32).wrapping_add(4));
        self.0.extend_from_slice(&b.0);
    }
}

impl Pex {
    /// Serialise to Skyrim big-endian PEX bytes. Counts are written as
    /// `u16`; a count or length that does not fit is a [`WriteError`].
    pub fn write(&self) -> Result<Vec<u8>, WriteError> {
        let mut w = W(Vec::new(), None);
        w.u32(MAGIC);
        w.u8(self.major);
        w.u8(self.minor);
        w.u16(self.game_id);
        w.u64(self.compile_time);
        w.wstring("source name", &self.source);
        w.wstring("user name", &self.user);
        w.wstring("machine name", &self.machine);
        w.count("string table", self.strings.len());
        for s in &self.strings {
            w.wstring("string table entry", s);
        }
        match &self.debug {
            None => w.u8(0),
            Some(d) => {
                w.u8(1);
                w.u64(d.modification_time);
                w.count("debug function list", d.functions.len());
                for f in &d.functions {
                    w.u16(f.object);
                    w.u16(f.state);
                    w.u16(f.name);
                    w.u8(f.kind.to_u8());
                    w.count("debug line list", f.lines.len());
                    for l in &f.lines {
                        w.u16(*l);
                    }
                }
            }
        }
        w.count("user flag table", self.user_flags.len());
        for f in &self.user_flags {
            w.u16(f.name);
            w.u8(f.bit);
        }
        w.count("object list", self.objects.len());
        for o in &self.objects {
            w.object(o);
        }
        match w.1 {
            Some(e) => Err(e),
            None => Ok(w.0),
        }
    }
}
