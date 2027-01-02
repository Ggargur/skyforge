//! What a package has its actor do with its voice, magic or weapon out of
//! a fight: the `Shout` procedure (CK wiki "Shout (Procedure)": go to the
//! location, use the shout at the target, done when it is over) and the
//! `Say` one (CK wiki "Say (Procedure)": a line without the dialogue menu,
//! done when it is spoken) and the `UseMagic` one (CK wiki "UseMagic
//! (Procedure)", <https://ck.uesp.net/wiki/UseMagic_(Procedure)>: cast the
//! spell at the target a number of times). The AI walks to the location and
//! turns to the target; the game shouts, says the line, casts, swings or
//! shoots and says when the package is done ([`crate::Ai::acted`]).

use sky_loadorder::GlobalFormId;

use crate::package::Target;

/// What is done, and at what.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Act {
    pub deed: Deed,
    pub target: Target,
    /// Not while someone else is in the way (`HoldWhenBlocked`): for a
    /// shout nearer than the target in front of the actor, for a cast or
    /// an attack in the line to it (the game's `package_act`).
    pub hold_when_blocked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Deed {
    /// Use this shout, whether the actor was given it or not: the
    /// vanilla data gives the Greybeards none of those their packages
    /// name.
    Shout(GlobalFormId),
    /// Say a line of this topic to the target.
    Say(GlobalFormId),
    Cast(Casts),
    Weapon(Uses),
}

/// Which weapon a `UseWeapon` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arm {
    Melee,
    Ranged,
    Any,
    Form(GlobalFormId),
}

/// The inputs of a `UseWeapon` beside its location and target (CK wiki
/// "UseWeapon (Procedure)",
/// <https://ck.uesp.net/wiki/UseWeapon_(Procedure)>). A volley is so many
/// swings or shots as fast as they go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Uses {
    pub arm: Arm,
    /// The blow or shot counts as having hit the target.
    pub always_hit: bool,
    /// It hurts nobody.
    pub harmless: bool,
    /// It goes on for good.
    pub repeat: bool,
    /// Pause between volleys (`VolleyFire`), least and most seconds.
    pub pause: Option<(f32, f32)>,
    /// Volleys that end the package when it does not repeat.
    pub volleys: f32,
    /// Attacks in a volley, least and most.
    pub shots: (f32, f32),
    /// Whoever it hits may fight back (`AllowCombatStart`).
    pub starts_fight: bool,
    /// Only power attacks.
    pub power: bool,
}

/// The inputs of a `UseMagic` beside its location and target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Casts {
    /// The spell, cast whether the actor has it or not.
    pub spell: GlobalFormId,
    /// Seconds the casting is shown, least and most.
    pub time: (f32, f32),
    /// Seconds between casts, least and most.
    pub cooldown: (f32, f32),
    /// How many casts end the package, least and most.
    pub number: (f32, f32),
    pub dual: bool,
    /// The template repeats the procedure: it is never done.
    pub repeat: bool,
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
