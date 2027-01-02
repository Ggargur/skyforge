//! The message boxes scripts wait on (`Message.Show`,
//! [`sky_runtime::Runtime::take_questions`]): shown in the message box,
//! or declined where there is none, so that no script waits for good.

use std::time::Instant;

use sky_loadorder::GlobalFormId;
use sky_runtime::{ChoiceBox, ObjectNames, Question, put_args};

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
        let (boxed, chosen) = (rt.take_choice_box(), rt.take_chosen_default());
        for q in rt.take_questions() {
            self.ask(q);
        }
        if let Some(b) = boxed {
            self.ask_choice(b);
        }
        // Picked in the box: the next frame carries it on.
        if let Some(target) = chosen
            && let Some(sc) = self.scripts.as_mut()
            && let Some(a) = sc.host.activate_default(target)
        {
            self.play.console_activation = Some((a, Instant::now()));
        }
    }

    /// The box of what the player's perks let them do with a reference.
    fn ask_choice(&mut self, b: ChoiceBox) {
        let (Some(sc), Some(names)) = (self.scripts.as_ref(), self.names.as_ref()) else {
            return;
        };
        // The default prompt: its verb, then the name.
        let prompt = sc.host.default_prompt(b.target, &self.world, names);
        let prompt = prompt.map(|p| p.text).unwrap_or_default();
        let (verb, name) = prompt.split_once('\n').unwrap_or((prompt.as_str(), ""));
        let labels: Vec<String> = b
            .choices
            .iter()
            .map(|c| match c {
                None => verb.to_owned(),
                Some(c) => c
                    .label
                    .and_then(|i| {
                        let mut all = names.all_texts(&self.world, c.perk, *b"EPF2");
                        (i < all.len()).then(|| all.swap_remove(i))
                    })
                    .unwrap_or_default(),
            })
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let asked = self
            .ui
            .as_mut()
            .is_some_and(|ui| ui.ask(b.ticket, name, &labels));
        if !asked {
            eprintln!("activate choices: {labels:?} (no menu: declined)");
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
