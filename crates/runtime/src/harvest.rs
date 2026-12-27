//! Harvesting a plant (`FLOR`, or a `TREE` with an ingredient): what it
//! gives, and which are harvested.
//!
//! CK wiki "Flora" (<https://ck.uesp.net/wiki/Flora>) and "Tree"
//! (<https://ck.uesp.net/wiki/Tree>): activating one adds its ingredient,
//! by the season's harvest chance; an owned one is a crime. The fields
//! (`PFIG` the ingredient, `SNAM` the sound, `PFPC` spring, summer, fall
//! and winter) are xEdit's and UESP's ("Skyrim Mod:Mod File Format/FLOR",
//! "/TREE"). A leveled list is rolled at the player's level (coin purses).
//! The perk entry point "Mod Ingredients Harvested" changes the count of
//! an ingredient named outright, not of what a list rolls: `GreenThumb`
//! *sets* it to 2 with no condition, for "two ingredients" (UESP
//! "Skyrim:Alchemy"), and a coin purse would give 2 gold for its 20
//! (TODO(unverified): what the original does with a purse).
//!
//! * A plant whose four chances are all 0 gives anyway: chicken nests and
//!   the Skyrim cabbage have them so, and UESP "Skyrim:Chicken" has eggs
//!   taken from nests (TODO(unverified): that 0 in all four means no
//!   chance rule).
//! * A failed roll leaves the plant harvested with nothing
//!   (TODO(unverified); the masters' chances are 100 or all 0).
//! * The seasons are the months by threes from First Seed
//!   (TODO(unverified)); no record of the masters tells them apart.
//! * "Ingredients Harvested" counts each harvest that gave an ingredient
//!   (TODO(unverified): or each ingredient).
//!
//! A harvested plant stays so (saved, the `HARV` section) until its cell
//! resets (UESP "Skyrim:Respawning"; [`crate::cell_resets`]) or a script
//! calls `Reset` on it. How it looks is the model's
//! ([`Runtime::harvested_look`]).

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;

use crate::inventory::Move;
use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

/// The most harvested plants kept (the masters place under 32,000).
pub const MAX_HARVESTED: usize = 1 << 18;

/// The base record of a plant.
struct Plant {
    tree: bool,
    ingredient: GlobalFormId,
    sound: Option<GlobalFormId>,
    chance: [u8; 4],
}

/// What a harvest came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Harvested {
    /// The items given and how many of each; none when the chance failed.
    pub items: Vec<(GlobalFormId, u32)>,
    /// Whose it was, when taking it was stealing.
    pub owner: Option<GlobalFormId>,
    /// The harvest sound (`SNDR`).
    pub sound: Option<GlobalFormId>,
}

impl State {
    fn plant(&mut self, base: GlobalFormId) -> Option<Plant> {
        let world = self.world.clone();
        let order = world.load_order();
        world
            .with_record(base, |info, body| {
                let tree = match &info.signature.0 {
                    b"TREE" => true,
                    b"FLOR" => false,
                    _ => return None,
                };
                let form = |data: &[u8]| {
                    let raw = u32::from_le_bytes(data.get(..4)?.try_into().ok()?);
                    let id = order.resolve(info.plugin, raw).ok()?;
                    (raw != 0).then_some(id)
                };
                let (mut ingredient, mut sound, mut chance) = (None, None, [0; 4]);
                for s in Subrecords::new(body.data()).map_while(Result::ok) {
                    match &s.signature.0 {
                        b"PFIG" => ingredient = form(s.data),
                        b"SNAM" => sound = form(s.data),
                        b"PFPC" => {
                            for (to, from) in chance.iter_mut().zip(s.data) {
                                *to = *from;
                            }
                        }
                        _ => {}
                    }
                }
                Some(Plant {
                    tree,
                    ingredient: ingredient?,
                    sound,
                    chance,
                })
            })?
            .ok()?
    }

    /// `taker` harvests the plant `r` in the season `season` (0 spring to
    /// 3 winter). None for what is no plant, is disabled or is harvested.
    pub(crate) fn harvest(
        &mut self,
        r: GlobalFormId,
        taker: GlobalFormId,
        season: usize,
    ) -> Option<Harvested> {
        if self.harvested.contains(&r) || self.is_disabled(r) {
            return None;
        }
        let base = self.reference(r)?.base?;
        let plant = self.plant(base)?;
        if self.harvested.len() >= MAX_HARVESTED {
            return None;
        }
        self.harvested.insert(r);
        self.note_changed(r);
        let mut got = Harvested {
            items: Vec::new(),
            owner: None,
            sound: plant.sound,
        };
        let chance = if plant.chance == [0; 4] {
            100
        } else {
            plant.chance[season % 4]
        };
        if self.random_fraction() * 100.0 >= f32::from(chance) {
            return Some(got);
        }
        let rolled = self.form_type(plant.ingredient) == "LeveledItem";
        let items = if rolled {
            let seed = crate::items::hash(self.inventories.seed ^ r.0 ^ self.clock_game.to_bits());
            let level = self.player_level();
            self.roll_items(&[(plant.ingredient, 1)], level, seed)
        } else if self.item_info(plant.ingredient).is_some() {
            vec![(plant.ingredient, 1)]
        } else {
            Vec::new()
        };
        if items.is_empty() {
            return Some(got);
        }
        got.owner = self.stolen_from(r, taker);
        for (form, count) in items {
            let count = if rolled {
                count
            } else {
                let more = self.perk_value(
                    taker,
                    sky_records::perk::entry_point::MOD_INGREDIENTS_HARVESTED,
                    count as f32,
                    [Some(r), None],
                );
                // A modded perk may name any number.
                more.clamp(0.0, 1000.0) as u32
            };
            let how = Move {
                other: None,
                item_ref: None,
                stolen: if got.owner.is_some() { count } else { 0 },
            };
            let given = self.give(taker, form, count, how);
            if given == 0 {
                continue;
            }
            if taker == self.player {
                if got.owner.is_some() {
                    let n = i32::try_from(given).unwrap_or(i32::MAX);
                    self.increment_stat("Items Stolen", n);
                }
                if self.form_type(form) == "Ingredient" {
                    self.increment_stat("Ingredients Harvested", 1);
                }
            }
            got.items.push((form, given));
        }
        Some(got)
    }
}

impl Runtime {
    /// `taker` harvests the plant `r` (see [`crate::harvest`]).
    pub fn harvest(
        &mut self,
        r: GlobalFormId,
        taker: GlobalFormId,
        season: usize,
    ) -> Option<Harvested> {
        lock(&self.shared).harvest(r, taker, season)
    }

    /// Whether `r` is a harvested plant.
    pub fn is_harvested(&self, r: GlobalFormId) -> bool {
        lock(&self.shared).harvested.contains(&r)
    }

    /// For a harvested plant, whether it is a `TREE`: what its model shows
    /// depends on that.
    pub fn harvested_look(&self, r: GlobalFormId) -> Option<bool> {
        let mut st = lock(&self.shared);
        // A cell assembled since may have reset.
        st.apply_cell_resets();
        if !st.harvested.contains(&r) {
            return None;
        }
        let base = st.reference(r)?.base?;
        Some(st.plant(base)?.tree)
    }
}
