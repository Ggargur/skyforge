//! The torch in the player's hand: its model and flame on the left hand,
//! its light, its sound and its burning down. Equipping it is
//! [`crate::inventory`]'s, the hands' pose the player graph's (hand type
//! 11).
//!
//! The torch is in the hand while the weapons are out, put away with them
//! (TODO(unverified): the root behavior also holds one in the left arm
//! with the weapons away, `torchEquip` under `bIsInMT`, and when the
//! original tells it that is not known) and not on furniture (UESP
//! "Skyrim:Torch": sitting or crafting puts it out). The model is played as
//! an effect (its flame and glow are effect shapes and particles) on the
//! skeleton's `SHIELD` node, which the torch's `Prn` names
//! (`meshes/weapons/torch/torch.nif`). Its light is the record's
//! ([`crate::adapt::point_light`]'s), at the model's `AttachLight` node,
//! and its sound the record's `SNAM`, a loop.

use glam::{Mat4, Vec3};
use sky_audio::VoiceId;
use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::items::{Ligh, LightData};
use sky_render::PointLight;
use sky_runtime::magic::HAND_LEFT;
use sky_world::World;
use sky_world::{LightInstance, RefFlags, Transform};

use super::Session;
use crate::audio::AudioOut;
use crate::player_body::{PLAYER_KEY, VIEW_MODEL_KEY};
use crate::sink::SceneSink;

/// The id the torch's model is drawn under.
const DRAW_KEY: u64 = 0xAD << 56;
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

/// The torch as it is held now. The default is none.
#[derive(Default)]
pub(super) struct HeldTorch {
    record: Option<Record>,
    /// Its light, while it burns in the hand.
    pub(super) light: Option<PointLight>,
    voice: Option<VoiceId>,
    drawn: bool,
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
        self.play.torch.light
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
        match hand {
            Some(m) if view => scene.set_view_model_effect(DRAW_KEY, &record.model, m, None),
            Some(m) => scene.set_effect(DRAW_KEY, &record.model, m, None),
            None => scene.remove_effect(DRAW_KEY, false),
        }
        // No body drawn yet: from where the player sees.
        let at = hand.map_or(self.camera.position, |m: Mat4| {
            m.transform_point3(ATTACH_LIGHT)
        });
        self.play.torch.drawn = true;
        self.play.torch.light = crate::adapt::point_light_when_enabled(&LightInstance {
            reference: me,
            base,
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
        let sound = record.sound;
        if let Some(audio) = self.audio.as_mut() {
            let playing = self.play.torch.voice.filter(|&v| audio.out.is_active(v));
            match playing {
                Some(v) => audio.out.set_position(v, at.into()),
                None => self.play.torch.voice = sound.and_then(|s| audio.start_at(s, at)),
            }
        }
    }

    /// No torch burns in the hand: its model, light and sound go.
    pub(super) fn put_out_torch(&mut self, scene: &mut dyn SceneSink) {
        let torch = &mut self.play.torch;
        if std::mem::take(&mut torch.drawn) {
            scene.remove_effect(DRAW_KEY, false);
        }
        torch.light = None;
        if let (Some(voice), Some(audio)) = (torch.voice.take(), self.audio.as_mut()) {
            audio.out.stop(voice, FADE);
        }
    }
}
