//! Every integration test of `sky-ui`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-ui --test it <file>::`.

mod books;
mod console;
mod crafting_menu;
mod favorites_menu;
mod hud_modes;
mod hud_redraw;
mod item_menus;
mod journal;
mod lockpicking;
mod magic_menu;
mod map_menu;
mod modded_menus;
mod pausing;
mod progression_menus;
mod quest_updates;
mod race_sex_menu;
mod real_data;
mod reopening;
mod sleep_wait_menu;
mod training_menu;

/// The heap cap of mods' menus counts allocations as the game does.
#[global_allocator]
static HEAP: sky_ui::CountingAlloc = sky_ui::CountingAlloc;
mod menu_clicks;
mod menu_releases;
mod wheel;
