//! The torch in a hand: its model and flame on the left hand, its light,
//! its sound, and the player's burning down. Equipping the player's is
//! [`crate::inventory`]'s, the hands' pose the graphs' (hand type 11).
//!
//! The player's is in the hand while the weapons are out, put away with
//! them (TODO(unverified): the root behavior also holds one in the left
//! arm with the weapons away, and when the original tells it that for the
//! player is not known) and not on furniture (UESP "Skyrim:Torch": sitting
//! or crafting puts it out). The model is played as an effect (its flame
//! and glow are effect shapes and particles) on the skeleton's `SHIELD`
//! node, which the torch's `Prn` names (`meshes/weapons/torch/torch.nif`).
//! Its light is the record's ([`crate::adapt::point_light`]'s), at the
//! model's `AttachLight` node, and its sound the record's `SNAM`, a loop.
//!
//! Others take one out on their own, looked at every `fTorchEvaluationTimer`
//! seconds (5, CK wiki "Category:Settings",
//! <https://ck.uesp.net/wiki/Category:Settings>): outdoors in the dark of
//! night, one whose race may hold a torch (`RACE` `VNAM` bit 11, xEdit's
//! "Equipment Flags") and that carries a light that can be carried takes it
//! out, with the weapons away too (the `IDLE` records `ForceEquipWeaponsNotOut`
//! and `torchForceEquip` send `torchEquip` then). One whose torch a script
//! equipped holds it at any hour. Theirs does not burn down (UESP
//! "Skyrim:Followers"). It is not in the hand of one dead, paralyzed, on
//! furniture, or fighting with that hand taken. TODO(unverified): the night
//! as the climate's full dark (what `fTorchLightLevelNight` and
//! `...Morning` count is not known); none indoors, where the original asks
//! the light level (`fTorchLightLevelInterior`), which is not measured
//! here; that no shield or weather rule holds it back.

use std::collections::{BTreeMap, HashMap};

use glam::{Mat4, Vec3};
use sky_ai::furniture::MarkerUse;
use sky_audio::VoiceId;
use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::items::{Ligh, LightData};
use sky_render::PointLight;
use sky_runtime::magic::HAND_LEFT;
use sky_world::World;
use sky_world::actors::ActorRecords;
use sky_world::{LightInstance, RefFlags, Transform};

use super::Session;
use crate::adapt::actor_key;
use crate::audio::{AudioOut, GameAudio};
use crate::player_body::{PLAYER_KEY, VIEW_MODEL_KEY};
use crate::sink::SceneSink;
use crate::travel::SpaceKey;

/// The id the player's torch is drawn under; others' follow it.
const DRAW_KEY: u64 = 0xAD << 56;
/// `fTorchEvaluationTimer` (CK wiki "Category:Settings"): the seconds
/// between looks at who takes a torch out.
const EVALUATE: f32 = 5.0;
/// `RACE` `VNAM`: the race may hold a torch (xEdit "Equipment Flags").
const RACE_HOLDS_TORCH: u32 = 1 << 11;
/// Others' torches at once, the nearest first: each draws flames.
const MAX_BEARERS: usize = 24;
/// How near the camera another's torch is heard.
const HEARD: f32 = 2000.0;
/// The skeleton node the torch hangs from.
const HAND_NODE: &str = "shield";
/// Where `torch.nif` has its `AttachLight` node, from the model's origin
/// (its `TorchFire` node's translation).
const ATTACH_LIGHT: Vec3 = Vec3::new(0.0, 28.96, 0.98);
/// Seconds the sound fades out over.
const FADE: f32 = 0.2;

/// What a torch's records say.
struct Record {
    base: GlobalFormId,
    model: String,
    data: LightData,
    fade: f32,
    sound: Option<GlobalFormId>,
}

/// A torch burning in somebody's hand. The default is none.
#[derive(Default)]
pub(super) struct Flame {
    /// Its light.
    pub(super) light: Option<PointLight>,
    voice: Option<VoiceId>,
    /// The id its model is drawn under.
    drawn: Option<u64>,
}

impl Flame {
    /// One frame of it: the model under `key` on `hand` (in first person
    /// the view model's), the light and the sound at its `AttachLight`
    /// node, at `fallback` while no body is drawn. `heard`: its sound plays.
    #[allow(clippy::too_many_arguments)]
    fn burn<A: AudioOut>(
        &mut self,
        record: &Record,
        holder: GlobalFormId,
        (key, view, heard): (u64, bool, bool),
        hand: Option<Mat4>,
        fallback: Vec3,
        scene: &mut dyn SceneSink,
        audio: Option<&mut GameAudio<A>>,
    ) {
        match hand {
            Some(m) if view => scene.set_view_model_effect(key, &record.model, m, None),
            Some(m) => scene.set_effect(key, &record.model, m, None),
            None => scene.remove_effect(key, false),
        }
        let at = hand.map_or(fallback, |m: Mat4| m.transform_point3(ATTACH_LIGHT));
        self.drawn = Some(key);
        self.light = crate::adapt::point_light_when_enabled(&LightInstance {
            reference: holder,
            base: record.base,
            data: record.data,
            fade: record.fade,
            radius_offset: None,
            fade_offset: 0.0,
            emittance: None,
            model: None,
            transform: Transform {
                position: at.into(),
                ..Transform::default()
            },
            flags: RefFlags::default(),
        });
        let Some(audio) = audio else {
            return;
        };
        if !heard {
            if let Some(v) = self.voice.take() {
                audio.out.stop(v, FADE);
            }
            return;
        }
        match self.voice.filter(|&v| audio.out.is_active(v)) {
            Some(v) => audio.out.set_position(v, at.into()),
            None => self.voice = record.sound.and_then(|s| audio.start_at(s, at)),
        }
    }

    /// No torch burns: its model, light and sound go.
    fn out<A: AudioOut>(&mut self, scene: &mut dyn SceneSink, audio: Option<&mut GameAudio<A>>) {
        if let Some(key) = self.drawn.take() {
            scene.remove_effect(key, false);
        }
        self.light = None;
        if let (Some(voice), Some(audio)) = (self.voice.take(), audio) {
            audio.out.stop(voice, FADE);
        }
    }
}

/// The torch as the player holds it now. The default is none.
#[derive(Default)]
pub(super) struct HeldTorch {
    record: Option<Record>,
    /// It, while it burns in the hand.
    pub(super) flame: Flame,
}

/// One who holds a torch.
struct Bearer {
    base: GlobalFormId,
    /// A script equipped it; else the game took it out for the night.
    equipped: bool,
    /// Which of [`MAX_BEARERS`] draw ids is its.
    slot: u64,
    /// Whether its weapons were out when its graph was last told of it.
    told: Option<bool>,
    flame: Flame,
}

/// The others who hold torches now. The default is nobody, and looks at
/// once.
#[derive(Default)]
pub(super) struct Bearers {
    held: BTreeMap<GlobalFormId, Bearer>,
    /// Seconds until the next look.
    wait: f32,
    records: HashMap<GlobalFormId, Option<Record>>,
}

impl Bearers {
    /// The lights of their torches.
    pub(super) fn lights(&self) -> impl Iterator<Item = PointLight> + '_ {
        self.held.values().filter_map(|b| b.flame.light)
    }
}

/// Whether others take torches out at `hour` under `timing`: the full dark.
fn dark(timing: &sky_world::sky::Timing, hour: f32) -> bool {
    let h = hour.rem_euclid(24.0);
    h >= timing.sunset_end || h < timing.sunrise_begin
}

fn read(world: &World<'_>, base: GlobalFormId) -> Option<Record> {
    let model = world.world_model_of(base)?;
    let (data, fade, sound) = world
        .with_record(base, |info, body| {
            let sound = sky_esp::Subrecords::new(body.data())
                .filter_map(Result::ok)
                .find(|s| &s.signature.0 == b"SNAM")
                .and_then(|s| Some(u32::from_le_bytes(*s.data.first_chunk::<4>()?)))
                .filter(|&raw| raw != 0)
                .and_then(|raw| world.load_order().resolve(info.plugin, raw).ok());
            let light = Ligh::decode(body, false).ok()?;
            Some((light.data?, light.fade.unwrap_or(1.0), sound))
        })?
        .ok()??;
    Some(Record {
        base,
        model,
        data,
        fade,
        sound,
    })
}

impl<A: AudioOut> Session<A> {
    /// The light of the torch burning in the player's hand.
    pub fn torch_in_hand(&self) -> Option<PointLight> {
        self.play.torch.flame.light
    }

    /// The light of the torch `actor`, not the player, holds.
    pub fn torch_of(&self, actor: GlobalFormId) -> Option<PointLight> {
        self.play.bearers.held.get(&actor)?.flame.light
    }

    /// One frame of the torch in the player's hand, after its body is
    /// placed; `dt` the seconds the world moved.
    pub(super) fn update_torch(&mut self, dt: f32, scene: &mut dyn SceneSink) {
        let lit =
            self.turn.drawn() && !self.turn.is_dead() && !self.furniture.busy() && !self.loading.up;
        let held = self.scripts.as_mut().and_then(|s| {
            let rt = s.host.runtime_mut()?;
            let me = rt.player();
            let held = rt.equipped_item_type(me, HAND_LEFT) == 11;
            let form = held.then(|| rt.hands_of(me)[HAND_LEFT]).flatten();
            if form.is_none() {
                rt.rest_torch();
            }
            Some((me, form?, rt.base_item(form?)))
        });
        let Some((me, form, base)) = held else {
            self.put_out_torch(scene);
            return;
        };
        if self
            .play
            .torch
            .record
            .as_ref()
            .is_none_or(|r| r.base != base)
        {
            self.put_out_torch(scene);
            self.play.torch.record = read(&self.world, base);
        }
        if !lit || self.play.torch.record.is_none() {
            self.put_out_torch(scene);
            return;
        }
        let Some(record) = self.play.torch.record.as_ref() else {
            return;
        };
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut())
            && rt.burn_torch(dt, record.data.time as f32)
        {
            // TODO(unverified): what is left of the stack stays in hand.
            rt.remove_item(me, form, 1);
        }
        let view = self.player_body.view_shown.is_some();
        let key = if view { VIEW_MODEL_KEY } else { PLAYER_KEY };
        let hand = scene
            .actor_node_world(key, HAND_NODE)
            .filter(|m| m.is_finite());
        // No body drawn yet: from where the player sees.
        let from = self.camera.position;
        self.play.torch.flame.burn(
            record,
            me,
            (DRAW_KEY, view, true),
            hand,
            from,
            scene,
            self.audio.as_mut(),
        );
    }

    /// No torch burns in the player's hand.
    pub(super) fn put_out_torch(&mut self, scene: &mut dyn SceneSink) {
        self.play.torch.flame.out(scene, self.audio.as_mut());
    }

    /// Nobody else holds a torch: for a load.
    pub(super) fn put_out_bearers(&mut self, scene: &mut dyn SceneSink) {
        for mut b in std::mem::take(&mut self.play.bearers).held.into_values() {
            b.flame.out(scene, self.audio.as_mut());
        }
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            rt.set_torches_out(&BTreeMap::new());
        }
    }

    /// One frame of the torches others hold; `dt` the seconds the world
    /// moved.
    pub(super) fn update_bearers(&mut self, dt: f32, scene: &mut dyn SceneSink) {
        if self.loading.up {
            return;
        }
        self.play.bearers.wait -= dt;
        if self.play.bearers.wait <= 0.0 {
            self.play.bearers.wait = EVALUATE;
            self.look_for_bearers(scene);
        }
        let (Some(ai), Some(rt)) = (
            self.ai.as_mut(),
            self.scripts.as_mut().and_then(|s| s.host.runtime_mut()),
        ) else {
            return;
        };
        let bearers = &mut self.play.bearers;
        let mut out = BTreeMap::new();
        let mut gone = Vec::new();
        for (&id, b) in &mut bearers.held {
            let actor = ai.driver.ai.actor(id).map(|a| (a.feet(), a.pose()));
            let still = !b.equipped || rt.equipped_item_type(id, HAND_LEFT) == 11;
            let on_furniture = actor.is_some_and(|a| a.1.is_some_and(|p| p.0 != MarkerUse::Stand));
            let (drawn, free) = ai.driver.combat.torch_hand(id);
            let (Some((feet, _)), true) = (
                actor,
                still
                    && !on_furniture
                    && free
                    && !rt.is_dead(id)
                    && !rt.is_disabled(id)
                    && !rt.magic_flags(id).paralyzed,
            ) else {
                // It is gone from the shown cells, or the hand is taken.
                if b.told.take().is_some() {
                    ai.driver.hold_torch(id, None);
                }
                b.flame.out(scene, self.audio.as_mut());
                gone.extend(actor.is_none().then_some(id));
                continue;
            };
            let Some(record) = bearers.records.get(&b.base).and_then(Option::as_ref) else {
                continue;
            };
            if !b.equipped {
                out.insert(id, b.base);
            }
            if !ai
                .driver
                .hold_torch(id, Some((drawn, b.told != Some(drawn))))
            {
                out.remove(&id);
                b.flame.out(scene, self.audio.as_mut());
                continue;
            }
            b.told = Some(drawn);
            let hand = scene
                .actor_node_world(&actor_key(id), HAND_NODE)
                .filter(|m| m.is_finite());
            let heard = feet.distance(self.camera.position) <= HEARD;
            b.flame.burn(
                record,
                id,
                (DRAW_KEY | (b.slot + 1), false, heard),
                hand,
                feet + Vec3::Z * 100.0,
                scene,
                self.audio.as_mut(),
            );
        }
        for id in gone {
            bearers.held.remove(&id);
        }
        rt.set_torches_out(&out);
    }

    /// Who holds a torch from now on: those a script equipped with one, and
    /// in the dark outdoors those who carry one, the nearest first.
    fn look_for_bearers(&mut self, scene: &mut dyn SceneSink) {
        let timing = self
            .sky
            .as_ref()
            .map_or_else(Default::default, |s| s.data().timing);
        let night = matches!(self.travel.current(), SpaceKey::Exterior(_))
            && dark(&timing, self.clock.hour);
        let eye = self.camera.position;
        let (Some(ai), Some(rt)) = (
            self.ai.as_mut(),
            self.scripts.as_mut().and_then(|s| s.host.runtime_mut()),
        ) else {
            return;
        };
        let world = &self.world;
        let me = rt.player();
        let mut races = HashMap::new();
        let mut found = Vec::new();
        for a in ai.driver.ai.actors() {
            let id = a.reference;
            if id == me || rt.is_dead(id) || rt.is_disabled(id) {
                continue;
            }
            // One the game gave a torch reads as holding one already: what
            // the records and scripts put in its hands is what counts.
            let hands = rt.hands_of(id);
            let scripted = hands[HAND_LEFT].filter(|&f| world.carried_light(rt.base_item(f)));
            let mut carried = || {
                let race = rt.actor_race(id)?;
                let may = *races
                    .entry(race)
                    .or_insert_with(|| holds_torches(world, race));
                let inventory = rt.inventory(id);
                let mut lights = inventory.items.keys().map(|&f| rt.base_item(f));
                lights.find(|&f| may && world.carried_light(f))
            };
            let found_one = match scripted {
                Some(f) => Some((rt.base_item(f), true)),
                None if night => carried().map(|f| (f, false)),
                None => None,
            };
            if let Some((base, equipped)) = found_one {
                found.push((a.feet().distance_squared(eye), id, base, equipped));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        found.truncate(MAX_BEARERS);
        let bearers = &mut self.play.bearers;
        let dropped: Vec<_> = (bearers.held.keys().copied())
            .filter(|id| !found.iter().any(|f| f.1 == *id))
            .collect();
        for id in dropped {
            if let Some(mut b) = bearers.held.remove(&id) {
                if b.told.is_some() {
                    ai.driver.hold_torch(id, None);
                }
                b.flame.out(scene, self.audio.as_mut());
            }
        }
        for (_, id, base, equipped) in found {
            bearers
                .records
                .entry(base)
                .or_insert_with(|| read(world, base));
            if let Some(b) = bearers.held.get_mut(&id) {
                (b.base, b.equipped) = (base, equipped);
                continue;
            }
            let free =
                (0..MAX_BEARERS as u64).find(|s| bearers.held.values().all(|b| b.slot != *s));
            if let Some(slot) = free {
                bearers.held.insert(
                    id,
                    Bearer {
                        base,
                        equipped,
                        slot,
                        told: None,
                        flame: Flame::default(),
                    },
                );
            }
        }
    }
}

/// Whether `race` may hold a torch.
fn holds_torches(world: &World<'_>, race: GlobalFormId) -> bool {
    let flags = world.with_record(race, |_, body| {
        sky_esp::Subrecords::new(body.data())
            .filter_map(Result::ok)
            .find(|s| &s.signature.0 == b"VNAM")
            .and_then(|s| Some(u32::from_le_bytes(*s.data.first_chunk::<4>()?)))
    });
    flags
        .and_then(Result::ok)
        .flatten()
        .is_some_and(|f| f & RACE_HOLDS_TORCH != 0)
}
