//! What a smoke run does in place of a player.
//!
//! The command line's test flags (`--act`, `--quicksave-at`,
//! `--inventory-at`, `--give` and the rest) become a [`Script`], and a
//! [`ScriptedInput`] built from it plays the player: each frame, before
//! [`Session::step`], [`ScriptedInput::drive`] returns the [`Input`] the
//! player would have given at that frame (the key actions F5, F9, I and K,
//! the fight's acts, menu keys), to be merged with the window's. What no
//! key does (gifts, a menu opened on a given reference, a conversation
//! started, a weather asked for) it asks of the session with its public
//! setup calls ([`Session::give`], [`Session::open_barter`] and the
//! like).
//!
//! The one clock is [`Session::frame`], the same the window's
//! `--screenshot-at` and `--max-frames` read. A hook fires on the first
//! frame at or after its number; one that needs the scripts or the menus
//! waits for them. The session knows nothing of any of it.

use sky_loadorder::GlobalFormId;
use sky_ui::UiKey;

use crate::audio::AudioOut;
use crate::keys::KeyAction;
use crate::player::Act;
use crate::session::{Gifts, Input, Session};

/// The test flags' values.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Script {
    /// `--act`, by frame.
    pub acts: Vec<(u64, Act)>,
    /// `--give`, `--equip` and the rest: given once the scripts and the
    /// AI run.
    pub gifts: Gifts,
    /// `--quicksave-at`: F5.
    pub quicksave_at: Option<u64>,
    /// `--quickload-at`: F9.
    pub quickload_at: Option<u64>,
    /// `--door-at`: through the nearest load door.
    pub door_at: Option<u64>,
    /// `--inventory-at`: I, then into the item list.
    pub inventory_at: Option<u64>,
    /// `--journal-at`: J. `--pause-at`: Escape.
    pub journal_at: Option<u64>,
    pub pause_at: Option<u64>,
    /// `--skills-at`: K.
    pub skills_at: Option<u64>,
    /// `--ui-key-at`: a menu key's presses and releases by frame (see
    /// [`crate::ui::ui_key_schedule`]).
    pub ui_keys: Vec<(u64, UiKey, bool)>,
    /// `--weather-to` and `--weather-at`.
    pub weather_to: Option<(String, u64)>,
    /// `--ui-message`, once the menus are up.
    pub ui_message: Option<String>,
    /// `--talk-to` and `--talk-topic`.
    pub talk_to: Option<GlobalFormId>,
    pub talk_topic: Option<usize>,
    /// `--player-level` and `--player-xp`.
    pub progression: Option<(Option<u16>, Option<f32>)>,
    /// `--open-container` and `--barter-with`.
    pub open_container: Option<GlobalFormId>,
    pub barter_with: Option<GlobalFormId>,
    /// `--train-with`.
    pub train_with: Option<GlobalFormId>,
    /// `--tween-at`: Tab.
    pub tween_at: Option<u64>,
    /// `--favorites-at`: Q.
    pub favorites_at: Option<u64>,
    /// `--wait-at`: T.
    pub wait_at: Option<u64>,
    /// `--pickpocket`.
    pub pickpocket: Option<GlobalFormId>,
    /// `--lockpick`, `--craft` and `--read`: not before the gifts are
    /// given (the picks, the materials).
    pub lockpick: Option<GlobalFormId>,
    pub craft: Option<GlobalFormId>,
    pub read: Option<GlobalFormId>,
    /// `--sit`: the player takes a marker of this furniture reference
    /// (0: the nearest chair).
    pub sit: Option<GlobalFormId>,
    /// `--fast-travel`: to this map marker, once it can be done.
    pub fast_travel: Option<GlobalFormId>,
    /// `--new-game`: the opening quest, once the scripts are up.
    pub new_game: bool,
}

/// A script being played into a [`Session`].
#[derive(Debug)]
pub struct ScriptedInput {
    script: Script,
    /// The gifts were given.
    gifted: bool,
}

/// What follows the inventory menu's opening when the script goes on into
/// its item list: frames after, menu key, pressed. "All", then into its
/// list as the player would, a few frames apart for the movie to follow.
const INVENTORY_KEYS: [(u64, UiKey, bool); 4] = [
    (30, UiKey::Down, true),
    (32, UiKey::Down, false),
    (40, UiKey::Right, true),
    (42, UiKey::Right, false),
];

impl ScriptedInput {
    pub fn new(script: Script) -> ScriptedInput {
        ScriptedInput {
            script,
            gifted: false,
        }
    }

    /// What the player does at the session's current frame, to be merged
    /// with the window's input and given to the step of that frame. Calls
    /// the session's setup calls as it goes.
    pub fn drive<A: AudioOut>(&mut self, session: &mut Session<A>) -> Input {
        let frame = session.frame();
        let mut input = Input::default();
        let s = &mut self.script;
        let due = |at: Option<u64>| at.is_some_and(|n| frame >= n);

        s.acts.retain(|&(at, act)| {
            if at <= frame {
                input.acts.push(act);
            }
            at > frame
        });
        for (at, action) in [
            (&mut s.quicksave_at, KeyAction::QuickSave),
            (&mut s.quickload_at, KeyAction::QuickLoad),
        ] {
            if due(*at) {
                *at = None;
                input.actions.push(action);
            }
        }
        if due(s.door_at) {
            s.door_at = None;
            session.use_nearest_door();
        }
        if let Some((edid, _)) = s.weather_to.take_if(|(_, at)| frame >= *at) {
            session.set_weather(&edid);
        }
        if let Some(furniture) = s.sit.take() {
            session.sit(furniture);
        }
        if std::mem::take(&mut s.new_game) {
            session.start_opening_when_ready();
        }
        if let Some(marker) = s.fast_travel.take() {
            session.fast_travel_when_ready(marker);
        }
        // The rest needs the menus, the scripts or both.
        let menus = session.has_menus();
        if menus && let Some(text) = s.ui_message.take() {
            session.show_message(&text);
        }
        if menus && session.runtime().is_some() {
            for (at, action) in [
                (&mut s.journal_at, KeyAction::Journal),
                (&mut s.pause_at, KeyAction::Pause),
            ] {
                if due(*at) {
                    *at = None;
                    input.actions.push(action);
                }
            }
            if due(s.inventory_at) {
                s.inventory_at = None;
                input.actions.push(KeyAction::Inventory);
                s.ui_keys
                    .extend(INVENTORY_KEYS.map(|(after, key, down)| (frame + after, key, down)));
                s.ui_keys.sort_by_key(|k| k.0);
            }
            while s.ui_keys.first().is_some_and(|k| frame >= k.0) {
                let (_, key, down) = s.ui_keys.remove(0);
                input.actions.push(KeyAction::Menu { key, down });
            }
        }
        // In the order a frame's systems take them.
        if let Some(speaker) = s.talk_to
            && session.talk_to(speaker)
        {
            s.talk_to = None;
        }
        if let Some(topic) = s.talk_topic
            && session.choose_topic(topic)
        {
            s.talk_topic = None;
        }
        if let Some(c) = s.open_container
            && session.open_container(c)
        {
            s.open_container = None;
        }
        if let Some(v) = s.pickpocket.take() {
            session.pickpocket(v);
        }
        if let Some(v) = s.barter_with
            && session.open_barter(v)
        {
            s.barter_with = None;
        }
        if due(s.tween_at) {
            s.tween_at = None;
            input.actions.push(KeyAction::Tween);
        }
        if due(s.favorites_at) {
            s.favorites_at = None;
            input.actions.push(KeyAction::Favorites);
        }
        if due(s.wait_at) {
            s.wait_at = None;
            input.actions.push(KeyAction::Wait);
        }
        if let Some((level, xp)) = s.progression
            && session.set_progression(level, xp)
        {
            s.progression = None;
        }
        // The skills menu shows the level and experience set above, as the
        // old order (progression, then skills) did.
        if s.progression.is_none() && due(s.skills_at) {
            s.skills_at = None;
            input.actions.push(KeyAction::Skills);
        }
        if !self.gifted {
            self.gifted = session.give(&s.gifts);
        }
        if self.gifted {
            // The card shows the gold given above.
            if let Some(t) = s.train_with.take() {
                session.train_with(t);
            }
            if let Some(t) = s.lockpick.take() {
                session.lockpick(t);
            }
            if let Some(t) = s.craft.take() {
                session.use_bench(t, true);
            }
            if let Some(b) = s.read.take() {
                session.read_book(b);
            }
        }
        input
    }
}
