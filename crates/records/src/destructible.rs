//! Destruction data (`DEST`, `DSTD`, `DMDL`, `DSTF`) of any base record
//! that carries it, with the record's object bounds. Layout: xEdit's
//! `wbDEST` (<https://github.com/TES5Edit/TES5Edit>, branch `dev-4.1.6`,
//! commit 34846d81). The stages' alternate textures (`DMDS`) and debris
//! are not read.

use sky_esp::Subrecords;

use crate::field::{Bounds, FormRef, RecordBody, decode_bounds, text};

/// `DSTD` flags (xEdit).
pub mod stage_flags {
    pub const CAP_DAMAGE: u8 = 1;
    pub const DISABLE: u8 = 2;
    pub const DESTROY: u8 = 4;
    pub const IGNORE_EXTERNAL: u8 = 8;
}

/// The most stages read: the CK wiki, "Destructible Objects", says up to 8.
pub const MAX_STAGES: usize = 32;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stage {
    /// Reached when this share of the health is left, in percent.
    pub percent: u8,
    /// The number scripts are told.
    pub damage_stage: u8,
    /// [`stage_flags`].
    pub flags: u8,
    pub self_damage: i32,
    pub explosion: FormRef,
    /// The model it takes.
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Destructible {
    pub health: i32,
    /// From the most health left to the least.
    pub stages: Vec<Stage>,
    pub bounds: Bounds,
}

/// The destruction data of `body`; `None` without a whole `DEST`. A
/// stage that is cut short is left out.
pub fn destructible(body: &RecordBody<'_>) -> Option<Destructible> {
    let mut out = Destructible::default();
    let mut found = false;
    for sub in Subrecords::new(body.data()) {
        let Ok(sub) = sub else {
            break;
        };
        let d = sub.data;
        match &sub.signature.0 {
            b"OBND" => out.bounds = decode_bounds(d).unwrap_or_default(),
            b"DEST" => {
                out.health = i32::from_le_bytes(d.get(..4)?.try_into().ok()?);
                found = true;
            }
            b"DSTD" if d.len() >= 20 && out.stages.len() < MAX_STAGES => {
                let word = |at: usize| [d[at], d[at + 1], d[at + 2], d[at + 3]];
                out.stages.push(Stage {
                    percent: d[0],
                    damage_stage: d[2],
                    flags: d[3],
                    self_damage: i32::from_le_bytes(word(4)),
                    explosion: FormRef(u32::from_le_bytes(word(8))),
                    model: None,
                });
            }
            b"DMDL" => {
                if let Some(stage) = out.stages.last_mut() {
                    stage.model = Some(text(d).into_owned()).filter(|m| !m.is_empty());
                }
            }
            _ => {}
        }
    }
    out.stages.sort_by_key(|s| std::cmp::Reverse(s.percent));
    found.then_some(out)
}
