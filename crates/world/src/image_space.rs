//! Image spaces (`IMGS`): the colour grading a place or a water type gives
//! the frame.

use sky_esp::Signature;
use sky_loadorder::GlobalFormId;
use sky_records::imagespace::{Cinematic, Tint};
use sky_records::{Imgs, RecordBody, RecordView};

use crate::error::Result;
use crate::index::World;

/// A resolved `IMGS`, reduced to the grade the renderer applies.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageSpace {
    pub id: GlobalFormId,
    pub edid: String,
    /// `CNAM`; the identity grade when the record has none.
    pub cinematic: Cinematic,
    /// `TNAM`; no tint when the record has none.
    pub tint: Tint,
}

impl World<'_> {
    /// Decodes the winning `IMGS` of `id`.
    pub fn image_space(&self, id: GlobalFormId) -> Result<ImageSpace> {
        let missing = || crate::error::Error::RecordNotFound(format!("image space {id:?}"));
        let loc = *self.records.get(&id).ok_or_else(missing)?;
        let rec = self.record_at(loc)?;
        if rec.signature() != Signature(*b"IMGS") {
            return Err(missing());
        }
        let body = RecordBody::new(&rec)?;
        let i = Imgs::decode(&body, false)?;
        Ok(ImageSpace {
            id,
            edid: i.edid.to_string(),
            cinematic: i.cinematic.unwrap_or_default(),
            tint: i.tint.unwrap_or_default(),
        })
    }
}
