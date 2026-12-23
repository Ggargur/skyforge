//! Every integration test of `sky-records`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-records --test it <file>::`.

mod ai_data;
mod avif_data;
mod dialogue_data;
mod idle_data;
mod imad_data;
mod magic_data;
mod perk_data;
mod quest_data;
mod real_data;
mod scene_data;
mod shout_data;
mod social_data;
mod sound_data;
mod vmad_data;
mod water_data;
