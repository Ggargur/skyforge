//! Items lying in the world that no cell's records list where they are
//! ([`sky_runtime::LooseItem`]): what the player drops and what a script
//! makes with `PlaceAtMe`. The script host shows them as visitors of the
//! loaded cell they lie in, when it loads, when a save does and when one
//! appears.

use sky_runtime::{LooseItem, Runtime};

use crate::adapt::{CellRef, Draw};
use crate::pick::PickRole;

/// The potion a brewed potion or poison lies there as: the player's have
/// no record, so no model. TODO(unverified): which model the original
/// gives them.
const BREWED_AS: &str = "RestoreHealth01";

/// `item` as a reference of the cell it lies in, where the runtime has it.
pub(crate) fn cell_ref(rt: &Runtime, item: &LooseItem) -> CellRef {
    let world = rt.world();
    // An item enchanted at play lies there as its base.
    let mut record = rt.base_item(item.base);
    if rt.created_potion(record).is_some() {
        record = world
            .ids_with_signature(*b"ALCH")
            .into_iter()
            .find(|&id| world.edid_of(id).as_deref() == Some(BREWED_AS))
            .unwrap_or(record);
    }
    let placement = rt.placement(item.id);
    let draw = world
        .world_model_of(record)
        .zip(placement)
        .map(|(model, p)| Draw {
            model,
            transform: sky_world::Transform {
                position: p.position,
                rotation: p.angle,
                scale: 1.0,
            },
            actor: None,
            emittance: None,
            alternate: world
                .instance_alternates(record)
                .as_deref()
                .map(crate::adapt::alternate_textures),
            water: world.water_type_of(record),
        });
    CellRef {
        id: item.id,
        draw,
        light: None,
        enable_parent: None,
        initially_disabled: false,
        pick: PickRole::Activate,
        base: Some(item.base),
        teleport: None,
        door: false,
        level: None,
    }
}
