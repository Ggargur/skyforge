//! The skills menu and the level-up menu, run against the runtime's
//! progression ([`sky_runtime::progression`], [`sky_runtime::perk_tree`]).
//!
//! The game reaches the skills menu from its tween menu ("Skills", Tab) or
//! from K ("Quick Stats"). With a level-up waiting, the level-up menu
//! comes up over it first, as in the game: the player picks Health,
//! Magicka or Stamina (+10, and +5 carry weight with Stamina) and gets a
//! perk point, once per level waiting. In a skill's tree, the selected
//! perk is taken with a perk point when it is open. A skill at 100 may be
//! made legendary (Space on the ring): two confirmations, then the
//! runtime's reset ([`Runtime::make_legendary`]).
//!
//! The training menu opens on a trainer's topic (`Game.ShowTrainingMenu`,
//! [`Runtime::take_training_requests`]); Train spends gold and raises the
//! skill by one ([`Runtime::train`]).
//!
//! The tween menu's four entries ([`tween_target`]): Skills opens the skills
//! menu, Items the inventory and Magic the magic menu
//! ([`crate::magic_menu`]). The map (`map.swf`) is not done: Map says so
//! and leaves the tween menu up.

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::perk_tree::{PerkTree, TreeNode, skill_requirement};
use sky_runtime::progression::Attribute;
use sky_runtime::training::{LegendaryRefusal, TrainingRefusal};
use sky_ui::{
    LevelUpChoice, MessageAnswer, StatsEvent, StatsPerk, StatsPlayer, StatsSkill, TrainingEvent,
    TrainingInfo, TweenEvent, TweenInfo, TweenSection, UiLayer,
};
use sky_world::World;

use crate::constellation as sky;

use crate::names::Names;

/// The player's base (`NPC_` `Player`).
const PLAYER_BASE: GlobalFormId = GlobalFormId(0x7);

/// What the menus need besides the UI.
pub struct ProgressionContext<'a, 'w> {
    pub rt: &'a mut Runtime,
    pub world: &'a World<'w>,
    pub names: Option<&'a Names>,
    /// Game days passed (the tween menu's date); 0 before the clock runs.
    pub days: f64,
}

/// Texts the menus show, from the game settings (English without them).
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressionTexts {
    /// `sRequirementsText`: "Requirements".
    pub requirements: String,
    /// The skills' names and descriptions, in [`sky_ui::stats_menu::RING`]
    /// order.
    pub skills: Vec<(String, String)>,
    /// The messages of the skills and training menus.
    pub messages: Messages,
}

/// The game settings' messages (English without them).
#[derive(Debug, Clone, PartialEq)]
pub struct Messages {
    /// `sCanNotTrainHigher`: the trainer cannot take the skill higher.
    pub too_high: String,
    /// `sCanNotTrainAnymore`: five trainings taken at this level.
    pub none_left: String,
    /// `sInsufficientGoldToTrain`.
    pub no_gold: String,
    /// `sLegendaryResetConfirm` and `sLegendaryResetSecondConfirm`.
    pub legendary: String,
    pub legendary_again: String,
    /// `sStatsPerkConfirm`: before a perk is taken.
    pub take_perk: String,
    /// `sYes` and `sNo`: the buttons of a confirmation.
    pub yes: String,
    pub no: String,
    /// `sOk`: the button of a notice.
    pub ok: String,
}

impl Messages {
    fn read(world: &World<'_>, names: Option<&Names>) -> Messages {
        let keys = [
            "sCanNotTrainHigher",
            "sCanNotTrainAnymore",
            "sInsufficientGoldToTrain",
            "sLegendaryResetConfirm",
            "sLegendaryResetSecondConfirm",
            "sStatsPerkConfirm",
            "sYes",
            "sNo",
            "sOk",
        ];
        let mut got = names
            .map(|n| n.setting_texts(world, &keys))
            .unwrap_or_else(|| vec![None; keys.len()])
            .into_iter();
        let mut next = |english: &str| got.next().flatten().unwrap_or_else(|| english.into());
        Messages {
            too_high: next("This trainer cannot teach you any more in this skill."),
            none_left: next("You cannot train any more at this level."),
            no_gold: next("You do not have enough gold to train."),
            legendary: next(
                "Make this skill legendary? Its level goes back to 15 and its perks are refunded.",
            ),
            legendary_again: next("Are you sure? This cannot be undone."),
            take_perk: next("Are you sure you want this perk?"),
            yes: next("Yes"),
            no: next("No"),
            ok: next("Ok"),
        }
    }
}

impl ProgressionTexts {
    pub fn read(world: &World<'_>, names: Option<&Names>) -> ProgressionTexts {
        let records: Vec<&str> = sky_ui::stats_menu::RING
            .iter()
            .map(|av| sky_runtime::progression::skill(av).map_or("", |k| k.record))
            .collect();
        let (full, desc) = match names {
            Some(n) => (
                n.actor_value_names(world, &records),
                n.actor_value_descriptions(world, &records),
            ),
            None => (vec![None; records.len()], vec![None; records.len()]),
        };
        let skills = sky_ui::stats_menu::RING
            .iter()
            .zip(full.into_iter().zip(desc))
            .map(|(av, (f, d))| {
                (
                    f.unwrap_or_else(|| (*av).to_string()),
                    d.unwrap_or_default(),
                )
            })
            .collect();
        let requirements = names
            .and_then(|n| {
                n.setting_texts(world, &["sRequirementsText"])
                    .pop()
                    .flatten()
            })
            .unwrap_or_else(|| "Requirements".into());
        ProgressionTexts {
            requirements,
            skills,
            messages: Messages::read(world, names),
        }
    }
}

/// The two menus' state.
#[derive(Default)]
pub struct ProgressionMenus {
    texts: Option<ProgressionTexts>,
    /// The date the game starts on (read once).
    start: Option<crate::calendar::StartDate>,
    /// The tree shown in the skills menu.
    tree: Option<std::sync::Arc<PerkTree>>,
    /// Every skill's tree as the skills menu's sky shows them, in the
    /// ring's order; read as the menu opens and after a change.
    sky: Vec<sky::Tree>,
    /// The trainer whose menu is open.
    trainer: Option<GlobalFormId>,
    /// The confirmation waiting for an answer.
    prompt: Option<Prompt>,
    /// The tween menu stands hidden behind a menu it opened: whether that
    /// menu was seen up, and the frames waited for it.
    tween_wait: Option<(bool, u8)>,
}

/// Frames the tween menu waits for the menu it opened to come up.
const TWEEN_WAIT_FRAMES: u8 = 4;

/// A confirmation the player was asked.
#[derive(Debug, Clone, PartialEq)]
struct Prompt {
    text: String,
    skill: &'static str,
    ask: Ask,
}

/// What was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// The first question of making a skill legendary, or the second.
    Legendary { second: bool },
    /// Taking the next rank of the tree's node.
    Perk { node: u32 },
}

/// What a tween entry asks the game to open besides the skills menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TweenOpen {
    Items,
    Magic,
    Map,
}

/// What a tween entry opens here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TweenTarget {
    Skills,
    Items,
    Magic,
    Map,
}

/// What `section` opens: the skills, inventory, magic and map menus.
pub fn tween_target(section: TweenSection) -> TweenTarget {
    match section {
        TweenSection::Skills => TweenTarget::Skills,
        TweenSection::Items => TweenTarget::Items,
        TweenSection::Magic => TweenTarget::Magic,
        TweenSection::Map => TweenTarget::Map,
    }
}

/// The name of a trainer's rank, from the most it teaches.
/// `TODO(unverified)`: the game's own names for the ranges.
pub fn rank_name(max_level: u8) -> &'static str {
    match max_level {
        0..=25 => "Apprentice",
        26..=50 => "Journeyman",
        51..=75 => "Expert",
        _ => "Master",
    }
}

impl ProgressionMenus {
    fn texts(&mut self, cx: &ProgressionContext<'_, '_>) -> &ProgressionTexts {
        self.texts
            .get_or_insert_with(|| ProgressionTexts::read(cx.world, cx.names))
    }

    /// Opens the skills menu (the level-up menu over it when a level-up
    /// waits). False without the menu.
    pub fn open(&mut self, cx: &mut ProgressionContext<'_, '_>, ui: &mut UiLayer) -> bool {
        let player = player_info(cx);
        let skills = self.skills(cx);
        let Some(menu) = ui.stats() else {
            return false;
        };
        menu.open(player, skills);
        self.sky = sky_trees(cx.rt);
        self.tree = None;
        self.prompt = None;
        if cx.rt.level_up_ready()
            && let Some(l) = ui.level_up()
        {
            l.open();
        }
        true
    }

    /// One frame: the choices made and perks taken.
    pub fn update(&mut self, cx: &mut ProgressionContext<'_, '_>, ui: &mut UiLayer) {
        let mut changed = false;
        for choice in ui.take_level_up_choices() {
            let attribute = match choice {
                LevelUpChoice::Health => Attribute::Health,
                LevelUpChoice::Magicka => Attribute::Magicka,
                LevelUpChoice::Stamina => Attribute::Stamina,
            };
            if cx.rt.level_up(attribute) {
                eprintln!(
                    "progression: level {} ({choice:?}), {} perk points",
                    cx.rt.player_level(),
                    cx.rt.perk_points()
                );
                changed = true;
            }
            // Another level waiting: the menu again.
            if cx.rt.level_up_ready()
                && let Some(l) = ui.level_up()
            {
                l.open();
            }
        }
        for e in ui.take_stats_events() {
            // One question at a time: a second click before the box was
            // up asks nothing more.
            let asked = self.prompt.is_some() && ui.message_open();
            match e {
                StatsEvent::ShowTree(skill) => {
                    self.tree = cx.rt.perk_tree(skill);
                    let perks = self.perks(cx);
                    if let Some(m) = ui.stats() {
                        m.set_perks(perks);
                    }
                }
                StatsEvent::TakePerk { skill, node } => match cx.rt.perk_ready(skill, node) {
                    Ok(_) if !asked => {
                        let m = &self.texts(cx).messages;
                        let (text, yes, no) = (m.take_perk.clone(), m.yes.clone(), m.no.clone());
                        ui.confirm(&text, &yes, &no);
                        self.prompt = Some(Prompt {
                            text,
                            skill,
                            ask: Ask::Perk { node },
                        });
                    }
                    Ok(_) => {}
                    Err(why) => eprintln!("progression: perk at node {node} of {skill}: {why:?}"),
                },
                StatsEvent::MakeLegendary(_) if asked => {}
                StatsEvent::MakeLegendary(skill) => {
                    let m = &self.texts(cx).messages;
                    let (text, yes, no) = (m.legendary.clone(), m.yes.clone(), m.no.clone());
                    ui.message(&text, &[&yes, &no]);
                    self.prompt = Some(Prompt {
                        text,
                        skill,
                        ask: Ask::Legendary { second: false },
                    });
                }
                StatsEvent::Closed => {
                    self.tree = None;
                    self.prompt = None;
                }
            }
        }
        changed |= self.update_training(cx, ui);
        if changed && ui.stats_open() {
            self.refresh(cx, ui);
        }
    }

    /// Sends the skills menu what the runtime holds now.
    fn refresh(&mut self, cx: &mut ProgressionContext<'_, '_>, ui: &mut UiLayer) {
        let player = player_info(cx);
        let skills = self.skills(cx);
        let perks = self.tree.is_some().then(|| self.perks(cx));
        self.sky = sky_trees(cx.rt);
        if let Some(m) = ui.stats() {
            m.set_player(player);
            m.set_skills(skills);
            if let Some(p) = perks {
                m.set_perks(p);
            }
        }
    }

    /// The training menu: requests to open it and its buttons. True when
    /// the player's gold or skills changed.
    fn update_training(&mut self, cx: &mut ProgressionContext<'_, '_>, ui: &mut UiLayer) -> bool {
        for actor in cx.rt.take_training_requests() {
            if ui.training_open() || self.open_training(cx, ui, actor) {
                continue;
            }
            eprintln!("progression: no training menu with {:08x}", actor.0);
        }
        let mut changed = false;
        for e in ui.take_training_events() {
            match e {
                TrainingEvent::Train => {
                    let Some(trainer) = self.trainer else {
                        continue;
                    };
                    match cx.rt.train(trainer) {
                        Ok(o) => {
                            eprintln!(
                                "training: {:08x} taught the player (cost {}, {} of {} this level)",
                                trainer.0,
                                o.cost,
                                o.trained + 1,
                                o.allowed
                            );
                            changed = true;
                            if let Some(info) = self.training_info(cx, trainer)
                                && let Some(m) = ui.training()
                            {
                                m.set_info(info);
                            }
                        }
                        Err(why) => {
                            let m = &self.texts(cx).messages;
                            let text = match why {
                                TrainingRefusal::TooHigh => &m.too_high,
                                TrainingRefusal::NoneLeft => &m.none_left,
                                TrainingRefusal::NoGold => &m.no_gold,
                            };
                            let ok = m.ok.clone();
                            ui.message(text, &[&ok]);
                        }
                    }
                }
                TrainingEvent::Closed => self.trainer = None,
            }
        }
        changed
    }

    /// Opens the training menu with `actor`. False for an actor that
    /// teaches nothing, or without the menu.
    pub fn open_training(
        &mut self,
        cx: &mut ProgressionContext<'_, '_>,
        ui: &mut UiLayer,
        actor: GlobalFormId,
    ) -> bool {
        let Some(info) = self.training_info(cx, actor) else {
            return false;
        };
        let Some(menu) = ui.training() else {
            return false;
        };
        menu.open(info);
        self.trainer = Some(actor);
        true
    }

    /// What the training card shows for `actor`.
    fn training_info(
        &mut self,
        cx: &mut ProgressionContext<'_, '_>,
        actor: GlobalFormId,
    ) -> Option<TrainingInfo> {
        let offer = cx.rt.training_offer(actor)?;
        let skill = sky_ui::stats_menu::RING
            .iter()
            .position(|av| av.eq_ignore_ascii_case(offer.trainer.skill))
            .and_then(|i| self.texts(cx).skills.get(i))
            .map_or_else(|| offer.trainer.skill.to_string(), |s| s.0.clone());
        Some(TrainingInfo {
            skill,
            rank: rank_name(offer.trainer.max_level).to_string(),
            progress: offer.progress,
            trained: offer.trained,
            allowed: offer.allowed,
            cost: offer.cost,
            gold: offer.gold,
        })
    }

    /// Whether `a` answers a confirmation this menu asked.
    pub fn owns(&self, a: &MessageAnswer) -> bool {
        self.prompt
            .as_ref()
            .is_some_and(|p| p.text == a.request.text)
    }

    /// A message box answer: the confirmations of taking a perk and of
    /// making a skill legendary. Answers to other messages are not this menu's.
    pub fn answer(
        &mut self,
        cx: &mut ProgressionContext<'_, '_>,
        ui: &mut UiLayer,
        a: &MessageAnswer,
    ) {
        let Some(prompt) = self.prompt.take_if(|p| p.text == a.request.text) else {
            return;
        };
        if a.button != 0 || !ui.stats_open() {
            return;
        }
        let second = match prompt.ask {
            Ask::Perk { node } => {
                match cx.rt.take_perk(prompt.skill, node) {
                    Ok(perk) => {
                        eprintln!("progression: took perk {:08x}", perk.0);
                        self.refresh(cx, ui);
                    }
                    Err(why) => {
                        eprintln!(
                            "progression: perk at node {node} of {}: {why:?}",
                            prompt.skill
                        );
                    }
                }
                return;
            }
            Ask::Legendary { second } => second,
        };
        if !second {
            let m = &self.texts(cx).messages;
            let (text, yes, no) = (m.legendary_again.clone(), m.yes.clone(), m.no.clone());
            ui.message(&text, &[&yes, &no]);
            self.prompt = Some(Prompt {
                text,
                skill: prompt.skill,
                ask: Ask::Legendary { second: true },
            });
            return;
        }
        match cx.rt.make_legendary(prompt.skill) {
            Ok(l) => {
                eprintln!(
                    "progression: {} made legendary ({} times), {} perk points refunded",
                    prompt.skill, l.count, l.refunded
                );
                self.refresh(cx, ui);
            }
            Err(why) => {
                let why = match why {
                    LegendaryRefusal::NotASkill => "not a skill",
                    LegendaryRefusal::NotMaxed => "below 100",
                    LegendaryRefusal::TooMany => "made legendary too many times",
                };
                eprintln!("progression: {} not made legendary: {why}", prompt.skill);
            }
        }
    }

    /// The date `days` game days after the start, as the menus write it.
    pub fn date_text(&mut self, world: &World<'_>, days: f64) -> String {
        self.start
            .get_or_insert_with(|| crate::calendar::StartDate::from_world(world))
            .date_text(days)
    }

    /// Opens the tween menu (Tab). False while another menu is up, or
    /// without the menu.
    pub fn open_tween(&mut self, cx: &mut ProgressionContext<'_, '_>, ui: &mut UiLayer) -> bool {
        if ui.wants_input() {
            return false;
        }
        let info = TweenInfo {
            date: self.date_text(cx.world, cx.days),
            level: cx.rt.player_level(),
            progress: cx.rt.level_meter().min(1.0),
            level_up: cx.rt.level_up_ready(),
        };
        let Some(menu) = ui.tween() else {
            return false;
        };
        menu.open(info);
        self.tween_wait = None;
        true
    }

    /// The tween menu's entries; what to open besides the skills menu. The
    /// menu stands hidden while the menu it opened is up.
    pub fn update_tween(
        &mut self,
        cx: &mut ProgressionContext<'_, '_>,
        ui: &mut UiLayer,
    ) -> Vec<TweenOpen> {
        let mut open = Vec::new();
        for e in ui.take_tween_events() {
            match e {
                TweenEvent::Open(section) => {
                    match tween_target(section) {
                        TweenTarget::Skills => {
                            self.open(cx, ui);
                        }
                        TweenTarget::Items => open.push(TweenOpen::Items),
                        TweenTarget::Magic => open.push(TweenOpen::Magic),
                        TweenTarget::Map => open.push(TweenOpen::Map),
                    }
                    if let Some(t) = ui.tween() {
                        t.hide();
                    }
                    self.tween_wait = Some((false, 0));
                }
                TweenEvent::Closed => self.tween_wait = None,
            }
        }
        if let Some((seen, frames)) = self.tween_wait {
            let up = ui.wants_input_over_tween();
            if up {
                self.tween_wait = Some((true, frames));
            } else if seen || frames >= TWEEN_WAIT_FRAMES {
                self.tween_wait = None;
                if let Some(t) = ui.tween() {
                    t.show();
                }
            } else {
                self.tween_wait = Some((false, frames + 1));
            }
        }
        open
    }

    /// The trees of the skills menu's sky.
    pub fn sky(&self) -> &[sky::Tree] {
        &self.sky
    }

    /// A load or a new world: nothing stays open that points at the old
    /// one.
    pub fn reset(&mut self, ui: Option<&mut UiLayer>) {
        self.tree = None;
        self.sky.clear();
        self.trainer = None;
        self.prompt = None;
        self.tween_wait = None;
        if let Some(ui) = ui {
            if ui.stats_open()
                && let Some(m) = ui.stats()
            {
                m.close();
            }
            if ui.level_up_open()
                && let Some(m) = ui.level_up()
            {
                m.close();
            }
            if let Some(t) = ui.training() {
                t.close();
            }
            if let Some(t) = ui.tween() {
                t.close();
            }
        }
    }

    /// The ring, in its order.
    fn skills(&mut self, cx: &mut ProgressionContext<'_, '_>) -> Vec<StatsSkill> {
        let texts = self.texts(cx).skills.clone();
        let player = cx.rt.player();
        sky_ui::stats_menu::RING
            .iter()
            .zip(texts)
            .map(|(av, (name, description))| StatsSkill {
                name,
                level: cx.rt.actor_value(player, av).unwrap_or(15.0),
                progress: cx.rt.skill_progress(av),
                legendary: cx.rt.legendary_count(av),
                description,
            })
            .collect()
    }

    /// The perks of the tree shown.
    fn perks(&mut self, cx: &mut ProgressionContext<'_, '_>) -> Vec<StatsPerk> {
        let Some(tree) = self.tree.clone() else {
            return Vec::new();
        };
        let requirements = self.texts(cx).requirements.clone();
        let nodes: Vec<_> = tree.perk_nodes().collect();
        nodes
            .iter()
            .map(|n| {
                let state = cx.rt.node_state(&tree, n.index);
                let next = state
                    .as_ref()
                    .map_or(n.perk.unwrap_or(GlobalFormId::NULL), |s| s.next);
                let name = cx
                    .names
                    .and_then(|names| names.full(cx.world, next))
                    .unwrap_or_else(|| format!("{:08X}", next.0));
                let description = cx
                    .names
                    .and_then(|names| names.description(cx.world, next))
                    .map(|d| cx.rt.survival_text(&d))
                    .unwrap_or_default();
                let needed = cx
                    .rt
                    .perk(next)
                    .and_then(|d| skill_requirement(&d.conditions, tree.skill));
                let skill_name = sky_ui::stats_menu::RING
                    .iter()
                    .position(|r| *r == tree.skill)
                    .and_then(|i| self.texts.as_ref()?.skills.get(i))
                    .map(|s| s.0.clone())
                    .unwrap_or_default();
                let requirements = match needed {
                    Some(l) => format!("{requirements}: {l} {skill_name}"),
                    None => String::new(),
                };
                let parents = parent_places(&nodes, &n.parents);
                StatsPerk {
                    node: n.index,
                    name,
                    description,
                    requirements,
                    position: n.position,
                    ranks: state.as_ref().map_or((0, 1), |s| s.ranks),
                    open: state.is_some_and(|s| s.open),
                    parents,
                }
            })
            .collect()
    }
}

/// Every skill's tree with where the player stands in it, in the ring's
/// order; a star's parents are places in the same list.
fn sky_trees(rt: &mut Runtime) -> Vec<sky::Tree> {
    sky_ui::stats_menu::RING
        .iter()
        .map(|skill| {
            let Some(tree) = rt.perk_tree(skill) else {
                return sky::Tree::default();
            };
            let nodes: Vec<_> = tree.perk_nodes().collect();
            let stars = nodes
                .iter()
                .map(|n| {
                    let state = rt.node_state(&tree, n.index);
                    sky::Star {
                        grid: n.position,
                        ranks: state.as_ref().map_or((0, 1), |s| s.ranks),
                        open: state.is_some_and(|s| s.open),
                        parents: parent_places(&nodes, &n.parents),
                    }
                })
                .collect();
            sky::Tree {
                columns: tree.columns,
                stars,
            }
        })
        .collect()
}

/// `parents` (node indices) as places in `nodes`; the root, which is no
/// perk, is in none.
fn parent_places(nodes: &[&TreeNode], parents: &[u32]) -> Vec<usize> {
    parents
        .iter()
        .filter_map(|p| nodes.iter().position(|q| q.index == *p))
        .collect()
}

/// The bottom bar.
fn player_info(cx: &mut ProgressionContext<'_, '_>) -> StatsPlayer {
    let player = cx.rt.player();
    let meter = |cx: &mut ProgressionContext<'_, '_>, av: &str| {
        (
            cx.rt.actor_value(player, av).unwrap_or(0.0),
            cx.rt.actor_value_max(player, av).unwrap_or(0.0),
        )
    };
    let full = |id: Option<GlobalFormId>| {
        id.and_then(|id| cx.names.and_then(|n| n.full(cx.world, id)))
            .unwrap_or_default()
    };
    let name = full(Some(PLAYER_BASE));
    let race = full(cx.rt.actor_race(player));
    StatsPlayer {
        name,
        race,
        level: cx.rt.player_level(),
        progress: cx.rt.level_meter().min(1.0),
        perk_points: cx.rt.perk_points(),
        health: meter(cx, "health"),
        magicka: meter(cx, "magicka"),
        stamina: meter(cx, "stamina"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_tween_entry_opens_its_own_menu() {
        assert_eq!(tween_target(TweenSection::Skills), TweenTarget::Skills);
        assert_eq!(tween_target(TweenSection::Items), TweenTarget::Items);
        assert_eq!(tween_target(TweenSection::Magic), TweenTarget::Magic);
        assert_eq!(tween_target(TweenSection::Map), TweenTarget::Map);
    }

    #[test]
    fn a_trainers_rank_follows_the_most_it_teaches() {
        assert_eq!(rank_name(25), "Apprentice");
        assert_eq!(rank_name(50), "Journeyman");
        assert_eq!(rank_name(75), "Expert");
        assert_eq!(rank_name(90), "Master");
        assert_eq!(rank_name(100), "Master");
    }
}
