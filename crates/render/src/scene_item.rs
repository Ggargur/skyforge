//! The chosen item of the item menus ([`crate::item_view`]): one model of
//! the scene's own, drawn in a view of its own and nowhere else.

use std::sync::Arc;

use sky_vfs::normalize_path;

use super::Scene;
use crate::alternate::AlternateTextures;
use crate::batch::{DrawItem, FramePlan};
use crate::mesh::Aabb;
use crate::model::{InvMarker, Model};

/// What [`Scene::set_item_view`] was last asked for.
pub(super) struct ItemShown {
    /// As asked, to tell a change without normalising each frame.
    asked: String,
    alternate: Option<Arc<AlternateTextures>>,
    pub(super) key: String,
    pub(super) variant: Option<Arc<str>>,
}

/// What the item view needs of a resident model: the box of what it draws
/// and its marker.
pub(super) type ItemPose = (Aabb, Option<InvMarker>);

/// Which of a model's shapes the item view shows, from each one's
/// [`crate::model::ModelShape::scabbard`]: a weapon without its scabbard.
/// A model that is nothing else is shown whole.
fn shown(scabbard: impl Iterator<Item = bool> + Clone) -> impl Fn(bool) -> bool {
    let all = scabbard.clone().all(|s| s);
    move |s| all || !s
}

/// The pose of `model`; None when it draws nothing. The box leaves out the
/// shapes the view does not draw (collision, markers, the scabbard).
pub(super) fn pose_of(model: &Model) -> Option<ItemPose> {
    let shows = shown(model.shapes.iter().map(|s| s.scabbard));
    let bounds = model
        .shapes
        .iter()
        .filter(|s| shows(s.scabbard))
        .filter_map(|s| Some(s.mesh.bounds?.transformed(&s.mesh.transform)))
        .reduce(|a, b| a.union(&b))?;
    Some((bounds, model.inv_marker))
}

impl Scene {
    /// Shows `item` (a model and the alternate textures of its base) as
    /// the item menus' chosen one, or nothing. Cheap when it is what is
    /// shown already.
    pub fn set_item_view(&mut self, item: Option<(&str, Option<&Arc<AlternateTextures>>)>) {
        let same = match (&self.item, item) {
            (Some(s), Some((model, alternate))) => {
                s.asked == model
                    && s.alternate.as_ref().map(Arc::as_ptr) == alternate.map(Arc::as_ptr)
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.residency_due = true;
        self.item = item.map(|(model, alternate)| {
            let key = normalize_path(model);
            self.models.request(&key);
            let variant = alternate.filter(|a| !a.sets.is_empty()).map(|a| {
                let v: Arc<str> = Arc::from(a.variant_key(&key));
                self.instance_variants
                    .entry(Arc::clone(&v))
                    .or_insert_with(|| (key.clone(), Arc::clone(a)));
                self.variants_dirty = true;
                v
            });
            ItemShown {
                asked: model.to_owned(),
                alternate: alternate.cloned(),
                key,
                variant,
            }
        });
    }

    /// The model the item view shows, once it is there to draw.
    pub fn item_view(&self) -> Option<&str> {
        let s = self.item.as_ref()?;
        (!self.item_draws().is_empty()).then_some(s.key.as_str())
    }

    /// The draws of the chosen item, in the item view's space; none while
    /// it loads, or when it does not load.
    fn item_draws(&self) -> Vec<DrawItem> {
        let Some(s) = &self.item else {
            return Vec::new();
        };
        let shapes = match &s.variant {
            Some(v) => self.variants.get(v.as_ref()).map(|v| &v.shapes),
            None => self.resident.get(&s.key),
        };
        let place = self
            .item_poses
            .get(&s.key)
            .and_then(|&(b, m)| crate::item_view::transform(b, m));
        let (Some(shapes), Some(place)) = (shapes, place) else {
            return Vec::new();
        };
        let shows = shown(shapes.iter().map(|s| s.scabbard));
        shapes
            .iter()
            .filter(|s| shows(s.scabbard))
            .map(|shape| DrawItem {
                mesh: shape.mesh,
                material: shape.material,
                transform: place * shape.local,
                blended: shape.blended,
                center: place.transform_point3(shape.center),
                no_sort: shape.no_sort,
                emittance: None,
                water: None,
            })
            .collect()
    }

    /// Adds the item view to `plan`.
    pub(super) fn plan_item(&self, plan: &mut FramePlan) {
        if self.item.is_some() {
            plan.add_item(&self.item_draws());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::Material;

    fn quad(at: f32) -> (sky_nif::Mesh, Material) {
        let mesh = sky_nif::Mesh {
            positions: vec![[at, 0.0, 0.0], [at + 1.0, 0.0, 0.0], [at, 0.0, 1.0]],
            indices: vec![0, 1, 2],
            ..sky_nif::Mesh::default()
        };
        (mesh, Material::default())
    }

    #[test]
    fn a_weapon_is_posed_without_its_scabbard() {
        let mut model = Model::from_meshes([quad(0.0), quad(50.0)]).expect("model");
        model.shapes[1].scabbard = true;
        let (bounds, _) = pose_of(&model).expect("a pose");
        assert!(bounds.max.x <= 1.0, "{}", bounds.max);
        let shows = shown([false, true].into_iter());
        assert!(shows(false) && !shows(true));
        // Nothing but a scabbard: that is what there is to see.
        model.shapes[0].scabbard = true;
        let (bounds, _) = pose_of(&model).expect("a pose");
        assert!(bounds.max.x > 50.0, "{}", bounds.max);
    }
}
