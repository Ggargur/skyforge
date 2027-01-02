//! The movement types of the races: how fast each creature walks and
//! runs, what it switches to in combat, sneaking and swimming, and how a
//! flying one flies.
//!
//! # Which types a race moves with
//!
//! A race record can name its movement types: `WKMV` (walk), `RNMV` (run),
//! `SWMV` (swim), `FLMV` (fly), `SNMV` (sneak), the form IDs of `MOVT`
//! records (the layout of xEdit's and UESP's `RACE` definition). Most
//! creature races of `Skyrim.esm` carry them (the dragon's name
//! `Dragon_Default_MT` for the first three and `Dragon_Flying_MT` for
//! `FLMV`); the people, the wolf and the giant do not. A race without them
//! takes the default type named for it (see [`RaceSpeeds::movement`]).
//! `SPMV` (the sprint type, which the netch links) is not followed: the
//! AI has no sprint movement type.
//!
//! # What a type holds
//!
//! The `SPED` floats of a `MOVT` are the left, right, forward and back
//! speeds of the walk and the run (units a second), then how fast it
//! turns (radians a second; xEdit's rotate-in-place walk and run, and
//! while moving). The AI turns an actor at them ([`sky_physics::TurnRates`]).
//!
//! # The player's states
//!
//! A type's `MNAM` is the end of a variable `iState_<MNAM>` of the
//! behavior graphs, whose value is the state a
//! `BSiStateTaggingGenerator` sets while it plays. The player walks and
//! runs at the type of its graph's state ([`RaceSpeeds::states`]): a
//! drawn bow, a raised guard, a swing and sneaking each name their own.
//! The sprint keeps its own speeds ([`crate::physics::movement`]).
//!
//! # Switching
//!
//! The AI moves an actor at its default type's speeds, and at the combat
//! type's while the game has it fight, the sneaking type's while it
//! sneaks and the swimming type's while it swims
//! ([`sky_ai::MovementModes`]); the combat type is the one named
//! `<Stem>CombatRun_MT`, `<Stem>CombatWalk_MT`, `<Stem>Combat_MT`,
//! `<Stem>_Combat` or `<Stem>_1HM_Run` for the stem of the default type
//! (`GiantCombatRun_MT`, `SteamCombat_MT`, `Spriggan_Combat`,
//! `Falmer_1HM_Run`). The game's own rule for when each applies is not
//! public, so when it does is TODO(unverified).

use std::collections::HashMap;

use sky_ai::{FlightSpeeds, MovementModes};
use sky_hkx::graph::Project;
use sky_loadorder::GlobalFormId;
use sky_physics::{Movement, Speeds, TurnRates};
use sky_world::World;

use crate::physics::{SPRINTING_MT, cstr, speeds_from_sped, subrecords, turns_from_sped, u32_at};

/// Walk and run speeds by the `iState` of a behavior graph.
pub type StateSpeeds = HashMap<i32, (Speeds, Speeds)>;

/// Race stems for the types named for another: the type stem and the
/// race stem it also belongs to (`MCrab_Default_MT` is the mudcrab's,
/// `SpiderDefault_MT` the frostbite spider's, `SphereDefault_MT` and
/// `SteamDefault_MT` those of the dwarven sphere and centurion).
const TYPE_ALIASES: [(&str, &str); 4] = [
    ("mcrab", "mudcrab"),
    ("spider", "frostbitespider"),
    ("sphere", "dwarvensphere"),
    ("steam", "dwarvencenturion"),
];

/// Ends of the editor IDs of the types a race moves with by default.
const DEFAULT_ENDS: [&str; 3] = ["_default_mt", "default_mt", "_default"];

/// Ends of the types it moves with in combat, and whether each gives the
/// walk, the run or both.
const COMBAT_ENDS: [(&str, Gait); 5] = [
    ("combatrun_mt", Gait::Run),
    ("combatwalk_mt", Gait::Walk),
    ("combat_mt", Gait::Both),
    ("_combat", Gait::Both),
    ("_1hm_run", Gait::Run),
];

/// The race fields that link a movement type: walk, run, swim, fly,
/// sneak.
const LINKS: [&[u8; 4]; 5] = [b"WKMV", b"RNMV", b"SWMV", b"FLMV", b"SNMV"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gait {
    Walk,
    Run,
    Both,
}

/// One `MOVT` record.
#[derive(Debug, Clone)]
struct MoveType {
    /// Lower-cased editor ID.
    name: String,
    /// Lower-cased `MNAM`: the end of the graphs' `iState_` variable.
    state_name: String,
    walk: Speeds,
    run: Speeds,
    /// How fast it turns; a rate the record lacks is 0 until
    /// [`on_top`] takes the base's.
    turn: TurnRates,
}

impl MoveType {
    fn moves(&self) -> bool {
        self.walk.forward > 0.0 && self.run.forward > 0.0
    }

    /// The type's stem for the default types (`wolf` of `wolf_default_mt`).
    fn default_stem(&self) -> Option<&str> {
        stem_of(&self.name, &DEFAULT_ENDS)
    }
}

fn stem_of<'a>(name: &'a str, ends: &[&str]) -> Option<&'a str> {
    ends.iter()
        .find_map(|end| name.strip_suffix(end))
        .filter(|stem| !stem.is_empty())
}

/// The race stems a type stem answers to: its own and its alias.
fn race_stems(stem: &str) -> Vec<String> {
    let mut v = vec![stem.to_owned()];
    v.extend(
        TYPE_ALIASES
            .iter()
            .filter(|(from, _)| *from == stem)
            .map(|(_, to)| (*to).to_owned()),
    );
    v
}

/// What the AI and the flight take from a race's movement types.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RaceMovement {
    /// The type it moves with by default.
    pub default: Movement,
    /// The types it switches to, and how it flies if it does (`FLMV`).
    pub modes: MovementModes,
}

/// The movement types of the creature races, for the actors that are not
/// the player (see [`RaceSpeeds::movement`]).
#[derive(Debug, Clone, Default)]
pub struct RaceSpeeds {
    types: Vec<MoveType>,
    by_id: HashMap<GlobalFormId, usize>,
}

impl RaceSpeeds {
    /// Reads the `MOVT` records of the load order.
    pub fn read(world: &World<'_>) -> RaceSpeeds {
        let mut out = RaceSpeeds::default();
        for id in world.ids_with_signature(*b"MOVT") {
            let subs = subrecords(world, id);
            let (Some(name), Some(sped)) = (
                subs.iter().find(|(s, _)| s == b"EDID"),
                subs.iter().find(|(s, _)| s == b"SPED"),
            ) else {
                continue;
            };
            let Some((walk, run)) = speeds_from_sped(&sped.1, None) else {
                continue;
            };
            out.by_id.insert(id, out.types.len());
            out.types.push(MoveType {
                name: cstr(&name.1).to_ascii_lowercase(),
                state_name: subs
                    .iter()
                    .find(|(s, _)| s == b"MNAM")
                    .map_or_else(String::new, |(_, d)| cstr(d).to_ascii_lowercase()),
                walk,
                run,
                turn: turns_from_sped(
                    &sped.1,
                    TurnRates {
                        standing_walk: 0.0,
                        standing_run: 0.0,
                        moving_run: 0.0,
                    },
                ),
            });
        }
        out
    }

    /// The speeds of each state `project` names a movement type for, on
    /// top of `base` (a direction a type has no speed for keeps its). A
    /// type that does not move or whose speeds are not numbers is left
    /// out, as is the sprint's, which the sprint gait has.
    pub fn states(&self, project: &Project, base: Movement) -> StateSpeeds {
        let sprint = self.by_id.get(&GlobalFormId::new(0, SPRINTING_MT));
        let finite = |s: &Speeds| {
            [s.forward, s.back, s.left, s.right]
                .iter()
                .all(|v| v.is_finite())
        };
        let mut out = StateSpeeds::new();
        for v in &project.variables {
            let name = v.name.to_ascii_lowercase();
            let Some(name) = name.strip_prefix("istate_").filter(|n| !n.is_empty()) else {
                continue;
            };
            let found = self.types.iter().enumerate().find(|(i, t)| {
                t.state_name == name
                    && Some(i) != sprint
                    && t.moves()
                    && finite(&t.walk)
                    && finite(&t.run)
            });
            if let Some((_, t)) = found {
                // As the initial value has it: the graphs never write it.
                let m = on_top(&t.walk, &t.run, base, base.turn, None);
                out.insert(v.initial as i32, (m.walk, m.run));
            }
        }
        out
    }

    fn by_name(&self, name: &str) -> Option<&MoveType> {
        self.types.iter().find(|t| t.name == name)
    }

    /// The default type of a race by its editor ID: the type whose stem
    /// (or the race stem it answers to) the ID holds as a word, the
    /// longest stem first.
    fn named_for(&self, edid: &str) -> Option<&MoveType> {
        self.types
            .iter()
            .filter(|t| t.moves())
            .filter_map(|t| {
                let stem = t.default_stem()?;
                let best = race_stems(stem)
                    .into_iter()
                    .filter(|s| has_word(edid, s))
                    .map(|s| s.len())
                    .max()?;
                Some((best, t))
            })
            .max_by_key(|(len, _)| *len)
            .map(|(_, t)| t)
    }

    /// The combat types of a default type's stem: the one that gives
    /// the walk and the one that gives the run.
    fn combat_of(&self, stem: &str) -> (Option<&MoveType>, Option<&MoveType>) {
        let (mut walk, mut run) = (None, None);
        for t in self.types.iter().filter(|t| t.moves()) {
            for (end, gait) in COMBAT_ENDS {
                if stem_of(&t.name, &[end]) != Some(stem) {
                    continue;
                }
                if matches!(gait, Gait::Walk | Gait::Both) && walk.is_none() {
                    walk = Some(t);
                }
                if matches!(gait, Gait::Run | Gait::Both) && run.is_none() {
                    run = Some(t);
                }
            }
        }
        (walk, run)
    }

    /// The types `race` names, by field (`WKMV`, `RNMV`, `SWMV`, `FLMV`,
    /// `SNMV`), in [`LINKS`] order.
    fn linked(
        &self,
        world: &World<'_>,
        race: GlobalFormId,
        subs: &[([u8; 4], Vec<u8>)],
    ) -> [Option<&MoveType>; 5] {
        let plugin = world.winner(race).unwrap_or(0);
        LINKS.map(|field| {
            let raw = subs
                .iter()
                .find(|(s, _)| s == field)
                .and_then(|(_, d)| u32_at(d, 0))?;
            let id = world.load_order().resolve(plugin, raw).ok()?;
            self.by_id.get(&id).map(|&i| &self.types[i])
        })
    }

    /// The movement types of `race`, on top of `base` (the people's
    /// `NPC_Default_MT`, which a direction a type has no speed for keeps).
    ///
    /// A race that names its types (`WKMV`, `RNMV`...) gets them: the walk
    /// of its walk type and the run of its run type are the default,
    /// `SNMV`, `SWMV` its sneaking and swimming types, `FLMV` the flight.
    /// One that does not takes the default type named for it:
    /// the type whose editor ID, `<Stem>_Default_MT`, `<Stem>Default_MT`
    /// or `<Stem>_Default`, has its stem as a word of the race's own
    /// (the longest: `WolfRace`, `WolfSpiritRace` and `C06WolfSpiritRace`
    /// take `Wolf_Default_MT`, `DragonPriestRace` the dragon priest's, not
    /// the dragon's; `NordRace` is not a type `N_Default`'s), where a few
    /// types answer to another race's stem too (`TYPE_ALIASES`). A race
    /// with none keeps `base`. This follows the editor IDs for the races
    /// that name no types: the game's own link for them (the race's
    /// `MTNM` names, the graph's) is TODO(unverified).
    ///
    /// The default run is the type's, except that a type without a run
    /// faster than its walk, and slower than `base`'s run, runs at the
    /// people's when the race has no combat type: the run of a type with
    /// none is a walk. A giant has one, and chases at its combat run, but
    /// its default type's run is its walk's.
    pub fn movement(&self, world: &World<'_>, race: GlobalFormId, base: Movement) -> RaceMovement {
        let subs = subrecords(world, race);
        let edid = subs
            .iter()
            .find(|(s, _)| s == b"EDID")
            .map(|(_, d)| cstr(d))
            .unwrap_or_default();
        let [walk_t, run_t, swim_t, fly_t, sneak_t] = self.linked(world, race, &subs);
        let named;
        let (walk_type, run_type) = match (walk_t, run_t) {
            (None, None) => {
                named = self.named_for(&edid);
                (named, named)
            }
            (w, r) => (w.or(r), r.or(w)),
        };
        let (Some(walk_type), Some(run_type)) = (walk_type, run_type) else {
            return RaceMovement {
                default: base,
                modes: MovementModes::default(),
            };
        };
        // The combat types belong to the default type's stem.
        let (combat_walk, combat_run) = walk_type
            .default_stem()
            .or_else(|| run_type.default_stem())
            .map_or((None, None), |s| self.combat_of(s));
        let has_combat = combat_walk.is_some() || combat_run.is_some();
        let keeps_run = run_type.run.forward <= run_type.walk.forward
            && run_type.run.forward < base.run.forward
            && !has_combat;
        // The walk's rate on the spot is the walk type's, the two of the
        // run the run type's.
        let turns = |walk: &MoveType, run: &MoveType| TurnRates {
            standing_walk: walk.turn.standing_walk,
            ..run.turn
        };
        let default = on_top(
            &walk_type.walk,
            &run_type.run,
            base,
            turns(walk_type, run_type),
            keeps_run.then_some(base.run),
        );
        let combat = has_combat.then(|| {
            on_top(
                &combat_walk.map_or(walk_type.walk, |t| t.walk),
                &combat_run.map_or(run_type.run, |t| t.run),
                base,
                turns(
                    combat_walk.unwrap_or(walk_type),
                    combat_run.unwrap_or(run_type),
                ),
                None,
            )
        });
        let of_type = |t: Option<&MoveType>| t.map(|t| on_top(&t.walk, &t.run, base, t.turn, None));
        let flight = fly_t.filter(|t| t.moves()).map(|t| FlightSpeeds {
            cruise: t.walk.forward,
            fast: t.run.forward,
            turn: positive(t.turn.standing_walk, FlightSpeeds::default().turn),
            hover_turn: self
                .hovering(t)
                .map_or(t.turn.standing_walk * 0.5, |h| h.turn.standing_walk),
        });
        RaceMovement {
            default,
            modes: MovementModes {
                combat,
                sneak: of_type(sneak_t),
                swim: of_type(swim_t),
                flight,
            },
        }
    }

    /// The hovering type that goes with a flying one (`Dragon_Flying_MT`,
    /// `Dragon_Hovering_MT`), by name.
    fn hovering(&self, flying: &MoveType) -> Option<&MoveType> {
        let name = flying.name.replace("flying", "hovering");
        (name != flying.name)
            .then(|| self.by_name(&name))
            .flatten()
            .filter(|t| t.turn.standing_walk > 0.0)
    }

    /// `base` with the walk and run of the movement types of `race` (see
    /// [`RaceSpeeds::movement`]): a wolf runs at the wolf's 556 units a
    /// second, where an NPC runs at 370.
    pub fn of(&self, world: &World<'_>, race: GlobalFormId, base: Movement) -> Movement {
        self.movement(world, race, base).default
    }
}

fn positive(v: f32, or: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { or }
}

/// Movement made of a type's walk and run on top of `base`: a direction
/// the type has no speed for (the four-legged creatures' left and right)
/// keeps the base's, so a wolf strafes at the people's 80 and 370. The
/// sprint is the run. `run_of_base` replaces the run by the base's. A
/// turn rate the type lacks is the base's too.
fn on_top(
    walk: &Speeds,
    run: &Speeds,
    base: Movement,
    turn: TurnRates,
    run_of_base: Option<Speeds>,
) -> Movement {
    let keep = |v: f32, b: f32| if v > 0.0 { v } else { b };
    let fill = |s: &Speeds, b: Speeds| Speeds {
        forward: s.forward,
        back: keep(s.back, b.back),
        left: keep(s.left, b.left),
        right: keep(s.right, b.right),
    };
    let walker = run_of_base.is_some();
    let run = run_of_base.unwrap_or_else(|| fill(run, base.run));
    Movement {
        walk: fill(walk, base.walk),
        run,
        sprint: if walker { base.sprint } else { run },
        turn: TurnRates {
            standing_walk: keep(turn.standing_walk, base.turn.standing_walk),
            standing_run: keep(turn.standing_run, base.turn.standing_run),
            moving_run: keep(turn.moving_run, base.turn.moving_run),
        },
        ..base
    }
}

/// Whether `stem` (lower case) is a word of the editor ID `edid`: it
/// starts the ID, a capital, or something that is not a letter (`C06Wolf`,
/// `UndeadDragon`, `cc_MudcrabRace`), and the letter after it is not a
/// small one (`NordRace` has no `N` word, `WolfSpiritRace` has `Wolf`).
fn has_word(edid: &str, stem: &str) -> bool {
    let lower = edid.to_ascii_lowercase();
    let b = edid.as_bytes();
    lower.match_indices(stem).any(|(i, _)| {
        let start = i == 0 || !b[i - 1].is_ascii_alphabetic() || b[i].is_ascii_uppercase();
        let end = b
            .get(i + stem.len())
            .is_none_or(|c| !c.is_ascii_lowercase());
        start && end
    })
}
