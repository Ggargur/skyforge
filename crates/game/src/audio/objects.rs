//! The sounds of things: a door or a container opening and closing, an
//! activator activated (`ACTI` `VNAM`: CK wiki "Activator").
//!
//! `DOOR` `SNAM`/`ANAM` and `CONT` `SNAM`/`QNAM` are the open and close
//! sounds (UESP "Skyrim Mod:Mod File Format/DOOR" and "/CONT"; xEdit
//! `wbDefinitionsTES5`). Many of their models name a sound themselves, by
//! a `SOUN` or `SNDR` editor id, in the text keys of their `Open` and `Close`
//! sequences (`Sound: DRScTreasureOpen`); the port does not run those
//! sequences for the sound, so the names are read here. Which of the two
//! the original plays is in no public source. TODO(unverified): the
//! model's names are played where it has them, else the record's sound,
//! both for a container flagged "Allow Sounds When Animation" (`DATA`
//! 0x01, xEdit; CK wiki "Container"), and at once, whatever the key's time
//! in the sequence (all but a few are at its start).

use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;
use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_nif::{Block, ExtraValue, Nif};
use sky_vfs::Vfs;
use sky_world::World;

/// `CONT` `DATA`: the record's sounds play beside the model's.
const ALLOW_WHEN_ANIMATED: u8 = 0x01;
/// Sounds one sequence of a model is let name.
const MOST_NAMED: usize = 4;

/// What a base object sounds like.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BaseSounds {
    pub open: Vec<GlobalFormId>,
    pub close: Vec<GlobalFormId>,
    pub draw: Vec<GlobalFormId>,
    pub sheathe: Vec<GlobalFormId>,
    pub swing: Vec<GlobalFormId>,
    pub activate: Vec<GlobalFormId>,
}

/// The `SOUN`s and `SNDR`s by lowercase editor id, built at the first
/// name asked.
pub type Names = Option<HashMap<String, GlobalFormId>>;

/// The first subrecord `sig` of `body`.
fn field<'a>(body: &'a [u8], sig: &[u8; 4]) -> Option<&'a [u8]> {
    Subrecords::new(body)
        .filter_map(Result::ok)
        .find(|s| &s.signature.0 == sig)
        .map(|s| s.data)
}

fn text(data: &[u8]) -> String {
    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    String::from_utf8_lossy(&data[..end]).into_owned()
}

/// The sounds of the `DOOR`, `CONT`, `ACTI` or `WEAP` record `base`; none
/// for another.
pub fn read_base_sounds(
    world: &World<'_>,
    vfs: Option<&Vfs>,
    names: &mut Names,
    base: GlobalFormId,
) -> BaseSounds {
    let read = world.with_record(base, |info, body| {
        let body = body.data();
        let form = |sig| {
            let raw = u32::from_le_bytes(*field(body, sig)?.first_chunk::<4>()?);
            let id = world.load_order().resolve(info.plugin, raw).ok()?;
            (raw != 0).then_some(id)
        };
        let (open, close, also) = match &info.signature.0 {
            b"DOOR" => (form(b"SNAM"), form(b"ANAM"), false),
            b"CONT" => {
                let flags = field(body, b"DATA").and_then(|d| d.first().copied());
                let also = flags.unwrap_or(0) & ALLOW_WHEN_ANIMATED != 0;
                (form(b"SNAM"), form(b"QNAM"), also)
            }
            // A weapon's: equip, unequip and attack fail.
            b"WEAP" => {
                let [draw, sheathe, swing] = [b"NAM9", b"NAM8", b"TNAM"].map(form);
                return Some(Err([draw, sheathe, swing, None]));
            }
            b"ACTI" => return Some(Err([None, None, None, form(b"VNAM")])),
            _ => return None,
        };
        Some(Ok((open, close, also, field(body, b"MODL").map(text))))
    });
    let (open, close, also, model) = match read.and_then(Result::ok).flatten() {
        Some(Ok(sounds)) => sounds,
        Some(Err(one_each)) => {
            let [draw, sheathe, swing, activate] = one_each.map(|s| s.into_iter().collect());
            return BaseSounds {
                draw,
                sheathe,
                swing,
                activate,
                ..BaseSounds::default()
            };
        }
        None => return BaseSounds::default(),
    };
    let keys = vfs
        .zip(model)
        .and_then(|(v, m)| v.read(&format!("meshes\\{m}")).ok())
        .and_then(|b| Nif::parse(&b).ok());
    let mut both = |sequence: &str, record: Option<GlobalFormId>| {
        let named = keys.as_ref().map(|n| named_sounds(n, sequence));
        let mut ids: Vec<_> = (named.unwrap_or_default().iter())
            .filter_map(|n| sound_named(world, names, n))
            .collect();
        if ids.is_empty() || also {
            ids.extend(record.filter(|r| !ids.contains(r)));
        }
        ids
    };
    BaseSounds {
        open: both("Open", open),
        close: both("Close", close),
        ..BaseSounds::default()
    }
}

/// The names the text keys of `nif`'s sequence `sequence` give to
/// `Sound:`.
pub fn named_sounds(nif: &Nif, sequence: &str) -> Vec<String> {
    let keys = nif.blocks().iter().filter_map(|b| match b {
        Block::Sequence(s)
            if (s.name.as_deref()).is_some_and(|n| n.eq_ignore_ascii_case(sequence)) =>
        {
            match nif.block(s.text_keys?)? {
                Block::ExtraData(e) => match &e.value {
                    ExtraValue::TextKeys(k) => Some(k),
                    _ => None,
                },
                _ => None,
            }
        }
        _ => None,
    });
    keys.flatten()
        .filter_map(|(_, k)| k.as_deref())
        .flat_map(str::lines)
        .filter_map(sound_key)
        .take(MOST_NAMED)
        .collect()
}

/// The name in a `Sound: Name` key.
fn sound_key(line: &str) -> Option<String> {
    let (head, name) = line.trim().split_once(':')?;
    let name = name.trim();
    (head.eq_ignore_ascii_case("Sound") && !name.is_empty()).then(|| name.to_owned())
}

/// The sound with the editor id `name`: the models name `SNDR`s and, as
/// often as not, the `SOUN` that stands for one.
fn sound_named(world: &World<'_>, names: &mut Names, name: &str) -> Option<GlobalFormId> {
    let all = names.get_or_insert_with(|| all_named(world));
    all.get(&name.to_ascii_lowercase()).copied()
}

/// Every `SOUN` and `SNDR` by its editor id in lower case.
pub fn all_named(world: &World<'_>) -> HashMap<String, GlobalFormId> {
    // An `SNDR` wins over a `SOUN` of the same name.
    let ids = world.ids_with_signature(*b"SOUN").into_iter();
    let ids = ids.chain(world.ids_with_signature(*b"SNDR"));
    ids.filter_map(|id| {
        let name = world.with_record(id, |_, body| field(body.data(), b"EDID").map(text));
        Some((name?.ok()??.to_ascii_lowercase(), id))
    })
    .collect()
}

/// What is asked of a base's sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Open,
    Close,
    Draw,
    Sheathe,
    Swing,
    Activate,
}

impl BaseSounds {
    pub fn of(&self, act: Act) -> &[GlobalFormId] {
        match act {
            Act::Open => &self.open,
            Act::Draw => &self.draw,
            Act::Sheathe => &self.sheathe,
            Act::Swing => &self.swing,
            Act::Activate => &self.activate,
            Act::Close => &self.close,
        }
    }
}

/// The base sounds read, those waited for, and the container open.
#[derive(Debug, Default)]
pub struct Objects {
    /// By base (`None`: being read). Records': kept over loads.
    pub known: HashMap<GlobalFormId, Option<Arc<BaseSounds>>>,
    /// Asked before the base was read: with its place (none: a menu's) and
    /// the seconds waited.
    pub waiting: Vec<(GlobalFormId, Act, Option<Vec3>, f32)>,
    /// The container whose menu is up, its base and its place.
    pub container: Option<(GlobalFormId, GlobalFormId, Vec3)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_key_names_its_descriptor() {
        assert_eq!(sound_key("Sound: DRScOpen\r").as_deref(), Some("DRScOpen"));
        assert_eq!(sound_key("sound:X").as_deref(), Some("X"));
        for other in ["start", "end", "Sound:", "SoundPlay.FXFire", ""] {
            assert_eq!(sound_key(other), None, "{other:?}");
        }
    }
}
