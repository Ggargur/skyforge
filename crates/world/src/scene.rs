//! Interior cell assembly.

use std::collections::HashSet;
use std::sync::Arc;

use sky_esp::Signature;
use sky_loadorder::GlobalFormId;
use sky_records::items::LightData;
use sky_records::world::Placed;
use sky_records::{Achr, Cell, Ligh, LightingTemplate, RecordBody, RecordView, Refr, world_model};

use crate::actors::{ActorInstance, AppearanceError};
use crate::alternate::ShapeTextures;

use crate::error::{Error, Result};
use crate::index::{IdMap, Loc, World};

/// Record header flag: the record is deleted.
pub(crate) const FLAG_DELETED: u32 = 0x0000_0020;
/// Record header flag: the reference starts disabled.
const FLAG_INITIALLY_DISABLED: u32 = 0x0000_0800;
/// Record header flag: persistent reference.
const FLAG_PERSISTENT: u32 = 0x0000_0400;
/// Record header flag of an `ACHR`: the actor starts dead (UESP "Record
/// flags", xEdit "Starts Dead").
pub(crate) const FLAG_STARTS_DEAD: u32 = 0x0000_0200;
/// `XESP` flag: set enable state to the opposite of the parent's.
const XESP_OPPOSITE: u8 = 0x01;

/// Cell lighting (`XCLL`), owned copy of the record data.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CellLighting {
    pub ambient: u32,
    pub directional: u32,
    pub fog_near_color: u32,
    pub fog_near: f32,
    pub fog_far: f32,
    pub directional_rot_xy: i32,
    pub directional_rot_z: i32,
    pub directional_fade: f32,
    pub fog_clip_distance: f32,
    pub fog_power: f32,
    /// Directional ambient cube (+X, -X, +Y, -Y, +Z, -Z); SSE only. Like the
    /// other fields, the lighting template's where the cell inherits it.
    pub ambient_cube: Option<[u32; 6]>,
    /// 92-byte variant only: far fog colour, fog max, specular, fade.
    pub extra: Option<sky_records::world::CellLightingExtra>,
    /// Bytes after the ambient cube, undecoded.
    pub tail: Vec<u8>,
}

/// World transform parts as stored. See the crate docs for the rotation
/// convention; [`rotation_matrix`] converts it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub position: [f32; 3],
    /// Euler angles in radians, clockwise-positive as stored.
    pub rotation: [f32; 3],
    pub scale: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Transform {
            position: [0.0; 3],
            rotation: [0.0; 3],
            scale: 1.0,
        }
    }
}

/// Enable-parent link (`XESP`). The engine resolves it at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnableParent {
    pub parent: GlobalFormId,
    /// This reference is enabled when the parent is disabled and vice versa.
    pub opposite_state: bool,
    /// Raw `XESP` flag byte.
    pub raw_flags: u8,
}

/// Per-reference flags. Visibility is decided by the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RefFlags {
    pub initially_disabled: bool,
    pub persistent: bool,
    pub enable_parent: Option<EnableParent>,
    /// An `ACHR` placed dead (a corpse); always false for other references.
    pub starts_dead: bool,
}

/// A placed mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// The winning REFR.
    pub reference: GlobalFormId,
    pub base: GlobalFormId,
    /// Record type of the base (`STAT`, `DOOR`, ...).
    pub base_type: Signature,
    /// Normalised `meshes/...` path (lowercase, `/` separators).
    pub model: Arc<str>,
    /// Record header flags of the base record.
    pub base_flags: u32,
    pub transform: Transform,
    pub flags: RefFlags,
    /// `XTEL`: set on load doors.
    pub teleport: Option<DoorLink>,
    /// `XEMI`: the light or region whose colour the model's
    /// `External_Emittance` shapes take (see [`World::emittance`]).
    pub emittance: Option<GlobalFormId>,
    /// The base's alternate textures whose texture sets resolve (see
    /// [`crate::alternate`]); `None` when it has none. Shared by the
    /// instances of one base.
    pub alternate: Option<Arc<[ShapeTextures]>>,
    /// `ACTI` `WNAM`: the water type (`WATR`) of a water activator
    /// (streams, pools: `BSWaterShaderProperty` meshes placed as
    /// activators); `None` for every other base.
    pub water_type: Option<GlobalFormId>,
}

/// A load door's `XTEL`, resolved: the door it leads to and where the
/// activator arrives (feet position and Euler angles in radians, as
/// stored).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorLink {
    pub door: GlobalFormId,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
}

/// Base record header flag "Is Marker" (any base type: `STAT`, `FURN`,
/// `ACTI`, `MSTT`...): an editor marker (`markerx.nif`, furniture markers...)
/// that the game never draws.
pub const RECORD_IS_MARKER: u32 = 0x0080_0000;

impl Instance {
    /// Whether the base is an editor-only marker the game does not draw.
    pub fn is_marker(&self) -> bool {
        self.base_flags & RECORD_IS_MARKER != 0
    }

    /// Whether this is a primitive volume (`XPRM`, a trigger box) rather
    /// than a model: it has collision, nothing to draw.
    pub fn is_primitive(&self) -> bool {
        is_primitive_model(&self.model)
    }
}

/// Whether `model` is a primitive's model key (see [`Instance::is_primitive`]).
pub fn is_primitive_model(model: &str) -> bool {
    model.starts_with(PRIMITIVE_PREFIX)
}

/// A placed light source.
#[derive(Debug, Clone, PartialEq)]
pub struct LightInstance {
    pub reference: GlobalFormId,
    pub base: GlobalFormId,
    pub data: LightData,
    /// LIGH `FNAM` fade value (default 1.0), scales the light's intensity.
    pub fade: f32,
    /// `XRDS` on the reference: an offset to the base's radius.
    pub radius_offset: Option<f32>,
    /// `XLIG`'s fade offset, added to the base's fade (0 without one).
    pub fade_offset: f32,
    /// `XEMI`: the light or region the light takes its colour from (see
    /// [`World::emittance`]).
    pub emittance: Option<GlobalFormId>,
    /// Normalised mesh of the light base (e.g. a torch), also emitted as an
    /// [`Instance`].
    pub model: Option<Arc<str>>,
    pub transform: Transform,
    pub flags: RefFlags,
}

impl LightInstance {
    /// The `LIGH` radius plus the reference's `XRDS`, which xEdit shows as
    /// base plus value (`wbREFRRadiusToStr`), with the minimum of 20 that
    /// it hints at; without an `XRDS`, the `LIGH` radius.
    pub fn effective_radius(&self) -> f32 {
        let base = self.data.radius as f32;
        match self.radius_offset {
            Some(offset) if offset.is_finite() => (base + offset).max(MIN_RADIUS),
            _ => base,
        }
    }

    /// The `LIGH` fade plus the reference's fade offset (UESP, the REFR
    /// format, "Fade Offset from Base Object"); 0 for a sum that is not a
    /// positive number.
    pub fn effective_fade(&self) -> f32 {
        let offset = Some(self.fade_offset).filter(|o| o.is_finite());
        let fade = self.fade + offset.unwrap_or(0.0);
        if fade.is_finite() { fade.max(0.0) } else { 0.0 }
    }
}

/// The least radius a light with an `XRDS` offset gets.
const MIN_RADIUS: f32 = 20.0;

/// Where and how one reference of a base stands.
struct BasePlace {
    reference: GlobalFormId,
    base_id: GlobalFormId,
    transform: Transform,
    flags: RefFlags,
    teleport: Option<DoorLink>,
    emittance: Option<GlobalFormId>,
    radius_offset: Option<f32>,
    fade_offset: f32,
}

/// Adds what `base` is, standing `at`, to `scene`.
fn place_base(scene: &mut CellScene, base: &Base, at: BasePlace) {
    let BasePlace {
        reference,
        base_id,
        transform,
        flags,
        teleport,
        emittance,
        radius_offset,
        fade_offset,
    } = at;
    match base {
        Base::Model(sig, model, base_flags, alternate, water) => scene.instances.push(Instance {
            reference,
            base: base_id,
            base_type: *sig,
            model: model.clone(),
            base_flags: *base_flags,
            transform,
            flags,
            teleport,
            emittance,
            alternate: alternate.clone(),
            water_type: *water,
        }),
        Base::Light { data, fade, model } => {
            if let Some(model) = model {
                scene.instances.push(Instance {
                    reference,
                    base: base_id,
                    base_type: Signature(*b"LIGH"),
                    model: model.clone(),
                    base_flags: 0,
                    transform,
                    flags,
                    teleport,
                    emittance,
                    alternate: None,
                    water_type: None,
                });
            }
            match data {
                Some(data) => scene.lights.push(LightInstance {
                    reference,
                    base: base_id,
                    data: *data,
                    fade: *fade,
                    radius_offset,
                    fade_offset,
                    emittance,
                    model: model.clone(),
                    transform,
                    flags,
                }),
                None => scene.skip(reference, Some(base_id), SkipReason::NoLightData),
            }
        }
        Base::NoModel(sig) => scene.skip(reference, Some(base_id), SkipReason::NoModel(*sig)),
        Base::Unresolved => scene.skip(reference, Some(base_id), SkipReason::UnresolvedBase),
        Base::Failed(msg) => scene.skip(reference, Some(base_id), SkipReason::Decode(msg.clone())),
    }
}

/// Why a reference produced no instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// The REFR has no `NAME`.
    NoBase,
    /// `NAME` does not resolve to any record in the load order.
    UnresolvedBase,
    /// The base record exists but has no world model (markers, sounds,
    /// decals...). Informational.
    NoModel(Signature),
    /// The `XESP` enable parent does not resolve; the instance is still
    /// emitted, without its enable-parent link.
    UnresolvedEnableParent,
    /// A LIGH base without `DATA`.
    NoLightData,
    /// A record failed to decode.
    Decode(String),
    /// An actor (`ACHR`) whose appearance could not be assembled.
    Actor(AppearanceError),
    /// A leveled item reference whose list gave nothing. Informational.
    NothingRolled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub reference: GlobalFormId,
    pub base: Option<GlobalFormId>,
    pub reason: SkipReason,
}

/// An assembled interior cell.
#[derive(Debug, Clone, PartialEq)]
pub struct CellScene {
    pub id: GlobalFormId,
    pub edid: String,
    pub lighting: Option<CellLighting>,
    /// `XCIM`, the grade of an interior.
    pub image_space: Option<crate::Grading>,
    /// The cell's water plane, if it has water.
    pub water: Option<crate::water::CellWater>,
    pub instances: Vec<Instance>,
    pub lights: Vec<LightInstance>,
    /// Placed NPCs (`ACHR`) with their appearance.
    pub actors: Vec<ActorInstance>,
    pub skipped: Vec<Skipped>,
}

impl CellScene {
    /// Nothing, under `id`.
    fn empty(id: GlobalFormId) -> CellScene {
        CellScene {
            id,
            edid: String::new(),
            lighting: None,
            image_space: None,
            water: None,
            instances: Vec::new(),
            lights: Vec::new(),
            actors: Vec::new(),
            skipped: Vec::new(),
        }
    }

    /// References whose base could not be found or decoded (as opposed to
    /// bases that simply have no model).
    pub fn problems(&self) -> impl Iterator<Item = &Skipped> {
        self.skipped
            .iter()
            .filter(|s| !matches!(s.reason, SkipReason::NoModel(_) | SkipReason::NothingRolled))
    }
}

/// Normalises a record model path: lowercase, `/` separators, `meshes/`
/// prefix.
pub fn normalize_model_path(raw: &str) -> String {
    let mut p: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c == '\\' {
                '/'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    while p.starts_with('/') {
        p.remove(0);
    }
    if !p.starts_with("meshes/") {
        p.insert_str(0, "meshes/");
    }
    p
}

/// Row-major rotation matrix for stored Euler angles (clockwise-positive,
/// `R = Rx(-x) * Ry(-y) * Rz(-z)`); see
/// [`sky_records::world::rotation_matrix`] for the exact convention.
pub fn rotation_matrix(rot: [f32; 3]) -> [[f32; 3]; 3] {
    sky_records::world::rotation_matrix(rot)
}

impl Transform {
    /// Orientation matrix, applied as `R * p`.
    pub fn rotation_matrix(&self) -> [[f32; 3]; 3] {
        rotation_matrix(self.rotation)
    }
}

/// What a base record contributes, cached per scene.
enum Base {
    /// Signature, model, record flags, alternate textures, water type
    /// (`ACTI` `WNAM`).
    Model(
        Signature,
        Arc<str>,
        u32,
        Option<Arc<[ShapeTextures]>>,
        Option<GlobalFormId>,
    ),
    Light {
        data: Option<LightData>,
        fade: f32,
        model: Option<Arc<str>>,
    },
    NoModel(Signature),
    Unresolved,
    Failed(String),
}

impl World<'_> {
    /// Assembles the interior cell named `edid` (case-insensitive).
    pub fn interior(&self, edid: &str) -> Result<CellScene> {
        let (cell_id, _) = self
            .cells
            .get(&edid.to_ascii_lowercase())
            .ok_or_else(|| Error::CellNotFound(edid.to_owned()))?;
        self.interior_cell(*cell_id)
    }

    /// Assembles the interior cell `cell_id` (also one without an
    /// EditorID, which [`World::interior`] cannot name).
    pub fn interior_cell(&self, cell_id: GlobalFormId) -> Result<CellScene> {
        let not_found = || Error::CellNotFound(format!("{cell_id:?}"));
        let cell_loc = self.records.get(&cell_id).copied().ok_or_else(not_found)?;
        let rec = self.record_at(cell_loc)?;
        if rec.signature() != Signature(*b"CELL") {
            return Err(not_found());
        }
        let body = RecordBody::new(&rec)?;
        let localized = self
            .plugins
            .get(cell_loc.plugin as usize)
            .is_some_and(|p| p.header().is_localized());
        let cell = Cell::decode(&body, localized)?;
        let template = cell
            .lighting_template
            .and_then(|t| self.order.resolve(cell_loc.plugin as usize, t.raw()).ok());
        let lighting = cell.lighting.map(|mut l| {
            self.inherit_lighting(&mut l, template);
            l
        });
        let lighting = lighting.map(|l| CellLighting {
            ambient: l.ambient,
            directional: l.directional,
            fog_near_color: l.fog_near_color,
            fog_near: l.fog_near,
            fog_far: l.fog_far,
            directional_rot_xy: l.directional_rot_xy,
            directional_rot_z: l.directional_rot_z,
            directional_fade: l.directional_fade,
            fog_clip_distance: l.fog_clip_distance,
            fog_power: l.fog_power,
            ambient_cube: l.ambient_cube,
            extra: l.extra,
            tail: l.tail.to_vec(),
        });

        let mut scene = CellScene {
            id: cell_id,
            edid: cell.edid.to_string(),
            lighting,
            image_space: cell
                .image_space
                .and_then(|i| self.order.resolve(cell_loc.plugin as usize, i.raw()).ok())
                .and_then(|i| self.grading(i)),
            water: self.cell_water(&cell, cell_loc.plugin as usize, None),
            instances: Vec::new(),
            lights: Vec::new(),
            actors: Vec::new(),
            skipped: Vec::new(),
        };

        let (refs, mut spans) = self.gather_refs(self.cell_children(cell_id))?;
        spans.sort_unstable();
        self.place_refs(&mut scene, refs, &spans)?;
        Ok(scene)
    }

    /// Fills `lighting`'s inherited fields from the `LGTM` `template`; a
    /// template that is missing or does not decode leaves the cell's own.
    fn inherit_lighting(
        &self,
        lighting: &mut sky_records::world::CellLighting<'_>,
        template: Option<GlobalFormId>,
    ) {
        let Some(&loc) = template.and_then(|t| self.records.get(&t)) else {
            return;
        };
        let Ok(rec) = self.record_at(loc) else {
            return;
        };
        if rec.signature() != Signature(*b"LGTM") {
            return;
        }
        if let Ok(body) = RecordBody::new(&rec)
            && let Ok(t) = LightingTemplate::decode(&body, false)
        {
            lighting.inherit(&t);
        }
    }

    /// Every placed reference (`REFR`, `ACHR`) of `cell` (interior or
    /// exterior), deleted ones included, in load order: those whose winning
    /// record lies in one of the cell's child groups, so a reference a
    /// later plugin moved to another cell is listed there.
    pub fn cell_refs(&self, cell: GlobalFormId) -> Result<Vec<GlobalFormId>> {
        let mut spans: Vec<Span> = Vec::new();
        let mut seen = HashSet::new();
        let mut refs = Vec::new();
        for g in self.cell_children(cell) {
            let group = self.group_at(g.loc)?;
            spans.push((
                g.loc.plugin,
                g.loc.offset,
                g.loc.offset + group.header.group_size,
            ));
            for r in group.records() {
                let r = r?;
                if !matches!(&r.signature().0, b"REFR" | b"ACHR") {
                    continue;
                }
                let id = self.order.resolve(g.loc.plugin as usize, r.form_id())?;
                if seen.insert(id) {
                    refs.push(id);
                }
            }
        }
        spans.sort_unstable();
        refs.retain(|id| self.records.get(id).is_some_and(|&l| in_spans(&spans, l)));
        Ok(refs)
    }

    /// The navigation meshes (`NAVM`) of `cell` (interior or exterior), in
    /// load order: those whose winning record lies in one of the cell's
    /// child groups.
    pub fn cell_navmeshes(&self, cell: GlobalFormId) -> Result<Vec<GlobalFormId>> {
        self.cell_records(cell, b"NAVM")
    }

    /// The placed projectiles (`PGRE`, the runes of the dungeons) of
    /// `cell`, as [`World::cell_navmeshes`] lists.
    pub fn cell_projectiles(&self, cell: GlobalFormId) -> Result<Vec<GlobalFormId>> {
        self.cell_records(cell, b"PGRE")
    }

    fn cell_records(&self, cell: GlobalFormId, signature: &[u8; 4]) -> Result<Vec<GlobalFormId>> {
        let mut spans: Vec<Span> = Vec::new();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for g in self.cell_children(cell) {
            let group = self.group_at(g.loc)?;
            spans.push((
                g.loc.plugin,
                g.loc.offset,
                g.loc.offset + group.header.group_size,
            ));
            for r in group.records() {
                let r = r?;
                if &r.signature().0 != signature {
                    continue;
                }
                let id = self.order.resolve(g.loc.plugin as usize, r.form_id())?;
                if seen.insert(id) {
                    out.push(id);
                }
            }
        }
        spans.sort_unstable();
        out.retain(|id| self.records.get(id).is_some_and(|&l| in_spans(&spans, l)));
        Ok(out)
    }

    /// The child groups of `cell` in every plugin.
    pub(crate) fn cell_children(&self, cell: GlobalFormId) -> &[crate::index::ChildGroup] {
        self.children.get(&cell).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Every reference id seen in `groups` (in load order, deduplicated),
    /// plus the byte ranges `(plugin, start, end)` of those groups.
    pub(crate) fn gather_refs(
        &self,
        groups: &[crate::index::ChildGroup],
    ) -> Result<(Vec<GlobalFormId>, Vec<Span>)> {
        let mut spans: Vec<(u32, u32, u32)> = Vec::new();
        let mut seen = HashSet::new();
        let mut refs = Vec::new();
        for g in groups {
            let group = self.group_at(g.loc)?;
            spans.push((
                g.loc.plugin,
                g.loc.offset,
                g.loc.offset + group.header.group_size,
            ));
            for r in group.records() {
                let r = r?;
                if !matches!(&r.signature().0, b"REFR" | b"ACHR") {
                    continue;
                }
                let id = self.order.resolve(g.loc.plugin as usize, r.form_id())?;
                if seen.insert(id) {
                    refs.push(id);
                }
            }
        }
        Ok((refs, spans))
    }

    /// Places every reference of `refs` whose winning record lies inside
    /// the sorted `spans` (a reference moved to another cell by a later
    /// plugin is placed there, not here).
    pub(crate) fn place_refs(
        &self,
        scene: &mut CellScene,
        refs: Vec<GlobalFormId>,
        spans: &[(u32, u32, u32)],
    ) -> Result<()> {
        let mut bases: IdMap<Base> = IdMap::default();
        for id in refs {
            let Some(&loc) = self.records.get(&id) else {
                continue;
            };
            if !in_spans(spans, loc) {
                continue;
            }
            let rec = self.record_at(loc)?;
            let actor = rec.signature() == Signature(*b"ACHR");
            if !(actor || rec.signature() == Signature(*b"REFR")) || rec.flags() & FLAG_DELETED != 0
            {
                continue;
            }
            let flags_raw = rec.flags();
            let body = match RecordBody::new(&rec) {
                Ok(b) => b,
                Err(e) => {
                    scene.skip(id, None, SkipReason::Decode(e.to_string()));
                    continue;
                }
            };
            let placed = match decode_placed(&body) {
                Ok(p) => p,
                Err(e) => {
                    scene.skip(id, None, SkipReason::Decode(e.to_string()));
                    continue;
                }
            };
            if actor {
                self.place_actor(scene, id, loc, flags_raw, &placed);
            } else {
                self.place(scene, &mut bases, id, loc, flags_raw, &placed);
            }
        }
        Ok(())
    }

    /// The one placed actor `reference`, assembled as its cell would
    /// (an actor a script moved away from it). None when it is not an
    /// `ACHR` or does not assemble.
    pub fn placed_actor(&self, reference: GlobalFormId) -> Option<crate::actors::ActorInstance> {
        let loc = *self.records.get(&reference)?;
        let span = (loc.plugin, loc.offset, loc.offset + 1);
        let mut scene = CellScene::empty(reference);
        self.place_refs(&mut scene, vec![reference], &[span]).ok()?;
        scene.actors.pop()
    }

    /// The one placed object `reference`, assembled as its cell would
    /// (one a save has away from the cells that list it). Empty when it is
    /// not a `REFR` or does not assemble.
    pub fn placed_object(&self, reference: GlobalFormId) -> CellScene {
        let mut scene = CellScene::empty(reference);
        if let Some(&loc) = self.records.get(&reference) {
            let span = (loc.plugin, loc.offset, loc.offset + 1);
            if self
                .place_refs(&mut scene, vec![reference], &[span])
                .is_err()
            {
                return CellScene::empty(reference);
            }
        }
        scene
    }

    fn place(
        &self,
        scene: &mut CellScene,
        bases: &mut IdMap<Base>,
        reference: GlobalFormId,
        loc: Loc,
        record_flags: u32,
        placed: &Placed<'_>,
    ) {
        let plugin = loc.plugin as usize;
        let Some(name) = placed.base.filter(|b| !b.is_null()) else {
            scene.skip(reference, None, SkipReason::NoBase);
            return;
        };
        let Ok(mut base_id) = self.order.resolve(plugin, name.raw()) else {
            scene.skip(reference, None, SkipReason::UnresolvedBase);
            return;
        };
        // A dummy stands for what its leveled list gives here.
        if placed.leveled_item.is_some()
            && let Some(roll) = self.placed_roll(reference)
        {
            match roll.item {
                Some(item) => base_id = item,
                None => {
                    scene.skip(reference, Some(base_id), SkipReason::NothingRolled);
                    return;
                }
            }
        }
        let base = bases
            .entry(base_id)
            .or_insert_with(|| self.load_base(base_id));
        let flags = self.ref_flags(scene, reference, base_id, plugin, record_flags, placed);
        let teleport = placed.teleport.and_then(|t| {
            let door = self.order.resolve(plugin, t.destination.raw()).ok()?;
            (door != GlobalFormId::NULL).then_some(DoorLink {
                door,
                position: t.position,
                rotation: t.rotation,
            })
        });
        let transform = placed_transform(placed);
        let emittance = placed
            .emittance
            .filter(|e| !e.is_null())
            .and_then(|e| self.order.resolve(plugin, e.raw()).ok());

        let at = BasePlace {
            reference,
            base_id,
            transform,
            flags,
            teleport,
            emittance,
            radius_offset: placed_float(placed, b"XRDS", 0),
            // `XLIG`: FOV offset, fade offset, ... (UESP, the REFR format).
            fade_offset: placed_float(placed, b"XLIG", 4).unwrap_or(0.0),
        };
        match base {
            // A trigger box: the reference is its own volume.
            Base::NoModel(sig) if let Some(model) = primitive_model(placed, *sig) => {
                scene.instances.push(Instance {
                    reference,
                    base: base_id,
                    base_type: *sig,
                    model: model.into(),
                    base_flags: 0,
                    transform,
                    flags,
                    teleport,
                    emittance,
                    alternate: None,
                    water_type: None,
                })
            }
            base => place_base(scene, base, at),
        }
    }

    /// The object `base` standing at `transform` as `reference`, which no
    /// record places (one made at play): what a cell's assembly would
    /// make of a `REFR` of it. Actors are not made here; a base with no
    /// model gives a skipped entry.
    pub fn base_scene(
        &self,
        reference: GlobalFormId,
        base: GlobalFormId,
        transform: Transform,
    ) -> CellScene {
        let mut scene = CellScene::empty(reference);
        let at = BasePlace {
            reference,
            base_id: base,
            transform,
            flags: RefFlags::default(),
            teleport: None,
            emittance: None,
            radius_offset: None,
            fade_offset: 0.0,
        };
        place_base(&mut scene, &self.load_base(base), at);
        scene
    }

    /// The model key and scale of the primitive volume (a trigger box)
    /// `reference` is by its record; None for any other reference.
    pub fn primitive_of(&self, reference: GlobalFormId) -> Option<(String, f32)> {
        let base = self
            .with_record(reference, |info, body| {
                let placed = decode_placed(body).ok()?;
                placed.primitive?;
                let base = placed.base.filter(|b| !b.is_null())?;
                let plugin = info.plugin;
                self.order.resolve(plugin, base.raw()).ok()
            })?
            .ok()??;
        let kind = self.with_record(base, |info, _| info.signature)?.ok()?;
        self.with_record(reference, |_, body| {
            let placed = decode_placed(body).ok()?;
            let model = primitive_model(&placed, kind)?;
            Some((model, placed.scale.unwrap_or(1.0)))
        })?
        .ok()?
    }

    /// Whether `reference` is a trigger box only the player enters: a
    /// primitive whose activator's interaction keyword (`KNAM`) is
    /// `PlayerKeyword` (`Skyrim.esm`, `0x99306`). The game's
    /// `Survival_HeatSourceTriggerScript.psc` says so of its own: "Player
    /// filtered by Interaction Keyword on Activator".
    // TODO(unverified): that the original does so for every such box. Those
    // of the masters are named or scripted for the player.
    pub fn player_only_trigger(&self, reference: GlobalFormId, base: GlobalFormId) -> bool {
        let wanted = GlobalFormId::new(0, PLAYER_KEYWORD);
        let keyword = self.with_record(base, |info, body| {
            let raw = sky_esp::Subrecords::new(body.data())
                .filter_map(std::result::Result::ok)
                .find(|s| s.signature.0 == *b"KNAM")
                .and_then(|s| s.data.try_into().ok())?;
            let plugin = info.plugin;
            self.order.resolve(plugin, u32::from_le_bytes(raw)).ok()
        });
        keyword.and_then(Result::ok).flatten() == Some(wanted)
            && self.primitive_of(reference).is_some()
    }

    /// Places an `ACHR`: its appearance is assembled from the records
    /// (see [`crate::actors`]).
    fn place_actor(
        &self,
        scene: &mut CellScene,
        reference: GlobalFormId,
        loc: Loc,
        record_flags: u32,
        placed: &Placed<'_>,
    ) {
        let plugin = loc.plugin as usize;
        let Some(name) = placed.base.filter(|b| !b.is_null()) else {
            scene.skip(reference, None, SkipReason::NoBase);
            return;
        };
        let Ok(base_id) = self.order.resolve(plugin, name.raw()) else {
            scene.skip(reference, None, SkipReason::UnresolvedBase);
            return;
        };
        let flags = RefFlags {
            starts_dead: record_flags & FLAG_STARTS_DEAD != 0,
            ..self.ref_flags(scene, reference, base_id, plugin, record_flags, placed)
        };
        let level = self.look_level(reference);
        match self.actor_appearance(base_id, reference) {
            Ok(a) => scene.actors.push(ActorInstance {
                level,
                reference,
                base: base_id,
                appearance: Arc::new(a),
                transform: placed_transform(placed),
                flags,
                ragdoll: placed.ragdoll.as_slice().into(),
            }),
            Err(e) => scene.skip(reference, Some(base_id), SkipReason::Actor(e)),
        }
    }

    /// Initially-disabled, persistent and enable-parent facts of a
    /// reference (an unresolved enable parent is reported and dropped).
    fn ref_flags(
        &self,
        scene: &mut CellScene,
        reference: GlobalFormId,
        base_id: GlobalFormId,
        plugin: usize,
        record_flags: u32,
        placed: &Placed<'_>,
    ) -> RefFlags {
        let enable_parent = match placed.enable_parent {
            None => None,
            Some(e) => match self.order.resolve(plugin, e.parent.raw()) {
                Ok(parent) => Some(EnableParent {
                    parent,
                    opposite_state: e.flags & XESP_OPPOSITE != 0,
                    raw_flags: e.flags,
                }),
                Err(_) => {
                    scene.skip(reference, Some(base_id), SkipReason::UnresolvedEnableParent);
                    None
                }
            },
        };
        RefFlags {
            initially_disabled: record_flags & FLAG_INITIALLY_DISABLED != 0,
            persistent: record_flags & FLAG_PERSISTENT != 0,
            enable_parent,
            starts_dead: false,
        }
    }

    fn load_base(&self, id: GlobalFormId) -> Base {
        let Some(&loc) = self.records.get(&id) else {
            return Base::Unresolved;
        };
        let rec = match self.record_at(loc) {
            Ok(r) => r,
            Err(e) => return Base::Failed(e.to_string()),
        };
        let sig = rec.signature();
        let body = match RecordBody::new(&rec) {
            Ok(b) => b,
            Err(e) => return Base::Failed(e.to_string()),
        };
        let model = match world_model(&body) {
            Ok(m) => m.map(|m| Arc::<str>::from(normalize_model_path(&m))),
            Err(e) => return Base::Failed(e.to_string()),
        };
        if sig == Signature(*b"LIGH") {
            let localized = false;
            return match Ligh::decode(&body, localized) {
                Ok(l) => Base::Light {
                    data: l.data,
                    fade: l.fade.unwrap_or(1.0),
                    model,
                },
                Err(e) => Base::Failed(e.to_string()),
            };
        }
        match model {
            Some(m) => {
                let water = if sig == Signature(*b"ACTI") {
                    self.activator_water(loc, &body)
                } else {
                    None
                };
                Base::Model(sig, m, rec.flags(), self.instance_alternates(id), water)
            }
            None => Base::NoModel(sig),
        }
    }
}

impl World<'_> {
    /// An activator's `WNAM` (water type), resolved from its record at
    /// `loc`; `None` when absent or null.
    fn activator_water(&self, loc: Loc, body: &RecordBody<'_>) -> Option<GlobalFormId> {
        let raw = sky_esp::Subrecords::new(body.data())
            .map_while(std::result::Result::ok)
            .find(|s| s.signature == Signature(*b"WNAM"))
            .and_then(|s| <[u8; 4]>::try_from(s.data).ok())
            .map(u32::from_le_bytes)
            .filter(|&r| r != 0)?;
        self.order.resolve(loc.plugin as usize, raw).ok()
    }

    /// The water type (`WNAM`) of base `id` when it is a water activator
    /// (see [`Instance::water_type`]).
    pub fn water_type_of(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        let loc = *self.records.get(&id)?;
        let rec = self.record_at(loc).ok()?;
        if rec.signature() != Signature(*b"ACTI") {
            return None;
        }
        let body = RecordBody::new(&rec).ok()?;
        self.activator_water(loc, &body)
    }
}

impl CellScene {
    fn skip(&mut self, reference: GlobalFormId, base: Option<GlobalFormId>, reason: SkipReason) {
        self.skipped.push(Skipped {
            reference,
            base,
            reason,
        });
    }
}

/// The float at byte `at` of the reference's `signature` subrecord.
fn placed_float(p: &Placed<'_>, signature: &[u8; 4], at: usize) -> Option<f32> {
    p.subrecords
        .iter()
        .find(|s| s.signature == Signature(*signature))
        .and_then(|s| s.data.get(at..at + 4))
        .and_then(|b| <[u8; 4]>::try_from(b).ok())
        .map(f32::from_le_bytes)
}

/// A group byte range `(plugin, start, end)`.
pub(crate) type Span = (u32, u32, u32);

/// Whether `loc` lies inside one of the sorted, non-overlapping `spans`
/// `(plugin, start, end)`. O(log groups).
pub(crate) fn in_spans(spans: &[(u32, u32, u32)], loc: Loc) -> bool {
    let i = spans.partition_point(|&(p, s, _)| (p, s) <= (loc.plugin, loc.offset));
    i > 0 && {
        let (p, s, e) = spans[i - 1];
        p == loc.plugin && (s..e).contains(&loc.offset)
    }
}

/// `L_TRIGGER` (its `COLL` `BNAM`).
const TRIGGER_LAYER: u32 = 12;

/// `PlayerKeyword`.
const PLAYER_KEYWORD: u32 = 0x9_9306;

/// The model key prefix of a primitive instance ([`Instance::is_primitive`]).
pub const PRIMITIVE_PREFIX: &str = "primitive:";

/// The model key of a box or sphere primitive reference (`XPRM` type 1 or
/// 2, with its `XTRI` layer): `primitive:box:hx,hy,hz:layer` or
/// `primitive:sphere:r:layer`, sizes in game units (read by
/// `sky_physics::collision::primitive_collision`). Portal boxes and other
/// types have none, nor has a primitive without a layer, unless it is an
/// activator's: that one is a trigger box on `L_TRIGGER` (the trigger boxes
/// that set the stages of the opening's ride carry no `XTRI`).
///
/// TODO(unverified): the layer the game gives such a box.
fn primitive_model(placed: &Placed<'_>, base_type: Signature) -> Option<String> {
    use sky_records::world::PrimitiveKind;
    let p = placed.primitive?;
    let layer = placed
        .collision_layer
        .or((&base_type.0 == b"ACTI").then_some(TRIGGER_LAYER))?;
    let [x, y, z] = p.half_extents;
    match p.kind {
        PrimitiveKind::Box => Some(format!("{PRIMITIVE_PREFIX}box:{x},{y},{z}:{layer}")),
        PrimitiveKind::Sphere => Some(format!("{PRIMITIVE_PREFIX}sphere:{x}:{layer}")),
        _ => None,
    }
}

/// Placement and scale of a reference as stored (identity without `DATA`).
fn placed_transform(placed: &Placed<'_>) -> Transform {
    let scale = placed.scale.unwrap_or(1.0);
    placed
        .placement
        .map(|p| Transform {
            position: p.position,
            rotation: p.rotation,
            scale,
        })
        .unwrap_or(Transform {
            scale,
            ..Transform::default()
        })
}

/// Decodes a `REFR` or an `ACHR` (same layout).
pub(crate) fn decode_placed<'a>(
    body: &'a RecordBody<'_>,
) -> std::result::Result<Placed<'a>, sky_records::DecodeError> {
    if body.signature == Signature(*b"ACHR") {
        Achr::decode(body, false).map(|a| a.0)
    } else {
        Refr::decode(body, false).map(|r| r.0)
    }
}
