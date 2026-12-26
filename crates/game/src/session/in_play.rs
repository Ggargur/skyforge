//! The game in play: what the [`Session`](super::Session) holds of the one
//! game being played and no other.

use std::time::Instant;

use sky_loadorder::GlobalFormId;
use sky_runtime::Teleport;

use crate::player::Act;

/// What was asked for and is not yet done, and what is under way, in the
/// game being played. A load replaces it whole, so a field's default must
/// mean "a game just started". A field that holds something outside itself
/// (a voice, a draw key, an open menu, a hold in the runtime, an order in
/// the AI) must give it back in `Session::leave_game`, before the
/// replacement.
#[derive(Default)]
pub(super) struct GameInPlay {
    /// The actor the player activated this frame, to talk to.
    pub(super) talk_request: Option<GlobalFormId>,
    /// The actor the crosshair was on last, whose dialogue was prepared.
    pub(super) prepared_talk: Option<GlobalFormId>,
    /// What the fight keys (and a scripted run's acts) asked for, until
    /// handled.
    pub(super) acts: Vec<Act>,
    /// A sentence served, to be carried out at the start of the next frame
    /// ([`Session::release_from_jail`]).
    pub(super) released: Option<crate::combat::player_turn::Released>,
    /// A load door to go through this frame.
    pub(super) teleport: Option<(Teleport, Instant)>,
    /// What the player activated this frame that is an item, a
    /// container or a body.
    pub(super) item_activation: Option<(GlobalFormId, sky_runtime::DefaultAction)>,
    /// A living actor the player activated sneaking: its pockets open.
    pub(super) pickpocket_request: Option<GlobalFormId>,
    /// A book to read once the menus are up ([`Session::read_book`]).
    pub(super) read_request: Option<GlobalFormId>,
    /// Q pressed, and the hotkeys pressed, this frame.
    pub(super) favorites_request: bool,
    pub(super) hotkey_requests: Vec<u8>,
    /// T was pressed: the wait menu opens.
    pub(super) wait_request: bool,
    /// Tab: the tween menu is asked for.
    pub(super) tween_request: bool,
    /// K was pressed: the skills menu opens.
    pub(super) skills_request: bool,
    /// `--train-with`: the actor whose training menu is asked for.
    pub(super) train_request: Option<GlobalFormId>,
    /// A locked door or container the player activated: its key opens
    /// it, or the lockpicking menu.
    pub(super) lock_activation: Option<GlobalFormId>,
    /// A workbench the player activated: its crafting menu opens.
    pub(super) bench_activation: Option<GlobalFormId>,
    /// A bed or bedroll the player activated (furniture whose marker
    /// sleeps), until its marker is looked at.
    pub(super) bed_activation: Option<GlobalFormId>,
    /// When the pause key last asked whether to quit ([`anim_clock`]).
    pub(super) pause_asked: Option<f64>,
    /// Walking on without the key (Auto-Move).
    pub(super) auto_move: bool,
    /// The hours of the fast travel under way.
    pub(super) journey: Option<f64>,
    /// Message box answers the menus have not seen yet (the progression
    /// menus take theirs first, then the crafting menu).
    pub(super) answers: Vec<sky_ui::MessageAnswer>,
    pub(super) opening_wanted: bool,
    /// The wait after the death is over: load the last save this frame.
    pub(super) reload_after_death: bool,
}
