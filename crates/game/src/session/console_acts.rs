//! The console's commands that change the game. Each goes through the rule
//! a script or a launch flag already uses, so what it does is saved as the
//! same thing done in play is.

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_runtime::Teleport;
use sky_runtime::actor_values::HitOutcome;
use sky_runtime::inventory::MAX_COUNT;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::combat::console_strike::StrikeWith;
use crate::console::{self, Line};
use crate::crafting::MadeRecords;
use crate::fast_travel::is_a_place;
use sky_world::actors::{ActorRecords, Form};

type Reply = Result<String, String>;

/// What `additem` takes, beside a form list of them.
const ITEMS: [&[u8; 4]; 13] = [
    b"WEAP", b"ARMO", b"AMMO", b"MISC", b"INGR", b"SLGM", b"ALCH", b"SCRL", b"BOOK", b"KEYM",
    b"LIGH", b"APPA", b"LVLI",
];

/// `COCMarkerHeading`, then `XMarkerHeading` and `XMarker` of
/// `Skyrim.esm`.
const COC_MARKER: u32 = 0x32;
const X_MARKERS: [u32; 2] = [0x34, 0x3B];

impl<A: AudioOut> Session<A> {
    /// The commands about one reference that change it.
    pub(super) fn console_act(&mut self, r: GlobalFormId, name: &str, line: &Line) -> Reply {
        let arg = |i: usize| {
            line.args
                .get(i)
                .map(String::as_str)
                .ok_or_else(|| "too few arguments".to_owned())
        };
        match name {
            "additem" => self.console_add_item(r, arg(0)?, arg(1)?),
            "equipitem" => self.console_equip(r, arg(0)?),
            "addspell" => {
                self.actor(r)?;
                let spell = self.console_form(arg(0)?, &[b"SPEL"], "spell")?;
                match self.rt()?.add_spell(r, spell) {
                    true => Ok(format!("added {}", self.describe(spell))),
                    false => Err("it has that spell already".into()),
                }
            }
            "setav" => {
                self.actor(r)?;
                let av = sky_runtime::actor_values::canonical(arg(0)?);
                if !sky_runtime::actor_values::is_name(&av) {
                    return Err(format!("no actor value {av}"));
                }
                let word = arg(1)?;
                let value = word.parse::<f32>().ok().filter(|v| v.is_finite());
                let value = value.ok_or_else(|| format!("{word} is not a number"))?;
                self.rt()?.set_actor_value(r, &av, value);
                Ok(format!("{av} set to {value}"))
            }
            "stagger" => {
                self.actor(r)?;
                if self.rt()?.is_dead(r) {
                    return Err("it is dead already".into());
                }
                let ai = self.ai.as_mut().ok_or("no actors run")?;
                ai.driver.combat.stagger_actor(r);
                Ok(format!("staggered {}", self.describe(r)))
            }
            "kill" => {
                self.actor(r)?;
                if self.rt()?.is_dead(r) {
                    return Err("it is dead already".into());
                }
                self.rt()?.script_kill(r);
                Ok(match self.rt()?.is_dead(r) {
                    true => format!("killed {}", self.describe(r)),
                    false => format!("{} cannot die: it goes down", self.describe(r)),
                })
            }
            "resurrect" => {
                self.actor(r)?;
                // Once the death is under way the last save is on its way.
                if self.turn.is_dead() && r == self.rt()?.player() {
                    return Err("the player is dead: the last save loads".into());
                }
                self.rt()?.resurrect(r);
                Ok(format!("resurrected {}", self.describe(r)))
            }
            "unlock" => {
                let rt = self.rt()?;
                if rt.lock_level_of(r).is_none() {
                    return Err("it is not locked".into());
                }
                rt.set_locked(r, false);
                Ok(format!("unlocked {}", self.describe(r)))
            }
            "moveto" => {
                if r != self.rt()?.player() {
                    return Err("only player.moveto is done".into());
                }
                let to = self.console_ref(arg(0)?)?;
                let offset = match line.args.len() {
                    1 => [0.0; 3],
                    4 => {
                        let mut offset = [0.0; 3];
                        for (o, word) in offset.iter_mut().zip(&line.args[1..]) {
                            *o = word
                                .parse()
                                .map_err(|_| format!("{word} is not a number"))?;
                        }
                        offset
                    }
                    _ => return Err("the offset is x y z".into()),
                };
                self.console_trip(to, offset)?;
                Ok(format!("moving to {}", self.describe(to)))
            }
            _ => Err("not done yet".into()),
        }
    }

    /// `tgm` and `tcl`: the player's (UESP "Skyrim:Console"), off again
    /// after a load.
    pub(super) fn console_toggle(&mut self, name: &str, target: Option<&str>) -> Reply {
        if let Some(word) = target
            && self.console_ref(word)? != self.rt()?.player()
        {
            return Err("only the player's is done".into());
        }
        let on = |on| if on { "on" } else { "off" };
        Ok(if name == "tgm" {
            self.play.god = !self.play.god;
            let god = self.play.god;
            self.rt()?.set_god(god);
            format!("god mode {}", on(god))
        } else {
            self.play.noclip = !self.play.noclip;
            format!("collision {}", on(!self.play.noclip))
        })
    }

    /// `[<attacker>.]strike <ref> <weapon or spell>` (ours): the fight
    /// lands it on `target` to kill ([`crate::combat::console_strike`]).
    pub(super) fn console_strike(&mut self, by: &str, target: &str, with: &str) -> Reply {
        let by = self.console_ref(by)?;
        let target = self.console_ref(target)?;
        if by == target {
            return Err("nobody strikes himself".into());
        }
        let form = self.console_form(with, &[b"WEAP", b"SPEL"], "weapon or spell")?;
        let spot = |s: &mut Self, r: GlobalFormId| {
            let rt = s.rt()?;
            if !rt.is_shown(r) || rt.actor_value(r, "health").is_none() || rt.is_dead(r) {
                return Err(format!("{} is no living actor here", s.describe(r)));
            }
            let (feet, height) = if r == s.rt()?.player() {
                let feet = s.camera.position - Vec3::Z * EYE_HEIGHT;
                (feet, s.rig.player().config().height)
            } else {
                let actor = s.ai.as_ref().and_then(|ai| ai.driver.ai.actor(r));
                let actor = actor.ok_or("the AI does not run it here")?;
                (actor.feet(), actor.capsule().height)
            };
            Ok::<_, String>((r, feet + Vec3::Z * height * 0.6))
        };
        let (from, at) = (spot(self, by)?, spot(self, target)?);
        let me = self.rt()?.player();
        let player = (me, self.camera.position - Vec3::Z * EYE_HEIGHT);
        let signature = self.signature(form);
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return Err("the actors are not running yet".into());
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return Err("the scripts are not running yet".into());
        };
        let with = if signature == Some(*b"SPEL") {
            let item = rt.magic_item(form).filter(|i| i.hostile());
            StrikeWith::Spell(item.ok_or("that spell does no harm")?)
        } else {
            let db = MadeRecords::new(&*self.world, rt, by);
            match db.form(form) {
                Some(Form::Weapon(info)) if info.damage > 0 => StrikeWith::Weapon(form, info),
                _ => return Err("that weapon does no damage".into()),
            }
        };
        let outcome = (ai.driver.combat)
            .console_strike(&ai.driver.ai, rt, player, from, at, with)
            .map_err(str::to_owned)?;
        let came = match outcome {
            HitOutcome::Killed => "killed",
            HitOutcome::BleedingOut => "cannot die: it goes down",
            _ => "lives",
        };
        Ok(format!("struck {}: {came}", self.describe(target)))
    }

    /// `[<attacker>.]killmove <victim> [pa_event] [camera path]`: the
    /// attacker faces the victim and its killmove starts.
    pub(super) fn console_killmove(&mut self, by: &str, target: &str, words: &[String]) -> Reply {
        let by = self.console_ref(by)?;
        let target = self.console_ref(target)?;
        let is_event = |w: &&String| w.to_ascii_lowercase().starts_with("pa_");
        let event = words.iter().find(is_event).map(String::as_str);
        let path = words.iter().find(|w| !is_event(w)).map(String::as_str);
        if words.len() > usize::from(event.is_some()) + usize::from(path.is_some()) {
            return Err("it is killmove <victim> [pa_event] [camera path]".into());
        }
        let me = self.rt()?.player();
        let feet = |s: &mut Self, r: GlobalFormId| {
            let rt = s.rt()?;
            if !rt.is_shown(r) || rt.actor_value(r, "health").is_none() {
                return Err(format!("{} is no actor here", s.describe(r)));
            }
            if r == me {
                return Ok(s.rig.player().feet());
            }
            let actor = s.ai.as_ref().and_then(|ai| ai.driver.ai.actor(r));
            let actor = actor.ok_or_else(|| "the AI does not run it here".to_owned())?;
            Ok::<_, String>(actor.feet())
        };
        let (from, at) = (feet(self, by)?, feet(self, target)?);
        let ahead = at - from;
        let yaw = match ahead.truncate().length_squared() > 1.0 {
            true => ahead.y.atan2(ahead.x),
            false => self.camera.yaw,
        };
        if let Some(p) = path {
            if !self.killcam.has_path(p) {
                return Err(format!("no camera path {p} with shots"));
            }
            if by != me && target != me {
                return Err("the camera films the player's killmoves alone".into());
            }
        }
        if (by == me || target == me) && self.furniture.busy() {
            return Err("the player is on furniture".into());
        }
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return Err("the actors are not running yet".into());
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return Err("the scripts are not running yet".into());
        };
        let event = ai
            .driver
            .console_killmove(rt, (by, from, yaw), target, event)
            .map_err(str::to_owned)?;
        // Only now: a refused line changes nothing.
        if by == me {
            self.camera.yaw = yaw;
        }
        if by == me || target == me {
            self.killcam.force(path);
        }
        Ok(format!("killmove {event} on {}", self.describe(target)))
    }

    /// Refuses what is no actor.
    fn actor(&mut self, r: GlobalFormId) -> Result<(), String> {
        match self.rt()?.actor_value(r, "health") {
            Some(_) => Ok(()),
            None => Err("not an actor".into()),
        }
    }

    /// The record of one of `signatures` a word names, by form id or
    /// editor id (a scan of those records).
    pub(super) fn console_form(
        &mut self,
        word: &str,
        signatures: &[&[u8; 4]],
        kind: &str,
    ) -> Result<GlobalFormId, String> {
        let by_id = console::form_number(word).and_then(|raw| self.id_form(raw));
        if let Some(id) =
            by_id.filter(|&id| self.signature(id).is_some_and(|s| signatures.contains(&&s)))
        {
            return Ok(id);
        }
        let world = &self.world;
        (signatures.iter())
            .flat_map(|&&s| world.ids_with_signature(s))
            .find(|&id| {
                world
                    .edid_of(id)
                    .is_some_and(|e| e.eq_ignore_ascii_case(word))
            })
            .ok_or_else(|| format!("no {kind} {word}"))
    }

    fn console_add_item(&mut self, r: GlobalFormId, item: &str, count: &str) -> Reply {
        self.holder(r)?;
        let mut kinds = ITEMS.to_vec();
        kinds.push(b"FLST");
        let item = self.console_form(item, &kinds, "item")?;
        let count = count.parse::<u32>().ok().filter(|&n| n > 0);
        let count = count.ok_or("the count is a number above 0")?.min(MAX_COUNT);
        // A list's entries that are no item are passed over.
        let forms = match self.signature(item) == Some(*b"FLST") {
            true => self.rt()?.form_list(item).unwrap_or_default(),
            false => vec![item],
        };
        for form in forms {
            if self.signature(form).is_some_and(|s| ITEMS.contains(&&s)) {
                self.rt()?.script_add_item(r, form, count);
            }
        }
        Ok(format!("added {count} of {}", self.describe(item)))
    }

    fn console_equip(&mut self, r: GlobalFormId, item: &str) -> Reply {
        self.actor(r)?;
        let item =
            self.console_form(item, &[b"WEAP", b"ARMO", b"AMMO", b"LIGH"], "item to wear")?;
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return Err("the actors are not running yet".into());
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return Err("the scripts are not running yet".into());
        };
        let db = MadeRecords::new(&*self.world, rt, r);
        crate::inventory::equip_given(&db, rt, r, item).map_err(|e| e.to_string())?;
        if r == rt.player() {
            ai.sync_player_gear(&*self.world, rt);
        }
        Ok(format!("equipped {}", self.describe(item)))
    }

    pub(super) fn console_set_stage(&mut self, quest: &str, stage: &str) -> Reply {
        let quest = self.console_quest(quest)?;
        let stage = stage
            .parse::<i32>()
            .map_err(|_| format!("{stage} is not a stage"))?;
        match self.rt()?.set_stage(quest, stage) {
            true => Ok(format!("stage {stage} set")),
            false => Err(format!("stage {stage} is not there, or is done already")),
        }
    }

    /// `fw`: as a script's `ForceActive`.
    pub(super) fn console_weather(&mut self, word: &str, keep: Option<&str>) -> Reply {
        let keep = match keep {
            None | Some("0") => false,
            Some("1") => true,
            Some(other) => return Err(format!("the flag is 0 or 1, not {other}")),
        };
        let by_edid = self.world.weather_id(word);
        let weather = match by_edid {
            Some(id) => id,
            None => self.console_form(word, &[b"WTHR"], "weather")?,
        };
        let rt = self.rt()?;
        let mut state = rt.weather_state();
        state.force_active(weather, keep);
        rt.set_weather_state(state);
        Ok(format!("weather {}", self.describe(weather)))
    }

    /// `coc`: to the cell's `COCMarkerHeading`, else its most recently
    /// placed `XMarkerHeading` or `XMarker` (CK wiki "CenterOnCell").
    /// TODO(unverified): that the highest form id is the most recently
    /// placed; which of several `COCMarkerHeading`s; what the original
    /// does in a cell with none of the three (refused here).
    pub(super) fn console_coc(&mut self, word: &str) -> Reply {
        let world = &self.world;
        let cell = match world.interior_id(word) {
            Some(id) => id,
            None => self.console_form(word, &[b"CELL"], "cell")?,
        };
        let residents = self.world.cell_residents(cell);
        let rt = self.rt()?;
        let of = |wanted: &[u32]| {
            (residents.iter().copied())
                .filter(|&r| {
                    rt.base_of(r)
                        .is_some_and(|b| b.plugin_index() == 0 && wanted.contains(&b.local_id()))
                })
                .max()
        };
        let marker = of(&[COC_MARKER])
            .or_else(|| of(&X_MARKERS))
            .ok_or("the cell has no marker to arrive at")?;
        self.console_trip(marker, [0.0; 3])?;
        Ok(format!("to {word}"))
    }

    /// Starts the trip to where the reference `to` is, as `MoveTo` on the
    /// player would, refused where fast travel's start is refused.
    fn console_trip(&mut self, to: GlobalFormId, offset: [f32; 3]) -> Result<(), String> {
        self.may_start()
            .map_err(|_| "not now: a trip, a load, a wait or a death is under way")?;
        let rt = self.rt()?;
        let (Some(p), Some(cell)) = (rt.placement(to), rt.parent_cell(to)) else {
            return Err("it is in no cell".into());
        };
        let position: [f32; 3] = std::array::from_fn(|i| p.position[i] + offset[i]);
        if !is_a_place(position, p.angle)
            || crate::doors::destination(&self.world, cell, position).is_none()
        {
            return Err("there is no place there".into());
        }
        self.take_trip(Teleport {
            door: GlobalFormId::NULL,
            destination: cell,
            position,
            rotation: p.angle,
        });
        Ok(())
    }
}
