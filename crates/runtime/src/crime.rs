//! Crime: the factions that keep a bounty on the player, the crimes it
//! commits and who saw them; and what the game tells the runtime of who
//! sneaks, blocks and has detected whom, for conditions and scripts.
//!
//! # Records (UESP "Skyrim Mod:Mod File Format/FACT", the xEdit
//! definitions)
//!
//! A [`CrimeFaction`] is a `FACT` reduced to its crime data: the "track
//! crime" and "ignore" flags, the gold each crime costs (`CRVA`, or the
//! game settings when the faction has "crime gold: use defaults"), and
//! its jail marker and containers. An actor's crime faction is its
//! `NPC_`'s `CRIF` (through the "Use Factions" template flag) unless a
//! script set another (`SetCrimeFaction`).
//!
//! # Bounty (UESP "Skyrim:Crime")
//!
//! A crime against an actor whose crime faction tracks crime adds its
//! gold to the player's bounty with that faction, when someone saw it:
//! the game says who ([`Runtime::commit_crime`](crate::Runtime::commit_crime)). The bounty is kept apart
//! for violent crimes (assault, murder) and the others, as the script
//! functions read it. A crime is remembered with its witnesses: when the
//! last of them dies, its gold comes off again ("Last witness killed").
//! The runtime announces neither: the game does, from the crime events,
//! with the game settings' texts and the faction's display name.
//!
//! Paying ([`Runtime::pay_crime_gold`](crate::Runtime::pay_crime_gold)) takes the gold from the player and
//! clears the bounty; jail ([`Runtime::send_player_to_jail`](crate::Runtime::send_player_to_jail)) clears it and
//! puts the player at the faction's jail marker. Both are what the
//! guards' dialogue calls through `Faction.PlayerPayCrimeGold` and
//! `Faction.SendPlayerToJail`. The native `PlayerPayCrimeGold` also takes
//! the stolen goods unless asked not to (the Creation Kit wiki's
//! `PlayerPayCrimeGold - Faction`: `abRemoveStolenItems`, true by
//! default).
//!
//! # Jail (UESP "Skyrim:Crime", the Creation Kit wiki's game settings)
//!
//! The sentence is the bounty over `iCrimeDaysInPrisonMod` (100) days, at
//! most `iCrimeMaxNumberofDaysinJail` (7): a bounty of 700 or more gets
//! the longest. The stolen goods go to the faction's stolen goods
//! container (`STOL`) and, when the guards' script asks for it, the rest
//! of what the player carries (gold stays) to its inventory container
//! (`PLCN`), the evidence chest. A faction without the container takes
//! nothing. The player serves the sentence by sleeping in the cell's bed
//! ([`Runtime::serve_sentence`](crate::Runtime::serve_sentence)): the
//! days pass, the progress towards the next level is lost in some of the
//! skills (all of them after seven days; levels already gained stay), what
//! was put in the evidence chest comes back and the player is put at the
//! faction's jail marker outside. A player who leaves the cell instead
//! ([`Runtime::escape_jail`](crate::Runtime::escape_jail)) has its bounty
//! back, with the escape gold on top, and its things stay in the chest.
//!
//! The faction's jail outfit (`JOUT`, an `OTFT`) is put on the player
//! once its things are in the chest (UESP: the prisoner is stripped and
//! given prison clothes; the Creation Kit wiki's faction page: "Jail
//! Outfit" is what the faction's prisoners wear). The clothes go, and the
//! armor and weapons worn before are worn again, when the sentence ends
//! ([`Sentence::worn`]). `GetDaysInJail` answers the days of the sentence
//! being served, and 0 out of jail, again after it is served or escaped
//! (CK wiki "GetDaysInJail"). TODO(unverified): that the clothes are
//! given only when the rest is taken, and that they are taken off at the
//! release and stay on in an escape.
//!
//! # Guards
//!
//! TODO(unverified): what makes an actor a guard. The Creation Kit wiki's
//! `IsGuard` page says the actor's class is marked as guard, but the
//! `CLAS` record has no such field in Skyrim; the page's talk section
//! reports that membership of the faction `IsGuardFaction` is what the
//! editor's own guards share. That faction (by editor id) is what
//! [`Runtime::is_guard`](crate::Runtime::is_guard) checks.
//!
//! The default crime gold values (40 assault, 1000 murder, 5 trespass,
//! 25 pickpocket, 100 escape, half an item's value for theft) are UESP
//! "Skyrim:Crime"'s; the masters set only `iCrimeGoldWerewolf`. Which
//! witnesses report (here: whoever the game names) is not modelled.
//!
//! TODO(unverified): the sentence is rounded up and is at least a day;
//! how many skills lose their progress for each day (here the share of
//! the days over the longest sentence; UESP gives only the two ends,
//! some for a short sentence and all after seven days) and which ones
//! (here a pick seeded by the day and the faction); that the escape gold
//! is added when the player leaves the cell; that a jail whose marker
//! does not link into a cell (or the script's `abRealJail = false`) is
//! served at once; that all but the gold goes to the evidence chest.

use crate::regard::attacks_on_sight;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_records::social::{
    FACT_CRIME_GOLD_DEFAULTS, FACT_DO_NOT_REPORT, FACT_IGNORE_ASSAULT, FACT_IGNORE_MURDER,
    FACT_IGNORE_PICKPOCKET, FACT_IGNORE_STEALING, FACT_IGNORE_TRESPASS, FACT_IGNORE_WEREWOLF,
    FACT_TRACK_CRIME,
};
use sky_records::{Fact, RecordView};

use crate::inventory::{HAND_LEFT, HAND_RIGHT, MAX_COUNT};
use crate::state::{Command, State};
use sky_world::actors::{ActorRecords, Form};

/// Factions with a bounty, and crimes remembered, at most.
pub const MAX_BOUNTIES: usize = 4096;
pub const MAX_CRIMES: usize = 1024;
/// Witnesses remembered for one crime at most.
pub const MAX_WITNESSES: usize = 64;
/// A bounty never goes past this.
pub const MAX_BOUNTY: u32 = 100_000_000;
/// Crime events kept until the game takes them.
pub const MAX_CRIME_EVENTS: usize = 256;
/// Cells `Cell.SetPublic` can keep; the game's scripts name a few dozen.
pub const MAX_PUBLIC_CELLS: usize = 1024;
/// Detection pairs kept at most.
pub const MAX_DETECTIONS: usize = 65_536;
/// The gold form (`Gold001`), in `Skyrim.esm`.
pub const GOLD: u32 = 0xF;
/// A sentence is never longer than this many days (a plugin's setting is
/// held to it, and so is a save's).
pub const MAX_JAIL_DAYS: u32 = 365;
/// Kinds of items the evidence chest holds for one sentence at most.
pub const MAX_TAKEN: usize = 4096;
/// Kinds of items a jail outfit gives at most.
pub const MAX_OUTFIT: usize = 64;

/// What a crime is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CrimeKind {
    Assault,
    Murder,
    Trespass,
    Pickpocket,
    /// Stealing something worth this much.
    Theft(f32),
    /// Breaking out of jail.
    Escape,
    Werewolf,
}

impl CrimeKind {
    /// Whether its gold goes to the violent part of a bounty.
    pub fn violent(self) -> bool {
        matches!(
            self,
            CrimeKind::Assault | CrimeKind::Murder | CrimeKind::Werewolf
        )
    }

    fn ignored_by(self, flags: u32) -> bool {
        let flag = match self {
            CrimeKind::Assault => FACT_IGNORE_ASSAULT,
            CrimeKind::Murder => FACT_IGNORE_MURDER,
            CrimeKind::Trespass => FACT_IGNORE_TRESPASS,
            CrimeKind::Pickpocket => FACT_IGNORE_PICKPOCKET,
            CrimeKind::Theft(_) => FACT_IGNORE_STEALING,
            CrimeKind::Werewolf => FACT_IGNORE_WEREWOLF,
            CrimeKind::Escape => 0,
        };
        flags & flag != 0
    }
}

/// What each crime costs (the game settings; a faction's own with
/// `CRVA`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrimeGold {
    pub assault: u32,
    pub murder: u32,
    pub trespass: u32,
    pub pickpocket: u32,
    pub escape: u32,
    pub werewolf: u32,
    /// Share of a stolen item's value.
    pub steal: f32,
    /// `iCrimeDaysInPrisonMod`: the bounty that makes a day of jail.
    pub jail_gold_per_day: u32,
    /// `iCrimeMaxNumberofDaysinJail`: the longest sentence, in days.
    pub jail_max_days: u32,
}

impl Default for CrimeGold {
    fn default() -> Self {
        CrimeGold {
            assault: 40,
            murder: 1000,
            trespass: 5,
            pickpocket: 25,
            escape: 100,
            werewolf: 1000,
            steal: 0.5,
            jail_gold_per_day: 100,
            jail_max_days: 7,
        }
    }
}

impl CrimeGold {
    /// The game settings (`iCrimeGold*`, `fCrimeGoldSteal`), the
    /// defaults where the load order sets none.
    pub fn from_world(world: &sky_world::World<'_>) -> CrimeGold {
        let d = CrimeGold::default();
        let raw = sky_world::settings::raw_settings(
            world,
            &[
                "iCrimeGoldAttack",
                "iCrimeGoldMurder",
                "iCrimeGoldTrespass",
                "iCrimeGoldPickpocket",
                "iCrimeGoldEscape",
                "iCrimeGoldWerewolf",
                "fCrimeGoldSteal",
                "iCrimeDaysInPrisonMod",
                "iCrimeMaxNumberofDaysinJail",
            ],
        );
        let int = |i: usize, x: u32| {
            raw[i]
                .map(i32::from_le_bytes)
                .and_then(|v| u32::try_from(v).ok())
                .map_or(x, |v| v.min(MAX_BOUNTY))
        };
        CrimeGold {
            assault: int(0, d.assault),
            murder: int(1, d.murder),
            trespass: int(2, d.trespass),
            pickpocket: int(3, d.pickpocket),
            escape: int(4, d.escape),
            werewolf: int(5, d.werewolf),
            steal: raw[6]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(d.steal),
            jail_gold_per_day: int(7, d.jail_gold_per_day).max(1),
            jail_max_days: int(8, d.jail_max_days).clamp(1, MAX_JAIL_DAYS),
        }
    }

    /// The days of jail a bounty of `gold` comes to: the bounty over
    /// `iCrimeDaysInPrisonMod`, at least a day and at most
    /// `iCrimeMaxNumberofDaysinJail`.
    pub fn jail_days(&self, gold: u32) -> u32 {
        gold.div_ceil(self.jail_gold_per_day.max(1))
            .clamp(1, self.jail_max_days.clamp(1, MAX_JAIL_DAYS))
    }

    /// What `kind` costs.
    pub fn of(&self, kind: CrimeKind) -> u32 {
        match kind {
            CrimeKind::Assault => self.assault,
            CrimeKind::Murder => self.murder,
            CrimeKind::Trespass => self.trespass,
            CrimeKind::Pickpocket => self.pickpocket,
            CrimeKind::Escape => self.escape,
            CrimeKind::Werewolf => self.werewolf,
            CrimeKind::Theft(value) => {
                let v = value * self.steal;
                if v.is_finite() && v > 0.0 {
                    (v.round() as u32).min(MAX_BOUNTY)
                } else {
                    0
                }
            }
        }
    }
}

/// The skills whose progress towards the next level a sentence of `days`
/// (of `longest` at most) clears: the share of them that the days are of
/// the longest sentence, rounded up, so a week clears all of them and a
/// day some. Which ones comes from `seed`. UESP says only that the
/// longer the sentence the more skills lose, and that seven days clear
/// them all (TODO(unverified): the rule between).
pub fn jail_skill_loss(days: u32, longest: u32, seed: u64) -> Vec<&'static str> {
    let all = crate::progression::SKILLS;
    let n = (all.len() as u64 * u64::from(days.min(longest.max(1))))
        .div_ceil(u64::from(longest.max(1))) as usize;
    let mut order: Vec<&'static str> = all.iter().map(|s| s.av).collect();
    // A shuffle from a splitmix64 stream.
    let mut x = seed;
    for i in (1..order.len()).rev() {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        order.swap(i, (z % (i as u64 + 1)) as usize);
    }
    order.truncate(n.min(all.len()));
    order
}

/// A `FACT`'s crime data.
#[derive(Debug, Clone, PartialEq)]
pub struct CrimeFaction {
    pub id: GlobalFormId,
    pub edid: String,
    pub flags: u32,
    /// Its own gold values (`CRVA`), unless it uses the defaults.
    pub gold: Option<CrimeGold>,
    /// `CRVA`: its guards arrest, and attack on sight.
    pub arrest: bool,
    pub attack_on_sight: bool,
    pub jail_marker: Option<GlobalFormId>,
    pub wait_marker: Option<GlobalFormId>,
    pub stolen_goods: Option<GlobalFormId>,
    pub player_inventory: Option<GlobalFormId>,
    /// `CRGR`: the form list of factions that share its crimes.
    pub crime_group: Option<GlobalFormId>,
    pub jail_outfit: Option<GlobalFormId>,
}

impl CrimeFaction {
    /// Whether it keeps a bounty.
    pub fn tracks_crime(&self) -> bool {
        self.flags & FACT_TRACK_CRIME != 0
    }
}

/// The player's bounty with one faction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Bounty {
    pub violent: u32,
    pub nonviolent: u32,
}

impl Bounty {
    pub fn total(self) -> u32 {
        self.violent.saturating_add(self.nonviolent)
    }
}

/// A crime with the witnesses still alive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrimeRecord {
    pub faction: GlobalFormId,
    pub gold: u32,
    pub violent: bool,
    pub witnesses: Vec<GlobalFormId>,
}

/// What happened, for the game.
#[derive(Debug, Clone, PartialEq)]
pub enum CrimeEvent {
    /// A bounty was added for a crime someone saw.
    Committed {
        kind: CrimeKind,
        faction: GlobalFormId,
        gold: u32,
        victim: Option<GlobalFormId>,
    },
    /// The last witness of a crime died: its gold came off.
    WitnessesGone { faction: GlobalFormId, gold: u32 },
    /// The player paid its bounty.
    Paid { faction: GlobalFormId, gold: u32 },
    /// The player went to jail. `marker` is the faction's jail marker
    /// (`JAIL`, outside the jail in vanilla); `arrival` is where the
    /// player goes: through the marker's `XTEL` into the jail (vanilla's
    /// exterior prison markers are linked to the prison marker in the
    /// jail cell, as load doors are), else at the marker itself.
    Jailed {
        faction: GlobalFormId,
        marker: Option<GlobalFormId>,
        arrival: Option<crate::Teleport>,
    },
    /// The player served its sentence (slept it away, or it was served at
    /// once): `days` passed, the progress of the skills in `lost` was
    /// cleared, its things came back, and it goes to `release` (the
    /// faction's jail marker, outside).
    Served {
        faction: GlobalFormId,
        days: u32,
        lost: Vec<&'static str>,
        release: Option<crate::Teleport>,
    },
    /// The player left the jail without serving: its bounty is back,
    /// `gold` of it for the escape.
    Escaped { faction: GlobalFormId, gold: u32 },
    /// The player refused arrest (`SetPlayerResistingArrest`): the
    /// faction's guards attack.
    Resisted { faction: GlobalFormId },
    /// A script raised an alarm (`SendAssaultAlarm`,
    /// `SendTrespassAlarm`): the game decides who saw.
    Alarm {
        kind: CrimeKind,
        victim: GlobalFormId,
    },
}

/// What [`State::confiscate`] took.
struct Confiscated {
    chest: Option<GlobalFormId>,
    taken: Vec<(GlobalFormId, u32)>,
    worn: Vec<GlobalFormId>,
    hands: [Option<GlobalFormId>; 2],
}

/// The sentence the player is serving, from its arrest to its release or
/// escape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sentence {
    pub faction: GlobalFormId,
    /// The bounty it was for: given back, with the escape gold, when the
    /// player leaves the cell.
    pub bounty: Bounty,
    /// Days to serve.
    pub days: u32,
    /// The interior the cell is in, once the player has arrived there
    /// (the game tells, [`Runtime::set_jail_cell`](crate::Runtime::set_jail_cell)).
    pub cell: Option<GlobalFormId>,
    /// The faction's jail marker: where the release puts the player.
    pub release: Option<GlobalFormId>,
    /// The evidence chest and what was put in it for the player to have
    /// back, by item (the stolen goods stay in their own container).
    pub chest: Option<GlobalFormId>,
    pub taken: Vec<(GlobalFormId, u32)>,
    /// What of `taken` the player wore, to wear again when it comes
    /// back: armor and clothes, and what each hand held.
    pub worn: Vec<GlobalFormId>,
    pub hands: [Option<GlobalFormId>; 2],
    /// The faction's jail outfit (`JOUT`) as given to the player, to be
    /// taken off and away when the sentence ends.
    pub outfit: Vec<(GlobalFormId, u32)>,
}

impl Sentence {
    /// What a decoder refuses: no days or more than a sentence can be,
    /// a bounty or count past the bounds, more kinds of items than there
    /// can be, an item twice, things taken to a chest that is not named,
    /// something worn or held that was not taken.
    pub fn check(&self) -> Result<(), String> {
        if self.days == 0 || self.days > MAX_JAIL_DAYS {
            return Err(format!("a sentence of {} days", self.days));
        }
        if self.bounty.violent > MAX_BOUNTY || self.bounty.nonviolent > MAX_BOUNTY {
            return Err("a bounty past the most there can be".into());
        }
        if self.taken.len() > MAX_TAKEN {
            return Err(format!("{} items in the evidence chest", self.taken.len()));
        }
        if self.taken.iter().any(|&(_, n)| n == 0 || n > MAX_COUNT) {
            return Err("an empty or huge stack in the evidence chest".into());
        }
        let mut forms: Vec<_> = self.taken.iter().map(|t| t.0).collect();
        forms.sort_unstable();
        if forms.windows(2).any(|w| w[0] == w[1]) {
            return Err("an item taken twice".into());
        }
        if !self.taken.is_empty() && self.chest.is_none() {
            return Err("items taken to no chest".into());
        }
        if self.worn.len() > MAX_TAKEN || self.outfit.len() > MAX_OUTFIT {
            return Err("more worn things or jail clothes than there can be".into());
        }
        if self.outfit.iter().any(|&(_, n)| n == 0 || n > MAX_COUNT) {
            return Err("an empty or huge stack of jail clothes".into());
        }
        let dupes = |mut v: Vec<GlobalFormId>| {
            v.sort_unstable();
            v.windows(2).any(|w| w[0] == w[1])
        };
        if dupes(self.worn.clone()) || dupes(self.outfit.iter().map(|o| o.0).collect()) {
            return Err("an item worn or given twice".into());
        }
        // Only what was taken can be worn again, and only what was worn
        // can be in a hand: a save may not make the player equip an item
        // that was never confiscated.
        if self
            .worn
            .iter()
            .any(|w| self.taken.iter().all(|t| t.0 != *w))
        {
            return Err("an item worn that was not taken".into());
        }
        if self.hands.iter().flatten().any(|h| !self.worn.contains(h)) {
            return Err("a hand holds an item that was not worn".into());
        }
        Ok(())
    }
}

/// What a save keeps of crime.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CrimeSnapshot {
    /// The sentence being served.
    pub sentence: Option<Sentence>,
    /// Unused, written as 0: saves made before `GetDaysInJail` followed
    /// the sentence have the days of the one served last here.
    pub days_in_jail: u32,
    /// Bounty by faction, sorted: violent, non-violent.
    pub bounties: Vec<(GlobalFormId, u32, u32)>,
    /// Every bounty ever had, by faction: violent, non-violent.
    pub infamy: Vec<(GlobalFormId, u32, u32)>,
    pub crimes: Vec<CrimeRecord>,
    /// Factions whose arrest the player resists, sorted.
    pub resisting: Vec<GlobalFormId>,
    /// Actors the player attacked first, sorted.
    pub assaulted: Vec<GlobalFormId>,
    /// Cells scripts made public (true) or private, sorted.
    pub publics: Vec<(GlobalFormId, bool)>,
}

#[derive(Default)]
pub(crate) struct CrimeData {
    factions: HashMap<GlobalFormId, Option<Arc<CrimeFaction>>>,
    /// Each base's crime faction and race, its templates resolved.
    bases: HashMap<GlobalFormId, (Option<GlobalFormId>, Option<GlobalFormId>)>,
    pub(crate) settings: CrimeGold,
    pub(crate) bounties: BTreeMap<GlobalFormId, Bounty>,
    pub(crate) infamy: BTreeMap<GlobalFormId, Bounty>,
    pub(crate) crimes: Vec<CrimeRecord>,
    pub(crate) resisting: BTreeSet<GlobalFormId>,
    /// Actors the player attacked first: what they do to it since is
    /// self-defence.
    pub(crate) assaulted: BTreeSet<GlobalFormId>,
    /// `IsGuardFaction`, looked up on first use.
    guard_faction: Option<Option<GlobalFormId>>,
    events: Vec<CrimeEvent>,
    /// Actors the player attacked first and has since killed, however:
    /// the game reports their murder with its witnesses
    /// ([`State::take_murders`]).
    murders: Vec<GlobalFormId>,
    /// Victims of reported murders whose death the story manager has not
    /// heard of yet: only those whose `Command::Died` still waits.
    reported_murders: Vec<GlobalFormId>,
    /// The sentence the player serves.
    pub(crate) sentence: Option<Sentence>,
    /// The interior the jail's marker leads to while the player has not
    /// arrived there yet (not saved: a loaded game finds the cell by
    /// where the player is).
    jail_destination: Option<GlobalFormId>,
    /// Who sneaks and who blocks, as the game last said.
    sneaking: HashSet<GlobalFormId>,
    /// The player sprints.
    sprinting: bool,
    blocking: HashSet<GlobalFormId>,
    /// The type (an attack data's keyword) of the attack each actor
    /// makes, as the game last said.
    attacks: HashMap<GlobalFormId, GlobalFormId>,
    /// Who sleeps (in a bed), as the game last said.
    sleeping: HashSet<GlobalFormId>,
    /// What each actor on furniture does with it, as the game last said;
    /// None until the game says it at all.
    furniture: Option<HashMap<GlobalFormId, sky_conditions::FurnitureUse>>,
    /// Detector and detected, as the game last said.
    detects: HashSet<(GlobalFormId, GlobalFormId)>,
    /// The player is where it may not be.
    trespassing: bool,
    /// The guard that asks for the player's arrest now.
    arresting: Option<GlobalFormId>,
    /// Who owns each interior asked about, unless public, as its record
    /// says.
    cells: HashMap<GlobalFormId, Option<(GlobalFormId, Option<i32>)>>,
    /// The cells scripts made public or private (`Cell.SetPublic`).
    publics: BTreeMap<GlobalFormId, bool>,
}

impl CrimeData {
    pub(crate) fn new(settings: CrimeGold) -> CrimeData {
        CrimeData {
            settings,
            ..CrimeData::default()
        }
    }

    /// Every field is named: one added later fails to compile until it
    /// is saved or marked as not needing it.
    pub(crate) fn snapshot(&self) -> CrimeSnapshot {
        let CrimeData {
            // Records, read again on demand.
            factions: _,
            bases: _,
            guard_faction: _,
            settings: _,
            bounties,
            infamy,
            crimes,
            resisting,
            assaulted,
            sentence,
            // The jail's interior: a loaded game finds the cell by where
            // the player is.
            jail_destination: _,
            // Dealt with within the frame.
            events: _,
            murders: _,
            reported_murders: _,
            // The game says them again every frame.
            sneaking: _,
            sprinting: _,
            blocking: _,
            attacks: _,
            sleeping: _,
            furniture: _,
            detects: _,
            trespassing: _,
            arresting: _,
            // Records again.
            cells: _,
            publics,
        } = self;
        let rows = |m: &BTreeMap<GlobalFormId, Bounty>| {
            m.iter()
                .filter(|(_, b)| b.total() > 0)
                .map(|(&f, b)| (f, b.violent, b.nonviolent))
                .collect()
        };
        CrimeSnapshot {
            sentence: sentence.clone(),
            days_in_jail: 0,
            bounties: rows(bounties),
            infamy: rows(infamy),
            crimes: crimes.clone(),
            resisting: resisting.iter().copied().collect(),
            assaulted: assaulted.iter().copied().collect(),
            publics: publics.iter().map(|(&c, &p)| (c, p)).collect(),
        }
    }
}

impl State {
    /// Puts a save's crime state back. A save is untrusted: rows of forms
    /// that are not factions (or actors) are dropped and the bounds hold.
    pub(crate) fn restore_crime(&mut self, snap: &CrimeSnapshot) {
        let c = &mut self.crime;
        c.bounties.clear();
        c.infamy.clear();
        c.crimes.clear();
        c.resisting.clear();
        c.assaulted.clear();
        c.events.clear();
        c.murders.clear();
        c.reported_murders.clear();
        c.sentence = None;
        c.jail_destination = None;
        c.sneaking.clear();
        c.sprinting = false;
        c.blocking.clear();
        c.attacks.clear();
        c.detects.clear();
        c.trespassing = false;
        c.arresting = None;
        c.cells.clear();
        c.publics.clear();
        for &(cell, public) in snap.publics.iter().take(MAX_PUBLIC_CELLS) {
            if self.form_type(cell) == "Cell" {
                self.crime.publics.insert(cell, public);
            }
        }
        let bounty = |v: u32, n: u32| Bounty {
            violent: v.min(MAX_BOUNTY),
            nonviolent: n.min(MAX_BOUNTY),
        };
        for &(f, v, n) in snap.bounties.iter().take(MAX_BOUNTIES) {
            if self.form_type(f) == "Faction" {
                self.crime.bounties.insert(f, bounty(v, n));
            }
        }
        for &(f, v, n) in snap.infamy.iter().take(MAX_BOUNTIES) {
            if self.form_type(f) == "Faction" {
                self.crime.infamy.insert(f, bounty(v, n));
            }
        }
        for r in snap.crimes.iter().take(MAX_CRIMES) {
            if self.form_type(r.faction) != "Faction" {
                continue;
            }
            let witnesses: Vec<GlobalFormId> = r
                .witnesses
                .iter()
                .copied()
                .filter(|&w| self.is_living_kind(w))
                .take(MAX_WITNESSES)
                .collect();
            if witnesses.is_empty() {
                continue;
            }
            self.crime.crimes.push(CrimeRecord {
                faction: r.faction,
                gold: r.gold.min(MAX_BOUNTY),
                violent: r.violent,
                witnesses,
            });
        }
        for &f in snap.resisting.iter().take(MAX_BOUNTIES) {
            if self.form_type(f) == "Faction" {
                self.crime.resisting.insert(f);
            }
        }
        for &a in snap.assaulted.iter().take(MAX_DETECTIONS) {
            if self.is_living_kind(a) {
                self.crime.assaulted.insert(a);
            }
        }
        // A sentence of a faction that is gone is not served; what it
        // names of the world is read again when it is.
        self.crime.sentence = snap
            .sentence
            .as_ref()
            .filter(|s| s.check().is_ok() && self.form_type(s.faction) == "Faction")
            .cloned();
    }

    // ---------------------------------------------------------- records

    /// The crime data of faction `id`; None for anything that is not a
    /// faction.
    pub fn crime_faction_def(&mut self, id: GlobalFormId) -> Option<Arc<CrimeFaction>> {
        if let Some(f) = self.crime.factions.get(&id) {
            return f.clone();
        }
        let world = self.world.clone();
        let order = world.load_order();
        let def = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"FACT" {
                    return None;
                }
                let f = Fact::decode(body, info.localized).ok()?;
                let res = |r: Option<sky_records::FormRef>| {
                    r?.resolve(order, info.plugin)
                        .ok()
                        .filter(|g| *g != GlobalFormId::NULL)
                };
                let flags = f.flags.unwrap_or(0);
                let c = f.crime.unwrap_or_default();
                let d = CrimeGold::default();
                let gold =
                    (f.crime.is_some() && flags & FACT_CRIME_GOLD_DEFAULTS == 0).then(|| {
                        CrimeGold {
                            assault: u32::from(c.assault),
                            murder: u32::from(c.murder),
                            trespass: u32::from(c.trespass),
                            pickpocket: u32::from(c.pickpocket),
                            escape: c.escape.map_or(d.escape, u32::from),
                            werewolf: c.werewolf.map_or(d.werewolf, u32::from),
                            steal: c
                                .steal_multiplier
                                .filter(|v| v.is_finite() && *v >= 0.0)
                                .unwrap_or(d.steal),
                            ..d
                        }
                    });
                Some(CrimeFaction {
                    id,
                    edid: f.edid.to_string(),
                    flags,
                    gold,
                    arrest: c.arrest,
                    attack_on_sight: c.attack_on_sight,
                    jail_marker: res(f.jail_marker),
                    wait_marker: res(f.wait_marker),
                    stolen_goods: res(f.stolen_goods),
                    player_inventory: res(f.player_inventory),
                    crime_group: res(f.crime_group),
                    jail_outfit: res(f.jail_outfit),
                })
            })
            .and_then(Result::ok)
            .flatten()
            .map(Arc::new);
        if self.crime.factions.len() < MAX_BOUNTIES * 4 {
            self.crime.factions.insert(id, def.clone());
        }
        def
    }

    /// The crime faction of `actor`: the one a script set
    /// (`SetCrimeFaction`), else its base's (`CRIF`).
    pub fn actor_crime_faction(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        if let Some(f) = self.reference(actor).and_then(|r| r.crime_faction) {
            return Some(f);
        }
        self.crime_base(actor).0
    }

    /// `actor`'s base's crime faction and race, through its templates
    /// (read once a base).
    fn crime_base(&mut self, actor: GlobalFormId) -> (Option<GlobalFormId>, Option<GlobalFormId>) {
        let Some(base) = self.npc_base(actor) else {
            return (None, None);
        };
        if let Some(&found) = self.crime.bases.get(&base) {
            return found;
        }
        let world = self.world.clone();
        let found = sky_world::actor_stats::base_stats(&*world, base, actor.0, 1)
            .ok()
            .map_or((None, None), |s| (s.crime_faction, s.race));
        if self.crime.bases.len() < crate::magic::MAX_AFFECTED {
            self.crime.bases.insert(base, found);
        }
        found
    }

    /// `IsGuard`: a member of `IsGuardFaction` (see the module docs).
    pub fn is_guard(&mut self, actor: GlobalFormId) -> bool {
        let faction = match self.crime.guard_faction {
            Some(f) => f,
            None => {
                let f = self.find_faction("IsGuardFaction");
                self.crime.guard_faction = Some(f);
                f
            }
        };
        let Some(faction) = faction else {
            return false;
        };
        self.faction_rank(actor, faction).is_some_and(|r| r >= 0)
    }

    /// The faction with this editor id (any case). Walks the factions:
    /// once per name, never in a frame.
    pub fn find_faction(&mut self, edid: &str) -> Option<GlobalFormId> {
        let world = self.world.clone();
        world.ids_with_signature(*b"FACT").into_iter().find(|&id| {
            world
                .with_record(id, |info, body| {
                    Fact::decode(body, info.localized)
                        .is_ok_and(|f| f.edid.eq_ignore_ascii_case(edid))
                })
                .is_some_and(|r| r.unwrap_or(false))
        })
    }

    /// Whether entering interior `cell` through `door` (None: not
    /// through a door, as on a load or a jail) is a trespass: the cell is
    /// private ([`Runtime::private_cell`](crate::Runtime::private_cell)) and the door is locked. Walking
    /// into a house through its open door by day is no crime.
    /// TODO(unverified): UESP "Crime" has trespass in a place entered
    /// through a locked door, one that is off limits, or a shop after its
    /// hours, or where the player stays after being told to leave. Only
    /// the locked door is had here: the door locked as the player
    /// arrives, or one the player picked open and nobody locked or
    /// unlocked since, and no cell flag or hours.
    ///
    /// Called once each time the player comes into an interior: a
    /// picked lock counts for that entry only. Through it again later,
    /// unlocked, is no trespass.
    pub fn trespass_in(&mut self, cell: GlobalFormId, door: Option<GlobalFormId>) -> bool {
        let picked = self.lockpicking.picked_open.take();
        door.is_some_and(|d| picked == Some(d) || self.reference(d).is_some_and(|r| r.locked))
            && self.private_cell(cell)
    }

    /// `Cell.SetPublic`.
    pub(crate) fn set_cell_public(&mut self, cell: GlobalFormId, public: bool) {
        let publics = &mut self.crime.publics;
        if publics.len() < MAX_PUBLIC_CELLS || publics.contains_key(&cell) {
            publics.insert(cell, public);
            self.crime.cells.remove(&cell);
        }
    }

    /// Whether a script made `cell` public.
    pub fn made_public(&self, cell: GlobalFormId) -> bool {
        self.crime.publics.get(&cell) == Some(&true)
    }

    /// Whether interior `cell` is private to the player: someone owns it
    /// (`XOWN`), it is no public area (the record's flag, or what
    /// `Cell.SetPublic` made of it), and the owner is neither the
    /// player nor a faction it is in. Read once a cell.
    pub fn private_cell(&mut self, cell: GlobalFormId) -> bool {
        let owner = match self.crime.cells.get(&cell) {
            Some(o) => *o,
            None => {
                let owner = self.private_owner(cell);
                if self.crime.cells.len() < MAX_DETECTIONS {
                    self.crime.cells.insert(cell, owner);
                }
                owner
            }
        };
        // Membership is asked every time: the player joins and leaves.
        match owner {
            None => false,
            Some((o, _)) if o == self.player_base => false,
            // CK wiki "Interior Data": the required rank is the least a member
            // needs for the cell.
            Some((o, rank)) if self.form_type(o) == "Faction" => {
                let need = rank.unwrap_or(0).max(0);
                self.faction_rank(self.player, o).is_none_or(|r| r < need)
            }
            Some(_) => true,
        }
    }

    /// Who owns interior `cell`, unless it is public. Read once a cell.
    fn private_owner(&mut self, cell: GlobalFormId) -> Option<(GlobalFormId, Option<i32>)> {
        // What a script set stands for the record's public area flag.
        let set = self.crime.publics.get(&cell).copied();
        let world = self.world.clone();
        let order = world.load_order();
        world
            .with_record(cell, |info, body| {
                if info.signature.0 != *b"CELL" {
                    return None;
                }
                let c = sky_records::Cell::decode(body, info.localized).ok()?;
                let flags = c.flags.unwrap_or(0);
                if flags & sky_records::world::CELL_INTERIOR == 0
                    || set.unwrap_or(flags & sky_records::world::CELL_PUBLIC_AREA != 0)
                {
                    return None;
                }
                let owner = c.owner?.resolve(order, info.plugin).ok()?;
                Some((owner, c.owner_rank))
            })
            .and_then(Result::ok)
            .flatten()
    }

    // ----------------------------------------------------------- bounty

    /// The player's bounty with `faction`.
    pub fn crime_gold(&self, faction: GlobalFormId) -> Bounty {
        self.crime
            .bounties
            .get(&faction)
            .copied()
            .unwrap_or_default()
    }

    /// Every bounty the player ever had with `faction` (`GetInfamy`).
    pub fn infamy(&self, faction: GlobalFormId) -> Bounty {
        self.crime.infamy.get(&faction).copied().unwrap_or_default()
    }

    /// The factions the player has a bounty with and whether it resists
    /// their arrest, into `out` (as it was, with what it held cleared):
    /// for a frame, without allocating.
    pub fn wanted_into(&self, out: &mut Vec<(GlobalFormId, bool)>) {
        out.clear();
        out.extend(
            self.crime
                .bounties
                .iter()
                .filter(|(_, b)| b.total() > 0)
                .map(|(&f, _)| (f, self.crime.resisting.contains(&f))),
        );
    }

    /// The factions the player has a bounty with, and the bounty.
    pub fn bounties(&self) -> Vec<(GlobalFormId, Bounty)> {
        self.crime
            .bounties
            .iter()
            .filter(|(_, b)| b.total() > 0)
            .map(|(&f, &b)| (f, b))
            .collect()
    }

    /// `ModCrimeGold`: adds to (or takes from) a part of the bounty.
    /// False when `faction` is not a faction.
    pub fn mod_crime_gold(&mut self, faction: GlobalFormId, amount: i32, violent: bool) -> bool {
        if self.form_type(faction) != "Faction" {
            return false;
        }
        if !self.crime.bounties.contains_key(&faction) && self.crime.bounties.len() >= MAX_BOUNTIES
        {
            return false;
        }
        let b = self.crime.bounties.entry(faction).or_default();
        let owed = b.total();
        let part = if violent {
            &mut b.violent
        } else {
            &mut b.nonviolent
        };
        *part = part.saturating_add_signed(amount).min(MAX_BOUNTY);
        // A script that clears the bounty settles it as paying does.
        if owed > 0 && b.total() == 0 {
            self.forget_crimes(faction);
        }
        if amount > 0 && self.crime.infamy.len() < MAX_BOUNTIES {
            let i = self.crime.infamy.entry(faction).or_default();
            let part = if violent {
                &mut i.violent
            } else {
                &mut i.nonviolent
            };
            *part = part.saturating_add(amount as u32).min(MAX_BOUNTY);
        }
        true
    }

    /// `SetCrimeGold` and `SetCrimeGoldViolent`: one part of the bounty.
    pub fn set_crime_gold(&mut self, faction: GlobalFormId, amount: i32, violent: bool) -> bool {
        let now = self.crime_gold(faction);
        let have = if violent { now.violent } else { now.nonviolent };
        let want = amount.clamp(0, MAX_BOUNTY as i32);
        self.mod_crime_gold(faction, want - have as i32, violent)
    }

    fn clear_bounty(&mut self, faction: GlobalFormId) -> u32 {
        let had = self.crime.bounties.remove(&faction).unwrap_or_default();
        self.forget_crimes(faction);
        had.total()
    }

    /// The bounty with `faction` is settled: its crimes and their witnesses
    /// are forgotten (a later death takes nothing from a new bounty), and
    /// so is the resisting of its arrest.
    fn forget_crimes(&mut self, faction: GlobalFormId) {
        self.crime.crimes.retain(|c| c.faction != faction);
        self.crime.resisting.remove(&faction);
        self.forget_assaults(faction);
    }

    /// The bounty with `faction` was settled: what the player did to its
    /// actors is paid for, so hurting one of them again is a new crime (or
    /// none). An owned animal whose faction only a witness gave is
    /// forgotten with any.
    fn forget_assaults(&mut self, faction: GlobalFormId) {
        let marked: Vec<GlobalFormId> = self.crime.assaulted.iter().copied().collect();
        for actor in marked {
            let theirs = match self.actor_crime_faction(actor) {
                Some(f) => f == faction,
                None => {
                    self.is_creature(actor)
                        && self.creature_owner(actor).is_some_and(|owner| {
                            self.owner_crime_faction(owner, &[])
                                .is_none_or(|f| f == faction)
                        })
                }
            };
            if theirs {
                self.crime.assaulted.remove(&actor);
            }
        }
    }

    /// Whether `actor` is the player's enemy by its own nature: its
    /// `Aggression` attacks the player on sight (and no magic calms it).
    /// Hurting or killing it is no crime, whoever struck first.
    pub fn attacks_player_on_sight(&mut self, actor: GlobalFormId) -> bool {
        let aggression = self.av_get(actor, "aggression").unwrap_or(0.0);
        aggression >= 1.0
            && !self.magic_flags(actor).calmed
            && attacks_on_sight(aggression, self.regard(actor, self.player))
    }

    fn push_crime_event(&mut self, e: CrimeEvent) {
        if self.crime.events.len() < MAX_CRIME_EVENTS {
            self.crime.events.push(e);
        }
    }

    /// Whether hurting `victim` is a crime at all. A person is always
    /// someone; a creature (its race has not `ActorTypeNPC`) only with a
    /// crime faction or an owner other than the player and the player's
    /// factions (`XOWN`: livestock, pets). Wild animals are nobody's
    /// (UESP "Skyrim:Crime": murder is the killing of a non-hostile
    /// person or domestic animal).
    /// Livestock costs what a person does (UESP "Skyrim:Crime": murder of
    /// an NPC or domestic animal, 1000); player reports give 5 or 45 for
    /// a chicken.
    pub fn harm_is_crime(&mut self, victim: GlobalFormId) -> bool {
        !self.is_creature(victim)
            || self.actor_crime_faction(victim).is_some()
            || self.creature_owner(victim).is_some()
    }

    fn is_creature(&mut self, actor: GlobalFormId) -> bool {
        let person = GlobalFormId::new(0, crate::crafting::KW_ACTOR_TYPE_NPC);
        self.crime_base(actor)
            .1
            .is_some_and(|race| !self.keywords(race).contains(&person))
    }

    fn creature_owner(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        let owner = self.reference(actor).and_then(|r| r.owner)?;
        let own = owner == self.player_base
            || (self.form_type(owner) == "Faction"
                && self
                    .faction_rank(self.player, owner)
                    .is_some_and(|r| r >= 0));
        (!own).then_some(owner)
    }

    /// Takes the victims whose murder is to be reported: those the player
    /// attacked first and killed, by a later blow or anything else of the
    /// player's (a damage effect). Not saved: the game takes them in the
    /// frame they die.
    pub fn take_murders(&mut self) -> Vec<GlobalFormId> {
        std::mem::take(&mut self.crime.murders)
    }

    /// Whether `actor`'s murder was reported, forgetting it.
    pub(crate) fn take_reported_murder(&mut self, actor: GlobalFormId) -> bool {
        let list = &mut self.crime.reported_murders;
        let had = list.contains(&actor);
        list.retain(|v| *v != actor);
        had
    }

    /// An actor died by `killer` (before [`State::witness_died`]).
    pub(crate) fn note_murder(&mut self, actor: GlobalFormId, killer: Option<GlobalFormId>) {
        if killer == Some(self.player)
            && self.crime.assaulted.contains(&actor)
            && !self.attacks_player_on_sight(actor)
            && self.crime.murders.len() < MAX_CRIME_EVENTS
        {
            self.crime.murders.push(actor);
        }
    }

    /// The player committed `kind` against `victim` and `witnesses` saw
    /// it (they say their lines whatever the bounty). Returns the faction
    /// and the gold added to its bounty: nothing without a witness, for a
    /// victim without a crime faction, or for a faction that does not
    /// track crime or ignores this one. Nothing at all, not even a line,
    /// for harm that is no crime ([`State::harm_is_crime`]). An owned
    /// creature without a crime faction is its owner's
    /// ([`State::owner_crime_faction`]).
    pub fn commit_crime(
        &mut self,
        kind: CrimeKind,
        victim: GlobalFormId,
        witnesses: &[GlobalFormId],
    ) -> Option<(GlobalFormId, u32)> {
        if !self.harm_is_crime(victim) {
            return None;
        }
        let mut faction = self.actor_crime_faction(victim);
        if faction.is_none()
            && self.is_creature(victim)
            && let Some(owner) = self.creature_owner(victim)
        {
            faction = self.owner_crime_faction(owner, witnesses);
        }
        let Some(faction) = faction else {
            // No bounty to give, but they saw it.
            self.crime_barks(kind, Some(victim), witnesses, false);
            return None;
        };
        self.commit_crime_with(kind, faction, Some(victim), witnesses)
    }

    /// Like [`Runtime::commit_crime`](crate::Runtime::commit_crime), against `faction` itself (trespass
    /// in a place it owns).
    pub fn commit_crime_with(
        &mut self,
        kind: CrimeKind,
        faction: GlobalFormId,
        victim: Option<GlobalFormId>,
        witnesses: &[GlobalFormId],
    ) -> Option<(GlobalFormId, u32)> {
        if witnesses.is_empty() {
            return None;
        }
        // What they saw, they say whether or not it costs a bounty (the
        // lines of a crime that costs none are the `...NC` ones).
        let gold = self.crime_faction_def(faction).and_then(|def| {
            let costs = def.tracks_crime()
                && !kind.ignored_by(def.flags)
                && !(victim.is_some() && def.flags & FACT_DO_NOT_REPORT != 0);
            costs
                .then(|| def.gold.unwrap_or(self.crime.settings).of(kind))
                .filter(|&g| g > 0)
        });
        self.crime_barks(kind, victim, witnesses, gold.is_some());
        let gold = gold?;
        if !self.mod_crime_gold(faction, gold as i32, kind.violent()) {
            return None;
        }
        // Only while the story manager has yet to hear of the death: a
        // script's `Kill` is handled before the murder is reported.
        if let (CrimeKind::Murder, Some(v)) = (kind, victim)
            && self
                .commands
                .iter()
                .any(|c| matches!(c, Command::Died { actor, .. } if *actor == v))
            && self.crime.reported_murders.len() < MAX_CRIME_EVENTS
        {
            self.crime.reported_murders.push(v);
        }
        // TODO(unverified): the original may also count a crime no one
        // saw, or one that costs nothing.
        match kind {
            CrimeKind::Assault => self.increment_stat("Assaults", 1),
            CrimeKind::Murder => self.increment_stat("Murders", 1),
            CrimeKind::Trespass => self.increment_stat("Trespasses", 1),
            _ => {}
        }
        self.count_bounty(faction, gold);
        if self.crime.crimes.len() >= MAX_CRIMES {
            // The oldest crime can no longer be undone.
            self.crime.crimes.remove(0);
        }
        self.crime.crimes.push(CrimeRecord {
            faction,
            gold,
            violent: kind.violent(),
            witnesses: witnesses.iter().copied().take(MAX_WITNESSES).collect(),
        });
        // The game announces it (`sAddCrimeGold` and the faction's name,
        // which need the string tables): see `CrimeEvent::Committed`.
        self.push_crime_event(CrimeEvent::Committed {
            kind,
            faction,
            gold,
            victim,
        });
        Some((faction, gold))
    }

    /// An actor died: a crime it was the last witness of comes off the
    /// bounty.
    pub(crate) fn witness_died(&mut self, actor: GlobalFormId) {
        self.crime.assaulted.remove(&actor);
        if self.crime.crimes.is_empty() {
            return;
        }
        let mut gone = Vec::new();
        self.crime.crimes.retain_mut(|c| {
            c.witnesses.retain(|w| *w != actor);
            if c.witnesses.is_empty() {
                gone.push((c.faction, c.gold, c.violent));
                false
            } else {
                true
            }
        });
        for (faction, gold, violent) in gone {
            if let Some(b) = self.crime.bounties.get_mut(&faction) {
                let part = if violent {
                    &mut b.violent
                } else {
                    &mut b.nonviolent
                };
                *part = part.saturating_sub(gold);
            }
            self.push_crime_event(CrimeEvent::WitnessesGone { faction, gold });
            // With nothing left owed the arrest resisted is over.
            if self.crime_gold(faction).total() == 0 {
                self.crime.resisting.remove(&faction);
            }
        }
    }

    /// Whether the player carries enough gold for its bounty with
    /// `faction` (`CanPayCrimeGold`).
    pub fn can_pay_crime_gold(&mut self, faction: GlobalFormId) -> bool {
        let gold = self.gold_form();
        let owed = self.crime_gold(faction).total();
        self.item_count(self.player, gold) >= owed
    }

    pub(crate) fn gold_form(&self) -> GlobalFormId {
        GlobalFormId::new(self.player.plugin_index(), GOLD)
    }

    /// `PlayerPayCrimeGold`: the bounty's gold leaves the player (what
    /// it has of it) and the bounty is cleared. Returns the gold owed.
    pub fn pay_crime_gold(&mut self, faction: GlobalFormId) -> u32 {
        let owed = self.clear_bounty(faction);
        if owed > 0 {
            let gold = self.gold_form();
            let player = self.player;
            self.remove_item(player, gold, owed);
        }
        self.push_crime_event(CrimeEvent::Paid {
            faction,
            gold: owed,
        });
        owed
    }

    /// `PlayerPayCrimeGold`'s `abRemoveStolenItems`: the player's stolen
    /// goods go to the faction's stolen goods container (UESP
    /// "Skyrim:Crime": paying takes them as jail does).
    pub(crate) fn take_stolen_goods(&mut self, faction: GlobalFormId) {
        let def = self.crime_faction_def(faction);
        self.confiscate(def.as_deref(), false);
    }

    /// `SendPlayerToJail(abRemoveInventory, abRealJail)`: the bounty is
    /// cleared and the player's stolen goods (and, with `all`, the rest
    /// but the gold) go to the faction's containers. A real jail (the
    /// marker links into a cell) puts the player there to serve the
    /// sentence ([`CrimeEvent::Jailed`], then [`State::serve_sentence`]);
    /// any other is served at once ([`CrimeEvent::Served`]).
    pub fn send_player_to_jail(&mut self, faction: GlobalFormId, all: bool, real: bool) {
        let def = self.crime_faction_def(faction);
        let marker = def.as_ref().and_then(|f| f.jail_marker);
        let bounty = self.crime_gold(faction);
        self.clear_bounty(faction);
        self.increment_stat("Times Jailed", 1);
        self.story_jailed(faction, marker, bounty.total());
        // One sentence at a time: arrested again in the cell, the new
        // one is served at once.
        if self.crime.sentence.is_some() {
            self.serve_sentence();
        }
        let kept = self.confiscate(def.as_deref(), all);
        let arrival = marker.and_then(|m| self.jail_arrival(m));
        let sentence = Sentence {
            faction,
            bounty,
            days: self.crime.settings.jail_days(bounty.total()),
            cell: None,
            release: marker,
            chest: kept.chest,
            taken: kept.taken,
            worn: kept.worn,
            hands: kept.hands,
            outfit: Vec::new(),
        };
        self.crime.jail_destination = None;
        // The cell the marker leads to; one outdoors (a modded jail), or
        // one in no cell at all, is never the interior the player is found
        // in, so the sentence could not be served nor escaped: it is
        // served at once, as at a jail that leads nowhere.
        let destination = arrival.and_then(|a| self.parent_cell(a.destination));
        let outdoors = destination.is_some_and(|c| {
            matches!(
                self.world.cell_space(c),
                Some(sky_world::CellSpace::Exterior { .. })
            )
        });
        if real && arrival.is_some() && destination.is_some() && !outdoors {
            let mut sentence = sentence;
            // Stripped of its gear, the player is dressed as the faction
            // dresses its prisoners.
            if all && def.as_ref().is_some_and(|f| f.player_inventory.is_some()) {
                sentence.outfit = self.dress_prisoner(def.as_deref());
            }
            self.crime.jail_destination = destination;
            self.crime.sentence = Some(sentence);
            self.push_crime_event(CrimeEvent::Jailed {
                faction,
                marker,
                arrival,
            });
        } else {
            self.end_sentence(sentence);
        }
    }

    /// The player's things go to the jail's containers: the stolen ones
    /// to the stolen goods container and, with `all`, the rest but gold
    /// to the evidence chest. Returns the chest and what is in it of the
    /// player's, and what of it was worn.
    fn confiscate(&mut self, def: Option<&CrimeFaction>, all: bool) -> Confiscated {
        let me = self.player;
        let gold = self.gold_form();
        let chest = def.and_then(|f| f.player_inventory);
        let stolen_to = def.and_then(|f| f.stolen_goods);
        // A bound weapon ends here: kept in the chest it would outlast
        // its spell, and so would its arrows (their script takes them).
        if all {
            self.sheathe_bound(me);
        }
        let mut held = self.inventory(me);
        held.items.retain(|&f, _| !self.is_bound_arrow(f));
        let mut taken = Vec::new();
        let mut worn = Vec::new();
        for (&form, &count) in &held.items {
            let stolen = held.stolen_count(form);
            // A quest object stays with him, and a stolen mark on its
            // stack is its own ([`crate::quest_objects`]).
            let free = held.unbound(form, count);
            let clean = (count - stolen).min(free);
            let was_worn = held.equipped.contains(&form);
            // The ones that are not stolen first (what a transfer takes).
            if let Some(c) =
                chest.filter(|_| all && form != gold && clean > 0 && taken.len() < MAX_TAKEN)
            {
                let moved = self.transfer(me, c, form, clean);
                if moved > 0 {
                    taken.push((form, moved));
                    if was_worn {
                        worn.push(form);
                    }
                }
            }
            if let Some(to) = stolen_to.filter(|_| stolen > 0) {
                let have = self.item_count(me, form);
                let left_stolen = self.inventory(me).stolen_count(form).min(have);
                if left_stolen == 0 {
                    continue;
                }
                // Marks are on the stack, not on a copy: as many as are
                // marked go, the plain copies first, and he keeps the
                // improved ones. Unmarked for the move, which would
                // else take the unmarked first, and marked again there.
                let going = left_stolen.min(have.saturating_sub(count - free));
                if let Some(inv) = self.inventories.by_holder.get_mut(&me) {
                    inv.stolen.remove(&form);
                }
                let moved = self.transfer(me, to, form, going);
                if let Some(inv) = self.inventories.by_holder.get_mut(&to) {
                    let held = inv.items.get(&form).copied().unwrap_or(0);
                    let s = inv.stolen.entry(form).or_insert(0);
                    *s = s.saturating_add(moved).min(held);
                }
                let have = self.item_count(me, form);
                if let Some(inv) = self.inventories.by_holder.get_mut(&me)
                    && left_stolen > moved
                {
                    inv.stolen.insert(form, (left_stolen - moved).min(have));
                }
                if was_worn && have > 0 {
                    self.set_equipped(me, form, true);
                }
            }
        }
        let hands = [HAND_LEFT, HAND_RIGHT].map(|h| held.hands[h].filter(|f| worn.contains(f)));
        Confiscated {
            chest: chest.filter(|_| !taken.is_empty()),
            taken,
            worn,
            hands,
        }
    }

    /// The faction's jail outfit (`JOUT`), what its leveled items roll
    /// to at the player's level, goes on the player (stripped by
    /// [`State::confiscate`]). Returns what it was given, to be taken
    /// away when the sentence ends. Nothing for a faction without one.
    fn dress_prisoner(&mut self, def: Option<&CrimeFaction>) -> Vec<(GlobalFormId, u32)> {
        let Some(outfit) = def.and_then(|f| f.jail_outfit) else {
            return Vec::new();
        };
        let me = self.player;
        let Some(Form::Outfit(list)) = self.world.form(outfit) else {
            return Vec::new();
        };
        let entries: Vec<(GlobalFormId, i32)> = list.into_iter().map(|i| (i, 1)).collect();
        let level = self.player_level();
        let seed = self.inventories.seed ^ u64::from(outfit.local_id());
        let rolled = sky_world::items::resolve_items(
            &|id| self.leveled_with_additions(id),
            &entries,
            level,
            seed,
        );
        let mut given = Vec::new();
        for (form, count) in rolled.into_iter().take(MAX_OUTFIT) {
            if self.item_info(form).is_none() {
                continue;
            }
            let added = self.give_quietly(me, form, count, 0);
            if added > 0 {
                self.set_equipped(me, form, true);
                given.push((form, added));
            }
        }
        given
    }

    /// The jail clothes come off and go, what the faction put in the
    /// evidence chest comes back and what was worn is worn again.
    fn return_items(&mut self, s: &Sentence) -> u32 {
        let me = self.player;
        for &(form, n) in &s.outfit {
            self.remove_item(me, form, n);
        }
        let Some(chest) = s.chest else {
            return 0;
        };
        let mut back = 0;
        for &(form, n) in &s.taken {
            let have = self.item_count(chest, form);
            back += self.transfer(chest, me, form, n.min(have));
        }
        for &form in &s.worn {
            // The right first: the first copy back is the one it held.
            let hands: Vec<usize> = [HAND_RIGHT, HAND_LEFT]
                .into_iter()
                .filter(|&h| s.hands[h] == Some(form))
                .collect();
            if hands.is_empty() {
                self.set_equipped(me, form, true);
            }
            for h in hands {
                self.set_hand(me, h, Some(form));
            }
        }
        back
    }

    /// The sentence is over, served or not: its things back, the skills'
    /// progress lost, the player let out at the jail marker.
    fn end_sentence(&mut self, s: Sentence) {
        self.return_items(&s);
        let lost = jail_skill_loss(
            s.days,
            self.crime.settings.jail_max_days,
            self.game_days().to_bits() ^ u64::from(s.faction.local_id()),
        );
        for av in &lost {
            self.barter.skill_xp.remove(*av);
        }
        let release = s.release.and_then(|m| self.jail_release(m));
        self.push_crime_event(CrimeEvent::Served {
            faction: s.faction,
            days: s.days,
            lost,
            release,
        });
    }

    /// The player serves its sentence (sleeps it away): see
    /// [`CrimeEvent::Served`]. False when it serves none.
    pub fn serve_sentence(&mut self) -> bool {
        match self.crime.sentence.take() {
            Some(s) => {
                let days = i32::try_from(s.days).unwrap_or(i32::MAX);
                self.increment_stat("Days Jailed", days);
                self.end_sentence(s);
                true
            }
            None => false,
        }
    }

    /// The player left the jail without serving: its bounty is back with
    /// the escape gold on top (see [`CrimeEvent::Escaped`]); what it
    /// left in the evidence chest stays there. False when it serves no
    /// sentence.
    pub fn escape_jail(&mut self) -> bool {
        let Some(s) = self.crime.sentence.take() else {
            return false;
        };
        let gold = self
            .crime_faction_def(s.faction)
            .and_then(|f| f.gold)
            .unwrap_or(self.crime.settings)
            .of(CrimeKind::Escape);
        self.increment_stat("Jail Escapes", 1);
        self.mod_crime_gold(s.faction, gold as i32, false);
        // The old bounty goes back as it was: it was counted, in the
        // infamy too, as it came; only the escape is new.
        let owed = self.crime.bounties.entry(s.faction).or_default();
        owed.violent = owed
            .violent
            .saturating_add(s.bounty.violent)
            .min(MAX_BOUNTY);
        owed.nonviolent = (owed.nonviolent.saturating_add(s.bounty.nonviolent)).min(MAX_BOUNTY);
        self.count_bounty(s.faction, gold);
        self.push_crime_event(CrimeEvent::Escaped {
            faction: s.faction,
            gold,
        });
        self.story_escaped(s.faction);
        true
    }

    /// The stats of `gold` newly owed to `faction`.
    fn count_bounty(&mut self, faction: GlobalFormId, gold: u32) {
        let added = i32::try_from(gold).unwrap_or(i32::MAX);
        self.increment_stat("Total Lifetime Bounty", added);
        let owed = self.crime_gold(faction).total();
        let owed = i32::try_from(owed).unwrap_or(i32::MAX);
        let more = owed.saturating_sub(self.query_stat("Largest Bounty"));
        if more > 0 {
            self.increment_stat("Largest Bounty", more);
        }
    }

    /// The sentence being served.
    pub fn sentence(&self) -> Option<&Sentence> {
        self.crime.sentence.as_ref()
    }

    /// The player is in the cell of its sentence, in interior `cell`.
    pub fn set_jail_cell(&mut self, cell: Option<GlobalFormId>) {
        if let Some(s) = &mut self.crime.sentence {
            s.cell = cell;
            self.crime.jail_destination = None;
        }
    }

    /// The interior the jail marker leads to, while the sentence has no
    /// cell yet: the one the player is going to. None for a sentence
    /// that has its cell, one loaded from a save, or none.
    pub fn jail_destination(&self) -> Option<GlobalFormId> {
        let s = self.crime.sentence.as_ref()?;
        if s.cell.is_some() {
            return None;
        }
        self.crime.jail_destination
    }

    /// Where jail puts the player for the jail marker `marker`: through
    /// its `XTEL` into the cell. None for a marker that is not linked
    /// (or not placed).
    fn jail_arrival(&mut self, marker: GlobalFormId) -> Option<crate::Teleport> {
        let r = self.reference(marker)?;
        let (destination, position, rotation) = r.teleport?;
        Some(crate::Teleport {
            door: marker,
            destination,
            position,
            rotation,
        })
    }

    /// Where the release puts the player: at the jail marker itself.
    fn jail_release(&mut self, marker: GlobalFormId) -> Option<crate::Teleport> {
        let r = self.reference(marker)?;
        Some(crate::Teleport {
            door: marker,
            destination: marker,
            position: r.position,
            rotation: r.angle,
        })
    }

    /// `SetPlayerResistingArrest` on a guard: its crime faction's guards
    /// attack.
    pub fn resist_arrest(&mut self, guard: GlobalFormId) {
        if let Some(faction) = self.actor_crime_faction(guard) {
            self.crime.resisting.insert(faction);
            self.push_crime_event(CrimeEvent::Resisted { faction });
        }
    }

    /// Whether the player resists arrest by `faction`.
    pub fn resists_arrest(&self, faction: GlobalFormId) -> bool {
        self.crime.resisting.contains(&faction)
    }

    /// A script raised an alarm for a crime against `victim`.
    pub(crate) fn crime_alarm(&mut self, kind: CrimeKind, victim: GlobalFormId) {
        self.push_crime_event(CrimeEvent::Alarm { kind, victim });
    }

    pub fn take_crime_events(&mut self) -> Vec<CrimeEvent> {
        std::mem::take(&mut self.crime.events)
    }

    /// The player attacked `actor` first.
    pub fn note_assaulted(&mut self, actor: GlobalFormId) {
        if self.crime.assaulted.len() < MAX_DETECTIONS {
            self.crime.assaulted.insert(actor);
        }
    }

    pub fn was_assaulted(&self, actor: GlobalFormId) -> bool {
        self.crime.assaulted.contains(&actor)
    }

    // ------------------------------------------- what the game reports

    /// The game says whether `actor` sneaks.
    pub fn set_sneaking(&mut self, actor: GlobalFormId, on: bool) {
        if on {
            if self.crime.sneaking.len() < MAX_DETECTIONS {
                self.crime.sneaking.insert(actor);
            }
        } else {
            self.crime.sneaking.remove(&actor);
        }
    }

    pub fn is_sneaking(&self, actor: GlobalFormId) -> bool {
        self.crime.sneaking.contains(&actor)
    }

    /// The game says whether `actor` sleeps (`GetSleeping`; Night Thief).
    pub fn set_sleeping(&mut self, actor: GlobalFormId, on: bool) {
        if on {
            if self.crime.sleeping.len() < MAX_DETECTIONS {
                self.crime.sleeping.insert(actor);
            }
        } else {
            self.crime.sleeping.remove(&actor);
        }
    }

    pub fn is_sleeping(&self, actor: GlobalFormId) -> bool {
        self.crime.sleeping.contains(&actor)
    }

    /// The game says who is on furniture and how (`GetSitting`,
    /// `IsFurnitureAnimType`, `IsFurnitureEntryType`...): these actors,
    /// and nobody else. At most [`MAX_DETECTIONS`] are taken.
    pub fn set_furniture_users(
        &mut self,
        users: impl IntoIterator<Item = (GlobalFormId, sky_conditions::FurnitureUse)>,
    ) {
        self.crime.furniture = Some(users.into_iter().take(MAX_DETECTIONS).collect());
    }

    /// What `actor` does with furniture, as the game said; None while it
    /// has not said anything (the furniture functions are then unknown).
    /// An actor it did not list uses none.
    pub fn furniture_use(&self, actor: GlobalFormId) -> Option<sky_conditions::FurnitureUse> {
        let users = self.crime.furniture.as_ref()?;
        Some(users.get(&actor).copied().unwrap_or_default())
    }

    /// The game says whether the player sprints (`IsSprinting`).
    pub fn set_sprinting(&mut self, on: bool) {
        self.crime.sprinting = on;
    }

    /// Whether `actor` sprints. The port makes no NPC sprint.
    pub fn is_sprinting(&self, actor: GlobalFormId) -> bool {
        self.crime.sprinting && actor == self.player
    }

    /// The game says whether `actor` holds a block.
    pub fn set_blocking(&mut self, actor: GlobalFormId, on: bool) {
        if on {
            if self.crime.blocking.len() < MAX_DETECTIONS {
                self.crime.blocking.insert(actor);
            }
        } else {
            self.crime.blocking.remove(&actor);
        }
    }

    pub fn is_blocking(&self, actor: GlobalFormId) -> bool {
        self.crime.blocking.contains(&actor)
    }

    /// The game says which type of attack `actor` makes (none between
    /// attacks): `IsAttackType` reads it.
    pub fn set_attack_type(&mut self, actor: GlobalFormId, kind: Option<GlobalFormId>) {
        match kind {
            Some(k)
                if self.crime.attacks.len() < MAX_DETECTIONS
                    || self.crime.attacks.contains_key(&actor) =>
            {
                self.crime.attacks.insert(actor, k);
            }
            _ => {
                self.crime.attacks.remove(&actor);
            }
        }
    }

    /// The type of the attack `actor` makes.
    pub fn attack_type(&self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.crime.attacks.get(&actor).copied()
    }

    /// The game says whether `detector` has detected `target`.
    pub fn set_detected(&mut self, detector: GlobalFormId, target: GlobalFormId, on: bool) {
        if on {
            if self.crime.detects.len() < MAX_DETECTIONS {
                self.crime.detects.insert((detector, target));
            }
        } else {
            self.crime.detects.remove(&(detector, target));
        }
    }

    /// Whether `detector` has detected `target` (`IsDetectedBy`).
    pub fn detects(&self, detector: GlobalFormId, target: GlobalFormId) -> bool {
        self.crime.detects.contains(&(detector, target))
    }

    /// Forgets what `actor` detects and who detects it (it stopped
    /// running).
    pub fn forget_detection(&mut self, actor: GlobalFormId) {
        self.crime
            .detects
            .retain(|&(d, t)| d != actor && t != actor);
        self.crime.sneaking.remove(&actor);
        self.crime.blocking.remove(&actor);
        self.crime.attacks.remove(&actor);
    }

    /// The game says which guard asks for the player's arrest (none once
    /// it is over).
    pub fn set_arresting(&mut self, guard: Option<GlobalFormId>) {
        let was = std::mem::replace(&mut self.crime.arresting, guard);
        if let Some(g) = guard
            && was != guard
        {
            self.story_arrest(g);
        }
    }

    /// The guard that asks for the player's arrest.
    pub fn arresting(&self) -> Option<GlobalFormId> {
        self.crime.arresting
    }

    /// `GetDaysInJail`: the days of the sentence being served, 0 out of
    /// jail (CK wiki "GetDaysInJail").
    pub fn days_in_jail(&self) -> u32 {
        self.crime.sentence.as_ref().map_or(0, |s| s.days)
    }

    /// The game says whether the player is where it may not be.
    pub fn set_trespassing(&mut self, on: bool) {
        self.crime.trespassing = on;
    }

    pub fn is_trespassing(&self, actor: GlobalFormId) -> bool {
        actor == self.player && self.crime.trespassing
    }

    /// Whether something `actor` has equipped has `keyword`. Only what
    /// the runtime's inventories hold is seen (the player's gear, see
    /// `inventory.rs`).
    pub(crate) fn worn_has_keyword(&mut self, actor: GlobalFormId, keyword: GlobalFormId) -> bool {
        self.with_worn(actor, |st, worn| {
            worn.iter()
                .any(|&item| st.keywords(item).contains(&keyword))
        })
    }

    /// `WornApparelHasKeywordCount`: the armor pieces worn (clothing and
    /// jewelry are armor records too) with `keyword`.
    pub(crate) fn worn_apparel_keyword_count(
        &mut self,
        actor: GlobalFormId,
        keyword: GlobalFormId,
    ) -> u32 {
        self.with_worn(actor, |st, worn| {
            worn.iter()
                .filter(|&&item| {
                    st.form_type(item) == "Armor" && st.keywords(item).contains(&keyword)
                })
                .count() as u32
        })
    }

    /// Runs `ask` over what `actor` wears, lent out of its inventory and
    /// put back, so nothing is copied (conditions ask every second).
    /// `ask` must not read that inventory.
    fn with_worn<T>(
        &mut self,
        actor: GlobalFormId,
        ask: impl FnOnce(&mut Self, &BTreeSet<GlobalFormId>) -> T,
    ) -> T {
        let worn = self
            .inventories
            .by_holder
            .get_mut(&actor)
            .map(|i| std::mem::take(&mut i.equipped))
            .unwrap_or_default();
        let out = ask(self, &worn);
        if let Some(i) = self.inventories.by_holder.get_mut(&actor) {
            i.equipped = worn;
        }
        out
    }
}

#[cfg(test)]
mod jail_tests {
    use super::*;

    #[test]
    fn a_sentence_wears_again_only_what_it_took() {
        let f = |n| GlobalFormId::new(0, n);
        let s = Sentence {
            faction: f(1),
            bounty: Bounty::default(),
            days: 2,
            cell: None,
            release: None,
            chest: Some(f(2)),
            taken: vec![(f(3), 1), (f(4), 1)],
            worn: vec![f(3)],
            hands: [Some(f(3)), None],
            outfit: Vec::new(),
        };
        assert!(s.check().is_ok());
        let mut never_taken = s.clone();
        never_taken.worn.push(f(5));
        assert!(never_taken.check().is_err());
        // Carried but not worn: not in a hand either.
        let mut not_worn = s.clone();
        not_worn.hands[1] = Some(f(4));
        assert!(not_worn.check().is_err());
        let mut elsewhere = s;
        elsewhere.hands[0] = Some(f(5));
        assert!(elsewhere.check().is_err());
    }

    #[test]
    fn the_sentence_is_the_bounty_over_a_hundred_days_at_most_a_week() {
        let g = CrimeGold::default();
        // At least a day, rounded up, never past the week.
        assert_eq!(g.jail_days(0), 1);
        assert_eq!(g.jail_days(40), 1);
        assert_eq!(g.jail_days(100), 1);
        assert_eq!(g.jail_days(101), 2);
        assert_eq!(g.jail_days(280), 3);
        assert_eq!(g.jail_days(700), 7);
        assert_eq!(g.jail_days(3500), 7);
        assert_eq!(g.jail_days(u32::MAX), 7);
        // A load order's settings, and hostile ones.
        let long = CrimeGold {
            jail_gold_per_day: 25,
            jail_max_days: 100,
            ..g
        };
        assert_eq!(long.jail_days(1000), 40);
        let zero = CrimeGold {
            jail_gold_per_day: 0,
            jail_max_days: 0,
            ..g
        };
        assert_eq!(zero.jail_days(500), 1);
    }

    #[test]
    fn a_longer_sentence_clears_the_progress_of_more_skills() {
        let count = |days| jail_skill_loss(days, 7, 5).len();
        let counts: Vec<usize> = (1..=7).map(count).collect();
        assert_eq!(counts, [3, 6, 8, 11, 13, 16, 18]);
        // The week clears every skill, each once.
        let mut all = jail_skill_loss(7, 7, 99);
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 18);
        // Past the week is the week; no sentence clears nothing.
        assert_eq!(jail_skill_loss(30, 7, 1).len(), 18);
        assert_eq!(jail_skill_loss(0, 7, 1).len(), 0);
        assert_eq!(jail_skill_loss(3, 0, 1).len(), 18);
        // The pick follows the seed and is the same for the same one.
        assert_eq!(jail_skill_loss(2, 7, 7), jail_skill_loss(2, 7, 7));
        assert_ne!(jail_skill_loss(2, 7, 7), jail_skill_loss(2, 7, 8));
    }
}
