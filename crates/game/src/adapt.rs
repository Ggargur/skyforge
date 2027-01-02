//! Pure adapters from the world model ([`sky_world`]) to renderer inputs
//! ([`sky_render`]).
//!
//! # Conventions
//!
//! * Skyrim units are kept as-is (1 unit is about 1.43 cm); the up axis is
//!   +Z and space is right-handed. No axis swap or rescale happens anywhere.
//! * A model matrix is `T * R * S` (uniform scale), `R` from
//!   [`Transform::rotation_matrix`] (clockwise-positive Euler angles).
//! * The camera ([`sky_render::FlyCamera`]) has yaw 0 looking along +X and
//!   increasing counter-clockwise; a compass heading `h` (clockwise from +Y,
//!   as stored in REFR/XCLL) is yaw `pi/2 - h`.
//! * Colours are the authored gamma-space bytes divided by 255.
//!
//! # Visibility
//!
//! [`instances`] and [`point_lights`] hide references flagged initially
//! disabled, as in the original with no scripts running (`--no-scripts`).
//! References with an `XESP` enable parent follow the parent's state, which
//! scripts and quests change; that needs the runtime, so with scripts on the
//! viewer takes [`cell_refs`] to [`crate::scripts::ScriptHost`], which shows
//! each reference as the runtime says.

use crate::pick::PickRole;
use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use std::sync::Arc;

use sky_render::face_tint;
use sky_render::{
    ActorAnimation, ActorPart, ActorRecipe, AlternateTextures, Flicker, Fog, Instance, Lighting,
    PartMorph, PointLight, ShapeTextureSet,
};
use sky_world::actors::TXST_NIF_SLOT;
use sky_world::alternate::TXST_NO_SPECULAR;
use sky_world::{
    ActorInstance, Appearance, CellLighting, CellScene, DoorLink, LightInstance, RefFlags,
    ShapeTextures, Transform,
};

/// Eye height of the player above a spawn marker, in units.
pub const EYE_HEIGHT: f32 = sky_runtime::PLAYER_EYE_HEIGHT;

/// `COCMarkerHeading` and `XMarkerHeading` base objects in `Skyrim.esm`.
const SPAWN_MARKER_BASES: [u32; 2] = [0x0000_0032, 0x0000_0034];

/// Model matrix `T * R * S` for a placed reference.
pub fn model_matrix(t: &Transform) -> Mat4 {
    let r = t.rotation_matrix();
    // `rotation_matrix` is row-major; glam is column-major.
    let cols = |c: usize| Vec3::new(r[0][c], r[1][c], r[2][c]) * t.scale;
    Mat4::from_cols(
        cols(0).extend(0.0),
        cols(1).extend(0.0),
        cols(2).extend(0.0),
        Vec3::from(t.position).extend(1.0),
    )
}

/// The stored Euler angles (see [`model_matrix`]; clockwise-positive,
/// `R = Rx(-x) * Ry(-y) * Rz(-z)`) of an orientation: the inverse of the
/// rotation part of [`model_matrix`].
pub fn angle_of(q: glam::Quat) -> [f32; 3] {
    let (a, b, c) = q.to_euler(glam::EulerRot::XYZ);
    [-a, -b, -c]
}

/// Whether a reference is drawn: only the initially-disabled flag is
/// honoured (see the module docs).
pub fn is_visible(flags: &RefFlags) -> bool {
    !flags.initially_disabled
}

/// Draw instances for every visible reference of the cell. Editor markers
/// are dropped the way the game does it: the base record's "Is Marker"
/// flag, for every base type (`markerx.nif`, `counterleanmarker.nif`...).
/// The NIF `BSXFlags` editor bit is not used (it is set on visible traps
/// and effects too).
pub fn instances(scene: &CellScene) -> Vec<Instance> {
    instances_with(scene, &|_| None)
}

/// [`instances`], each with the model `attach` gives for it played at it
/// as an effect (an enchanted weapon's art on the ground; see
/// [`sky_render::AlternateTextures::attach`]).
pub fn instances_with(
    scene: &CellScene,
    attach: &dyn Fn(&sky_world::Instance) -> Option<Arc<str>>,
) -> Vec<Instance> {
    scene
        .instances
        .iter()
        .filter(|i| is_visible(&i.flags) && !i.is_marker() && !i.is_primitive())
        .map(|i| Instance {
            actor: None,
            model: i.model.to_string(),
            transform: model_matrix(&i.transform),
            emittance: i.emittance.map(|e| e.0),
            alternate: alternate_with(i.alternate.as_deref(), attach(i)),
            water: i.water_type.map(|w| w.0),
            still: is_static(i),
        })
        .chain(
            scene
                .actors
                .iter()
                .filter(|a| is_visible(&a.flags))
                .map(actor_instance),
        )
        .collect()
}

/// Whether an instance is a `STAT`'s, which physics does not move.
fn is_static(i: &sky_world::Instance) -> bool {
    &i.base_type.0 == b"STAT"
}

/// The alternate textures of an instance: those of its base (if any)
/// and the model attached to it (if any); none when it has neither.
pub fn alternate_with(
    list: Option<&[ShapeTextures]>,
    attach: Option<Arc<str>>,
) -> Option<Arc<AlternateTextures>> {
    match (list, attach) {
        (None, None) => None,
        (list, attach) => {
            let mut a = list.map_or_else(AlternateTextures::default, |l| {
                (*alternate_textures(l)).clone()
            });
            a.attach = attach;
            Some(Arc::new(a))
        }
    }
}

/// The renderer's alternate textures for a base's resolved ones
/// ([`sky_world::Instance::alternate`]): each `TXST` entry put in its NIF
/// texture slot ([`sky_world::actors::TXST_NIF_SLOT`]), "No Specular Map"
/// kept. The `TXST`'s other flags are not applied: vanilla sets "Has Model
/// Space Normal Map" on `LandscapeWRDirt`, whose normal map is in tangent
/// space, and "Facegen Textures" on armor and rock sets alike.
pub fn alternate_textures(list: &[ShapeTextures]) -> Arc<AlternateTextures> {
    let sets = list
        .iter()
        .filter_map(|t| {
            let set = t.set.as_ref()?;
            let mut textures: [Option<String>; 8] = Default::default();
            for (path, slot) in set.textures.iter().zip(TXST_NIF_SLOT) {
                textures[usize::from(slot)] = path.clone();
            }
            Some(ShapeTextureSet {
                shape: t.shape.clone(),
                index: t.index,
                textures,
                no_specular: set.flags & TXST_NO_SPECULAR != 0,
            })
        })
        .collect();
    Arc::new(AlternateTextures {
        sets,
        ..Default::default()
    })
}

/// The key an actor is drawn under (its `Instance::model`).
pub fn actor_key(reference: GlobalFormId) -> String {
    format!("actors/{:016x}", reference.0)
}

/// Whether `draw` is the actor `reference` (drawn under its
/// [`actor_key`]).
pub fn is_actor_draw(reference: GlobalFormId, draw: &Draw) -> bool {
    draw.actor.is_some() || draw.model == actor_key(reference)
}

/// Model files behind a draw, for prefetching: an actor's parts as the
/// scene loads them (its `model` is only a key; a morphed head part loads
/// under its morph key), else the model itself.
pub fn model_files(model: &str, actor: Option<&ActorRecipe>) -> Vec<String> {
    match actor {
        Some(r) => r.parts.iter().map(ActorPart::load_key).collect(),
        None => vec![model.to_owned()],
    }
}

/// The renderer's recipe for an appearance.
pub fn actor_recipe(a: &Appearance) -> ActorRecipe {
    // A shield makes way for a weapon that takes both hands: the melee
    // one (slot 0) if it is one, and a bow or crossbow (slot 1).
    let shield = a.armor.iter().any(sky_world::actors::WornArmor::is_shield);
    let both = a.weapon.as_ref().is_some_and(|w| w.info.two_handed());
    let stowed = u8::from(both) | u8::from(a.ranged.is_some()) << 1;
    let mut recipe = ActorRecipe {
        skeleton: a.skeleton.clone(),
        parts: a
            .parts
            .iter()
            .map(|p| ActorPart {
                model: p.model.clone(),
                hidden_slots: p.hidden_slots,
                weighted: p.weighted,
                head: p.kind == sky_world::actors::PartKind::Head,
                textures: p.textures.clone(),
                shape_textures: p.shape_textures.clone(),
                morphs: p
                    .morphs
                    .iter()
                    .map(|m| PartMorph {
                        tri: m.tri.clone(),
                        weights: m.weights.clone(),
                    })
                    .collect(),
                variant: None,
                attach: None,
                ammo: None,
                // The shield's parts are the worn ones no other item's
                // shield slot hides.
                stowed_for: if shield
                    && p.kind == sky_world::actors::PartKind::Worn
                    && p.hidden_slots & sky_world::actors::SHIELD_SLOT == 0
                {
                    stowed
                } else {
                    0
                },
            })
            .chain(weapon_parts(a))
            .collect(),
        face_tris: a.face_tris.clone(),
        skin_tone: a.skin_tone,
        hair_color: a.hair_color,
        weight: a.weight,
        animation: a.behavior.clone().map(|project| ActorAnimation { project }),
        dead: false,
        decapitated: false,
        beheaded: beheaded_parts(a),
        view_model: false,
        placed_pose: None,
    };
    // A head without a FaceGen export has its tint map painted.
    if let Some((at, paint)) = &a.face_paint
        && let Some(face) = recipe.parts.get_mut(*at)
    {
        let layers: Vec<_> = (paint.iter())
            .map(|p| face_tint::Layer {
                mask: p.mask.clone(),
                rgb: p.rgb,
                value: p.value,
            })
            .collect();
        face.textures.retain(|(slot, _)| *slot != FACE_TINT_SLOT);
        face.textures
            .push((FACE_TINT_SLOT, face_tint::path(&layers)));
    }
    recipe
}

/// The texture slot of a face shader's tint map.
const FACE_TINT_SLOT: u8 = 6;

/// A corpse's placed ragdoll pose (`XRGD`) as the physics takes it: each
/// entry's offset and its Euler angles turned into a rotation with the
/// references' convention (`Rx(-x)·Ry(-y)·Rz(-z)`, see
/// [`sky_world::rotation_matrix`]). Of 18-body human corpses
/// that convention lays the bodies flattest (17 units from the lowest
/// to the highest, against 29 or more for the other orders and signs),
/// around the reference (the root body 8 units above the floor). `None`
/// without one.
pub fn placed_pose(
    bones: &[sky_records::world::RagdollBone],
) -> Option<Arc<[(glam::Vec3, glam::Quat)]>> {
    if bones.is_empty() {
        return None;
    }
    Some(
        bones
            .iter()
            .map(|b| {
                let m = sky_world::rotation_matrix(b.rotation);
                let rot = glam::Mat3::from_cols_array_2d(&m).transpose();
                (
                    glam::Vec3::from_array(b.position),
                    glam::Quat::from_mat3(&rot).normalize(),
                )
            })
            .collect(),
    )
}

/// The blood caps a beheading adds ([`sky_world::actors::decapitation`]):
/// the neck's on the body, the severed head's with the head.
fn beheaded_parts(a: &Appearance) -> Vec<ActorPart> {
    let Some(d) = &a.decapitation else {
        return Vec::new();
    };
    let cap = |(model, weighted): &(String, bool), head: bool| ActorPart {
        model: model.clone(),
        weighted: *weighted,
        head,
        ..ActorPart::default()
    };
    d.neck
        .iter()
        .map(|n| cap(n, false))
        .chain(d.head.iter().map(|h| cap(h, true)))
        .collect()
}

/// A weapon on the right hand's side of an actor: none without a model.
pub(crate) fn weapon_part(w: &sky_world::actors::EquippedWeapon) -> Option<ActorPart> {
    Some(ActorPart {
        model: w.info.model.clone()?,
        attach: Some(sky_render::WeaponAttach::for_animation_type(
            w.info.animation_type,
        )?),
        ..ActorPart::default()
    })
}

/// The melee weapon and the bow, each as a part hung from its sheath
/// node, the left hand's weapon, shown only drawn (see
/// [`sky_render::WeaponAttach`]), and the bow's ammunition; none for one
/// without a model.
fn weapon_parts(a: &Appearance) -> impl Iterator<Item = ActorPart> + '_ {
    let melee = a.weapon.as_ref();
    let ranged = a.ranged.as_ref().map(|(bow, _)| bow);
    let right = [melee, ranged]
        .into_iter()
        .flatten()
        .filter_map(weapon_part);
    let left = a.left.as_ref().and_then(|w| {
        Some(ActorPart {
            model: w.info.model.clone()?,
            attach: Some(sky_render::WeaponAttach::left_hand(w.info.animation_type)?),
            ..ActorPart::default()
        })
    });
    let ammo = a
        .ranged
        .as_ref()
        .and_then(|(bow, ammo)| ammo_part(ammo, Some(bow)));
    right.chain(left).chain(ammo)
}

/// The ammunition that is on: its quiver on the back, and the arrow the
/// graph puts on `bow` if it shoots arrows ([`sky_render::Ammunition`]).
pub(crate) fn ammo_part(
    a: &sky_world::actors::EquippedAmmo,
    bow: Option<&sky_world::actors::EquippedWeapon>,
) -> Option<ActorPart> {
    let nocks = !a.info.bolt && bow.is_some_and(|b| b.info.shoots(&a.info));
    Some(ActorPart {
        model: a.info.model.clone()?,
        ammo: Some(if nocks {
            sky_render::Ammunition::Arrows
        } else {
            sky_render::Ammunition::QuiverOnly
        }),
        ..ActorPart::default()
    })
}

/// Placement of an actor: the reference's, scaled by the actor's height.
pub fn actor_transform(a: &ActorInstance) -> Transform {
    Transform {
        scale: a.transform.scale * a.appearance.height,
        ..a.transform
    }
}

/// Draw instance of an actor (lying dead when it starts dead; the script
/// host follows the runtime's state from then on).
pub fn actor_instance(a: &ActorInstance) -> Instance {
    Instance {
        alternate: None,
        water: None,
        model: actor_key(a.reference),
        transform: model_matrix(&actor_transform(a)),
        actor: Some(Arc::new(ActorRecipe {
            dead: a.flags.starts_dead,
            placed_pose: placed_pose(&a.ragdoll).filter(|_| a.flags.starts_dead),
            ..actor_recipe(&a.appearance)
        })),
        emittance: None,
        still: false,
    }
}

/// Unpacks `0xAABBGGRR` (bytes R, G, B, A as stored) into 0..1 RGB.
pub fn color(raw: u32) -> Vec3 {
    let [r, g, b, _] = raw.to_le_bytes();
    Vec3::new(f32::from(r), f32::from(g), f32::from(b)) / 255.0
}

/// Unit direction the directional light travels, from `XCLL` rotation in
/// degrees.
///
/// TODO(unverified): this convention is a guess from the field layout, not
/// checked against the game. `real_data_sun_pitch_is_mostly_downward` in
/// `tests/it/cells.rs` only sanity-checks the pitch range of vanilla data.
///
/// Convention used: `xy` is a compass heading (clockwise from +Y) the light comes
/// from the opposite side of, `z` the downward pitch.
pub fn sun_direction(rot_xy_deg: i32, rot_z_deg: i32) -> Vec3 {
    let h = (rot_xy_deg as f32).to_radians();
    let p = (rot_z_deg as f32).to_radians();
    Vec3::new(h.sin() * p.cos(), h.cos() * p.cos(), -p.sin()).normalize_or(Vec3::NEG_Z)
}

/// Ambient, directional light and fog of a cell (see [`Fog`]), as the cell
/// and its lighting template give them (`CellLighting::inherit`). The
/// directional ambient is used where there is one, as for a weather; its
/// colours are read as `DALC`'s are (see `ambient_light` in `shader.wgsl`,
/// TODO(unverified) for X and Y).
/// Without `XCLL` the renderer default stays.
pub fn cell_lighting(l: Option<&CellLighting>) -> Lighting {
    let Some(l) = l else {
        return Lighting::default();
    };
    // 40/64-byte XCLL has one fog colour and no fog max (0 reads as 1).
    let (far_color, max) = match &l.extra {
        Some(e) => (color(e.fog_far_color), e.fog_max),
        None => (color(l.fog_near_color), 0.0),
    };
    let fog = (l.fog_far > l.fog_near).then(|| Fog {
        near: l.fog_near,
        far: l.fog_far,
        near_color: color(l.fog_near_color),
        far_color,
        power: l.fog_power,
        max,
    });
    Lighting {
        sun_direction: sun_direction(l.directional_rot_xy, l.directional_rot_z),
        sun_color: color(l.directional),
        ambient: color(l.ambient),
        // What lights an interior: the CK wiki's "Lighting Template" says
        // the flat ambient colour only fills these six.
        ambient_cube: l.ambient_cube.map(|c| c.map(color)),
        points: Vec::new(),
        fog,
        // Set by the scene's owner ([`crate::setup`]).
        image_space: None,
    }
}

/// LIGH `DATA` flag: the light starts switched off (no scripts: stays off).
pub const LIGHT_OFF_BY_DEFAULT: u32 = 0x0020;
/// LIGH `DATA` flag: a negative light, which removes light.
pub const LIGHT_NEGATIVE: u32 = 0x0004;

/// LIGH `DATA` flags of a light that flickers ("Flicker", "Flicker Slow":
/// xEdit's definitions; no source says what slows the second).
const LIGHT_FLICKERS: u32 = 0x0008 | 0x0040;
/// LIGH `DATA` flags of a light that pulses ("Pulse", "Pulse Slow").
const LIGHT_PULSES: u32 = 0x0080 | 0x0100;

/// How the light changes over time, `fade` being its full strength. The
/// period is stored as 1 / seconds (UESP, the LIGH format, "1/Period") and
/// the intensity amplitude is taken in the fade's units.
fn flicker(l: &LightInstance, fade: f32) -> Option<Flicker> {
    if l.data.flags & (LIGHT_FLICKERS | LIGHT_PULSES) == 0 {
        return None;
    }
    let period = 1.0 / l.data.flicker_period;
    let amplitude = l.data.flicker_intensity;
    let dims = amplitude > 0.0 && period.is_finite() && period > 0.0;
    dims.then(|| Flicker {
        period,
        depth: (amplitude / fade).min(1.0),
        pulse: l.data.flags & LIGHT_PULSES != 0,
        seed: l.reference.0,
    })
}

/// The source and strength of a light whose reference names one (`XEMI`).
/// CK wiki "Reference", Emittance: the colour of a region's daylight
/// changes it, to dim a source or turn it off at times of the day.
/// TODO(unverified): that the colour takes the place of the light's own
/// rather than tinting it.
fn emittance(l: &LightInstance, fade: f32) -> Option<(u64, f32)> {
    let negative = l.data.flags & LIGHT_NEGATIVE != 0;
    let strength = if negative { -fade } else { fade };
    l.emittance.map(|e| (e.0, strength))
}

/// A point light for one placed `LIGH` reference; `None` when hidden,
/// off by default, or useless (zero radius or intensity).
///
/// * radius and fade are the base's with the reference's offsets
///   ([`LightInstance::effective_radius`], [`LightInstance::effective_fade`]);
/// * colour = authored RGB * that fade, negated for negative
///   lights (they subtract, the shader clamps the total at zero);
/// * attenuation is `saturate(1 - d / radius) ^ falloff` with the LIGH
///   falloff exponent (1 = linear). This is the best public description
///   (Creation Kit wiki) and is not verified against the game;
/// * spotlights are treated as point lights;
/// * a flickering or pulsing light carries how it dims
///   ([`PointLight::flicker`]). TODO(unverified): its movement amplitude,
///   which the game scales by the ini setting `fFlickerMovement` (CK wiki
///   "Light") of no public value, is not applied.
pub fn point_light(l: &LightInstance) -> Option<PointLight> {
    if !is_visible(&l.flags) {
        return None;
    }
    point_light_when_enabled(l)
}

/// [`point_light`] without the visibility rule: the light as it shines
/// whenever its reference is enabled (the script host decides that).
pub fn point_light_when_enabled(l: &LightInstance) -> Option<PointLight> {
    let radius = l.effective_radius();
    let intensity = l.effective_fade();
    let mut color = color(l.data.color) * intensity;
    if l.data.flags & LIGHT_NEGATIVE != 0 {
        color = -color;
    }
    let off = l.data.flags & LIGHT_OFF_BY_DEFAULT != 0;
    let lit = color != Vec3::ZERO || (l.emittance.is_some() && intensity > 0.0);
    (!off && radius > 0.0 && lit).then(|| PointLight {
        position: Vec3::from(l.transform.position),
        color,
        radius,
        falloff: if l.data.falloff_exponent > 0.0 {
            l.data.falloff_exponent
        } else {
            1.0
        },
        flicker: flicker(l, intensity),
        emittance: emittance(l, intensity),
    })
}

/// Every visible point light of the cell. The renderer evaluates 16 per
/// frame: the viewer runs them through a [`sky_render::LightSelector`]
/// (nearest to the camera, with hysteresis) each frame.
pub fn point_lights(scene: &CellScene) -> Vec<PointLight> {
    scene.lights.iter().filter_map(point_light).collect()
}

/// How to draw a reference.
#[derive(Debug, Clone, PartialEq)]
pub struct Draw {
    /// Normalised `meshes/...` path.
    pub model: String,
    /// Placement as stored; scripts may move it later.
    pub transform: Transform,
    /// Set for actors (`model` is then their key; see [`actor_key`]).
    pub actor: Option<Arc<ActorRecipe>>,
    /// `XEMI`: the reference's emittance source (see
    /// [`sky_render::Instance::emittance`]).
    pub emittance: Option<GlobalFormId>,
    /// The base's alternate textures (see
    /// [`sky_render::Instance::alternate`]).
    pub alternate: Option<Arc<AlternateTextures>>,
    /// A water activator's water type (`ACTI` `WNAM`, see
    /// [`sky_render::Instance::water`]).
    pub water: Option<GlobalFormId>,
    /// A `STAT`'s reference ([`sky_render::Instance::still`]).
    pub still: bool,
}

/// A placed reference of a loaded cell, with what the script host needs to
/// show it and follow its state: every reference of the cell is listed, also
/// those with nothing to draw (markers, actors, triggers), because scripts
/// attach to them too.
#[derive(Debug, Clone, PartialEq)]
pub struct CellRef {
    pub id: GlobalFormId,
    /// None for markers and references without a model.
    pub draw: Option<Draw>,
    /// The light the reference casts when enabled.
    pub light: Option<PointLight>,
    /// `XESP` parent, as stored.
    pub enable_parent: Option<GlobalFormId>,
    /// The record's "initially disabled" flag: how it shows until the
    /// runtime says otherwise.
    pub initially_disabled: bool,
    /// What it is to the crosshair: statics only stop the ray, trigger
    /// volumes do not; [`crate::names::set_pick_roles`] settles the rest
    /// from the base records (nameless bases, water).
    pub pick: PickRole,
    /// The base object, when the reference has a model.
    pub base: Option<GlobalFormId>,
    /// `XTEL`: set on load doors.
    pub teleport: Option<DoorLink>,
    /// The base object is a door: its collision follows its open state.
    pub door: bool,
    /// The base object is an activator, a movable static, a dragon perch or
    /// a bench: its model may have a graph.
    pub activator: bool,
    /// The base object is a bench (`crate::objects::mark_furniture`).
    pub bench: bool,
    /// The graph of its model ([`crate::objects`]).
    pub object: Option<Arc<crate::objects::ObjectModel>>,
    /// An actor's: the level its body was picked at when the cell was
    /// assembled.
    pub level: Option<u16>,
}

impl CellRef {
    fn bare(id: GlobalFormId) -> CellRef {
        CellRef {
            id,
            draw: None,
            light: None,
            enable_parent: None,
            initially_disabled: false,
            pick: PickRole::Activate,
            base: None,
            teleport: None,
            door: false,
            activator: false,
            bench: false,
            object: None,
            level: None,
        }
    }

    /// The reference as it shows when no script ever touched it (the rule
    /// of [`instances`] and [`point_lights`]): disabled by flag or enable
    /// parent hides it.
    pub fn statically_visible(&self) -> bool {
        !self.initially_disabled
    }
}

/// Every reference of the cell, in order: instances, then light-only,
/// skipped and `extra` references (e.g. [`sky_world::World::cell_refs`],
/// which also lists actors), without repeats.
pub fn cell_refs(scene: &CellScene, extra: &[GlobalFormId]) -> Vec<CellRef> {
    cell_refs_with(scene, extra, &|_| None)
}

/// [`cell_refs`] with the models attached to instances
/// ([`instances_with`]).
pub fn cell_refs_with(
    scene: &CellScene,
    extra: &[GlobalFormId],
    attach: &dyn Fn(&sky_world::Instance) -> Option<Arc<str>>,
) -> Vec<CellRef> {
    let mut out: Vec<CellRef> = Vec::new();
    let mut index: std::collections::HashMap<GlobalFormId, usize> =
        std::collections::HashMap::new();
    let mut entry = |id: GlobalFormId, out: &mut Vec<CellRef>| -> usize {
        *index.entry(id).or_insert_with(|| {
            out.push(CellRef::bare(id));
            out.len() - 1
        })
    };
    for i in &scene.instances {
        let r = entry(i.reference, &mut out);
        let r = &mut out[r];
        r.draw = (!i.is_marker()).then(|| Draw {
            model: i.model.to_string(),
            transform: i.transform,
            actor: None,
            emittance: i.emittance,
            alternate: alternate_with(i.alternate.as_deref(), attach(i)),
            water: i.water_type,
            still: is_static(i),
        });
        r.enable_parent = i.flags.enable_parent.map(|p| p.parent);
        r.initially_disabled = i.flags.initially_disabled;
        r.pick = if i.is_primitive() {
            PickRole::Ignore
        } else if matches!(&i.base_type.0, b"STAT" | b"SCOL") {
            PickRole::Occlude
        } else {
            PickRole::Activate
        };
        r.base = Some(i.base);
        r.teleport = i.teleport;
        r.door = &i.base_type.0 == b"DOOR";
        r.activator = matches!(&i.base_type.0, b"ACTI" | b"MSTT");
    }
    for a in &scene.actors {
        let r = entry(a.reference, &mut out);
        let r = &mut out[r];
        r.draw = Some(Draw {
            alternate: None,
            water: None,
            model: actor_key(a.reference),
            transform: actor_transform(a),
            actor: Some(Arc::new(ActorRecipe {
                dead: a.flags.starts_dead,
                placed_pose: placed_pose(&a.ragdoll).filter(|_| a.flags.starts_dead),
                ..actor_recipe(&a.appearance)
            })),
            emittance: None,
            still: false,
        });
        r.enable_parent = a.flags.enable_parent.map(|p| p.parent);
        r.initially_disabled = a.flags.initially_disabled;
        r.base = Some(a.base);
        r.level = Some(a.level);
    }
    for l in &scene.lights {
        let r = entry(l.reference, &mut out);
        let r = &mut out[r];
        r.light = point_light_when_enabled(l);
        r.enable_parent = r.enable_parent.or(l.flags.enable_parent.map(|p| p.parent));
        r.initially_disabled |= l.flags.initially_disabled;
    }
    for id in scene
        .skipped
        .iter()
        .map(|s| s.reference)
        .chain(extra.iter().copied())
    {
        entry(id, &mut out);
    }
    out
}

/// Where the camera starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spawn {
    pub position: Vec3,
    /// Camera yaw (see the module docs).
    pub yaw: f32,
    /// True when taken from a `COCMarkerHeading`/`XMarkerHeading`.
    pub from_marker: bool,
}

/// First `COCMarkerHeading`/`XMarkerHeading` reference (any visibility),
/// else the centre of the placed instances, else the origin.
pub fn spawn(scene: &CellScene) -> Spawn {
    let marker = scene
        .instances
        .iter()
        .find(|m| SPAWN_MARKER_BASES.contains(&m.base.local_id()) && m.base.plugin_index() == 0);
    if let Some(m) = marker {
        return Spawn {
            position: Vec3::from(m.transform.position) + Vec3::Z * EYE_HEIGHT,
            yaw: std::f32::consts::FRAC_PI_2 - m.transform.rotation[2],
            from_marker: true,
        };
    }
    let pts = scene
        .instances
        .iter()
        .map(|i| Vec3::from(i.transform.position));
    let (min, max) = pts.fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(a, b), p| (a.min(p), b.max(p)),
    );
    let centre = if min.x <= max.x {
        (min + max) * 0.5
    } else {
        Vec3::ZERO
    };
    Spawn {
        position: centre + Vec3::Z * EYE_HEIGHT,
        yaw: 0.0,
        from_marker: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_loadorder::GlobalFormId;
    use sky_world::RefFlags;

    #[test]
    fn actors_prefetch_their_part_files_not_their_key() {
        let recipe = ActorRecipe {
            skeleton: "meshes/actors/character/character assets/skeleton.nif".into(),
            parts: vec![ActorPart {
                model: "meshes/body.nif".into(),
                hidden_slots: 0,
                weighted: true,
                textures: Vec::new(),
                shape_textures: Vec::new(),
                ..ActorPart::default()
            }],
            weight: 0.5,
            animation: None,
            skin_tone: None,
            hair_color: None,
            dead: false,
            ..ActorRecipe::default()
        };
        let key = actor_key(GlobalFormId(7));
        assert_eq!(
            model_files(&key, Some(&recipe)),
            vec!["meshes/body.nif".to_owned()]
        );
        assert_eq!(
            model_files("meshes/a.nif", None),
            vec!["meshes/a.nif".to_owned()]
        );
    }

    #[test]
    fn recipes_carry_tones_colours_and_texture_sets() {
        let ap = Appearance {
            traits: GlobalFormId(1),
            race: GlobalFormId(2),
            female: true,
            skeleton: "meshes/actors/character/character assets female/skeleton_female.nif".into(),
            behavior: Some("meshes/actors/character/defaultfemale.hkx".into()),
            weight: 0.25,
            height: 1.0,
            parts: vec![sky_world::actors::AppearancePart {
                model: "meshes/eyes.nif".into(),
                weighted: false,
                hidden_slots: 4,
                kind: sky_world::actors::PartKind::Head,
                addon: None,
                textures: vec![(0, "textures/eye.dds".into())],
                shape_textures: Vec::new(),
                name: Some("FemaleEyesHumanBlue".into()),
                morphs: vec![sky_world::actors::FaceMorph {
                    tri: "meshes/eyes.tri".into(),
                    weights: vec![("SkinnyMorph".into(), 0.5)],
                }],
            }],
            face_tris: Vec::new(),
            skin_tone: Some([0.4, 0.3, 0.2]),
            hair_color: Some([0.9, 0.8, 0.1]),
            face_paint: None,
            face_morphs: None,
            left: None,
            weapon: Some(sky_world::actors::EquippedWeapon {
                form: GlobalFormId(9),
                info: sky_world::actors::WeaponInfo {
                    model: Some("meshes/weapons/iron/longsword.nif".into()),
                    animation_type: 1,
                    ..Default::default()
                },
            }),
            ranged: Some((
                sky_world::actors::EquippedWeapon {
                    form: GlobalFormId(10),
                    info: sky_world::actors::WeaponInfo {
                        model: Some("meshes/weapons/hunting bow/huntingbow.nif".into()),
                        animation_type: 7,
                        ..Default::default()
                    },
                },
                sky_world::actors::EquippedAmmo {
                    form: GlobalFormId(11),
                    info: Default::default(),
                    projectile: None,
                },
            )),
            armor: Vec::new(),
            decapitation: None,
        };
        let r = actor_recipe(&ap);
        // The weapons hang from their sheaths: the sword, then the bow.
        let [.., sword, bow] = &r.parts[..] else {
            panic!("weapon parts: {:?}", r.parts);
        };
        assert_eq!(sword.model, "meshes/weapons/iron/longsword.nif");
        let at = |p: &ActorPart| p.attach.as_ref().map(|a| (a.sheathed.clone(), a.slot));
        assert_eq!(at(sword), Some(("weaponsword".to_owned(), 0)));
        assert_eq!(bow.model, "meshes/weapons/hunting bow/huntingbow.nif");
        assert_eq!(at(bow), Some(("weaponbow".to_owned(), 1)));
        assert_eq!(r.skin_tone, Some([0.4, 0.3, 0.2]));
        assert_eq!(r.hair_color, Some([0.9, 0.8, 0.1]));
        assert_eq!(r.parts[0].textures, [(0, "textures/eye.dds".to_owned())]);
        assert_eq!(r.parts[0].hidden_slots, 4);
        assert_eq!(
            r.parts[0].morphs,
            [PartMorph {
                tri: "meshes/eyes.tri".into(),
                weights: vec![("SkinnyMorph".into(), 0.5)],
            }]
        );
        assert_eq!(
            r.animation.map(|a| a.project).as_deref(),
            Some("meshes/actors/character/defaultfemale.hkx")
        );

        // A shield, its parts the only worn ones nothing hides from the
        // shield's slot, makes way for the bow (slot 1), and for a melee
        // weapon of both hands (slot 0).
        let worn = |hidden_slots| sky_world::actors::AppearancePart {
            kind: sky_world::actors::PartKind::Worn,
            hidden_slots,
            ..ap.parts[0].clone()
        };
        let mut ap = ap.clone();
        ap.parts = vec![worn(0), worn(sky_world::actors::SHIELD_SLOT)];
        let stowed = |ap: &Appearance| {
            let parts = actor_recipe(ap).parts;
            [parts[0].stowed_for, parts[1].stowed_for]
        };
        assert_eq!(stowed(&ap), [0, 0], "no shield worn");
        ap.armor = vec![sky_world::actors::WornArmor {
            slots: sky_world::actors::SHIELD_SLOT,
            ..Default::default()
        }];
        assert_eq!(stowed(&ap), [0b10, 0]);
        ap.weapon.as_mut().unwrap().info.animation_type = 5;
        assert_eq!(stowed(&ap), [0b11, 0]);
        ap.ranged = None;
        assert_eq!(stowed(&ap), [0b01, 0]);
    }

    fn xf(position: [f32; 3], rotation: [f32; 3], scale: f32) -> Transform {
        Transform {
            position,
            rotation,
            scale,
        }
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn model_matrix_is_translation_rotation_scale() {
        let m = model_matrix(&xf([10.0, 20.0, 30.0], [0.0, 0.0, 0.0], 2.0));
        assert!(close(
            m.transform_point3(Vec3::X),
            Vec3::new(12.0, 20.0, 30.0)
        ));
    }

    #[test]
    fn heading_is_clockwise_from_north() {
        // Z = pi/2 turns +Y (north) towards +X (east).
        let m = model_matrix(&xf([0.0; 3], [0.0, 0.0, std::f32::consts::FRAC_PI_2], 1.0));
        assert!(close(m.transform_vector3(Vec3::Y), Vec3::X));
        // Unit scale keeps handedness (no mirroring).
        assert!(m.determinant() > 0.0);
    }

    #[test]
    fn rotation_then_scale_then_translation_order() {
        let m = model_matrix(&xf(
            [5.0, 0.0, 0.0],
            [0.0, 0.0, std::f32::consts::FRAC_PI_2],
            3.0,
        ));
        assert!(close(m.transform_point3(Vec3::Y), Vec3::new(8.0, 0.0, 0.0)));
    }

    #[test]
    fn disabled_refs_are_hidden() {
        let mut f = RefFlags::default();
        assert!(is_visible(&f));
        f.initially_disabled = true;
        assert!(!is_visible(&f));
    }

    #[test]
    fn colour_unpacks_rgb_bytes() {
        assert!(close(
            color(0xFF_00_80_FF),
            Vec3::new(1.0, 128.0 / 255.0, 0.0)
        ));
    }

    #[test]
    fn sun_points_down_and_along_heading() {
        let d = sun_direction(90, 45);
        assert!(d.z < 0.0 && d.x > 0.0 && d.y.abs() < 1e-6);
        assert!((d.length() - 1.0).abs() < 1e-5);
        assert!(close(sun_direction(0, 0), Vec3::Y));
    }

    #[test]
    fn fog_requires_a_range() {
        let l = CellLighting {
            fog_near: 100.0,
            fog_far: 100.0,
            ..CellLighting::default()
        };
        assert!(cell_lighting(Some(&l)).fog.is_none());
        let l = CellLighting {
            fog_far: 500.0,
            ..l
        };
        assert_eq!(cell_lighting(Some(&l)).fog.map(|f| f.far), Some(500.0));
        assert_eq!(cell_lighting(None), Lighting::default());
    }

    #[test]
    fn a_cell_with_a_directional_ambient_is_lit_by_it() {
        let l = CellLighting {
            ambient: 0x0000_00FF,
            ambient_cube: Some([0, 0, 0, 0, 0x0000_FF00, 0x00FF_0000]),
            ..CellLighting::default()
        };
        let cube = cell_lighting(Some(&l)).ambient_cube.unwrap();
        assert_eq!((cube[0], cube[4], cube[5]), (Vec3::ZERO, Vec3::Y, Vec3::Z));
        // 40 bytes have none: the flat colour.
        let l = CellLighting {
            ambient_cube: None,
            ..l
        };
        assert_eq!(cell_lighting(Some(&l)).ambient_cube, None);
    }

    #[test]
    fn fog_maps_40_and_92_byte_variants() {
        // 40/64 bytes: one colour, power as stored, max unset.
        let l = CellLighting {
            fog_near_color: 0x0000_00FF,
            fog_near: 10.0,
            fog_far: 500.0,
            fog_power: 1.5,
            ..CellLighting::default()
        };
        let f = cell_lighting(Some(&l)).fog.unwrap();
        assert_eq!((f.near, f.far, f.power, f.max), (10.0, 500.0, 1.5, 0.0));
        assert_eq!(f.near_color, Vec3::X);
        assert_eq!(f.far_color, Vec3::X);
        // 92 bytes: separate far colour and fog max.
        let l = CellLighting {
            extra: Some(sky_records::world::CellLightingExtra {
                fog_far_color: 0x00FF_0000,
                fog_max: 0.6,
                ..Default::default()
            }),
            ..l
        };
        let f = cell_lighting(Some(&l)).fog.unwrap();
        assert_eq!(f.far_color, Vec3::Z);
        assert_eq!(f.max, 0.6);
        assert_eq!(f.clear_color(), Vec3::Z);
    }

    fn light(radius: u32, ovr: Option<f32>, color: u32, disabled: bool) -> LightInstance {
        LightInstance {
            reference: GlobalFormId::new(1, 1),
            base: GlobalFormId::new(1, 2),
            data: sky_records::items::LightData {
                radius,
                color,
                ..Default::default()
            },
            fade: 1.0,
            radius_offset: ovr,
            fade_offset: 0.0,
            emittance: None,
            model: None,
            transform: xf([1.0, 2.0, 3.0], [0.0; 3], 1.0),
            flags: RefFlags {
                initially_disabled: disabled,
                ..RefFlags::default()
            },
        }
    }

    #[test]
    fn a_flickering_or_pulsing_light_says_how_it_dims() {
        let mut l = light(512, None, 0x0000_80FF, false);
        l.fade = 2.0;
        l.data.flicker_period = 0.25;
        l.data.flicker_intensity = 0.5;
        assert_eq!(point_light(&l).unwrap().flicker, None, "no effect flag");
        l.data.flags = 0x0008;
        let f = point_light(&l).unwrap().flicker.unwrap();
        assert_eq!((f.period, f.depth, f.pulse), (4.0, 0.25, false));
        l.data.flags = 0x0080;
        assert!(point_light(&l).unwrap().flicker.unwrap().pulse);
        l.data.flicker_intensity = 9.0;
        assert_eq!(point_light(&l).unwrap().flicker.unwrap().depth, 1.0);
        for bad in [0.0, -0.5, f32::NAN, f32::INFINITY] {
            l.data.flicker_period = bad;
            assert_eq!(point_light(&l).unwrap().flicker, None, "period {bad}");
        }
        l.data.flicker_period = 1.0;
        for bad in [0.0, -1.0, f32::NAN] {
            l.data.flicker_intensity = bad;
            assert_eq!(point_light(&l).unwrap().flicker, None, "amplitude {bad}");
        }
    }

    #[test]
    fn a_light_with_an_emittance_source_names_it_with_its_strength() {
        let mut l = light(512, None, 0, false);
        assert!(point_light(&l).is_none(), "black and no source");
        l.emittance = Some(GlobalFormId(9));
        l.fade = 2.0;
        assert_eq!(point_light(&l).unwrap().emittance, Some((9, 2.0)));
        l.data.flags = LIGHT_NEGATIVE;
        assert_eq!(point_light(&l).unwrap().emittance, Some((9, -2.0)));
        l.fade = 0.0;
        assert!(point_light(&l).is_none());
    }

    #[test]
    fn light_flags_fade_and_falloff() {
        let c = 0x0000_80FF;
        let mut l = light(512, None, c, false);
        l.fade = 0.5;
        l.data.falloff_exponent = 2.0;
        let p = point_light(&l).unwrap();
        assert!(close(p.color, Vec3::new(1.0, 128.0 / 255.0, 0.0) * 0.5));
        assert_eq!(p.falloff, 2.0);
        l.data.falloff_exponent = 0.0;
        assert_eq!(point_light(&l).unwrap().falloff, 1.0);
        l.data.flags = LIGHT_NEGATIVE;
        assert!(point_light(&l).unwrap().color.x < 0.0);
        l.data.flags = LIGHT_OFF_BY_DEFAULT;
        assert!(point_light(&l).is_none());
    }

    #[test]
    fn point_lights_add_the_offsets_and_skip_hidden_or_dark() {
        let c = 0x0000_80FF;
        assert_eq!(
            point_light(&light(512, Some(64.0), c, false)).map(|l| l.radius),
            Some(576.0)
        );
        assert_eq!(
            point_light(&light(512, Some(-9.0), c, false)).map(|l| l.radius),
            Some(503.0)
        );
        assert_eq!(
            point_light(&light(512, Some(-1e30), c, false)).map(|l| l.radius),
            Some(20.0)
        );
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let l = light(512, Some(bad), c, false);
            assert_eq!(point_light(&l).map(|l| l.radius), Some(512.0));
        }
        let mut l = light(512, None, c, false);
        let base = point_light(&l).unwrap().color;
        l.fade_offset = 0.5;
        assert!(close(point_light(&l).unwrap().color, base * 1.5));
        l.fade_offset = -3.0;
        assert!(point_light(&l).is_none(), "faded to nothing");
        l.fade_offset = f32::NAN;
        assert_eq!(point_light(&l).unwrap().color, base);
        l.fade = f32::INFINITY;
        assert!(point_light(&l).is_none());
        assert_eq!(
            point_light(&light(512, None, c, false)).map(|l| l.position),
            Some(Vec3::new(1.0, 2.0, 3.0))
        );
        assert!(point_light(&light(512, None, c, true)).is_none());
        assert!(point_light(&light(0, None, c, false)).is_none());
        assert!(point_light(&light(512, None, 0, false)).is_none());
    }

    #[test]
    fn angles_round_trip_through_the_model_matrix() {
        for rot in [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.2],
            [0.3, -0.4, 2.5],
            [-1.0, 0.7, -3.0],
            [0.1, 1.2, 0.5],
        ] {
            let t = Transform {
                position: [1.0, 2.0, 3.0],
                rotation: rot,
                scale: 1.0,
            };
            let m = model_matrix(&t);
            let q = glam::Quat::from_mat4(&m);
            let back = model_matrix(&Transform {
                rotation: angle_of(q),
                ..t
            });
            assert!(back.abs_diff_eq(m, 1e-4), "{rot:?} -> {:?}", angle_of(q));
        }
    }

    fn inst(
        base: u32,
        model: &str,
        pos: [f32; 3],
        rot_z: f32,
        disabled: bool,
    ) -> sky_world::Instance {
        sky_world::Instance {
            alternate: None,
            reference: GlobalFormId::new(0, 1),
            base: GlobalFormId::new(0, base),
            base_type: sky_esp::Signature(*b"STAT"),
            model: model.into(),
            base_flags: 0,
            teleport: None,
            emittance: None,
            water_type: None,
            transform: xf(pos, [0.0, 0.0, rot_z], 1.0),
            flags: RefFlags {
                initially_disabled: disabled,
                ..RefFlags::default()
            },
        }
    }

    fn cell(instances: Vec<sky_world::Instance>) -> CellScene {
        CellScene {
            id: GlobalFormId::new(0, 9),
            edid: "Test".into(),
            lighting: None,
            image_space: None,
            water: None,
            instances,
            lights: Vec::new(),
            actors: Vec::new(),
            skipped: Vec::new(),
        }
    }

    #[test]
    fn instances_drop_flagged_markers() {
        let mut marker = inst(0x3b, "meshes/markerx.nif", [0.0; 3], 0.0, false);
        marker.base_flags = sky_world::RECORD_IS_MARKER;
        let mut furn = inst(
            0x3c,
            "meshes/furniture/counterleanmarker.nif",
            [0.0; 3],
            0.0,
            false,
        );
        furn.base_type = sky_esp::Signature(*b"FURN");
        furn.base_flags = sky_world::RECORD_IS_MARKER;
        let mut trap = inst(0x3d, "meshes/traps/beartrap01.nif", [0.0; 3], 0.0, false);
        trap.base_type = sky_esp::Signature(*b"ACTI");
        let s = cell(vec![marker, furn, trap]);
        let v = instances(&s);
        assert_eq!(v.len(), 1);
        assert!(v[0].model.contains("beartrap"));
    }

    /// #178: a reference's `XEMI` reaches the renderer's instance and the
    /// script host's draw.
    #[test]
    fn instances_and_draws_keep_the_emittance_source() {
        let mut window = inst(0x100, "meshes/house.nif", [0.0; 3], 0.0, false);
        window.emittance = Some(GlobalFormId::new(0, 0x8277b));
        let mut plain = inst(0x101, "meshes/barrel.nif", [0.0; 3], 0.0, false);
        plain.reference = GlobalFormId::new(0, 2);
        let s = cell(vec![window, plain]);
        let v = instances(&s);
        assert_eq!(v[0].emittance, Some(GlobalFormId::new(0, 0x8277b).0));
        assert_eq!(v[1].emittance, None);
        let refs = cell_refs(&s, &[]);
        let draw = |i: usize| refs[i].draw.as_ref().expect("draw");
        assert_eq!(draw(0).emittance, Some(GlobalFormId::new(0, 0x8277b)));
        assert_eq!(draw(1).emittance, None);
    }

    /// #114: a base's alternate textures reach the renderer's instance
    /// and the script host's draw, each `TXST` entry in its NIF slot
    /// (`TX02` environment mask is slot 5, `TX03` glow slot 2...), "No
    /// Specular Map" kept, unresolved sets dropped.
    #[test]
    fn instances_and_draws_carry_the_alternate_textures() {
        use sky_world::{ShapeTextures, TextureSet};
        let tx: [Option<String>; 8] =
            std::array::from_fn(|i| (i != 6).then(|| format!("textures/tx0{i}.dds")));
        let list: Arc<[ShapeTextures]> = vec![
            ShapeTextures {
                shape: "RockSkirt".into(),
                index: 1,
                texture_set: GlobalFormId::new(0, 0xae1),
                set: Some(TextureSet {
                    textures: tx,
                    flags: sky_world::alternate::TXST_NO_SPECULAR
                        | sky_world::alternate::TXST_MODEL_SPACE_NORMALS,
                }),
            },
            ShapeTextures {
                shape: "Lost".into(),
                index: 0,
                texture_set: GlobalFormId::new(0, 0x7),
                set: None,
            },
        ]
        .into();
        let mut trim = inst(0x100, "meshes/trim.nif", [0.0; 3], 0.0, false);
        trim.alternate = Some(Arc::clone(&list));
        let s = cell(vec![trim]);
        let v = instances(&s);
        let alt = v[0].alternate.as_ref().expect("alternate textures");
        assert_eq!(alt.sets.len(), 1, "the unresolved set is dropped");
        let set = &alt.sets[0];
        assert_eq!((set.shape.as_str(), set.index), ("RockSkirt", 1));
        let slot = |i: usize| set.textures[i].as_deref();
        assert_eq!(slot(0), Some("textures/tx00.dds"));
        assert_eq!(slot(1), Some("textures/tx01.dds"));
        assert_eq!(slot(2), Some("textures/tx03.dds"), "glow");
        assert_eq!(slot(3), Some("textures/tx04.dds"), "height");
        assert_eq!(slot(4), Some("textures/tx05.dds"), "environment");
        assert_eq!(slot(5), Some("textures/tx02.dds"), "environment mask");
        assert_eq!(slot(6), None, "TX06 is empty");
        assert_eq!(slot(7), Some("textures/tx07.dds"), "backlight");
        assert!(set.no_specular);
        let refs = cell_refs(&s, &[]);
        let draw = refs[0].draw.as_ref().expect("draw");
        assert_eq!(draw.alternate.as_deref(), Some(alt.as_ref()));
        let plain = cell(vec![inst(0x101, "meshes/a.nif", [0.0; 3], 0.0, false)]);
        assert!(instances(&plain)[0].alternate.is_none());
    }

    #[test]
    fn instances_drop_disabled() {
        let s = cell(vec![
            inst(0x100, "meshes/a.nif", [1.0, 0.0, 0.0], 0.0, false),
            inst(0x101, "meshes/b.nif", [2.0, 0.0, 0.0], 0.0, true),
        ]);
        let v = instances(&s);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].model, "meshes/a.nif");
    }

    #[test]
    fn spawn_prefers_heading_marker_and_faces_its_heading() {
        // Heading pi/2 faces +X, which is camera yaw 0.
        let s = cell(vec![
            inst(0x100, "meshes/a.nif", [1000.0, 0.0, 0.0], 0.0, false),
            inst(
                0x34,
                "meshes/markerxheading.nif",
                [10.0, 20.0, 30.0],
                std::f32::consts::FRAC_PI_2,
                false,
            ),
        ]);
        let sp = spawn(&s);
        assert!(sp.from_marker);
        assert!(close(sp.position, Vec3::new(10.0, 20.0, 30.0 + EYE_HEIGHT)));
        assert!(sp.yaw.abs() < 1e-6);
    }

    #[test]
    fn spawn_falls_back_to_the_centre() {
        let s = cell(vec![
            inst(0x100, "meshes/a.nif", [0.0, 0.0, 0.0], 0.0, false),
            inst(0x101, "meshes/b.nif", [100.0, 40.0, 10.0], 0.0, false),
        ]);
        let sp = spawn(&s);
        assert!(!sp.from_marker);
        assert!(close(sp.position, Vec3::new(50.0, 20.0, 5.0 + EYE_HEIGHT)));
        assert_eq!(spawn(&cell(Vec::new())).position, Vec3::Z * EYE_HEIGHT);
    }

    fn ref_id(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    #[test]
    fn cell_refs_list_every_reference_once_with_its_draw_data() {
        let mut a = inst(0x100, "meshes/a.nif", [1.0, 2.0, 3.0], 0.0, false);
        a.reference = ref_id(0xA1);
        let mut hidden = inst(0x101, "meshes/b.nif", [0.0; 3], 0.0, true);
        hidden.reference = ref_id(0xA2);
        hidden.flags.enable_parent = Some(sky_world::EnableParent {
            parent: ref_id(0xA1),
            opposite_state: false,
            raw_flags: 0,
        });
        let mut marker = inst(0x3b, "meshes/markerx.nif", [0.0; 3], 0.0, false);
        marker.reference = ref_id(0xA3);
        marker.base_flags = sky_world::RECORD_IS_MARKER;
        marker.base_type = sky_esp::Signature(*b"ACTI");
        let mut s = cell(vec![a, hidden, marker]);
        // A torch: instance and light share the reference.
        let mut torch = inst(0x102, "meshes/torch.nif", [5.0; 3], 0.0, false);
        torch.reference = ref_id(0xA4);
        s.instances.push(torch);
        let mut l = light(512, None, 0x0000_80FF, false);
        l.reference = ref_id(0xA4);
        s.lights.push(l);
        s.skipped.push(sky_world::Skipped {
            reference: ref_id(0xA5),
            base: None,
            reason: sky_world::SkipReason::NoModel(sky_esp::Signature(*b"SOUN")),
        });
        let v = cell_refs(&s, &[ref_id(0xA1), ref_id(0xA6)]);
        let ids: Vec<u32> = v.iter().map(|r| r.id.local_id()).collect();
        assert_eq!(ids, [0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6]);
        let draw = v[0].draw.as_ref().expect("drawn");
        assert_eq!(draw.model, "meshes/a.nif");
        assert_eq!(draw.transform.position, [1.0, 2.0, 3.0]);
        assert!(v[0].statically_visible() && !v[1].statically_visible());
        assert_eq!(v[1].enable_parent, Some(ref_id(0xA1)));
        // Markers keep no draw data but stay listed for their scripts.
        assert!(v[2].draw.is_none() && v[2].pick == PickRole::Activate);
        assert!(v[3].draw.is_some() && v[3].light.is_some());
        assert!(v[4].draw.is_none() && v[5].draw.is_none());
        // Statics cannot be picked with the crosshair, activators can.
        assert_eq!(v[0].pick, PickRole::Occlude);
    }

    #[test]
    fn a_light_keeps_its_data_when_its_reference_starts_disabled() {
        let c = 0x0000_80FF;
        let off = light(512, None, c, true);
        assert!(point_light(&off).is_none());
        // The host decides visibility; the light itself is unchanged.
        let on = point_light_when_enabled(&off).expect("light");
        assert_eq!(on.radius, 512.0);
        // Lights that start switched off stay off whatever the reference does.
        let mut dark = light(512, None, c, false);
        dark.data.flags = LIGHT_OFF_BY_DEFAULT;
        assert!(point_light_when_enabled(&dark).is_none());
        let mut s = cell(Vec::new());
        s.lights.push(off);
        let v = cell_refs(&s, &[]);
        assert!(v[0].light.is_some() && !v[0].statically_visible());
    }
}
