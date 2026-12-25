//! The skills menu (`interface/statsmenu.swf`): the ring of the eighteen
//! skills, the player's level, meters and perk points, and a skill's perk
//! tree.
//!
//! The movie's names are its own. Its root clip `StatsMenuBaseInstance`
//! is a `StatsMenu`; `_root.InitExtensions()` registers its
//! `GameDelegate` callbacks:
//!
//! - `SetStatsMode(abStats, perkCount)`: the skills view or the level-up
//!   view, and the perk points shown.
//! - `SetPlayerInfo(name, level, levelPercent, race, magicka, max, colour,
//!   health, max, colour, stamina, max, colour)`.
//! - `UpdateSkillList(capitalize)`: draws the ring from the static
//!   `StatsMenu.SkillStatsA`, five values per skill (level, name, percent
//!   to the next level, colour, legendary count) in the movie's order
//!   ([`RING`]).
//! - `SetDirection(angle)`: turns the ring, 20 degrees a skill.
//! - `SetDescriptionCard(perkMode, name, percent, description,
//!   requirements, skillLevel, skill, legendary)`.
//! - `UpdatePerkText(show)`: places the perk names from the static
//!   `StatsMenu.PerkNamesA`, three values per perk (name, x and y from 0
//!   to 1 across a 1280 by 720 stage); called every frame, as it animates.
//!
//! The constellations (stars and the lines between them) are a 3D scene
//! the game draws behind the movie (`sky_game::constellation`); it tells
//! the menu where each star shows ([`StatsMenu::set_sky_places`]), for the
//! perk names and the mouse. Without the sky's models the open tree is
//! drawn into the movie with the drawing API, flat.
//!
//! The root timeline starts at `FadedOut`; opening plays `FadeIn`.
//!
//! The movie reads no keys: left and right turn the ring or move between
//! perks, up and Enter open the tree or take the selected perk, Escape
//! and down step back.
//!
//! # The mouse
//!
//! The movie answers the mouse with nothing to the game (it was tried
//! across the ring), so the menu decides, from where the pointer is over
//! the window (a share of its width and height, as the movie's own
//! layout is: the ring's names stand on one row at 67% down, the
//! faced skill at the middle and the others 230 stage pixels of 1280 off,
//! then 140 apart; the perk names are put the same way):
//!
//! - On the ring, a click on another skill's name turns to it; a click on
//!   the faced skill's name opens its tree. So does the sky above the
//!   names (UESP, "Skyrim:Leveling": one goes through the skills "by
//!   clicking with your mouse"): a click among a neighbour's stars turns
//!   to it, one among the faced skill's opens its tree.
//!   TODO(unverified): the areas the original takes for each.
//! - In a tree, the pointer over a star selects it (as the arrows do, and
//!   the card shows it), a click on a star asks to take its perk (as Enter
//!   does on the selected one; the game asks Yes or No first, UESP's same
//!   page) and a click on the skill's name leaves the tree (as Escape
//!   does).
//!
//! A click is a press and a release on the same place. The camera goes
//! before the star a key or a click chose; a star the pointer only passes
//! over is selected without it, or the sky would move under the pointer.
//! The arrows step over the tree seen from the front, so they also reach
//! the stars behind the camera. `TODO(unverified)`: whether the original
//! selects a star by hover or by a click, and when its camera follows.
//!
//! # Sources
//!
//! `interface/statsmenu.swf` of the game's data: the names, and where
//! the ring's names stand (the movie's own table of places), as the
//! file and the running movie give them; whether its code was read when
//! the module was written is not recorded. Its compiled ActionScript
//! was read and compared with this module (docs/clean-room.md, "The
//! interface movies"); nothing of the movie's code is here.

use crate::menu::{Menu, UiKey, UiMouse, Value};

/// The movie.
pub const PATH: &str = "interface/statsmenu.swf";

const ROOT: &str = "_root.StatsMenuBaseInstance";
/// The clip the stars are drawn into.
const SKY: &str = "_root.StatsMenuBaseInstance.SkyforgeConstellation";
/// The stage the movie places perk names on.
const STAGE: (f64, f64) = (1280.0, 720.0);
/// Degrees the ring turns per skill (`StatsMenu.SKILL_ANGLE`).
const SKILL_ANGLE: f64 = 20.0;
/// The colour of a skill's level on the ring (no fortify or damage).
const LEVEL_COLOUR: &str = "#FFFFFF";
/// Perk names the movie shows at most (`MaxPerkNamesDisplayed`).
const MAX_PERKS: usize = 64;
/// The row the ring's skill names stand on (a share of the window's
/// height: 482 of 720 on the movie's stage) and how far from it a click
/// still is on them.
const RING_ROW: f32 = 482.0 / 720.0;
const RING_ROW_HEIGHT: f32 = 0.05;
/// The nearest names stand this far off the middle (230 of 1280) and the
/// rest this far from each other (140), as shares of the window's width.
const RING_FIRST: f32 = 230.0 / 1280.0;
const RING_STEP: f32 = 140.0 / 1280.0;
/// The sky a click can turn or open: from under the top bar (a share of
/// the window's height) down to the row of names.
const SKY_TOP: f32 = 0.12;
/// Where the stars of one tree show: a share of the window, `None` for
/// one out of it.
pub type Places = Vec<Option<(f32, f32)>>;
/// Names to a side that fit the window.
const RING_REACH: i32 = 4;
/// How far a star's pointer reach is, as a share of the window's height.
const STAR_REACH: f32 = 0.04;
/// How far the pointer may move between press and release and still
/// click, as a share of the window.
const CLICK_SLACK: f32 = 0.01;

/// The skills in the order the sky has them, as actor value names: the
/// skill at place `i` is the one whose constellation stands on the sky's
/// ring slot `i` (`cImage00` to `cImage17`, read off each picture's part
/// of `intconstellationimages.dds`). The movie takes the ring in whatever
/// order `StatsMenu.SkillStatsA` has it, so it is given this one: a step
/// to the right is one slot to the right. The warriors' six, the thieves'
/// and the mages' each stand together. `TODO(unverified)`: that the
/// original hands the movie this order, and that it opens on the first of
/// it (Enchanting) the first time.
pub const RING: [&str; 18] = [
    "enchanting",
    "smithing",
    "heavyarmor",
    "block",
    "twohanded",
    "onehanded",
    "marksman",
    "lightarmor",
    "sneak",
    "lockpicking",
    "pickpocket",
    "speechcraft",
    "alchemy",
    "illusion",
    "conjuration",
    "destruction",
    "restoration",
    "alteration",
];

/// One skill on the ring.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatsSkill {
    pub name: String,
    pub level: f32,
    /// Toward the next level, 0 to 1.
    pub progress: f32,
    pub description: String,
    /// How many times the skill was made legendary.
    pub legendary: u8,
}

/// The player, for the bottom bar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatsPlayer {
    pub name: String,
    pub race: String,
    pub level: u16,
    /// Toward the next level, 0 to 1.
    pub progress: f32,
    pub perk_points: u32,
    /// Current and maximum.
    pub health: (f32, f32),
    pub magicka: (f32, f32),
    pub stamina: (f32, f32),
}

/// One perk of the tree shown.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatsPerk {
    /// The tree node (the `AVIF` index) it stands for.
    pub node: u32,
    pub name: String,
    pub description: String,
    /// What the next rank asks for, as shown on the card.
    pub requirements: String,
    /// Position: x to the right, y up the tree, any scale.
    pub position: (f32, f32),
    /// Ranks taken and ranks there are.
    pub ranks: (u8, u8),
    /// The next rank may be taken now.
    pub open: bool,
    /// The perks (indices into the list) that lead to this one; none for
    /// one that hangs from the root.
    pub parents: Vec<usize>,
}

/// What the player did in the menu.
#[derive(Debug, Clone, PartialEq)]
pub enum StatsEvent {
    /// A skill's tree is shown: the game sends its perks
    /// ([`StatsMenu::set_perks`]).
    ShowTree(&'static str),
    /// The player takes the next rank of `node` in `skill`'s tree.
    TakePerk {
        skill: &'static str,
        node: u32,
    },
    /// Space on a skill at 100: the player asks to make `skill`
    /// legendary. The game asks for confirmation, then does it and sends
    /// the ring and the bottom bar again.
    MakeLegendary(&'static str),
    Closed,
}

/// The skills menu.
pub struct StatsMenu {
    menu: Menu,
    open: bool,
    initialized: bool,
    skills: Vec<StatsSkill>,
    player: StatsPlayer,
    /// The skill (ring index) faced.
    skill: usize,
    /// The tree shown, and the perk selected in it.
    tree: Option<Vec<StatsPerk>>,
    selected: usize,
    /// The perk the camera stands before.
    focus: usize,
    /// Where the open tree's stars show, and every tree's by ring slot.
    places: Places,
    sky: Vec<Places>,
    events: Vec<StatsEvent>,
    drawn: Option<std::time::Instant>,
    /// Draw the stars and lines into the movie (without a 3D sky).
    flat_sky: bool,
    /// Where the mouse button went down, as a share of the window, until
    /// it is released.
    pressed: Option<(f32, f32)>,
}

impl StatsMenu {
    pub fn new(menu: Menu) -> StatsMenu {
        StatsMenu {
            menu,
            open: false,
            initialized: false,
            skills: Vec::new(),
            player: StatsPlayer::default(),
            skill: 0,
            tree: None,
            selected: 0,
            focus: 0,
            places: Vec::new(),
            sky: Vec::new(),
            events: Vec::new(),
            drawn: None,
            flat_sky: true,
            pressed: None,
        }
    }

    /// Whether the stars and their lines are drawn into the movie (the
    /// default). The game turns it off when it draws the 3D sky behind
    /// the menu (`sky_game::constellation`).
    pub fn set_flat_sky(&mut self, on: bool) {
        if self.flat_sky && !on {
            self.clear_sky();
        }
        self.flat_sky = on;
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Runs the menu on another movie; an open menu opens again on it.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
        if self.open {
            let (player, skills) = (self.player.clone(), self.skills.clone());
            self.open(player, skills);
        }
        old
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The skill faced (its actor value name).
    pub fn skill(&self) -> &'static str {
        RING[self.skill.min(RING.len() - 1)]
    }

    /// The skill faced, as its place in [`RING`].
    pub fn skill_index(&self) -> usize {
        self.skill.min(RING.len() - 1)
    }

    /// The place of the perk selected in [`StatsMenu::tree`].
    pub fn selected_index(&self) -> Option<usize> {
        self.tree.as_ref().and(Some(self.selected))
    }

    /// The place of the perk the camera stands before.
    pub fn focus_index(&self) -> Option<usize> {
        self.tree.as_ref().and(Some(self.focus))
    }

    /// Where the 3D sky shows the stars of every tree, by ring slot (the
    /// open tree's in the order of its perks); called every frame.
    pub fn set_sky_places(&mut self, mut sky: Vec<Places>) {
        let Some(n) = self.tree.as_ref().map(Vec::len) else {
            self.sky = sky;
            return;
        };
        let mut places = std::mem::take(sky.get_mut(self.skill).unwrap_or(&mut Vec::new()));
        places.resize(n, None);
        if places != self.places {
            self.places = places;
            self.send_names();
        }
    }

    /// Puts the perk names where their stars show, off the stage for one
    /// that does not.
    fn send_names(&mut self) {
        let Some(perks) = &self.tree else {
            return;
        };
        // The sky's places are of the window, the flat stars' of the stage
        // already.
        let visible = (!self.flat_sky).then(|| self.menu.visible());
        let mut names = Vec::with_capacity(perks.len() * 3);
        for (p, at) in perks.iter().zip(&self.places) {
            let (x, y) = at.map_or((-1.0, -1.0), |at| stage_share(visible, at));
            names.extend([
                Value::String(p.name.clone()),
                Value::Number(x),
                Value::Number(y),
            ]);
        }
        self.menu
            .set("_global.StatsMenu.PerkNamesA", Value::List(names));
    }

    /// The tree shown, if one is.
    pub fn tree(&self) -> Option<&[StatsPerk]> {
        self.tree.as_deref()
    }

    /// The perk selected in the tree shown.
    pub fn selected(&self) -> Option<&StatsPerk> {
        self.tree.as_ref()?.get(self.selected)
    }

    /// Shows the menu: `skills` in [`RING`] order.
    pub fn open(&mut self, player: StatsPlayer, skills: Vec<StatsSkill>) {
        if !self.initialized {
            self.menu.invoke("_root.InitExtensions", &[]);
            // This game makes skills legendary: the movie shows the
            // button for a skill at 100.
            self.menu.delegate("ShowLegendaryButtonHint", &[]);
            self.initialized = true;
        }
        self.open = true;
        self.drawn = None;
        self.tree = None;
        self.sky.clear();
        self.pressed = None;
        self.menu.set(&format!("{ROOT}._visible"), true.into());
        // The root timeline starts faded out; its `FadeIn` plays the menu
        // in (and calls `SetFadedIn` at its end).
        self.menu
            .invoke("_root.gotoAndPlay", &[Value::String("FadeIn".into())]);
        self.set_player(player);
        self.set_skills(skills);
        self.face(self.skill);
    }

    pub fn close(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.tree = None;
        self.sky.clear();
        self.pressed = None;
        self.clear_sky();
        self.menu
            .invoke("_root.gotoAndStop", &[Value::String("FadedOut".into())]);
        self.events.push(StatsEvent::Closed);
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<StatsEvent> {
        std::mem::take(&mut self.events)
    }

    /// The bottom bar: name, level, meters and perk points.
    pub fn set_player(&mut self, p: StatsPlayer) {
        self.menu.delegate(
            "SetStatsMode",
            &[Value::Bool(true), Value::Number(f64::from(p.perk_points))],
        );
        self.menu
            .delegate("SetPerkCount", &[Value::Number(f64::from(p.perk_points))]);
        let n = |v: f32| Value::Number(f64::from(v));
        let mut args = vec![
            Value::String(p.name.clone()),
            Value::Number(f64::from(p.level)),
            n(percent(p.progress)),
            Value::String(p.race.clone()),
        ];
        for (cur, max) in [p.magicka, p.health, p.stamina] {
            args.extend([n(cur), n(max), Value::Undefined]);
        }
        self.menu.delegate("SetPlayerInfo", &args);
        self.player = p;
    }

    /// The ring: `skills` in [`RING`] order.
    pub fn set_skills(&mut self, skills: Vec<StatsSkill>) {
        let mut stats = Vec::with_capacity(skills.len() * 5);
        for s in skills.iter().take(RING.len()) {
            stats.extend([
                Value::Number(f64::from(s.level.floor())),
                Value::String(s.name.clone()),
                Value::Number(f64::from(percent(s.progress))),
                // The level's colour in the label's `<font>`.
                Value::String(LEVEL_COLOUR.into()),
                Value::Number(f64::from(s.legendary)),
            ]);
        }
        self.menu
            .set("_global.StatsMenu.SkillStatsA", Value::List(stats));
        self.menu.delegate("UpdateSkillList", &[Value::Bool(true)]);
        self.skills = skills;
        // Filling the ring puts every skill aside; turning it places them.
        if self.open {
            self.menu.delegate(
                "SetDirection",
                &[Value::Number(self.skill as f64 * SKILL_ANGLE)],
            );
            if self.tree.is_none() {
                self.describe_skill();
            }
        }
    }

    /// The tree of the skill faced, after [`StatsEvent::ShowTree`] (or
    /// again after a perk is taken). The selection stays on the same node.
    pub fn set_perks(&mut self, perks: Vec<StatsPerk>) {
        let node = self.selected().map(|p| p.node);
        let focus = self
            .tree
            .as_ref()
            .and_then(|t| Some(t.get(self.focus)?.node));
        let mut perks = perks;
        perks.truncate(MAX_PERKS);
        layout(&mut perks);
        self.selected = node
            .and_then(|n| perks.iter().position(|p| p.node == n))
            .or_else(|| perks.iter().position(|p| p.parents.is_empty()))
            .unwrap_or(0);
        self.focus = focus
            .and_then(|n| perks.iter().position(|p| p.node == n))
            .unwrap_or(self.selected);
        // The 3D sky says where its stars are on the next frame.
        let flat = self.flat_sky;
        self.places = perks.iter().map(|p| flat.then_some(p.position)).collect();
        self.tree = Some(perks);
        self.send_names();
        self.draw_sky();
        self.describe_perk();
    }

    /// Runs the movie; once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if !self.open {
            return;
        }
        if self.tree.is_some() {
            self.menu
                .invoke(&format!("{ROOT}.UpdatePerkText"), &[Value::Bool(true)]);
        }
        self.menu.advance(dt);
        // The movie calls the game only for sounds.
        self.menu.take_calls();
    }

    /// Draws the menu at most at the movie's frame rate.
    pub fn render(&mut self) {
        if !self.open {
            return;
        }
        let interval = std::time::Duration::from_secs_f64(1.0 / self.menu.frame_rate().max(1.0));
        if self.drawn.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.drawn = Some(std::time::Instant::now());
        self.menu.render();
    }

    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open {
            return;
        }
        self.menu.key(key, down);
        if !down {
            return;
        }
        match (self.tree.is_some(), key) {
            (false, UiKey::Escape | UiKey::Tab) => self.close(),
            (false, UiKey::Left) => self.face((self.skill + RING.len() - 1) % RING.len()),
            (false, UiKey::Right) => self.face((self.skill + 1) % RING.len()),
            (false, UiKey::Up | UiKey::Enter | UiKey::Letter('e')) => {
                self.events.push(StatsEvent::ShowTree(self.skill()));
            }
            // The movie's button for it reads Space.
            (false, UiKey::Space)
                if self
                    .skills
                    .get(self.skill)
                    .is_some_and(|s| s.level.floor() >= 100.0) =>
            {
                self.events.push(StatsEvent::MakeLegendary(self.skill()));
            }
            (true, UiKey::Escape | UiKey::Tab) => self.leave_tree(),
            (true, UiKey::Enter | UiKey::Letter('e')) => self.take_selected(),
            (true, UiKey::Left) => {
                self.step((-1.0, 0.0));
            }
            (true, UiKey::Right) => {
                self.step((1.0, 0.0));
            }
            (true, UiKey::Up) => {
                self.step((0.0, 1.0));
            }
            (true, UiKey::Down) if !self.step((0.0, -1.0)) => self.leave_tree(),
            _ => {}
        }
    }

    /// The mouse, for the movie and then for the menu's own rules
    /// ([module](self)).
    pub fn mouse(&mut self, m: UiMouse) {
        if !self.open {
            return;
        }
        // The wheel does nothing here.
        if let UiMouse::Wheel { .. } = m {
            return;
        }
        self.menu.mouse(m);
        self.menu.take_calls();
        let (w, h) = self.menu.size();
        let share = |x: f64, y: f64| {
            (
                (x / f64::from(w.max(1))) as f32,
                (y / f64::from(h.max(1))) as f32,
            )
        };
        match m {
            UiMouse::Move { x, y } => {
                let (x, y) = share(x, y);
                if let Some(i) = self.star_at((x, y)) {
                    self.select(i);
                }
            }
            UiMouse::Down { x, y } => self.pressed = Some(share(x, y)),
            UiMouse::Up { x, y } => {
                let at = share(x, y);
                // The same place (a drag is not a click).
                if let Some(down) = self.pressed.take()
                    && (down.0 - at.0).abs() < CLICK_SLACK
                    && (down.1 - at.1).abs() < CLICK_SLACK
                {
                    self.click(at);
                }
            }
            UiMouse::Wheel { .. } => {}
        }
    }

    /// A click at `at` (a share of the window).
    fn click(&mut self, at: (f32, f32)) {
        let on_names = (at.1 - RING_ROW).abs() < RING_ROW_HEIGHT;
        if self.tree.is_none() {
            let offset = if on_names {
                ring_offset(at.0)
            } else if at.1 > SKY_TOP
                && at.1 < RING_ROW
                && let Some(skill) = self.constellation_at(at)
            {
                skill as i32 - self.skill as i32
            } else {
                return;
            };
            match offset {
                0 => self.events.push(StatsEvent::ShowTree(self.skill())),
                d => {
                    let n = RING.len() as i32;
                    self.face((self.skill as i32 + d).rem_euclid(n) as usize);
                }
            }
        } else if let Some(i) = self.star_at(at) {
            self.select(i);
            self.focus = i;
            self.take_selected();
        } else if on_names && ring_offset(at.0) == 0 {
            self.leave_tree();
        }
    }

    /// The star the pointer is on: the nearest within [`STAR_REACH`] (a
    /// share of the window's height).
    fn star_at(&self, at: (f32, f32)) -> Option<usize> {
        self.tree.as_ref()?;
        let (i, d) = nearest_shown(&self.places, at, self.aspect())?;
        (d <= STAR_REACH).then_some(i)
    }

    /// The skill whose constellation is at `at`: one whose stars are around
    /// it, the one with the nearest star when several are.
    fn constellation_at(&self, at: (f32, f32)) -> Option<usize> {
        let aspect = self.aspect();
        let (rx, ry) = (STAR_REACH / aspect, STAR_REACH);
        self.sky
            .iter()
            .enumerate()
            .take(RING.len())
            .filter(|(_, places)| {
                let around =
                    |f: &dyn Fn((f32, f32)) -> bool| places.iter().flatten().any(|&p| f(p));
                around(&|p| p.0 - rx <= at.0)
                    && around(&|p| p.0 + rx >= at.0)
                    && around(&|p| p.1 - ry <= at.1)
                    && around(&|p| p.1 + ry >= at.1)
            })
            .filter_map(|(skill, places)| Some((skill, nearest_shown(places, at, aspect)?.1)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(skill, _)| skill)
    }

    fn aspect(&self) -> f32 {
        let (w, h) = self.menu.size();
        w.max(1) as f32 / h.max(1) as f32
    }

    /// Selects the perk `i` of the tree shown.
    fn select(&mut self, i: usize) {
        if self.tree.as_ref().is_some_and(|t| i < t.len()) && i != self.selected {
            self.selected = i;
            self.draw_sky();
            self.describe_perk();
        }
    }

    /// Asks the game to take the perk selected.
    fn take_selected(&mut self) {
        if let Some(p) = self.selected() {
            let node = p.node;
            self.events.push(StatsEvent::TakePerk {
                skill: self.skill(),
                node,
            });
        }
    }

    /// Faces skill `index` of the ring.
    fn face(&mut self, index: usize) {
        self.skill = index.min(RING.len() - 1);
        self.menu.delegate(
            "SetDirection",
            &[Value::Number(self.skill as f64 * SKILL_ANGLE)],
        );
        self.describe_skill();
    }

    fn leave_tree(&mut self) {
        self.tree = None;
        self.clear_sky();
        self.menu
            .set("_global.StatsMenu.PerkNamesA", Value::List(Vec::new()));
        self.menu
            .invoke(&format!("{ROOT}.UpdatePerkText"), &[Value::Bool(false)]);
        self.describe_skill();
    }

    fn describe_skill(&mut self) {
        let Some(s) = self.skills.get(self.skill) else {
            return;
        };
        let args = [
            Value::Bool(false),
            Value::String(s.name.clone()),
            Value::Number(f64::from(percent(s.progress))),
            Value::String(s.description.clone()),
            Value::String(String::new()),
            Value::Number(f64::from(s.level.floor())),
            Value::String(s.name.clone()),
            Value::Number(f64::from(s.legendary)),
        ];
        self.menu.delegate("SetDescriptionCard", &args);
        self.show_perk_count();
    }

    /// The line under the card: the Legendary button for a skill at 100
    /// on the ring (the movie shows it when told, and leaves it until
    /// the next perk count), else the perk points.
    fn show_perk_count(&mut self) {
        let legendary = self.tree.is_none()
            && self
                .skills
                .get(self.skill)
                .is_some_and(|s| s.level.floor() >= 100.0);
        if legendary {
            self.menu.delegate("ShowLegendaryButtonHint", &[]);
        } else {
            self.menu.delegate(
                "SetPerkCount",
                &[Value::Number(f64::from(self.player.perk_points))],
            );
        }
    }

    fn describe_perk(&mut self) {
        let Some(p) = self.selected().cloned() else {
            return;
        };
        let name = if p.ranks.1 > 1 {
            format!("{} ({}/{})", p.name, p.ranks.0, p.ranks.1)
        } else {
            p.name.clone()
        };
        let args = [
            Value::Bool(true),
            Value::String(name),
            Value::Number(0.0),
            Value::String(p.description.clone()),
            Value::String(p.requirements.clone()),
            Value::Number(0.0),
            Value::String(String::new()),
            Value::Number(0.0),
        ];
        self.menu.delegate("SetDescriptionCard", &args);
        self.show_perk_count();
    }

    /// Moves the selection to the nearest perk in direction `dir`; false
    /// when there is none.
    fn step(&mut self, dir: (f32, f32)) -> bool {
        let Some(perks) = &self.tree else {
            return false;
        };
        let Some(at) = perks.get(self.selected).map(|p| p.position) else {
            return false;
        };
        let best = nearest(perks, at, dir);
        match best {
            Some(i) => {
                self.selected = i;
                self.focus = i;
                self.draw_sky();
                self.describe_perk();
                true
            }
            None => false,
        }
    }

    fn clear_sky(&mut self) {
        self.menu.invoke(&format!("{SKY}.clear"), &[]);
    }

    /// Draws the stars and the lines between them.
    fn draw_sky(&mut self) {
        if !self.flat_sky {
            return;
        }
        let Some(perks) = self.tree.clone() else {
            return;
        };
        if matches!(self.menu.get(SKY), Value::Undefined) {
            let depth = self
                .menu
                .invoke(&format!("{ROOT}.getNextHighestDepth"), &[]);
            self.menu.invoke(
                &format!("{ROOT}.createEmptyMovieClip"),
                &[Value::String("SkyforgeConstellation".into()), depth],
            );
        }
        // The names are placed in stage space; so are the stars.
        let base = |m: &mut Menu, f: &str| match m.get(&format!("{ROOT}.{f}")) {
            Value::Number(n) if n.is_finite() => n,
            _ => 0.0,
        };
        let (bx, by) = (base(&mut self.menu, "_x"), base(&mut self.menu, "_y"));
        self.menu.set(&format!("{SKY}._x"), Value::Number(-bx));
        self.menu.set(&format!("{SKY}._y"), Value::Number(-by));
        self.clear_sky();
        let at = |p: &StatsPerk| {
            (
                f64::from(p.position.0) * STAGE.0,
                f64::from(p.position.1) * STAGE.1,
            )
        };
        let call = |m: &mut Menu, f: &str, args: &[f64]| {
            let args: Vec<Value> = args.iter().map(|&a| Value::Number(a)).collect();
            m.invoke(&format!("{SKY}.{f}"), &args);
        };
        for p in &perks {
            for &parent in &p.parents {
                let Some(q) = perks.get(parent) else {
                    continue;
                };
                let lit = q.ranks.0 > 0;
                call(
                    &mut self.menu,
                    "lineStyle",
                    &[
                        1.5,
                        if lit {
                            0xE8E2C8 as f64
                        } else {
                            0x6A6A70 as f64
                        },
                        70.0,
                    ],
                );
                let (a, b) = (at(q), at(p));
                call(&mut self.menu, "moveTo", &[a.0, a.1]);
                call(&mut self.menu, "lineTo", &[b.0, b.1]);
            }
        }
        for (i, p) in perks.iter().enumerate() {
            let (x, y) = at(p);
            let colour = if p.ranks.0 > 0 {
                0xFFF6D8
            } else if p.open {
                0xA8B8D0
            } else {
                0x5A5A60
            };
            let r = if i == self.selected { 7.0 } else { 4.0 };
            call(
                &mut self.menu,
                "lineStyle",
                &[
                    if i == self.selected { 2.0 } else { 0.0 },
                    0xFFFFFF as f64,
                    80.0,
                ],
            );
            call(&mut self.menu, "beginFill", &[f64::from(colour), 100.0]);
            star(|f, a| call(&mut self.menu, f, a), x, y, r);
            call(&mut self.menu, "endFill", &[]);
        }
    }
}

/// How many places from the faced skill the ring's name at `x` (a share
/// of the window's width) is: 0 for the faced skill's, positive to the
/// right.
fn ring_offset(x: f32) -> i32 {
    let from_middle = x - 0.5;
    let side = if from_middle < 0.0 { -1 } else { 1 };
    let a = from_middle.abs();
    if a < RING_FIRST / 2.0 {
        return 0;
    }
    let n = 1 + ((a - RING_FIRST) / RING_STEP).round().max(0.0) as i32;
    side * n.min(RING_REACH)
}

/// `at`, a share of the window, as a share of the stage the movie places
/// perk names on, when the window shows `visible` of the stage.
fn stage_share(visible: Option<(f64, f64, f64, f64)>, at: (f32, f32)) -> (f64, f64) {
    let (x, y) = (f64::from(at.0), f64::from(at.1));
    match visible {
        Some((vx, vy, vw, vh)) => ((vx + x * vw) / STAGE.0, (vy + y * vh) / STAGE.1),
        None => (x, y),
    }
}

/// The place of `places` nearest `at`, and how far in shares of the
/// height of a window `aspect` wide.
fn nearest_shown(
    places: &[Option<(f32, f32)>],
    at: (f32, f32),
    aspect: f32,
) -> Option<(usize, f32)> {
    places
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let p = (*p)?;
            Some((i, ((p.0 - at.0) * aspect).hypot(p.1 - at.1)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// `v` (0 to 1) as the movie's percent.
fn percent(v: f32) -> f32 {
    if v.is_finite() {
        (v * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// Fits the tree into the part of the stage above the card: x from 0.3
/// to 0.7, the root's end at the bottom (y 0.62) and the tips at the top
/// (y 0.12), keeping its shape and, as the sky does, with x to the left.
fn layout(perks: &mut [StatsPerk]) {
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for p in perks.iter() {
        let (x, y) = (finite(p.position.0), finite(p.position.1));
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    if perks.is_empty() {
        return;
    }
    let span = (hi.0 - lo.0).max(hi.1 - lo.1).max(1.0);
    // Stage units are not square: 1 of y is 720 / 1280 of x.
    let (w, h) = (0.5 * STAGE.1 as f32 / STAGE.0 as f32, 0.5);
    let mid = (lo.0 + hi.0) / 2.0;
    for p in perks.iter_mut() {
        let (x, y) = (finite(p.position.0), finite(p.position.1));
        p.position = (0.5 - (x - mid) / span * w, 0.62 - (y - lo.1) / span * h);
    }
}

/// The perk nearest `at` in direction `dir` (x right, y up the tree).
fn nearest(perks: &[StatsPerk], at: (f32, f32), dir: (f32, f32)) -> Option<usize> {
    perks
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            // Laid out: y grows down the stage.
            let d = (p.position.0 - at.0, at.1 - p.position.1);
            let along = d.0 * dir.0 + d.1 * dir.1;
            let across = (d.0 * dir.1 - d.1 * dir.0).abs();
            (along > 1e-4).then_some((i, along + 2.0 * across))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// A five-pointed star of radius `r` at (x, y), through `f(name, args)`.
fn star(mut f: impl FnMut(&str, &[f64]), x: f64, y: f64, r: f64) {
    for k in 0..=10 {
        let angle = std::f64::consts::PI * (k as f64) / 5.0 - std::f64::consts::FRAC_PI_2;
        let len = if k % 2 == 0 { r } else { r * 0.45 };
        let p = [x + len * angle.cos(), y + len * angle.sin()];
        f(if k == 0 { "moveTo" } else { "lineTo" }, &p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perk(node: u32, x: f32, y: f32, parents: Vec<usize>) -> StatsPerk {
        StatsPerk {
            node,
            position: (x, y),
            parents,
            ..StatsPerk::default()
        }
    }

    #[test]
    fn a_tree_is_laid_out_root_down_on_the_stage() {
        let mut perks = vec![
            perk(1, 0.0, 0.0, vec![]),
            perk(2, -1.0, 2.0, vec![0]),
            perk(3, 1.0, 4.0, vec![0]),
        ];
        layout(&mut perks);
        assert!((perks[0].position.1 - 0.62).abs() < 1e-5);
        assert!((perks[2].position.1 - 0.12).abs() < 1e-5);
        // X grows to the left, as in the sky.
        assert!(perks[1].position.0 > 0.5 && perks[2].position.0 < 0.5);
        for p in &perks {
            assert!((0.0..=1.0).contains(&p.position.0));
            assert!((0.0..=1.0).contains(&p.position.1));
        }
    }

    #[test]
    fn the_selection_steps_to_the_nearest_perk_that_way() {
        let mut perks = vec![
            perk(1, 0.0, 0.0, vec![]),
            perk(2, -1.0, 2.0, vec![0]),
            perk(3, 1.0, 4.0, vec![0]),
            perk(4, 0.0, 1.0, vec![0]),
        ];
        layout(&mut perks);
        let at = perks[0].position;
        assert_eq!(nearest(&perks, at, (0.0, 1.0)), Some(3));
        assert_eq!(nearest(&perks, at, (0.0, -1.0)), None);
        assert_eq!(nearest(&perks, perks[3].position, (1.0, 0.0)), Some(1));
    }

    /// A menu over a movie with nothing in it: what the keys decide does
    /// not depend on the movie.
    fn bare() -> StatsMenu {
        use ruffle_render::backend::ViewportDimensions;
        let movie = crate::runaway::movie(&crate::bridge::Asm::default());
        let assets = crate::UiAssets::new(move |p| (p == PATH).then(|| movie.clone()));
        let renderer = ruffle_render::backend::null::NullRenderer::new(ViewportDimensions {
            width: 640,
            height: 480,
            scale_factor: 1.0,
        });
        let menu = Menu::load(assets, PATH, Box::new(renderer), (640, 480)).expect("load");
        StatsMenu::new(menu)
    }

    fn ring(level_of: impl Fn(usize) -> f32) -> Vec<StatsSkill> {
        (0..RING.len())
            .map(|i| StatsSkill {
                name: RING[i].into(),
                level: level_of(i),
                ..StatsSkill::default()
            })
            .collect()
    }

    #[test]
    fn space_asks_for_a_legendary_skill_only_on_a_skill_at_100_on_the_ring() {
        let mut m = bare();
        m.open(
            StatsPlayer::default(),
            ring(|i| if i == 1 { 100.0 } else { 99.0 }),
        );
        // The first skill is at 99.
        m.key(UiKey::Space, true);
        assert!(m.take_events().is_empty());
        m.key(UiKey::Right, true);
        m.key(UiKey::Space, true);
        assert_eq!(m.take_events(), [StatsEvent::MakeLegendary("smithing")]);
        // In its tree the key is the movie's own business: nothing.
        m.key(UiKey::Up, true);
        m.take_events();
        m.set_perks(vec![perk(1, 0.0, 0.0, vec![])]);
        m.key(UiKey::Space, true);
        assert!(m.take_events().is_empty());
    }

    /// Moves to the share (x, y) of the 640 by 480 window and clicks.
    fn click(m: &mut StatsMenu, x: f32, y: f32) {
        let (px, py) = (f64::from(x * 640.0), f64::from(y * 480.0));
        m.mouse(UiMouse::Move { x: px, y: py });
        m.mouse(UiMouse::Down { x: px, y: py });
        m.mouse(UiMouse::Up { x: px, y: py });
    }

    #[test]
    fn the_names_on_the_ring_are_counted_from_the_faced_one() {
        assert_eq!(ring_offset(0.5), 0);
        assert_eq!(ring_offset(0.5 + 0.05), 0);
        // The stage's x 870, 1010, 1150 and, left, 410, 270, 130.
        for (x, d) in [
            (870.0, 1),
            (1010.0, 2),
            (1150.0, 3),
            (410.0, -1),
            (270.0, -2),
            (130.0, -3),
        ] {
            assert_eq!(ring_offset(x / 1280.0), d, "x {x}");
        }
        assert_eq!(ring_offset(1.0), 4);
        assert_eq!(ring_offset(0.0), -4);
    }

    #[test]
    fn a_click_on_another_skills_name_turns_to_it_and_on_the_faced_ones_opens_its_tree() {
        let mut m = bare();
        m.open(StatsPlayer::default(), ring(|_| 15.0));
        // Clicking above the sky or under the names does nothing.
        click(&mut m, 0.5, 0.05);
        click(&mut m, 0.9, 0.9);
        assert_eq!((m.skill(), m.take_events().len()), ("enchanting", 0));
        // The sky: among a neighbour's stars, then the faced skill's.
        let mut sky = vec![Vec::new(); RING.len()];
        sky[17] = vec![Some((0.2, 0.2)), Some((0.3, 0.4))];
        sky[0] = vec![Some((0.45, 0.2)), Some((0.55, 0.4))];
        sky[1] = vec![Some((0.7, 0.2)), None, Some((0.8, 0.4))];
        m.set_sky_places(sky.clone());
        // Empty sky is nobody's.
        click(&mut m, 0.625, 0.3);
        assert_eq!(m.skill(), "enchanting");
        click(&mut m, 0.75, 0.3);
        assert_eq!(m.skill(), "smithing");
        // The sky turned: the faced skill's stars are in the middle now.
        let mut turned = sky.clone();
        turned[0] = sky[17].clone();
        turned[1] = sky[0].clone();
        m.set_sky_places(turned);
        click(&mut m, 0.25, 0.3);
        assert_eq!(m.skill(), "enchanting");
        m.set_sky_places(sky);
        click(&mut m, 0.5, 0.3);
        assert_eq!(m.take_events(), [StatsEvent::ShowTree("enchanting")]);
        // The next name to the right, two along, and the first one back
        // round the end of the ring.
        click(&mut m, 870.0 / 1280.0, RING_ROW);
        assert_eq!(m.skill(), "smithing");
        click(&mut m, 1010.0 / 1280.0, RING_ROW);
        assert_eq!(m.skill(), "block");
        click(&mut m, 0.0, RING_ROW);
        assert_eq!(m.skill_index(), 17);
        click(&mut m, 0.5, RING_ROW);
        assert_eq!(m.take_events(), [StatsEvent::ShowTree("alteration")]);
    }

    #[test]
    fn a_drag_is_not_a_click() {
        let mut m = bare();
        m.open(StatsPlayer::default(), ring(|_| 15.0));
        m.mouse(UiMouse::Move { x: 320.0, y: 322.0 });
        m.mouse(UiMouse::Down { x: 320.0, y: 322.0 });
        m.mouse(UiMouse::Up { x: 420.0, y: 322.0 });
        assert!(m.take_events().is_empty());
        // A release without a press is nothing either.
        m.mouse(UiMouse::Up { x: 320.0, y: 322.0 });
        assert!(m.take_events().is_empty());
        // And a closed menu takes nothing.
        let mut m = bare();
        click(&mut m, 0.5, RING_ROW);
        assert!(m.take_events().is_empty());
    }

    #[test]
    fn a_press_left_over_from_before_a_close_is_not_a_click_after_reopening() {
        let mut m = bare();
        m.open(StatsPlayer::default(), ring(|_| 15.0));
        m.mouse(UiMouse::Down { x: 320.0, y: 322.0 });
        m.close();
        m.take_events();
        m.open(StatsPlayer::default(), ring(|_| 15.0));
        // The release of a press made in another visit.
        m.mouse(UiMouse::Up { x: 320.0, y: 322.0 });
        assert!(m.take_events().is_empty());
    }

    fn tree_menu() -> StatsMenu {
        let mut m = bare();
        m.open(StatsPlayer::default(), ring(|_| 15.0));
        m.key(UiKey::Up, true);
        m.take_events();
        // Root at the bottom, two perks above it.
        m.set_perks(vec![
            perk(1, 0.0, 0.0, vec![]),
            perk(2, -1.0, 2.0, vec![0]),
            perk(3, 1.0, 2.0, vec![0]),
        ]);
        m
    }

    /// Where perk `i` of `tree_menu` stands, as a share of the window.
    fn star(m: &StatsMenu, i: usize) -> (f32, f32) {
        m.tree().unwrap()[i].position
    }

    #[test]
    fn the_pointer_over_a_star_selects_it_and_a_click_takes_its_perk() {
        let mut m = tree_menu();
        assert_eq!(m.selected().map(|p| p.node), Some(1));
        let (x, y) = star(&m, 2);
        m.mouse(UiMouse::Move {
            x: f64::from(x * 640.0),
            y: f64::from(y * 480.0),
        });
        assert_eq!(m.selected().map(|p| p.node), Some(3));
        assert!(m.take_events().is_empty(), "hover takes nothing");
        click(&mut m, x, y);
        assert_eq!(
            m.take_events(),
            [StatsEvent::TakePerk {
                skill: "enchanting",
                node: 3
            }]
        );
        // Another star, a little off its middle but within reach.
        let (x, y) = star(&m, 1);
        click(&mut m, x + 0.01, y - 0.01);
        assert_eq!(m.selected().map(|p| p.node), Some(2));
        assert_eq!(m.take_events().len(), 1);
    }

    #[test]
    fn a_click_between_stars_does_nothing_and_the_skills_name_leaves_the_tree() {
        let mut m = tree_menu();
        let before = m.selected().map(|p| p.node);
        click(&mut m, 0.05, 0.05);
        assert_eq!(m.selected().map(|p| p.node), before);
        assert!(m.take_events().is_empty());
        click(&mut m, 0.5, RING_ROW + 0.03);
        assert!(m.tree().is_none());
        // Back on the ring, the same click opens the tree again.
        click(&mut m, 0.5, RING_ROW + 0.03);
        assert_eq!(m.take_events(), [StatsEvent::ShowTree("enchanting")]);
    }

    #[test]
    fn the_camera_goes_before_a_key_or_a_click_but_not_a_passing_pointer() {
        let mut m = tree_menu();
        assert_eq!(m.focus_index(), Some(0));
        let (x, y) = star(&m, 2);
        m.mouse(UiMouse::Move {
            x: f64::from(x * 640.0),
            y: f64::from(y * 480.0),
        });
        assert_eq!((m.selected_index(), m.focus_index()), (Some(2), Some(0)));
        click(&mut m, x, y);
        assert_eq!(m.focus_index(), Some(2));
        // Right of the root is the perk drawn on the right.
        m.key(UiKey::Down, true);
        m.key(UiKey::Right, true);
        let at = |i: usize| m.tree().unwrap()[i].position.0;
        assert!(at(m.focus_index().unwrap()) > at(0));
    }

    #[test]
    fn the_names_and_the_mouse_follow_the_skys_stars() {
        let mut m = tree_menu();
        m.set_flat_sky(false);
        m.set_perks(vec![perk(1, 0.0, 0.0, vec![]), perk(2, -1.0, 2.0, vec![0])]);
        // Until the sky says where they are, no star is anywhere.
        assert_eq!(m.places, [None, None]);
        let mut sky = vec![Vec::new(); RING.len()];
        sky[0] = vec![None, Some((0.9, 0.2))];
        m.set_sky_places(sky);
        click(&mut m, 0.9, 0.2);
        assert_eq!(
            m.take_events(),
            [StatsEvent::TakePerk {
                skill: "enchanting",
                node: 2
            }]
        );
        // A sky with fewer trees than the ring leaves no star behind.
        m.set_sky_places(Vec::new());
        assert_eq!(m.places, [None, None]);
        m.close();
        assert!(m.sky.is_empty());
    }

    #[test]
    fn a_name_over_a_star_is_placed_on_the_stage_not_the_window() {
        let view = crate::menu::visible_rect("showAll", STAGE, (2560, 1080));
        // A window wider than the stage: its edges are beyond the stage's.
        let (x, y) = stage_share(Some(view), (0.0, 0.25));
        assert!(
            (x + 1.0 / 6.0).abs() < 1e-6 && (y - 0.25).abs() < 1e-6,
            "{x} {y}"
        );
        assert_eq!(stage_share(Some(view), (0.5, 0.5)), (0.5, 0.5));
        assert_eq!(stage_share(None, (0.25, 0.75)), (0.25, 0.75));
    }

    #[test]
    fn right_goes_one_place_on_all_the_way_round_and_left_back() {
        let mut m = bare();
        m.open(StatsPlayer::default(), ring(|_| 15.0));
        for i in 1..=RING.len() {
            m.key(UiKey::Right, true);
            assert_eq!(m.skill_index(), i % RING.len());
        }
        for i in (0..RING.len()).rev() {
            m.key(UiKey::Left, true);
            assert_eq!(m.skill_index(), i);
        }
    }

    #[test]
    fn the_ring_holds_every_skill_once() {
        let mut names: Vec<_> = RING.to_vec();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 18);
    }
}
