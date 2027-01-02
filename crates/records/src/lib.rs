//! `sky-records`: typed views over plugin records and localized string tables.
//!
//! Usage: build a [`RecordBody`] from a `sky_esp::Record` (decompressing it
//! if needed), then decode a view that borrows from it. Views never drop
//! data: each keeps every subrecord's raw payload in file order, and
//! [`RecordView::subrecords_raw`] re-emits the original record data.
//! FormIDs are exposed raw as [`FormRef`] with a helper to resolve them
//! through a `LoadOrder`.

pub mod actors;
pub mod armature;
pub mod avif;
pub mod camera;
pub mod condition;
pub mod crafting;
pub mod destructible;
pub mod dialogue;
pub mod error;
pub mod field;
pub mod grass;
pub mod idle;
pub mod imad;
pub mod imagespace;
pub mod items;
pub mod land;
pub mod lists;
pub mod load_screen;
pub mod location;
pub mod magic;
pub mod model;
pub mod navmesh;
pub mod package;
pub mod perk;
pub mod quest;
pub mod ranged;
pub mod scene;
pub mod shout;
pub mod social;
pub mod sound;
pub mod story;
pub mod strings;
pub mod vmad;
pub mod water;
pub mod weather;
pub mod world;

#[cfg(test)]
pub(crate) mod actor_tests;
#[cfg(test)]
mod avif_tests;
#[cfg(test)]
mod condition_tests;
#[cfg(test)]
mod crafting_tests;
#[cfg(test)]
mod dialogue_tests;
#[cfg(test)]
mod grass_tests;
#[cfg(test)]
mod head_tests;
#[cfg(test)]
mod idle_tests;
#[cfg(test)]
mod location_tests;
#[cfg(test)]
mod magic_tests;
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod navmesh_tests;
#[cfg(test)]
mod package_tests;
#[cfg(test)]
mod perk_tests;
#[cfg(test)]
mod quest_tests;
#[cfg(test)]
mod ranged_tests;
#[cfg(test)]
mod scene_tests;
#[cfg(test)]
mod shout_tests;
#[cfg(test)]
mod social_tests;
#[cfg(test)]
mod sound_tests;
#[cfg(test)]
mod story_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod vmad_tests;
#[cfg(test)]
mod water_tests;
#[cfg(test)]
mod weather_tests;

pub use actors::{Clas, Clfm, Hdpt, Npc, Race};
pub use armature::{Arma, Otft};
pub use avif::Avif;
pub use condition::Condition;
pub use crafting::Cobj;
pub use dialogue::{Dial, Dlbr, Info, Vtyp};
pub use error::{DecodeError, ErrorKind, Result, StringsError};
pub use field::{Bounds, Cursor, Effect, FormRef, Keywords, RecordBody, Unknown, emit_subrecords};
pub use grass::Gras;
pub use idle::{Furn, Idle};
pub use imad::Imad;
pub use imagespace::Imgs;
pub use items::{
    Alch, Armo, Book, BookData, BookTeaches, Cont, Glob, Gmst, Ingr, Keym, Kywd, Ligh, Misc,
    RecordView, Slgm, Stat, Txst, Weap,
};
pub use land::{HeightGrid, Land, LandLayer, LayerPoint, Ltex, Wrld};
pub use lists::{Dobj, Flst, Lvli, Lvln, Lvsp};
pub use location::Lctn;
pub use magic::{CombatStyle, Csty, EffectItem, Ench, Mgef, Scrl, Spel};
pub use model::{world_model, world_model_alternates};
pub use navmesh::{Navi, Navm};
pub use package::Pack;
pub use perk::Perk;
pub use quest::Qust;
pub use ranged::{Ammo, Proj};
pub use scene::Scen;
pub use shout::{Addn, Arto, Debr, Dual, Efsh, Expl, Rfct, Shou, Woop};
pub use social::{Fact, Rela};
pub use sound::{
    Aspc, Fstp, Fsts, Ipct, Ipds, Matt, Musc, Must, Regn, Revb, Snct, Sndr, Sopm, Soun,
};
pub use story::{StoryNode, StoryNodeKind};
pub use strings::{LString, StringTable, StringTables, StringsFile, StringsKind};
pub use vmad::{FragmentKind, Vmad};
pub use water::Watr;
pub use weather::{Clmt, Spgd, Wthr};
pub use world::{Achr, Cell, LightingTemplate, LockData, Refr, decode_projectile};

use sky_esp::Subrecord;

macro_rules! typed {
    ($($variant:ident($ty:ident) = $sig:literal),* $(,)?) => {
        /// Any supported record, decoded.
        #[derive(Debug, Clone, PartialEq)]
        pub enum Typed<'a> {
            $($variant($ty<'a>)),*
        }

        impl<'a> Typed<'a> {
            /// Every subrecord in file order with its raw payload.
            pub fn subrecords(&self) -> &[Subrecord<'a>] {
                match self { $(Typed::$variant(v) => v.subrecords()),* }
            }
            /// Re-emits the record data; equals the original byte for byte.
            pub fn subrecords_raw(&self) -> Vec<u8> {
                emit_subrecords(self.subrecords())
            }
        }

        /// Decodes `body` by its signature; `Ok(None)` for unsupported types.
        pub fn decode<'a>(body: &'a RecordBody<'_>, localized: bool) -> Result<Option<Typed<'a>>> {
            Ok(Some(match &body.signature.0 {
                $($sig => Typed::$variant($ty::decode(body, localized)?),)*
                _ => return Ok(None),
            }))
        }
    };
}

typed! {
    Gmst(Gmst) = b"GMST",
    Glob(Glob) = b"GLOB",
    Kywd(Kywd) = b"KYWD",
    Txst(Txst) = b"TXST",
    Weap(Weap) = b"WEAP",
    Armo(Armo) = b"ARMO",
    Alch(Alch) = b"ALCH",
    Book(Book) = b"BOOK",
    Misc(Misc) = b"MISC",
    Ingr(Ingr) = b"INGR",
    Keym(Keym) = b"KEYM",
    Slgm(Slgm) = b"SLGM",
    Cont(Cont) = b"CONT",
    Npc(Npc) = b"NPC_",
    Race(Race) = b"RACE",
    Hdpt(Hdpt) = b"HDPT",
    Clas(Clas) = b"CLAS",
    Clfm(Clfm) = b"CLFM",
    Cell(Cell) = b"CELL",
    LightingTemplate(LightingTemplate) = b"LGTM",
    Refr(Refr) = b"REFR",
    Achr(Achr) = b"ACHR",
    Stat(Stat) = b"STAT",
    Ligh(Ligh) = b"LIGH",
    Wrld(Wrld) = b"WRLD",
    Land(Land) = b"LAND",
    Ltex(Ltex) = b"LTEX",
    Gras(Gras) = b"GRAS",
    Clmt(Clmt) = b"CLMT",
    Wthr(Wthr) = b"WTHR",
    Spgd(Spgd) = b"SPGD",
    Watr(Watr) = b"WATR",
    Qust(Qust) = b"QUST",
    Fact(Fact) = b"FACT",
    Rela(Rela) = b"RELA",
    Flst(Flst) = b"FLST",
    Lvli(Lvli) = b"LVLI",
    Lvln(Lvln) = b"LVLN",
    Lvsp(Lvsp) = b"LVSP",
    Arma(Arma) = b"ARMA",
    Otft(Otft) = b"OTFT",
    Lctn(Lctn) = b"LCTN",
    Navm(Navm) = b"NAVM",
    Navi(Navi) = b"NAVI",
    Pack(Pack) = b"PACK",
    Perk(Perk) = b"PERK",
    Soun(Soun) = b"SOUN",
    Sndr(Sndr) = b"SNDR",
    Snct(Snct) = b"SNCT",
    Sopm(Sopm) = b"SOPM",
    Musc(Musc) = b"MUSC",
    Must(Must) = b"MUST",
    Aspc(Aspc) = b"ASPC",
    Regn(Regn) = b"REGN",
    Fsts(Fsts) = b"FSTS",
    Fstp(Fstp) = b"FSTP",
    Ipds(Ipds) = b"IPDS",
    Ipct(Ipct) = b"IPCT",
    Matt(Matt) = b"MATT",
    Revb(Revb) = b"REVB",
    Dobj(Dobj) = b"DOBJ",
    Dial(Dial) = b"DIAL",
    Info(Info) = b"INFO",
    Dlbr(Dlbr) = b"DLBR",
    Idle(Idle) = b"IDLE",
    Furn(Furn) = b"FURN",
    Vtyp(Vtyp) = b"VTYP",
    Mgef(Mgef) = b"MGEF",
    Spel(Spel) = b"SPEL",
    Ench(Ench) = b"ENCH",
    Scrl(Scrl) = b"SCRL",
    Csty(Csty) = b"CSTY",
    Cobj(Cobj) = b"COBJ",
    Avif(Avif) = b"AVIF",
    Shou(Shou) = b"SHOU",
    Woop(Woop) = b"WOOP",
    Arto(Arto) = b"ARTO",
    Rfct(Rfct) = b"RFCT",
    Efsh(Efsh) = b"EFSH",
    Expl(Expl) = b"EXPL",
    Dual(Dual) = b"DUAL",
    Addn(Addn) = b"ADDN",
    Debr(Debr) = b"DEBR",
    Imgs(Imgs) = b"IMGS",
}
