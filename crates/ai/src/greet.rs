//! What a `ForceGreet` procedure asks: the actor waits as the rest of its
//! tree says until the player is in the trigger location, walks up and
//! opens the conversation with the topic (CK wiki "ForceGreet
//! (Procedure)", "ForceGreet (Package Template)").
//!
//! The AI only knows that such a package is done when its greeting is
//! ([`crate::Ai::greeted`]); the game runs the greeting itself.

use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;

use crate::package::{Location, PackageLocation};

/// The topic the actor opens with (`PDTO`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GreetTopic {
    Topic(GlobalFormId),
    /// Every topic of a subtype (`HELO` in vanilla).
    Subtype([u8; 4]),
}

/// One branch of the tree that leads to a `ForceGreet`, with what its
/// conditions ask of the player.
#[derive(Debug, Clone, PartialEq)]
pub struct GreetWay {
    /// Where the player must be.
    pub trigger: PackageLocation,
    /// How close the actor walks before it speaks; None: it speaks from
    /// where it waits (a seat, a throne, a cart) and does not walk.
    pub distance: Option<f32>,
    /// The actor must have detected the player.
    pub detect: bool,
    /// The branch's other conditions, run on the actor.
    pub conditions: Vec<Cond>,
}

/// The greeting of a package: any one of its ways lets it happen.
#[derive(Debug, Clone, PartialEq)]
pub struct Greet {
    pub topic: GreetTopic,
    pub ways: Vec<GreetWay>,
}

impl Greet {
    /// The aliases its triggers name.
    pub(crate) fn aliases(&self) -> impl Iterator<Item = i32> {
        self.ways.iter().filter_map(|w| match w.trigger.place {
            Location::Alias(a) => Some(a),
            _ => None,
        })
    }

    pub(crate) fn bind_aliases(&mut self, filled: &dyn Fn(i32) -> Option<GlobalFormId>) {
        for w in &mut self.ways {
            if let Location::Alias(a) = w.trigger.place
                && let Some(r) = filled(a)
            {
                w.trigger.place = Location::NearReference(r);
            }
        }
    }
}
