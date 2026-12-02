//! Common field decoders: a bounds-checked cursor plus shared field types.

use sky_esp::{Record, Signature, Subrecords, decode_zstring};
use sky_loadorder::{GlobalFormId, LoadOrder};

use crate::error::{DecodeError, ErrorKind, Result};
use crate::strings::LString;

/// Bounds-checked little-endian reader. Never panics.
#[derive(Debug, Clone)]
pub struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Cursor { data, pos: 0 }
    }
    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], ErrorKind> {
        let available = self.remaining();
        if n > available {
            return Err(ErrorKind::Truncated {
                offset: self.pos,
                needed: n,
                available,
            });
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], ErrorKind> {
        let b = self.bytes(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(b);
        Ok(a)
    }
    pub fn u8(&mut self) -> Result<u8, ErrorKind> {
        Ok(self.array::<1>()?[0])
    }
    pub fn i8(&mut self) -> Result<i8, ErrorKind> {
        Ok(self.u8()? as i8)
    }
    pub fn u16(&mut self) -> Result<u16, ErrorKind> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    pub fn i16(&mut self) -> Result<i16, ErrorKind> {
        Ok(i16::from_le_bytes(self.array()?))
    }
    pub fn u32(&mut self) -> Result<u32, ErrorKind> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    pub fn i32(&mut self) -> Result<i32, ErrorKind> {
        Ok(i32::from_le_bytes(self.array()?))
    }
    pub fn f32(&mut self) -> Result<f32, ErrorKind> {
        Ok(f32::from_le_bytes(self.array()?))
    }
    pub fn form(&mut self) -> Result<FormRef, ErrorKind> {
        Ok(FormRef(self.u32()?))
    }
    pub fn f32x3(&mut self) -> Result<[f32; 3], ErrorKind> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    pub fn skip(&mut self, n: usize) -> Result<(), ErrorKind> {
        self.bytes(n).map(|_| ())
    }
}

/// A raw on-disk FormID, relative to the plugin it was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct FormRef(pub u32);

impl FormRef {
    pub fn raw(self) -> u32 {
        self.0
    }
    pub fn is_null(self) -> bool {
        self.0 == 0
    }
    /// Resolves against `order` as seen from plugin `plugin_idx`.
    pub fn resolve(
        self,
        order: &LoadOrder,
        plugin_idx: usize,
    ) -> sky_loadorder::Result<GlobalFormId> {
        order.resolve(plugin_idx, self.0)
    }
}

/// A subrecord this crate does not interpret, kept verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unknown {
    pub signature: Signature,
    pub data: Vec<u8>,
}

/// Object bounds (OBND).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Bounds {
    pub min: [i16; 3],
    pub max: [i16; 3],
}

pub fn decode_bounds(d: &[u8]) -> Result<Bounds, ErrorKind> {
    let mut c = Cursor::new(d);
    let mut b = Bounds::default();
    for v in b.min.iter_mut().chain(b.max.iter_mut()) {
        *v = c.i16()?;
    }
    Ok(b)
}

/// A record string: inline text or a string-table id.
pub fn decode_lstring(d: &[u8], localized: bool) -> Result<LString, ErrorKind> {
    if localized {
        let mut c = Cursor::new(d);
        let id = c.u32()?;
        if c.remaining() != 0 {
            return Err(ErrorKind::Invalid("localized string must be a 4-byte id"));
        }
        Ok(LString::Id(id))
    } else {
        Ok(LString::Inline(decode_zstring(d)))
    }
}

/// An array of FormIDs (e.g. KWDA).
pub fn decode_form_array(d: &[u8]) -> Result<Vec<FormRef>, ErrorKind> {
    let mut c = Cursor::new(d);
    let mut out = Vec::with_capacity(d.len() / 4);
    while c.remaining() >= 4 {
        out.push(c.form()?);
    }
    if c.remaining() != 0 {
        return Err(ErrorKind::NotMultiple {
            unit: 4,
            actual: d.len(),
        });
    }
    Ok(out)
}

/// A magic effect entry (EFID + EFIT).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Effect {
    pub effect: FormRef,
    pub magnitude: f32,
    pub area: u32,
    pub duration: u32,
}

/// Handles EFID/EFIT, returning true when consumed.
pub fn decode_effect(
    effects: &mut Vec<Effect>,
    sig: &[u8; 4],
    d: &[u8],
) -> Result<bool, ErrorKind> {
    match sig {
        b"EFID" => {
            effects.push(Effect {
                effect: Cursor::new(d).form()?,
                ..Effect::default()
            });
        }
        b"EFIT" => {
            let mut c = Cursor::new(d);
            let (magnitude, area, duration) = (c.f32()?, c.u32()?, c.u32()?);
            let e = effects
                .last_mut()
                .ok_or(ErrorKind::Invalid("EFIT without preceding EFID"))?;
            e.magnitude = magnitude;
            e.area = area;
            e.duration = duration;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Iterates a record's subrecords, calling `f(signature, data)`. Subrecords
/// for which `f` returns `Ok(false)` are collected and returned as unknown.
/// Errors are tagged with the record FormID and subrecord signature.
pub(crate) fn walk(
    rec: &Record<'_>,
    expected: &[u8; 4],
    mut f: impl FnMut(&[u8; 4], &[u8]) -> Result<bool, ErrorKind>,
) -> Result<Vec<Unknown>> {
    let err = |subrecord: Option<Signature>, kind: ErrorKind| DecodeError {
        record: rec.signature(),
        form_id: rec.form_id(),
        subrecord,
        kind,
    };
    if rec.signature() != expected {
        return Err(err(
            None,
            ErrorKind::WrongRecord {
                expected: Signature(*expected),
                found: rec.signature(),
            },
        ));
    }
    let data = rec.data().map_err(|e| err(None, e.into()))?;
    let mut unknown = Vec::new();
    for sub in Subrecords::new(&data) {
        let sub = sub.map_err(|e| err(None, e.into()))?;
        let handled = f(&sub.signature.0, sub.data).map_err(|k| err(Some(sub.signature), k))?;
        if !handled {
            unknown.push(Unknown {
                signature: sub.signature,
                data: sub.data.to_vec(),
            });
        }
    }
    Ok(unknown)
}
