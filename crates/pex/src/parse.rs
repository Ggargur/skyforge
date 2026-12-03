use crate::error::{Error, Result};
use crate::model::*;
use crate::opcode::Opcode;

pub const MAGIC: u32 = 0xFA57_C0DE;
pub const GAME_SKYRIM: u16 = 1;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.remaining() {
            return Err(Error::UnexpectedEof {
                offset: self.pos,
                needed: n - self.remaining(),
            });
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn arr<const N: usize>(&mut self) -> Result<[u8; N]> {
        let s = self.take(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(s);
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.arr::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.arr()?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.arr()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.arr()?))
    }
    fn wstring(&mut self) -> Result<Vec<u8>> {
        let n = self.u16()? as usize;
        Ok(self.take(n)?.to_vec())
    }
    /// Vec capacity for `count` items of at least `min` bytes each, bounded by
    /// the remaining input so hostile counts cannot force big allocations.
    fn cap(&self, count: usize, min: usize) -> usize {
        count.min(self.remaining() / min.max(1))
    }

    fn value(&mut self) -> Result<Value> {
        let at = self.pos;
        let tag = self.u8()?;
        Ok(match tag {
            0 => Value::Null,
            1 => Value::Identifier(self.u16()?),
            2 => Value::String(self.u16()?),
            3 => Value::Int(self.u32()? as i32),
            4 => Value::Float(f32::from_bits(self.u32()?)),
            5 => {
                let at = self.pos;
                let b = self.u8()?;
                if b > 1 {
                    return Err(Error::BadBool {
                        offset: at,
                        value: b,
                    });
                }
                Value::Bool(b == 1)
            }
            tag => return Err(Error::BadValueType { offset: at, tag }),
        })
    }

    fn typed_names(&mut self) -> Result<Vec<TypedName>> {
        let n = self.u16()? as usize;
        let mut v = Vec::with_capacity(self.cap(n, 4));
        for _ in 0..n {
            v.push(TypedName {
                name: self.u16()?,
                type_name: self.u16()?,
            });
        }
        Ok(v)
    }

    fn instruction(&mut self) -> Result<Instruction> {
        let at = self.pos;
        let b = self.u8()?;
        let op = Opcode::from_u8(b).ok_or(Error::BadOpcode {
            offset: at,
            opcode: b,
        })?;
        let mut args = Vec::with_capacity(op.fixed_args());
        for _ in 0..op.fixed_args() {
            args.push(self.value()?);
        }
        let mut varargs = Vec::new();
        if op.has_varargs() {
            let at = self.pos;
            let n = match self.value()? {
                Value::Int(n) if n >= 0 => n as usize,
                _ => return Err(Error::BadVarargCount { offset: at }),
            };
            varargs.reserve(self.cap(n, 1));
            for _ in 0..n {
                varargs.push(self.value()?);
            }
        }
        Ok(Instruction { op, args, varargs })
    }

    fn function_body(&mut self) -> Result<Function> {
        let return_type = self.u16()?;
        let doc_string = self.u16()?;
        let user_flags = self.u32()?;
        let flags = self.u8()?;
        let params = self.typed_names()?;
        let locals = self.typed_names()?;
        // Native functions still store an instruction count (always 0 in
        // practice), so it is read unconditionally.
        let n = self.u16()? as usize;
        let mut instructions = Vec::with_capacity(self.cap(n, 1));
        for _ in 0..n {
            instructions.push(self.instruction()?);
        }
        Ok(Function {
            return_type,
            doc_string,
            user_flags,
            flags,
            params,
            locals,
            instructions,
        })
    }

    fn property(&mut self) -> Result<Property> {
        let name = self.u16()?;
        let type_name = self.u16()?;
        let doc_string = self.u16()?;
        let user_flags = self.u32()?;
        let flags = self.u8()?;
        let body = if flags & PROP_AUTOVAR != 0 {
            PropertyBody::AutoVar(self.u16()?)
        } else {
            let getter = if flags & PROP_READ != 0 {
                Some(self.function_body()?)
            } else {
                None
            };
            let setter = if flags & PROP_WRITE != 0 {
                Some(self.function_body()?)
            } else {
                None
            };
            PropertyBody::Functions { getter, setter }
        };
        Ok(Property {
            name,
            type_name,
            doc_string,
            user_flags,
            flags,
            body,
        })
    }

    fn object(&mut self) -> Result<Object> {
        let name = self.u16()?;
        let size_at = self.pos;
        let declared = self.u32()?;
        let parent = self.u16()?;
        let doc_string = self.u16()?;
        let user_flags = self.u32()?;
        let auto_state = self.u16()?;

        let n = self.u16()? as usize;
        let mut variables = Vec::with_capacity(self.cap(n, 9));
        for _ in 0..n {
            variables.push(Variable {
                name: self.u16()?,
                type_name: self.u16()?,
                user_flags: self.u32()?,
                value: self.value()?,
            });
        }
        let n = self.u16()? as usize;
        let mut properties = Vec::with_capacity(self.cap(n, 11));
        for _ in 0..n {
            properties.push(self.property()?);
        }
        let n = self.u16()? as usize;
        let mut states = Vec::with_capacity(self.cap(n, 4));
        for _ in 0..n {
            let name = self.u16()?;
            let m = self.u16()? as usize;
            let mut functions = Vec::with_capacity(self.cap(m, 12));
            for _ in 0..m {
                functions.push(NamedFunction {
                    name: self.u16()?,
                    function: self.function_body()?,
                });
            }
            states.push(State { name, functions });
        }
        let actual = (self.pos - size_at) as u32;
        if actual != declared {
            return Err(Error::ObjectSizeMismatch {
                offset: size_at,
                declared,
                actual,
            });
        }
        Ok(Object {
            name,
            parent,
            doc_string,
            user_flags,
            auto_state,
            variables,
            properties,
            states,
        })
    }
}

impl Pex {
    /// Parse a Skyrim (big-endian, game id 1) compiled script. Never panics.
    pub fn parse(data: &[u8]) -> Result<Pex> {
        let mut r = Reader { data, pos: 0 };
        let magic = r.u32()?;
        if magic != MAGIC {
            return Err(Error::BadMagic {
                offset: 0,
                found: magic,
            });
        }
        let ver_at = r.pos;
        let major = r.u8()?;
        let minor = r.u8()?;
        let game_id = r.u16()?;
        if game_id != GAME_SKYRIM {
            return Err(Error::UnsupportedVersion {
                offset: ver_at,
                major,
                minor,
                game_id,
            });
        }
        let compile_time = r.u64()?;
        let source = r.wstring()?;
        let user = r.wstring()?;
        let machine = r.wstring()?;

        let n = r.u16()? as usize;
        let mut strings = Vec::with_capacity(r.cap(n, 2));
        for _ in 0..n {
            strings.push(r.wstring()?);
        }

        let debug = if r.u8()? != 0 {
            let modification_time = r.u64()?;
            let n = r.u16()? as usize;
            let mut functions = Vec::with_capacity(r.cap(n, 9));
            for _ in 0..n {
                let object = r.u16()?;
                let state = r.u16()?;
                let name = r.u16()?;
                let kind = DebugFunctionKind::from_u8(r.u8()?);
                let m = r.u16()? as usize;
                let mut lines = Vec::with_capacity(r.cap(m, 2));
                for _ in 0..m {
                    lines.push(r.u16()?);
                }
                functions.push(DebugFunction {
                    object,
                    state,
                    name,
                    kind,
                    lines,
                });
            }
            Some(DebugInfo {
                modification_time,
                functions,
            })
        } else {
            None
        };

        let n = r.u16()? as usize;
        let mut user_flags = Vec::with_capacity(r.cap(n, 3));
        for _ in 0..n {
            user_flags.push(UserFlag {
                name: r.u16()?,
                bit: r.u8()?,
            });
        }

        let n = r.u16()? as usize;
        let mut objects = Vec::with_capacity(r.cap(n, 20));
        for _ in 0..n {
            objects.push(r.object()?);
        }
        if r.remaining() != 0 {
            return Err(Error::TrailingData {
                offset: r.pos,
                extra: r.remaining(),
            });
        }
        Ok(Pex {
            major,
            minor,
            game_id,
            compile_time,
            source,
            user,
            machine,
            strings,
            debug,
            user_flags,
            objects,
        })
    }
}
