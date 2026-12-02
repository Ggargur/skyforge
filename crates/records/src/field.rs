//! Common field decoders: a bounds-checked cursor plus shared field types.

use std::borrow::Cow;

use sky_esp::{Record, Signature, Subrecord, Subrecords, decode_zstring};
use sky_loadorder::{GlobalFormId, LoadOrder};

use crate::error::{DecodeError, ErrorKind, Result};
use crate::strings::{LString, StringTable};

/// A subrecord kept verbatim (borrowed from the record data).
pub type Unknown<'a> = Subrecord<'a>;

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
    /// Errors if bytes remain: use after reading a fixed-size field.
    pub fn done(&self) -> Result<(), ErrorKind> {
        match self.remaining() {
            0 => Ok(()),
            extra => Err(ErrorKind::TrailingBytes { extra }),
        }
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

/// Runs `f` over `d` and requires that it consumes every byte.
pub fn parse<T>(
    d: &[u8],
    f: impl FnOnce(&mut Cursor<'_>) -> Result<T, ErrorKind>,
) -> Result<T, ErrorKind> {
    let mut c = Cursor::new(d);
    let v = f(&mut c)?;
    c.done()?;
    Ok(v)
}

/// Errors unless `d.len()` is one of `allowed`.
pub fn check_size(d: &[u8], allowed: &'static [usize]) -> Result<(), ErrorKind> {
    if allowed.contains(&d.len()) {
        Ok(())
    } else {
        Err(ErrorKind::BadSize {
            allowed,
            actual: d.len(),
        })
    }
}

/// Object bounds (OBND).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Bounds {
    pub min: [i16; 3],
    pub max: [i16; 3],
}

pub fn decode_bounds(d: &[u8]) -> Result<Bounds, ErrorKind> {
    parse(d, |c| {
        let mut b = Bounds::default();
        for v in b.min.iter_mut().chain(b.max.iter_mut()) {
            *v = c.i16()?;
        }
        Ok(b)
    })
}

/// Text up to the first NUL, Windows-1252. Pure ASCII borrows; anything else
/// is mapped byte-for-byte to Unicode (every byte has a char, so nothing is
/// replaced). Bytes after the NUL are only available from the raw subrecord.
pub fn text(d: &[u8]) -> Cow<'_, str> {
    let end = d.iter().position(|&b| b == 0).unwrap_or(d.len());
    match std::str::from_utf8(&d[..end]) {
        Ok(s) if s.is_ascii() => Cow::Borrowed(s),
        _ => Cow::Owned(decode_zstring(&d[..end])),
    }
}

/// A record string: inline text or an id into string table `table`.
pub fn decode_lstring(
    d: &[u8],
    localized: bool,
    table: StringTable,
) -> Result<LString<'_>, ErrorKind> {
    if localized {
        let id = parse(d, |c| c.u32())?;
        Ok(LString::Id { id, table })
    } else {
        Ok(LString::Inline(text(d)))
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

/// KSIZ/KWDA pair. `count` is the stored KSIZ, which may disagree with the
/// list length in odd files; both are kept.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Keywords {
    pub count: Option<u32>,
    pub forms: Vec<FormRef>,
}

impl Keywords {
    pub fn handle(&mut self, sig: &[u8; 4], d: &[u8]) -> Result<bool, ErrorKind> {
        match sig {
            b"KSIZ" => self.count = Some(parse(d, |c| c.u32())?),
            b"KWDA" => self.forms = decode_form_array(d)?,
            _ => return Ok(false),
        }
        Ok(true)
    }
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
                effect: parse(d, |c| c.form())?,
                ..Effect::default()
            });
        }
        b"EFIT" => {
            let (magnitude, area, duration) = parse(d, |c| Ok((c.f32()?, c.u32()?, c.u32()?)))?;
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

/// A record's header facts plus its (decompressed) subrecord bytes. Views
/// borrow from this, so for uncompressed records nothing is copied.
#[derive(Debug, Clone)]
pub struct RecordBody<'a> {
    pub signature: Signature,
    pub form_id: u32,
    data: Cow<'a, [u8]>,
}

impl<'a> RecordBody<'a> {
    pub fn new(rec: &Record<'a>) -> Result<Self> {
        let data = rec.data().map_err(|e| DecodeError {
            record: rec.signature(),
            form_id: rec.form_id(),
            subrecord: None,
            kind: e.into(),
        })?;
        Ok(RecordBody {
            signature: rec.signature(),
            form_id: rec.form_id(),
            data,
        })
    }
    /// The decompressed record data: what a view's `subrecords_raw` re-emits.
    pub fn data(&self) -> &[u8] {
        &self.data
    }
}

/// Serialises subrecords back to record data, emitting `XXXX` for payloads
/// over 65535 bytes.
pub fn emit_subrecords(subs: &[Subrecord<'_>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(subs.iter().map(|s| s.data.len() + 6).sum());
    for s in subs {
        let len = s.data.len();
        if let Ok(len16) = u16::try_from(len) {
            out.extend_from_slice(&s.signature.0);
            out.extend_from_slice(&len16.to_le_bytes());
        } else {
            out.extend_from_slice(b"XXXX");
            out.extend_from_slice(&4u16.to_le_bytes());
            out.extend_from_slice(&(len as u32).to_le_bytes());
            out.extend_from_slice(&s.signature.0);
            out.extend_from_slice(&0u16.to_le_bytes());
        }
        out.extend_from_slice(s.data);
    }
    out
}

/// Every subrecord in file order, and those the callback did not handle.
pub(crate) type Walked<'a> = (Vec<Subrecord<'a>>, Vec<Subrecord<'a>>);

/// Iterates a record's subrecords, calling `f(signature, data)`. Returns all
/// subrecords in file order plus the ones for which `f` returned `Ok(false)`.
/// Errors are tagged with the record FormID and subrecord signature.
pub(crate) fn walk<'a>(
    body: &'a RecordBody<'_>,
    expected: &[u8; 4],
    mut f: impl FnMut(&[u8; 4], &'a [u8]) -> Result<bool, ErrorKind>,
) -> Result<Walked<'a>> {
    let err = |subrecord: Option<Signature>, kind: ErrorKind| DecodeError {
        record: body.signature,
        form_id: body.form_id,
        subrecord,
        kind,
    };
    if body.signature != expected {
        return Err(err(
            None,
            ErrorKind::WrongRecord {
                expected: Signature(*expected),
                found: body.signature,
            },
        ));
    }
    let mut all = Vec::new();
    let mut unknown = Vec::new();
    for sub in Subrecords::new(body.data()) {
        let sub = sub.map_err(|e| err(None, e.into()))?;
        let handled = f(&sub.signature.0, sub.data).map_err(|k| err(Some(sub.signature), k))?;
        all.push(sub);
        if !handled {
            unknown.push(sub);
        }
    }
    Ok((all, unknown))
}
