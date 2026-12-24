//! Spells that objects cast: the flamethrowers and magic traps
//! ([`sky_runtime::traps::ObjectCast`]). They go out as an actor's spells
//! do, so walls stop them and resistances and wards count; with nobody to
//! blame there is no crime and nobody turns hostile
//! ([`Combat::touch`]).
//!
//! A concentration spell streams from the object, the way it was first
//! cast, until the object is interrupted, casts again, or is no longer
//! loaded (disabled, deleted, its cell gone). Streams are not saved: a
//! load ends them. TODO(unverified): that the original does not keep
//! turning a stream after its target.

use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_records::magic::sound_type;
use sky_runtime::Runtime;
use sky_runtime::magic::MagicItem;
use sky_runtime::traps::ObjectCast;

use super::Combat;
use super::magic::{Delivery, spell_sound};
use sky_ai::Ai;

/// Streams at once: more are not kept.
const MAX_STREAMS: usize = 32;
/// Objects whose casts, streaming or flying now, are blamed on someone:
/// more are not kept.
const MAX_BLAMES: usize = 64;
/// Share of an actor's height its head is at, where a spell cast at it
/// aims (CK wiki, "Cast - Spell": the head node). TODO(unverified): the
/// share.
const HEAD: f32 = 0.9;

/// A concentration spell an object keeps casting.
#[derive(Debug)]
struct Stream {
    source: GlobalFormId,
    item: Arc<MagicItem>,
    from: Vec3,
    dir: Vec3,
    /// The actor it was cast at.
    aim: Option<GlobalFormId>,
    /// The instance of its loop sound.
    sound: Option<i32>,
}

/// What objects cast.
#[derive(Debug, Default)]
pub(super) struct ObjectSpells {
    streams: Vec<Stream>,
    /// Who a `RemoteCast` of an object blames, by object, while its stream
    /// or its missile lasts.
    pub(super) blames: HashMap<GlobalFormId, GlobalFormId>,
}

impl ObjectSpells {
    /// A loaded game: its sounds went with the old one.
    pub(super) fn clear(&mut self) {
        self.streams.clear();
        self.blames.clear();
    }

    fn end(&mut self, rt: &mut Runtime, source: GlobalFormId) {
        self.streams.retain(|s| {
            let ends = s.source == source;
            if ends && let Some(i) = s.sound {
                rt.stop_sound(i);
            }
            !ends
        });
    }
}

impl Combat {
    /// The streams objects cast now: the object, the spell, and where it
    /// goes from and along.
    pub fn object_streams(
        &self,
    ) -> impl Iterator<Item = (GlobalFormId, &Arc<MagicItem>, Vec3, Vec3)> + '_ {
        (self.spells.objects.streams.iter()).map(|s| (s.source, &s.item, s.from, s.dir))
    }

    /// The frame's share of what objects cast: interrupts, new casts, and
    /// the streams going on for `dt` seconds.
    pub(super) fn object_magic(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        let asked = rt.take_object_magic();
        for source in asked.interrupts {
            self.spells.objects.end(rt, source);
        }
        for c in asked.casts {
            self.object_cast(ai, scales, rt, player, collision, c);
        }
        // Storm Call places a new caster for each victim: the blame of one
        // with nothing left under way goes, or they would fill the list.
        let (list, objects) = (&self.arrows.list, &mut self.spells.objects);
        let streams = &objects.streams;
        objects.blames.retain(|id, _| {
            streams.iter().any(|s| s.source == *id)
                || list.iter().any(|a| a.shooter == *id && a.spell.is_some())
        });
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        let streams = std::mem::take(&mut self.spells.objects.streams);
        let mut kept = Vec::with_capacity(streams.len());
        for mut s in streams {
            if !rt.has_3d(s.source) {
                if let Some(i) = s.sound {
                    rt.stop_sound(i);
                }
                continue;
            }
            // Moved, it streams from where it is now. TODO(unverified).
            if let Some(at) = rt.position(s.source).map(Vec3::from)
                && at.is_finite()
            {
                s.from = at;
            }
            let delivery = Delivery {
                caster: s.source,
                item: &s.item,
                from: s.from,
                dir: s.dir,
                aim: s.aim,
                seconds: Some(dt),
            };
            self.deliver(ai, scales, rt, player, collision, delivery);
            kept.push(s);
        }
        self.spells.objects.streams = kept;
    }

    fn object_cast(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        c: ObjectCast,
    ) {
        let Some(item) = rt.magic_item(c.item) else {
            return;
        };
        let from = Vec3::from(c.from);
        let at = c
            .target
            .and_then(|t| match Self::spot_of(ai, scales, player, t) {
                Some(s) => Some(s.feet + Vec3::Z * s.height * HEAD),
                None => rt.position(t).map(Vec3::from),
            });
        let dir = at
            .and_then(|a| (a - from).try_normalize())
            .unwrap_or(Vec3::from(c.forward));
        let blames = &mut self.spells.objects.blames;
        match c.blame {
            Some(a) if blames.len() < MAX_BLAMES || blames.contains_key(&c.source) => {
                blames.insert(c.source, a);
            }
            _ => {
                blames.remove(&c.source);
            }
        }
        self.spells.objects.end(rt, c.source);
        if !item.concentration() {
            spell_sound(rt, &item, sound_type::RELEASE, c.source);
            let delivery = Delivery {
                caster: c.source,
                item: &item,
                from,
                dir,
                aim: c.target,
                seconds: None,
            };
            self.deliver(ai, scales, rt, player, collision, delivery);
        } else if self.spells.objects.streams.len() < MAX_STREAMS {
            let sound = item
                .sound(sound_type::CAST_LOOP)
                .map(|s| rt.play_sound(s, Some(c.source)));
            self.spells.objects.streams.push(Stream {
                source: c.source,
                item,
                from,
                dir,
                aim: c.target,
                sound,
            });
        }
    }
}
