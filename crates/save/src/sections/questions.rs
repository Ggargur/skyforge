//! The `ASKS` section: the `Message.Show` boxes scripts wait on.

use sky_runtime::SavedQuestion;

use super::common::*;
use crate::SaveGame;
use crate::codec::{Reader, Writer};
use crate::error::Result;

pub(super) fn write(w: &mut Writer<'_>, save: &SaveGame) {
    w.records(&save.runtime.questions, |w, q| {
        w.u64(q.stack);
        w.opt_form(q.message);
        for a in q.args {
            w.f32(a);
        }
    });
}

/// A save without the section has no script waiting on a box. A question
/// whose message is gone is kept, so that its script goes on.
pub(super) fn read(r: &mut Reader<'_>, save: &mut SaveGame) -> Result<()> {
    let mut questions = r.records_some(|r| {
        let stack = r.u64()?;
        let message = r.opt_form()?;
        let mut args = [0.0; 9];
        for a in &mut args {
            *a = r.f32()?;
        }
        Ok(Some(SavedQuestion {
            stack,
            message,
            args,
        }))
    })?;
    questions.sort_by_key(|q| q.stack);
    if questions.windows(2).any(|q| q[0].stack == q[1].stack) {
        return Err(corrupt("a script waiting on two boxes"));
    }
    save.runtime.questions = questions;
    Ok(())
}
