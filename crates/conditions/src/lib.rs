//! `sky-conditions`: condition (`CTDA`) evaluation.
//!
//! # Usage
//!
//! Decode conditions with [`sky_records::condition`], turn each into a
//! [`Cond`] with [`Cond::resolve`] (FormIDs resolved through the load
//! order, parameters typed by the function table), then call
//! [`Evaluator::evaluate`] with the subject and target and an implementor
//! of [`Queries`], which answers what the conditions ask of the game
//! (quest stages, factions, keywords, locations, ...). The runtime
//! implements [`Queries`] over its game state; later systems (AI packages,
//! dialogue) can do the same.
//!
//! # Semantics
//!
//! - Grouping: a condition with the OR flag is ORed with the next one, so
//!   consecutive OR-flagged conditions and the condition after them form a
//!   group; the list is the AND of its groups (OR binds tighter than AND).
//!   The OR flag of the last condition joins nothing. An empty list passes.
//! - Each condition compares the function's value with the comparison
//!   value (a float, or a global's current value with "use global") by its
//!   operator.
//! - Run on: subject, target, the condition's reference, the subject's
//!   combat target or linked reference, or the reference in the quest
//!   alias of parameter 3. "Swap subject and target" swaps the two first.
//!   With "use aliases", reference parameters are alias ids of the quest
//!   being evaluated.
//!
//! The functions evaluated are those vanilla quest startup, stage log
//! entries and alias conditions use (measured over the five masters by
//! `tests/usage.rs`) plus the common actor checks: see [`IMPLEMENTED`].
//!
//! # Unverified choices
//!
//! The public docs (CK wiki, UESP) leave these open; each is a guess:
//!
//! - A function this crate does not evaluate makes its condition pass,
//!   and is counted by name ([`Evaluator::unknown_functions`]). Passing
//!   keeps quests and log entries usable until the function exists.
//!   Dialogue evaluates strictly instead ([`Evaluator::set_strict`]):
//!   such a condition fails.
//! - Evaluation stops as soon as the result is known (a group that passed
//!   skips its remaining members; a failed group ends the list), so
//!   `GetRandomPercent` is not rolled for skipped conditions and unknown
//!   functions in them are not counted.
//! - A function of the subject run on nothing (no subject, an empty
//!   alias, package or event data member) gives 0; `GetFactionRank` gives -1.
//! - An unused operator code (6, 7) makes the condition fail.
//! - `GetIsID` is true when the subject is the form or its base object
//!   is. `GetFactionRank` is -1 for a non-member.
//! - `GetInCurrentLoc`, `GetIsEditorLocation` and their alias forms are
//!   true for the location and its children (`PNAM` chain).
//! - `GetItemCount` is what the host counts (0 without inventories).
//!   `GetDeadCount` is the host's ([`Queries::dead_count`]; unknown when
//!   it cannot tell, 0 with no base named).
//! - `GetActorValue` is a stub: while [`Queries::actor_value`] gives None
//!   (its default) the condition passes and is counted as unknown.
//! - `GetGold`, `GetEquipped`, `GetEquippedShout`, `GetOffersServicesNow`,
//!   `IsActorAVictim`, `IsInFriendStateWithPlayer`, `GetVMScriptVariable`,
//!   `GetBribeSuccess`, `GetIntimidateSuccess`, `IsBribedbyPlayer` and
//!   `IsIntimidatedbyPlayer` are answered by the host
//!   ([`Queries::gold`] and the like); a host that cannot tell leaves
//!   them unknown (counted, passing or failing as above).
//!   `GetEquipped` takes the item or a form list holding it.
//! - `IsSmallBump` is true of any subject.
//! - `GetDaysInJail` is the days of the sentence being served (the host
//!   says, [`Queries::days_in_jail`]).
//! - `GetPlayerTeammate` and `GetPlayerTeammateCount` are the host's
//!   (none by default). `IsInScene` is the host's
//!   ([`Queries::in_scene`]; no by default). `GetCrimeGold` and
//!   `IsCommandedActor` are 0.
//! - `GetIsVoiceType` and `IsInList` take the form itself or a form list
//!   holding it; `IsInList` also matches the subject's base object.
//! - `GetDistance` and `GetWithinDistance` ask the host
//!   ([`Queries::distance`]: by default the straight line between the two
//!   positions; the runtime answers "very far" across two interiors or
//!   worldspaces). They are unknown (see above) while the host cannot
//!   tell, and so are `GetCurrentTime` without a clock ([`Queries::game_hour`]) and
//!   `GetIsCurrentWeather` without a sky ([`Queries::current_weather`]).
//! - `LocationHasKeyword` checks the subject's keywords (the subject is a
//!   location when location aliases are matched).
//! - Run on a linked reference: parameter 3 is the link keyword (0 or
//!   negative: the link without a keyword). Run on a quest alias: the
//!   alias's reference, else its location when it is a location alias.
//! - `DoesNotExist` is 1 where there is nothing to run on.
//!   `HasSameEditorLocAsRefAlias` with a keyword asks whether both editor
//!   locations lie within one location that has it; a location asked it
//!   (88 location aliases of the masters do, as `BQ01`'s bandit camp in
//!   the hold of a marker) counts as its own. `GetIsObjectType` is
//!   13 for an actor, else by the record type of the base. `IsSpellTarget`,
//!   `GetLocAliasRefTypeAliveCount` and `GetLowestRelationshipRank` are the
//!   host's. `GetLineOfSight` is not evaluated: it needs the host's rays.
//! - `GetVMQuestVariable` reads the variable named in `CIS2` (as stored,
//!   e.g. `::Done_var`) on the quest's scripts: Bool and Int as numbers,
//!   an object as 1 (0 for None), anything else 0.
//!
//! There is no global state: unknown-function counts live in the
//! [`Evaluator`].

mod cond;
mod eval;

#[cfg(test)]
mod tests;

pub use cond::{Against, Cond, Param};
pub use eval::{
    Crafting, Evaluator, FurnitureUse, IMPLEMENTED, Persuasion, Queries, Side, Subjects,
};
