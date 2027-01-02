//! The choices perks add to an activation: the "Activate" entry point
//! with the "Add Activate Choice" function (Creation Kit wiki "Perk Entry
//! Point": <https://ck.uesp.net/wiki/Perk_Entry_Point>; xEdit's `PERK`
//! definition for `EPF2`, the label, and `EPF3`, the flags and the number
//! of the script fragment).
//!
//! Tab 0 runs on the perk's owner, tab 1 on what is activated. An effect
//! with "Run Immediately" runs its fragment (and casts its spell) on the
//! activation, with no menu; with "Replace Default" too, nothing else of
//! the activation happens. Any other effect is a choice beside the
//! default one, or, replacing the default, in its place: a lone choice is
//! taken at once, several are asked in a message box. Fragments get
//! `(akTargetRef, akActor)` (Creation Kit wiki "Perk Fragments"); only
//! the player's activations run them.
//!
//! TODO(unverified): the choices' order (the default first, then by
//! priority), the box's heading, that it has no way out but a choice, and
//! that a replaced activation sends no `OnActivate`.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_records::perk::{entry_point, function};
use sky_records::vmad::perk_fragment;

use crate::activation::DefaultAction;
use crate::handle::form_handle;
use crate::natives::lock;
use crate::perks::{EntryValue, PerkEffectDef};
use crate::runtime::{Activated, Runtime};

/// `EPF3` flags.
const RUN_IMMEDIATELY: u16 = 1;
const REPLACE_DEFAULT: u16 = 2;

/// A perk effect that applies to an activation.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub perk: GlobalFormId,
    /// Which of the record's `EPF2` labels names it.
    pub label: Option<usize>,
    flags: u16,
    fragment: u16,
    spell: Option<GlobalFormId>,
    /// Run at once by a perk that asks `HasBeenEaten`: it eats the body.
    eats: bool,
}

/// A message box of choices for the host to show, answered through
/// [`Runtime::answer_message`].
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceBox {
    pub ticket: u64,
    pub target: GlobalFormId,
    /// In the box's order; `None` is the default activation.
    pub choices: Vec<Option<Choice>>,
}

/// What of the choices waits: nothing of it is saved, as the box is
/// closed by a load.
#[derive(Debug, Default)]
pub(crate) struct Choices {
    asked: Option<ChoiceBox>,
    shown: bool,
    /// The default activation chosen in the box, for the host to carry out.
    default_chosen: Option<GlobalFormId>,
}

impl Runtime {
    /// The perk effects of the player that apply to activating `target`.
    pub fn activate_choices(&self, target: GlobalFormId) -> Vec<Choice> {
        let player = self.player();
        lock(&self.shared).activate_choices(player, target, &self.vm)
    }

    /// The label that takes the place of the default prompt of `target`:
    /// the perk and the number of its `EPF2`.
    pub fn replacing_choice(&self, target: GlobalFormId) -> Option<(GlobalFormId, usize)> {
        let all = self.activate_choices(target);
        let mut menu = all.iter().filter(|c| c.flags & RUN_IMMEDIATELY == 0);
        match (menu.next(), menu.next()) {
            (Some(c), None) if c.flags & REPLACE_DEFAULT != 0 => Some((c.perk, c.label?)),
            _ => None,
        }
    }

    /// Whether a perk of the player keeps `target` from being activated,
    /// prompt and all: "Filter Activation" (Creation Kit wiki "Perk Entry
    /// Point") comes to more than nothing. It is how a beast picks nothing
    /// up and an eaten body is left alone (`PlayerWerewolfFeed`).
    pub fn activation_filtered(&self, target: GlobalFormId) -> bool {
        let mut st = lock(&self.shared);
        let player = st.player;
        let on = [Some(target), None];
        st.perk_value(player, entry_point::FILTER_ACTIVATION, 0.0, on) != 0.0
    }

    /// [`Runtime::activate`] by the player's own hand: with the choices of
    /// their perks.
    pub fn activate_by_player(&mut self, target: GlobalFormId) -> Activated {
        let player = self.player();
        let nothing = Activated {
            handlers: 0,
            action: DefaultAction::None,
        };
        if self.activation_filtered(target) {
            return nothing;
        }
        let (now, mut menu): (Vec<_>, Vec<_>) = self
            .activate_choices(target)
            .into_iter()
            .partition(|c| c.flags & RUN_IMMEDIATELY != 0);
        let mut replaced = false;
        for c in &now {
            replaced |= c.flags & REPLACE_DEFAULT != 0;
            self.run_choice(c, target);
        }
        if replaced {
            return nothing;
        }
        let with_default = !menu.iter().any(|c| c.flags & REPLACE_DEFAULT != 0);
        if menu.is_empty() {
            return self.activate(target, Some(player));
        }
        if !with_default && menu.len() == 1 {
            self.run_choice(&menu.remove(0), target);
            return nothing;
        }
        let mut choices: Vec<Option<Choice>> = menu.into_iter().map(Some).collect();
        if with_default {
            choices.insert(0, None);
        }
        let mut st = lock(&self.shared);
        st.choices.asked = Some(ChoiceBox {
            ticket: crate::message::ticket(),
            target,
            choices,
        });
        st.choices.shown = false;
        nothing
    }

    /// The box to show, once.
    pub fn take_choice_box(&mut self) -> Option<ChoiceBox> {
        let mut st = lock(&self.shared);
        if std::mem::replace(&mut st.choices.shown, true) {
            return None;
        }
        st.choices.asked.clone()
    }

    /// The default activation the player picked in the box.
    pub fn take_chosen_default(&mut self) -> Option<GlobalFormId> {
        lock(&self.shared).choices.default_chosen.take()
    }

    /// The box's answer ([`Runtime::answer_message`]); `position` None, or
    /// past the end, takes none. False when `ticket` is no box of choices.
    pub(crate) fn answer_choice(&mut self, ticket: u64, position: Option<usize>) -> bool {
        let asked = {
            let mut st = lock(&self.shared);
            if st.choices.asked.as_ref().is_none_or(|b| b.ticket != ticket) {
                return false;
            }
            let Some(asked) = st.choices.asked.take() else {
                return false;
            };
            // Gone or put away while the box was up.
            if st.reference(asked.target).is_none_or(|r| r.disabled) {
                return true;
            }
            asked
        };
        match position.and_then(|i| asked.choices.get(i)) {
            Some(Some(c)) => self.run_choice(c, asked.target),
            Some(None) => lock(&self.shared).choices.default_chosen = Some(asked.target),
            None => {}
        }
        true
    }

    /// Casts the choice's spell on `target` and runs its fragment.
    fn run_choice(&mut self, choice: &Choice, target: GlobalFormId) {
        let player = self.player();
        let (world, target_arg, player_arg) = {
            let mut st = lock(&self.shared);
            if choice.eats && st.is_dead(target) == Some(true) {
                st.eat(target);
            }
            if let Some(spell) = choice.spell {
                st.script_cast(spell, player, Some(player), Some(target));
            }
            (
                st.world.clone(),
                st.form_value(target),
                st.form_value(player),
            )
        };
        let read = world.with_record(choice.perk, |_, body| {
            let vmad = sky_records::vmad::vmad_of(body).ok()??;
            perk_fragment(&vmad, choice.fragment)
        });
        let Some(Ok(Some((script, fragment)))) = read else {
            return;
        };
        self.attach_form(choice.perk);
        let obj = ObjRef::new(form_handle(choice.perk), &script);
        let args: Vec<Value> = vec![target_arg, player_arg];
        let id = self.vm.call_method(obj, &fragment, args);
        self.stats.fragments_run += 1;
        self.fragments.push((id, None));
    }
}

impl crate::state::State {
    fn activate_choices(
        &mut self,
        player: GlobalFormId,
        target: GlobalFormId,
        vm: &sky_papyrus::Vm,
    ) -> Vec<Choice> {
        let mut out = Vec::new();
        for (perk, effect) in self.perk_entries(player, entry_point::ACTIVATE) {
            let PerkEffectDef::Entry {
                function: function::ADD_ACTIVATE_CHOICE,
                value:
                    EntryValue::Choice {
                        label,
                        flags,
                        fragment,
                        spell,
                    },
                tabs,
                ..
            } = &perk.effects[effect]
            else {
                continue;
            };
            let on = [Some(target), None];
            if self.perk_tabs_pass(player, entry_point::ACTIVATE, tabs, on, Some(vm)) {
                out.push(Choice {
                    perk: perk.id,
                    label: *label,
                    flags: *flags,
                    fragment: *fragment,
                    spell: *spell,
                    eats: flags & RUN_IMMEDIATELY != 0 && perk.feeds(),
                });
            }
        }
        out
    }
}
