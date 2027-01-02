//! The player's casting in its graph. `magicbehavior.hkx` (the game's
//! file, read with this port's own reader) has a machine per hand
//! (`MRh_ReadyCast_Behavior`, `MLh_...`) that waits in its ready state
//! for a start event by the kind of spell
//! (`combat::cast_start_event`; for both hands
//! `DualMagic_...`, which the left hand's machine takes). Then:
//!
//! * fire and forget: the charge loop goes on until `..._SpellReady_Event`
//!   (no clip raises it), and only the ready state takes
//!   `..._SpellRelease_Event`, whose clip raises `..._Equipped_Event` at
//!   its end, back to the ready state;
//! * a stream or a ward: `..._SpellRelease_Event` takes the charge to the
//!   spell's loop, which only `CastStop` or `..._Equipped_Event` leave.
//!
//! Which hand's machine poses the body goes by `CastBlend`, that the graph
//! works out as `bWantCastRight - bWantCastLeft`: at 0 each has its own
//! arm, at -1 the left hand's has both. So a dual cast wants the left hand
//! alone, until its release has played; else the right arm stays idle.
//!
//! A hand is followed by what the fight holds this frame
//! ([`super::PlayerFrame::casting`]), so whatever ends a cast there ends
//! it here. A spell let go plays its release before `CastStop`, which
//! would cut it short.
//!
//! TODO(unverified): when the engine sends each event is not public; here
//! the ready one (a stream's release) goes when the spell is charged, and
//! a hand whose cast ends while the other goes on is told
//! `..._Equipped_Event`.

use crate::animation::Animator;

/// What a hand casts this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CastPose {
    /// The start event of this hand's machine
    /// (`combat::cast_start_event`), or the dual one.
    pub start: &'static str,
    /// Both hands cast it as one.
    pub dual: bool,
    /// A stream or a ward: kept up while held.
    pub stream: bool,
    pub charged: bool,
}

/// Seconds a spell let go is waited for.
const RELEASE_WAIT: f32 = 3.0;

/// The events of a hand (left, right).
struct Names {
    begin: &'static str,
    ready: &'static str,
    release: &'static str,
    rest: &'static str,
}

const NAMES: [Names; 2] = [
    Names {
        begin: "BeginCastLeft",
        ready: "MLh_SpellReady_Event",
        release: "MLh_SpellRelease_Event",
        rest: "MLh_Equipped_Event",
    },
    Names {
        begin: "BeginCastRight",
        ready: "MRh_SpellReady_Event",
        release: "MRh_SpellRelease_Event",
        rest: "MRh_Equipped_Event",
    },
];

const WANT: [&str; 2] = ["bWantCastLeft", "bWantCastRight"];
const LEFT: usize = 0;

/// How far the graph came with a hand's cast.
#[derive(Debug, Clone, Copy, Default)]
enum Hand {
    #[default]
    Idle,
    /// The key is held. `started` and `ready`: a state took the event.
    Held {
        pose: CastPose,
        started: bool,
        ready: bool,
    },
    /// Let go: its release plays.
    Releasing {
        dual: bool,
        ready: bool,
        sent: bool,
        waited: f32,
        /// The key is down again already: what it casts next.
        again: Option<CastPose>,
    },
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CastHands {
    hands: [Hand; 2],
    /// The spell of the hand went: its pose's end is a release.
    fired: [bool; 2],
}

impl CastHands {
    pub(crate) fn fire(&mut self, hand: usize) {
        self.fired[hand] = true;
    }

    /// Whether no hand has anything under way.
    pub(crate) fn idle(&self) -> bool {
        self.hands.iter().all(|h| matches!(h, Hand::Idle))
    }

    /// Tells the graph what the hands cast (`casting`: left, right) before
    /// its update. True when the last cast ended and `CastStop` is due.
    pub(crate) fn tell(
        &mut self,
        casting: [Option<CastPose>; 2],
        a: &mut Animator,
        dt: f32,
    ) -> bool {
        let mut ended = [false; 2];
        for (i, names) in NAMES.iter().enumerate() {
            let follows = |p: &CastPose| p.dual && i != LEFT;
            let fired = std::mem::take(&mut self.fired[i]);
            match (casting[i], self.hands[i]) {
                // Let go and pressed again within one frame: the release
                // goes first, the new charge once a state took it. The
                // right hand of a dual cast has no release of its own.
                (Some(next), Hand::Held { pose, ready, .. })
                    if fired && !pose.stream && !follows(&pose) =>
                {
                    self.hands[i] = Hand::Releasing {
                        dual: pose.dual,
                        ready,
                        sent: false,
                        waited: 0.0,
                        again: Some(next),
                    };
                }
                (Some(pose), Hand::Releasing { again: Some(_), .. }) => {
                    if let Hand::Releasing { again, .. } = &mut self.hands[i] {
                        *again = Some(pose);
                    }
                }
                (Some(pose), Hand::Held { pose: was, .. }) if pose.start == was.start => {
                    if let Hand::Held { pose: p, .. } = &mut self.hands[i] {
                        *p = pose;
                    }
                }
                (Some(pose), _) => {
                    self.hands[i] = Hand::Held {
                        pose,
                        started: false,
                        ready: false,
                    };
                }
                (None, Hand::Held { pose, .. }) if follows(&pose) => {
                    self.hands[i] = Hand::Idle;
                }
                (None, Hand::Held { pose, ready, .. }) if fired && !pose.stream => {
                    self.hands[i] = Hand::Releasing {
                        dual: pose.dual,
                        ready,
                        sent: false,
                        waited: 0.0,
                        again: None,
                    };
                }
                (None, Hand::Held { .. }) => ended[i] = true,
                (None, Hand::Releasing { .. }) => {
                    if let Hand::Releasing { again, .. } = &mut self.hands[i] {
                        *again = None;
                    }
                }
                (None, _) => {}
            }
            match &mut self.hands[i] {
                // The left hand's machine has both arms.
                Hand::Held { pose, .. } if follows(pose) => a.set_variable(WANT[i], 0.0),
                Hand::Held {
                    pose,
                    started,
                    ready,
                } => {
                    a.set_variable(WANT[i], 1.0);
                    if !*started {
                        a.send_event(names.begin);
                        a.send_event(pose.start);
                    } else if pose.charged && !*ready {
                        a.send_event(if pose.stream {
                            names.release
                        } else {
                            names.ready
                        });
                    }
                }
                Hand::Releasing {
                    dual,
                    ready,
                    sent,
                    waited,
                    ..
                } => {
                    *waited += dt;
                    if *dual {
                        a.set_variable(WANT[i], 1.0);
                    }
                    if !*ready {
                        a.send_event(names.ready);
                    }
                    if !*sent {
                        a.send_event(names.release);
                    }
                    if *waited > RELEASE_WAIT {
                        ended[i] = true;
                    }
                }
                Hand::Idle => {}
            }
        }
        self.end(ended, a)
    }

    /// What the graph's update took and raised. True as [`CastHands::tell`].
    pub(crate) fn heard(&mut self, a: &Animator) -> Option<[bool; 2]> {
        let mut ended = [false; 2];
        for (i, names) in NAMES.iter().enumerate() {
            match &mut self.hands[i] {
                Hand::Held {
                    pose,
                    started,
                    ready,
                } => {
                    if !*started {
                        *started = a.took(pose.start);
                    } else if pose.charged {
                        *ready |= a.took(if pose.stream {
                            names.release
                        } else {
                            names.ready
                        });
                    }
                }
                Hand::Releasing {
                    ready, sent, again, ..
                } => {
                    *ready |= a.took(names.ready);
                    if *sent {
                        ended[i] = a.raised_events().any(|e| e == names.rest);
                    }
                    *sent |= a.took(names.release);
                    if let (true, Some(pose)) = (*sent, *again) {
                        ended[i] = false;
                        self.hands[i] = Hand::Held {
                            pose,
                            started: false,
                            ready: false,
                        };
                    }
                }
                Hand::Idle => {}
            }
        }
        ended.contains(&true).then_some(ended)
    }

    /// The casts of `ended` are over. True when no hand casts any more;
    /// else each is brought back to its ready state.
    pub(crate) fn end(&mut self, ended: [bool; 2], a: &mut Animator) -> bool {
        let mut any = false;
        for (i, _) in ended.iter().enumerate().filter(|(_, e)| **e) {
            self.hands[i] = Hand::Idle;
            a.set_variable(WANT[i], 0.0);
            any = true;
        }
        if !any {
            return false;
        }
        if self.idle() {
            return true;
        }
        for (i, names) in NAMES.iter().enumerate() {
            if ended[i] {
                a.send_event(names.rest);
            }
        }
        false
    }
}
