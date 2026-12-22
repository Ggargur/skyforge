//! Loading screens (`LSCR`): the records, and which one a wait shows.
//!
//! UESP (`Skyrim:Loading Screens`): a screen whose conditions are met is
//! shown; only when there is none is one of the others, those without
//! conditions, picked at random. TODO(unverified): that the screens of one
//! kind are equally likely, and that the conditions are run on the player.
//! TODO: the record flag `Displays In Main Menu` (0x400, xEdit), which the
//! CK wiki (`LoadScreen`) ties to the first load after the main menu, is
//! not read. A condition with a
//! function that is not evaluated fails here, so that no screen shows at
//! a time it is not meant for.

use sky_conditions::Cond;
use sky_loadorder::GlobalFormId;
use sky_records::load_screen::Lscr;
use sky_records::{Condition, FormRef, RecordView};
use sky_world::World;

use crate::natives::lock;
use crate::runtime::Runtime;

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
    /// One of `screens` whose conditions hold, else one of those without
    /// conditions, by the game's generator; `None` without either.
    pub fn pick_load_screen(&self, screens: &[LoadScreen]) -> Option<GlobalFormId> {
        let mut st = lock(&self.shared);
        let player = st.player;
        let subjects = sky_conditions::Subjects::subject(Some(player));
        let (free, bound): (Vec<_>, Vec<_>) = screens.iter().partition(|s| s.conditions.is_empty());
        let mut holding: Vec<GlobalFormId> = bound
            .iter()
            .filter(|s| {
                st.evaluate_strict(GlobalFormId::NULL, &s.conditions, subjects, Some(&self.vm))
            })
            .map(|s| s.id)
            .collect();
        if holding.is_empty() {
            holding.extend(free.iter().map(|s| s.id));
        }
        if holding.is_empty() {
            return None;
        }
        let roll = st.next_random() % holding.len() as u64;
        holding.get(roll as usize).copied()
    }
}
