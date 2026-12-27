//! The two attack buttons: what each hand's button does with what the
//! hands hold, and how long it is held.
//!
//! This says which act a button sends; what the act does is the fight's
//! ([`crate::combat`]).

use crate::player::Act;

/// What the player's hands hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    /// A bow or crossbow.
    pub bow: bool,
    /// A melee weapon (or staff) in the right hand.
    pub weapon: bool,
    /// It takes both hands.
    pub two_handed: bool,
    /// A weapon in each hand.
    pub dual: bool,
    /// A weapon in the left hand and none in the right.
    pub left_only: bool,
    pub shield: bool,
    /// TODO(unverified): torches are not held yet (`inventory`).
    pub torch: bool,
    /// The right hand's button casts (a spell or a staff).
    pub casts_right: bool,
    /// A spell in the left hand.
    pub spell_left: bool,
}

/// What a button does while pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// A swing: let go soon it is `tap`; held, `power` (none: it has no
    /// power attack of its own).
    Swing { tap: Act, power: Option<Act> },
    /// Lasts while held: a block, a draw, a charge.
    Hold { press: Act, release: Act },
}

/// What the button of a hand (`left`: the right mouse button) does.
pub fn hand_use(left: bool, held: Held) -> Use {
    let hold = |press, release| Use::Hold { press, release };
    let swing = Use::Swing {
        tap: Act::Attack,
        power: Some(Act::Power),
    };
    if !left {
        return if held.casts_right {
            hold(Act::Cast, Act::Release)
        } else if held.bow {
            hold(Act::Draw, Act::Loose)
        } else {
            swing
        };
    }
    if held.spell_left {
        hold(Act::CastLeft, Act::ReleaseLeft)
    } else if held.dual || held.left_only {
        // TODO(unverified): the left hand's own power attack is not done.
        Use::Swing {
            tap: Act::Left,
            power: None,
        }
    } else if held.bow || held.two_handed || held.shield || held.torch || held.weapon {
        hold(Act::Block, Act::Unblock)
    } else if held.casts_right {
        // A spell or a staff in the right hand and nothing in the left:
        // the empty hand punches (UESP "Skyrim:Unarmed Combat").
        // TODO(unverified): its power attack; the graph's magic states
        // hear none.
        Use::Swing {
            tap: Act::Left,
            power: None,
        }
    } else {
        // Bare hands: the left fist.
        swing
    }
}

/// A button that is down.
#[derive(Debug, Clone, Copy)]
enum Down {
    /// Held this long, not swung yet.
    Swinging {
        tap: Act,
        power: Option<Act>,
        dual: bool,
        time: f32,
    },
    Holding {
        release: Act,
    },
}

/// The buttons down, by hand (right, left).
#[derive(Debug, Default)]
pub struct Buttons {
    hands: [Option<Down>; 2],
}

impl Buttons {
    /// A button pressed: the act to do at once, if any. With the weapons
    /// away it only draws them.
    pub fn press(&mut self, left: bool, held: Held, drawn: bool) -> Option<Act> {
        let slot = usize::from(left);
        if self.hands[slot].is_some() {
            return None;
        }
        let what = hand_use(left, held);
        if !drawn {
            return Some(Act::Ready);
        }
        match what {
            Use::Swing { tap, power } => {
                self.hands[slot] = Some(Down::Swinging {
                    tap,
                    power,
                    dual: held.dual,
                    time: 0.0,
                });
                None
            }
            Use::Hold { press, release } => {
                self.hands[slot] = Some(Down::Holding { release });
                Some(press)
            }
        }
    }

    /// The other hand, waiting to swing beside a dual wielder's: taken
    /// too.
    fn both(&mut self, slot: usize) -> bool {
        let other = 1 - slot;
        let waiting = matches!(self.hands[other], Some(Down::Swinging { dual: true, .. }));
        if waiting {
            self.hands[other] = None;
        }
        waiting
    }

    /// A button let go.
    pub fn release(&mut self, left: bool) -> Option<Act> {
        let slot = usize::from(left);
        match self.hands[slot].take()? {
            Down::Swinging { tap, dual, .. } => Some(if dual && self.both(slot) {
                Act::Dual
            } else {
                tap
            }),
            Down::Holding { release } => Some(release),
        }
    }

    /// Time passes: a swing held `delay` seconds goes as a power attack.
    pub fn tick(&mut self, dt: f32, delay: f32) -> Vec<Act> {
        let mut acts = Vec::new();
        for slot in 0..2 {
            let Some(Down::Swinging {
                power: Some(power),
                dual,
                time,
                ..
            }) = &mut self.hands[slot]
            else {
                continue;
            };
            *time += dt;
            if *time >= delay {
                let (power, dual) = (*power, *dual);
                self.hands[slot] = None;
                acts.push(if dual && self.both(slot) {
                    Act::DualPower
                } else {
                    power
                });
            }
        }
        acts
    }

    /// Every button lets go (a menu opened, the window lost the focus): a
    /// swing not thrown yet is dropped, what was held ends.
    pub fn let_go(&mut self) -> Vec<Act> {
        std::mem::take(&mut self.hands)
            .into_iter()
            .filter_map(|d| match d? {
                Down::Holding { release } => Some(release),
                Down::Swinging { .. } => None,
            })
            .collect()
    }

    /// Forgets the buttons (a save loaded).
    pub fn clear(&mut self) {
        self.hands = [None, None];
    }
}
