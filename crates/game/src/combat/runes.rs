//! Runes: a spell that lays a circle on the ground or a wall, which goes
//! off when an enemy comes near it or a spell flies into it.
//!
//! A rune spell is one whose `PROJ` is a lobber with an alternate
//! (proximity) trigger: in the masters these are the nine rune
//! projectiles, each with a proximity of 150 units, and no other. It
//! goes off as that `PROJ`'s explosion, and the spell's effects go on
//! those the explosion reaches.
//!
//! UESP "Skyrim:Rune (effect)"
//! (<https://en.uesp.net/wiki/Skyrim:Rune_(effect)>, rev 3157529): it is
//! cast on a nearby surface; only one rune of any type is active at a
//! time, a new one negates it; its caster, followers and summons do not
//! set it off; any projectile spell does. The range is the spell's
//! `SPIT` range in feet (UESP "Skyrim:Fire Rune").
//!
//! Enemies are those that fight the caster or that the caster fights,
//! and for the player also those that attack it on sight
//! (TODO(unverified): the original's test of an enemy).
//!
//! TODO(unverified): that one NPC's rune, like the player's, is replaced
//! by its next; that a rune is left behind by a load door (as here, where
//! the space left is dropped whole).
//!
//! An NPC that knows one casts it at its foe's feet
//! ([`super::magic::SpellBook`]).
//!
//! Not done: the runes placed in dungeons (`PGRE` references), the Rune
//! Master perk's range and the Light Foot perk.

use std::sync::Arc;

use glam::{Quat, Vec3};
use sky_ai::Ai;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_runtime::Runtime;
use sky_runtime::magic::{FEET, MagicItem};
use sky_save::RuneState;

use super::blast::SetOff;
use super::{Combat, hull};

/// Runes lying at once: the oldest goes when one more comes.
const MAX_RUNES: usize = sky_save::MAX_RUNES;
/// How near a spell passes a rune to set it off, when its `PROJ` names no
/// collision radius (the rune projectiles' is 50).
const SHOT_RADIUS: f32 = 50.0;

/// A rune that lies, for the host to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Lying {
    /// Never given again.
    pub key: u64,
    pub at: Vec3,
    /// Turns the model's up to the surface's normal.
    pub turn: Quat,
    pub model: Option<String>,
    /// The normal of the surface it lies on.
    pub normal: Vec3,
    /// The `TXST` of its circle.
    pub circle: Option<GlobalFormId>,
}

/// What its records give, read at the first step (a loaded rune names only
/// its spell).
#[derive(Debug, Clone)]
struct Def {
    item: Arc<MagicItem>,
    explosion: GlobalFormId,
    model: Option<String>,
    circle: Option<GlobalFormId>,
    proximity: f32,
    radius: f32,
}

#[derive(Debug)]
struct One {
    state: RuneState,
    def: Option<Def>,
    key: u64,
}

#[derive(Debug, Default)]
pub(super) struct Runes {
    list: Vec<One>,
    made: u64,
    /// A loaded save's, until the player is in the space they lie in.
    loaded: Vec<RuneState>,
}

impl Runes {
    pub(super) fn clear(&mut self) {
        self.list.clear();
        self.loaded.clear();
    }

    /// Lays a rune, its caster's earlier one going.
    fn add(&mut self, state: RuneState) {
        self.list.retain(|r| r.state.caster != state.caster);
        if self.list.len() >= MAX_RUNES {
            self.list.remove(0);
        }
        self.made += 1;
        self.list.push(One {
            state,
            def: None,
            key: self.made,
        });
    }
}

/// The definition of the rune `item` lays, if it lays one.
fn def_of(rt: &Runtime, item: &Arc<MagicItem>) -> Option<Def> {
    let proj = rt.spell_projectile(item.projectile()?)?;
    if !proj.lays_rune() {
        return None;
    }
    let radius = match proj.collision_radius {
        r if r.is_finite() && r > 0.0 => r,
        _ => SHOT_RADIUS,
    };
    Some(Def {
        item: Arc::clone(item),
        explosion: proj.explosion?,
        model: proj.model.clone(),
        circle: proj.decal,
        proximity: proj.proximity,
        radius,
    })
}

/// Whether `item` lays a rune.
pub(super) fn is_rune(rt: &Runtime, item: &Arc<MagicItem>) -> bool {
    item.delivery == sky_records::magic::delivery::TARGET_LOCATION && def_of(rt, item).is_some()
}

/// The surface a rune cast from `from` along `dir` is laid on: where, and
/// its normal (towards the caster). None when the spell's range reaches
/// none.
pub(super) fn surface(
    collision: Option<&CollisionWorld>,
    item: &MagicItem,
    from: Vec3,
    dir: Vec3,
) -> Option<(Vec3, Vec3)> {
    let dir = dir.try_normalize()?;
    // A range that is no number reaches nothing.
    if !(item.range > 0.0 && from.is_finite()) {
        return None;
    }
    let range = (item.range * FEET).min(super::magic::MAX_SPELL_RANGE);
    let hit = collision?.fixed_hit(from, dir, range)?;
    let normal = hit.normal.try_normalize()?;
    let normal = if normal.dot(dir) > 0.0 {
        -normal
    } else {
        normal
    };
    Some((from + dir * hit.distance, normal))
}

/// The distance from `p` to the segment from `a` to `b`.
fn off_segment(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let along = b - a;
    let t = match along.length_squared() {
        l if l > 0.0 => ((p - a).dot(along) / l).clamp(0.0, 1.0),
        _ => 0.0,
    };
    p.distance(a + along * t)
}

impl Combat {
    /// Lays the rune of `item` at `at` on the surface `normal` is of.
    pub(super) fn lay_rune(
        &mut self,
        caster: GlobalFormId,
        item: &MagicItem,
        (at, normal): (Vec3, Vec3),
    ) {
        self.runes.add(RuneState {
            caster,
            spell: item.id,
            dual: item.dual_cast,
            at: at.to_array(),
            normal: normal.to_array(),
        });
    }

    /// The runes lying now.
    pub fn runes(&self) -> impl Iterator<Item = Lying> + '_ {
        self.runes.list.iter().filter_map(|r| {
            let normal = Vec3::from(r.state.normal).try_normalize()?;
            Some(Lying {
                key: r.key,
                at: Vec3::from(r.state.at),
                turn: Quat::from_rotation_arc(Vec3::Z, normal),
                model: r.def.as_ref()?.model.clone(),
                normal,
                circle: r.def.as_ref()?.circle,
            })
        })
    }

    /// What a save keeps of the runes.
    pub fn rune_states(&self) -> Vec<RuneState> {
        self.runes.list.iter().map(|r| r.state).collect()
    }

    /// Keeps a loaded save's runes until the player arrives where it was
    /// saved ([`Combat::arrived`]). Call after [`Combat::loaded`].
    pub fn restore_runes(&mut self, mut states: Vec<RuneState>) {
        states.truncate(MAX_RUNES);
        self.runes.loaded = states;
    }

    /// The player arrived, in another space if `switched`, on a load's
    /// trip if `load`: the arrows, runes and the rest of the space left go
    /// ([`Combat::drop_arrows`]), and the loaded save's runes are laid.
    pub fn arrived(&mut self, switched: bool, load: bool) {
        let loaded = std::mem::take(&mut self.runes.loaded);
        if switched {
            self.drop_arrows();
        }
        for s in loaded.into_iter().filter(|_| load) {
            self.runes.add(s);
        }
    }

    /// Whether `id` is one that sets off `caster`'s rune by coming near.
    fn sets_off(&self, rt: &mut Runtime, id: GlobalFormId, caster: GlobalFormId) -> bool {
        let player = rt.player();
        if id == caster
            || rt.is_dead(id)
            || rt.is_ghost(id)
            || rt.magic_flags(id).ethereal
            || self.summoner(id) == Some(caster)
            || (caster == player && rt.is_player_teammate(id))
        {
            return false;
        }
        let fights = |a: GlobalFormId, b: GlobalFormId| {
            self.fighters.get(&a).is_some_and(|f| f.target == Some(b))
        };
        fights(id, caster)
            || fights(caster, id)
            || (caster == player && rt.attacks_player_on_sight(id))
    }

    /// Sets off the runes in `gone` (keys), each as its explosion.
    fn fire_runes(&mut self, gone: &[u64]) {
        let mut blasts = Vec::new();
        self.runes.list.retain(|r| {
            let Some(def) = r.def.as_ref().filter(|_| gone.contains(&r.key)) else {
                return true;
            };
            let at = Vec3::from(r.state.at) + Vec3::from(r.state.normal);
            blasts.push(SetOff {
                expl: def.explosion,
                at,
                blame: Some(r.state.caster),
                spare: Some(r.state.caster),
                flown: true,
                draw: true,
                carries: Some(Arc::clone(&def.item)),
            });
            false
        });
        for b in blasts {
            self.spells.blasts.add(b);
        }
    }

    /// A spell went from `from` to `to`: the runes it passed go off.
    pub(super) fn shoot_runes(&mut self, from: Vec3, to: Vec3) {
        let gone: Vec<u64> = (self.runes.list.iter())
            .filter(|r| {
                let at = Vec3::from(r.state.at);
                r.def
                    .as_ref()
                    .is_some_and(|d| off_segment(at, from, to) <= d.radius)
            })
            .map(|r| r.key)
            .collect();
        if !gone.is_empty() {
            self.fire_runes(&gone);
        }
    }

    /// The runes this frame: those an enemy is near go off.
    pub(super) fn rune_step(&mut self, ai: &Ai, rt: &mut Runtime, player: (GlobalFormId, Vec3)) {
        if self.runes.list.is_empty() {
            return;
        }
        // A spell that is gone takes its rune with it.
        self.runes.list.retain_mut(|r| {
            if r.def.is_none() {
                let item = rt.magic_item(r.state.spell).map(|item| match r.state.dual {
                    true => rt.dual_cast_item(r.state.caster, &item).unwrap_or(item),
                    false => item,
                });
                r.def = item.and_then(|i| def_of(rt, &i));
            }
            r.def.is_some()
        });
        let bodies = Self::bodies(ai, rt, player);
        let mut gone = Vec::new();
        for r in &self.runes.list {
            let Some(def) = &r.def else {
                continue;
            };
            let at = Vec3::from(r.state.at);
            let near = bodies.iter().any(|&(id, feet, ..)| {
                hull::within(ai, id, feet, at, def.proximity)
                    && self.sets_off(rt, id, r.state.caster)
            });
            if near {
                gone.push(r.key);
            }
        }
        if !gone.is_empty() {
            self.fire_runes(&gone);
        }
    }
}
