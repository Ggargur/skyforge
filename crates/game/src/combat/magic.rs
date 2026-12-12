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
//!   a few paces; a beam: far).
//! - **Target actor**: on the actor aimed at, within the spell's range.
//! - **Target location**: where the aim meets the world.
//!
//! Where a spell lands, the effects that have an **area** also reach
//! everyone within it (feet, [`FEET`] units each) but the caster.
//!
//! A fire-and-forget spell is charged for its `SPIT` charge time and
//! goes when let go; its magicka is taken then. A concentration spell
//! goes on for as long as it is held and the magicka (taken by the
//! second) lasts. A staff casts its enchantment the same way from its
//! charge. A weapon's enchantment lands with each of its hits, for its
//! cost in charge (the player's; NPCs' weapons do not run out, like
//! their arrows), and so does a poison put on it, once.
//!
//! A hostile spell that reaches someone starts a fight like a blow. The
//! paralysed stand still, the calmed stop fighting, the afraid flee and
//! the frenzied attack whoever is near ([`sky_runtime::magic::MagicFlags`]).
//!
//! NPCs ([`SpellBook`]): one that knows a spell that restores its own
//! health casts it below [`HEAL_BELOW`] of its health; one that knows
//! hostile spells (or holds a staff) and has the magicka casts the
//! costliest it can pay for that reaches its foe, unless its combat
//! style (`CSTY`) gives magic no weight.
//!
//! TODO(unverified): [`TOUCH_REACH`], the width of a stream
//! ([`STREAM_RADIUS`]), the default ranges, how long an NPC keeps a
//! concentration spell up, when it prefers a spell to its weapon, and
//! the behavior graph's events for casting (none are sent: an NPC casts
//! from its fighting stance). Areas do not check for walls. A cloak
//! reaches those near once a second.

use std::sync::Arc;

use sky_records::magic::{casting, delivery, spell_type};
use sky_runtime::magic::{
    Applied, Cast, FEET, HAND_LEFT, HAND_RIGHT, MagicEvent, MagicItem, MagicKind,
};

use super::*;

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
/// How often, in reach of its weapon, an NPC casts instead of swinging.
pub const CAST_IN_MELEE: f32 = 0.5;
/// Seconds between a cloak's bursts.
pub const CLOAK_EVERY: f32 = 1.0;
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
}

/// Where a cast is paid from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Purse {
    Magicka,
    /// A staff: the weapon and what it holds when full.
    Charge(GlobalFormId, f32),
    /// Nothing (an NPC's staff, a script's cast).
    Free,
}

/// A spell the player is charging or keeping up.
#[derive(Debug, Clone)]
struct PlayerCast {
    item: Arc<MagicItem>,
    purse: Purse,
    held: f32,
    /// Magicka or charge a stream took so far.
    spent: f32,
}

/// A spell an NPC is casting.
#[derive(Debug, Clone)]
struct NpcCast {
    item: Arc<MagicItem>,
    purse: Purse,
    /// On itself.
    heal: bool,
    /// Seconds until it goes (fire and forget) or ends (a stream).
    time: f32,
}

/// What an NPC can cast in a fight.
#[derive(Debug, Clone, Default)]
pub struct SpellBook {
    /// Hostile spells it can send at a foe, costliest first, with what
    /// pays for each.
    offensive: Vec<(Arc<MagicItem>, Purse)>,
    /// A spell that restores its own health.
    heal: Option<Arc<MagicItem>>,
    /// Its combat style's weight for magic.
    magic: f32,
}

impl SpellBook {
    fn of(rt: &Runtime, actor: GlobalFormId) -> SpellBook {
        let mut book = SpellBook {
            magic: rt.combat_style(actor).map_or(1.0, |s| s.general.magic),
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
                        && e.def.archetype == sky_records::magic::archetype::VALUE_MODIFIER
                        && e.def.flags & sky_records::magic::MGEF_RECOVER == 0
                });
            if heals {
                if book
                    .heal
                    .as_ref()
                    .is_none_or(|h| h.base_cost() < item.base_cost())
                {
                    book.heal = Some(item);
                }
            } else if item.hostile()
                && matches!(
                    item.delivery,
                    delivery::AIMED | delivery::TARGET_ACTOR | delivery::CONTACT
                )
            {
                book.offensive.push((item, Purse::Magicka));
            }
        }
        book
    }

    pub fn is_empty(&self) -> bool {
        self.offensive.is_empty() && self.heal.is_none()
    }
}

/// The spells of a fight: who casts what.
#[derive(Debug, Default)]
pub(super) struct Spells {
    /// The player's hands (left, right).
    player: [Option<PlayerCast>; 2],
    npc: HashMap<GlobalFormId, NpcCast>,
    books: HashMap<GlobalFormId, Arc<SpellBook>>,
    /// The enchantments of weapons, by weapon: the item and the charge
    /// the weapon holds.
    enchantments: HashMap<GlobalFormId, Option<(Arc<MagicItem>, f32)>>,
    cloak_in: f32,
    /// Summons asked for and not done.
    pub(super) summons_ignored: u32,
}

impl Spells {
    /// A loaded game: nothing is being cast, and nothing known of what
    /// anyone can cast.
    pub(super) fn clear(&mut self) {
        self.player = [None, None];
        self.npc.clear();
        self.books.clear();
    }

    /// Forgets what `actor` could cast (its spells or gear may change
    /// before its next fight) and what it was casting.
    pub(super) fn forget(&mut self, actor: GlobalFormId) {
        self.books.remove(&actor);
        self.npc.remove(&actor);
    }

    /// `actor` stops casting (paralysed, staggered).
    pub(super) fn cancel(&mut self, actor: GlobalFormId) {
        self.npc.remove(&actor);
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

    /// The book of what `id` can cast, made once a fight.
    fn book(
        &mut self,
        gear: &HashMap<GlobalFormId, Gear>,
        rt: &Runtime,
        id: GlobalFormId,
    ) -> Arc<SpellBook> {
        if let Some(b) = self.books.get(&id) {
            return Arc::clone(b);
        }
        let mut book = SpellBook::of(rt, id);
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
    #[allow(clippy::too_many_arguments)]
    pub(super) fn starts_cast(
        &mut self,
        gear: &HashMap<GlobalFormId, Gear>,
        rng: &mut Rng,
        rt: &Runtime,
        id: GlobalFormId,
        dist: f32,
        weapon_reach: f32,
        health: f32,
    ) -> bool {
        let book = self.book(gear, rt, id);
        if book.is_empty() || book.magic <= 0.0 {
            return false;
        }
        let magicka = rt.actor_value(id, "magicka").unwrap_or(0.0);
        // A second of a stream, or the cast.
        let affordable = |item: &MagicItem, purse: Purse| {
            matches!(purse, Purse::Free) || magicka >= cost_of(rt, id, item, purse)
        };
        let choice = if let Some(h) = book
            .heal
            .as_ref()
            .filter(|h| health < HEAL_BELOW && affordable(h, Purse::Magicka))
        {
            Some((Arc::clone(h), Purse::Magicka, true))
        } else if dist <= weapon_reach && rng.range(0.0, 1.0) >= CAST_IN_MELEE {
            None
        } else {
            book.offensive
                .iter()
                .find(|(item, purse)| {
                    affordable(item, *purse) && dist <= reach_of_spell(rt, item) * 0.9
                })
                .map(|(item, purse)| (Arc::clone(item), *purse, false))
        };
        let Some((item, purse, heal)) = choice else {
            return false;
        };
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
            },
        );
        true
    }
}

/// How far a spell reaches along the caster's aim.
fn reach_of_spell(rt: &Runtime, item: &MagicItem) -> f32 {
    let proj = item.projectile().and_then(|p| rt.spell_projectile(p));
    let ok = |r: f32| r.is_finite() && r > 0.0;
    let r = match item.delivery {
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
        self.spells.npc.get(&actor).map(|c| c.item.id)
    }

    /// The spell the player charges or keeps up in a hand.
    pub fn player_casting(&self, hand: usize) -> Option<GlobalFormId> {
        self.spells
            .player
            .get(hand)
            .and_then(|c| c.as_ref())
            .map(|c| c.item.id)
    }

    /// The player stops charging or keeping up its spells (a killmove
    /// holds it): nothing is cast.
    pub(crate) fn drop_player_casts(&mut self) {
        self.spells.player = [None, None];
    }

    /// Summons scripts or spells asked for that the game does not do.
    pub fn summons_ignored(&self) -> u32 {
        self.spells.summons_ignored
    }

    /// Whether the player's attack key casts: a spell in its right hand,
    /// or a staff.
    pub fn player_casts(&mut self, rt: &Runtime) -> bool {
        let player = rt.player();
        rt.equipped_spell(player, HAND_RIGHT).is_some()
            || self.spells.staff(&self.gear, rt, player).is_some()
    }

    /// Puts `spell` in the player's hand (it learns the spell if it has
    /// to); in the right hand, the weapons it holds go away. False for a
    /// form that is not a spell.
    pub fn player_equip_spell(
        &mut self,
        rt: &mut Runtime,
        hand: usize,
        spell: GlobalFormId,
    ) -> bool {
        let player = rt.player();
        if rt
            .magic_item(spell)
            .is_none_or(|i| i.kind != MagicKind::Spell)
        {
            return false;
        }
        rt.add_spell(player, spell);
        if hand == HAND_RIGHT
            && let Some(g) = self.gear.get(&player)
        {
            for w in [g.weapon.as_ref(), g.ranged.as_ref()].into_iter().flatten() {
                rt.set_equipped(player, w.form, false);
            }
            self.player.draw = None;
        }
        if let Some(c) = self.spells.player.get_mut(hand) {
            *c = None;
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
                (rt.magic_item(spell).ok_or(NoCast::NoSpell)?, Purse::Magicka)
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
        });
        Ok(id)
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
        let c = self
            .spells
            .player
            .get_mut(hand)
            .and_then(Option::take)
            .ok_or(NoCast::NotCasting)?;
        if rt.is_dead(player) {
            return Err(NoCast::Dead);
        }
        if c.item.concentration() {
            return Ok(CastReport {
                item: c.item.id,
                cost: c.spent,
                stream: Some(c.held),
            });
        }
        if c.held < c.item.charge_time {
            return Err(NoCast::TooSoon);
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
        Ok(CastReport {
            item: c.item.id,
            cost,
            stream: None,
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
        if self.spells.player.iter().all(Option::is_none) {
            return;
        }
        let player = rt.player();
        if rt.is_dead(player) || rt.magic_flags(player).paralyzed {
            self.spells.player = [None, None];
            return;
        }
        let from = self.player_eye(feet);
        let dir = self.player_aim();
        for hand in [HAND_LEFT, HAND_RIGHT] {
            let Some(c) = &mut self.spells.player[hand] else {
                continue;
            };
            c.held += dt;
            if !c.item.concentration() || c.held < c.item.charge_time {
                continue;
            }
            let cost = cost_of(rt, player, &c.item, c.purse) * dt;
            if !pay(rt, player, c.purse, cost) {
                self.spells.player[hand] = None;
                continue;
            }
            c.spent += cost;
            let item = Arc::clone(&c.item);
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

    /// Where the player's spells and arrows leave from.
    fn player_eye(&self, feet: Vec3) -> Vec3 {
        self.player
            .eye
            .unwrap_or(feet + Vec3::Z * PLAYER_HEIGHT * 0.9)
    }

    /// The direction the player aims along.
    fn player_aim(&self) -> Vec3 {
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
                self.end_cast(id);
                continue;
            };
            c.time -= dt;
            let foe = target.and_then(|t| Self::spot_of(ai, scales, player, t));
            let from = me.chest();
            let dir = match (&foe, c.heal) {
                (Some(f), false) => f.chest() - from,
                _ => Vec3::new(me.yaw.cos(), me.yaw.sin(), 0.0),
            };
            if !c.heal && foe.is_none() {
                self.end_cast(id);
                continue;
            }
            let stream = c.item.concentration();
            if !stream && c.time > 0.0 {
                self.spells.npc.insert(id, c);
                continue;
            }
            let cost = cost_of(rt, id, &c.item, c.purse) * if stream { dt } else { 1.0 };
            if !pay(rt, id, c.purse, cost) {
                self.end_cast(id);
                continue;
            }
            let item = Arc::clone(&c.item);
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
                    aim: if c.heal { None } else { target },
                    seconds: stream.then_some(dt),
                },
            );
            let healed = c.heal && rt.actor_value_percentage(id, "health").unwrap_or(1.0) >= 1.0;
            if stream && c.time > 0.0 && !healed {
                self.spells.npc.insert(id, c);
            } else {
                self.end_cast(id);
            }
        }
    }

    /// `id` is done casting: it is ready again.
    fn end_cast(&mut self, id: GlobalFormId) {
        self.spells.npc.remove(&id);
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
        for e in rt.take_magic_events() {
            match e {
                MagicEvent::Stagger { target } => {
                    if let Some(f) = self.fighters.get_mut(&target)
                        && !matches!(f.phase, Phase::Fleeing | Phase::Drawing | Phase::Down)
                    {
                        self.spells.cancel(target);
                        f.stagger();
                    }
                }
                // Nothing is spawned at run time yet.
                MagicEvent::Summon { .. } => {
                    self.spells.summons_ignored = self.spells.summons_ignored.saturating_add(1);
                }
            }
        }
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
                        self.touch(rt, wearer, id, &item, seconds, false);
                    }
                }
            }
        }
        self.player_spells(ai, scales, rt, player.1, collision, dt);
        self.npc_spells(ai, scales, rt, player, collision, dt);
    }

    /// Everyone alive: the running actors and the player, with feet,
    /// radius and height.
    fn bodies(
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
    fn first_along(
        ai: &Ai,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        from: Vec3,
        dir: Vec3,
        range: f32,
        except: GlobalFormId,
    ) -> (Option<GlobalFormId>, Vec3) {
        let dir = dir.normalize_or(Vec3::X);
        let wall = collision.and_then(|c| c.world_ray(from, dir, range));
        let reach = wall.unwrap_or(range).min(range);
        let to = from + dir * reach;
        // Every frame for a stream: nothing is collected.
        let mut best: Option<(f32, GlobalFormId)> = None;
        let mut consider = |id: GlobalFormId, feet: Vec3, radius: f32, height: f32| {
            if let Some(t) =
                archery::segment_hits_cylinder(from, to, feet, radius + STREAM_RADIUS, height)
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
            let c = a.capsule();
            consider(id, a.feet(), c.radius, c.height);
        }
        if player.0 != except && !rt.is_dead(player.0) {
            consider(player.0, player.1, PLAYER_RADIUS, PLAYER_HEIGHT);
        }
        match best {
            Some((t, id)) => (Some(id), from + (to - from) * t),
            None => (None, to),
        }
    }

    /// Sends a spell on its way (see the module docs).
    fn deliver(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        d: Delivery<'_>,
    ) {
        let item = d.item;
        let range = reach_of_spell(rt, item);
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
                    .filter(|b| b.0 != d.caster && in_reach(me.feet, yaw, b.1, range + b.2))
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
                    None => {
                        Self::first_along(ai, rt, player, collision, d.from, d.dir, range, d.caster)
                    }
                };
                if hit.is_some() {
                    self.land(ai, rt, player, &d, hit, at);
                }
            }
            delivery::TARGET_LOCATION => {
                let dir = d.dir.normalize_or(Vec3::X);
                let reach = collision
                    .and_then(|c| c.world_ray(d.from, dir, range))
                    .unwrap_or(range);
                // Effects without an area land on nobody here; a summon
                // is the caster's own.
                let at = d.from + dir * reach;
                let own = item
                    .effects
                    .iter()
                    .any(|e| e.def.archetype == sky_records::magic::archetype::SUMMON_CREATURE);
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
                let (hit, at) =
                    Self::first_along(ai, rt, player, collision, d.from, d.dir, range, d.caster);
                if hit.is_some() || (d.seconds.is_none() && item.area() > 0) {
                    self.land(ai, rt, player, &d, hit, at);
                }
            }
        }
    }

    /// A spell lands at `at`, on `direct` if anyone: its effects go on
    /// that one, and those with an area on everyone else within it.
    fn land(
        &mut self,
        ai: &Ai,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        d: &Delivery<'_>,
        direct: Option<GlobalFormId>,
        at: Vec3,
    ) {
        if let Some(t) = direct {
            self.touch(rt, d.caster, t, d.item, d.seconds, false);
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
                self.touch(rt, d.caster, id, d.item, d.seconds, true);
            }
        }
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
    ) {
        let d = Delivery {
            caster,
            item,
            from: at,
            dir: Vec3::X,
            aim: None,
            seconds: None,
        };
        self.land(ai, rt, player, &d, target, at);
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
        // Whether the target fought the caster already (no crime then).
        let hostile = self
            .fighters
            .get(&target)
            .is_some_and(|f| f.target == Some(caster));
        let a = rt.apply_magic(Cast {
            item,
            target,
            caster: Some(caster),
            seconds,
            splash,
        });
        if caster == target || !(a.hostile || (item.hostile() && a.kept_off > 0)) {
            return a;
        }
        let player = rt.player();
        let outcome = a.outcome.unwrap_or_else(|| {
            HitOutcome::Damaged(rt.actor_value(target, "health").unwrap_or(0.0))
        });
        if target == player {
            if !matches!(outcome, HitOutcome::Damaged(_)) {
                self.player.blocking = false;
                self.player.draw = None;
                self.spells.player = [None, None];
            }
        } else if matches!(outcome, HitOutcome::Damaged(_)) {
            self.provoke(rt, caster, target, splash);
        }
        if caster == player && target != player {
            self.player_crime(rt, target, hostile, outcome, true);
        }
        let blow = Blow {
            attacker: caster,
            target,
            raw: a.raw,
            damage: a.damage,
            power: false,
            blocked: false,
            kind: BlowKind::Spell,
            outcome,
            sneak: 1.0,
            source: None,
            blocked_with: None,
        };
        if self.blows.len() < MAX_BLOWS {
            self.blows.push(blow);
        }
        a
    }

    /// What a weapon's hit carries: its enchantment (for charge, when the
    /// player's) and the poison on it.
    pub(super) fn weapon_magic(
        &mut self,
        rt: &mut Runtime,
        attacker: GlobalFormId,
        target: GlobalFormId,
        weapon: Option<GlobalFormId>,
    ) {
        let player = rt.player();
        let held = self.gear.get(&attacker).and_then(|g| {
            [g.weapon.as_ref(), g.ranged.as_ref()]
                .into_iter()
                .flatten()
                .find(|w| Some(w.form) == weapon)
                .cloned()
        });
        if let Some(w) = held
            && w.info.animation_type != sky_world::actors::ANIM_STAFF
            && let Some((item, charge)) = self.spells.enchantment(rt, &w)
        {
            // TODO(unverified): the Enchanting skill lowers what a hit
            // costs; here it costs what the enchantment says.
            let cost = item.base_cost();
            if attacker != player || rt.use_charge(attacker, w.form, charge, cost) {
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

/// One sending of a spell.
struct Delivery<'a> {
    caster: GlobalFormId,
    item: &'a Arc<MagicItem>,
    from: Vec3,
    dir: Vec3,
    /// The actor it is meant for (an NPC's foe, a script's target).
    aim: Option<GlobalFormId>,
    /// A concentration spell: the seconds this sending covers.
    seconds: Option<f32>,
}

/// What a cast costs `caster` from `purse`: per cast, or per second.
fn cost_of(rt: &Runtime, caster: GlobalFormId, item: &MagicItem, purse: Purse) -> f32 {
    match purse {
        Purse::Magicka => rt.spell_cost(caster, item),
        Purse::Charge(..) => item.base_cost(),
        Purse::Free => 0.0,
    }
}

fn can_pay(rt: &Runtime, caster: GlobalFormId, purse: Purse, cost: f32) -> bool {
    match purse {
        Purse::Magicka => rt.actor_value(caster, "magicka").unwrap_or(0.0) >= cost,
        Purse::Charge(weapon, full) => rt.weapon_charge(caster, weapon, full) >= cost,
        Purse::Free => true,
    }
}

fn pay(rt: &mut Runtime, caster: GlobalFormId, purse: Purse, cost: f32) -> bool {
    match purse {
        Purse::Magicka => rt.spend_magicka(caster, cost),
        Purse::Charge(weapon, full) => rt.use_charge(caster, weapon, full, cost),
        Purse::Free => true,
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
        });
    }
}
