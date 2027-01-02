//! `VMAD`: the scripts attached to a record, their property values and, on
//! quests, topic infos, packages and scenes, the fragment section.
//!
//! Layout from UESP ("Mod File Format/VMAD Field") and xEdit's TES5
//! definitions (`wbVMAD`, `wbScriptPropertyObject`, `wbQUSTFragments`,
//! `wbINFOFragments`, `wbPACKFragments`, `wbSCENFragments`):
//!
//! - header: version `i16`, object format `i16`, script count `u16`;
//! - script: name (`u16`-length string), status `u8` (version 4 and up),
//!   property count `u16`, properties;
//! - property: name, type `u8`, status `u8` (version 4 and up), value.
//!   Types: 1 object, 2 string, 3 int, 4 float, 5 bool, 11..=15 arrays of
//!   those (`u32` count first);
//! - object value: format 1 is FormID `u32`, alias `i16`, unused `u16`;
//!   format 2 is unused `u16`, alias `i16`, FormID `u32`. Alias -1 means
//!   the form itself; otherwise the value is that alias of the quest named
//!   by the FormID.
//!
//! Strings are kept as raw bytes ([`WStr`]) so [`Vmad::encode`] gives back
//! the input byte for byte.

use std::borrow::Cow;

use sky_esp::{Signature, Subrecords, decode_zstring};

use crate::error::{DecodeError, ErrorKind, Result};
use crate::field::{Cursor, FormRef, RecordBody};

/// What follows the scripts, decided by the record type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FragmentKind {
    /// Scripts only (references, base objects, ...).
    None,
    Quest,
    Info,
    Package,
    Scene,
    /// A fragment section this crate does not decode (e.g. `PERK`); kept raw.
    Other,
}

impl FragmentKind {
    pub fn for_record(sig: &[u8; 4]) -> FragmentKind {
        match sig {
            b"QUST" => FragmentKind::Quest,
            b"INFO" => FragmentKind::Info,
            b"PACK" => FragmentKind::Package,
            b"SCEN" => FragmentKind::Scene,
            b"PERK" => FragmentKind::Other,
            _ => FragmentKind::None,
        }
    }
}

/// A `u16`-length string, kept raw (Windows-1252 in vanilla files).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WStr<'a>(pub &'a [u8]);

impl<'a> WStr<'a> {
    pub fn as_str(&self) -> Cow<'a, str> {
        match std::str::from_utf8(self.0) {
            Ok(s) if s.is_ascii() => Cow::Borrowed(s),
            _ => Cow::Owned(decode_zstring(self.0)),
        }
    }
}

/// An object property value (or a quest alias owner).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectValue {
    pub form: FormRef,
    /// -1: the form itself; otherwise an alias id of the quest `form`.
    pub alias: i16,
    pub unused: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PropertyValue<'a> {
    Object(ObjectValue),
    String(WStr<'a>),
    Int(i32),
    Float(f32),
    /// The stored byte (non-zero is true).
    Bool(u8),
    ObjectArray(Vec<ObjectValue>),
    StringArray(Vec<WStr<'a>>),
    IntArray(Vec<i32>),
    FloatArray(Vec<f32>),
    BoolArray(Vec<u8>),
}

impl PropertyValue<'_> {
    /// The on-disk type byte.
    pub fn type_code(&self) -> u8 {
        match self {
            PropertyValue::Object(_) => 1,
            PropertyValue::String(_) => 2,
            PropertyValue::Int(_) => 3,
            PropertyValue::Float(_) => 4,
            PropertyValue::Bool(_) => 5,
            PropertyValue::ObjectArray(_) => 11,
            PropertyValue::StringArray(_) => 12,
            PropertyValue::IntArray(_) => 13,
            PropertyValue::FloatArray(_) => 14,
            PropertyValue::BoolArray(_) => 15,
        }
    }
}

/// Property status (version 4 and up): 1 edited, 3 removed.
pub const PROPERTY_REMOVED: u8 = 3;
/// Script status (version 4 and up): 0 local, 1 inherited, 2 removed,
/// 3 inherited and removed.
pub const SCRIPT_REMOVED: u8 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct VmadProperty<'a> {
    pub name: WStr<'a>,
    pub status: Option<u8>,
    pub value: PropertyValue<'a>,
}

impl VmadProperty<'_> {
    pub fn is_removed(&self) -> bool {
        self.status == Some(PROPERTY_REMOVED)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VmadScript<'a> {
    pub name: WStr<'a>,
    pub status: Option<u8>,
    pub properties: Vec<VmadProperty<'a>>,
}

impl VmadScript<'_> {
    pub fn is_removed(&self) -> bool {
        self.status.is_some_and(|s| s & SCRIPT_REMOVED != 0)
    }
}

/// One fragment: which script and function to run.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptFragment<'a> {
    pub unknown: i8,
    pub script: WStr<'a>,
    pub fragment: WStr<'a>,
}

/// A quest stage fragment.
#[derive(Debug, Clone, PartialEq)]
pub struct StageFragment<'a> {
    pub stage: u16,
    pub unknown: i16,
    /// Index of the stage's log entry this fragment belongs to.
    pub log_entry: i32,
    pub unknown2: i8,
    pub script: WStr<'a>,
    pub fragment: WStr<'a>,
}

/// The scripts on one quest alias.
#[derive(Debug, Clone, PartialEq)]
pub struct AliasScripts<'a> {
    /// The quest (FormID) and alias id.
    pub object: ObjectValue,
    pub version: i16,
    pub object_format: i16,
    pub scripts: Vec<VmadScript<'a>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuestFragments<'a> {
    pub version: i8,
    pub file_name: WStr<'a>,
    pub stages: Vec<StageFragment<'a>>,
    pub aliases: Vec<AliasScripts<'a>>,
}

/// `INFO` (bit 0 begin, bit 1 end) and `PACK` (bit 0 begin, bit 1 end,
/// bit 2 change) fragments: one per set flag bit, in bit order.
#[derive(Debug, Clone, PartialEq)]
pub struct FlagFragments<'a> {
    pub version: i8,
    pub flags: u8,
    pub file_name: WStr<'a>,
    pub fragments: Vec<ScriptFragment<'a>>,
}

/// A scene phase fragment: flags `u8`, phase index `u8`, three unknown
/// bytes (zero in vanilla), then a [`ScriptFragment`]. The three bytes were
/// worked out from vanilla `SCEN` records (UESP lists fewer).
#[derive(Debug, Clone, PartialEq)]
pub struct PhaseFragment<'a> {
    /// Bit 0 phase start, bit 1 phase completion.
    pub flags: u8,
    pub index: u8,
    pub unknown: [u8; 3],
    pub fragment: ScriptFragment<'a>,
}

/// `SCEN`: begin/end fragments then phase fragments.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneFragments<'a> {
    pub version: i8,
    pub flags: u8,
    pub file_name: WStr<'a>,
    pub fragments: Vec<ScriptFragment<'a>>,
    pub phases: Vec<PhaseFragment<'a>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fragments<'a> {
    Quest(QuestFragments<'a>),
    Info(FlagFragments<'a>),
    Package(FlagFragments<'a>),
    Scene(SceneFragments<'a>),
    Raw(&'a [u8]),
}

/// A decoded `VMAD` subrecord.
#[derive(Debug, Clone, PartialEq)]
pub struct Vmad<'a> {
    pub version: i16,
    pub object_format: i16,
    pub scripts: Vec<VmadScript<'a>>,
    /// `None` when the record type has no fragment section or it is empty.
    pub fragments: Option<Fragments<'a>>,
}

fn wstr<'a>(c: &mut Cursor<'a>) -> Result<WStr<'a>, ErrorKind> {
    let n = c.u16()?;
    Ok(WStr(c.bytes(usize::from(n))?))
}

fn object(c: &mut Cursor<'_>, format: i16) -> Result<ObjectValue, ErrorKind> {
    Ok(if format == 1 {
        let form = c.form()?;
        let alias = c.i16()?;
        let unused = c.u16()?;
        ObjectValue {
            form,
            alias,
            unused,
        }
    } else {
        let unused = c.u16()?;
        let alias = c.i16()?;
        let form = c.form()?;
        ObjectValue {
            form,
            alias,
            unused,
        }
    })
}

fn array<'a, T>(
    c: &mut Cursor<'a>,
    mut f: impl FnMut(&mut Cursor<'a>) -> Result<T, ErrorKind>,
) -> Result<Vec<T>, ErrorKind> {
    let n = c.u32()? as usize;
    // Each element is at least one byte: cap the reservation by what is left.
    let mut v = Vec::with_capacity(n.min(c.remaining()));
    for _ in 0..n {
        v.push(f(c)?);
    }
    Ok(v)
}

fn value<'a>(c: &mut Cursor<'a>, ty: u8, format: i16) -> Result<PropertyValue<'a>, ErrorKind> {
    Ok(match ty {
        1 => PropertyValue::Object(object(c, format)?),
        2 => PropertyValue::String(wstr(c)?),
        3 => PropertyValue::Int(c.i32()?),
        4 => PropertyValue::Float(c.f32()?),
        5 => PropertyValue::Bool(c.u8()?),
        11 => PropertyValue::ObjectArray(array(c, |c| object(c, format))?),
        12 => PropertyValue::StringArray(array(c, wstr)?),
        13 => PropertyValue::IntArray(array(c, |c| c.i32())?),
        14 => PropertyValue::FloatArray(array(c, |c| c.f32())?),
        15 => PropertyValue::BoolArray(array(c, |c| c.u8())?),
        _ => return Err(ErrorKind::Invalid("unknown VMAD property type")),
    })
}

fn scripts<'a>(
    c: &mut Cursor<'a>,
    version: i16,
    format: i16,
    count: u16,
) -> Result<Vec<VmadScript<'a>>, ErrorKind> {
    let mut out = Vec::with_capacity(usize::from(count).min(c.remaining()));
    for _ in 0..count {
        let name = wstr(c)?;
        let status = if version >= 4 { Some(c.u8()?) } else { None };
        let n = c.u16()?;
        let mut properties = Vec::with_capacity(usize::from(n).min(c.remaining()));
        for _ in 0..n {
            let name = wstr(c)?;
            let ty = c.u8()?;
            let status = if version >= 4 { Some(c.u8()?) } else { None };
            let value = value(c, ty, format)?;
            properties.push(VmadProperty {
                name,
                status,
                value,
            });
        }
        out.push(VmadScript {
            name,
            status,
            properties,
        });
    }
    Ok(out)
}

fn fragment<'a>(c: &mut Cursor<'a>) -> Result<ScriptFragment<'a>, ErrorKind> {
    Ok(ScriptFragment {
        unknown: c.i8()?,
        script: wstr(c)?,
        fragment: wstr(c)?,
    })
}

fn flag_fragments<'a>(c: &mut Cursor<'a>) -> Result<FlagFragments<'a>, ErrorKind> {
    let version = c.i8()?;
    let flags = c.u8()?;
    let file_name = wstr(c)?;
    let fragments = (0..flags.count_ones())
        .map(|_| fragment(c))
        .collect::<Result<_, _>>()?;
    Ok(FlagFragments {
        version,
        flags,
        file_name,
        fragments,
    })
}

fn quest_fragments<'a>(c: &mut Cursor<'a>, format: i16) -> Result<QuestFragments<'a>, ErrorKind> {
    let version = c.i8()?;
    let count = c.u16()?;
    let file_name = wstr(c)?;
    let mut stages = Vec::with_capacity(usize::from(count).min(c.remaining()));
    for _ in 0..count {
        stages.push(StageFragment {
            stage: c.u16()?,
            unknown: c.i16()?,
            log_entry: c.i32()?,
            unknown2: c.i8()?,
            script: wstr(c)?,
            fragment: wstr(c)?,
        });
    }
    let n = c.u16()?;
    let mut aliases = Vec::with_capacity(usize::from(n).min(c.remaining()));
    for _ in 0..n {
        let object = object(c, format)?;
        let version = c.i16()?;
        let object_format = c.i16()?;
        let count = c.u16()?;
        aliases.push(AliasScripts {
            object,
            version,
            object_format,
            scripts: scripts(c, version, object_format, count)?,
        });
    }
    Ok(QuestFragments {
        version,
        file_name,
        stages,
        aliases,
    })
}

fn scene_fragments<'a>(c: &mut Cursor<'a>) -> Result<SceneFragments<'a>, ErrorKind> {
    let FlagFragments {
        version,
        flags,
        file_name,
        fragments,
    } = flag_fragments(c)?;
    let n = c.u16()?;
    let mut phases = Vec::with_capacity(usize::from(n).min(c.remaining()));
    for _ in 0..n {
        phases.push(PhaseFragment {
            flags: c.u8()?,
            index: c.u8()?,
            unknown: [c.u8()?, c.u8()?, c.u8()?],
            fragment: fragment(c)?,
        });
    }
    Ok(SceneFragments {
        version,
        flags,
        file_name,
        fragments,
        phases,
    })
}

impl<'a> Vmad<'a> {
    /// Decodes a `VMAD` payload; `kind` says which fragment section follows.
    pub fn decode(d: &'a [u8], kind: FragmentKind) -> Result<Vmad<'a>, ErrorKind> {
        let mut c = Cursor::new(d);
        let version = c.i16()?;
        let object_format = c.i16()?;
        let count = c.u16()?;
        let scripts = scripts(&mut c, version, object_format, count)?;
        let fragments = if c.remaining() == 0 {
            None
        } else {
            Some(match kind {
                FragmentKind::None => {
                    return Err(ErrorKind::TrailingBytes {
                        extra: c.remaining(),
                    });
                }
                FragmentKind::Quest => Fragments::Quest(quest_fragments(&mut c, object_format)?),
                FragmentKind::Info => Fragments::Info(flag_fragments(&mut c)?),
                FragmentKind::Package => Fragments::Package(flag_fragments(&mut c)?),
                FragmentKind::Scene => Fragments::Scene(scene_fragments(&mut c)?),
                FragmentKind::Other => Fragments::Raw(c.bytes(c.remaining())?),
            })
        };
        c.done()?;
        Ok(Vmad {
            version,
            object_format,
            scripts,
            fragments,
        })
    }

    /// Re-encodes the payload; equals the decoded input byte for byte.
    /// Fails when a hand-built value has a count or length that does not
    /// fit its on-disk field.
    pub fn encode(&self) -> Result<Vec<u8>, ErrorKind> {
        let mut o = Vec::new();
        o.extend(self.version.to_le_bytes());
        o.extend(self.object_format.to_le_bytes());
        put_scripts(&mut o, &self.scripts, self.version, self.object_format)?;
        match &self.fragments {
            None => {}
            Some(Fragments::Quest(q)) => {
                o.push(q.version as u8);
                o.extend(len16(q.stages.len())?);
                put_wstr(&mut o, q.file_name)?;
                for s in &q.stages {
                    o.extend(s.stage.to_le_bytes());
                    o.extend(s.unknown.to_le_bytes());
                    o.extend(s.log_entry.to_le_bytes());
                    o.push(s.unknown2 as u8);
                    put_wstr(&mut o, s.script)?;
                    put_wstr(&mut o, s.fragment)?;
                }
                o.extend(len16(q.aliases.len())?);
                for a in &q.aliases {
                    put_object(&mut o, &a.object, self.object_format);
                    o.extend(a.version.to_le_bytes());
                    o.extend(a.object_format.to_le_bytes());
                    put_scripts(&mut o, &a.scripts, a.version, a.object_format)?;
                }
            }
            Some(Fragments::Info(f) | Fragments::Package(f)) => put_flag_fragments(&mut o, f)?,
            Some(Fragments::Scene(s)) => {
                o.push(s.version as u8);
                o.push(s.flags);
                put_wstr(&mut o, s.file_name)?;
                for f in &s.fragments {
                    put_fragment(&mut o, f)?;
                }
                o.extend(len16(s.phases.len())?);
                for p in &s.phases {
                    o.push(p.flags);
                    o.push(p.index);
                    o.extend(p.unknown);
                    put_fragment(&mut o, &p.fragment)?;
                }
            }
            Some(Fragments::Raw(r)) => o.extend_from_slice(r),
        }
        Ok(o)
    }

    /// The quest fragment section, if any.
    pub fn quest(&self) -> Option<&QuestFragments<'a>> {
        match &self.fragments {
            Some(Fragments::Quest(q)) => Some(q),
            _ => None,
        }
    }
}

/// Script and function of the perk fragment numbered `index` (UESP
/// "Skyrim Mod:Mod File Format/VMAD Field", PERK records; xEdit's
/// `wbVMADFragmentedPERK`). None when there is none, or the section is cut
/// short.
pub fn perk_fragment(vmad: &Vmad<'_>, index: u16) -> Option<(String, String)> {
    let Some(Fragments::Raw(raw)) = &vmad.fragments else {
        return None;
    };
    let mut c = Cursor::new(raw);
    let _version = c.i8().ok()?;
    let _file = wstr(&mut c).ok()?;
    for _ in 0..c.u16().ok()? {
        let at = c.u16().ok()?;
        c.skip(3).ok()?;
        let script = wstr(&mut c).ok()?;
        let function = wstr(&mut c).ok()?;
        if at == index {
            return Some((
                script.as_str().into_owned(),
                function.as_str().into_owned(),
            ));
        }
    }
    None
}

/// The `VMAD` of any record, decoded with the fragment section its
/// signature implies. `Ok(None)` when the record has no scripts.
pub fn vmad_of<'a>(body: &'a RecordBody<'_>) -> Result<Option<Vmad<'a>>> {
    let err = |kind| DecodeError {
        record: body.signature,
        form_id: body.form_id,
        subrecord: Some(Signature(*b"VMAD")),
        kind,
    };
    for s in Subrecords::new(body.data()) {
        let s = s.map_err(|e| err(e.into()))?;
        if s.signature.0 == *b"VMAD" {
            let kind = FragmentKind::for_record(&body.signature.0);
            return Vmad::decode(s.data, kind).map(Some).map_err(err);
        }
    }
    Ok(None)
}

fn len16(n: usize) -> Result<[u8; 2], ErrorKind> {
    u16::try_from(n)
        .map(u16::to_le_bytes)
        .map_err(|_| ErrorKind::Invalid("VMAD count or string length over 65535"))
}

fn len32(n: usize) -> Result<[u8; 4], ErrorKind> {
    u32::try_from(n)
        .map(u32::to_le_bytes)
        .map_err(|_| ErrorKind::Invalid("VMAD array length over u32"))
}

fn put_wstr(o: &mut Vec<u8>, s: WStr<'_>) -> Result<(), ErrorKind> {
    o.extend(len16(s.0.len())?);
    o.extend_from_slice(s.0);
    Ok(())
}

fn put_object(o: &mut Vec<u8>, v: &ObjectValue, format: i16) {
    if format == 1 {
        o.extend(v.form.0.to_le_bytes());
        o.extend(v.alias.to_le_bytes());
        o.extend(v.unused.to_le_bytes());
    } else {
        o.extend(v.unused.to_le_bytes());
        o.extend(v.alias.to_le_bytes());
        o.extend(v.form.0.to_le_bytes());
    }
}

fn put_fragment(o: &mut Vec<u8>, f: &ScriptFragment<'_>) -> Result<(), ErrorKind> {
    o.push(f.unknown as u8);
    put_wstr(o, f.script)?;
    put_wstr(o, f.fragment)
}

fn put_flag_fragments(o: &mut Vec<u8>, f: &FlagFragments<'_>) -> Result<(), ErrorKind> {
    o.push(f.version as u8);
    o.push(f.flags);
    put_wstr(o, f.file_name)?;
    for x in &f.fragments {
        put_fragment(o, x)?;
    }
    Ok(())
}

fn put_scripts(
    o: &mut Vec<u8>,
    scripts: &[VmadScript<'_>],
    version: i16,
    format: i16,
) -> Result<(), ErrorKind> {
    o.extend(len16(scripts.len())?);
    for s in scripts {
        put_wstr(o, s.name)?;
        if let (true, Some(st)) = (version >= 4, s.status) {
            o.push(st);
        }
        o.extend(len16(s.properties.len())?);
        for p in &s.properties {
            put_wstr(o, p.name)?;
            o.push(p.value.type_code());
            if let (true, Some(st)) = (version >= 4, p.status) {
                o.push(st);
            }
            put_value(o, &p.value, format)?;
        }
    }
    Ok(())
}

fn put_value(o: &mut Vec<u8>, v: &PropertyValue<'_>, format: i16) -> Result<(), ErrorKind> {
    match v {
        PropertyValue::Object(x) => put_object(o, x, format),
        PropertyValue::String(s) => put_wstr(o, *s)?,
        PropertyValue::Int(i) => o.extend(i.to_le_bytes()),
        PropertyValue::Float(f) => o.extend(f.to_le_bytes()),
        PropertyValue::Bool(b) => o.push(*b),
        PropertyValue::ObjectArray(a) => {
            o.extend(len32(a.len())?);
            for x in a {
                put_object(o, x, format);
            }
        }
        PropertyValue::StringArray(a) => {
            o.extend(len32(a.len())?);
            for s in a {
                put_wstr(o, *s)?;
            }
        }
        PropertyValue::IntArray(a) => {
            o.extend(len32(a.len())?);
            for i in a {
                o.extend(i.to_le_bytes());
            }
        }
        PropertyValue::FloatArray(a) => {
            o.extend(len32(a.len())?);
            for f in a {
                o.extend(f.to_le_bytes());
            }
        }
        PropertyValue::BoolArray(a) => {
            o.extend(len32(a.len())?);
            o.extend_from_slice(a);
        }
    }
    Ok(())
}
