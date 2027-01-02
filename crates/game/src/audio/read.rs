//! What a cell sounds like and how an actor's feet sound, read from the
//! records off the main thread ([`Reader`]).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use glam::{Mat3, Vec3};
use sky_audio::ReverbParams;
use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_records::sound::RegionSound;
use sky_records::world::{Primitive, PrimitiveKind, rotation_matrix};
use sky_records::{
    Achr, Arma, Aspc, Cell, FormRef, Fstp, Fsts, Ipct, Ipds, Ltex, RecordBody, RecordView, Refr,
    Regn, Revb,
};
use sky_vfs::Vfs;
use sky_world::{PartKind, World};

use super::bank::{Answer, Ask, answer};
use super::objects::{BaseSounds, Names, all_named, read_base_sounds};

/// Record header flags of references that are not there.
const DELETED: u32 = 0x20;
const INITIALLY_DISABLED: u32 = 0x800;

/// A placed thing with a sound of its own: a sound marker (a reference to
/// a `SOUN`), or a movable static, activator or light whose `SNAM` names
/// one, or a door whose `BNAM` does. Only loops play from it.
#[derive(Debug, Clone, PartialEq)]
pub struct Emitter {
    pub reference: GlobalFormId,
    pub sound: GlobalFormId,
    pub position: Vec3,
    /// Disabled in its record: silent until a script enables it.
    pub off: bool,
}

/// The volume of a placed acoustic space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Volume {
    /// Half extents, in the reference's rotated frame.
    Box {
        half: Vec3,
        rotation: Mat3,
    },
    Sphere {
        radius: f32,
    },
}

/// A placed acoustic space: its ambient loop plays inside it.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceBox {
    pub reference: GlobalFormId,
    pub center: Vec3,
    pub volume: Volume,
    /// The space's ambient `SNDR`.
    pub ambient: Option<GlobalFormId>,
    /// The space's reverb.
    pub reverb: Option<ReverbParams>,
}

impl SpaceBox {
    pub fn contains(&self, p: Vec3) -> bool {
        let d = p - self.center;
        match self.volume {
            Volume::Box { half, rotation } => {
                let l = rotation.transpose() * d;
                l.x.abs() <= half.x && l.y.abs() <= half.y && l.z.abs() <= half.z
            }
            Volume::Sphere { radius } => d.length() <= radius,
        }
    }
}

/// A region sound, resolved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AmbientSound {
    pub sound: GlobalFormId,
    pub flags: u32,
    pub chance: f32,
}

/// The sounds of one cell.
#[derive(Debug, Clone, PartialEq)]
pub struct CellSounds {
    pub cell: GlobalFormId,
    pub emitters: Vec<Emitter>,
    pub spaces: Vec<SpaceBox>,
    /// The ambient `SNDR` of the cell's acoustic space (`XCAS`).
    pub ambient: Option<GlobalFormId>,
    /// The reverb of the cell's acoustic space.
    pub reverb: Option<ReverbParams>,
    /// The sounds of the regions the cell is in (`XCLR`), each with the
    /// weather classes it plays in.
    pub region_sounds: Vec<AmbientSound>,
    /// The cell's music (`XCMO`), else its highest priority region's.
    pub music: Option<GlobalFormId>,
}

fn resolver<'w>(
    world: &'w World<'_>,
    plugin: usize,
) -> impl Fn(FormRef) -> Option<GlobalFormId> + 'w {
    move |r: FormRef| {
        (!r.is_null())
            .then(|| world.load_order().resolve(plugin, r.raw()).ok())
            .flatten()
    }
}

/// Decodes the winning `V` of `id` and maps it with a resolver.
fn with<T>(
    world: &World<'_>,
    id: GlobalFormId,
    sig: &[u8; 4],
    f: impl FnOnce(&RecordBody<'_>, bool, &dyn Fn(FormRef) -> Option<GlobalFormId>, u32) -> Option<T>,
) -> Option<T> {
    world
        .with_record(id, |info, body| {
            if info.signature.0 != *sig {
                return None;
            }
            f(
                body,
                info.localized,
                &resolver(world, info.plugin),
                info.flags,
            )
        })?
        .ok()?
}

/// The volume of a placed acoustic space's primitive (`XPRM`): a box or
/// a sphere (half extents, stored at half the size xEdit shows).
fn primitive(p: &Primitive) -> Option<Volume> {
    let half = Vec3::from_array(p.half_extents);
    match p.kind {
        PrimitiveKind::Sphere => Some(Volume::Sphere { radius: half.x }),
        PrimitiveKind::Box => Some(Volume::Box {
            half,
            rotation: Mat3::IDENTITY,
        }),
        _ => None,
    }
}

/// What an acoustic space (`ASPC`) gives.
#[derive(Debug, Clone, Copy, Default)]
struct Space {
    ambient: Option<GlobalFormId>,
    /// The region whose sounds it uses (`RDAT`, "use sound from region",
    /// interiors only).
    region: Option<GlobalFormId>,
    reverb: Option<ReverbParams>,
}

fn aspc(world: &World<'_>, id: GlobalFormId) -> Option<Space> {
    let (ambient, region, reverb) = with(world, id, b"ASPC", |b, l, r, _| {
        let a = Aspc::decode(b, l).ok()?;
        Some((
            a.ambient.and_then(r),
            a.region.and_then(r),
            a.reverb.and_then(r),
        ))
    })?;
    Some(Space {
        ambient,
        region,
        reverb: reverb.and_then(|v| read_reverb(world, v)),
    })
}

/// A `REVB`'s parameters for the mixer.
pub fn read_reverb(world: &World<'_>, id: GlobalFormId) -> Option<ReverbParams> {
    with(world, id, b"REVB", |b, l, _, _| {
        Some(super::bank::reverb_params(&Revb::decode(b, l).ok()?.data?))
    })
}

/// Reads the sounds of `cell`: its placed sound markers and acoustic
/// spaces, its acoustic space, region sounds and music.
pub fn read_cell_sounds(world: &World<'_>, cell: GlobalFormId) -> CellSounds {
    let mut out = CellSounds {
        cell,
        emitters: Vec::new(),
        spaces: Vec::new(),
        ambient: None,
        reverb: None,
        region_sounds: Vec::new(),
        music: None,
    };
    let parts = with(world, cell, b"CELL", |b, l, r, _| {
        let c = Cell::decode(b, l).ok()?;
        Some((
            c.acoustic_space.and_then(r),
            c.music.and_then(r),
            c.regions.iter().filter_map(|x| r(*x)).collect::<Vec<_>>(),
        ))
    });
    let Some((space, music, regions)) = parts else {
        return out;
    };
    let space = space.and_then(|s| aspc(world, s)).unwrap_or_default();
    let space_region = space.region;
    out.ambient = space.ambient;
    out.reverb = space.reverb;
    out.music = music;
    let mut region_music: Option<(u8, GlobalFormId)> = None;
    // An interior's acoustic space may take its sounds from a region.
    let interior = matches!(world.cell_space(cell), Some(sky_world::CellSpace::Interior));
    let space_region = space_region.filter(|_| interior);
    for region in regions.into_iter().chain(space_region) {
        let Some(data) = with(world, region, b"REGN", |b, l, r, _| {
            let g = Regn::decode(b, l).ok()?;
            let d = g.sound()?;
            let sounds: Vec<(RegionSound, GlobalFormId)> = d
                .sounds
                .iter()
                .filter_map(|s| Some((*s, r(s.sound)?)))
                .collect();
            Some((d.priority, d.music.and_then(r), sounds))
        }) else {
            continue;
        };
        let (priority, music, sounds) = data;
        if let Some(m) = music
            && region_music.is_none_or(|(p, _)| priority > p)
        {
            region_music = Some((priority, m));
        }
        for (s, id) in sounds {
            out.region_sounds.push(AmbientSound {
                sound: id,
                flags: s.flags,
                chance: s.chance,
            });
        }
    }
    if out.music.is_none() {
        out.music = region_music.map(|m| m.1);
    }
    // Many references share a base: its record is read once.
    let mut loops: HashMap<GlobalFormId, Option<GlobalFormId>> = HashMap::new();
    for reference in world.cell_refs(cell).unwrap_or_default() {
        let placed = with(world, reference, b"REFR", |b, l, r, flags| {
            if flags & DELETED != 0 {
                return None;
            }
            let p = Refr::decode(b, l).ok()?.0;
            let base = p.base.and_then(r)?;
            let at = p.placement?;
            let xprm = p.primitive.as_ref().and_then(primitive);
            let off = flags & INITIALLY_DISABLED != 0;
            Some((base, at, p.scale.unwrap_or(1.0), xprm, off))
        });
        let Some((base, at, scale, xprm, off)) = placed else {
            continue;
        };
        let position = Vec3::from_array(at.position);
        match super::bank::signature(world, base) {
            Some(s) if &s == b"SOUN" => out.emitters.push(Emitter {
                reference,
                sound: base,
                position,
                off,
            }),
            Some(s) if matches!(&s, b"MSTT" | b"ACTI" | b"LIGH" | b"DOOR") => {
                let sound = *loops.entry(base).or_insert_with(|| base_loop(world, base));
                out.emitters.extend(sound.map(|sound| Emitter {
                    reference,
                    sound,
                    position,
                    off,
                }));
            }
            Some(s) if &s == b"ASPC" && !off => {
                let Some(volume) = xprm else { continue };
                let volume = match volume {
                    Volume::Box { half, .. } => Volume::Box {
                        half: half * scale,
                        rotation: Mat3::from_cols_array_2d(&rotation_matrix(at.rotation))
                            .transpose(),
                    },
                    Volume::Sphere { radius } => Volume::Sphere {
                        radius: radius * scale,
                    },
                };
                let space = aspc(world, base).unwrap_or_default();
                out.spaces.push(SpaceBox {
                    reference,
                    center: position,
                    volume,
                    ambient: space.ambient,
                    reverb: space.reverb,
                });
            }
            _ => {}
        }
    }
    out
}

/// The looping sound (`SNAM`) of an `MSTT`, `ACTI` or `LIGH` record (UESP
/// "Skyrim Mod:Mod File Format/MSTT", "/ACTI", "/LIGH"). UESP calls a
/// light's the "Holding Sound", the CK wiki ("Light") the object's sound:
/// that a placed one is heard is TODO(unverified). A `DOOR`'s loop is its
/// `BNAM` (UESP "/DOOR").
fn base_loop(world: &World<'_>, base: GlobalFormId) -> Option<GlobalFormId> {
    world
        .with_record(base, |info, body| {
            let sig: &[u8; 4] = match &info.signature.0 {
                b"DOOR" => b"BNAM",
                _ => b"SNAM",
            };
            let raw = Subrecords::new(body.data())
                .filter_map(Result::ok)
                .find(|s| &s.signature.0 == sig)?;
            let raw = u32::from_le_bytes(*raw.data.first_chunk::<4>()?);
            let id = world.load_order().resolve(info.plugin, raw).ok()?;
            (raw != 0).then_some(id)
        })?
        .ok()?
}

/// Footstep sets are split by gait (`FSTS` `XCNT`).
pub const GAITS: usize = 5;
pub const GAIT_WALK: usize = 0;
pub const GAIT_RUN: usize = 1;

/// The sounds of one footstep (`FSTP`): its impact data set's sound per
/// ground material (`MATT` -> `SNDR`), and the one for an unknown ground.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepSounds {
    pub impacts: Vec<(GlobalFormId, GlobalFormId)>,
    pub fallback: Option<GlobalFormId>,
}

impl StepSounds {
    /// The sound on the first material of `materials` (a material, then
    /// its parents) the set has one for, else the fallback.
    pub fn on(&self, materials: &[GlobalFormId]) -> Option<GlobalFormId> {
        materials
            .iter()
            .find_map(|m| self.impacts.iter().find(|i| i.0 == *m).map(|i| i.1))
            .or(self.fallback)
    }
}

/// What an actor's feet sound like: by lowercase `FSTP` tag, the sounds
/// for each gait (walk, run, sprint, sneak, swim).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FootSounds {
    pub set: Option<GlobalFormId>,
    pub tags: HashMap<String, [Option<Arc<StepSounds>>; GAITS]>,
}

impl FootSounds {
    /// The sounds for the foot event `event` at `gait`, else another
    /// gait's.
    pub fn step(&self, event: &str, gait: usize) -> Option<&StepSounds> {
        let by_gait = self.tags.get(&event.to_ascii_lowercase())?;
        by_gait
            .get(gait)
            .and_then(|s| s.as_deref())
            .or_else(|| by_gait.iter().flatten().next().map(|s| &**s))
    }

    /// The sound for `event` at `gait` on an unknown ground.
    pub fn sound(&self, event: &str, gait: usize) -> Option<GlobalFormId> {
        self.step(event, gait)?.fallback
    }
}

/// Impact data sets give a sound per material; on a ground whose
/// material is not known these are preferred by `MATT` editor id.
const EXTERIOR_MATERIALS: [&str; 2] = ["MaterialDirt", "MaterialGrass"];
const INTERIOR_MATERIALS: [&str; 2] = ["MaterialStone", "MaterialWood"];

fn edid(world: &World<'_>, id: GlobalFormId) -> Option<String> {
    world
        .with_record(id, |_, body| {
            let d = body.data();
            if d.get(0..4)? != b"EDID" {
                return None;
            }
            let n = usize::from(u16::from_le_bytes(d.get(4..6)?.try_into().ok()?));
            let s = d.get(6..6 + n)?;
            let s = s.strip_suffix(&[0]).unwrap_or(s);
            Some(String::from_utf8_lossy(s).into_owned())
        })?
        .ok()?
}

/// The sounds of an impact data set by material, and for the default
/// material.
fn impact_sounds(world: &World<'_>, ipds: GlobalFormId, interior: bool) -> Option<StepSounds> {
    let pairs = with(world, ipds, b"IPDS", |b, l, r, _| {
        let s = Ipds::decode(b, l).ok()?;
        Some(
            s.impacts
                .iter()
                .filter_map(|(m, i)| Some((r(*m)?, r(*i)?)))
                .collect::<Vec<_>>(),
        )
    })?;
    let prefer = if interior {
        INTERIOR_MATERIALS
    } else {
        EXTERIOR_MATERIALS
    };
    let names: Vec<Option<String>> = pairs.iter().map(|(m, _)| edid(world, *m)).collect();
    let pick = prefer
        .iter()
        .find_map(|want| {
            names
                .iter()
                .position(|n| n.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(want)))
        })
        .unwrap_or(0);
    let sound = |impact: GlobalFormId| {
        with(world, impact, b"IPCT", |b, l, r, _| {
            Ipct::decode(b, l).ok()?.sound.and_then(r)
        })
    };
    let mut out = StepSounds::default();
    for (m, i) in &pairs {
        if let Some(s) = sound(*i) {
            out.impacts.push((*m, s));
        }
    }
    out.fallback = pairs.get(pick).and_then(|p| sound(p.1));
    (out.fallback.is_some() || !out.impacts.is_empty()).then_some(out)
}

/// The footstep sounds of a footstep set (`FSTS`).
pub fn read_foot_sounds(world: &World<'_>, set: GlobalFormId, interior: bool) -> FootSounds {
    let mut out = FootSounds {
        set: Some(set),
        ..FootSounds::default()
    };
    let Some((counts, steps)) = with(world, set, b"FSTS", |b, l, r, _| {
        let s = Fsts::decode(b, l).ok()?;
        let steps: Vec<Option<GlobalFormId>> = s.footsteps.iter().map(|f| r(*f)).collect();
        Some((s.counts.unwrap_or([steps.len() as u32, 0, 0, 0, 0]), steps))
    }) else {
        return out;
    };
    let mut i = 0;
    for (gait, n) in counts.iter().enumerate() {
        for _ in 0..*n {
            let Some(Some(step)) = steps.get(i) else {
                i += 1;
                continue;
            };
            i += 1;
            let Some((tag, ipds)) = with(world, *step, b"FSTP", |b, l, r, _| {
                let p = Fstp::decode(b, l).ok()?;
                Some((p.tag?.to_ascii_lowercase(), p.impacts.and_then(r)?))
            }) else {
                continue;
            };
            if let Some(sounds) = impact_sounds(world, ipds, interior) {
                out.tags.entry(tag).or_default()[gait.min(GAITS - 1)] = Some(Arc::new(sounds));
            }
        }
    }
    out
}

/// The footstep set of a placed actor, or of an actor base (`NPC_`, as
/// the player's, whose reference the engine makes): its worn feet's
/// addon, else its skin's (the first addon with one).
pub fn actor_footstep_set(world: &World<'_>, actor: GlobalFormId) -> Option<GlobalFormId> {
    let base = match super::bank::signature(world, actor)? {
        [b'N', b'P', b'C', b'_'] => actor,
        _ => with(world, actor, b"ACHR", |b, l, r, _| {
            Achr::decode(b, l).ok()?.0.base.and_then(r)
        })?,
    };
    let look = world.actor_appearance(base, actor).ok()?;
    let set_of = |addon: GlobalFormId| {
        with(world, addon, b"ARMA", |b, l, r, _| {
            Arma::decode(b, l).ok()?.footstep_set.and_then(r)
        })
    };
    [PartKind::Worn, PartKind::Skin].iter().find_map(|kind| {
        look.parts
            .iter()
            .filter(|p| p.kind == *kind)
            .filter_map(|p| p.addon)
            .find_map(set_of)
    })
}

/// Points of a quadrant's texture grid on a side.
const QUAD_GRID: usize = 17;
/// Game units between texture grid points (a quadrant is 2048 wide).
const QUAD_SPACING: f32 = 128.0;
const QUAD_SIZE: f32 = 2048.0;

/// The material (`MATT`, from the land texture's `MNAM`) of the texture
/// that shows most at each point of a cell's landscape: four quadrants
/// of 17 x 17 points.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LandMaterials {
    /// `quadrant * 289 + row * 17 + col`; empty without a landscape.
    pub points: Vec<Option<GlobalFormId>>,
}

impl LandMaterials {
    /// The material at cell-local `(x, y)` (0 to 4096): the nearest
    /// point's.
    pub fn at(&self, x: f32, y: f32) -> Option<GlobalFormId> {
        if self.points.len() < 4 * QUAD_GRID * QUAD_GRID {
            return None;
        }
        let (qx, qy) = (usize::from(x >= QUAD_SIZE), usize::from(y >= QUAD_SIZE));
        let local = |v: f32, q: usize| {
            let p = ((v - q as f32 * QUAD_SIZE) / QUAD_SPACING).round();
            (p.max(0.0) as usize).min(QUAD_GRID - 1)
        };
        let (col, row) = (local(x, qx), local(y, qy));
        self.points[(qy * 2 + qx) * QUAD_GRID * QUAD_GRID + row * QUAD_GRID + col]
    }
}

/// The layer that shows most at a point: 0 is the base texture, `k` the
/// `k`th alpha layer, given the layers' opacities there bottom to top.
///
/// Later layers cover earlier ones by their opacity, so layer `k` shows by
/// its own opacity times the uncovered share of every layer above it (the
/// base by that share alone). Walked from the top with a running coverage
/// product, this is linear in the layer count: a LAND record can carry any
/// number of layers. Ties go to the lowest layer.
pub(crate) fn top_layer<I>(opacities: I) -> usize
where
    I: DoubleEndedIterator<Item = f32> + ExactSizeIterator,
{
    let mut k = opacities.len();
    let (mut best, mut best_w) = (0, f32::NEG_INFINITY);
    // The share of the current layer left uncovered by those above it.
    let mut uncovered = 1.0f32;
    for a in opacities.rev() {
        // Nothing below can show more than what is left uncovered.
        if uncovered < best_w {
            return best;
        }
        let a = if a.is_nan() { 0.0 } else { a.clamp(0.0, 1.0) };
        let w = a * uncovered;
        if w >= best_w {
            (best, best_w) = (k, w);
        }
        uncovered *= 1.0 - a;
        k -= 1;
    }
    if uncovered >= best_w { 0 } else { best }
}

/// The ground materials of exterior cell `(x, y)` of `worldspace`.
pub fn read_land_materials(
    world: &World<'_>,
    worldspace: GlobalFormId,
    x: i32,
    y: i32,
) -> LandMaterials {
    let Ok(Some(land)) = world.exterior_land(worldspace, x, y) else {
        return LandMaterials::default();
    };
    let mut matt: HashMap<GlobalFormId, Option<GlobalFormId>> = HashMap::new();
    let mut material = |ltex: Option<GlobalFormId>| {
        let ltex = ltex?;
        *matt.entry(ltex).or_insert_with(|| {
            with(world, ltex, b"LTEX", |b, l, r, _| {
                Ltex::decode(b, l).ok()?.material.and_then(r)
            })
        })
    };
    let mut points = Vec::with_capacity(4 * QUAD_GRID * QUAD_GRID);
    for q in &land.quadrants {
        let textures: Vec<Option<GlobalFormId>> = std::iter::once(q.base.ltex)
            .chain(q.layers.iter().map(|l| l.texture.ltex))
            .map(&mut material)
            .collect();
        for i in 0..QUAD_GRID * QUAD_GRID {
            let top = top_layer(
                q.layers
                    .iter()
                    .map(|l| l.opacity.get(i).copied().unwrap_or(0.0)),
            );
            points.push(textures[top]);
        }
    }
    LandMaterials { points }
}

/// A read for the [`Reader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Job {
    Cell(GlobalFormId),
    /// An actor's feet; `true` in an interior.
    Feet(GlobalFormId, bool),
    /// A sound bank record.
    Record(Ask),
    /// The ground materials of an exterior cell: worldspace, grid.
    Land(GlobalFormId, i32, i32),
    /// The sounds of a base object.
    Base(GlobalFormId),
    /// The sounds by editor id, for what animations name.
    Names,
}

/// An exterior cell: worldspace, grid.
pub type LandKey = (GlobalFormId, i32, i32);

#[derive(Debug, Clone)]
pub enum Done {
    Cell(Arc<CellSounds>),
    Feet(GlobalFormId, Arc<FootSounds>),
    Record(Answer),
    Land(LandKey, Arc<LandMaterials>),
    Base(GlobalFormId, Arc<BaseSounds>),
    Names(Arc<HashMap<String, GlobalFormId>>),
}

/// Reads cells and actors on a worker thread.
pub struct Reader {
    jobs: Sender<Job>,
    done: Receiver<Done>,
}

/// Reads one job against `world` (footstep sets are kept once read).
pub fn reading(world: Arc<World<'static>>) -> impl FnMut(Job) -> Done + Send + 'static {
    reading_with(world, None)
}

/// The same, with the files a base object's model is read from.
pub fn reading_with(
    world: Arc<World<'static>>,
    vfs: Option<Arc<Vfs>>,
) -> impl FnMut(Job) -> Done + Send + 'static {
    let mut names = Names::default();
    let mut sets: HashMap<(GlobalFormId, bool), Arc<FootSounds>> = HashMap::new();
    move |job| match job {
        Job::Names => Done::Names(Arc::new(all_named(&world))),
        Job::Base(b) => {
            let sounds = read_base_sounds(&world, vfs.as_deref(), &mut names, b);
            Done::Base(b, Arc::new(sounds))
        }
        Job::Cell(c) => Done::Cell(Arc::new(read_cell_sounds(&world, c))),
        Job::Record(ask) => Done::Record(answer(&world, ask)),
        Job::Land(ws, x, y) => {
            Done::Land((ws, x, y), Arc::new(read_land_materials(&world, ws, x, y)))
        }
        Job::Feet(a, interior) => {
            let sounds = match actor_footstep_set(&world, a) {
                Some(set) => sets
                    .entry((set, interior))
                    .or_insert_with(|| Arc::new(read_foot_sounds(&world, set, interior)))
                    .clone(),
                None => Arc::new(FootSounds::default()),
            };
            Done::Feet(a, sounds)
        }
    }
}

/// What a job reads as when its read failed: nothing there.
pub fn missing(job: Job) -> Done {
    match job {
        Job::Cell(cell) => Done::Cell(Arc::new(CellSounds {
            cell,
            emitters: Vec::new(),
            spaces: Vec::new(),
            ambient: None,
            reverb: None,
            region_sounds: Vec::new(),
            music: None,
        })),
        Job::Feet(a, _) => Done::Feet(a, Arc::new(FootSounds::default())),
        Job::Record(ask) => Done::Record(Answer::missing(ask)),
        Job::Land(ws, x, y) => Done::Land((ws, x, y), Arc::new(LandMaterials::default())),
        Job::Base(b) => Done::Base(b, Arc::new(BaseSounds::default())),
        Job::Names => Done::Names(Arc::default()),
    }
}

impl Reader {
    pub fn spawn(world: Arc<World<'static>>) -> Reader {
        Reader::spawn_with(reading(world))
    }

    /// A reader running `read` for each job; a read that panics answers
    /// [`missing`], so nothing waits on it forever.
    pub fn spawn_with(mut read: impl FnMut(Job) -> Done + Send + 'static) -> Reader {
        let (jobs, rx) = channel::<Job>();
        let (tx, done) = channel();
        std::thread::Builder::new()
            .name("audio-reads".into())
            .spawn(move || {
                for job in rx {
                    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(job)))
                        .unwrap_or_else(|_| missing(job));
                    if tx.send(out).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn the audio read thread");
        Reader { jobs, done }
    }

    /// Where jobs go (for the sound bank).
    pub fn sender(&self) -> Sender<Job> {
        self.jobs.clone()
    }

    pub fn ask(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    pub fn try_take(&self) -> Option<Done> {
        self.done.try_recv().ok()
    }

    /// Waits up to `timeout` for a read (tests).
    pub fn take_timeout(&self, timeout: std::time::Duration) -> Option<Done> {
        self.done.recv_timeout(timeout).ok()
    }
}
