//! Default activation processing: what the engine does when a reference is
//! activated, besides sending `OnActivate` to its scripts.
//!
//! The decision ([`decide`]) is pure over a few facts of the reference;
//! [`crate::Runtime::activate`] applies it (open state, `OnOpen` and
//! `OnClose`) and returns it, so the host can act on what needs the world
//! (a teleport) or a menu (lockpicking, containers, dialogue, pick-up).

use sky_loadorder::GlobalFormId;

/// Where a load door sends its activator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Teleport {
    /// The door that was activated; null for a script's `MoveTo`.
    pub door: GlobalFormId,
    /// The door it is linked to (`XTEL`), in the destination cell; for a
    /// script's `MoveTo` the cell itself.
    pub destination: GlobalFormId,
    /// Where the activator arrives (feet), and its angles in radians, as
    /// stored in `XTEL`.
    pub position: [f32; 3],
    pub rotation: [f32; 3],
}

/// What the default processing of one activation did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DefaultAction {
    /// Nothing by default: statics, activators (their scripts do the
    /// work), unknown references.
    None,
    /// `BlockActivation` is on: only `OnActivate` was sent.
    Blocked,
    /// The door or container is locked: the original opens the lockpicking
    /// menu, or says a key is needed (level 255). Nothing changed.
    Locked {
        level: u8,
    },
    /// A door without a teleport swung open (open state 1) or shut (3).
    Opened,
    Closed,
    /// A load door: the activator moves to the linked door.
    Teleport(Teleport),
    /// The container menu would open (also for a dead actor).
    Container,
    /// Dialogue would start.
    Talk,
    /// A scene the actor plays in bars its activation ("No Player
    /// Activation"): nothing happens, and no `OnActivate` is sent.
    Busy,
    /// The item would go to the activator's inventory.
    PickUp,
    /// The book would open.
    Read,
    /// Furniture would be used (sit, sleep, craft).
    UseFurniture,
    /// The plant would be harvested.
    Harvest,
}

impl DefaultAction {
    /// Whether the default processing ran: neither blocked nor refused by a
    /// lock. It is what activates the activate children
    /// ([`crate::activate_parents`]). TODO(unverified): that a lock holds
    /// them back as `BlockActivation` does.
    pub(crate) fn ran(&self) -> bool {
        !matches!(self, DefaultAction::Blocked | DefaultAction::Locked { .. })
    }
}

/// The facts of a reference [`decide`] needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Facts {
    /// Papyrus type of the reference's base (`Door`, `Container`, ...);
    /// `Actor` for an `ACHR`.
    pub kind: &'static str,
    pub blocked: bool,
    pub locked: bool,
    pub lock_level: u8,
    pub open_state: i32,
    pub dead: bool,
    pub teleport: Option<(GlobalFormId, [f32; 3], [f32; 3])>,
}

/// The default processing of activating `target` (whose facts are `f`).
/// With `ignore_block` (`Activate(x, true)`), `BlockActivation` is
/// ignored. Returns the action and the open state to set, if it changes.
pub(crate) fn decide(
    target: GlobalFormId,
    f: &Facts,
    ignore_block: bool,
) -> (DefaultAction, Option<i32>) {
    if f.blocked && !ignore_block {
        return (DefaultAction::Blocked, None);
    }
    let locked = DefaultAction::Locked {
        level: f.lock_level,
    };
    match f.kind {
        "Door" if f.locked => (locked, None),
        "Door" => match f.teleport {
            Some((destination, position, rotation)) => (
                DefaultAction::Teleport(Teleport {
                    door: target,
                    destination,
                    position,
                    rotation,
                }),
                None,
            ),
            // Open (1) or opening (2) shuts; closed or closing opens.
            None if matches!(f.open_state, 1 | 2) => (DefaultAction::Closed, Some(3)),
            None => (DefaultAction::Opened, Some(1)),
        },
        "Container" if f.locked => (locked, None),
        "Container" => (DefaultAction::Container, None),
        "Actor" if f.dead => (DefaultAction::Container, None),
        // An object one talks to (CK wiki "TalkingActivator").
        "Actor" | "TalkingActivator" => (DefaultAction::Talk, None),
        "Weapon" | "Armor" | "Ammo" | "MiscObject" | "Key" | "Potion" | "Ingredient"
        | "SoulGem" | "Scroll" => (DefaultAction::PickUp, None),
        // A spell tome is picked up instead
        // (`Runtime::default_processing`).
        "Book" => (DefaultAction::Read, None),
        "Furniture" => (DefaultAction::UseFurniture, None),
        "Flora" | "TreeObject" => (DefaultAction::Harvest, None),
        _ => (DefaultAction::None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(kind: &'static str) -> Facts {
        Facts {
            kind,
            blocked: false,
            locked: false,
            lock_level: 0,
            open_state: 3,
            dead: false,
            teleport: None,
        }
    }

    fn id() -> GlobalFormId {
        GlobalFormId::new(0, 0xA00)
    }

    #[test]
    fn doors_toggle_from_every_open_state() {
        let d = facts("Door");
        assert_eq!(decide(id(), &d, false), (DefaultAction::Opened, Some(1)));
        for (state, want) in [
            (1, (DefaultAction::Closed, Some(3))),
            (2, (DefaultAction::Closed, Some(3))),
            (4, (DefaultAction::Opened, Some(1))),
        ] {
            let d = Facts {
                open_state: state,
                ..facts("Door")
            };
            assert_eq!(decide(id(), &d, false), want, "state {state}");
        }
    }

    #[test]
    fn the_lock_comes_before_the_teleport_and_the_block_before_the_lock() {
        let link = (
            GlobalFormId::new(0, 0xB00),
            [1.0, 2.0, 3.0],
            [0.0, 0.0, 1.0],
        );
        let locked = Facts {
            locked: true,
            lock_level: 255,
            teleport: Some(link),
            ..facts("Door")
        };
        assert_eq!(
            decide(id(), &locked, false).0,
            DefaultAction::Locked { level: 255 }
        );
        let blocked = Facts {
            blocked: true,
            ..locked
        };
        assert_eq!(decide(id(), &blocked, false).0, DefaultAction::Blocked);
        // Default processing only ignores the block, not the lock.
        assert_eq!(
            decide(id(), &blocked, true).0,
            DefaultAction::Locked { level: 255 }
        );
        let open = Facts {
            locked: false,
            ..locked
        };
        assert_eq!(
            decide(id(), &open, false),
            (
                DefaultAction::Teleport(Teleport {
                    door: id(),
                    destination: link.0,
                    position: link.1,
                    rotation: link.2,
                }),
                None
            )
        );
    }

    #[test]
    fn other_kinds() {
        let dead = Facts {
            dead: true,
            ..facts("Actor")
        };
        for (f, want) in [
            (facts("Container"), DefaultAction::Container),
            (facts("Actor"), DefaultAction::Talk),
            (dead, DefaultAction::Container),
            (facts("Weapon"), DefaultAction::PickUp),
            (facts("Book"), DefaultAction::Read),
            (facts("Furniture"), DefaultAction::UseFurniture),
            (facts("Flora"), DefaultAction::Harvest),
            (facts("Activator"), DefaultAction::None),
            (facts("Static"), DefaultAction::None),
        ] {
            assert_eq!(decide(id(), &f, false), (want, None), "{}", f.kind);
        }
    }
}
