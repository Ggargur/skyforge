//! Which traps touch whom: [`sky_physics`] says what a moving trap's parts
//! meet each frame, this turns that into one start of contact, the hits
//! while it lasts and its end, on the game's time and not the frame's.
//! Scripts are told ([`sky_runtime::Runtime::trap_touch`]); what they order
//! back is the combat's.
//!
//! TODO(unverified): the CK wiki ("OnTrapHit - ObjectReference") says the
//! event is sent "every so often" while the contact lasts, without saying
//! how often; [`EVERY`] and [`APART`] are this game's own.

use std::collections::BTreeMap;

use sky_loadorder::GlobalFormId;
use sky_runtime::traps::Touch;

/// Seconds between the hits of a contact that lasts.
const EVERY: f32 = 0.5;

/// Seconds apart that end a contact: a part that trembles at the edge of a
/// body does not strike again and again.
const APART: f32 = 0.25;

#[derive(Debug, Clone, Copy)]
struct Contact {
    apart: f32,
    since: f32,
}

/// The contacts going on. Not saved: a load begins with none, and a moving
/// trap still against someone strikes again.
#[derive(Debug, Default)]
pub struct TrapContacts {
    on: BTreeMap<(GlobalFormId, GlobalFormId), Contact>,
}

impl TrapContacts {
    /// `dt` seconds passed, and `touching` are the traps and whom each is
    /// against now. Returns what to tell the scripts.
    pub fn step(
        &mut self,
        dt: f32,
        touching: &[(GlobalFormId, GlobalFormId)],
    ) -> Vec<(GlobalFormId, GlobalFormId, Touch)> {
        let mut out = Vec::new();
        if !(dt > 0.0 && dt.is_finite()) {
            return out;
        }
        for (&(trap, who), c) in &mut self.on {
            if touching.contains(&(trap, who)) {
                c.apart = 0.0;
                c.since += dt;
                // Short of a hair: sums of frame times fall just under.
                if c.since >= EVERY - 1e-4 {
                    c.since = 0.0;
                    out.push((trap, who, Touch::Held));
                }
            } else {
                c.apart += dt;
                if c.apart >= APART {
                    out.push((trap, who, Touch::Stop));
                }
            }
        }
        self.on.retain(|_, c| c.apart < APART);
        for &(trap, who) in touching {
            self.on.entry((trap, who)).or_insert_with(|| {
                out.push((trap, who, Touch::Start));
                Contact {
                    apart: 0.0,
                    since: 0.0,
                }
            });
        }
        out
    }

    pub fn clear(&mut self) {
        self.on.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAIR: (GlobalFormId, GlobalFormId) = (GlobalFormId(1), GlobalFormId(2));

    /// A part that stays against someone for 1.1 s, leaves and comes back
    /// within a moment, then goes.
    fn told(fps: u32) -> Vec<Touch> {
        let mut contacts = TrapContacts::default();
        let dt = 1.0 / fps as f32;
        let mut out = Vec::new();
        for frame in 0..fps * 3 {
            let t = frame as f32 * dt;
            let on = t < 1.1 || (1.2..1.3).contains(&t);
            let touching: &[_] = if on { &[PAIR] } else { &[] };
            out.extend(contacts.step(dt, touching).into_iter().map(|e| e.2));
        }
        out
    }

    #[test]
    fn one_start_a_contact_at_any_frame_rate() {
        for fps in [30, 60, 144] {
            use Touch::*;
            assert_eq!(told(fps), [Start, Held, Held, Stop], "{fps}");
        }
    }

    #[test]
    fn no_time_is_no_contact_and_a_load_forgets() {
        let mut contacts = TrapContacts::default();
        for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(contacts.step(dt, &[PAIR]).is_empty());
        }
        assert_eq!(contacts.step(0.1, &[PAIR]).len(), 1);
        contacts.clear();
        assert_eq!(
            contacts.step(0.1, &[PAIR]),
            [(PAIR.0, PAIR.1, Touch::Start)]
        );
    }
}
