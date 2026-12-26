//! What a package has its actor do with its voice or magic out of a
//! fight: the `Shout` procedure (CK wiki "Shout (Procedure)": go to the
//! location, use the shout at the target, done when it is over). The AI
//! walks to the location and turns to the target; the game shouts and says
//! when the package is done ([`crate::Ai::acted`]).

use sky_loadorder::GlobalFormId;

use crate::package::Target;

/// What is done, and at what.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Act {
    pub deed: Deed,
    pub target: Target,
    /// Not while someone else is nearer than the target in front of the
    /// actor (CK wiki "Shout (Procedure)", `HoldWhenBlocked`).
    pub hold_when_blocked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    /// Use this shout, whether the actor was given it or not: the
    /// vanilla data gives the Greybeards none of those their packages
    /// name.
    Shout(GlobalFormId),
}

impl Act {
    /// The alias its target names, if any.
    pub fn alias(&self) -> Option<i32> {
        match self.target {
            Target::Alias(a) => Some(a),
            _ => None,
        }
    }

    /// Binds a target alias to what it holds.
    pub fn bind_alias(&mut self, filled: &dyn Fn(i32) -> Option<GlobalFormId>) {
        if let Some(r) = self.alias().and_then(filled) {
            self.target = Target::Reference(r);
        }
    }
}
