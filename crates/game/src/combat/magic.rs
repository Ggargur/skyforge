//! Casting: how a spell leaves its caster and whom it reaches. What it
//! costs and what its effects then do is the runtime's
//! ([`sky_runtime::magic`]).
//!
//! By delivery (the `SPIT` of the spell, UESP "Skyrim:Magic"):
//!
//! - **Self**: on the caster.
//! - **Touch** (contact): on the nearest actor within [`TOUCH_REACH`] in
//!   front of the caster.
//! - **Aimed**: along the caster's aim. A fire-and-forget spell whose
//!   effect names a missile `PROJ` flies as one, with the arrows
//!   ([`archery::Arrow`], at the `PROJ`'s speed and gravity), and lands
//!   on the first actor or wall on its way. A concentration spell, and
//!   one whose `PROJ` is a beam, flame or cone (or missing), reaches the
//!   first actor along the aim at once, within the `PROJ`'s range (flames:
//!   a few paces; a beam: far). A cone (Unrelenting Force) reaches
//!   everyone within its range and its spread ([`cone_half_angle`]).
//! - **Target actor**: on the actor aimed at, within the spell's range.
//! - **Target location**: where the aim meets the world.
//!
//! Where a spell lands, the effects that have an **area** also reach
//! everyone within it (feet, [`FEET`] units each) but the caster, who
//! gets none of them even from a spell on himself
//! ([`ItemEffect::spares_the_caster`]).
//!
//! A fire-and-forget spell is charged for its `SPIT` charge time and
//! goes when let go; its magicka is taken then. A concentration spell
//! goes on for as long as it is held and the magicka (taken by the
//! second) lasts. A staff casts its enchantment the same way from its
//! charge, and a scroll in the hand the same way: one is used up as its
//! spell goes, or once as its stream starts, however long it is held (CK
//! wiki "Scroll"). A
//! weapon's enchantment lands with each of its hits, for its cost in
//! charge × `1 − √(Enchanting / 200)` ([`enchanting_discount`], UESP
//! "Skyrim:Enchanting Effects"; the player's: NPCs' weapons do not run
//! out, like their arrows), and so does a poison put on it, once.
//!
//! A spell that reanimates goes to the corpse aimed at, at once: its
//! projectile is not flown. Raised ones are summons ([`super::summon`]).
//!
//! A ward that breaks ([`MagicEvent::WardBroken`]) ends the cast of the
//! hand that held it. A stagger effect staggers by its magnitude, however
//! large (the masters give magnitudes of 1 to 100 to effects that only
//! stagger); a push (`PushActorAway`) slides its target away
//! ([`PUSH_SPEED`]), or, a hard one ([`RAGDOLL_PUSH`]), throws it to the
//! ground as a ragdoll ([`Knockdown`]: the live AI makes it,
//! [`crate::live`]). Summons are [`super::summon`]'s, shouts
//! [`super::shout`]'s.
//!
//! The spells play their `MGEF` sounds: the release sound as a spell
//! goes and the hit sound on whom it reaches.
//!
//! A hostile spell that reaches someone starts a fight like a blow. The
//! paralysed stand still, the calmed stop fighting, the afraid flee and
//! the frenzied attack whoever is near ([`sky_runtime::magic::MagicFlags`]).
//!
//! NPCs ([`SpellBook`]) choose by their spells' records, unless their
//! combat style (`CSTY`) gives magic no weight, and pay magicka: a spell
//! that restores their health below [`HEAL_BELOW`] of it; a ward while a
//! hostile spell of their foe's is on its way; with no summon at their
//! side, a conjuration, or a reanimation of a corpse nearby; a cloak that
//! is not up; else the costliest hostile spell (or staff) that reaches
//! the foe. In reach of their weapon they throw it only when its damage
//! by the style's magic weight is more than the weapon's by its own (CK
//! wiki "Combat Style", <https://ck.uesp.net/wiki/Combat_Style>), and
//! while one reaches that would be, they do not close in. Their graphs
//! play the casts ([`super::cast_graph`]).
//!
//! TODO(unverified): [`TOUCH_REACH`], the width of a stream
//! ([`STREAM_RADIUS`]), the default ranges, how long an NPC keeps a
//! concentration spell up, in which order an NPC picks among what it may
//! cast, that it holds its ground, and how
//! far a push of a given force slides, the forces that throw an actor
//! down and how long it lies. Areas and cones do not check for walls between. A cloak
//! reaches those near once a second. A cone's `PROJ` spread (degrees,
//! 8 to 20 in the masters) is taken as half its angle.

use std::collections::HashSet;
use std::sync::Arc;

use sky_records::magic::{archetype, casting, delivery, sound_type, spell_type};
use sky_runtime::magic::{
    Applied, Cast, FEET, HAND_LEFT, HAND_RIGHT, ItemEffect, MagicEvent, MagicItem, MagicKind,
};

use super::cast_graph::{FIRE_WAIT, Graphed};
use super::*;
use crate::player_graph::CastPose;

/// Units a touch spell reaches, before the target's radius.
pub const TOUCH_REACH: f32 = 160.0;
/// Units an aimed spell without a projectile, or one that names no
/// range, reaches.
pub const DEFAULT_SPELL_RANGE: f32 = 2000.0;
/// Units a spell reaches at most, whatever its records say.
pub const MAX_SPELL_RANGE: f32 = 8192.0;
/// Half the width of a stream or beam.
pub const STREAM_RADIUS: f32 = 20.0;
/// Seconds a spell that names no charge time takes an NPC.
pub const NPC_CAST_TIME: f32 = 0.5;
/// Seconds an NPC keeps a concentration spell up.
pub const NPC_STREAM: (f32, f32) = (1.5, 3.0);
/// The share of its health below which an NPC heals itself.
pub const HEAL_BELOW: f32 = 0.5;
/// Seconds between a cloak's bursts.
pub const CLOAK_EVERY: f32 = 1.0;
/// Units a summon appears back from where its spell met the world.
pub const SUMMON_BACK_OFF: f32 = 40.0;
/// Units a second of slide a push of force 1 gives (`PushActorAway`).
pub const PUSH_SPEED: f32 = 60.0;
/// Units a second upward a push of force 1 gives.
pub const PUSH_LIFT: f32 = 15.0;
/// The force of a push (`PushActorAway`) from which its target is thrown
/// to the ground as a ragdoll instead of sliding: Unrelenting Force's
/// last word pushes with 15. TODO(unverified): the original's threshold
/// (and how an actor's size and weight count) is not public.
pub const RAGDOLL_PUSH: f32 = 5.0;
/// A cone `PROJ`.
const PROJ_CONE: u16 = 0x10;
/// The spread (degrees) of a cone whose `PROJ` names none: the vanilla
/// shouts' cones spread 8 to 20, Unrelenting Force's 15 and 10.
pub const DEFAULT_CONE: f32 = 15.0;
/// How near the aim passes a part of a corpse for a reanimation to take
/// it: the corpse has no hull to test.
/// TODO(unverified): the port's; the original flies a projectile at it.
const CORPSE_RADIUS: f32 = 40.0;

/// Whether a push of `force` throws its target to the ground.
pub fn push_throws_down(force: f32) -> bool {
    force.is_finite() && force >= RAGDOLL_PUSH
}

/// The velocity (game units a second) a push of `force` from `from` gives
/// whoever is at `to`: away along the ground, and up.
pub fn push_velocity(from: Vec3, to: Vec3, force: f32) -> Vec3 {
    let away = (to - from).truncate().normalize_or(Vec2::X);
    (away * force * PUSH_SPEED).extend(force * PUSH_LIFT)
}

/// Half the angle (radians) of a cone of `spread` degrees.
pub fn cone_half_angle(spread: f32) -> f32 {
    let spread = if spread.is_finite() && spread > 0.0 {
        spread
    } else {
        DEFAULT_CONE
    };
    spread.min(80.0).to_radians()
}

/// `PROJ` types that are not flown: beam, flame, cone.
const PROJ_INSTANT: u16 = 0x04 | 0x08 | 0x10;

/// Why nothing was cast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoCast {
    Dead,
    Paralyzed,
    /// Playing a killmove (either side).
    InKillmove,
    /// Nothing to cast in that hand.
    NoSpell,
    NoMagicka,
    /// The staff is empty.
    NoCharge,
    /// Let go before it was charged.
    TooSoon,
    /// A rune with no surface within the spell's range.
    NoSurface,
    NotCasting,
}

/// A cast that went.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CastReport {
    pub item: GlobalFormId,
    /// Magicka (or charge) it took.
    pub cost: f32,
    /// A concentration spell let go: the seconds it was held.
    pub stream: Option<f32>,
    /// Both hands cast it at once ([`Combat::player_dual`]): the other
    /// hand's cast went with this one.
    pub dual: bool,
}

/// Where a cast is paid from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Purse {
    Magicka,
    /// A staff: the weapon and what it holds when full.
    Charge(GlobalFormId, f32),
    /// Nothing (an NPC's staff, a script's cast).
    Free,
    /// A scroll in the hand: one of them is used up.
    Scroll(GlobalFormId),
}

/// A spell the player is charging or keeping up.
#[derive(Debug, Clone)]
struct PlayerCast {
    item: Arc<MagicItem>,
    purse: Purse,
    held: f32,
    /// Magicka or charge a stream took so far.
    spent: f32,
    /// Scripts heard of this stream's cast (`OnSpellCast`).
    told: bool,
}

/// What tells a graph that the spell of a hand (left, right) is over.
pub(crate) const RELEASE_EVENT: [&str; 2] = ["MLh_SpellRelease_Event", "MRh_SpellRelease_Event"];

/// A spell an NPC is casting.
#[derive(Debug, Clone)]
pub(super) struct NpcCast {
    pub(super) item: Arc<MagicItem>,
    purse: Purse,
    /// On itself.
    heal: bool,
    /// Seconds until it goes (fire and forget) or ends (a stream).
    pub(super) time: f32,
    /// A shout: the shout and the words it shouts.
    pub(super) shout: Option<(GlobalFormId, usize)>,
    /// Cast with both hands ([`Runtime::dual_cast_item`]): `item` is the
    /// dual cast.
    pub(super) dual: bool,
    /// From the left hand: a spell of its own, beside the staff in the
    /// right.
    pub(super) left: bool,
    /// The chest of the foe it casts at, as of the last step: the art of
    /// a stream points there. `None` for a heal and before the first
    /// step; rebuilt every step, so never saved.
    at: Option<Vec3>,
    /// Scripts heard of this stream's cast (`OnSpellCast`).
    told: bool,
    /// Seconds since it began.
    pub(super) age: f32,
    /// Its graph raised the event the spell leaves at.
    pub(super) gone: bool,
    /// The corpse it raises.
    corpse: Option<GlobalFormId>,
}

/// What an NPC can cast in a fight.
#[derive(Debug, Clone, Default)]
pub struct SpellBook {
    /// Hostile spells it can send at a foe, costliest first, with what
    /// pays for each.
    offensive: Vec<(Arc<MagicItem>, Purse)>,
    /// A spell that restores its own health.
    heal: Option<Arc<MagicItem>>,
    /// Wards, against a spell coming at it.
    wards: Vec<Arc<MagicItem>>,
    /// What brings a creature or raises a corpse, and its cloaks: cast
    /// before it attacks, while it has none.
    summons: Vec<Arc<MagicItem>>,
    reanimates: Vec<Arc<MagicItem>>,
    cloaks: Vec<Arc<MagicItem>>,
    /// Its combat style's weight for magic.
    magic: f32,
    /// Its combat style's weight for shouts.
    shout: f32,
    /// Its shouts ([`super::shout`]).
    shouts: Vec<super::shout::KnownShout>,
}

impl SpellBook {
    /// `style_override`: the style `actor`'s package names, if any.
    fn of(rt: &Runtime, actor: GlobalFormId, style_override: Option<GlobalFormId>) -> SpellBook {
        let style = style_override
            .and_then(|s| rt.combat_style_record(s))
            .or_else(|| rt.combat_style(actor));
        let mut book = SpellBook {
            magic: style.as_ref().map_or(1.0, |s| s.general.magic),
            shout: style.as_ref().map_or(1.0, |s| s.general.shout),
            ..SpellBook::default()
        };
        for id in rt.actor_spells(actor) {
            let Some(item) = rt.magic_item(id) else {
                continue;
            };
            if item.kind != MagicKind::Spell
                || item.spell_type != spell_type::SPELL
                || !matches!(
                    item.casting,
                    casting::FIRE_AND_FORGET | casting::CONCENTRATION
                )
            {
                continue;
            }
            let heals = item.delivery == delivery::SELF
                && !item.hostile()
                && item.effects.iter().any(|e| {
                    e.def.actor_value == Some("health")
                        && !e.def.detrimental()
                        && e.def.archetype == archetype::VALUE_MODIFIER
                        && e.def.flags & sky_records::magic::MGEF_RECOVER == 0
                });
            let does = |a: u32| item.effects.iter().any(|e| e.def.archetype == a);
            let me = item.delivery == delivery::SELF;
            if me && item.ward() {
                book.wards.push(item);
            } else if does(archetype::SUMMON_CREATURE) {
                book.summons.push(item);
            } else if !me && does(archetype::REANIMATE) {
                book.reanimates.push(item);
            } else if me && does(archetype::CLOAK) {
                book.cloaks.push(item);
            } else if heals {
                if book
                    .heal
                    .as_ref()
                    .is_none_or(|h| h.base_cost() < item.base_cost())
                {
                    book.heal = Some(item);
                }
            } else if item.hostile()
                && (matches!(
                    item.delivery,
                    delivery::AIMED | delivery::TARGET_ACTOR | delivery::CONTACT
                ) || super::runes::is_rune(rt, &item))
            {
                book.offensive.push((item, Purse::Magicka));
            }
        }
        book.shouts = super::shout::known_shouts(rt, actor);
        for list in [
            &mut book.wards,
            &mut book.summons,
            &mut book.reanimates,
            &mut book.cloaks,
        ] {
            list.sort_by(|a, b| b.base_cost().total_cmp(&a.base_cost()));
        }
        book
    }

    pub fn is_empty(&self) -> bool {
        self.offensive.is_empty()
            && self.heal.is_none()
            && self.shouts.is_empty()
            && self.wards.is_empty()
            && self.summons.is_empty()
            && self.reanimates.is_empty()
            && self.cloaks.is_empty()
    }
}

/// What a caster weighs beside its spells.
pub(super) struct Situation<'a> {
    pub dist: f32,
    pub weapon_reach: f32,
    /// What its weapon does in a blow, by its style's weight for it.
    pub weapon_score: f32,
    /// Its own health, 0..=1.
    pub health: f32,
    pub target: GlobalFormId,
    pub player: GlobalFormId,
    /// It has a summon at its side.
    pub summoned: bool,
    /// The corpse near it that a reanimation would raise, if any.
    pub corpse: &'a dyn Fn(&MagicItem) -> Option<GlobalFormId>,
}

/// What one cast of `item` does to health, as its effects' magnitudes
/// say.
fn damage_of(item: &MagicItem) -> f32 {
    item.effects
        .iter()
        .filter(|e| e.def.actor_value == Some("health") && e.def.detrimental())
        .map(|e| e.magnitude.max(0.0))
        .sum()
}

/// The spells of a fight: who casts what.
#[derive(Debug, Default)]
pub(super) struct Spells {
    /// The player's hands (left, right).
    player: [Option<PlayerCast>; 2],
    /// A scroll read by a stream that ended without its key, by hand: if
    /// it was the last, the next tick takes it out of the hand.
    spent_scrolls: [Option<Purse>; 2],
    pub(super) npc: HashMap<GlobalFormId, NpcCast>,
    /// The casts NPCs' graphs play ([`super::cast_graph`]).
    pub(super) graphs: HashMap<GlobalFormId, super::cast_graph::Graphed>,
    books: HashMap<GlobalFormId, Arc<SpellBook>>,
    /// The enchantments of weapons, by weapon: the item and the charge
    /// the weapon holds.
    enchantments: HashMap<GlobalFormId, Option<(Arc<MagicItem>, f32)>>,
    cloak_in: f32,
    /// The player's shout key, held ([`super::shout`]).
    pub(super) player_shout: Option<super::shout::PlayerShout>,
    /// The player's power being cast ([`super::shout`]).
    pub(super) power: Option<super::shout::PowerCast>,
    /// Graph events owed by shouters and casters: the actor and the
    /// event ([`Combat::send_pending`]).
    pub(super) shout_events: Vec<(GlobalFormId, &'static str)>,
    /// A Whirlwind Sprint of the player's not yet handed to the host
    /// ([`Combat::take_player_dash`]).
    pub(super) player_dash: Option<super::shout::Dash>,
    /// What actors do because a package says so
    /// ([`super::package_act`]).
    pub(super) acting: super::package_act::Acting,
    /// Pushes to give the actors at the next think (it moves them).
    pub(super) knocks: Vec<(GlobalFormId, Vec3)>,
    /// Who the runtime holds as dual casting ([`Runtime::set_dual_casting`]).
    dual_on: HashSet<GlobalFormId>,
    /// The charge time of the dual spell the player's two hands hold, for
    /// its pose; [`Combat::sync_dual`] sets it each frame they cast.
    dual_charge: Option<f32>,
    /// A push on the player, for the host.
    pub(super) player_knock: Option<Vec3>,
    /// What objects cast ([`super::object_magic`]).
    pub(super) objects: super::object_magic::ObjectSpells,
    /// Actors thrown to the ground, for the host ([`Combat::take_knockdowns`]).
    pub(super) knockdowns: Vec<Knockdown>,
    /// Summons for the host to bring ([`Combat::take_summons`]).
    pub(super) summons: Vec<Summon>,
    /// Where each caster's target-location spell landed this frame.
    landed: HashMap<GlobalFormId, Vec3>,
    /// Explosions to set off ([`super::blast`]).
    pub(super) blasts: super::blast::Blasts,
}

/// Events and pushes kept at most until taken.
const MAX_PENDING: usize = 256;

/// An actor a spell or a shout throws to the ground: the host makes it
/// a ragdoll pushed at `velocity` (game units a second) and has it get up
/// later. For an actor that already lies thrown down it is one more shove
/// of its ragdoll.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Knockdown {
    pub actor: GlobalFormId,
    pub velocity: Vec3,
    /// Whom it fought: it goes back at them once up.
    pub foe: Option<GlobalFormId>,
}

/// A creature a summon effect brings for its caster.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summon {
    pub caster: GlobalFormId,
    /// The `NPC_`.
    pub creature: GlobalFormId,
    /// Seconds it stays.
    pub seconds: f32,
    /// How many summons the caster keeps at once with it.
    pub limit: usize,
    /// Where the spell landed: it appears there.
    pub at: Option<Vec3>,
}

impl Spells {
    /// A loaded game: nothing is being cast, and nothing known of what
    /// anyone can cast.
    pub(super) fn clear(&mut self) {
        self.player = [None, None];
        self.player_shout = None;
        self.power = None;
        self.npc.clear();
        self.graphs.clear();
        self.books.clear();
        self.shout_events.clear();
        self.player_dash = None;
        self.acting = Default::default();
        self.knocks.clear();
        self.knockdowns.clear();
        self.player_knock = None;
        self.summons.clear();
        self.objects.clear();
        self.blasts.clear();
        // `dual_on` stays: the next frame tells the runtime that nobody
        // casts now ([`Combat::sync_dual`]).
    }

    /// `actor` owes its graph `event`.
    pub(super) fn owe(&mut self, actor: GlobalFormId, event: &'static str) {
        if self.shout_events.len() < MAX_PENDING {
            self.shout_events.push((actor, event));
        }
    }

    /// Forgets what `actor` could cast (its spells or gear may change
    /// before its next fight) and what it was casting.
    pub(super) fn forget(&mut self, actor: GlobalFormId) {
        self.books.remove(&actor);
        self.npc.remove(&actor);
        // The runtime is told at the next frame ([`Combat::sync_dual`]).
    }

    /// `actor` stops casting (paralysed, staggered, its foe gone). Its
    /// graph is told: left in a shout's inhale it would hear no attack.
    pub(super) fn cancel(&mut self, actor: GlobalFormId) {
        if let Some(c) = self.npc.remove(&actor) {
            self.tell_end(actor, &c);
        }
    }

    /// Owes `actor`'s graph the end of the cast `c`.
    fn tell_end(&mut self, actor: GlobalFormId, c: &NpcCast) {
        if c.shout.is_some() {
            self.owe(actor, "shoutStop");
        } else if self.graphs.contains_key(&actor) {
            // Its hands tell the graph ([`super::cast_graph`]).
            return;
        } else {
            self.owe(actor, RELEASE_EVENT[HAND_RIGHT]);
        }
        if c.dual {
            self.owe(actor, RELEASE_EVENT[HAND_LEFT]);
        }
    }

    /// The enchantment of the weapon `w`: its item and its full charge.
    fn enchantment(&mut self, rt: &Runtime, w: &EquippedWeapon) -> Option<(Arc<MagicItem>, f32)> {
        self.enchantments
            .entry(w.form)
            .or_insert_with(|| {
                let item = rt.magic_item(w.info.enchantment?)?;
                let charge = if w.info.charge > 0 {
                    f32::from(w.info.charge)
                } else {
                    item.charge
                };
                Some((item, charge))
            })
            .clone()
    }

    /// The staff `actor` holds: its enchantment, the weapon and its full
    /// charge.
    fn staff(
        &mut self,
        gear: &HashMap<GlobalFormId, Gear>,
        rt: &Runtime,
        actor: GlobalFormId,
    ) -> Option<(Arc<MagicItem>, GlobalFormId, f32)> {
        let w = gear
            .get(&actor)?
            .weapon
            .as_ref()
            .filter(|w| w.info.animation_type == sky_world::actors::ANIM_STAFF)?;
        let (item, charge) = self.enchantment(rt, w)?;
        Some((item, w.form, charge))
    }

    /// Whether `id` has a spell to send `dist` away that its style
    /// would rather use than close in: it stays where it casts from.
    pub(super) fn holds_range(
        &self,
        rt: &Runtime,
        id: GlobalFormId,
        dist: f32,
        weapon_score: f32,
    ) -> bool {
        let Some(book) = self.books.get(&id) else {
            return false;
        };
        if book.magic <= 0.0 || book.offensive.is_empty() {
            return false;
        }
        let magicka = rt.actor_value(id, "magicka").unwrap_or(0.0);
        book.offensive.iter().any(|(item, purse)| {
            (matches!(purse, Purse::Free) || magicka >= cost_of(rt, id, item, *purse))
                && dist <= reach_of_spell(rt, item) * 0.9
                && damage_of(item) * book.magic > weapon_score
        })
    }

    /// `id`'s combat style changed: its book, which holds the style's
    /// weights, is made again.
    pub(super) fn restyle(&mut self, id: GlobalFormId) {
        self.books.remove(&id);
    }

    /// The book of what `id` can cast, made once a fight.
    fn book(
        &mut self,
        gear: &HashMap<GlobalFormId, Gear>,
        rt: &Runtime,
        id: GlobalFormId,
        style: Option<GlobalFormId>,
    ) -> Arc<SpellBook> {
        if let Some(b) = self.books.get(&id) {
            return Arc::clone(b);
        }
        let mut book = SpellBook::of(rt, id, style);
        if let Some((item, _, _)) = self.staff(gear, rt, id) {
            book.offensive.push((item, Purse::Free));
        }
        book.offensive
            .sort_by(|a, b| b.0.base_cost().total_cmp(&a.0.base_cost()));
        let book = Arc::new(book);
        self.books.insert(id, Arc::clone(&book));
        book
    }

    /// Whether `id`, ready to act with its foe `dist` away and `health`
    /// (0..=1) left, casts now: it then is [`Phase::Casting`].
    pub(super) fn starts_cast(
        &mut self,
        gear: &HashMap<GlobalFormId, Gear>,
        rng: &mut Rng,
        rt: &Runtime,
        id: GlobalFormId,
        style: Option<GlobalFormId>,
        s: &Situation<'_>,
    ) -> bool {
        let book = self.book(gear, rt, id, style);
        if book.is_empty() {
            return false;
        }
        // A shout, when its style shouts (vanilla csSinding: magic 0,
        // shout 1), its voice is ready and the foe within reach.
        if book.shout > 0.0
            && rt.voice_recovery(id) <= 0.0
            && let Some(s) = book
                .shouts
                .iter()
                .find(|k| s.dist <= reach_of_spell(rt, &k.item) * 0.9)
            && rng.range(0.0, 1.0) < super::shout::NPC_SHOUT_CHANCE
        {
            self.npc.insert(
                id,
                NpcCast {
                    item: Arc::clone(&s.item),
                    purse: Purse::Free,
                    heal: false,
                    time: super::shout::NPC_SHOUT_AIM,
                    shout: Some((s.shout, s.words)),
                    dual: false,
                    left: false,
                    at: None,
                    told: false,
                    age: 0.0,
                    gone: false,
                    corpse: None,
                },
            );
            rt.say_shout(id, s.shout, s.words, true);
            self.owe(id, "shoutStart");
            return true;
        }
        if book.magic <= 0.0 {
            return false;
        }
        let magicka = rt.actor_value(id, "magicka").unwrap_or(0.0);
        // A second of a stream, or the cast.
        let affordable = |item: &MagicItem, purse: Purse| {
            matches!(purse, Purse::Free) || magicka >= cost_of(rt, id, item, purse)
        };
        let pays = |item: &&Arc<MagicItem>| affordable(item, Purse::Magicka);
        let up = |item: &MagicItem| rt.active_effects(id).iter().any(|e| e.source == item.id);
        // A spell of the foe's on its way: a ward, held against it.
        let warded = || {
            let hostile = if s.target == s.player {
                self.player.iter().flatten().any(|c| c.item.hostile())
            } else {
                self.npc.get(&s.target).is_some_and(|c| c.item.hostile())
            };
            book.wards.iter().find(pays).filter(|w| hostile && !up(w))
        };
        let mut corpse = None;
        let mut first = || {
            if let Some(h) = book
                .heal
                .as_ref()
                .filter(|h| s.health < HEAL_BELOW && pays(h))
            {
                return Some((Arc::clone(h), true));
            }
            if let Some(w) = warded() {
                return Some((Arc::clone(w), false));
            }
            if !s.summoned {
                if let Some(m) = book.summons.iter().find(pays) {
                    return Some((Arc::clone(m), false));
                }
                for r in book.reanimates.iter().filter(pays) {
                    corpse = (s.corpse)(r);
                    if corpse.is_some() {
                        return Some((Arc::clone(r), false));
                    }
                }
            }
            let cloak = book.cloaks.iter().find(pays).filter(|c| !up(c))?;
            Some((Arc::clone(cloak), false))
        };
        let choice = if let Some((item, heal)) = first() {
            Some((item, Purse::Magicka, heal))
        } else {
            // In reach of its weapon it casts when the spell, by its
            // style's weight for magic, does more than the weapon. Any
            // that [`Spells::holds_range`] stays for is found here, or it
            // would stand and do nothing.
            book.offensive
                .iter()
                .find(|(item, purse)| {
                    affordable(item, *purse)
                        && s.dist <= reach_of_spell(rt, item) * 0.9
                        && (s.dist > s.weapon_reach
                            || damage_of(item) * book.magic > s.weapon_score)
                })
                .map(|(item, purse)| (Arc::clone(item), *purse, false))
        };
        let Some((mut item, purse, heal)) = choice else {
            return false;
        };
        // An NPC whose perks allow it casts a spell with both hands, for
        // what that costs, when it can pay (a staff, a scroll and its own
        // healing are not).
        // TODO(unverified): that it always does when it can; the
        // original's rule for when an NPC dual casts is not public.
        let mut dual = false;
        // A staff takes the right hand: its own casts are that one's,
        // a spell beside it the left's.
        let staff = self.staff(gear, rt, id).map(|(s, _, _)| s.id);
        let left = staff.is_some_and(|s| s != item.id);
        if !heal
            && staff.is_none()
            && item.delivery != delivery::SELF
            && purse == Purse::Magicka
            && let Some(d) = rt
                .dual_cast_item(id, &item)
                .filter(|d| affordable(d, Purse::Magicka))
        {
            item = d;
            dual = true;
        }
        let time = if item.concentration() {
            rng.range(NPC_STREAM.0, NPC_STREAM.1)
        } else if item.charge_time > 0.0 {
            item.charge_time
        } else {
            NPC_CAST_TIME
        };
        self.npc.insert(
            id,
            NpcCast {
                item,
                purse,
                heal,
                time,
                shout: None,
                dual,
                left,
                at: None,
                told: false,
                age: 0.0,
                gone: false,
                corpse,
            },
        );
        // NPCs cast with the right hand, a dual cast with the left
        // too.
        for &side in cast_hands(dual) {
            self.owe(id, cast_start_event(&self.npc[&id].item, side || left));
        }
        true
    }
}

/// The hands an NPC casts with, as `left`: the right, and for a dual cast
/// the left too.
fn cast_hands(dual: bool) -> &'static [bool] {
    if dual { &[false, true] } else { &[false] }
}

/// The event that starts casting `item` in a human graph's hand (the
/// left with `left`): by its casting and delivery, a ward its own.
pub fn cast_start_event(item: &MagicItem, left: bool) -> &'static str {
    let me = item.delivery == delivery::SELF;
    match (item.ward(), item.concentration(), me, left) {
        (true, _, _, false) => "MRh_WardStart",
        (true, _, _, true) => "MLh_WardStart",
        (_, true, true, false) => "MRh_SpellSelfConcentrationStart",
        (_, true, true, true) => "MLh_SpellSelfConcentrationStart",
        (_, true, false, false) => "MRh_SpellAimedConcentrationStart",
        (_, true, false, true) => "MLh_SpellAimedConcentrationStart",
        (_, false, true, false) => "MRh_SpellSelfStart",
        (_, false, true, true) => "MLh_SpellSelfStart",
        (_, false, false, false) => "MRh_SpellAimedStart",
        (_, false, false, true) => "MLh_SpellAimedStart",
    }
}

/// The event that starts casting `item` with both hands as one.
pub fn dual_start_event(item: &MagicItem) -> &'static str {
    let me = item.delivery == delivery::SELF;
    match (item.ward(), item.concentration(), me) {
        (true, _, _) => "DualMagic_WardStart",
        (_, true, true) => "DualMagic_SpellSelfConcentrationStart",
        (_, true, false) => "DualMagic_SpellAimedConcentrationStart",
        (_, false, true) => "DualMagic_SpellSelfStart",
        (_, false, false) => "DualMagic_SpellAimedStart",
    }
}

/// How far a spell reaches along the caster's aim.
pub(super) fn reach_of_spell(rt: &Runtime, item: &MagicItem) -> f32 {
    let proj = item.projectile().and_then(|p| rt.spell_projectile(p));
    let ok = |r: f32| r.is_finite() && r > 0.0;
    let r = match item.delivery {
        // A rune's `SPIT` range is in feet.
        delivery::TARGET_LOCATION if proj.as_ref().is_some_and(|p| p.lays_rune()) => {
            item.range * FEET
        }
        delivery::CONTACT => return TOUCH_REACH,
        delivery::SELF => return 0.0,
        _ => proj
            .as_ref()
            .filter(|p| p.kind & PROJ_INSTANT != 0)
            .map(|p| p.range)
            .filter(|r| ok(*r))
            .or(Some(item.range).filter(|r| ok(*r)))
            .unwrap_or(DEFAULT_SPELL_RANGE),
    };
    r.min(MAX_SPELL_RANGE)
}

/// Distance from `p` to the upright segment of `height` standing on
/// `feet`.
fn distance_to_body(p: Vec3, feet: Vec3, height: f32) -> f32 {
    let z = p.z.clamp(feet.z, feet.z + height.max(0.0));
    p.distance(Vec3::new(feet.x, feet.y, z))
}

impl Combat {
    /// The spell `actor` is casting, if any.
    pub fn casting(&self, actor: GlobalFormId) -> Option<GlobalFormId> {
        self.npc_casts()
            .find(|c| c.0 == actor)
            .map(|(_, item, ..)| item.id)
    }

    /// The NPCs casting and what (shouts included).
    /// With whether each casts with both hands.
    pub fn npc_casts(
        &self,
    ) -> impl Iterator<Item = (GlobalFormId, &MagicItem, bool, Option<Vec3>)> + '_ {
        self.spells
            .npc
            .iter()
            .map(|(&id, c)| (id, &*c.item, c.dual, c.at))
            .chain(self.spells.acting.casts())
    }

    /// The spell the player charges or keeps up in a hand.
    pub fn player_casting(&self, hand: usize) -> Option<GlobalFormId> {
        self.spells
            .player
            .get(hand)
            .and_then(|c| c.as_ref())
            .map(|c| c.item.id)
    }

    /// How far along the player's spell in `hand` is: seconds held and
    /// the item, while it is charged or kept up.
    pub fn player_charge(&self, hand: usize) -> Option<(&Arc<MagicItem>, f32)> {
        self.spells
            .player
            .get(hand)
            .and_then(|c| c.as_ref())
            .map(|c| (&c.item, c.held))
    }

    /// The player stops charging or keeping up its spells (a killmove
    /// holds it): nothing is cast or shouted.
    pub(crate) fn drop_player_casts(&mut self) {
        for hand in [HAND_LEFT, HAND_RIGHT] {
            if let Some(c) = self.spells.player[hand].take() {
                self.spells.spent_scrolls[hand] = c.told.then_some(c.purse);
            }
        }
        self.spells.player_shout = None;
        self.spells.player_dash = None;
        self.break_player_power();
    }

    /// The hands let go of their spells, nothing cast; a shout goes on.
    pub(crate) fn drop_hand_casts(&mut self, player: GlobalFormId) {
        self.end_player_cast(player, HAND_LEFT);
        self.end_player_cast(player, HAND_RIGHT);
    }

    /// The creatures summon effects brought since the last take, for the
    /// host to place and to keep at their caster's side.
    pub fn take_summons(&mut self) -> Vec<Summon> {
        std::mem::take(&mut self.spells.summons)
    }

    /// A push on the player since the last take (game units per second),
    /// for the host to give its body.
    pub fn take_player_knock(&mut self) -> Option<Vec3> {
        self.spells.player_knock.take()
    }

    /// Whether the player's attack key casts: a spell in its right hand,
    /// or a staff.
    pub fn player_casts(&mut self, rt: &Runtime) -> bool {
        let player = rt.player();
        rt.equipped_spell(player, HAND_RIGHT).is_some()
            || self.spells.staff(&self.gear, rt, player).is_some()
    }

    /// Puts `spell` in the player's hand (it learns the spell if it has
    /// to), or a scroll it carries; in the right hand, the weapons it
    /// holds go away. False for a form that is neither.
    pub fn player_equip_spell(
        &mut self,
        rt: &mut Runtime,
        hand: usize,
        spell: GlobalFormId,
    ) -> bool {
        let player = rt.player();
        let both = rt
            .magic_item(spell)
            .is_some_and(|i| i.slot == sky_runtime::magic::SpellSlot::Both);
        match rt.magic_item(spell).map(|i| i.kind) {
            Some(MagicKind::Spell) => {
                rt.add_spell(player, spell);
            }
            Some(MagicKind::Scroll) if rt.item_count(player, spell) > 0 => {}
            _ => return false,
        }
        if let Some(g) = self.gear.get(&player) {
            let hands: &[usize] = if both {
                &[HAND_LEFT, HAND_RIGHT]
            } else {
                std::slice::from_ref(&hand)
            };
            for &h in hands.iter().filter(|&&h| h <= HAND_RIGHT) {
                crate::inventory::free_hand_of(rt, player, h, g);
            }
            if hands.contains(&HAND_RIGHT) {
                self.player.draw = None;
            }
        }
        if let Some(c) = self.spells.player.get_mut(hand) {
            *c = None;
        }
        crate::inventory::clear_spell_hand(rt, player, hand);
        if both {
            rt.equip_spell(player, 1 - hand.min(1), Some(spell));
        }
        rt.equip_spell(player, hand, Some(spell))
    }

    /// The spell after the one in the player's right hand among those it
    /// knows that can be cast, by form; None when it knows none.
    pub fn player_next_spell(&mut self, rt: &mut Runtime) -> Option<GlobalFormId> {
        let player = rt.player();
        let known: Vec<GlobalFormId> = rt
            .actor_spells(player)
            .into_iter()
            .filter(|&s| {
                rt.magic_item(s).is_some_and(|i| {
                    i.kind == MagicKind::Spell
                        && matches!(i.casting, casting::FIRE_AND_FORGET | casting::CONCENTRATION)
                })
            })
            .collect();
        let now = rt.equipped_spell(player, HAND_RIGHT);
        let next = match now.and_then(|n| known.iter().position(|&s| s == n)) {
            Some(i) => *known.get(i + 1).or(known.first())?,
            None => *known.first()?,
        };
        self.player_equip_spell(rt, HAND_RIGHT, next);
        Some(next)
    }

    /// The player starts casting what is in `hand`: the spell there, or
    /// with the right hand its staff. A fire-and-forget spell goes at
    /// [`Combat::player_cast_release`]; a concentration spell goes on
    /// from the next frame until then.
    pub fn player_cast(&mut self, rt: &Runtime, hand: usize) -> Result<GlobalFormId, NoCast> {
        let player = rt.player();
        if rt.is_dead(player) {
            return Err(NoCast::Dead);
        }
        if rt.magic_flags(player).paralyzed {
            return Err(NoCast::Paralyzed);
        }
        if self.in_killmove(player) {
            return Err(NoCast::InKillmove);
        }
        if hand > HAND_RIGHT {
            return Err(NoCast::NoSpell);
        }
        let staff = (hand == HAND_RIGHT)
            .then(|| self.spells.staff(&self.gear, rt, player))
            .flatten();
        let (item, purse) = match staff {
            Some((item, weapon, charge)) => (item, Purse::Charge(weapon, charge)),
            None => {
                let spell = rt.equipped_spell(player, hand).ok_or(NoCast::NoSpell)?;
                let item = rt.magic_item(spell).ok_or(NoCast::NoSpell)?;
                let purse = if item.kind == MagicKind::Scroll {
                    Purse::Scroll(spell)
                } else {
                    Purse::Magicka
                };
                (item, purse)
            }
        };
        // Enough for one cast, or for a moment of a stream.
        let need = cost_of(rt, player, &item, purse) * if item.concentration() { 0.1 } else { 1.0 };
        if !can_pay(rt, player, purse, need) {
            return Err(match purse {
                Purse::Charge(..) => NoCast::NoCharge,
                _ => NoCast::NoMagicka,
            });
        }
        let id = item.id;
        self.spells.player[hand] = Some(PlayerCast {
            item,
            purse,
            held: 0.0,
            spent: 0.0,
            told: false,
        });
        Ok(id)
    }

    /// The dual cast the player's hands are making: both hold the same
    /// spell (not a scroll or a staff) and the player's perks allow it to
    /// be cast with both at once ([`Runtime::dual_cast_item`]). Without
    /// the perk, two hands holding one spell cast it twice.
    pub fn player_dual(&self, rt: &Runtime) -> Option<Arc<MagicItem>> {
        let [Some(l), Some(r)] = &self.spells.player else {
            return None;
        };
        if l.item.id != r.item.id || l.purse != Purse::Magicka || r.purse != Purse::Magicka {
            return None;
        }
        rt.dual_cast_item(rt.player(), &r.item)
    }

    /// The player lets go of what it casts with `hand`: a fire-and-forget
    /// spell charged long enough goes now, from `from` along `dir`; a
    /// concentration spell ends.
    #[allow(clippy::too_many_arguments)]
    pub fn player_cast_release(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        collision: Option<&CollisionWorld>,
        feet: Vec3,
        from: Vec3,
        dir: Vec3,
        hand: usize,
    ) -> Result<CastReport, NoCast> {
        let player = rt.player();
        // Both hands holding one spell let go of it together: one dual
        // cast, the other hand's cast is this one's.
        let dual = self.player_dual(rt);
        let mut c = self
            .spells
            .player
            .get_mut(hand)
            .and_then(Option::take)
            .ok_or(NoCast::NotCasting)?;
        if let Some(d) = &dual {
            if let Some(other) = self.spells.player[1 - hand].take() {
                c.held = c.held.min(other.held);
                c.spent += other.spent;
            }
            c.item = Arc::clone(d);
        }
        let dual = dual.is_some();
        if rt.is_dead(player) {
            return Err(NoCast::Dead);
        }
        if c.item.concentration() {
            drop_spent_scroll(rt, player, c.purse);
            return Ok(CastReport {
                item: c.item.id,
                cost: c.spent,
                stream: Some(c.held),
                dual,
            });
        }
        if c.held < c.item.charge_time {
            return Err(NoCast::TooSoon);
        }
        // A rune needs a surface within the spell's range: else nothing is
        // cast or paid (UESP "Skyrim:Fire Rune": the crosshair says so).
        if super::runes::is_rune(rt, &c.item)
            && super::runes::surface(collision, &c.item, from, dir).is_none()
        {
            return Err(NoCast::NoSurface);
        }
        if rt.magic_flags(player).paralyzed {
            return Err(NoCast::Paralyzed);
        }
        let cost = cost_of(rt, player, &c.item, c.purse);
        if !pay(rt, player, c.purse, cost) {
            return Err(match c.purse {
                Purse::Charge(..) => NoCast::NoCharge,
                _ => NoCast::NoMagicka,
            });
        }
        drop_spent_scroll(rt, player, c.purse);
        spell_sound(rt, &c.item, sound_type::RELEASE, player);
        rt.spell_was_cast(player, c.item.id);
        // A bound weapon comes into this hand.
        rt.set_cast_hand(Some((player, hand)));
        self.deliver(
            ai,
            scales,
            rt,
            (player, feet),
            collision,
            Delivery {
                caster: player,
                item: &c.item,
                from,
                dir,
                aim: None,
                seconds: None,
            },
        );
        rt.set_cast_hand(None);
        Ok(CastReport {
            item: c.item.id,
            cost,
            stream: None,
            dual,
        })
    }

    /// The player's spells this frame: what it charges charges, and its
    /// concentration spells go on while they can be paid.
    fn player_spells(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        feet: Vec3,
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        let player = rt.player();
        for purse in self
            .spells
            .spent_scrolls
            .iter_mut()
            .filter_map(Option::take)
        {
            drop_spent_scroll(rt, player, purse);
        }
        if self.spells.player.iter().all(Option::is_none) {
            return;
        }
        if rt.is_dead(player) || rt.magic_flags(player).paralyzed {
            self.end_player_cast(player, HAND_LEFT);
            self.end_player_cast(player, HAND_RIGHT);
            return;
        }
        let from = self.player_eye(feet);
        let dir = self.player_aim();
        // Two hands on one stream make one dual stream, from the right
        // hand, paid once.
        let dual = self.player_dual(rt);
        for c in self.spells.player.iter_mut().flatten() {
            c.held += dt;
        }
        // The dual stream starts when both hands have charged for the
        // dual spell's time (the hand that came later holds it back).
        let both_held = self
            .spells
            .player
            .iter()
            .flatten()
            .map(|c| c.held)
            .fold(f32::INFINITY, f32::min);
        for hand in [HAND_LEFT, HAND_RIGHT] {
            let Some(c) = &mut self.spells.player[hand] else {
                continue;
            };
            if !c.item.concentration() {
                continue;
            }
            let charged = match &dual {
                Some(d) => both_held >= d.charge_time,
                None => c.held >= c.item.charge_time,
            };
            if !charged || (dual.is_some() && hand == HAND_LEFT) {
                continue;
            }
            let item = dual.clone().unwrap_or_else(|| Arc::clone(&c.item));
            let cost = cost_of(rt, player, &item, c.purse) * dt;
            // A scroll is read once: its stream goes on while held.
            // TODO(unverified): how long the original lets it.
            let read = matches!(c.purse, Purse::Scroll(_)) && c.told;
            if !read && !pay(rt, player, c.purse, cost) {
                // A dual stream that cannot be paid ends in both hands.
                if dual.is_some() {
                    self.end_player_cast(player, HAND_LEFT);
                    self.end_player_cast(player, HAND_RIGHT);
                    return;
                }
                self.end_player_cast(player, hand);
                continue;
            }
            c.spent += cost;
            if !std::mem::replace(&mut c.told, true) {
                rt.spell_was_cast(player, item.id);
            }
            self.deliver(
                ai,
                scales,
                rt,
                (player, feet),
                collision,
                Delivery {
                    caster: player,
                    item: &item,
                    from,
                    dir,
                    aim: None,
                    seconds: Some(dt),
                },
            );
        }
    }

    /// What `player`'s hands (left, right) cast, for its graph.
    pub fn player_cast_poses(&self, player: GlobalFormId) -> [Option<CastPose>; 2] {
        let casts = &self.spells.player;
        let dual = self.spells.dual_on.contains(&player) && casts.iter().all(Option::is_some);
        [HAND_LEFT, HAND_RIGHT].map(|hand| {
            let c = casts[hand].as_ref()?;
            // A ritual's animation is its own machine's, not a hand's.
            if c.item.slot == sky_runtime::magic::SpellSlot::Both {
                return None;
            }
            // The dual spell starts when both hands have charged.
            let held = if dual {
                casts
                    .iter()
                    .flatten()
                    .map(|c| c.held)
                    .fold(c.held, f32::min)
            } else {
                c.held
            };
            Some(CastPose {
                start: if dual {
                    dual_start_event(&c.item)
                } else {
                    cast_start_event(&c.item, hand == HAND_LEFT)
                },
                dual,
                stream: c.item.concentration() || c.item.ward(),
                charged: held
                    >= (self.spells.dual_charge.filter(|_| dual)).unwrap_or(c.item.charge_time),
            })
        })
    }

    /// The player's cast in `hand` ends without its key: its graph is
    /// told, as the key will not be taken for that hand any more.
    pub(super) fn end_player_cast(&mut self, player: GlobalFormId, hand: usize) {
        if let Some(c) = self.spells.player[hand].take() {
            self.spells.spent_scrolls[hand] = c.told.then_some(c.purse);
            self.spells.owe(player, RELEASE_EVENT[hand]);
        }
    }

    /// Where the player's spells and arrows leave from.
    pub(super) fn player_eye(&self, feet: Vec3) -> Vec3 {
        self.player
            .eye
            .unwrap_or(feet + Vec3::Z * PLAYER_HEIGHT * 0.9)
    }

    /// The direction the player aims along.
    pub(super) fn player_aim(&self) -> Vec3 {
        self.player
            .aim
            .and_then(Vec3::try_normalize)
            .unwrap_or(Vec3::new(self.player.yaw.cos(), self.player.yaw.sin(), 0.0))
    }

    /// The casting NPCs this frame: a charged spell goes, a stream goes
    /// on. Returns those that are done.
    #[allow(clippy::too_many_arguments)]
    fn npc_spells(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        if self.spells.npc.is_empty() {
            return;
        }
        let ids: Vec<GlobalFormId> = self.spells.npc.keys().copied().collect();
        for id in ids {
            let fighter = self.fighters.get(&id);
            let casting = fighter.is_some_and(|f| matches!(f.phase, Phase::Casting));
            let target = fighter.and_then(|f| f.target);
            let Some(mut c) = self.spells.npc.remove(&id) else {
                continue;
            };
            let me = Self::spot(ai, scales, id);
            let (Some(me), true) = (me, casting && !rt.is_dead(id)) else {
                self.end_cast(id, c);
                continue;
            };
            if self.spells.graphs.get(&id).is_some_and(Graphed::equipping) {
                self.spells.npc.insert(id, c);
                continue;
            }
            c.age += dt;
            // A graph charges a stream before it flows, and lets a spell
            // go at its event ([`super::cast_graph`]).
            let waits = !c.gone && self.spells.graphs.contains_key(&id) && c.shout.is_none();
            let stream = c.item.concentration();
            if !(stream && waits && c.age < c.item.charge_time + FIRE_WAIT) {
                c.time -= dt;
            }
            // Whom it is cast at: nobody for one on itself.
            let mine = c.item.delivery == delivery::SELF;
            let aimed = c.corpse.or(target).filter(|_| !mine);
            let foe = aimed.and_then(|t| Self::spot_of(ai, scales, player, t));
            let from = me.chest();
            let dir = match &foe {
                Some(f) => f.chest() - from,
                None => Vec3::new(me.yaw.cos(), me.yaw.sin(), 0.0),
            };
            if !mine && foe.is_none() {
                self.end_cast(id, c);
                continue;
            }
            c.at = foe.as_ref().map(Spot::chest);
            if let Some((shout, words)) = c.shout {
                if c.time > 0.0 {
                    self.spells.npc.insert(id, c);
                    continue;
                }
                if let Ok(shouted) = rt.shout(id, shout, words) {
                    self.shout_goes(
                        ai, scales, rt, player, collision, id, shouted, from, dir, target,
                    );
                    // Its graph ends it ([`shout::send_owed`]).
                    self.cast_over(id);
                } else {
                    self.end_cast(id, c);
                }
                continue;
            }
            let early = if stream {
                waits && c.age < c.item.charge_time + FIRE_WAIT
            } else {
                c.time > 0.0 || (waits && c.time > -FIRE_WAIT)
            };
            if early {
                self.spells.npc.insert(id, c);
                continue;
            }
            let cost = cost_of(rt, id, &c.item, c.purse) * if stream { dt } else { 1.0 };
            if !pay(rt, id, c.purse, cost) {
                self.end_cast(id, c);
                continue;
            }
            let item = Arc::clone(&c.item);
            if !stream {
                spell_sound(rt, &item, sound_type::RELEASE, id);
            }
            // Once for a stream, as it begins.
            if !std::mem::replace(&mut c.told, true) {
                rt.spell_was_cast(id, item.id);
            }
            self.deliver(
                ai,
                scales,
                rt,
                player,
                collision,
                Delivery {
                    caster: id,
                    item: &item,
                    from,
                    dir,
                    aim: aimed,
                    seconds: stream.then_some(dt),
                },
            );
            let healed = c.heal && rt.actor_value_percentage(id, "health").unwrap_or(1.0) >= 1.0;
            if stream && c.time > 0.0 && !healed {
                self.spells.npc.insert(id, c);
            } else {
                self.end_cast(id, c);
            }
        }
    }

    /// `id` is done with the cast `c`: its graph is told, and it is
    /// ready again.
    fn end_cast(&mut self, id: GlobalFormId, c: NpcCast) {
        self.spells.tell_end(id, &c);
        self.cast_over(id);
    }

    /// `id`, done casting, is ready again.
    fn cast_over(&mut self, id: GlobalFormId) {
        let pause = self.rng.range(ATTACK_PAUSE.0, ATTACK_PAUSE.1);
        if let Some(f) = self.fighters.get_mut(&id)
            && matches!(f.phase, Phase::Casting)
        {
            f.enter(Phase::Ready);
            f.pause = pause;
        }
    }

    /// Magic's part of a frame, after the swings: time passes for the
    /// effects on everyone, scripts' casts go out, cloaks burn, and the
    /// player's and the NPCs' spells charge, go or go on.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn magic(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        let i = self.config.difficulty.index();
        let d = &self.config.difficulty_settings;
        rt.set_magic_difficulty(d.by_player[i], d.to_player[i]);
        rt.tick_magic(dt);
        rt.tick_shouts(dt);
        for e in rt.take_magic_events() {
            match e {
                MagicEvent::Stagger {
                    target, magnitude, ..
                } => self.spell_stagger(player.0, target, magnitude),
                MagicEvent::Knock {
                    source,
                    magnitude,
                    radius,
                } => self.knock_area(ai, rt, player, source, magnitude, radius),
                MagicEvent::Push {
                    source,
                    target,
                    force,
                } => self.push(ai, rt, player, source, target, force),
                MagicEvent::Summon {
                    caster,
                    creature,
                    seconds,
                    limit,
                } => {
                    if self.spells.summons.len() < MAX_PENDING {
                        let at = self.spells.landed.remove(&caster);
                        self.spells.summons.push(Summon {
                            caster,
                            creature,
                            seconds,
                            limit,
                            at,
                        });
                    }
                }
                MagicEvent::Raised {
                    caster,
                    corpse,
                    limit,
                } => self.raised(corpse, caster, limit),
                MagicEvent::Hazard {
                    target,
                    caster,
                    hazard,
                } => {
                    if let Some(spot) = Self::spot_of(ai, scales, player, target) {
                        self.hazards.add_owned(hazard, spot.feet, caster);
                    }
                }
                MagicEvent::Banish { target } => self.banish(target),
                MagicEvent::Disarm { target } => {
                    if self.disarms.len() < super::MAX_DISARMS {
                        self.disarms.push(target);
                    }
                }
                MagicEvent::Command {
                    target,
                    caster,
                    limit,
                } => self.command(target, caster, limit),
                MagicEvent::WardBroken { target } => self.ward_broken(rt, target),
                MagicEvent::WardHit { .. } => {}
            }
        }
        self.spells.landed.clear();
        self.sync_raised(rt);
        self.object_magic(ai, scales, rt, player, collision, dt);
        for r in rt.take_cast_requests() {
            let Some(item) = rt.magic_item(r.item) else {
                continue;
            };
            let spot = Self::spot_of(ai, scales, player, r.source);
            let from = match (&spot, rt.position(r.source)) {
                (Some(s), _) => s.chest(),
                (None, Some(p)) => Vec3::from(p),
                (None, None) => continue,
            };
            let to = r
                .target
                .and_then(|t| Self::spot_of(ai, scales, player, t))
                .map(|s| s.chest());
            let dir = match (to, &spot) {
                (Some(to), _) => to - from,
                (None, Some(s)) => Vec3::new(s.yaw.cos(), s.yaw.sin(), 0.0),
                (None, None) => Vec3::X,
            };
            self.deliver(
                ai,
                scales,
                rt,
                player,
                collision,
                Delivery {
                    caster: r.caster.unwrap_or(r.source),
                    item: &item,
                    from,
                    dir,
                    aim: r.target,
                    seconds: None,
                },
            );
        }
        self.spells.cloak_in -= dt;
        if self.spells.cloak_in <= 0.0 {
            self.spells.cloak_in = CLOAK_EVERY;
            for (wearer, spell, reach) in rt.cloaks() {
                let (Some(at), Some(item)) = (
                    Self::spot_of(ai, scales, player, wearer),
                    rt.magic_item(spell),
                ) else {
                    continue;
                };
                for (id, feet, _, height) in Self::bodies(ai, rt, player) {
                    if id != wearer && distance_to_body(at.chest(), feet, height) <= reach {
                        let seconds = item.concentration().then_some(CLOAK_EVERY);
                        self.touch_shown(rt, wearer, id, &item, seconds, false);
                    }
                }
            }
        }
        let mine = dt * self.player_rate;
        self.player_spells(ai, scales, rt, player.1, collision, mine);
        self.player_shout_tick(ai, scales, rt, player.1, collision, mine);
        self.npc_spells(ai, scales, rt, player, collision, dt);
        self.sync_dual(rt);
    }

    /// Tells the runtime who casts with both hands now (`IsDualCasting`):
    /// an NPC with a dual cast under way and the player charging or
    /// holding one; those it held before and no longer do are told
    /// they do not.
    fn sync_dual(&mut self, rt: &mut Runtime) {
        if self.spells.dual_on.is_empty()
            && self.spells.npc.is_empty()
            && self.spells.acting.casts().next().is_none()
            && self.spells.player.iter().all(Option::is_none)
        {
            return;
        }
        let mut now: HashSet<GlobalFormId> = self
            .spells
            .npc
            .iter()
            .filter(|(_, c)| c.dual)
            .map(|(&id, _)| id)
            .chain(self.spells.acting.casts().filter(|c| c.2).map(|c| c.0))
            .collect();
        let dual = self.player_dual(rt);
        self.spells.dual_charge = dual.as_ref().map(|d| d.charge_time);
        if dual.is_some() {
            now.insert(rt.player());
        }
        for &gone in self.spells.dual_on.difference(&now) {
            rt.set_dual_casting(gone, false);
        }
        for &id in &now {
            rt.set_dual_casting(id, true);
        }
        self.spells.dual_on = now;
    }

    /// The place of `id`: the player's, a running actor's, or where the
    /// runtime has it.
    fn place_of(
        ai: &Ai,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        id: GlobalFormId,
    ) -> Option<Vec3> {
        if id == player.0 {
            Some(player.1)
        } else {
            ai.actor(id)
                .map(|a| a.feet())
                .or_else(|| rt.position(id).map(Vec3::from))
        }
    }

    /// `target` is staggered with `magnitude` by a spell or a knock.
    fn spell_stagger(&mut self, player: GlobalFormId, target: GlobalFormId, magnitude: f32) {
        if target == player {
            self.stagger_player(player, Some(magnitude));
        }
        // As with a blow: not one going down, or one held by a killmove or
        // paralysis.
        if let Some(f) = self.fighters.get_mut(&target)
            && !matches!(
                f.phase,
                Phase::Paired | Phase::Paralyzed | Phase::Down | Phase::Fleeing | Phase::Drawing
            )
        {
            self.spells.cancel(target);
            f.stagger_by(magnitude);
        }
    }

    /// `source` knocks the actors within `radius` (`KnockAreaEffect`): each
    /// running one but itself, and the player, is staggered with
    /// `magnitude`. The game's scripts call it a stagger
    /// (`dragonActorSCRIPT`, `HelgenHallCollapseScript`). TODO(unverified):
    /// whether it also throws them back or down, or moves loose things, and
    /// that the radius is from their feet.
    fn knock_area(
        &mut self,
        ai: &Ai,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        source: GlobalFormId,
        magnitude: f32,
        radius: f32,
    ) {
        if source != player.0 && !rt.same_space(source, player.0) {
            return;
        }
        let Some(from) = Self::place_of(ai, rt, player, source) else {
            return;
        };
        let near: Vec<GlobalFormId> = (ai.actors().iter())
            .map(|a| (a.reference, a.feet()))
            .chain([player])
            .filter(|&(id, at)| id != source && at.distance(from) <= radius && !rt.is_dead(id))
            .map(|(id, _)| id)
            .collect();
        for id in near {
            self.spell_stagger(player.0, id, magnitude);
        }
    }

    /// `source` pushes `target` away with `force` (`PushActorAway`): it
    /// slides off, staggered (see [`PUSH_SPEED`]); a strong push throws it
    /// to the ground ([`RAGDOLL_PUSH`]).
    fn push(
        &mut self,
        ai: &Ai,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        source: GlobalFormId,
        target: GlobalFormId,
        force: f32,
    ) {
        if rt.is_dead(target) || self.spells.knocks.len() >= MAX_PENDING {
            return;
        }
        let (Some(from), Some(to)) = (
            Self::place_of(ai, rt, player, source),
            Self::place_of(ai, rt, player, target),
        ) else {
            return;
        };
        let v = push_velocity(from, to, force);
        if target == player.0 {
            *self.spells.player_knock.get_or_insert(Vec3::ZERO) += v;
            self.stagger_player(target, Some(1.0));
            return;
        }
        if push_throws_down(force) {
            // Already thrown (by another push of the same spell): the
            // harder of the two throws it.
            if let Some(k) = self
                .spells
                .knockdowns
                .iter_mut()
                .find(|k| k.actor == target)
            {
                if v.length_squared() > k.velocity.length_squared() {
                    k.velocity = v;
                }
                return;
            }
            // Thrown a moment ago: the push shoves its ragdoll.
            if rt.is_ragdolled(target) {
                if self.spells.knockdowns.len() < MAX_PENDING {
                    self.spells.knockdowns.push(Knockdown {
                        actor: target,
                        velocity: v,
                        foe: None,
                    });
                }
                return;
            }
            if self.throw_down(ai, rt, player, target, v) {
                return;
            }
        }
        self.spells.knocks.push((target, v));
        if let Some(f) = self.fighters.get_mut(&target)
            && !matches!(f.phase, Phase::Down | Phase::Paired)
        {
            self.spells.cancel(target);
            f.stagger_by(1.0);
        }
    }

    /// Throws `target` to the ground, pushed at `velocity` (the host
    /// makes it a ragdoll, [`Combat::take_knockdowns`]). False when it
    /// cannot be: of a race never knocked down, not running, down already
    /// (bleeding out), in a killmove, or too many are waiting; it is then staggered as usual.
    pub(super) fn throw_down(
        &mut self,
        ai: &Ai,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        target: GlobalFormId,
        velocity: Vec3,
    ) -> bool {
        if target == player.0
            || rt.is_dead(target)
            || rt.is_disabled(target)
            || rt.is_bleeding_out(target)
            || !rt.actor_can_be_knocked_down(target)
            || self.spells.knockdowns.len() >= MAX_PENDING
            || ai.actor(target).is_none()
            || self
                .fighters
                .get(&target)
                .is_some_and(|f| matches!(f.phase, Phase::Down | Phase::Paired))
        {
            return false;
        }
        let foe = self
            .fighters
            .get(&target)
            .and_then(|f| f.target)
            .or_else(|| rt.combat_target(target));
        self.spells.cancel(target);
        self.spells.knockdowns.push(Knockdown {
            actor: target,
            velocity,
            foe,
        });
        true
    }

    /// The actors thrown to the ground since the last take, for the host
    /// to make ragdolls of ([`Knockdown`]).
    pub fn take_knockdowns(&mut self) -> Vec<Knockdown> {
        std::mem::take(&mut self.spells.knockdowns)
    }

    /// Gives the pushed their pushes (the think, which moves them).
    pub(super) fn give_knocks(&mut self, ai: &mut Ai) {
        for (id, v) in std::mem::take(&mut self.spells.knocks) {
            ai.knock(id, v);
        }
    }

    /// `target`'s ward broke: the hands that held it let go.
    fn ward_broken(&mut self, rt: &Runtime, target: GlobalFormId) {
        if target == rt.player() {
            for hand in [HAND_LEFT, HAND_RIGHT] {
                if self.spells.player[hand]
                    .as_ref()
                    .is_some_and(|c| c.item.ward())
                {
                    self.end_player_cast(target, hand);
                }
            }
        } else if self.spells.npc.get(&target).is_some_and(|c| c.item.ward())
            && let Some(c) = self.spells.npc.remove(&target)
        {
            self.end_cast(target, c);
        }
    }

    /// Everyone alive: the running actors and the player, with feet,
    /// radius and height.
    pub(super) fn bodies(
        ai: &Ai,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
    ) -> Vec<(GlobalFormId, Vec3, f32, f32)> {
        let mut out: Vec<_> = ai
            .actors()
            .iter()
            .filter(|a| !rt.is_dead(a.reference) && !rt.is_disabled(a.reference))
            .map(|a| {
                let c = a.capsule();
                (a.reference, a.feet(), c.radius, c.height)
            })
            .collect();
        if !rt.is_dead(player.0) {
            out.push((player.0, player.1, PLAYER_RADIUS, PLAYER_HEIGHT));
        }
        out
    }

    /// The first living body but `except` along `dir` from `from` within
    /// `range`, and where the ray ends (on it, on the world, or at its
    /// range).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn first_along(
        ai: &Ai,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        from: Vec3,
        dir: Vec3,
        range: f32,
        except: GlobalFormId,
        object: Option<GlobalFormId>,
    ) -> (Option<GlobalFormId>, Vec3) {
        let dir = dir.normalize_or(Vec3::X);
        let wall = collision.and_then(|c| wall_ahead(c, object, from, dir, range));
        let reach = wall.unwrap_or(range).min(range);
        let to = from + dir * reach;
        // Every frame for a stream: nothing is collected.
        let mut best: Option<(f32, GlobalFormId)> = None;
        let mut consider = |id: GlobalFormId, t: Option<f32>| {
            if let Some(t) = t
                && best.is_none_or(|(b, _)| t < b)
            {
                best = Some((t, id));
            }
        };
        for a in ai.actors() {
            let id = a.reference;
            if id == except || rt.is_dead(id) || rt.is_disabled(id) {
                continue;
            }
            consider(id, hull::shot(a, from, to, STREAM_RADIUS));
        }
        if player.0 != except && !rt.is_dead(player.0) {
            let radius = PLAYER_RADIUS + STREAM_RADIUS;
            let t = archery::segment_hits_cylinder(from, to, player.1, radius, PLAYER_HEIGHT);
            consider(player.0, t);
        }
        match best {
            Some((t, id)) => (Some(id), from + (to - from) * t),
            None => (None, to),
        }
    }

    /// Sends a spell on its way (see the module docs).
    pub(super) fn deliver(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        d: Delivery<'_>,
    ) {
        let item = d.item;
        // A rune lies where its caster looks, or at the feet of the one it
        // is meant for, and does nothing yet.
        if super::runes::is_rune(rt, item) {
            let dir = match d.aim.and_then(|t| Self::spot_of(ai, scales, player, t)) {
                Some(s) => s.feet - d.from,
                None => d.dir,
            };
            if !item.makes_invisible() {
                rt.break_invisibility(d.caster);
            }
            if let Some(spot) = super::runes::surface(collision, item, d.from, dir) {
                self.lay_rune(d.caster, item, spot);
            }
            return;
        }
        // `IsDualCasting` holds while a dual cast goes out; the frame's
        // end ([`Combat::sync_dual`]) ends it for a caster not still
        // holding one.
        if item.dual_cast && self.spells.dual_on.len() < sky_runtime::magic::MAX_DUAL_CASTERS {
            rt.set_dual_casting(d.caster, true);
            self.spells.dual_on.insert(d.caster);
        }
        let range = reach_of_spell(rt, item);
        let object = (!rt.is_living_kind(d.caster)).then_some(d.caster);
        if !item.makes_invisible() {
            rt.break_invisibility(d.caster);
        }
        if d.caster == rt.player() && item.hostile() {
            rt.end_ethereal(d.caster);
        }
        let reanimates = |e: &ItemEffect| e.def.archetype == archetype::REANIMATE;
        if item.delivery != delivery::SELF && item.effects.iter().any(reanimates) {
            let along = d.dir.normalize_or(Vec3::X);
            let corpse = d
                .aim
                .filter(|&t| rt.is_dead(t))
                .or_else(|| corpse_along(rt, collision, d.from, along, range));
            if let Some(c) = corpse {
                let at = collision
                    .and_then(|w| w.ragdoll_places(c.0)?.first().copied())
                    .unwrap_or(d.from);
                self.land(ai, rt, player, &d, Some(c), at);
            }
            return;
        }
        match item.delivery {
            delivery::SELF => {
                let at = Self::spot_of(ai, scales, player, d.caster).map_or(d.from, |s| s.chest());
                self.land(ai, rt, player, &d, Some(d.caster), at);
            }
            delivery::CONTACT => {
                let Some(me) = Self::spot_of(ai, scales, player, d.caster) else {
                    return;
                };
                let yaw = d.dir.y.atan2(d.dir.x);
                let target = Self::bodies(ai, rt, player)
                    .into_iter()
                    .filter(|b| {
                        b.0 != d.caster
                            && (in_reach(me.feet, yaw, b.1, range + b.2)
                                || ai
                                    .actor(b.0)
                                    .is_some_and(|a| hull::swing_meets(a, me.feet, yaw, range)))
                    })
                    .min_by(|a, b| a.1.distance(me.feet).total_cmp(&b.1.distance(me.feet)));
                if let Some((id, feet, _, height)) = target {
                    self.land(
                        ai,
                        rt,
                        player,
                        &d,
                        Some(id),
                        feet + Vec3::Z * height * CHEST,
                    );
                }
            }
            delivery::TARGET_ACTOR => {
                let (hit, at) = match d.aim {
                    Some(t) => match Self::spot_of(ai, scales, player, t) {
                        Some(s) if s.chest().distance(d.from) <= range => (Some(t), s.chest()),
                        _ => (None, d.from),
                    },
                    None => Self::first_along(
                        ai, rt, player, collision, d.from, d.dir, range, d.caster, object,
                    ),
                };
                if hit.is_some() {
                    self.land(ai, rt, player, &d, hit, at);
                }
            }
            delivery::TARGET_LOCATION => {
                let dir = d.dir.normalize_or(Vec3::X);
                let reach = collision
                    .and_then(|c| wall_ahead(c, object, d.from, dir, range))
                    .unwrap_or(range);
                // Effects without an area land on nobody here; a summon
                // is the caster's own.
                let at = d.from + dir * reach;
                let own = item
                    .effects
                    .iter()
                    .any(|e| e.def.archetype == sky_records::magic::archetype::SUMMON_CREATURE);
                if own && self.spells.landed.len() < MAX_PENDING {
                    // Back off the wall, onto the ground near it.
                    self.spells
                        .landed
                        .insert(d.caster, at - dir * SUMMON_BACK_OFF);
                }
                self.land(ai, rt, player, &d, own.then_some(d.caster), at);
            }
            // Aimed.
            _ => {
                let proj = item.projectile().and_then(|p| rt.spell_projectile(p));
                let flown = d.seconds.is_none()
                    && proj.as_ref().is_some_and(|p| p.kind & PROJ_INSTANT == 0);
                if flown {
                    self.arrows
                        .launch_spell(d.caster, item, proj.as_deref(), d.from, d.dir);
                    return;
                }
                if let Some(p) = proj.as_ref().filter(|p| p.kind & PROJ_CONE != 0) {
                    // A cone reaches everyone in it (Unrelenting Force).
                    let half = cone_half_angle(p.cone_spread);
                    let dir = d.dir.normalize_or(Vec3::X);
                    let wall = collision
                        .and_then(|c| wall_ahead(c, object, d.from, dir, range))
                        .unwrap_or(range);
                    for (id, feet, radius, height) in Self::bodies(ai, rt, player) {
                        let chest = feet + Vec3::Z * height * CHEST;
                        let to = chest - d.from;
                        let along = to.dot(dir);
                        if id == d.caster || along <= 0.0 || along > wall.min(range) + radius {
                            continue;
                        }
                        let off = (to - dir * along).length();
                        if off <= along * half.tan() + radius {
                            self.touch_shown(rt, d.caster, id, item, d.seconds, false);
                        }
                    }
                    return;
                }
                let (hit, at) = Self::first_along(
                    ai, rt, player, collision, d.from, d.dir, range, d.caster, object,
                );
                self.shoot_runes(d.from, at);
                // What breaks on the way takes the spell too.
                for thing in super::objects::Things::of(rt, collision).touched(d.from, at) {
                    self.spell_on_thing(rt, thing, d.caster, item);
                }
                if hit.is_some() || (d.seconds.is_none() && item.area() > 0) {
                    self.land(ai, rt, player, &d, hit, at);
                }
            }
        }
    }

    /// A spell lands at `at`, on `direct` if anyone: its effects go on
    /// that one, and those with an area on everyone else within it.
    pub(super) fn land(
        &mut self,
        ai: &Ai,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        d: &Delivery<'_>,
        direct: Option<GlobalFormId>,
        at: Vec3,
    ) {
        // A spell on oneself that is all area ([`ItemEffect::spares_the_caster`])
        // puts nothing on its caster: the first it reaches is who it was
        // cast on, for the school's experience.
        let mut teaches = false;
        if let Some(t) = direct {
            let a = self.touch(rt, d.caster, t, d.item, d.seconds, false);
            teaches = t == d.caster && a.effects == 0;
            teaches &= d.item.effects.iter().all(ItemEffect::spares_the_caster);
            if t != d.caster || a.effects > 0 {
                self.show_hit(t, d.item, d.seconds.is_some());
            }
        }
        if d.seconds.is_none() && self.impacts.len() < super::MAX_SPELL_EVENTS {
            self.impacts.push(super::SpellImpact {
                at,
                item: Arc::clone(d.item),
            });
        }
        if d.seconds.is_none() && d.item.delivery == delivery::AIMED {
            self.shoot_runes(d.from, at);
        }
        if d.seconds.is_none() {
            // Off what it met, as a shot's: its sight starts in the open.
            let back = match direct {
                None => d.dir.normalize_or_zero() * super::BACK_OFF,
                Some(_) => Vec3::ZERO,
            };
            self.spell_explosion(rt, d, at - back);
        }
        let area = d.item.area();
        if area == 0 {
            return;
        }
        let reach = area as f32 * FEET;
        for (id, feet, radius, height) in Self::bodies(ai, rt, player) {
            if Some(id) == direct || id == d.caster {
                continue;
            }
            if distance_to_body(at, feet, height) <= reach + radius {
                let splash = !teaches;
                let a = self.touch_in(rt, d.caster, id, d.item, d.seconds, splash, true);
                teaches &= a.effects == 0;
                self.show_hit(id, d.item, d.seconds.is_some());
            }
        }
    }

    /// A fire-and-forget spell that landed at `at` sets off the explosion
    /// it is drawn with: its effects' own, else its projectile's when the
    /// `PROJ` is flagged to have one.
    fn spell_explosion(&mut self, rt: &mut Runtime, d: &Delivery<'_>, at: Vec3) {
        let effects = d.item.effects.iter().find_map(|e| e.def.explosion);
        let id = effects.or_else(|| {
            let p = d.item.projectile().and_then(|p| rt.spell_projectile(p))?;
            p.explosion.filter(|_| p.explodes)
        });
        let Some(expl) = id else {
            return;
        };
        let blame = match rt.is_living_kind(d.caster) {
            true => Some(d.caster),
            false => self.spells.objects.blames.get(&d.caster).copied(),
        };
        self.spells.blasts.add(super::blast::SetOff {
            expl,
            at,
            blame,
            spare: Some(d.caster),
            flown: rt.is_living_kind(d.caster),
            draw: false,
            carries: None,
        });
    }

    /// A missile spell reached `target` (or the world) at `at`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn missile_lands(
        &mut self,
        ai: &Ai,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        caster: GlobalFormId,
        item: &Arc<MagicItem>,
        target: Option<GlobalFormId>,
        at: Vec3,
        dir: Vec3,
    ) {
        let d = Delivery {
            caster,
            item,
            from: at,
            dir,
            aim: None,
            seconds: None,
        };
        self.land(ai, rt, player, &d, target, at);
    }

    /// [`touch`](Self::touch), shown: the hit is reported for its
    /// hit shaders and art.
    pub(super) fn touch_shown(
        &mut self,
        rt: &mut Runtime,
        caster: GlobalFormId,
        target: GlobalFormId,
        item: &Arc<MagicItem>,
        seconds: Option<f32>,
        splash: bool,
    ) -> Applied {
        let a = self.touch(rt, caster, target, item, seconds, splash);
        self.show_hit(target, item, seconds.is_some());
        a
    }

    /// Reports the hit for the item's hit shaders and art, when it has any.
    pub(super) fn show_hit(
        &mut self,
        target: GlobalFormId,
        item: &Arc<MagicItem>,
        concentration: bool,
    ) {
        let shown = item
            .effects
            .iter()
            .any(|e| e.def.hit_shader.is_some() || e.def.hit_art.is_some());
        if shown && self.spell_hits.len() < super::MAX_SPELL_EVENTS {
            self.spell_hits.push(super::SpellHit {
                target,
                item: Arc::clone(item),
                concentration,
            });
        }
    }

    /// `item`'s effects go on `target` by `caster`: a hostile one starts
    /// a fight, and what it took is reported as a blow.
    pub(super) fn touch(
        &mut self,
        rt: &mut Runtime,
        caster: GlobalFormId,
        target: GlobalFormId,
        item: &MagicItem,
        seconds: Option<f32>,
        splash: bool,
    ) -> Applied {
        self.touch_in(rt, caster, target, item, seconds, splash, splash)
    }

    /// [`touch`](Self::touch), where `area` says an area caught `target`
    /// (it starts no fight among friends) apart from `splash`, which
    /// leaves out the effects that have none ([`Cast::splash`]).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn touch_in(
        &mut self,
        rt: &mut Runtime,
        caster: GlobalFormId,
        target: GlobalFormId,
        item: &MagicItem,
        seconds: Option<f32>,
        splash: bool,
        area: bool,
    ) -> Applied {
        let caster = match self.spells.objects.blames.get(&caster) {
            Some(&actor) if !rt.is_living_kind(caster) => actor,
            // An object's spell that nobody is blamed for: its effects,
            // and nothing anyone did.
            None if !rt.is_living_kind(caster) => {
                if seconds.is_none() {
                    spell_sound(rt, item, sound_type::ON_HIT, target);
                }
                return rt.apply_magic(Cast {
                    item,
                    target,
                    caster: Some(caster),
                    seconds,
                    splash,
                });
            }
            _ => caster,
        };
        // Asked before the effects, as for a blow.
        let begun = rt.was_assaulted(target);
        let enemy = self.enemy_of_its_own(rt, target, caster, begun);
        let a = rt.apply_magic(Cast {
            item,
            target,
            caster: Some(caster),
            seconds,
            splash,
        });
        if seconds.is_none() && caster != target {
            spell_sound(rt, item, sound_type::ON_HIT, target);
        }
        if caster == target || !(a.hostile || (item.hostile() && a.kept_off > 0)) {
            return a;
        }
        let outcome = a.outcome.unwrap_or_else(|| {
            HitOutcome::Damaged(rt.actor_value(target, "health").unwrap_or(0.0))
        });
        let dealt = (a.raw, a.damage);
        self.after_hit(rt, caster, target, (enemy, begun), outcome, area, dealt);
        a
    }

    /// What `caster`'s hurting of another brings: the fight, the crime and
    /// the blow reported. `begun` and `enemy` were asked before the hurt.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn after_hit(
        &mut self,
        rt: &mut Runtime,
        caster: GlobalFormId,
        target: GlobalFormId,
        (enemy, begun): (bool, bool),
        outcome: HitOutcome,
        area: bool,
        (raw, damage): (f32, f32),
    ) {
        let player = rt.player();
        if target == player {
            if !matches!(outcome, HitOutcome::Damaged(_)) {
                self.player.blocking = false;
                self.player.draw = None;
                self.spells.player = [None, None];
            }
        } else if matches!(outcome, HitOutcome::Damaged(_)) {
            self.provoke(rt, caster, target, area);
        }
        if caster == player && target != player && self.striking != Some(target) {
            self.player_crime(rt, target, (enemy, begun), outcome, true);
        }
        let blow = Blow {
            attacker: caster,
            target,
            raw,
            damage,
            power: false,
            blocked: false,
            kind: BlowKind::Spell,
            outcome,
            sneak: 1.0,
            critical: false,
            source: None,
            blocked_with: None,
            at: None,
        };
        if self.blows.len() < MAX_BLOWS {
            self.blows.push(blow);
        }
    }

    /// What a weapon's hit carries: its enchantment (for charge, when the
    /// player's) and the poison on it.
    pub(super) fn weapon_magic(
        &mut self,
        rt: &mut Runtime,
        attacker: GlobalFormId,
        target: GlobalFormId,
        weapon: Option<GlobalFormId>,
        hand: usize,
    ) {
        let player = rt.player();
        let held = self
            .gear
            .get(&attacker)
            .and_then(|g| g.held(weapon).cloned());
        if let Some(w) = held
            && w.info.animation_type != sky_world::actors::ANIM_STAFF
            && let Some((item, charge)) = self.spells.enchantment(rt, &w)
        {
            // The wielder's Enchanting skill lowers what a hit costs:
            // × (1 − √(skill / 200)) (UESP "Skyrim:Enchanting Effects",
            // charges per use), worked out at each hit.
            let cost = item.base_cost()
                * enchanting_discount(rt.actor_value(attacker, "enchanting").unwrap_or(0.0));
            if attacker != player || rt.use_hand_charge(attacker, hand, w.form, charge, cost) {
                self.touch(rt, attacker, target, &item, None, false);
            }
        }
        if weapon.is_some()
            && let Some(poison) = rt.take_poison(attacker)
            && let Some(item) = rt.magic_item(poison)
        {
            self.touch(rt, attacker, target, &item, None, false);
        }
    }
}

impl Combat {
    /// A blow about to kill `target`: what of the weapon's enchantment
    /// traps a soul goes on it first, while it still lives for that
    /// (UESP "Skyrim:Soul Trap (effect)": "the killing blow will fill
    /// the gem"; `magicSoulTrapFXScript` has a case for an enchantment
    /// landing with the death). The charge is spent, and the rest is
    /// refused the dead, by [`Combat::weapon_magic`] after the blow.
    pub(super) fn trap_before_death(
        &mut self,
        rt: &mut Runtime,
        attacker: GlobalFormId,
        target: GlobalFormId,
        weapon: Option<GlobalFormId>,
        hand: usize,
    ) {
        let held = (self.gear.get(&attacker)).and_then(|g| g.held(weapon).cloned());
        let Some(w) = held.filter(|w| w.info.animation_type != sky_world::actors::ANIM_STAFF)
        else {
            return;
        };
        let Some((item, charge)) = self.spells.enchantment(rt, &w) else {
            return;
        };
        let cost = item.base_cost()
            * enchanting_discount(rt.actor_value(attacker, "enchanting").unwrap_or(0.0));
        if attacker == rt.player() && rt.hand_charge(attacker, hand, w.form, charge) < cost {
            return;
        }
        let mut traps = (*item).clone();
        traps.effects.retain(|e| {
            e.def.archetype == archetype::SOUL_TRAP
                || (e.def.scripts.iter())
                    .any(|s| s.name.eq_ignore_ascii_case("magicSoulTrapFXScript"))
        });
        if !traps.effects.is_empty() {
            self.touch(rt, attacker, target, &traps, None, false);
        }
    }
}

/// The nearest corpse the aim from `from` along `dir` passes, within
/// `range` and with no wall before it.
fn corpse_along(
    rt: &Runtime,
    collision: Option<&CollisionWorld>,
    from: Vec3,
    dir: Vec3,
    range: f32,
) -> Option<GlobalFormId> {
    let w = collision?;
    // Nothing through walls; a little past one for a body against it.
    let reach = wall_ahead(w, None, from, dir, range).map_or(range, |t| t + CORPSE_RADIUS);
    let mut best: Option<(f32, GlobalFormId)> = None;
    for key in w.ragdoll_keys() {
        let id = GlobalFormId(key);
        if !rt.is_dead(id) {
            continue;
        }
        for p in w.ragdoll_places(key).unwrap_or_default() {
            let t = (p - from).dot(dir);
            let near = (p - from - dir * t).length() <= CORPSE_RADIUS;
            if near && t >= 0.0 && t <= reach.min(range) && best.is_none_or(|(b, _)| t < b) {
                best = Some((t, id));
            }
        }
    }
    best.map(|(_, id)| id)
}

/// How far off the world stops a spell going from `from`; what `object`
/// casts is not stopped by the object, nor by what it is set into.
fn wall_ahead(
    world: &CollisionWorld,
    object: Option<GlobalFormId>,
    from: Vec3,
    dir: Vec3,
    range: f32,
) -> Option<f32> {
    match object {
        Some(o) => world.world_ray_past(o.0, from, dir, range),
        None => world.world_ray(from, dir, range),
    }
}

/// One sending of a spell.
pub(super) struct Delivery<'a> {
    pub(super) caster: GlobalFormId,
    pub(super) item: &'a Arc<MagicItem>,
    pub(super) from: Vec3,
    pub(super) dir: Vec3,
    /// The actor it is meant for (an NPC's foe, a script's target).
    pub(super) aim: Option<GlobalFormId>,
    /// A concentration spell: the seconds this sending covers.
    pub(super) seconds: Option<f32>,
}

/// Plays `item`'s sound of `kind` from `source`, when it has one.
pub(super) fn spell_sound(rt: &mut Runtime, item: &MagicItem, kind: u32, source: GlobalFormId) {
    if let Some(s) = item.sound(kind) {
        rt.play_sound(s, Some(source));
    }
}

/// What of an enchantment's charge a hit costs at Enchanting `skill`:
/// `1 − √(skill / 200)`, at least a tenth (the formula reaches 0 at 200).
pub fn enchanting_discount(skill: f32) -> f32 {
    let skill = if skill.is_finite() {
        skill.clamp(0.0, 200.0)
    } else {
        0.0
    };
    (1.0 - (skill / 200.0).sqrt()).max(0.1)
}

/// The last scroll read leaves the hand.
fn drop_spent_scroll(rt: &mut Runtime, player: GlobalFormId, purse: Purse) {
    let Purse::Scroll(scroll) = purse else {
        return;
    };
    if rt.item_count(player, scroll) > 0 {
        return;
    }
    for h in [HAND_LEFT, HAND_RIGHT] {
        if rt.equipped_spell(player, h) == Some(scroll) {
            rt.equip_spell(player, h, None);
        }
    }
}

/// What a cast costs `caster` from `purse`: per cast, or per second.
fn cost_of(rt: &Runtime, caster: GlobalFormId, item: &MagicItem, purse: Purse) -> f32 {
    match purse {
        Purse::Magicka => rt.spell_cost(caster, item),
        Purse::Charge(..) => item.base_cost(),
        Purse::Free | Purse::Scroll(_) => 0.0,
    }
}

fn can_pay(rt: &Runtime, caster: GlobalFormId, purse: Purse, cost: f32) -> bool {
    match purse {
        // In god mode nothing is spent, so nothing is needed.
        Purse::Magicka if rt.god() && caster == rt.player() => true,
        Purse::Magicka => rt.actor_value(caster, "magicka").unwrap_or(0.0) >= cost,
        Purse::Charge(weapon, full) => rt.weapon_charge(caster, weapon, full) >= cost,
        Purse::Free => true,
        Purse::Scroll(scroll) => rt.item_count(caster, scroll) > 0,
    }
}

fn pay(rt: &mut Runtime, caster: GlobalFormId, purse: Purse, cost: f32) -> bool {
    match purse {
        Purse::Magicka => rt.spend_magicka(caster, cost),
        Purse::Charge(weapon, full) => rt.use_charge(caster, weapon, full, cost),
        Purse::Free => true,
        Purse::Scroll(scroll) => rt.remove_item(caster, scroll, 1) == 1,
    }
}

impl Arrows {
    /// Sends `item` flying from `from` along `dir` as its projectile.
    pub(super) fn launch_spell(
        &mut self,
        caster: GlobalFormId,
        item: &Arc<MagicItem>,
        proj: Option<&sky_world::actors::ProjectileInfo>,
        from: Vec3,
        dir: Vec3,
    ) {
        let mut flight = Flight::of(proj);
        if proj.is_none_or(|p| !(p.gravity.is_finite() && p.gravity > 0.0)) {
            flight.gravity = 0.0;
        }
        if self.list.len() >= MAX_ARROWS {
            let old = self.list.remove(0);
            self.drop_id(old.id);
        }
        self.count += 1;
        self.list.push(Arrow {
            id: ARROW_ID | (self.count & (ARROW_ID - 1)),
            shooter: caster,
            weapon: None,
            ammo: item.id,
            model: proj.and_then(|p| p.model.clone()).unwrap_or_default(),
            position: from,
            velocity: dir.normalize_or(Vec3::X) * flight.speed,
            flight,
            raw: 0.0,
            age: 0.0,
            flown: 0.0,
            stuck: None,
            spell: Some(Arc::clone(item)),
            trap: None,
            burst: None,
            order: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cast broken off ends in the graph too: left inhaling a shout, it
    /// would take no attack (#305); a spell would stay up (#366).
    #[test]
    fn a_broken_off_cast_is_ended_in_the_graph() {
        let item = MagicItem {
            id: GlobalFormId(1),
            edid: String::new(),
            kind: sky_runtime::magic::MagicKind::Spell,
            spell_type: 0,
            flags: 0,
            stored_cost: 0.0,
            manual_cost: false,
            casting: 0,
            delivery: 0,
            slot: sky_runtime::magic::SpellSlot::Either,
            charge_time: 0.0,
            range: 0.0,
            charge: 0.0,
            staff: false,
            casting_perk: None,
            effects: Vec::new(),
            dual_cast: false,
        };
        let actor = GlobalFormId(2);
        for (shout, owed) in [
            (Some((GlobalFormId(3), 0)), vec![(actor, "shoutStop")]),
            (None, vec![(actor, "MRh_SpellRelease_Event")]),
        ] {
            let mut spells = Spells::default();
            let cast = NpcCast {
                item: Arc::new(item.clone()),
                purse: Purse::Free,
                heal: false,
                time: 1.0,
                shout,
                dual: false,
                left: false,
                at: None,
                told: false,
                age: 0.0,
                gone: false,
                corpse: None,
            };
            spells.npc.insert(actor, cast);
            spells.cancel(actor);
            assert!(spells.npc.is_empty());
            assert_eq!(spells.shout_events, owed);
        }
    }

    #[test]
    fn a_dual_cast_starts_both_hands_of_an_npc() {
        assert_eq!(cast_hands(false), &[false]);
        assert_eq!(cast_hands(true), &[false, true]);
    }

    #[test]
    fn only_a_strong_push_throws_down() {
        assert!(!push_throws_down(1.0));
        assert!(!push_throws_down(RAGDOLL_PUSH - 0.1));
        assert!(push_throws_down(RAGDOLL_PUSH));
        assert!(push_throws_down(15.0));
        assert!(!push_throws_down(f32::NAN));
        assert!(!push_throws_down(f32::INFINITY));
    }

    #[test]
    fn a_push_goes_away_from_its_source_and_up() {
        let v = push_velocity(Vec3::ZERO, Vec3::new(100.0, 0.0, 50.0), 2.0);
        assert!((v.x - 2.0 * PUSH_SPEED).abs() < 1e-3 && v.y.abs() < 1e-3);
        assert!(
            (v.z - 2.0 * PUSH_LIFT).abs() < 1e-3,
            "up, whatever the heights"
        );
        // From the same spot: along +x, not a NaN.
        assert!(push_velocity(Vec3::ONE, Vec3::ONE, 1.0).is_finite());
    }
}
