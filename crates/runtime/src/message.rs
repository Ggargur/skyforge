//! `Message.Show`: a `MESG` record shown to the player.
//!
//! A message box (`DNAM` bit 1) is a question: the calling stack sleeps
//! until the host answers it ([`Runtime::take_questions`],
//! [`Runtime::answer_message`]). Any other message is a notification
//! ([`Message::Shown`]) and `Show` returns -1 at once.
//!
//! The number returned is the button's place among all the record's
//! buttons, shown or not: `PortalGemSocket01SCRIPT` of the game's data
//! removes the blue gem for 0, the green for 1 and so on, while its
//! message (`PortalGemPlaceMessage`) shows only the gems the player has.
//! The same data has the buttons' conditions count the player's items on
//! the "Subject" (`dunMiddenNamesMenuMSG`), so the subject is the player.
//!
//! # Sources
//!
//! `Source/Scripts/Message.psc` in the game data's `Scripts.zip` (the
//! Creation Kit's script sources): a message box waits until it is closed
//! and returns the button hit; any other message, or one that went wrong,
//! returns -1. The CK wiki's "Show - Message" page, read as a web search's
//! excerpt (the page refuses automated readers): a box without buttons has
//! an `Ok` that returns 0. The scripts and records named above.
//! TODO(unverified): what a box whose buttons are all hidden returns (each
//! of the game's has one without conditions), whether the original shows
//! the title (`FULL`, not shown here), and whether a button's text takes
//! arguments or tags (not here; none of the game's has any).

use std::sync::atomic::{AtomicU64, Ordering};

use sky_conditions::Cond;
use sky_esp::{Signature, Subrecords};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeResult, StackId, StackStatus, Value, Vm};
use sky_records::FormRef;

use crate::Runtime;
use crate::natives::{Shared, float, lock, this_form};
use crate::state::{Message, State};

/// Tickets are never used twice in a process: the answer to a box of a
/// game left behind matches no question of the one that replaced it.
static NEXT_TICKET: AtomicU64 = AtomicU64::new(1);

pub(crate) fn ticket() -> u64 {
    NEXT_TICKET.fetch_add(1, Ordering::Relaxed)
}

/// A message box for the host to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub ticket: u64,
    pub message: GlobalFormId,
    /// `Show`'s arguments, for the text's `%f` marks.
    pub args: [f32; 9],
    /// The places, among the record's buttons, of those to show.
    pub buttons: Vec<u32>,
    /// The record's owner quest, for the text's alias tags.
    pub quest: Option<GlobalFormId>,
}

/// A waiting `Show`, as a save keeps it: the box is asked again on a load.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SavedQuestion {
    pub stack: u64,
    /// None: the message is gone, and the script goes on with -1.
    pub message: Option<GlobalFormId>,
    pub args: [f32; 9],
}

/// A `Show` whose stack sleeps.
#[derive(Debug)]
struct Waiting {
    ticket: u64,
    stack: StackId,
    message: Option<GlobalFormId>,
    args: [f32; 9],
    /// Once handed to the host: the buttons shown, and whether the record
    /// has any at all.
    shown: Option<(Vec<u32>, bool)>,
}

/// The questions not yet answered: one per sleeping stack.
#[derive(Debug, Default)]
pub(crate) struct Questions(Vec<Waiting>);

impl Questions {
    fn ask(&mut self, stack: StackId, message: Option<GlobalFormId>, args: [f32; 9]) {
        self.0.push(Waiting {
            ticket: ticket(),
            stack,
            message,
            args,
            shown: None,
        });
    }

    pub(crate) fn save(&self, vm: &Vm) -> Vec<SavedQuestion> {
        let mut out: Vec<_> = self
            .0
            .iter()
            .filter(|w| vm.stack_status(w.stack) == Some(StackStatus::Suspended))
            .map(|w| SavedQuestion {
                stack: w.stack.0,
                message: w.message,
                args: w.args,
            })
            .collect();
        out.sort_unstable_by_key(|q| q.stack);
        out
    }

    pub(crate) fn restore(&mut self, saved: &[SavedQuestion], vm: &Vm) {
        self.0.clear();
        let mut seen = std::collections::HashSet::new();
        for q in saved {
            let stack = StackId(q.stack);
            if vm.stack_status(stack) == Some(StackStatus::Suspended) && seen.insert(q.stack) {
                self.ask(stack, q.message, q.args);
            }
        }
    }
}

/// What `Show` reads of a `MESG` record.
struct Form {
    is_box: bool,
    quest: Option<GlobalFormId>,
    /// The conditions of each button, in order.
    buttons: Vec<Vec<Cond>>,
}

fn form(st: &State, id: GlobalFormId) -> Option<Form> {
    let world = st.world.clone();
    let order = world.load_order();
    world
        .with_record(id, |info, body| {
            if info.signature.0 != *b"MESG" {
                return None;
            }
            let resolve = |f: FormRef| {
                f.resolve(order, info.plugin)
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            };
            let word = |d: &[u8]| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?));
            let mut form = Form {
                is_box: false,
                quest: None,
                buttons: Vec::new(),
            };
            let mut conditions = Vec::new();
            for s in Subrecords::new(body.data()).map_while(Result::ok) {
                match s.signature {
                    Signature(sig) if sig == *b"DNAM" => {
                        form.is_box = word(s.data).is_some_and(|f| f & 1 != 0);
                    }
                    Signature(sig) if sig == *b"QNAM" => {
                        form.quest = word(s.data).and_then(|f| resolve(FormRef(f)));
                    }
                    Signature(sig) if sig == *b"ITXT" => {
                        if !form.buttons.is_empty() {
                            finish(&mut form.buttons, &mut conditions, &resolve);
                        }
                        conditions.clear();
                        form.buttons.push(Vec::new());
                    }
                    Signature(sig) => {
                        let _ =
                            sky_records::condition::condition_field(&mut conditions, &sig, s.data);
                    }
                }
            }
            finish(&mut form.buttons, &mut conditions, &resolve);
            Some(form)
        })?
        .ok()
        .flatten()
}

/// Gives the last button the conditions read after its text.
fn finish(
    buttons: &mut [Vec<Cond>],
    conditions: &mut Vec<sky_records::Condition<'_>>,
    resolve: &impl Fn(FormRef) -> Option<GlobalFormId>,
) {
    if let Some(last) = buttons.last_mut() {
        *last = conditions
            .iter()
            .map(|c| Cond::resolve(c, resolve))
            .collect();
    }
    conditions.clear();
}

impl Runtime {
    /// The message boxes asked for since the last take, in order; each is
    /// shown once and answered with [`Runtime::answer_message`]. A
    /// question whose message is gone is answered -1 here.
    pub fn take_questions(&mut self) -> Vec<Question> {
        let mut out = Vec::new();
        let mut gone = Vec::new();
        {
            let mut st = lock(&self.shared);
            let st = &mut *st;
            if st.questions.0.iter().all(|w| w.shown.is_some()) {
                return out;
            }
            let mut waiting = std::mem::take(&mut st.questions.0);
            waiting.retain_mut(|w| {
                if w.shown.is_some() {
                    return true;
                }
                let found = w.message.and_then(|m| Some((m, form(st, m)?)));
                let Some((message, form)) = found else {
                    gone.push(w.stack);
                    return false;
                };
                let quest = form.quest.unwrap_or(GlobalFormId::NULL);
                let player = Some(st.player);
                let buttons: Vec<u32> = (0u32..)
                    .zip(&form.buttons)
                    .filter(|(_, c)| st.evaluate(quest, c, player, Some(&self.vm)))
                    .map(|(i, _)| i)
                    .collect();
                w.shown = Some((buttons.clone(), !form.buttons.is_empty()));
                out.push(Question {
                    ticket: w.ticket,
                    message,
                    args: w.args,
                    buttons,
                    quest: form.quest,
                });
                true
            });
            st.questions.0 = waiting;
        }
        for stack in gone {
            self.vm.resume(stack, Value::Int(-1));
        }
        out
    }

    /// The player chose the button at `position` among those shown (None,
    /// or past the end: the last one, though some records have their
    /// refusal first). The script's
    /// `Show` returns. False when nothing waits on `ticket`.
    pub fn answer_message(&mut self, ticket: u64, position: Option<usize>) -> bool {
        if self.answer_choice(ticket, position) {
            return true;
        }
        let (stack, value) = {
            let mut st = lock(&self.shared);
            let Some(i) = st
                .questions
                .0
                .iter()
                .position(|w| w.ticket == ticket && w.shown.is_some())
            else {
                return false;
            };
            let w = st.questions.0.remove(i);
            let (shown, any) = w.shown.unwrap_or_default();
            let at = position.unwrap_or(usize::MAX);
            let value = match shown.get(at).or(shown.last()) {
                Some(&b) => i32::try_from(b).unwrap_or(-1),
                // The `Ok` of a box without buttons.
                None if !any => 0,
                None => -1,
            };
            (w.stack, value)
        };
        self.vm.resume(stack, Value::Int(value))
    }
}

/// Binds `Message.Show`.
pub(crate) fn register_latent(vm: &mut Vm, shared: &Shared) {
    let s = std::sync::Arc::clone(shared);
    vm.register_native("Message", "Show", move |c| {
        let mut st = lock(&s);
        let id = match this_form(c) {
            Ok(id) => id,
            Err(e) => return NativeResult::Error(e),
        };
        let Some(form) = form(&st, id) else {
            return NativeResult::Error(format!("{id:?} is not a Message"));
        };
        let args = std::array::from_fn(|i| float(c, i, 0.0));
        if form.is_box {
            st.questions.ask(c.stack, Some(id), args);
            NativeResult::Suspend
        } else {
            st.push_message(Message::Shown {
                message: id,
                args,
                quest: form.quest,
            });
            NativeResult::Return(Value::Int(-1))
        }
    });
}

/// `text` with each `%f` mark (`%.0f`, `%.2f`; `%%` is a percent sign) set
/// to the next of `Show`'s arguments, in order. Anything else stays.
pub fn put_args(text: &str, args: &[f32; 9]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut args = args.iter();
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('%') {
            out.push('%');
            rest = after;
            continue;
        }
        let digits = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let mut n = digits(rest);
        let mut precision = 6;
        if rest[n..].starts_with('.') {
            let d = digits(&rest[n + 1..]);
            precision = rest[n + 1..n + 1 + d].parse().unwrap_or(0).min(6);
            n += 1 + d;
        }
        match rest[n..]
            .strip_prefix('f')
            .and_then(|r| Some((r, args.next()?)))
        {
            Some((after, v)) => {
                out.push_str(&format!("{v:.precision$}"));
                rest = after;
            }
            None => out.push('%'),
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::put_args;

    #[test]
    fn marks_take_the_arguments_in_order() {
        let args = [2.0, 3.25, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert_eq!(put_args("Pay %.0f of %.2f?", &args), "Pay 2 of 3.25?");
        assert_eq!(put_args("100%% sure, 50% %d", &args), "100% sure, 50% %d");
        assert_eq!(put_args("%.99999999999999999999f %", &args), "2 %");
        let nan = [f32::NAN; 9];
        assert_eq!(put_args("%.0f", &nan), "NaN");
        let ten = "%.0f ".repeat(10);
        assert!(put_args(&ten, &args).ends_with("%.0f "));
    }
}
