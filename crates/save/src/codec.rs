//! Byte-level encoding: LEB128 integers, floats, a string table and form
//! ids relative to the save's plugin table.
//!
//! Reading never trusts a length: a count of elements is refused when the
//! bytes left could not hold that many (every element takes at least one
//! byte), and the memory the elements take once decoded is charged to a
//! budget ([`MAX_DECODED`]) before anything is reserved, so a small file
//! cannot ask for gigabytes.
//!
//! A record ([`Writer::record`]) is length-prefixed: a newer build may
//! append fields to it, which an older reader skips.

use std::collections::HashMap;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{Handle, PStr};
use sky_runtime::{CREATED_PLUGIN, Target, alias_handle, form_handle, handle_target};

use crate::error::{Error, Result};

/// Longest string in a save (a Papyrus string is capped at 1 MiB too).
pub const MAX_STRING: usize = 1 << 20;

/// Most memory the decoded elements of a save may take. A vanilla save
/// takes a few megabytes.
pub const MAX_DECODED: usize = 256 << 20;

/// Elements reserved ahead at most; lists grow past it as they decode.
const PREALLOC: usize = 4096;

/// Builds a section's bytes; strings go to a shared table.
pub(crate) struct Writer<'s> {
    pub buf: Vec<u8>,
    strings: &'s mut Strings,
}

/// Strings in first-use order.
#[derive(Default)]
pub(crate) struct Strings {
    index: HashMap<PStr, u32>,
    pub list: Vec<PStr>,
}

impl Strings {
    fn id(&mut self, s: &PStr) -> u32 {
        if let Some(&i) = self.index.get(s) {
            return i;
        }
        let i = self.list.len() as u32;
        self.index.insert(s.clone(), i);
        self.list.push(s.clone());
        i
    }
}

impl<'s> Writer<'s> {
    pub fn new(strings: &'s mut Strings) -> Self {
        Writer {
            buf: Vec::new(),
            strings,
        }
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    pub fn bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }
    pub fn u64(&mut self, mut v: u64) {
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                self.buf.push(b);
                return;
            }
            self.buf.push(b | 0x80);
        }
    }
    pub fn u32(&mut self, v: u32) {
        self.u64(u64::from(v));
    }
    pub fn len(&mut self, n: usize) {
        self.u64(n as u64);
    }
    /// Zig-zag, so small negatives stay small.
    pub fn i64(&mut self, v: i64) {
        self.u64(((v << 1) ^ (v >> 63)) as u64);
    }
    pub fn i32(&mut self, v: i32) {
        self.i64(i64::from(v));
    }
    pub fn f32(&mut self, v: f32) {
        self.buf.extend(v.to_le_bytes());
    }
    pub fn f64(&mut self, v: f64) {
        self.buf.extend(v.to_le_bytes());
    }
    pub fn str(&mut self, s: &str) {
        let p = PStr::from(s);
        self.pstr(&p);
    }
    pub fn pstr(&mut self, s: &PStr) {
        let id = self.strings.id(s);
        self.u32(id);
    }
    pub fn opt<T>(&mut self, v: &Option<T>, f: impl FnOnce(&mut Self, &T)) {
        match v {
            None => self.u8(0),
            Some(x) => {
                self.u8(1);
                f(self, x);
            }
        }
    }
    pub fn list<T>(&mut self, v: &[T], mut f: impl FnMut(&mut Self, &T)) {
        self.len(v.len());
        for x in v {
            f(self, x);
        }
    }
    /// A length-prefixed record: fields appended to it later are skipped
    /// by older readers.
    pub fn record(&mut self, f: impl FnOnce(&mut Writer<'_>)) {
        let mut sub = Writer {
            buf: Vec::new(),
            strings: &mut *self.strings,
        };
        f(&mut sub);
        let buf = sub.buf;
        self.len(buf.len());
        self.buf.extend(buf);
    }
    /// A list of records.
    pub fn records<T>(&mut self, v: &[T], mut f: impl FnMut(&mut Writer<'_>, &T)) {
        self.len(v.len());
        for x in v {
            self.record(|w| f(w, x));
        }
    }
    /// A form id: 0 the null form, 1 a created reference, else the plugin
    /// position in the save's table plus 2; then the local id.
    pub fn form(&mut self, id: GlobalFormId) {
        if id == GlobalFormId::NULL {
            self.u8(0);
            return;
        }
        match id.plugin_index() {
            CREATED_PLUGIN => self.u8(1),
            p => self.u64(u64::from(p) + 2),
        }
        self.u32(id.local_id());
    }
    pub fn opt_form(&mut self, id: Option<GlobalFormId>) {
        self.opt(&id, |w, &f| w.form(f));
    }
    /// A VM handle: 0 a form, 1 an alias table slot, 2 an effect on an
    /// actor (its id).
    pub fn handle(&mut self, h: Handle) {
        match handle_target(h) {
            Target::Form(f) => {
                self.u8(0);
                self.form(f);
            }
            Target::Alias(i) => {
                self.u8(1);
                self.len(i);
            }
            Target::Effect(id) => {
                self.u8(2);
                self.u32(id);
            }
        }
    }
}

/// Where a saved plugin is in the current load order.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Slot {
    pub index: u32,
    /// Highest local id the plugin can have: 0xFFF for a light plugin.
    pub max_local: u32,
}

/// Reads a section. Form ids are mapped through `plugins` (the save's
/// plugin positions to the current ones); a form of a plugin that is gone
/// reads as None and is counted.
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    strings: &'a [PStr],
    plugins: &'a [Option<Slot>],
    pub dropped: usize,
    /// Forms dropped because their local id cannot exist in their plugin
    /// (its light flag changed since the save).
    pub out_of_range: usize,
    /// Bytes of decoded elements still allowed ([`MAX_DECODED`]).
    pub budget: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8], strings: &'a [PStr], plugins: &'a [Option<Slot>]) -> Self {
        Reader {
            data,
            pos: 0,
            strings,
            plugins,
            dropped: 0,
            out_of_range: 0,
            budget: MAX_DECODED,
        }
    }

    /// Charges `n` elements of `T` to the budget and reserves a few.
    fn reserve<T>(&mut self, n: usize) -> Result<Vec<T>> {
        let bytes = n.saturating_mul(std::mem::size_of::<T>().max(1));
        if bytes > self.budget {
            return Err(Error::TooLarge {
                limit: MAX_DECODED as u64,
            });
        }
        self.budget -= bytes;
        Ok(Vec::with_capacity(n.min(PREALLOC)))
    }

    /// A record written by [`Writer::record`]; bytes `f` does not read
    /// (fields of a newer build) are skipped.
    pub fn record<T>(&mut self, f: impl FnOnce(&mut Reader<'a>) -> Result<T>) -> Result<T> {
        let n = self.len()?;
        let data = self.bytes(n)?;
        let mut sub = Reader {
            data,
            pos: 0,
            strings: self.strings,
            plugins: self.plugins,
            dropped: 0,
            out_of_range: 0,
            budget: self.budget,
        };
        let v = f(&mut sub);
        self.dropped += sub.dropped;
        self.out_of_range += sub.out_of_range;
        self.budget = sub.budget;
        v
    }
    /// A list of records.
    pub fn records<T>(
        &mut self,
        mut f: impl FnMut(&mut Reader<'a>) -> Result<T>,
    ) -> Result<Vec<T>> {
        self.list(|r| r.record(&mut f))
    }
    /// A list of records whose entries may vanish.
    pub fn records_some<T>(
        &mut self,
        mut f: impl FnMut(&mut Reader<'a>) -> Result<Option<T>>,
    ) -> Result<Vec<T>> {
        self.list_some(|r| r.record(&mut f))
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }
    pub fn at_end(&self) -> bool {
        self.remaining() == 0
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.remaining() {
            return Err(Error::Truncated);
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    pub fn bool(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            b => Err(Error::Corrupt(format!("bool {b}"))),
        }
    }
    pub fn u64(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.u8()?;
            v |= u64::from(b & 0x7F) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(Error::Corrupt("integer too long".into()))
    }
    pub fn u32(&mut self) -> Result<u32> {
        u32::try_from(self.u64()?).map_err(|_| Error::Corrupt("u32 out of range".into()))
    }
    pub fn u16(&mut self) -> Result<u16> {
        u16::try_from(self.u64()?).map_err(|_| Error::Corrupt("u16 out of range".into()))
    }
    /// An element count: at most one element per byte left.
    pub fn len(&mut self) -> Result<usize> {
        let n = self.u64()?;
        if n > self.remaining() as u64 {
            return Err(Error::Corrupt(format!("count {n} past the end")));
        }
        Ok(n as usize)
    }
    pub fn i64(&mut self) -> Result<i64> {
        let v = self.u64()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }
    pub fn i32(&mut self) -> Result<i32> {
        i32::try_from(self.i64()?).map_err(|_| Error::Corrupt("i32 out of range".into()))
    }
    pub fn f32(&mut self) -> Result<f32> {
        let b = self.bytes(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn f64(&mut self) -> Result<f64> {
        let b = self.bytes(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(f64::from_le_bytes(a))
    }
    pub fn pstr(&mut self) -> Result<PStr> {
        let i = self.u32()? as usize;
        self.strings
            .get(i)
            .cloned()
            .ok_or_else(|| Error::Corrupt(format!("string {i} not in the table")))
    }
    /// A string of the table, copied: its length is charged to the
    /// budget, so a short save cannot copy a long table entry over and over.
    pub fn string(&mut self) -> Result<String> {
        let s = self.pstr()?;
        if s.len() > self.budget {
            return Err(Error::TooLarge {
                limit: MAX_DECODED as u64,
            });
        }
        self.budget -= s.len();
        Ok(s.to_string())
    }
    pub fn opt<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<Option<T>> {
        match self.u8()? {
            0 => Ok(None),
            1 => f(self).map(Some),
            b => Err(Error::Corrupt(format!("option tag {b}"))),
        }
    }
    pub fn list<T>(&mut self, mut f: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let n = self.len()?;
        let mut v = self.reserve(n)?;
        for _ in 0..n {
            v.push(f(self)?);
        }
        Ok(v)
    }
    /// A list whose entries may vanish (a form of a missing plugin).
    pub fn list_some<T>(
        &mut self,
        mut f: impl FnMut(&mut Self) -> Result<Option<T>>,
    ) -> Result<Vec<T>> {
        let n = self.len()?;
        let mut v = self.reserve(n)?;
        for _ in 0..n {
            if let Some(x) = f(self)? {
                v.push(x);
            }
        }
        Ok(v)
    }
    /// A form id mapped to the current load order: `Some(NULL)` for the
    /// null form, None when its plugin is not loaded (counted).
    pub fn form(&mut self) -> Result<Option<GlobalFormId>> {
        let tag = self.u64()?;
        if tag == 0 {
            return Ok(Some(GlobalFormId::NULL));
        }
        let local = self.u32()?;
        if tag == 1 {
            return Ok(Some(GlobalFormId::new(CREATED_PLUGIN, local)));
        }
        let saved = usize::try_from(tag - 2).unwrap_or(usize::MAX);
        let Some(slot) = self.plugins.get(saved) else {
            return Err(Error::Corrupt(format!("plugin {saved} not in the table")));
        };
        match slot {
            Some(p) if local > p.max_local => {
                self.out_of_range += 1;
                Ok(None)
            }
            Some(p) => Ok(Some(GlobalFormId::new(p.index, local))),
            None => {
                self.dropped += 1;
                Ok(None)
            }
        }
    }
    /// An optional form; a form of a missing plugin reads as None.
    pub fn opt_form(&mut self) -> Result<Option<GlobalFormId>> {
        Ok(self.opt(|r| r.form())?.flatten())
    }
    /// A handle mapped like [`Reader::form`].
    pub fn handle(&mut self) -> Result<Option<Handle>> {
        match self.u8()? {
            0 => Ok(self.form()?.map(form_handle)),
            1 => {
                let i = self.u64()?;
                // Alias slots are table indices: far below the tag bit.
                if i >= 1 << 32 {
                    return Err(Error::Corrupt("alias slot out of range".into()));
                }
                Ok(Some(alias_handle(i as usize)))
            }
            2 => Ok(Some(sky_runtime::effect_handle(self.u32()?))),
            b => Err(Error::Corrupt(format!("handle tag {b}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_reader_skips_fields_appended_to_a_record() {
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        // A newer build wrote a third field into each record.
        w.records(&[(1u32, 2u32, 99u32), (3, 4, 98)], |w, &(a, b, c)| {
            w.u32(a);
            w.u32(b);
            w.u32(c);
        });
        w.u32(7);
        let buf = w.buf;
        let mut r = Reader::new(&buf, &[], &[]);
        let old = r.records(|r| Ok((r.u32()?, r.u32()?))).expect("read");
        assert_eq!(old, [(1, 2), (3, 4)]);
        assert_eq!(r.u32().expect("after"), 7);
        // A newer reader sees an older record end and defaults the rest.
        let mut strings = Strings::default();
        let mut w = Writer::new(&mut strings);
        w.record(|w| w.u32(5));
        let buf = w.buf;
        let mut r = Reader::new(&buf, &[], &[]);
        let got = r
            .record(|r| {
                let a = r.u32()?;
                let b = if r.at_end() { 0 } else { r.u32()? };
                Ok((a, b))
            })
            .expect("read");
        assert_eq!(got, (5, 0));
    }

    #[test]
    fn copied_strings_are_charged_to_the_budget() {
        let long: PStr = PStr::from("x".repeat(1000));
        let table = [long];
        let buf = [0u8; 3];
        let mut r = Reader::new(&buf, &table, &[]);
        r.budget = 2500;
        assert_eq!(r.string().expect("first").len(), 1000);
        assert_eq!(r.budget, 1500);
        assert!(r.string().is_ok());
        assert_eq!(
            r.string().unwrap_err(),
            Error::TooLarge {
                limit: MAX_DECODED as u64
            }
        );
        // A shared entry (no copy) is free.
        let mut r = Reader::new(&buf, &table, &[]);
        r.budget = 0;
        assert!(r.pstr().is_ok());
    }

    #[test]
    fn a_record_cannot_reach_past_its_length() {
        let buf = [1u8, 5, 6];
        let mut r = Reader::new(&buf, &[], &[]);
        assert_eq!(
            r.record(|r| Ok((r.u8()?, r.u8()?))).unwrap_err(),
            Error::Truncated
        );
    }
}
