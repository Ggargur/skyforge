//! What lies in the world that no cell's records list where it is
//! ([`sky_runtime::LooseItem`]): what the player drops and what scripts
//! and quests make (`PlaceAtMe`) but actors. The script host shows them
//! as visitors of the loaded cell they lie in, when it loads, when a save
//! does and when one appears. An item is drawn as its world model;
//! anything else as a cell would assemble a reference of its base (model,
//! texture swap, light, crosshair role). A base has no trigger volume
//! (`XPRM` is a reference's), and explosions, hazards and projectiles are
//! not drawn as objects.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use sky_loadorder::GlobalFormId;
use sky_runtime::{LooseItem, Runtime};
use sky_world::World;

use crate::adapt::{CellRef, Draw};
use crate::pick::PickRole;

/// The potion a brewed potion or poison lies there as: the player's have
/// no record, so no model and no sounds. TODO(unverified): which the
/// original gives them.
const BREWED_AS: &str = "RestoreHealth01";

/// The bases that are no object to stand in the world: an explosion goes
/// off ([`sky_runtime::Runtime::take_blasts`]); the port runs no placed
/// hazard or projectile.
const NOT_OBJECTS: [&[u8; 4]; 3] = [b"EXPL", b"HAZD", b"PROJ"];

/// The `ALCH` a brewed potion lies there as, looked up once per world.
fn brewed_as(rt: &Runtime) -> Option<GlobalFormId> {
    static FOUND: Mutex<Option<(Weak<World<'static>>, Option<GlobalFormId>)>> = Mutex::new(None);
    let world = rt.world();
    let mut found = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((w, id)) = &*found
        && w.ptr_eq(&Arc::downgrade(&world))
    {
        return *id;
    }
    let id = world
        .ids_with_signature(*b"ALCH")
        .into_iter()
        .find(|&id| world.edid_of(id).as_deref() == Some(BREWED_AS));
    *found = Some((Arc::downgrade(&world), id));
    id
}

/// The record that stands for the item `form`: itself, the base of one
/// enchanted at play, a potion for a brewed one.
pub(crate) fn record_of(rt: &Runtime, form: GlobalFormId) -> GlobalFormId {
    let record = rt.base_item(form);
    if rt.created_potion(record).is_some() {
        return brewed_as(rt).unwrap_or(record);
    }
    record
}

/// `item` as a reference of the cell it lies in, where the runtime has it.
pub(crate) fn cell_ref(rt: &Runtime, item: &LooseItem) -> CellRef {
    let world = rt.world();
    // An item enchanted at play lies there as its base.
    let record = record_of(rt, item.base);
    let placement = rt.placement(item.id);
    let transform = placement.map(|p| sky_world::Transform {
        position: p.position,
        rotation: p.angle,
        scale: rt.scale_of(item.id).unwrap_or(1.0),
    });
    // A trigger box a script moved: its volume is the reference's own.
    if let Some((model, scale)) = world.primitive_of(item.id) {
        let draw = transform.map(|t| Draw {
            model,
            transform: sky_world::Transform { scale, ..t },
            actor: None,
            emittance: None,
            alternate: None,
            water: None,
            still: false,
        });
        return CellRef {
            draw,
            pick: PickRole::Ignore,
            ..bare(item)
        };
    }
    if world.item_info(record).is_none() {
        return object_ref(rt, item, transform);
    }
    let draw = world
        .world_model_of(record)
        .zip(transform)
        .map(|(model, transform)| Draw {
            model,
            transform,
            actor: None,
            emittance: None,
            alternate: world
                .instance_alternates(record)
                .as_deref()
                .map(crate::adapt::alternate_textures),
            water: world.water_type_of(record),
            still: false,
        });
    CellRef { draw, ..bare(item) }
}

/// What has nothing to draw but takes scripts.
fn bare(item: &LooseItem) -> CellRef {
    CellRef {
        id: item.id,
        draw: None,
        light: None,
        enable_parent: None,
        initially_disabled: false,
        pick: PickRole::Activate,
        base: Some(item.base),
        teleport: None,
        door: false,
        activator: false,
        bench: false,
        object: None,
        level: None,
    }
}

/// [`cell_ref`] of something that is no item.
fn object_ref(rt: &Runtime, item: &LooseItem, at: Option<sky_world::Transform>) -> CellRef {
    let world = rt.world();
    let kind = world
        .with_record(item.base, |info, _| info.signature.0)
        .and_then(Result::ok);
    if kind.is_none_or(|k| NOT_OBJECTS.contains(&&k)) {
        return bare(item);
    }
    let Some(at) = at else {
        return bare(item);
    };
    let scene = world.base_scene(item.id, item.base, at);
    let mut refs = crate::adapt::cell_refs(&scene, &[item.id]);
    crate::names::set_pick_roles(&world, &mut refs);
    refs.pop().unwrap_or_else(|| bare(item))
}
