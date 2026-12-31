//! What the console's commands ([`crate::console`]) read of the session;
//! the ones that change the game are in `session/console_acts.rs`.
//! `prid`'s pick is the console's own, not saved.

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use sky_runtime::{CREATED_PLUGIN, Runtime};

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::console::{self, Line};
use crate::travel::SpaceKey;

type Reply = Result<String, String>;

impl<A: AudioOut> Session<A> {
    /// Runs one console line and returns what it answers.
    pub fn console(&mut self, line: &str) -> String {
        self.console_checked(line).unwrap_or_else(|refused| refused)
    }

    /// As [`Session::console`], with a refused line (unknown, a bad
    /// argument, not done yet) told apart: the same words, as an `Err`.
    pub fn console_checked(&mut self, line: &str) -> Result<String, String> {
        if line.len() > console::MAX_LINE {
            return Err("the line is too long".into());
        }
        self.record_console(line);
        self.console_run(line)
    }

    /// As [`Session::console_checked`], for a line a replay has no need
    /// of: what is typed in the window is replayed by its keys.
    pub(super) fn console_run(&mut self, line: &str) -> Result<String, String> {
        if line.len() > console::MAX_LINE {
            return Err("the line is too long".into());
        }
        let typed = line;
        let Some(line) = console::parse(line) else {
            return Ok(String::new());
        };
        let name = console::COMMANDS
            .iter()
            .find(|(names, ..)| names.contains(&line.command.as_str()))
            .map(|(names, ..)| names[0]);
        let Some(name) = name else {
            return Err(if console::NOT_DONE.contains(&line.command.as_str()) {
                format!("{}: not done yet", line.command)
            } else {
                format!("unknown command: {}", line.command)
            });
        };
        if name == "report" {
            // The words as typed, commas and all.
            let words = typed.trim().split_once(char::is_whitespace);
            let words = words.map_or("", |w| w.1.trim().trim_matches('"'));
            let report = self.report(words).map_err(|e| format!("{name}: {e}"));
            return report.map(|folder| format!("report {folder} is being written"));
        }
        self.run_command(name, &line)
            .map_err(|e| format!("{name}: {e}"))
    }

    fn run_command(&mut self, name: &str, line: &Line) -> Reply {
        if name == "help" {
            return Ok(console::help());
        }
        if self.runtime().is_none() {
            return Err("the scripts are not running yet".into());
        }
        let arg = |i: usize| {
            line.args
                .get(i)
                .map(String::as_str)
                .ok_or_else(|| "too few arguments".to_owned())
        };
        match name {
            "state" => Ok(self.console_state()),
            "near" => self.console_near(&line.args),
            "frames" => self.console_frames(line.args.first().map(String::as_str)),
            "slowdisk" => self.console_slow_disk(arg(0)?),
            "tgm" | "tcl" => self.console_toggle(name, line.target.as_deref()),
            "setstage" => self.console_set_stage(arg(0)?, arg(1)?),
            "coc" => self.console_coc(arg(0)?),
            "set" => {
                if !arg(1)?.eq_ignore_ascii_case("to") {
                    return Err("it is set <global> to <value>".into());
                }
                self.console_set(arg(0)?, arg(2)?)
            }
            "lookat" => self.console_look_at(arg(0)?),
            "tfc" => self.console_tfc(line.args.first().map(String::as_str)),
            "cam" => self.console_cam(&line.args),
            // The line's own reference is who strikes.
            "strike" => {
                let by = line.target.as_deref().unwrap_or("player");
                self.console_strike(by, arg(0)?, arg(1)?)
            }
            // As `strike`, the line's own reference is who kills.
            "killmove" => {
                let by = line.target.as_deref().unwrap_or("player");
                let words = line.args.get(1..).unwrap_or_default();
                self.console_killmove(by, arg(0)?, words)
            }
            "ai" => self.console_ai(arg(0)?),
            "fw" => self.console_weather(arg(0)?, line.args.get(1).map(String::as_str)),
            "prid" => {
                let r = self.console_ref(arg(0)?)?;
                self.play.console_selected = Some(r);
                Ok(format!("selected {}", self.describe(r)))
            }
            "getstage" | "sqs" | "sqv" => {
                let quest = self.console_quest(arg(0)?)?;
                match name {
                    "getstage" => {
                        let q = self.rt()?.quest(quest).ok_or("not a quest")?;
                        Ok(format!("GetStage >> {}", q.stage))
                    }
                    "sqs" => self.console_stages(quest),
                    _ => {
                        let vars = self.rt()?.quest_variables(quest);
                        let lines: Vec<String> = vars
                            .iter()
                            .map(|(script, var, value)| format!("{script}.{var} = {value}"))
                            .collect();
                        Ok(match lines.is_empty() {
                            true => "no script variables".into(),
                            false => lines.join("\n"),
                        })
                    }
                }
            }
            _ => {
                let r = match &line.target {
                    Some(word) => self.console_ref(word)?,
                    None => self
                        .play
                        .console_selected
                        .ok_or("no reference picked (player.command, or prid)")?,
                };
                self.console_on(r, name, line)
            }
        }
    }

    /// The commands about one reference.
    fn console_on(&mut self, r: GlobalFormId, name: &str, line: &Line) -> Reply {
        let arg = |i: usize| {
            line.args
                .get(i)
                .map(String::as_str)
                .ok_or_else(|| "too few arguments".to_owned())
        };
        match name {
            "getpos" => {
                let axis = match arg(0)?.to_ascii_lowercase().as_str() {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    other => return Err(format!("no axis {other}")),
                };
                let at = self.rt()?.position(r).ok_or("not a placed reference")?;
                Ok(format!("GetPos >> {:.2}", at[axis]))
            }
            "getav" => {
                let av = sky_runtime::actor_values::canonical(arg(0)?);
                if !sky_runtime::actor_values::is_name(&av) {
                    return Err(format!("no actor value {av}"));
                }
                let now = self.rt()?.actor_value(r, &av).ok_or("not an actor")?;
                Ok(format!("{av} >> {now:.2}"))
            }
            "showinventory" => self.console_inventory(r),
            "setangle" => self.console_set_angle(r, arg(0)?, arg(1)?),
            "activate" => {
                // The original's second word (RunOnActivateBlock, CK wiki
                // "Activate") is not done: `OnActivate` always runs.
                if line.args.len() > 1 {
                    return Err("only the activator is taken: OnActivate always runs".into());
                }
                self.console_activate(r, line.args.first().map(String::as_str))
            }
            _ => self.console_act(r, name, line),
        }
    }

    pub(super) fn rt(&mut self) -> Result<&mut Runtime, String> {
        self.runtime_mut()
            .ok_or_else(|| "the scripts are not running yet".into())
    }

    /// The form a typed id stands for, through the load order.
    pub(super) fn id_form(&mut self, raw: u32) -> Option<GlobalFormId> {
        if raw >> 24 == 0xFF {
            return Some(GlobalFormId::new(CREATED_PLUGIN, raw & 0x00FF_FFFF));
        }
        self.runtime_mut()?.form_by_legacy_id(raw)
    }

    pub(super) fn signature(&self, id: GlobalFormId) -> Option<[u8; 4]> {
        Some(self.world.record(id)?.ok()?.signature().0)
    }

    /// A quest, by form id or editor id.
    pub(super) fn console_quest(&mut self, word: &str) -> Result<GlobalFormId, String> {
        let by_id = console::form_number(word).and_then(|raw| self.id_form(raw));
        if let Some(id) = by_id.filter(|&id| self.signature(id) == Some(*b"QUST")) {
            return Ok(id);
        }
        let world = &self.world;
        (world.ids_with_signature(*b"QUST").into_iter())
            .find(|&id| {
                world
                    .edid_of(id)
                    .is_some_and(|e| e.eq_ignore_ascii_case(word))
            })
            .ok_or_else(|| format!("no quest {word}"))
    }

    /// The reference a word names: `player` or a placed reference's id.
    pub(super) fn console_ref(&mut self, word: &str) -> Result<GlobalFormId, String> {
        if word.eq_ignore_ascii_case("player") {
            return Ok(self.rt()?.player());
        }
        let id = console::form_number(word)
            .and_then(|raw| self.id_form(raw))
            .ok_or_else(|| format!("no reference {word}"))?;
        match self.rt()?.placement(id) {
            Some(_) => Ok(id),
            None => Err(format!("{word} is not a reference")),
        }
    }

    /// Refuses what holds no items.
    pub(super) fn holder(&mut self, r: GlobalFormId) -> Result<(), String> {
        let rt = self.rt()?;
        let base = rt.base_of(r);
        let holds = rt.actor_value(r, "health").is_some()
            || base.and_then(|b| self.signature(b)) == Some(*b"CONT");
        match holds {
            true => Ok(()),
            false => Err("it holds no items".into()),
        }
    }

    /// `Name (0001A2B3)`: the name the game shows, or else the editor id.
    pub(super) fn describe(&self, id: GlobalFormId) -> String {
        let base = self.runtime().and_then(|rt| rt.base_of(id)).unwrap_or(id);
        let name = (self.names.as_ref())
            .and_then(|n| n.full(&self.world, base))
            .or_else(|| self.world.edid_of(base))
            .unwrap_or_default();
        let number = match id.plugin_index() == CREATED_PLUGIN {
            true => Some(0xFF00_0000 | id.local_id()),
            false => self.world.load_order().to_legacy(id),
        };
        format!("{name} ({:08X})", number.unwrap_or(id.local_id()))
            .trim_start()
            .to_owned()
    }

    fn console_stages(&mut self, quest: GlobalFormId) -> Reply {
        let def = sky_runtime::quest::QuestDef::load(&self.world, quest)
            .ok()
            .flatten()
            .ok_or("not a quest")?;
        let done = self.rt()?.quest(quest).ok_or("not a quest")?.stages_done;
        let lines: Vec<String> = def
            .stages
            .iter()
            .map(|s| format!("{}: {}", s.index, u8::from(done.contains(&s.index))))
            .collect();
        Ok(lines.join("\n"))
    }

    fn console_inventory(&mut self, r: GlobalFormId) -> Reply {
        self.holder(r)?;
        let inventory = self.rt()?.peek_inventory(r);
        // Only the player's equipment is all in its inventory.
        let worn_by = self.worn_by(r);
        let lines: Vec<String> = inventory
            .items
            .iter()
            .map(|(&item, count)| {
                let worn = match inventory.equipped.contains(&item) || worn_by.contains(&item) {
                    true => ", equipped",
                    false => "",
                };
                format!("{count} - {}{worn}", self.describe(item))
            })
            .collect();
        Ok(match lines.is_empty() {
            true => "nothing".into(),
            false => lines.join("\n"),
        })
    }

    /// `state`: where the game is.
    fn console_state(&self) -> String {
        let Some(rt) = self.runtime() else {
            return "the scripts are not running yet".into();
        };
        let me = rt.player();
        let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        let edid = |id| self.world.edid_of(id).unwrap_or_default();
        let place = match self.travel.current() {
            SpaceKey::Interior(cell) => format!("interior {}", edid(cell)),
            SpaceKey::Exterior(ws) => {
                let (x, y) = sky_world::grid_of(feet.x, feet.y);
                let cell = self.world.exterior_id(ws, x, y).map(edid);
                format!(
                    "worldspace {}, grid {x} {y} {}",
                    edid(ws),
                    cell.unwrap_or_default()
                )
            }
        };
        let facing = (std::f32::consts::FRAC_PI_2 - self.camera.yaw)
            .to_degrees()
            .rem_euclid(360.0);
        let av = |name| {
            let now = rt.actor_value(me, name).unwrap_or(0.0);
            let max = rt.actor_value_max(me, name).unwrap_or(0.0);
            format!("{name} {now:.0}/{max:.0}")
        };
        let hand = |hand: usize| {
            rt.hands_of(me)[hand]
                .or_else(|| rt.equipped_spell(me, hand))
                .map_or_else(|| "nothing".into(), |id| self.describe(id))
        };
        let combat = self.ai.as_ref().is_some_and(|ai| ai.in_combat(rt));
        let weather = match &self.sky {
            Some(_) => (self.weather_view.state.current).map_or_else(|| "none".into(), edid),
            None => "no sky".into(),
        };
        let clock = self.sky.as_ref().map_or(self.clock, |s| s.clock);
        let mut lines = vec![
            format!("frame {}", self.frame),
            format!("place {}", place.trim_end()),
            format!(
                "feet {:.1} {:.1} {:.1}, facing {facing:.0}",
                feet.x, feet.y, feet.z
            ),
            format!("{}, {}, {}", av("health"), av("magicka"), av("stamina")),
            format!(
                "left hand {}, right hand {}",
                hand(HAND_LEFT),
                hand(HAND_RIGHT)
            ),
            format!("crosshair {}", self.console_crosshair()),
            format!("menu {}", self.open_menu()),
            format!("combat {}", if combat { "yes" } else { "no" }),
            format!("weather {weather}"),
            format!(
                "day {:.0}, hour {:.2}",
                self.game_days().floor(),
                clock.hour
            ),
        ];
        if self.free_camera().is_some() {
            lines.push(self.console_camera_line());
        }
        if let Some(shot) = self.killcam_shot() {
            lines.push(format!("killmove camera {shot}"));
        }
        lines.join("\n")
    }

    /// What the crosshair's prompt is about, as of the last frame.
    fn console_crosshair(&self) -> String {
        match (&self.prompt, self.play.prepared_talk) {
            (Some(prompt), Some(id)) => {
                // The HUD's text has markup (a red "Steal").
                let mut markup = false;
                let plain: String = (prompt.chars())
                    .filter(|&c| {
                        let out = markup || c == '<';
                        markup = out && c != '>';
                        !out
                    })
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                format!("{}: {plain}", self.describe(id))
            }
            _ => "nothing".into(),
        }
    }

    pub(super) fn open_menu(&self) -> &'static str {
        let Some(ui) = self.ui.as_ref() else {
            return "none";
        };
        [
            (ui.console_open(), "console"),
            (ui.message_open(), "message box"),
            (ui.journal_open(), "journal"),
            (ui.map_open(), "map"),
            (ui.book_open(), "book"),
            (ui.lockpicking_open(), "lockpicking"),
            (ui.stats_open(), "skills"),
            (ui.level_up_open(), "level up"),
            (ui.race_sex_open(), "race"),
            (ui.training_open(), "training"),
            (ui.sleep_wait_open(), "sleep/wait"),
            (ui.tween_open(), "tween"),
            (ui.open_item_menu().is_some(), "items"),
            (ui.wants_input(), "another menu"),
        ]
        .into_iter()
        .find_map(|(open, name)| open.then_some(name))
        .unwrap_or("none")
    }
}
