//! Instruction execution.

use crate::link::{BinOp, ClassId, Ins, Operand, UnOp, lower};
use crate::value::{ArrayRef, MAX_ARRAY_LEN, MAX_STRING_LEN, ObjRef, PStr, PType, Value};
use crate::vm::{Dest, Flow, Frame, Stack, Target, Vm};

/// A property found on an instance: chain depth of the declaring class,
/// auto variable slot, getter, setter.
type FoundProp = (usize, Option<u16>, Option<usize>, Option<usize>);

impl Vm {
    pub(crate) fn read(&self, f: &Frame, op: &Operand) -> Value {
        match op {
            Operand::Local(i) => f.slots.get(*i as usize).cloned().unwrap_or_default(),
            Operand::Var(i) => f
                .inst
                .and_then(|n| self.instances[n].blocks.get(f.block))
                .and_then(|b| b.get(*i as usize))
                .cloned()
                .unwrap_or_default(),
            Operand::Inherited { up, slot } => f
                .inst
                .and_then(|n| {
                    let block = f.block.checked_add(usize::from(*up))?;
                    self.instances[n].blocks.get(block)
                })
                .and_then(|b| b.get(usize::from(*slot)))
                .cloned()
                .unwrap_or_default(),
            Operand::State => f
                .inst
                .map(|n| Value::String(self.instances[n].state.clone()))
                .unwrap_or_else(|| Value::from("")),
            Operand::SelfRef => f.this.clone().map(Value::Object).unwrap_or_default(),
            Operand::Const(v) => v.clone(),
            Operand::Unknown => Value::None,
        }
    }

    pub(crate) fn write(&mut self, f: &mut Frame, op: &Operand, v: Value) {
        match op {
            Operand::Local(i) => {
                if let Some(s) = f.slots.get_mut(*i as usize) {
                    *s = v;
                }
            }
            Operand::Var(i) => {
                if let Some(s) = f
                    .inst
                    .and_then(|n| self.instances[n].blocks.get_mut(f.block))
                    .and_then(|b| b.get_mut(*i as usize))
                {
                    *s = v;
                }
            }
            Operand::Inherited { up, slot } => {
                if let Some(s) = f
                    .inst
                    .and_then(|n| {
                        let block = f.block.checked_add(usize::from(*up))?;
                        self.instances[n].blocks.get_mut(block)
                    })
                    .and_then(|b| b.get_mut(usize::from(*slot)))
                {
                    *s = v;
                }
            }
            Operand::State => {
                if let Some(n) = f.inst {
                    let s = self.strings.get(&v.to_pstring());
                    self.instances[n].state = s;
                }
            }
            Operand::SelfRef | Operand::Const(_) | Operand::Unknown => {}
        }
    }

    fn set(&mut self, st: &mut Stack, op: &Operand, v: Value) {
        if let Some(f) = st.frames.last_mut() {
            self.write(f, op, v);
        }
    }

    fn get(&self, st: &Stack, op: &Operand) -> Value {
        st.frames
            .last()
            .map(|f| self.read(f, op))
            .unwrap_or_default()
    }

    fn do_return(&mut self, st: &mut Stack, v: Value) -> Flow {
        if let Some(f) = st.frames.pop() {
            self.write_dest(st, f.dest, v);
        }
        if st.frames.is_empty() {
            Flow::Stop
        } else {
            Flow::Continue
        }
    }

    /// Execute one instruction of the top frame.
    pub(crate) fn step(&mut self, st: &mut Stack) -> Flow {
        let Some(f) = st.frames.last_mut() else {
            return Flow::Stop;
        };
        let func = f.func.clone();
        let ip = f.ip;
        let Some(ins) = func.code.get(ip) else {
            return self.do_return(st, Value::None);
        };
        f.ip += 1;
        match ins {
            Ins::Nop => {}
            Ins::Bin(op, d, a, b) => {
                let (a, b) = (self.get(st, a), self.get(st, b));
                let v = self.binary(st, *op, a, b);
                self.set(st, d, v);
            }
            Ins::Un(op, d, a) => {
                let a = self.get(st, a);
                let v = match op {
                    UnOp::Not => Value::Bool(!a.truthy()),
                    UnOp::INeg => Value::Int(a.to_int().wrapping_neg()),
                    UnOp::FNeg => Value::Float(-a.to_float()),
                    UnOp::Assign => a,
                };
                self.set(st, d, v);
            }
            Ins::Cast(d, a, ty) => {
                let a = self.get(st, a);
                let v = self.cast(a, ty);
                self.set(st, d, v);
            }
            Ins::Jmp(off) => return self.jump(st, ip, *off),
            Ins::JmpIf(when, c, off) => {
                if self.get(st, c).truthy() == *when {
                    return self.jump(st, ip, *off);
                }
            }
            Ins::Return(v) => {
                let v = self.get(st, v);
                return self.do_return(st, v);
            }
            Ins::CallMethod {
                name,
                obj,
                dest,
                args,
            } => {
                let args = args.iter().map(|a| self.get(st, a)).collect();
                return self.call_method_op(st, name, obj, dest, args);
            }
            Ins::CallParent { name, dest, args } => {
                let args: Vec<Value> = args.iter().map(|a| self.get(st, a)).collect();
                let Some(f) = st.frames.last() else {
                    return Flow::Stop;
                };
                let state = f
                    .inst
                    .map(|i| self.instances[i].state.clone())
                    .unwrap_or_else(|| PStr::from(""));
                let target = self.classes[func.class]
                    .parent
                    .and_then(|p| self.lookup(p, &state, name))
                    .map(|fid| Target {
                        func: fid,
                        inst: f.inst,
                        this: f.this.clone(),
                    });
                return match target {
                    Some(t) => self.invoke(st, t, args, Dest::Operand(dest.clone())),
                    None => {
                        let msg = format!(
                            "Parent function {name} not found for {}. Aborting call and returning None",
                            self.classes[func.class].name
                        );
                        self.call_failed(st, msg, dest)
                    }
                };
            }
            Ins::CallStatic {
                class,
                name,
                dest,
                args,
            } => {
                let args = args.iter().map(|a| self.get(st, a)).collect();
                let target = self
                    .class_id(class)
                    .ok()
                    .and_then(|c| self.lookup(c, "", name));
                return match target {
                    Some(fid) => self.invoke(
                        st,
                        Target {
                            func: fid,
                            inst: None,
                            this: None,
                        },
                        args,
                        Dest::Operand(dest.clone()),
                    ),
                    None => {
                        let msg = format!(
                            "Static function {name} not found on {class}. Aborting call and returning None"
                        );
                        self.call_failed(st, msg, dest)
                    }
                };
            }
            Ins::PropGet { name, obj, dest } => return self.prop_get(st, name, obj, dest),
            Ins::PropSet { name, obj, value } => {
                let v = self.get(st, value);
                return self.prop_set(st, name, obj, v);
            }
            Ins::ArrayCreate(d, n, elem) => {
                let n = self.get(st, n).to_int();
                let v = if n < 1 || n as usize > MAX_ARRAY_LEN {
                    self.error(
                        Some(st),
                        format!(
                            "Cannot create an array of size {n}, the size must be between 1 and {MAX_ARRAY_LEN}"
                        ),
                    );
                    Value::None
                } else {
                    Value::Array(ArrayRef::new(vec![elem.default_value(); n as usize]))
                };
                self.set(st, d, v);
            }
            Ins::ArrayLength(d, a) => {
                let n = match self.get(st, a) {
                    Value::Array(a) => a.len() as i32,
                    _ => 0,
                };
                self.set(st, d, Value::Int(n));
            }
            Ins::ArrayGet(d, a, i) => {
                let (a, i) = (self.get(st, a), self.get(st, i).to_int());
                let v = match self.array_slot(st, &a, i) {
                    Some((arr, i)) => arr.elements().get(i).cloned().unwrap_or_default(),
                    None => Value::None,
                };
                self.set(st, d, v);
            }
            Ins::ArraySet(a, i, v, elem) => {
                let (a, i, v) = (self.get(st, a), self.get(st, i).to_int(), self.get(st, v));
                if matches!(v, Value::Array(_)) {
                    self.error(
                        Some(st),
                        "Cannot store an array in an array, the element is left unchanged"
                            .to_owned(),
                    );
                    return Flow::Continue;
                }
                let v = match elem {
                    PType::Int | PType::Float | PType::Bool | PType::String => self.cast(v, elem),
                    _ => v,
                };
                if let Some((arr, i)) = self.array_slot(st, &a, i)
                    && let Some(slot) = arr.elements().get_mut(i)
                {
                    *slot = v;
                }
            }
            Ins::ArrayFind {
                arr,
                dest,
                value,
                start,
                reverse,
            } => {
                let (a, v, s) = (
                    self.get(st, arr),
                    self.get(st, value),
                    self.get(st, start).to_int(),
                );
                let found = match a {
                    Value::Array(a) => find(&a.elements(), &v, s, *reverse),
                    _ => -1,
                };
                self.set(st, dest, Value::Int(found));
            }
        }
        Flow::Continue
    }

    fn jump(&mut self, st: &mut Stack, ip: usize, off: i32) -> Flow {
        let target = ip as i64 + i64::from(off);
        let Some(f) = st.frames.last_mut() else {
            return Flow::Stop;
        };
        if target < 0 || target as usize > f.func.code.len() {
            return self.do_return(st, Value::None);
        }
        f.ip = target as usize;
        Flow::Continue
    }

    fn binary(&mut self, st: &Stack, op: BinOp, a: Value, b: Value) -> Value {
        use std::cmp::Ordering::{Equal, Greater, Less};
        let cmp = |ok: &[std::cmp::Ordering]| {
            Value::Bool(a.papyrus_cmp(&b).is_some_and(|o| ok.contains(&o)))
        };
        match op {
            BinOp::IAdd => Value::Int(a.to_int().wrapping_add(b.to_int())),
            BinOp::ISub => Value::Int(a.to_int().wrapping_sub(b.to_int())),
            BinOp::IMul => Value::Int(a.to_int().wrapping_mul(b.to_int())),
            BinOp::IDiv | BinOp::IMod => {
                let (x, y) = (a.to_int(), b.to_int());
                if y == 0 {
                    self.error(Some(st), "Cannot divide by zero".to_owned());
                    return Value::Int(0);
                }
                Value::Int(match op {
                    BinOp::IDiv => x.wrapping_div(y),
                    _ => x.wrapping_rem(y),
                })
            }
            BinOp::FAdd => Value::Float(a.to_float() + b.to_float()),
            BinOp::FSub => Value::Float(a.to_float() - b.to_float()),
            BinOp::FMul => Value::Float(a.to_float() * b.to_float()),
            BinOp::FDiv => {
                let y = b.to_float();
                if y == 0.0 {
                    self.error(Some(st), "Cannot divide by zero".to_owned());
                    return Value::Float(0.0);
                }
                Value::Float(a.to_float() / y)
            }
            BinOp::CmpEq => Value::Bool(a.papyrus_eq(&b)),
            BinOp::CmpLt => cmp(&[Less]),
            BinOp::CmpLe => cmp(&[Less, Equal]),
            BinOp::CmpGt => cmp(&[Greater]),
            BinOp::CmpGe => cmp(&[Greater, Equal]),
            BinOp::StrCat => {
                let mut s = a.to_pstring() + &b.to_pstring();
                if s.len() > MAX_STRING_LEN {
                    let mut end = MAX_STRING_LEN;
                    while !s.is_char_boundary(end) {
                        end -= 1;
                    }
                    s.truncate(end);
                    self.warn(
                        st,
                        format!("String too long, truncated to {MAX_STRING_LEN} bytes"),
                    );
                }
                Value::String(PStr::from(s))
            }
        }
    }

    pub(crate) fn cast(&mut self, v: Value, ty: &PType) -> Value {
        match ty {
            PType::Int => Value::Int(v.to_int()),
            PType::Float => Value::Float(v.to_float()),
            PType::Bool => Value::Bool(v.truthy()),
            PType::String => match v {
                Value::String(s) => Value::String(s),
                v => Value::String(PStr::from(v.to_pstring())),
            },
            PType::Object(class) => match v {
                Value::Object(o) if self.object_is_a(&o, class) => {
                    let class = self
                        .class_id(class)
                        .map(|c| self.classes[c].name.clone())
                        .unwrap_or_else(|_| class.clone());
                    Value::Object(crate::value::ObjRef {
                        handle: o.handle,
                        class,
                    })
                }
                _ => Value::None,
            },
            PType::Array(_) => match v {
                Value::Array(a) => Value::Array(a),
                _ => Value::None,
            },
            PType::None => v,
        }
    }

    fn array_slot(&mut self, st: &Stack, a: &Value, i: i32) -> Option<(ArrayRef, usize)> {
        let Value::Array(arr) = a else {
            self.error(
                Some(st),
                "Cannot access an element of a None array".to_owned(),
            );
            return None;
        };
        let len = arr.len();
        if i < 0 || i as usize >= len {
            self.error(
                Some(st),
                format!("Array index {i} is out of range (0-{})", len as i64 - 1),
            );
            return None;
        }
        Some((arr.clone(), i as usize))
    }

    fn call_failed(&mut self, st: &mut Stack, msg: String, dest: &Operand) -> Flow {
        self.error(Some(st), msg);
        self.set(st, dest, Value::None);
        Flow::Continue
    }

    fn call_method_op(
        &mut self,
        st: &mut Stack,
        name: &PStr,
        obj: &Operand,
        dest: &Operand,
        args: Vec<Value>,
    ) -> Flow {
        let Some(f) = st.frames.last() else {
            return Flow::Stop;
        };
        let target = if let (Operand::SelfRef, Some(i)) = (obj, f.inst) {
            let inst = &self.instances[i];
            self.lookup(inst.class, &inst.state, name)
                .map(|fid| Target {
                    func: fid,
                    inst: Some(i),
                    this: f.this.clone(),
                })
        } else {
            match self.read(f, obj) {
                Value::Object(o) => match self.resolve_method(&o, name) {
                    Some(t) => Some(t),
                    None => {
                        let msg = format!(
                            "Method {name} not found on {}. Aborting call and returning None",
                            o.class
                        );
                        return self.call_failed(st, msg, dest);
                    }
                },
                _ => {
                    let msg =
                        format!("Cannot call {name}() on a None object, aborting function call");
                    return self.call_failed(st, msg, dest);
                }
            }
        };
        match target {
            Some(t) => self.invoke(st, t, args, Dest::Operand(dest.clone())),
            None => {
                let msg =
                    format!("Method {name} not found on self. Aborting call and returning None");
                self.call_failed(st, msg, dest)
            }
        }
    }

    /// Instance an operand of a property access refers to.
    fn prop_target(&mut self, st: &Stack, obj: &Operand) -> Option<usize> {
        let f = st.frames.last()?;
        if let (Operand::SelfRef, Some(i)) = (obj, f.inst) {
            return Some(i);
        }
        match self.read(f, obj) {
            Value::Object(o) => self.instance_for(&o),
            _ => None,
        }
    }

    /// Property definition by walking the instance's class chain; returns
    /// the chain index of the declaring class too.
    pub(crate) fn find_prop(&self, inst: usize, name: &str) -> Option<FoundProp> {
        self.find_in_chain(&self.instances[inst].chain, name)
    }

    fn find_in_chain(&self, chain: &[ClassId], name: &str) -> Option<FoundProp> {
        let key = lower(name);
        chain.iter().enumerate().find_map(|(depth, &c)| {
            self.classes[c]
                .props
                .get(&key)
                .map(|p| (depth, p.auto_var, p.getter, p.setter))
        })
    }

    /// The full property `name` of an object no attached script stands
    /// for, from its engine type (`GlobalVariable.Value`): the object, and
    /// the getter and setter to run on it. An auto property needs a
    /// script's variables, so it is not one of these.
    fn native_prop(
        &mut self,
        st: &Stack,
        obj: &Operand,
        name: &str,
    ) -> Option<(ObjRef, Option<usize>, Option<usize>)> {
        let Value::Object(o) = self.read(st.frames.last()?, obj) else {
            return None;
        };
        let class = self.class_id(&o.class).ok()?;
        let chain = self.chain(class);
        match self.find_in_chain(&chain, name)? {
            (_, None, get, set) => Some((o, get, set)),
            _ => None,
        }
    }

    fn call_property(
        &mut self,
        st: &mut Stack,
        func: usize,
        this: ObjRef,
        args: Vec<Value>,
        dest: Dest,
    ) -> Flow {
        let target = Target {
            func,
            inst: None,
            this: Some(this),
        };
        self.invoke(st, target, args, dest)
    }

    fn prop_get(&mut self, st: &mut Stack, name: &PStr, obj: &Operand, dest: &Operand) -> Flow {
        let Some(inst) = self.prop_target(st, obj) else {
            if let Some((this, Some(get), _)) = self.native_prop(st, obj, name) {
                return self.call_property(st, get, this, vec![], Dest::Operand(dest.clone()));
            }
            let msg =
                format!("Cannot access property {name} on a None object, aborting property get");
            return self.call_failed(st, msg, dest);
        };
        match self.find_prop(inst, name) {
            Some((depth, Some(slot), _, _)) => {
                let v = self.instances[inst]
                    .blocks
                    .get(depth)
                    .and_then(|b| b.get(slot as usize))
                    .cloned()
                    .unwrap_or_default();
                self.set(st, dest, v);
                Flow::Continue
            }
            Some((_, None, Some(getter), _)) => {
                let this = self.this_of(inst);
                self.invoke(
                    st,
                    Target {
                        func: getter,
                        inst: Some(inst),
                        this: Some(this),
                    },
                    vec![],
                    Dest::Operand(dest.clone()),
                )
            }
            _ => {
                let msg = format!(
                    "Property {name} not found or not readable on {}. Aborting call and returning None",
                    self.classes[self.instances[inst].class].name
                );
                self.call_failed(st, msg, dest)
            }
        }
    }

    fn prop_set(&mut self, st: &mut Stack, name: &PStr, obj: &Operand, v: Value) -> Flow {
        let Some(inst) = self.prop_target(st, obj) else {
            if let Some((this, _, Some(set))) = self.native_prop(st, obj, name) {
                return self.call_property(st, set, this, vec![v], Dest::Discard);
            }
            let msg =
                format!("Cannot access property {name} on a None object, aborting property set");
            self.error(Some(st), msg);
            return Flow::Continue;
        };
        match self.find_prop(inst, name) {
            Some((depth, Some(slot), _, _)) => {
                if let Some(s) = self.instances[inst]
                    .blocks
                    .get_mut(depth)
                    .and_then(|b| b.get_mut(slot as usize))
                {
                    *s = v;
                }
                Flow::Continue
            }
            Some((_, None, _, Some(setter))) => {
                let this = self.this_of(inst);
                self.invoke(
                    st,
                    Target {
                        func: setter,
                        inst: Some(inst),
                        this: Some(this),
                    },
                    vec![v],
                    Dest::Discard,
                )
            }
            _ => {
                let msg = format!(
                    "Property {name} not found or read-only on {}. Aborting call",
                    self.classes[self.instances[inst].class].name
                );
                self.error(Some(st), msg);
                Flow::Continue
            }
        }
    }

    pub(crate) fn this_of(&self, inst: usize) -> crate::value::ObjRef {
        let i = &self.instances[inst];
        crate::value::ObjRef {
            handle: i.handle,
            class: self.classes[i.class].name.clone(),
        }
    }
}

/// `Find`/`RFind`: first (last) index at or after (before) `start` whose
/// element equals `v` under `==`; -1 when absent. `Find` clamps a negative
/// start to 0; `RFind` treats a negative or past-the-end start as the last
/// element.
fn find(el: &[Value], v: &Value, start: i32, reverse: bool) -> i32 {
    if el.is_empty() {
        return -1;
    }
    if reverse {
        let s = if start < 0 || start as usize >= el.len() {
            el.len() - 1
        } else {
            start as usize
        };
        (0..=s)
            .rev()
            .find(|&i| el[i].papyrus_eq(v))
            .map_or(-1, |i| i as i32)
    } else {
        let s = start.max(0) as usize;
        (s..el.len())
            .find(|&i| el[i].papyrus_eq(v))
            .map_or(-1, |i| i as i32)
    }
}
