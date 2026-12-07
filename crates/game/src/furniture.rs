//! The furniture and idle markers of a cell, read for the AI
//! ([`sky_ai::furniture`]): `FURN` references with the markers of their
//! model's `BSFurnitureMarkerNode`, and `IDLM` references (which have no
//! model to draw) with their idle time (`IDLT`).
//!
//! Model markers are read from the NIF through a [`MarkerSource`]
//! ([`vfs_markers`] caches them by model path). This runs on the cell
//! reader's worker.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glam::Vec3;
use sky_ai::furniture::{Furniture, MarkerUse, ModelMarker, Side};
use sky_loadorder::GlobalFormId;
use sky_records::{Achr, RecordView, Refr};
use sky_vfs::Vfs;
use sky_world::{CellScene, World};

/// The furniture markers of a model (`meshes/...` path); empty when it
/// has none or cannot be read.
pub type MarkerSource = Arc<dyn Fn(&str) -> Arc<Vec<ModelMarker>> + Send + Sync>;

/// Models whose markers are kept: past it the cache starts over.
const MARKER_CACHE: usize = 1024;

/// The furniture poses an actor's animation lists
/// ([`sky_render::actor::ActorAnimation::poses`]), in [`PoseClip`] order:
/// looping clips of `Skyrim - Animations.bsa` (the sit loop has male and
/// female versions).
pub fn pose_clips(female: bool) -> Vec<String> {
    let dir = "meshes/actors/character/animations";
    let sex = if female { "female" } else { "male" };
    vec![
        format!("{dir}/{sex}/chair_idlebasevar1.hkx"),
        format!("{dir}/bed_leftsleep.hkx"),
        format!("{dir}/bed_rightsleep.hkx"),
        format!("{dir}/bedroll_leftsleep.hkx"),
        format!("{dir}/bedroll_rightsleep.hkx"),
        format!("{dir}/bedroll_frontsleep.hkx"),
        format!("{dir}/wall_idlebackloop.hkx"),
    ]
}

/// Indices into [`pose_clips`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PoseClip {
    Sit,
    BedLeft,
    BedRight,
    BedrollLeft,
    BedrollRight,
    BedrollFront,
    Lean,
}

impl PoseClip {
    /// The clip for an actor using a marker of `kind` entered from
    /// `side` (`bedroll`: the furniture is a bedroll). None for standing
    /// at an idle marker (the idle plays).
    pub fn of(kind: MarkerUse, side: Side, bedroll: bool) -> Option<PoseClip> {
        Some(match (kind, bedroll, side) {
            (MarkerUse::Sit, ..) => PoseClip::Sit,
            (MarkerUse::Lean, ..) => PoseClip::Lean,
            (MarkerUse::Stand, ..) => return None,
            (MarkerUse::Sleep, false, Side::Right) => PoseClip::BedRight,
            (MarkerUse::Sleep, false, _) => PoseClip::BedLeft,
            (MarkerUse::Sleep, true, Side::Right) => PoseClip::BedrollRight,
            (MarkerUse::Sleep, true, Side::Left) => PoseClip::BedrollLeft,
            (MarkerUse::Sleep, true, _) => PoseClip::BedrollFront,
        })
    }
}

/// The furniture markers of a parsed NIF (every `BSFurnitureMarkerNode`).
pub fn nif_markers(nif: &sky_nif::Nif) -> Vec<ModelMarker> {
    nif.blocks()
        .iter()
        .filter_map(|b| match b {
            sky_nif::Block::ExtraData(e) => match &e.value {
                sky_nif::ExtraValue::Furniture(list) => Some(list),
                _ => None,
            },
            _ => None,
        })
        .flatten()
        .map(|p| ModelMarker {
            offset: Vec3::from(p.offset),
            heading: p.heading,
            animation_type: p.animation_type,
            entry_bits: p.entry_properties,
        })
        .collect()
}

/// Markers read from `vfs`, cached by model.
pub fn vfs_markers(vfs: Arc<Vfs>) -> MarkerSource {
    let cache: Mutex<HashMap<String, Arc<Vec<ModelMarker>>>> = Mutex::new(HashMap::new());
    Arc::new(move |model: &str| {
        if let Ok(c) = cache.lock()
            && let Some(m) = c.get(model)
        {
            return Arc::clone(m);
        }
        let markers = Arc::new(
            vfs.read(model)
                .ok()
                .and_then(|b| sky_nif::Nif::parse(&b).ok())
                .map(|n| nif_markers(&n))
                .unwrap_or_default(),
        );
        if let Ok(mut c) = cache.lock() {
            if c.len() >= MARKER_CACHE {
                c.clear();
            }
            c.insert(model.to_owned(), Arc::clone(&markers));
        }
        markers
    })
}

/// A subrecord of a record's body.
fn subrecord(world: &World<'_>, id: GlobalFormId, sig: &[u8; 4]) -> Option<Vec<u8>> {
    let rec = world.record(id)?.ok()?;
    let subs = rec.subrecords().ok()?;
    subs.filter_map(Result::ok)
        .find(|s| &s.signature.0 == sig)
        .map(|s| s.data.to_vec())
}

/// Where a reference is placed: position and stored rotation.
fn placement(world: &World<'_>, id: GlobalFormId) -> Option<(Vec3, [f32; 3])> {
    world
        .with_record(id, |info, body| {
            let p = match &info.signature.0 {
                b"REFR" => Refr::decode(body, false).ok()?.0,
                b"ACHR" => Achr::decode(body, false).ok()?.0,
                _ => return None,
            };
            let pl = p.placement?;
            Some((Vec3::from(pl.position), pl.rotation))
        })?
        .ok()
        .flatten()
}

/// The furniture of `scene` (see the module docs). References that start
/// disabled are left out.
pub fn cell_furniture(
    world: &World<'_>,
    scene: &CellScene,
    markers: &MarkerSource,
) -> Vec<Furniture> {
    let mut out = Vec::new();
    for i in &scene.instances {
        if &i.base_type.0 != b"FURN" || i.flags.initially_disabled {
            continue;
        }
        let m = markers(&i.model);
        if m.is_empty() {
            continue;
        }
        let mut f = Furniture::place(
            i.reference,
            Vec3::from(i.transform.position),
            i.transform.rotation,
            i.transform.scale,
            &m,
        );
        if f.markers.is_empty() {
            continue;
        }
        f.bedroll = i.model.contains("bedroll");
        out.push(f);
    }
    for s in &scene.skipped {
        if !matches!(s.reason, sky_world::SkipReason::NoModel(sig) if &sig.0 == b"IDLM") {
            continue;
        }
        let Some(base) = s.base else { continue };
        let Some((at, rotation)) = placement(world, s.reference) else {
            continue;
        };
        let wait = subrecord(world, base, b"IDLT")
            .and_then(|d| Some(f32::from_le_bytes(d.get(..4)?.try_into().ok()?)))
            .filter(|w| w.is_finite() && *w >= 0.0)
            .unwrap_or(0.0);
        out.push(Furniture::idle_marker(s.reference, at, rotation, wait));
    }
    out
}
