//! The furniture and idle markers of a cell, read for the AI
//! ([`sky_ai::furniture`]): `FURN` references with the markers of their
//! model's `BSFurnitureMarkerNode`, and `IDLM` references (which have no
//! model to draw) with their idle time (`IDLT`) and their idles (`IDLA`,
//! `IDLF`; `marker_idles`).
//!
//! The `FURN` record narrows its model's markers ([`sky_records::Furn`]):
//! only the markers its `MNAM` flags are used, and each marker entry's
//! `NAM0` disables entry points (a chair against a table is entered from
//! its free side). Its keywords go with it: they choose the animation
//! (a counter lean marker is a "sit" marker, see [`crate::idles`]).
//!
//! Model markers are read from the NIF through a [`MarkerSource`]
//! ([`vfs_markers`] caches them by model path). This runs on the cell
//! reader's worker.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glam::Vec3;
use sky_ai::furniture::{Furniture, MarkerIdles, ModelMarker};
use sky_loadorder::GlobalFormId;
use sky_records::{Achr, Furn, RecordView, Refr};
use sky_vfs::Vfs;
use sky_world::{CellScene, World};

/// The furniture markers of a model (`meshes/...` path); empty when it
/// has none or cannot be read.
pub type MarkerSource = Arc<dyn Fn(&str) -> Arc<Vec<ModelMarker>> + Send + Sync>;

/// Models whose markers are kept: past it the cache starts over.
const MARKER_CACHE: usize = 1024;

/// Idles taken from one idle marker (vanilla's longest lists 10).
const MAX_MARKER_IDLES: usize = 64;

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

/// What a `FURN` record says of its model's markers: its keywords, the
/// markers it uses, and the entry points each one disables.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FurnitureRecord {
    pub keywords: Vec<GlobalFormId>,
    /// `MNAM`: bit `i` when marker `i` is used.
    pub flags: u32,
    /// Entry points disabled, by marker index.
    pub disabled: Vec<(usize, u16)>,
    /// Marker keywords (`FNMK`), by marker index.
    pub marker_keywords: Vec<(usize, GlobalFormId)>,
}

impl FurnitureRecord {
    /// Reads the `FURN` `base`; None when it is not one.
    pub fn read(world: &World<'_>, base: GlobalFormId) -> Option<FurnitureRecord> {
        world
            .with_record(base, |info, body| {
                if &info.signature.0 != b"FURN" {
                    return None;
                }
                let f = Furn::decode(body, false).ok()?;
                let order = world.load_order();
                Some(FurnitureRecord {
                    keywords: f
                        .keywords
                        .forms
                        .iter()
                        .filter_map(|k| order.resolve(info.plugin, k.raw()).ok())
                        .collect(),
                    flags: f.flags,
                    marker_keywords: f
                        .markers
                        .iter()
                        .filter_map(|m| {
                            let k = order.resolve(info.plugin, m.keyword?.raw()).ok()?;
                            Some((usize::try_from(m.index).ok()?, k))
                        })
                        .collect(),
                    disabled: f
                        .markers
                        .iter()
                        .filter_map(|m| Some((usize::try_from(m.index).ok()?, m.disabled)))
                        .collect(),
                })
            })?
            .ok()
            .flatten()
    }

    /// The keyword of each marker [`FurnitureRecord::markers`] keeps of a
    /// model with `count` markers, in order.
    pub fn kept_keywords(&self, count: usize) -> impl Iterator<Item = Option<GlobalFormId>> + '_ {
        (0..count).filter(|&i| self.uses(i)).map(|i| {
            self.marker_keywords
                .iter()
                .find(|(k, _)| *k == i)
                .map(|&(_, k)| k)
        })
    }

    fn uses(&self, i: usize) -> bool {
        i >= 24 || self.flags & (1 << i) != 0
    }

    /// The model's markers as this furniture uses them: those `MNAM`
    /// leaves out are dropped, and each keeps the entry points its marker
    /// entry does not disable (all of its model's when it would keep
    /// none).
    pub fn markers(&self, model: &[ModelMarker]) -> Vec<ModelMarker> {
        model
            .iter()
            .enumerate()
            .filter(|(i, _)| self.uses(*i))
            .map(|(i, m)| {
                let off = self
                    .disabled
                    .iter()
                    .filter(|(k, _)| *k == i)
                    .fold(0, |a, (_, d)| a | d);
                let bits = m.entry_bits & !off;
                ModelMarker {
                    entry_bits: if bits == 0 { m.entry_bits } else { bits },
                    ..*m
                }
            })
            .collect()
    }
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
        let model = markers(&i.model);
        if model.is_empty() {
            continue;
        }
        let record = FurnitureRecord::read(world, i.base);
        let m = match &record {
            Some(r) => r.markers(&model),
            None => model.to_vec(),
        };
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
        if let Some(r) = &record {
            for (marker, k) in f.markers.iter_mut().zip(r.kept_keywords(model.len())) {
                marker.keyword = k;
            }
        }
        f.bedroll = i.model.contains("bedroll");
        f.perch = record
            .as_ref()
            .is_some_and(|r| r.flags & crate::objects::IS_PERCH != 0);
        f.keywords = record.map(|r| r.keywords).unwrap_or_default();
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
        let mut marker = Furniture::idle_marker(s.reference, at, rotation, wait);
        marker.list = marker_idles(world, base);
        out.push(marker);
    }
    out
}

/// The idle list of the `IDLM` `base`.
fn marker_idles(world: &World<'_>, base: GlobalFormId) -> Option<MarkerIdles> {
    let flags = subrecord(world, base, b"IDLF").and_then(|d| d.first().copied())?;
    let raw = subrecord(world, base, b"IDLA")?;
    let order = world.load_order();
    let idles = world.with_record(base, |info, _| {
        raw.as_chunks::<4>()
            .0
            .iter()
            .take(MAX_MARKER_IDLES)
            .map(|c| u32::from_le_bytes(*c))
            .filter(|&id| id != 0)
            .filter_map(|id| order.resolve(info.plugin, id).ok())
            .collect()
    })?;
    Some(MarkerIdles {
        idles: idles.ok()?,
        sequence: flags & 0x01 != 0,
        once: flags & 0x04 != 0,
        ignored_by_sandbox: flags & 0x10 != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(x: f32, entry_bits: u16) -> ModelMarker {
        ModelMarker {
            offset: Vec3::new(x, 0.0, 34.0),
            heading: 0.0,
            animation_type: 1,
            entry_bits,
        }
    }

    /// `CommonChair02L`: the chair model can be entered from the front,
    /// left and right; the record disables all but the left.
    /// `NobleBench01` placed against a wall uses one of its two seats.
    #[test]
    fn the_record_narrows_the_models_markers() {
        let chair = FurnitureRecord {
            keywords: Vec::new(),
            flags: 0x4000_0001,
            disabled: vec![(0, 0x07)],
            marker_keywords: Vec::new(),
        };
        assert_eq!(chair.markers(&[marker(0.0, 0x0D)]), vec![marker(0.0, 0x08)]);
        let bench = FurnitureRecord {
            keywords: Vec::new(),
            flags: 0x2,
            disabled: Vec::new(),
            marker_keywords: Vec::new(),
        };
        let model = [marker(-48.0, 3), marker(48.0, 3)];
        assert_eq!(bench.markers(&model), vec![marker(48.0, 3)]);
        // Every entry disabled: the model's stay.
        let shut = FurnitureRecord {
            keywords: Vec::new(),
            flags: 1,
            disabled: vec![(0, 0x1F)],
            marker_keywords: Vec::new(),
        };
        assert_eq!(shut.markers(&[marker(0.0, 2)]), vec![marker(0.0, 2)]);
    }
}
