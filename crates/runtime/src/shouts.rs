//! Shouts: the `SHOU` records, the words of power an actor can use, the
//! shout in its voice slot, and the time its voice needs after a shout.
//!
//! # Words
//!
//! A shout has up to three words (`SNAM`), each with the spell shouting
//! up to that word casts and the seconds the voice then needs. The
//! player uses a word once it has learned it (`Game.TeachWord`) and
//! unlocked it with a dragon soul (`Game.UnlockWord`), and only the
//! leading words of a shout it can use in order. An NPC uses every word
//! of the shouts it has (UESP "Skyrim:Shouts": NPCs' shouts are given
//! whole).
//!
//! # The key
//!
//! Held for less than `fShoutTime1` (0.2 s) the shout key shouts one
//! word, for at least that two, for at least `fShoutTime2` (0.9 s)
//! three, as far as the words the shouter can use go
//! ([`ShoutSettings::words_held`]). The shout goes when the key is let
//! go, or as soon as the hold reaches the last word the shouter has.
//!
//! # Powers
//!
//! The voice slot also holds a power. A lesser one (`SPIT` type 3) is used
//! as often as wished; a greater one (type 2) once a day ([`power_ready`],
//! the type's names as xEdit's definitions give them).
//!
//! [`power_ready`]: crate::Runtime::power_ready
//!
//! # Recovery
//!
//! After a shout the voice needs the recovery time of the last word
//! used, multiplied by the shouter's `ShoutRecoveryMult` (1 unless an
//! effect such as the Blessing of Talos changes it); no other shout goes
//! before (UESP "Skyrim:Shouts", the game setting and actor value
//! names). `GetVoiceRecoveryTime` / `SetVoiceRecoveryTime` read and set
//! what is left.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_records::magic::spell_type;
use sky_records::{RecordView, Shou};

use crate::magic::MagicKind;
use crate::state::State;

/// The actor value of the dragon souls the player holds.
const DRAGON_SOULS: &str = "dragonsouls";

/// Shouts kept at most per actor in a voice slot, and recoveries, and
/// words known: past it new ones are ignored.
pub const MAX_SHOUT_ENTRIES: usize = 65_536;

/// Game hours after its use in which a greater power is spent. From search
/// excerpts of UESP "Skyrim:Powers" ("once per game day") and of the
/// Fextralife wiki (24 in-game hours). TODO(unverified): that the day
/// counts from the use and not from midnight.
const POWER_HOURS: f64 = 24.0;

/// One word of a [`ShoutDef`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShoutWordDef {
    /// The `WOOP`.
    pub word: Option<GlobalFormId>,
    /// The `SPEL` shouting up to this word casts.
    pub spell: Option<GlobalFormId>,
    /// Seconds the voice needs after it.
    pub recovery: f32,
}

/// A `SHOU`, reduced.
#[derive(Debug, Clone, PartialEq)]
pub struct ShoutDef {
    pub id: GlobalFormId,
    pub edid: String,
    pub words: Vec<ShoutWordDef>,
}

/// The game settings shouting follows (the vanilla values when the load
/// order has none).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShoutSettings {
    /// `fShoutTime1`: seconds held for the second word.
    pub second_word: f32,
    /// `fShoutTime2`: seconds held for the third.
    pub third_word: f32,
}

impl Default for ShoutSettings {
    fn default() -> Self {
        ShoutSettings {
            second_word: 0.2,
            third_word: 0.9,
        }
    }
}

impl ShoutSettings {
    pub fn from_world(world: &sky_world::World<'_>) -> ShoutSettings {
        let d = ShoutSettings::default();
        let v = sky_world::settings::float_settings(world, &["fShoutTime1", "fShoutTime2"]);
        let or = |i: usize, x: f32| {
            v[i].filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(x)
                .min(60.0)
        };
        let second_word = or(0, d.second_word);
        ShoutSettings {
            second_word,
            third_word: or(1, d.third_word).max(second_word),
        }
    }

    /// The words a key held `held` seconds shouts, of the `available`
    /// the shouter can use (at least one when it can use any).
    pub fn words_held(&self, held: f32, available: usize) -> usize {
        let by_time = if held >= self.third_word {
            3
        } else if held >= self.second_word {
            2
        } else {
            1
        };
        by_time.min(available)
    }

    /// Seconds the key must be held for `words` words: the hold that
    /// lets a shouter with `words` words shout them all at once.
    pub fn hold_for(&self, words: usize) -> f32 {
        match words {
            0 | 1 => 0.0,
            2 => self.second_word,
            _ => self.third_word,
        }
    }
}

/// Why nothing was shouted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoShout {
    /// Not a shout, or the shouter does not have it.
    NoShout,
    /// The shouter can use none of its words.
    NoWords,
    /// The voice is still recovering.
    Recovering,
    /// The greater power was used less than a day ago.
    PowerUsed,
}

/// A shout that went.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shouted {
    pub shout: GlobalFormId,
    /// Words shouted (1 to 3).
    pub words: usize,
    /// The spell to cast.
    pub spell: GlobalFormId,
    /// Seconds the voice now needs.
    pub recovery: f32,
}

/// What shouting keeps.
#[derive(Debug, Default)]
pub(crate) struct ShoutData {
    defs: HashMap<GlobalFormId, Option<Arc<ShoutDef>>>,
    /// Words the player learned.
    pub(crate) known: BTreeSet<GlobalFormId>,
    /// Words the player unlocked.
    pub(crate) unlocked: BTreeSet<GlobalFormId>,
    /// The shout in each actor's voice slot.
    pub(crate) equipped: BTreeMap<GlobalFormId, GlobalFormId>,
    /// Seconds each actor's voice still needs.
    pub(crate) recovery: BTreeMap<GlobalFormId, f32>,
    /// Greater powers the player used, by the game hour of the use.
    pub(crate) powers_used: BTreeMap<GlobalFormId, f64>,
    pub(crate) settings: ShoutSettings,
}

impl ShoutData {
    pub(crate) fn new(settings: ShoutSettings) -> ShoutData {
        ShoutData {
            settings,
            ..ShoutData::default()
        }
    }
}

/// What a save keeps of shouting, sorted.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShoutSnapshot {
    pub known: Vec<GlobalFormId>,
    pub unlocked: Vec<GlobalFormId>,
    pub equipped: Vec<(GlobalFormId, GlobalFormId)>,
    pub recovery: Vec<(GlobalFormId, f32)>,
}

impl ShoutData {
    pub(crate) fn snapshot(&self) -> ShoutSnapshot {
        let ShoutData {
            // Records, read again on demand.
            defs: _,
            known,
            unlocked,
            equipped,
            recovery,
            // Saved apart ([`State::powers_snapshot`]).
            powers_used: _,
            // Read from the load order.
            settings: _,
        } = self;
        ShoutSnapshot {
            known: known.iter().copied().collect(),
            unlocked: unlocked.iter().copied().collect(),
            equipped: equipped.iter().map(|(&a, &s)| (a, s)).collect(),
            recovery: recovery.iter().map(|(&a, &t)| (a, t)).collect(),
        }
    }
}

impl State {
    /// Puts a save's shouting back; what is not finite or out of bounds
    /// is dropped.
    pub(crate) fn restore_shouts(&mut self, snap: &ShoutSnapshot) {
        let s = &mut self.shouts;
        s.known = snap.known.iter().copied().take(MAX_SHOUT_ENTRIES).collect();
        s.unlocked = snap
            .unlocked
            .iter()
            .copied()
            .take(MAX_SHOUT_ENTRIES)
            .collect();
        s.equipped = snap
            .equipped
            .iter()
            .copied()
            .take(MAX_SHOUT_ENTRIES)
            .collect();
        s.recovery = snap
            .recovery
            .iter()
            .copied()
            .filter(|(_, t)| t.is_finite() && *t > 0.0)
            .map(|(a, t)| (a, t.min(3600.0)))
            .take(MAX_SHOUT_ENTRIES)
            .collect();
    }

    /// The `SHOU` `id`, read once; None for anything else.
    pub fn shout_def(&mut self, id: GlobalFormId) -> Option<Arc<ShoutDef>> {
        if let Some(d) = self.shouts.defs.get(&id) {
            return d.clone();
        }
        let world = self.world.clone();
        let order = world.load_order();
        let read = world.with_record(id, |info, body| {
            if info.signature.0 != *b"SHOU" {
                return None;
            }
            let s = Shou::decode(body, info.localized).ok()?;
            let res = |f: sky_records::FormRef| {
                f.resolve(order, info.plugin)
                    .ok()
                    .filter(|g| *g != GlobalFormId::NULL)
            };
            Some(ShoutDef {
                id,
                edid: s.edid.to_string(),
                words: s
                    .words
                    .iter()
                    .map(|w| ShoutWordDef {
                        word: res(w.word),
                        spell: res(w.spell),
                        recovery: if w.recovery.is_finite() {
                            w.recovery.clamp(0.0, 3600.0)
                        } else {
                            0.0
                        },
                    })
                    .collect(),
            })
        });
        let def = read.and_then(|r| r.ok()).flatten().map(Arc::new);
        if self.shouts.defs.len() < MAX_SHOUT_ENTRIES {
            self.shouts.defs.insert(id, def.clone());
        }
        def
    }

    /// The `SHOU` whose editor id is `edid` (case ignored).
    pub fn find_shout(&mut self, edid: &str) -> Option<Arc<ShoutDef>> {
        let world = self.world.clone();
        let mut ids = world.ids_with_signature(*b"SHOU");
        ids.sort_unstable();
        let id = ids.into_iter().find(|&id| {
            world
                .edid_of(id)
                .is_some_and(|e| e.eq_ignore_ascii_case(edid))
        })?;
        self.shout_def(id)
    }

    /// `Game.TeachWord`: true when the player did not know it. The player
    /// also has the word's shout from then on.
    pub fn teach_word(&mut self, word: GlobalFormId) -> bool {
        if self.form_type(word) != "WordOfPower" {
            return false;
        }
        let new = self.shouts.known.len() < MAX_SHOUT_ENTRIES && self.shouts.known.insert(word);
        if new {
            self.increment_stat("Words Of Power Learned", 1);
            self.story_word(word);
        }
        if self.shouts.known.contains(&word)
            && let Some(shout) = self.shout_of_word(word)
        {
            self.add_shout(self.player, shout);
        }
        new
    }

    /// The shout `word` is a word of. Of the game's scripts only the
    /// werewolf's add a shout to the player, his howl; those that teach
    /// the words of the dragon shouts add none, yet a word unlocked can be
    /// shouted (UESP "Skyrim:Dragon Shouts"). The
    /// three words of Marked for Death are also in shouts of Dawnguard's
    /// dragons, its own `SHOU` coming first in load order.
    /// TODO(unverified): how the original picks it.
    fn shout_of_word(&mut self, word: GlobalFormId) -> Option<GlobalFormId> {
        let mut ids = self.world.ids_with_signature(*b"SHOU");
        ids.sort_unstable();
        ids.into_iter().find(|&id| {
            self.shout_def(id)
                .is_some_and(|d| d.words.iter().any(|w| w.word == Some(word)))
        })
    }

    /// The music type played as a word is learnt, `MUSSpecialWordOfPower`:
    /// the masters' only music for it, which no record names, so the
    /// engine takes it by its editor id. The choir of the original's "Word
    /// Learned" sound is music ([UESP, Word Wall][wall]).
    /// TODO(unverified): that `TeachWord` is what starts it.
    ///
    /// [wall]: https://en.uesp.net/wiki/Skyrim:Word_Wall
    pub(crate) fn word_music(&self) -> Option<GlobalFormId> {
        let all = self.world.ids_with_signature(*b"MUSC");
        all.into_iter().find(|&id| {
            self.world
                .edid_of(id)
                .is_some_and(|e| e.eq_ignore_ascii_case("MUSSpecialWordOfPower"))
        })
    }

    /// `Game.UnlockWord`: the player learns the word too.
    pub fn unlock_word(&mut self, word: GlobalFormId) -> bool {
        self.teach_word(word);
        let new = self.form_type(word) == "WordOfPower"
            && self.shouts.unlocked.len() < MAX_SHOUT_ENTRIES
            && self.shouts.unlocked.insert(word);
        if new {
            self.increment_stat("Words Of Power Unlocked", 1);
        }
        new
    }

    /// Whether the player learned the word.
    pub fn is_word_known(&self, word: GlobalFormId) -> bool {
        self.shouts.known.contains(&word)
    }

    /// The player unlocks a word it learned with a dragon soul (the
    /// magic menu): false, and nothing spent, when it does not know it,
    /// has it unlocked or has no soul.
    pub fn unlock_word_with_soul(&mut self, word: GlobalFormId) -> bool {
        let player = self.player;
        if !self.is_word_known(word)
            || self.is_word_unlocked(word)
            || self.av_get(player, DRAGON_SOULS).is_none_or(|s| s < 1.0)
            || !self.unlock_word(word)
        {
            return false;
        }
        self.av_mod(player, DRAGON_SOULS, -1.0);
        true
    }

    /// Puts a power in `actor`'s voice slot (the shout key casts it):
    /// false for anything but a power.
    pub fn equip_voice_power(&mut self, actor: GlobalFormId, power: GlobalFormId) -> bool {
        if !self.is_power(power) || self.peek_state(actor).is_none() {
            return false;
        }
        if !self.shouts.equipped.contains_key(&actor)
            && self.shouts.equipped.len() >= MAX_SHOUT_ENTRIES
        {
            return false;
        }
        self.set_voice(actor, Some(power));
        true
    }

    /// The power in `actor`'s voice slot, when it holds one.
    pub fn voice_power(&mut self, actor: GlobalFormId) -> Option<GlobalFormId> {
        let held = self.equipped_shout(actor)?;
        self.is_power(held).then_some(held)
    }

    fn is_power(&mut self, id: GlobalFormId) -> bool {
        self.magic_item(id).is_some_and(|i| {
            i.kind == MagicKind::Spell
                && matches!(i.spell_type, spell_type::POWER | spell_type::LESSER_POWER)
        })
    }

    /// Whether the player can use `power` now: a greater power (`SPIT`
    /// type 2) once in 24 game hours, anything else always. A use later
    /// than the clock does not count, so no jump locks a power for good.
    pub fn power_ready(&self, power: GlobalFormId) -> bool {
        self.shouts
            .powers_used
            .get(&power)
            .is_none_or(|&at| !(0.0..POWER_HOURS).contains(&(self.clock_game - at)))
    }

    /// The player used `power`: a greater one is spent for a day.
    pub fn use_power(&mut self, power: GlobalFormId) {
        let greater = self
            .magic_item(power)
            .is_some_and(|i| i.kind == MagicKind::Spell && i.spell_type == spell_type::POWER);
        if !greater {
            return;
        }
        let now = self.clock_game;
        // What is over is not kept.
        self.shouts
            .powers_used
            .retain(|_, at| (0.0..POWER_HOURS).contains(&(now - *at)));
        if self.shouts.powers_used.len() < MAX_SHOUT_ENTRIES {
            self.shouts.powers_used.insert(power, now);
        }
    }

    /// Puts a save's powers back; what is not a time is dropped.
    pub(crate) fn restore_powers(&mut self, used: &[(GlobalFormId, f64)]) {
        self.shouts.powers_used = used
            .iter()
            .copied()
            .filter(|(_, at)| at.is_finite() && *at >= 0.0)
            .take(MAX_SHOUT_ENTRIES)
            .collect();
    }

    /// `Game.IsWordUnlocked`.
    pub fn is_word_unlocked(&self, word: GlobalFormId) -> bool {
        self.shouts.unlocked.contains(&word)
    }

    /// `AddShout`: true when newly added (it joins the actor's spells, as
    /// a `SPLO` shout does).
    pub fn add_shout(&mut self, actor: GlobalFormId, shout: GlobalFormId) -> bool {
        if self.form_type(shout) != "Shout" {
            return false;
        }
        match self.actor_state(actor) {
            Some(a) if a.spells.len() < crate::actors::MAX_ENTRIES => a.spells.insert(shout),
            _ => false,
        }
    }

    /// `RemoveShout`: it leaves the voice slot too.
    pub fn remove_shout(&mut self, actor: GlobalFormId, shout: GlobalFormId) -> bool {
        if self.form_type(shout) != "Shout" {
            return false;
        }
        let had = self.has_spell(actor, shout) == Some(true)
            && self
                .actor_state(actor)
                .is_some_and(|a| a.spells.remove(&shout));
        if had && actor == self.player {
            self.forget_favorite(shout);
        }
        if self.shouts.equipped.get(&actor) == Some(&shout) {
            self.set_voice(actor, None);
        }
        had
    }

    /// The shouts `actor` has (its records' and those added).
    pub fn actor_shouts(&mut self, actor: GlobalFormId) -> Vec<GlobalFormId> {
        let all: Vec<GlobalFormId> = self
            .peek_state(actor)
            .map(|a| a.spells.iter().copied().collect())
            .unwrap_or_default();
        all.into_iter()
            .filter(|&s| self.form_type(s) == "Shout")
            .collect()
    }

    /// `EquipShout`: puts `shout` in `actor`'s voice slot (it gains the
    /// shout if it has to); false for a form that is not a shout.
    pub fn equip_shout(&mut self, actor: GlobalFormId, shout: GlobalFormId) -> bool {
        if self.form_type(shout) != "Shout" || self.peek_state(actor).is_none() {
            return false;
        }
        self.add_shout(actor, shout);
        if !self.shouts.equipped.contains_key(&actor)
            && self.shouts.equipped.len() >= MAX_SHOUT_ENTRIES
        {
            return false;
        }
        self.set_voice(actor, Some(shout));
        true
    }

    /// `UnequipShout`.
    pub fn unequip_shout(&mut self, actor: GlobalFormId, shout: GlobalFormId) -> bool {
        if self.shouts.equipped.get(&actor) == Some(&shout) {
            self.set_voice(actor, None);
            true
        } else {
            false
        }
    }

    /// Fills or empties the voice slot, and tells scripts of a change.
    pub(crate) fn set_voice(&mut self, actor: GlobalFormId, held: Option<GlobalFormId>) {
        let before = match held {
            Some(h) => self.shouts.equipped.insert(actor, h),
            None => self.shouts.equipped.remove(&actor),
        };
        if before == held {
            return;
        }
        if let Some(old) = before {
            self.note_readied(actor, old, false);
        }
        if let Some(new) = held {
            self.note_readied(actor, new, true);
        }
    }

    /// What is in `actor`'s voice slot: a shout or a power.
    pub fn equipped_shout(&self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.shouts.equipped.get(&actor).copied()
    }

    /// The words of `shout` `actor` can use: for the player the leading
    /// words it learned and unlocked; for an NPC every word with a spell.
    pub fn shout_words(&mut self, actor: GlobalFormId, shout: GlobalFormId) -> usize {
        let Some(def) = self.shout_def(shout) else {
            return 0;
        };
        let player = actor == self.player;
        def.words
            .iter()
            .take_while(|w| {
                w.spell.is_some()
                    && (!player
                        || w.word.is_some_and(|word| {
                            self.shouts.known.contains(&word)
                                && self.shouts.unlocked.contains(&word)
                        }))
            })
            .count()
    }

    /// `GetVoiceRecoveryTime`: seconds `actor`'s voice still needs.
    pub fn voice_recovery(&self, actor: GlobalFormId) -> f32 {
        if self.is_god(actor) {
            return 0.0;
        }
        self.shouts.recovery.get(&actor).copied().unwrap_or(0.0)
    }

    /// `SetVoiceRecoveryTime`.
    pub fn set_voice_recovery(&mut self, actor: GlobalFormId, seconds: f32) {
        if !(seconds.is_finite() && seconds > 0.0) {
            self.shouts.recovery.remove(&actor);
        } else if self.shouts.recovery.contains_key(&actor)
            || self.shouts.recovery.len() < MAX_SHOUT_ENTRIES
        {
            self.shouts.recovery.insert(actor, seconds.min(3600.0));
        }
    }

    /// `actor` shouts `words` words of `shout` (as many as it can use, at
    /// least one): its voice then recovers for the last word's time ×
    /// its `ShoutRecoveryMult`. The spell is the caller's to cast.
    pub fn shout(
        &mut self,
        actor: GlobalFormId,
        shout: GlobalFormId,
        words: usize,
    ) -> Result<Shouted, NoShout> {
        let has = self
            .peek_state(actor)
            .is_some_and(|a| a.spells.contains(&shout));
        if !has {
            return Err(NoShout::NoShout);
        }
        self.shout_by_order(actor, shout, words)
    }

    /// [`Runtime::shout`] of one `actor` need not have: a package's
    /// `Shout` names it.
    pub fn shout_by_order(
        &mut self,
        actor: GlobalFormId,
        shout: GlobalFormId,
        words: usize,
    ) -> Result<Shouted, NoShout> {
        let def = self.shout_def(shout).ok_or(NoShout::NoShout)?;
        if self.voice_recovery(actor) > 0.0 {
            return Err(NoShout::Recovering);
        }
        let available = self.shout_words(actor, shout);
        if available == 0 {
            return Err(NoShout::NoWords);
        }
        let words = words.clamp(1, available);
        let word = def.words[words - 1];
        let spell = word.spell.ok_or(NoShout::NoWords)?;
        let mult = self
            .av_get(actor, "shoutrecoverymult")
            .filter(|m| m.is_finite())
            .unwrap_or(1.0)
            .max(0.0);
        let recovery = word.recovery * mult;
        self.set_voice_recovery(actor, recovery);
        if actor == self.player {
            self.increment_stat("Times Shouted", 1);
        }
        Ok(Shouted {
            shout,
            words,
            spell,
            recovery,
        })
    }

    /// Time passes for the voices.
    pub fn tick_shouts(&mut self, dt: f32) {
        if self.shouts.recovery.is_empty() || !(dt.is_finite() && dt > 0.0) {
            return;
        }
        self.shouts.recovery.retain(|_, t| {
            *t -= dt;
            *t > 0.0
        });
    }
}
