//! The player's side of a fight in the viewer: what the keys and the
//! smoke-run flags ask for, items by editor id, changing weapons and
//! what happens after it dies (bodies are searched through
//! [`crate::item_menus`]).
//!
//! The fighting itself is [`crate::combat`]'s; this is the part between
//! it and the window, kept here so it can be tested without one.

use std::path::{Path, PathBuf};

use sky_loadorder::GlobalFormId;
use sky_runtime::inventory::Inventory;
use sky_world::World;
use sky_world::actors::{ActorRecords, Form};

/// `fPlayerDeathReloadTime` where the load order does not set it: seconds
/// between the player's death and the load of its last save.
pub const DEATH_RELOAD_TIME: f32 = 5.0;

/// One thing the player does in a fight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Swing (or bash while blocking; with a bow in hand, nothing).
    Attack,
    /// A power attack.
    Power,
    /// A swing of the left hand's weapon (the block key while dual
    /// wielding).
    Left,
    /// Both weapons at once, and the dual power attack.
    Dual,
    DualPower,
    /// Raise the block.
    Block,
    /// Lower it.
    Unblock,
    /// Start drawing the bow.
    Draw,
    /// Let the arrow go.
    Loose,
    /// Change to the next weapon carried.
    Weapon,
    /// Turn to the nearest actor fighting the player (smoke runs).
    Face,
    /// Have the nearest living armed actor attack the player, as
    /// `StartCombat` would (smoke runs).
    Provoke,
    /// Put the player a few steps from the nearest living armed actor
    /// (smoke runs).
    Meet,
    /// Toggle the torch light (smoke runs in dark places).
    Torch,
    /// Start casting the right hand's spell (or the staff).
    Cast,
    /// Let it go.
    Release,
    /// The same with the left hand's spell.
    CastLeft,
    ReleaseLeft,
    /// Put the next spell known in the right hand.
    Spell,
    /// Start or stop sneaking.
    Sneak,
    /// Put the player behind the nearest living armed actor, looking at
    /// its back (smoke runs of sneak attacks).
    Behind,
    /// Draw the weapons, or put them away (R).
    Ready,
    /// Walk instead of running, or run again (Caps Lock).
    Walk,
    /// Hold the forward key (smoke runs of the walk and the run).
    Forward,
    /// Hold the forward and sprint keys.
    Sprint,
    /// Let go of the movement keys.
    Stop,
    /// Jump (Space).
    Jump,
    /// Switch between first and third person (F).
    View,
    /// Press the shout key (Z: the shout in the voice slot).
    Shout,
    /// Let it go.
    ShoutRelease,
    /// A hand's attack button goes down or up (`left`: the right mouse
    /// button, the left hand); [`crate::buttons`] says what it does.
    Button {
        left: bool,
        down: bool,
    },
    /// Both attack buttons are let go without swinging (a menu opened,
    /// the window lost the focus).
    LetGo,
}

impl std::str::FromStr for Act {
    type Err = String;

    fn from_str(s: &str) -> Result<Act, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "attack" => Act::Attack,
            "power" => Act::Power,
            "left" => Act::Left,
            "dual" => Act::Dual,
            "dualpower" => Act::DualPower,
            "block" => Act::Block,
            "unblock" => Act::Unblock,
            "draw" => Act::Draw,
            "loose" => Act::Loose,
            "weapon" => Act::Weapon,
            "face" => Act::Face,
            "provoke" => Act::Provoke,
            "meet" => Act::Meet,
            "torch" => Act::Torch,
            "cast" => Act::Cast,
            "release" => Act::Release,
            "castleft" => Act::CastLeft,
            "releaseleft" => Act::ReleaseLeft,
            "spell" => Act::Spell,
            "sneak" => Act::Sneak,
            "behind" => Act::Behind,
            "ready" => Act::Ready,
            "walk" => Act::Walk,
            "forward" => Act::Forward,
            "sprint" => Act::Sprint,
            "stop" => Act::Stop,
            "jump" => Act::Jump,
            "view" => Act::View,
            "shout" => Act::Shout,
            "shoutrelease" => Act::ShoutRelease,
            "right" => Act::Button {
                left: false,
                down: true,
            },
            "rightup" => Act::Button {
                left: false,
                down: false,
            },
            "lefthand" => Act::Button {
                left: true,
                down: true,
            },
            "lefthandup" => Act::Button {
                left: true,
                down: false,
            },
            "letgo" => Act::LetGo,
            _ => {
                return Err(format!(
                    "`{s}`: not one of attack, power, left, dual, dualpower, block, unblock, draw, loose, weapon, face, \
                     provoke, meet, torch, cast, release, castleft, releaseleft, spell, sneak, \
                     behind, ready, walk, forward, sprint, stop, jump, view, shout, shoutrelease, right, \
                     rightup, lefthand, lefthandup, letgo"
                ));
            }
        })
    }
}

/// `FRAME:ACT` of `--act`: an [`Act`] at a presented frame.
pub fn parse_act(s: &str) -> Result<(u64, Act), String> {
    let (frame, act) = s
        .split_once(':')
        .ok_or_else(|| format!("`{s}`: expected FRAME:ACT"))?;
    let frame = frame
        .trim()
        .parse()
        .map_err(|_| format!("`{frame}`: not a frame number"))?;
    Ok((frame, act.trim().parse()?))
}

/// `FACTION:GOLD` of `--bounty`: a faction's editor id and the gold.
pub fn parse_bounty(s: &str) -> Result<(String, u32), String> {
    let (name, gold) = s
        .rsplit_once(':')
        .ok_or_else(|| format!("`{s}`: expected FACTION:GOLD"))?;
    let gold = gold
        .trim()
        .parse()
        .map_err(|_| format!("`{gold}`: not an amount of gold"))?;
    let name = name.trim();
    if name.is_empty() {
        return Err(format!("`{s}`: no faction"));
    }
    Ok((name.to_owned(), gold))
}

/// `EDID[:COUNT]` of `--give`: an editor id and how many (1 by default,
/// at least 1).
pub fn parse_give(s: &str) -> Result<(String, u32), String> {
    let (name, count) = match s.rsplit_once(':') {
        Some((name, count)) => {
            let n: u32 = count
                .trim()
                .parse()
                .map_err(|_| format!("`{count}`: not a count"))?;
            (name, n)
        }
        None => (s, 1),
    };
    let name = name.trim();
    if name.is_empty() || count == 0 {
        return Err(format!("`{s}`: expected EDID[:COUNT], COUNT at least 1"));
    }
    Ok((name.to_owned(), count))
}

/// The weapon, armor, ammunition, other item (`MISC`), ingredient,
/// soul gem, potion or scroll with this editor id (case-insensitive). Reads the
/// records of those types: for the start of a run, not a frame.
pub fn find_item(world: &World<'_>, edid: &str) -> Option<GlobalFormId> {
    [
        *b"WEAP", *b"ARMO", *b"AMMO", *b"MISC", *b"INGR", *b"SLGM", *b"ALCH", *b"SCRL",
    ]
    .into_iter()
    .find_map(|sig| {
        world.ids_with_signature(sig).into_iter().find(|&id| {
            world
                .with_record(id, |_, body| {
                    // The editor id is a record's first field.
                    let d = body.data();
                    d.len() >= 6 && &d[..4] == b"EDID" && {
                        let n = usize::from(u16::from_le_bytes([d[4], d[5]]));
                        d.get(6..6 + n).is_some_and(|name| {
                            name.strip_suffix(&[0])
                                .unwrap_or(name)
                                .eq_ignore_ascii_case(edid.as_bytes())
                        })
                    }
                })
                .and_then(Result::ok)
                .unwrap_or(false)
        })
    })
}

/// The weapon to change to from the one equipped: the next weapon
/// carried, by form, and after the last one bare hands (`Some(None)`).
/// `None` when no weapon is carried.
pub fn next_weapon(db: &impl ActorRecords, inv: &Inventory) -> Option<Option<GlobalFormId>> {
    let weapons: Vec<GlobalFormId> = inv
        .items
        .keys()
        .copied()
        .filter(|&f| matches!(db.form(f), Some(Form::Weapon(_))))
        .collect();
    if weapons.is_empty() {
        return None;
    }
    let held = weapons.iter().position(|w| inv.equipped.contains(w));
    Some(match held {
        None => Some(weapons[0]),
        Some(i) => weapons.get(i + 1).copied(),
    })
}

/// The ammunition carried that `weapon` shoots, the most damaging first;
/// None for a melee weapon or with none that fits.
pub fn ammo_for(
    db: &impl ActorRecords,
    inv: &Inventory,
    weapon: GlobalFormId,
) -> Option<GlobalFormId> {
    let Some(Form::Weapon(w)) = db.form(weapon) else {
        return None;
    };
    inv.items
        .keys()
        .filter_map(|&f| match db.form(f) {
            Some(Form::Ammo(a)) if w.shoots(&a) => Some((f, a.damage)),
            _ => None,
        })
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|(f, _)| f)
}

/// What the player's death asks of the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeathStep {
    Alive,
    /// It died this frame.
    Died,
    /// Dead, waiting.
    Dead,
    /// `fPlayerDeathReloadTime` passed: load the last save (once).
    Reload,
}

/// The time since the player died.
#[derive(Debug, Clone, Copy, Default)]
pub struct Death {
    /// Seconds dead, and whether the reload was asked for.
    since: Option<(f32, bool)>,
    /// A save was loaded and the player has not been seen alive since.
    loaded: bool,
}

impl Death {
    /// A frame of `dt` seconds with the player `dead` or not. Alive again
    /// (a load), it starts over.
    pub fn step(&mut self, dead: bool, dt: f32, reload_time: f32) -> DeathStep {
        if !dead {
            self.since = None;
            self.loaded = false;
            return DeathStep::Alive;
        }
        let Some((t, asked)) = &mut self.since else {
            // Dead in the save just loaded (a crafted one; none is
            // written while dead): loading it again would not help.
            self.since = Some((0.0, self.loaded));
            return DeathStep::Died;
        };
        *asked |= self.loaded;
        *t += dt.max(0.0);
        // A setting that is not a number does not wait forever.
        if !*asked && (*t >= reload_time || reload_time.is_nan()) {
            *asked = true;
            return DeathStep::Reload;
        }
        DeathStep::Dead
    }

    pub fn is_dead(&self) -> bool {
        self.since.is_some()
    }

    /// Whether this death leads to a load (not one found in the save
    /// just loaded).
    pub fn reloads(&self) -> bool {
        !self.loaded
    }

    /// A save was loaded: no load is asked for again until the player
    /// was alive.
    pub fn loaded(&mut self) {
        self.since = None;
        self.loaded = true;
    }
}

/// The save to load after a death: the newer of `candidates` that exist.
pub fn newest_save(candidates: &[PathBuf]) -> Option<&Path> {
    candidates
        .iter()
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p.as_path())
}

/// `fPlayerDeathReloadTime` of the load order (read once, at the start).
pub fn death_reload_time(world: &World<'_>) -> f32 {
    sky_world::settings::float_settings(world, &["fPlayerDeathReloadTime"])[0]
        .filter(|t| t.is_finite() && *t >= 0.0)
        .unwrap_or(DEATH_RELOAD_TIME)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use sky_world::actors::{AmmoInfo, WeaponInfo};

    use super::*;

    struct Db(HashMap<GlobalFormId, Form>);
    impl ActorRecords for Db {
        fn form(&self, id: GlobalFormId) -> Option<Form> {
            self.0.get(&id).cloned()
        }
    }

    fn weapon(animation_type: u8) -> Form {
        Form::Weapon(WeaponInfo {
            animation_type,
            ..WeaponInfo::default()
        })
    }

    fn ammo(damage: f32, bolt: bool) -> Form {
        Form::Ammo(AmmoInfo {
            damage,
            bolt,
            ..AmmoInfo::default()
        })
    }

    #[test]
    fn acts_and_gifts_parse() {
        assert_eq!(parse_act("300:attack"), Ok((300, Act::Attack)));
        assert_eq!(parse_act(" 12 : LOOSE "), Ok((12, Act::Loose)));
        for (name, act) in [
            ("power", Act::Power),
            ("ready", Act::Ready),
            ("walk", Act::Walk),
            ("forward", Act::Forward),
            ("sprint", Act::Sprint),
            ("stop", Act::Stop),
            ("jump", Act::Jump),
            ("view", Act::View),
            ("left", Act::Left),
            ("dualpower", Act::DualPower),
            ("block", Act::Block),
            ("unblock", Act::Unblock),
            ("draw", Act::Draw),
            ("weapon", Act::Weapon),
            ("face", Act::Face),
            ("provoke", Act::Provoke),
            ("meet", Act::Meet),
            ("torch", Act::Torch),
            ("cast", Act::Cast),
            ("Release", Act::Release),
            ("castleft", Act::CastLeft),
            ("releaseleft", Act::ReleaseLeft),
            ("spell", Act::Spell),
            ("sneak", Act::Sneak),
            ("behind", Act::Behind),
        ] {
            assert_eq!(parse_act(&format!("7:{name}")), Ok((7, act)));
        }
        assert!(parse_act("attack").is_err());
        assert!(parse_act("x:attack").is_err());
        assert!(parse_act("-1:attack").is_err());
        assert!(parse_act("3:dance").is_err());
        assert_eq!(
            parse_bounty("CrimeFactionWhiterun: 40"),
            Ok(("CrimeFactionWhiterun".to_owned(), 40))
        );
        assert!(parse_bounty("CrimeFactionWhiterun").is_err());
        assert!(parse_bounty(":40").is_err());
        assert!(parse_bounty("X:-1").is_err());
        assert_eq!(parse_give("IronSword"), Ok(("IronSword".into(), 1)));
        assert_eq!(parse_give("IronArrow:40"), Ok(("IronArrow".into(), 40)));
        assert!(parse_give("IronArrow:0").is_err());
        assert!(parse_give("IronArrow:many").is_err());
        assert!(parse_give(":3").is_err());
        assert!(parse_give("").is_err());
    }

    #[test]
    fn weapons_come_round_in_turn_and_then_bare_hands() {
        let id = GlobalFormId;
        let db = Db(HashMap::from([
            (id(1), weapon(1)),
            (id(2), ammo(8.0, false)),
            (id(3), weapon(7)),
        ]));
        let mut inv = Inventory::default();
        assert_eq!(next_weapon(&db, &inv), None);
        inv.items.insert(id(2), 10);
        assert_eq!(next_weapon(&db, &inv), None, "arrows are no weapon");
        inv.items.insert(id(3), 1);
        inv.items.insert(id(1), 1);
        assert_eq!(next_weapon(&db, &inv), Some(Some(id(1))));
        inv.equipped.insert(id(1));
        inv.equipped.insert(id(2));
        assert_eq!(next_weapon(&db, &inv), Some(Some(id(3))));
        inv.equipped.remove(&id(1));
        inv.equipped.insert(id(3));
        assert_eq!(next_weapon(&db, &inv), Some(None));
    }

    #[test]
    fn a_bow_takes_its_best_arrows_and_never_bolts() {
        let id = GlobalFormId;
        let db = Db(HashMap::from([
            (id(1), weapon(1)),
            (id(3), weapon(7)),
            (id(4), weapon(9)),
            (id(10), ammo(8.0, false)),
            (id(11), ammo(12.0, false)),
            (id(12), ammo(30.0, true)),
        ]));
        let mut inv = Inventory::default();
        assert_eq!(ammo_for(&db, &inv, id(3)), None);
        for a in [10, 11, 12] {
            inv.items.insert(id(a), 5);
        }
        assert_eq!(ammo_for(&db, &inv, id(3)), Some(id(11)));
        assert_eq!(ammo_for(&db, &inv, id(4)), Some(id(12)));
        assert_eq!(ammo_for(&db, &inv, id(1)), None);
        assert_eq!(ammo_for(&db, &inv, id(99)), None);
    }

    #[test]
    fn the_last_save_is_loaded_once_a_while_after_the_death() {
        let mut d = Death::default();
        assert_eq!(d.step(false, 0.1, 5.0), DeathStep::Alive);
        assert!(!d.is_dead());
        assert_eq!(d.step(true, 0.1, 5.0), DeathStep::Died);
        assert!(d.is_dead());
        let mut steps = Vec::new();
        for _ in 0..60 {
            steps.push(d.step(true, 0.1, 5.0));
        }
        let reloads: Vec<usize> = (0..60).filter(|&i| steps[i] == DeathStep::Reload).collect();
        // 5 s at 0.1 s a frame, give or take the rounding of the sum.
        assert_eq!(reloads.len(), 1, "{steps:?}");
        assert!((49..=50).contains(&reloads[0]), "{reloads:?}");
        assert!(
            steps
                .iter()
                .all(|s| matches!(s, DeathStep::Dead | DeathStep::Reload))
        );
        // Loaded: alive, and a second death counts from the start.
        assert_eq!(d.step(false, 0.1, 5.0), DeathStep::Alive);
        assert_eq!(d.step(true, 0.1, 5.0), DeathStep::Died);
        assert_eq!(d.step(true, 0.1, 5.0), DeathStep::Dead);
        // A save with a dead player (hand-made) is not loaded over and
        // over.
        let mut d = Death::default();
        assert_eq!(d.step(true, 0.1, 5.0), DeathStep::Died);
        for _ in 0..60 {
            d.step(true, 0.1, 5.0);
        }
        d.loaded();
        assert_eq!(d.step(true, 0.1, 5.0), DeathStep::Died);
        for _ in 0..200 {
            assert_eq!(d.step(true, 0.1, 5.0), DeathStep::Dead);
        }
        // Alive after a load, a later death loads again.
        d.loaded();
        assert_eq!(d.step(false, 0.1, 5.0), DeathStep::Alive);
        assert_eq!(d.step(true, 0.1, 5.0), DeathStep::Died);
        assert_eq!(d.step(true, 6.0, 5.0), DeathStep::Reload);
        // Hostile settings do not hang or panic.
        for t in [f32::NAN, -1.0, 0.0] {
            let mut d = Death::default();
            assert_eq!(d.step(true, 0.1, t), DeathStep::Died);
            assert_eq!(d.step(true, f32::NAN, t), DeathStep::Reload);
            assert_eq!(d.step(true, 0.1, t), DeathStep::Dead);
        }
    }

    #[test]
    fn the_newer_save_that_exists_is_the_one_to_load() {
        let dir = std::env::temp_dir().join(format!("sky-player-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("none"));
        assert_eq!(newest_save(&[a.clone(), b.clone()]), None);
        std::fs::write(&a, b"a").unwrap();
        assert_eq!(newest_save(&[c.clone(), a.clone()]), Some(a.as_path()));
        std::fs::write(&b, b"b").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&b)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(newest_save(&[a.clone(), b.clone(), c]), Some(b.as_path()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
