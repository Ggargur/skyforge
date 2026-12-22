//! Every integration test of `sky-runtime`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-runtime --test it <file>::`.

mod actor_traits;
mod alias_events;
mod ambient;
mod animation_events;
mod barter;
mod barter_real;
mod books;
mod cell_events;
mod cell_resets;
mod common;
mod conditions;
mod crafting;
mod crafting_real;
mod dialogue;
mod dialogue_real;
mod doors;
mod inventory;
mod items;
mod items_real;
mod location_merge;
mod magic;
mod magic_real;
mod many_plugins;
mod natives_state;
mod ownership;
mod perks;
mod perks_real;
mod progression;
mod progression_real;
mod ragdoll;
mod real_data;
mod respawn_real;
mod runtime;
mod scenes;
mod services;
mod shouts;
mod snapshot;
mod snapshot_checks;
mod sound;
mod story;
mod thievery;
mod time_skip;
mod training;
mod weather;
