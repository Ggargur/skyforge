//! The message boxes scripts wait on (`Message.Show`,
//! [`sky_runtime::Runtime::take_questions`]): shown in the message box,
//! or declined where there is none, so that no script waits for good.

use sky_loadorder::GlobalFormId;
use sky_runtime::{ObjectNames, Question, put_args};

use super::Session;
use crate::audio::AudioOut;

impl<A: AudioOut> Session<A> {
    /// The text of message `id` (`DESC`) with `Show`'s arguments and the
    /// tags of `quest` put in.
    pub(super) fn message_text(
        &mut self,
        id: GlobalFormId,
        args: &[f32; 9],
        quest: Option<GlobalFormId>,
    ) -> String {
        let names = self.names.as_ref();
        let raw = names
            .and_then(|n| n.description(&self.world, id))
            .unwrap_or_default();
        let text = put_args(raw.trim(), args);
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return text;
        };
        let world = rt.world();
        rt.expand_text_in(&text, quest, &mut |base, form| {
            let n = names?;
            Some(ObjectNames {
                full: n.name_of(&world, base, form)?,
                short: n.short_of(&world, base, form),
            })
        })
    }

    /// Shows the boxes scripts asked for since the last step.
    pub(super) fn update_questions(&mut self) {
        // The texts are needed: held until the string tables are read.
        if self.pending_names.is_some() {
            return;
        }
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        for q in rt.take_questions() {
            self.ask(q);
        }
    }

    fn ask(&mut self, q: Question) {
        let text = self.message_text(q.message, &q.args, q.quest);
        let all = self
            .names
            .as_ref()
            .map(|n| n.all_texts(&self.world, q.message, *b"ITXT"))
            .unwrap_or_default();
        let labels: Vec<&str> = q
            .buttons
            .iter()
            .map(|&i| all.get(i as usize).map_or("", String::as_str))
            .collect();
        let asked = self
            .ui
            .as_mut()
            .is_some_and(|ui| ui.ask(q.ticket, &text, &labels));
        if !asked {
            eprintln!("message box: {text} {labels:?} (no menu: declined)");
            if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
                rt.answer_message(q.ticket, None);
            }
        }
    }
}
