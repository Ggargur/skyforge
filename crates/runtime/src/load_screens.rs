//! Loading screens (`LSCR`): the records, and which one a wait shows.
//!
//! The CK wiki (`Load Screen`) says that the game shows one of the screens
//! whose conditions hold, at random; the conditions are run on the player.
//! TODO(unverified): whether all of those are equally likely, and what
//! they are run on while the game is still starting. A condition with a
//! function that is not evaluated fails here, so that no screen shows at
//! a time it is not meant for.

use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_records::load_screen::Lscr;
use sky_records::{Condition, FormRef, RecordView};
use sky_world::World;

use crate::runtime::Runtime;
use crate::natives::lock;

/// A loading screen with a text, its conditions ready to evaluate.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadScreen {
    pub id: GlobalFormId,
    pub conditions: Vec<Cond>,
}

/// The winning `LSCR` records of the load order that have a text, by id. A
/// record that does not decode is left out.
pub fn load_screens(world: &World<'_>) -> Vec<LoadScreen> {
    let order = world.load_order();
    let mut ids = world.ids_with_signature(*b"LSCR");
    ids.sort_unstable();
    ids.into_iter()
        .filter_map(|id| {
            world
                .with_record(id, |info, body| {
                    let screen = Lscr::decode(body, info.localized).ok()?;
                    screen.description.as_ref()?;
                    let res = |f: FormRef| {
                        f.resolve(order, info.plugin)
                            .ok()
                            .filter(|g| *g != GlobalFormId::NULL)
                    };
                    let resolve = |c: &Condition<'_>| Cond::resolve(c, res);
                    Some(LoadScreen {
                        id,
                        conditions: screen.conditions.iter().map(resolve).collect(),
                    })
                })?
                .ok()
                .flatten()
        })
        .collect()
}

impl Runtime {
    /// One of `screens` whose conditions hold, by the game's generator;
    /// `None` when none does.
    pub fn pick_load_screen(&self, screens: &[LoadScreen]) -> Option<GlobalFormId> {
        let mut st = lock(&self.shared);
        let player = st.player;
        let subjects = sky_conditions::Subjects::subject(Some(player));
        let holding: Vec<GlobalFormId> = screens
            .iter()
            .filter(|s| {
                st.evaluate_strict(GlobalFormId::NULL, &s.conditions, subjects, Some(&self.vm))
            })
            .map(|s| s.id)
            .collect();
        if holding.is_empty() {
            return None;
        }
        let roll = st.next_random() % holding.len() as u64;
        holding.get(roll as usize).copied()
    }
}
