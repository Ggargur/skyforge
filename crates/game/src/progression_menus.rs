//! The skills menu and the level-up menu, run against the runtime's
//! progression ([`sky_runtime::progression`], [`sky_runtime::perk_tree`]).
//!
//! The game reaches the skills menu from its tween menu ("Skills"); there
//! is no tween menu here, so a key opens it. With a level-up waiting, the
//! level-up menu comes up over it first, as in the game: the player picks
//! Health, Magicka or Stamina (+10, and +5 carry weight with Stamina) and
//! gets a perk point, once per level waiting. In a skill's tree, the
//! selected perk is taken with a perk point when it is open.

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::perk_tree::{PerkTree, skill_requirement};
use sky_runtime::progression::Attribute;
use sky_ui::{LevelUpChoice, StatsEvent, StatsPerk, StatsPlayer, StatsSkill, UiLayer};
use sky_world::World;

use crate::names::Names;

/// The player's base (`NPC_` `Player`).
const PLAYER_BASE: GlobalFormId = GlobalFormId(0x7);

/// What the menus need besides the UI.
pub struct ProgressionContext<'a, 'w> {
    pub rt: &'a mut Runtime,
    pub world: &'a World<'w>,
    pub names: Option<&'a Names>,
}

/// Texts the menus show, from the game settings (English without them).
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressionTexts {
    /// `sRequirementsText`: "Requirements".
    pub requirements: String,
    /// The skills' names and descriptions, in [`sky_ui::stats_menu::RING`]
    /// order.
    pub skills: Vec<(String, String)>,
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
        }
    }
}

/// The two menus' state.
#[derive(Default)]
pub struct ProgressionMenus {
    texts: Option<ProgressionTexts>,
    /// The tree shown in the skills menu.
    tree: Option<std::sync::Arc<PerkTree>>,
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
        self.tree = None;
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
            match e {
                StatsEvent::ShowTree(skill) => {
                    self.tree = cx.rt.perk_tree(skill);
                    let perks = self.perks(cx);
                    if let Some(m) = ui.stats() {
                        m.set_perks(perks);
                    }
                }
                StatsEvent::TakePerk { skill, node } => match cx.rt.take_perk(skill, node) {
                    Ok(perk) => {
                        eprintln!("progression: took perk {:08x}", perk.0);
                        changed = true;
                    }
                    Err(why) => eprintln!("progression: perk at node {node} of {skill}: {why:?}"),
                },
                StatsEvent::Closed => self.tree = None,
            }
        }
        if changed && ui.stats_open() {
            let player = player_info(cx);
            let skills = self.skills(cx);
            let perks = self.tree.is_some().then(|| self.perks(cx));
            if let Some(m) = ui.stats() {
                m.set_player(player);
                m.set_skills(skills);
                if let Some(p) = perks {
                    m.set_perks(p);
                }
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
                let parents = n
                    .parents
                    .iter()
                    .filter_map(|p| nodes.iter().position(|q| q.index == *p))
                    .collect();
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
