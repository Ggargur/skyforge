//! The game in play: what the [`Session`](super::Session) holds of the one
//! game being played and no other.

use std::time::Instant;

use sky_loadorder::GlobalFormId;
use sky_runtime::Teleport;

use super::{Session, favor};
use crate::audio::AudioOut;
use crate::player::Act;
use crate::sink::SceneSink;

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
    /// The reference `prid` picked for the console.
    pub(super) console_selected: Option<GlobalFormId>,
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
    /// The player sprints this frame.
    pub(super) sprinting: bool,
    /// Its stamina ran out sprinting: the key is let go before it sprints
    /// again.
    pub(super) winded: bool,
    /// The hours of the fast travel under way.
    pub(super) journey: Option<f64>,
    /// Message box answers the menus have not seen yet (the progression
    /// menus take theirs first, then the crafting menu).
    pub(super) answers: Vec<sky_ui::MessageAnswer>,
    /// Who comes to talk to the player: a walk in the AI and the
    /// runtime's waiting for it ([`Session::drop_greeting`]).
    pub(super) greeting: super::greeting::Greeting,
    pub(super) opening_wanted: bool,
    /// The wait after the death is over: load the last save this frame.
    pub(super) reload_after_death: bool,
    /// The furniture the player's scripts were told it sits on
    /// ([`Session::tell_player_seat`]).
    pub(super) player_seat: Option<GlobalFormId>,
    /// I was pressed: the inventory menu opens.
    pub(super) inventory_request: bool,
    /// P was pressed: the magic menu opens.
    pub(super) magic_request: bool,
    /// The player is put at the bench when its menu opens
    /// ([`Session::use_bench`]).
    pub(super) craft_flag: bool,
    /// Space pressed while walking, until the next physics frame.
    pub(super) jump: bool,
    /// Bounty notices raised before the string tables were read.
    pub(super) held_notices: crate::crime::HeldNotices,
    /// The follower's favour as the host carries it out (`favor`).
    pub(super) favor_run: Option<favor::Run>,
    /// When the activate key was pressed, until handled.
    pub(super) activate: Option<Instant>,
    /// What the console's `activate` did for the player, until the next
    /// frame carries it on.
    pub(super) console_activation: Option<(crate::scripts::Activation, Instant)>,
    /// The console's `tgm` and `tcl`: off again after a load.
    pub(super) god: bool,
    pub(super) noclip: bool,
    /// The console's free camera, while it is out (`console_camera`).
    pub(super) free_camera: Option<super::console_camera::FreeCamera>,
    /// The torch burning in the player's hand (`torch.rs`).
    pub(super) torch: super::torch::HeldTorch,
    /// The others who hold torches (`torch.rs`).
    pub(super) bearers: super::torch::Bearers,
}

impl<A: AudioOut> Session<A> {
    /// Puts down the game being played, for a load: what it holds outside
    /// the Session is given back first, then what is its own goes.
    pub(super) fn leave_game(&mut self, scene: &mut dyn SceneSink) {
        // The one coming to talk, then the conversation and the heads it
        // turned.
        self.drop_greeting();
        self.end_talk(scene);
        self.heads.clear(scene);
        // The old game's torch is not in the loaded one's hand.
        self.put_out_torch(scene);
        self.put_out_bearers(scene);
        self.trap_contacts.clear();
        self.killcam.forget();
        // The dead player's body gets up with the game it lay in.
        self.rig.stand(scene);
        // Its message boxes: one left up would hold the loaded world still.
        if let Some(ui) = self.ui.as_mut() {
            ui.clear_messages();
            // And the quest news of the game left.
            ui.clear_announcements();
        }
        // The item menus (the favourites are the runtime's).
        if self.items.trading_with().is_some()
            && let Some(m) = self
                .ui
                .as_mut()
                .and_then(|ui| ui.item_menu(sky_ui::ItemMenuKind::Container))
        {
            m.close();
        }
        self.items = Default::default();
        self.close_book(scene);
        self.close_race_menu();
        self.help = Default::default();
        self.update_help(0.0);
        // The skills, training and tween menus show the old game's
        // numbers; a confirmation waiting is for its skills.
        self.progression.reset(self.ui.as_mut());
        self.map = Default::default();
        if let Some(ui) = self.ui.as_mut() {
            ui.drop_map();
        }
        // The journal shows the old game's quests.
        self.reset_journal();
        self.quest_markers = Default::default();
        self.forget_rest();
        // The furniture too: the player is not on the old game's chair.
        self.forget_furniture();
        // Nor does the view turn from the old game's seat to the new one's.
        (self.ride_heading, self.ride_eye) = (None, None);
        if self.crafting.take().is_some()
            && let Some(menu) = self.ui.as_mut().and_then(|u| u.crafting())
        {
            menu.close();
        }
        if let Some(l) = self.lockpicking.take() {
            if let (Some(voice), Some(audio)) = (l.tension, self.audio.as_mut()) {
                audio.out.stop(voice, 0.0);
            }
            if let Some(menu) = self.ui.as_mut().and_then(|u| u.lockpicking()) {
                menu.close();
            }
            scene.remove_moving(crate::lockpicking::LOCK_DRAW_KEY);
            scene.remove_moving(crate::lockpicking::PICK_DRAW_KEY);
        }
        if let Some(ui) = self.ui.as_mut()
            && let Some(kind) = ui.open_item_menu()
            && let Some(m) = ui.item_menu(kind)
        {
            m.take_down();
        }
        // The walk of a follower's favour is a detour of its actor in
        // the AI, which the load drops with every actor (`LiveAi::loaded`):
        // nothing of `play.favor_run` is given back here.
        self.restart_recording();
        self.forget_game_in_play();
    }

    /// Drops what the game left behind has of its own in the Session. Every
    /// field is named: a new one does not compile until it has its place
    /// here, or in [`GameInPlay`].
    fn forget_game_in_play(&mut self) {
        let Session {
            // Done here.
            play,
            // Begun anew by `leave_game`.
            recording: _,
            // Forgotten above.
            killcam: _,
            travel,
            turn,
            saves,
            hit_effects,
            water,
            rig,
            screen_blood,
            sneaking,

            // Cleared or given back by the calls in `leave_game`, which
            // comes here last. `heads` and `ui` themselves stay: they hold
            // what is the load order's and the launch's too.
            trap_contacts: _,
            heads: _,
            ui: _,
            talk: _,
            scripted: _,
            face_keys: _,
            items: _,
            help: _,
            map: _,
            quest_markers: _,
            ride_heading: _,
            ride_eye: _,
            reading: _,
            race_menu: _,
            progression: _,
            journal: _,
            rest: _,
            furniture: _,
            crafting: _,
            lockpicking: _,

            // Seen to by `apply_load`, in its order round `load_runtime`;
            // `covered` and `menu_load` are the load's own.
            scripts: _,
            ai: _,
            audio: _,
            clock: _,
            launch_time_scale: _,
            sky: _,
            sky_left: _,
            weather_view: _,
            camera: _,
            covered: _,
            menu_load: _,

            // Seen to by the arrival the load ends in (`arrive`), all but
            // the first two only when the space changes. A save without a
            // player, or of a space that cannot be shown, ends in no
            // arrival: these then stay with the space still shown.
            auto_doors: _,
            loading: _,
            lighting: _,
            clear: _,
            sky_assets: _,
            sky_loaded: _,
            sky_ws: _,
            grid_logged: _,
            failures_logged_cells: _,

            // Of the launch or the run: the world and its files, settings,
            // workers, caches of the load order, counters and timing logs.
            world: _,
            vfs: _,
            started: _,
            threads: _,
            stream_config: _,
            cell: _,
            nif_water: _,
            first: _,
            frame: _,
            anim_clock: _,
            menu_clock: _,
            paused_by_host: _,
            line_pause: _,
            player_lines: _,
            tick_times: _,
            quit: _,
            main_menu_asked: _,
            settings: _,
            difficulty: _,
            camera_settings: _,
            ui_config: _,
            audio_start: _,
            ai_on: _,
            ai_perf: _,
            held_timeouts: _,
            trip: _,
            travel_failures_logged: _,
            all_resident: _,
            journeys: _,
            travel_flag: _,
            act_target: _,
            stealth_words: _,
            critical_words: _,
            sound_sliders: _,
            crime_texts: _,
            impacts: _,
            emitters: _,
            names: _,
            marker_rules: _,
            discovered_text: _,
            pending_names: _,
            skies: _,
            favor_limits: _,
            rest_date: _,
            craft_texts: _,
            lock_texts: _,
            lock_models: _,
            lock_random: _,
            sky_models: _,
            book_texts: _,
            book_art: _,

            // The player's hands and view.
            input: _,
            binds: _,
            keys: _,
            controls: _,
            cursor: _,
            name_opener: _,
            torch: _,
            // A load has every finder go on with its package.
            searches,
            view: _,
            walk_toggle: _,

            // What the scene, the HUD or the AI hold now, or what is made
            // again as the frames go: not to be cleared without telling the
            // other side.
            help_shown: _,
            notice: _,
            prompt: _,
            prompt_view: _,
            scene_held: _,
            ambient_clock: _,
            had_controls: _,
            player_body: _,
            carts: _,
            strides: _,
            spell_lights: _,
            selector: _,
            light_time: _,
            lod: _,
            constellation: _,
            sky_menu: _,
            sky_menu_was_open: _,
        } = self;
        *play = GameInPlay::default();
        // Spaces prefetched or just left hold bodies picked for it.
        travel.discard_staged();
        turn.save_loading();
        // A death's wait and the older saves to try after it.
        saves.after_death = None;
        saves.death_older = None;
        // A save still waiting for its picture is of this game. Of the rest
        // of `saves`, a load ends nothing: a save waiting to be written is
        // still written.
        saves.shutters.clear();
        // Its blood and sprays go.
        hit_effects.clear();
        searches.clear();
        water.forget();
        rig.forget_fall();
        screen_blood.blood.clear();
        // A save keeps no crouch: up at once, the HUD's eye with it, or
        // the screen would tell of what the load made it forget.
        *sneaking = false;
    }
}
