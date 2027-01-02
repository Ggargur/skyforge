//! Where streamed cells and the script host put what they show.
//!
//! [`SceneSink`] is the part of [`sky_render::Scene`] that streaming uses;
//! [`RecordingScene`] implements it without a GPU, for tests and for
//! headless runs.

use sky_render::body::ActorWound;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::{Mat4, Vec3};
use sky_render::LeafPose;
use sky_render::terrain::TerrainMesh;
use sky_render::{
    Aabb, BonePose, ClipMix, CloseUp, FaceExpression, GrassMesh, HeadLook, Instance, Model,
    NodePoses, PickMesh, Playing, PrecipitationFrame, Renderer, Scene, SkyFrame, TextureUpload,
    WaterPlane, WaterStyle,
};

use sky_render::lod::{Grid, LodMesh};

use crate::item_menus::ItemModel;
use crate::lod::LodSink;

/// What the scene has loaded and how much is still on its way: the
/// numbers the game logs and waits on (a grid is "resident" once nothing
/// it draws is pending). All zeros, meaning nothing pending, for a sink
/// that loads nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadStats {
    /// Drawn models and textures not on the GPU yet.
    pub drawn_pending: usize,
    pub models_resident: usize,
    pub textures_resident: usize,
    /// Models and textures that failed to load.
    pub failed: usize,
    /// Landscape meshes still being uploaded.
    pub terrain_pending: usize,
}

/// Instances, landscape and water of the world being shown.
pub trait SceneSink {
    fn add_instances(&mut self, instances: Vec<Instance>);
    /// Keeps only the instances `keep` accepts (model path, transform).
    fn retain_instances(&mut self, keep: &mut dyn FnMut(&str, &Mat4) -> bool);
    fn add_terrain(&mut self, key: u64, mesh: TerrainMesh);
    fn remove_terrain(&mut self, key: u64);
    fn add_water(&mut self, key: u64, plane: WaterPlane);
    fn remove_water(&mut self, key: u64);
    /// Draws a cell's landscape grass under `key`. Nothing by default.
    fn add_grass(&mut self, _key: u64, _grass: GrassMesh) {}
    /// Stops drawing the grass under `key`.
    fn remove_grass(&mut self, _key: u64) {}
    /// The box of what is shown, where it is known.
    fn bounds(&self) -> Option<Aabb> {
        None
    }
    /// Local bounds of a model, once known.
    fn model_bounds(&self, model: &str) -> Option<Aabb>;
    /// Where the ray `origin + t * dir` first crosses a triangle of `model`
    /// placed at `xf`; `None` when it misses or the model's triangles are
    /// not known (yet).
    fn ray_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32>;
    /// Where the ray crosses the hidden shapes of a `model` that has no
    /// other triangle to meet.
    fn hidden_hit(&self, _model: &str, _xf: &Mat4, _origin: Vec3, _dir: Vec3) -> Option<f32> {
        None
    }
    /// [`SceneSink::ray_hit`], with the normal of the triangle met, turned
    /// toward the ray's origin: for what is to stay on the surface, so
    /// `None` on a model that swings open (a door).
    fn surface_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<(f32, Vec3)>;
    /// Whether [`SceneSink::ray_hit`] knows `model`'s triangles (so a
    /// `None` from it is a miss).
    fn has_triangles(&self, model: &str) -> bool;
    /// Whether every model of `recipe` is loaded (or cannot be); asks for
    /// them otherwise. True where nothing is drawn.
    fn actor_ready(&mut self, _recipe: &sky_render::ActorRecipe) -> bool {
        true
    }
    /// Whether `model` is still on its way to being drawn: neither there
    /// nor failed. Asks for it if nothing has yet.
    fn model_coming(&mut self, _model: &str) -> bool {
        false
    }
    /// The cells whose models are still loading: their LOD objects and
    /// trees stay although their terrain is in.
    fn set_lod_waiting(&mut self, _cells: &HashSet<Grid>) {}

    /// Models and textures to load ahead of being drawn (replaces the
    /// previous set).
    fn set_prefetch(&mut self, models: Vec<String>, textures: Vec<String>);
    /// Prefetched assets still loading.
    fn prefetch_pending(&self) -> usize;

    /// Adds instances of references, each under its reference's key (the
    /// id the physics and later calls know it by).
    fn add_references(&mut self, refs: Vec<(u64, Instance)>) {
        self.add_instances(refs.into_iter().map(|(_, i)| i).collect());
    }

    /// Takes out the instances of references: key, model and the
    /// transform they were added with.
    fn remove_references(&mut self, refs: &[(u64, String, Mat4)]) {
        remove_by_transform(self, refs);
    }

    /// Moves the instance of the reference `key`, drawn as `model` at
    /// `from`, to `to` (and its collision with it): what a translation does
    /// each frame. Nothing by default.
    fn move_reference(&mut self, _key: u64, _model: &str, _from: Mat4, _to: Mat4) {}

    /// Draws `model` at `transform` for the reference `key` (a simulated
    /// body), whatever else is drawn for it. Nothing by default.
    fn set_moving(&mut self, _key: u64, _model: &str, _transform: Mat4) {}

    /// The reference `key`, just added, was put in the air: its body
    /// falls ([`sky_physics::CollisionWorld::release`]).
    fn release(&mut self, _key: u64) {}
    /// Where a blow from `from` lands on the posed actor `key`
    /// (`Scene::actor_wound`); `None` where nothing of it is drawn.
    fn actor_wound(&self, _key: &str, _from: Vec3, _stray: (f32, f32)) -> Option<ActorWound> {
        None
    }
    /// The skeleton of the actor drawn under `key`
    /// (`Scene::actor_skeleton`).
    fn actor_skeleton(&self, _key: &str) -> Option<&str> {
        None
    }
    /// Blood on an actor's body (`Scene::add_body_blood`).
    fn add_body_blood(
        &mut self,
        _id: u64,
        _key: &str,
        _model: &str,
        _wound: &ActorWound,
        _size: (f32, f32),
        _spin: f32,
    ) {
    }
    /// Takes it off (`Scene::remove_body_blood`).
    fn remove_body_blood(&mut self, _id: u64) {}

    /// Holds that model `seconds` into its sequence `name`
    /// (`Scene::set_moving_sequence`). Nothing by default.
    fn set_moving_sequence(&mut self, _key: u64, _name: &'static str, _seconds: f32) {}

    /// Draws that model close up (`Scene::set_moving_close_up`). Nothing by
    /// default.
    fn set_moving_close_up(&mut self, _key: u64, _view: CloseUp) {}

    /// Shows the item menus' chosen item, or nothing
    /// (`Scene::set_item_view`). Nothing by default.
    fn set_item_view(&mut self, _item: Option<&ItemModel>) {}

    /// Stops drawing what [`SceneSink::set_moving`] drew for `key`.
    fn remove_moving(&mut self, _key: u64) {}

    /// Plays `model` at `transform` as the effect `key` (spell art,
    /// a projectile, an explosion): its sequence `sequence` (the model's
    /// own choice when None), billboards and particles. Nothing by
    /// default.
    fn set_effect(&mut self, _key: u64, _model: &str, _transform: Mat4, _sequence: Option<&str>) {}

    /// [`set_effect`](Self::set_effect) for an effect hung from the first
    /// person view model's nodes: drawn in the view model pass, with its
    /// projection. The same as `set_effect` by default.
    fn set_view_model_effect(
        &mut self,
        key: u64,
        model: &str,
        transform: Mat4,
        sequence: Option<&str>,
    ) {
        self.set_effect(key, model, transform, sequence);
    }

    /// Ends the effect `key`; its particles die out first when `linger`.
    fn remove_effect(&mut self, _key: u64, _linger: bool) {}

    /// The models effect models' addon nodes play (`ADDN` by node index).
    /// Nothing by default.
    fn set_addon_models(&mut self, _models: std::collections::HashMap<i32, String>) {}

    /// The node `node` (lowercase) of the actor `key` as last drawn,
    /// node → world. `None` by default.
    fn actor_node_world(&self, _key: &str, _node: &str) -> Option<Mat4> {
        None
    }

    /// The node an effect model hangs from (its `AttachT`), lowercase,
    /// once loaded. `None` by default.
    fn effect_attach_node(&self, _model: &str) -> Option<String> {
        None
    }

    /// Draws the membrane `material` over the actor `key` as its
    /// `slot`, or stops (`None`). Nothing by default.
    fn set_membrane(&mut self, _key: &str, _slot: u32, _material: Option<sky_render::Material>) {}

    /// Draws the membrane `material` over the shapes of `model` (an
    /// enchanted weapon's glow) at `transform` as the entry `id`; asked
    /// every frame while shown. `view_model`: in the first person view
    /// model pass. Nothing by default.
    fn set_model_membrane(
        &mut self,
        _id: u64,
        _model: &str,
        _transform: Mat4,
        _view_model: bool,
        _material: sky_render::Material,
    ) {
    }

    /// The actors drawn see-through, by key, each with its opacity: the
    /// whole list. Nothing by default.
    fn set_actor_alphas(&mut self, _alphas: &[(String, f32)]) {}

    /// Hangs the effect `key` set this frame from the node `node` of the
    /// actor `actor`, so it is placed after the frame's poses. Nothing by
    /// default.
    fn hang_effect(&mut self, _key: u64, _actor: &str, _node: &str) {}

    /// [`hang_effect`](Self::hang_effect) for a model membrane.
    fn hang_model_membrane(&mut self, _id: u64, _actor: &str, _node: &str) {}

    /// Ends the model membrane `id`. Nothing by default.
    fn remove_model_membrane(&mut self, _id: u64) {}

    /// Hangs the addon models of an effect shader over the actor `key` as
    /// its `slot`, or takes them off (`None`); asked every frame while
    /// shown. Nothing by default.
    fn set_skin_addons(&mut self, _key: &str, _slot: u32, _addons: Option<sky_render::SkinAddons>) {
    }

    /// The weapon the actor `key` holds drawn (0 melee, 1 ranged), if any
    /// ([`SceneSink::set_actor_weapon_drawn`]). None by default.
    fn actor_weapon_drawn(&self, _key: &str) -> Option<u8> {
        None
    }

    /// Births the particles of an effect shader over the actor `key`'s
    /// skin as its `slot`, or stops them (`None`); asked every frame
    /// while shown. Nothing by default.
    fn set_skin_particles(
        &mut self,
        _key: &str,
        _slot: u32,
        _particles: Option<sky_render::SkinParticles>,
    ) {
    }

    /// Poses the actor drawn under `key` by its ragdoll's bones (world
    /// transforms by lowercase name), or (`None`) as before. Nothing by
    /// default.
    fn set_ragdoll(&mut self, _key: &str, _bones: Option<BonePose>) {}

    /// The actor `key`'s bones as last drawn (world transforms by
    /// lowercase name): the pose it dies in. `None` by default.
    fn actor_pose(&self, _key: &str) -> Option<BonePose> {
        None
    }

    /// Cuts the head of the actor `key` off at its node `node`; where
    /// the head is (node to world). `None` by default.
    fn sever_head(&mut self, _key: &str, _node: &str) -> Option<Mat4> {
        None
    }

    /// Moves the actor `key`'s severed head (its node to world), or
    /// (`None`) stops drawing it. Nothing by default.
    fn set_severed_head(&mut self, _key: &str, _world: Option<Mat4>) {}

    /// Moves the face of the actor `key` (`None`: back to rest), see
    /// [`sky_render::Scene::set_actor_face`]. Nothing by default.
    fn set_actor_face(&mut self, _key: &str, _face: Option<FaceExpression>) {}

    /// Turns the head of the actor `key` (`None`: lets it go), see
    /// [`sky_render::Scene::set_actor_look`]. Nothing by default.
    fn set_actor_look(&mut self, _key: &str, _look: Option<HeadLook>) {}

    /// Draws the actor `key` with `recipe` where it is, see
    /// [`sky_render::Scene::set_actor_recipe`].
    fn set_actor_recipe(&mut self, key: &str, recipe: &std::sync::Arc<sky_render::ActorRecipe>);

    /// Reads the morph files of the actor `key`'s face ahead of its first
    /// [`SceneSink::set_actor_face`]. Nothing by default.
    fn warm_actor_face(&mut self, _key: &str) {}

    /// Turns the collision of the reference `key` on or off (a door's
    /// follows its open state). Nothing by default.
    fn set_collision_enabled(&mut self, _key: u64, _enabled: bool) {}

    /// Has the collision of the placed door `model` at `transform`,
    /// reference `key`, stand as the door does now: `passable` while it is
    /// open or swinging shut, its leaves where they are drawn. False while
    /// they move or are not known yet: ask again next frame. By default
    /// all of it is off while `passable`.
    fn door_collision(&mut self, key: u64, _model: &str, _xf: &Mat4, passable: bool) -> bool {
        self.set_collision_enabled(key, !passable);
        true
    }

    /// Where the leaves of the placed door `model` at `transform` are
    /// (`Scene::door_pose`); None when that is not known. None by default.
    fn door_pose(&self, _model: &str, _transform: &Mat4) -> Option<LeafPose> {
        None
    }

    /// Moves the nodes of the object `model` at `transform`, reference
    /// `key`, as its behavior graph has them: what is drawn
    /// (`Scene::set_posed`) and what collides
    /// (`CollisionWorld::set_node_poses`). Nothing by default.
    fn set_posed(&mut self, _key: u64, _model: &str, _transform: &Mat4, _poses: NodePoses) {}

    /// Has the placed bench `model` at `transform` play what its graph's
    /// state does (`Scene::set_playing`). Nothing by default.
    fn set_playing(&mut self, _model: &str, _transform: &Mat4, _playing: Option<Arc<Playing>>) {}

    /// Tells the placed door `model` at `transform` it is `open` (or
    /// shut): with `swing` its model plays the sequence there, else it
    /// stands at the end of it. Returns how many seconds the swing lasts;
    /// `None` when it does not swing (not resident, no sequence, no
    /// `swing`). Nothing by default.
    fn set_door(
        &mut self,
        _model: &str,
        _transform: &Mat4,
        _open: bool,
        _swing: bool,
    ) -> Option<f32> {
        None
    }

    /// Draws the actor `key` ([`crate::adapt::actor_key`]) at `transform`,
    /// posed by `pose` (the AI moving it). Nothing by default.
    fn set_actor_motion(&mut self, _key: &str, _transform: Mat4, _pose: Option<ClipMix>) {}

    /// Puts the weapon `hand` of the actor `key` (0 melee, 1 ranged) in
    /// its hand and its others in their sheaths; None sheathes them all.
    /// Nothing by default.
    fn set_actor_weapon_drawn(&mut self, _key: &str, _hand: Option<u8>) {}

    /// What the actors that hold something hold, by key, all of them
    /// (`Scene::set_held_objects`). Nothing by default.
    fn set_held_objects(&mut self, _held: &[(&str, Vec<String>)]) {}

    /// The model-space transform of the node `name` of the actor `key`
    /// as its clip has it now. `None` by default.
    fn actor_node(&self, _key: &str, _name: &str) -> Option<Mat4> {
        None
    }

    /// Whether an actor is drawn under `key` (added and not removed).
    /// `false` by default.
    fn has_actor(&self, _key: &str) -> bool {
        false
    }

    /// The emittance sources of the placed instances, each once (see
    /// [`Instance::emittance`]). None by default.
    fn emittance_sources(&self) -> Vec<u64> {
        Vec::new()
    }

    /// Sets the colour of emittance source `source`; `None` forgets it.
    /// Nothing by default.
    fn set_emittance(&mut self, _source: u64, _color: Option<[f32; 3]>) {}

    /// What is loaded and what is pending. Nothing pending by default.
    fn load_stats(&self) -> LoadStats {
        LoadStats::default()
    }

    /// The style of NIF water meshes without a water type of their own.
    /// Nothing by default.
    fn set_water_mesh_style(&mut self, _style: Arc<WaterStyle>) {}

    /// The style of the water type `id`. Nothing by default.
    fn set_water_type(&mut self, _id: u64, _style: Arc<WaterStyle>) {}

    /// Distant LOD: uploads `mesh` under `key`, not drawn until shown.
    /// Nothing by default.
    fn add_lod(&mut self, _key: u64, _mesh: LodMesh) {}
    fn remove_lod(&mut self, _key: u64) {}
    fn show_lod(&mut self, _key: u64, _shown: bool) {}
    fn cut_lod_fades(&mut self) {}
    /// Whether the LOD `key` is uploaded with its textures. Always, by
    /// default.
    fn lod_ready(&self, _key: u64) -> bool {
        true
    }
    /// Cells drawn at full detail: LOD under them is hidden.
    fn set_lod_hidden(&mut self, _cells: &HashSet<Grid>) {}
    fn add_lod_water(&mut self, _key: u64, _plane: WaterPlane) {}
    fn remove_lod_water(&mut self, _key: u64) {}
}

/// A [`SceneSink`] seen as the [`LodSink`] the LOD stream takes.
pub struct LodVia<'a>(pub &'a mut dyn SceneSink);

impl LodSink for LodVia<'_> {
    fn add_lod(&mut self, key: u64, mesh: LodMesh) {
        self.0.add_lod(key, mesh);
    }
    fn remove_lod(&mut self, key: u64) {
        self.0.remove_lod(key);
    }
    fn show_lod(&mut self, key: u64, shown: bool) {
        self.0.show_lod(key, shown);
    }
    fn cut_lod_fades(&mut self) {
        self.0.cut_lod_fades();
    }
    fn lod_ready(&self, key: u64) -> bool {
        self.0.lod_ready(key)
    }
    fn set_lod_hidden(&mut self, cells: &HashSet<Grid>) {
        self.0.set_lod_hidden(cells);
    }
    fn add_lod_water(&mut self, key: u64, plane: WaterPlane) {
        self.0.add_lod_water(key, plane);
    }
    fn remove_lod_water(&mut self, key: u64) {
        self.0.remove_lod_water(key);
    }
}

/// The menus' target on the GPU: what [`sky_ui::UiLayer`] draws into.
pub struct UiTarget {
    pub gpu: sky_ui::UiGpu,
    pub format: wgpu::TextureFormat,
    pub size: (u32, u32),
}

/// What the game asks of the renderer besides the scene: the sky and its
/// textures, and textures it draws itself. A [`Renderer`] is one; the
/// defaults do nothing, for a run without a GPU.
pub trait RenderSink {
    fn has_texture(&self, _path: &str) -> bool {
        false
    }
    /// Uploads a texture under `path`.
    fn upload_texture(&mut self, _path: &str, _up: &TextureUpload) -> anyhow::Result<()> {
        Ok(())
    }
    fn clear_sky_models(&mut self) {}
    fn add_sky_model(&mut self, _model: &Model) {}
    fn set_sky(&mut self, _frame: Option<SkyFrame>) {}
    fn set_precipitation(&mut self, _frames: Vec<PrecipitationFrame>) {}
    /// The blood on the screen (none clears it).
    fn set_screen_blood(&mut self, _frame: Option<sky_render::ScreenBloodFrame>) {}
    /// The running image space modifiers on the screen (none clears it).
    fn set_grade_change(&mut self, _change: Option<sky_render::GradeChange>) {}
    /// Puts a `width` by `height` RGBA8 image under `path` (a book's
    /// pages).
    fn write_rgba_texture(
        &mut self,
        _path: &str,
        _width: u32,
        _height: u32,
        _rgba: &[u8],
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

/// No renderer: every call does nothing.
#[derive(Debug, Default)]
pub struct NoRender;

impl RenderSink for NoRender {}

impl RenderSink for Renderer {
    fn has_texture(&self, path: &str) -> bool {
        Renderer::has_texture(self, path)
    }
    fn upload_texture(&mut self, path: &str, up: &TextureUpload) -> anyhow::Result<()> {
        Renderer::upload_texture(self, path, up)?;
        Ok(())
    }
    fn clear_sky_models(&mut self) {
        Renderer::clear_sky_models(self);
    }
    fn add_sky_model(&mut self, model: &Model) {
        Renderer::add_sky_model(self, model);
    }
    fn set_sky(&mut self, frame: Option<SkyFrame>) {
        Renderer::set_sky(self, frame);
    }
    fn set_precipitation(&mut self, frames: Vec<PrecipitationFrame>) {
        Renderer::set_precipitation(self, frames);
    }
    fn set_screen_blood(&mut self, frame: Option<sky_render::ScreenBloodFrame>) {
        Renderer::set_screen_blood(self, frame);
    }
    fn set_grade_change(&mut self, change: Option<sky_render::GradeChange>) {
        Renderer::set_grade_change(self, change);
    }
    fn write_rgba_texture(
        &mut self,
        path: &str,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> anyhow::Result<()> {
        Renderer::write_rgba_texture(self, path, width, height, rgba)?;
        Ok(())
    }
}

/// Removes from `scene` one instance per entry of `refs` with that model
/// and exactly that transform.
pub fn remove_by_transform(scene: &mut (impl SceneSink + ?Sized), refs: &[(u64, String, Mat4)]) {
    let mut left: HashMap<[u32; 16], Vec<&str>> = HashMap::new();
    for (_, model, xf) in refs {
        left.entry(matrix_bits(xf)).or_default().push(model);
    }
    if left.is_empty() {
        return;
    }
    scene.retain_instances(&mut |model, xf| {
        let Some(models) = left.get_mut(&matrix_bits(xf)) else {
            return true;
        };
        match models.iter().position(|m| *m == model) {
            Some(p) => {
                models.swap_remove(p);
                false
            }
            None => true,
        }
    });
}

/// The bits of a matrix, to compare transforms exactly.
pub fn matrix_bits(m: &Mat4) -> [u32; 16] {
    m.to_cols_array().map(f32::to_bits)
}

impl SceneSink for Scene {
    fn model_coming(&mut self, model: &str) -> bool {
        Scene::model_coming(self, model)
    }

    fn set_lod_waiting(&mut self, cells: &HashSet<Grid>) {
        Scene::set_lod_waiting(self, cells);
    }

    fn actor_ready(&mut self, recipe: &sky_render::ActorRecipe) -> bool {
        Scene::actor_ready(self, recipe)
    }

    fn add_instances(&mut self, instances: Vec<Instance>) {
        Scene::add_instances(self, instances);
    }

    fn move_reference(&mut self, _key: u64, model: &str, from: Mat4, to: Mat4) {
        Scene::move_instance(self, model, &from, to);
    }

    fn set_posed(&mut self, _key: u64, model: &str, transform: &Mat4, poses: NodePoses) {
        Scene::set_posed(self, model, transform, poses);
    }

    fn set_playing(&mut self, model: &str, transform: &Mat4, playing: Option<Arc<Playing>>) {
        Scene::set_playing(self, model, transform, playing);
    }

    fn set_door(&mut self, model: &str, transform: &Mat4, open: bool, swing: bool) -> Option<f32> {
        Scene::set_door(self, model, transform, open, swing)
    }

    fn door_pose(&self, model: &str, transform: &Mat4) -> Option<LeafPose> {
        Scene::door_pose(self, model, transform)
    }

    fn retain_instances(&mut self, keep: &mut dyn FnMut(&str, &Mat4) -> bool) {
        Scene::retain_instances(self, |model, m| keep(model, m));
    }

    fn add_terrain(&mut self, key: u64, mesh: TerrainMesh) {
        Scene::add_terrain(self, key, mesh);
    }

    fn remove_terrain(&mut self, key: u64) {
        Scene::remove_terrain(self, key);
    }

    fn add_water(&mut self, key: u64, plane: WaterPlane) {
        Scene::add_water(self, key, plane);
    }

    fn remove_water(&mut self, key: u64) {
        Scene::remove_water(self, key);
    }

    fn add_grass(&mut self, key: u64, grass: GrassMesh) {
        Scene::add_grass(self, key, grass);
    }

    fn remove_grass(&mut self, key: u64) {
        Scene::remove_grass(self, key);
    }

    fn bounds(&self) -> Option<Aabb> {
        Scene::bounds(self)
    }

    fn model_bounds(&self, model: &str) -> Option<Aabb> {
        self.model_aabb(model)
    }

    fn ray_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        Scene::ray_hit(self, model, xf, origin, dir)
    }

    fn hidden_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        Scene::hidden_hit(self, model, xf, origin, dir)
    }

    fn surface_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<(f32, Vec3)> {
        Scene::surface_hit(self, model, xf, origin, dir)
    }

    fn actor_wound(&self, key: &str, from: Vec3, stray: (f32, f32)) -> Option<ActorWound> {
        Scene::actor_wound(self, key, from, stray)
    }

    fn actor_skeleton(&self, key: &str) -> Option<&str> {
        Scene::actor_skeleton(self, key)
    }

    fn add_body_blood(
        &mut self,
        id: u64,
        key: &str,
        model: &str,
        wound: &ActorWound,
        size: (f32, f32),
        spin: f32,
    ) {
        Scene::add_body_blood(self, id, key, model, wound, size, spin);
    }

    fn remove_body_blood(&mut self, id: u64) {
        Scene::remove_body_blood(self, id);
    }

    fn has_triangles(&self, model: &str) -> bool {
        Scene::has_pick_mesh(self, model)
    }

    fn set_prefetch(&mut self, models: Vec<String>, textures: Vec<String>) {
        Scene::set_prefetch(self, models, textures);
    }

    fn prefetch_pending(&self) -> usize {
        self.stats().prefetch_pending
    }

    fn set_moving(&mut self, key: u64, model: &str, transform: Mat4) {
        Scene::set_moving(self, key, model, transform);
    }

    fn set_moving_sequence(&mut self, key: u64, name: &'static str, seconds: f32) {
        Scene::set_moving_sequence(self, key, name, seconds);
    }

    fn set_moving_close_up(&mut self, key: u64, view: CloseUp) {
        Scene::set_moving_close_up(self, key, view);
    }

    fn set_item_view(&mut self, item: Option<&ItemModel>) {
        Scene::set_item_view(self, item.map(|i| (i.model.as_str(), i.alternate.as_ref())));
    }

    fn remove_moving(&mut self, key: u64) {
        Scene::remove_moving(self, key);
    }

    fn set_effect(&mut self, key: u64, model: &str, transform: Mat4, sequence: Option<&str>) {
        Scene::set_effect(self, key, model, transform, sequence);
    }

    fn set_view_model_effect(
        &mut self,
        key: u64,
        model: &str,
        transform: Mat4,
        sequence: Option<&str>,
    ) {
        Scene::set_view_model_effect(self, key, model, transform, sequence);
    }

    fn remove_effect(&mut self, key: u64, linger: bool) {
        Scene::remove_effect(self, key, linger);
    }

    fn set_addon_models(&mut self, models: std::collections::HashMap<i32, String>) {
        Scene::set_addon_models(self, models);
    }

    fn actor_node_world(&self, key: &str, node: &str) -> Option<Mat4> {
        Scene::actor_node_world(self, key, node)
    }

    fn effect_attach_node(&self, model: &str) -> Option<String> {
        Scene::effect_attach_node(self, model)
    }

    fn set_membrane(&mut self, key: &str, slot: u32, material: Option<sky_render::Material>) {
        Scene::set_membrane(self, key, slot, material);
    }

    fn set_skin_particles(
        &mut self,
        key: &str,
        slot: u32,
        particles: Option<sky_render::SkinParticles>,
    ) {
        Scene::set_skin_particles(self, key, slot, particles);
    }

    fn set_model_membrane(
        &mut self,
        id: u64,
        model: &str,
        transform: Mat4,
        view_model: bool,
        material: sky_render::Material,
    ) {
        Scene::set_model_membrane(self, id, model, transform, view_model, material);
    }

    fn hang_effect(&mut self, key: u64, actor: &str, node: &str) {
        Scene::hang_effect(self, key, actor, node);
    }

    fn hang_model_membrane(&mut self, id: u64, actor: &str, node: &str) {
        Scene::hang_model_membrane(self, id, actor, node);
    }

    fn set_actor_alphas(&mut self, alphas: &[(String, f32)]) {
        Scene::set_actor_alphas(self, alphas);
    }

    fn remove_model_membrane(&mut self, id: u64) {
        Scene::remove_model_membrane(self, id);
    }

    fn set_skin_addons(&mut self, key: &str, slot: u32, addons: Option<sky_render::SkinAddons>) {
        Scene::set_skin_addons(self, key, slot, addons);
    }

    fn actor_weapon_drawn(&self, key: &str) -> Option<u8> {
        Scene::actor_weapon_drawn(self, key)
    }

    fn set_ragdoll(&mut self, key: &str, bones: Option<BonePose>) {
        Scene::set_ragdoll(self, key, bones);
    }

    fn actor_pose(&self, key: &str) -> Option<BonePose> {
        Scene::actor_pose(self, key)
    }

    fn sever_head(&mut self, key: &str, node: &str) -> Option<Mat4> {
        Scene::sever_head(self, key, node)
    }

    fn set_severed_head(&mut self, key: &str, world: Option<Mat4>) {
        Scene::set_severed_head(self, key, world);
    }

    fn set_actor_face(&mut self, key: &str, face: Option<FaceExpression>) {
        Scene::set_actor_face(self, key, face);
    }

    fn set_actor_look(&mut self, key: &str, look: Option<HeadLook>) {
        Scene::set_actor_look(self, key, look);
    }

    fn set_actor_recipe(&mut self, key: &str, recipe: &std::sync::Arc<sky_render::ActorRecipe>) {
        Scene::set_actor_recipe(self, key, recipe);
    }

    fn warm_actor_face(&mut self, key: &str) {
        Scene::warm_actor_face(self, key);
    }

    fn set_actor_motion(&mut self, key: &str, transform: Mat4, pose: Option<ClipMix>) {
        Scene::set_actor_motion(self, key, transform, pose);
    }

    fn set_actor_weapon_drawn(&mut self, key: &str, hand: Option<u8>) {
        Scene::set_actor_weapon_drawn(self, key, hand);
    }

    fn set_held_objects(&mut self, held: &[(&str, Vec<String>)]) {
        Scene::set_held_objects(self, held);
    }

    fn actor_node(&self, key: &str, name: &str) -> Option<Mat4> {
        Scene::actor_node(self, key, name)
    }

    fn has_actor(&self, key: &str) -> bool {
        Scene::has_actor(self, key)
    }

    fn emittance_sources(&self) -> Vec<u64> {
        Scene::emittance_sources(self)
    }

    fn set_emittance(&mut self, source: u64, color: Option<[f32; 3]>) {
        Scene::set_emittance(self, source, color);
    }

    fn load_stats(&self) -> LoadStats {
        let s = self.stats();
        LoadStats {
            drawn_pending: s.drawn_pending,
            models_resident: s.models_resident,
            textures_resident: s.textures_resident,
            failed: s.models_failed + s.textures_failed,
            terrain_pending: self.terrain_pending(),
        }
    }

    fn set_water_mesh_style(&mut self, style: Arc<WaterStyle>) {
        Scene::set_water_mesh_style(self, style);
    }

    fn set_water_type(&mut self, id: u64, style: Arc<WaterStyle>) {
        Scene::set_water_type(self, id, style);
    }

    fn add_lod(&mut self, key: u64, mesh: LodMesh) {
        <Scene as LodSink>::add_lod(self, key, mesh);
    }

    fn remove_lod(&mut self, key: u64) {
        <Scene as LodSink>::remove_lod(self, key);
    }

    fn show_lod(&mut self, key: u64, shown: bool) {
        <Scene as LodSink>::show_lod(self, key, shown);
    }

    fn cut_lod_fades(&mut self) {
        <Scene as LodSink>::cut_lod_fades(self);
    }
    fn lod_ready(&self, key: u64) -> bool {
        <Scene as LodSink>::lod_ready(self, key)
    }

    fn set_lod_hidden(&mut self, cells: &HashSet<Grid>) {
        <Scene as LodSink>::set_lod_hidden(self, cells);
    }

    fn add_lod_water(&mut self, key: u64, plane: WaterPlane) {
        <Scene as LodSink>::add_lod_water(self, key, plane);
    }

    fn remove_lod_water(&mut self, key: u64) {
        <Scene as LodSink>::remove_lod_water(self, key);
    }
}

/// A scene that only remembers what it was given.
#[derive(Debug, Default)]
pub struct RecordingScene {
    pub instances: Vec<Instance>,
    pub terrain: HashSet<u64>,
    pub water: HashSet<u64>,
    /// Grass instances per key.
    pub grass: HashMap<u64, usize>,
    /// Bounds reported for every model (none by default).
    pub bounds: Option<Aabb>,
    /// Triangles of models, for [`SceneSink::ray_hit`] (none by default:
    /// no model has known triangles).
    pub picks: HashMap<String, PickMesh>,
    /// What [`SceneSink::hidden_hit`] answers for every model.
    pub hidden: Option<f32>,
    /// The last [`SceneSink::set_prefetch`] call.
    pub prefetch: (Vec<String>, Vec<String>),
    /// Prefetched models not resident yet: the prefetched models not in
    /// this set count as pending.
    pub resident: HashSet<String>,
    /// [`SceneSink::actor_ready`] answers no while set.
    pub actors_loading: bool,
    /// Instances added and removed over the run.
    pub added: usize,
    pub removed: usize,
    /// Instances drawn by the id of the reference that moves them.
    pub moving: HashMap<u64, (String, Mat4)>,
    pub moving_sequences: HashMap<u64, (&'static str, f32)>,
    pub moving_close_up: HashMap<u64, CloseUp>,
    /// The item view's model.
    pub item_view: Option<String>,
    /// Collision switches, last value per reference.
    pub collision: HashMap<u64, bool>,
    /// The keys of references added through [`SceneSink::add_references`]
    /// and not removed.
    pub keyed: HashSet<u64>,
    /// Calls of [`SceneSink::move_reference`].
    pub moves: usize,
    /// Calls of [`SceneSink::remove_references`] (each may scan the whole
    /// scene in the real one).
    pub removal_calls: usize,
    /// The last [`SceneSink::set_actor_alphas`] call.
    pub alphas: Vec<(String, f32)>,
    /// Actors holding a weapon, and which
    /// ([`SceneSink::set_actor_weapon_drawn`]).
    pub weapons_drawn: HashMap<String, u8>,
    /// What the actors hold, as last told ([`SceneSink::set_held_objects`]).
    pub held: HashMap<String, Vec<String>>,
    /// What each placed model was last told to play, by model
    /// ([`SceneSink::set_playing`]).
    pub playing: HashMap<String, Arc<Playing>>,
    /// The pose each reference was last told ([`SceneSink::set_posed`]).
    pub posed: HashMap<u64, NodePoses>,
    /// Every [`SceneSink::set_door`]: model, transform, open and swing.
    pub doors: Vec<(String, Mat4, bool, bool)>,
    /// How long a door swings, as the scene would answer.
    pub door_swing: Option<f32>,
    /// The last [`SceneSink::set_actor_motion`] of each actor.
    pub motions: HashMap<String, (Mat4, Option<ClipMix>)>,
    /// What [`SceneSink::actor_wound`] answers, and every question asked
    /// (actor, the striker's place).
    pub wound: Option<ActorWound>,
    pub wounds: std::cell::RefCell<Vec<(String, Vec3)>>,
    /// The skeleton of each actor drawn.
    pub skeletons: HashMap<String, String>,
    /// Blood on bodies: its id and actor.
    pub body_blood: HashMap<u64, String>,
    /// The last [`SceneSink::set_severed_head`] of each actor.
    pub severed_heads: HashMap<String, Option<Mat4>>,
    /// Effects playing: model, transform and sequence.
    pub effects: HashMap<u64, (String, Mat4, Option<String>)>,
    /// Effects ended (and whether they linger).
    pub effects_removed: Vec<(u64, bool)>,
    /// Membranes on actors by (actor, slot).
    pub membranes: HashMap<(String, u32), sky_render::Material>,
    /// Skin particles on actors by (actor, slot).
    pub skin_particles: HashMap<(String, u32), sky_render::SkinParticles>,
    /// Models drawn with a membrane by id: model, transform and whether
    /// in the view model pass.
    pub model_membranes: HashMap<u64, (String, Mat4, bool)>,
    /// The actor and node each effect and model membrane was hung from.
    pub hung_effects: std::collections::HashMap<u64, (String, String)>,
    pub hung_membranes: std::collections::HashMap<u64, (String, String)>,
    /// Addon models over actors by (actor, slot).
    pub skin_addons: HashMap<(String, u32), sky_render::SkinAddons>,
    /// Actor nodes the scene reports (actor, lowercase node).
    pub nodes: HashMap<(String, String), Mat4>,
    /// The same in the actor's own space ([`SceneSink::actor_node`]).
    pub model_nodes: HashMap<(String, String), Mat4>,
    /// The faces set and not cleared ([`SceneSink::set_actor_face`]).
    pub faces: HashMap<String, FaceExpression>,
    /// The heads turned ([`SceneSink::set_actor_look`]).
    pub looks: HashMap<String, HeadLook>,
    /// The references let fall ([`SceneSink::release`]).
    pub released: Vec<u64>,
    /// The last [`SceneSink::set_lod_hidden`] call.
    pub lod_hidden: HashSet<Grid>,
    /// The models [`SceneSink::model_coming`] says are still loading.
    pub coming: HashSet<String>,
    /// The last [`SceneSink::set_lod_waiting`] call.
    pub lod_waiting: HashSet<Grid>,
}

impl RecordingScene {
    /// How many instances of `model` are placed.
    pub fn count(&self, model: &str) -> usize {
        self.instances.iter().filter(|i| i.model == model).count()
    }
}

impl SceneSink for RecordingScene {
    fn model_coming(&mut self, model: &str) -> bool {
        self.coming.contains(model)
    }

    fn set_lod_waiting(&mut self, cells: &HashSet<Grid>) {
        self.lod_waiting.clone_from(cells);
    }

    fn set_lod_hidden(&mut self, cells: &HashSet<Grid>) {
        self.lod_hidden.clone_from(cells);
    }

    fn actor_wound(&self, key: &str, from: Vec3, _stray: (f32, f32)) -> Option<ActorWound> {
        self.wounds.borrow_mut().push((key.to_owned(), from));
        self.wound
    }

    fn actor_skeleton(&self, key: &str) -> Option<&str> {
        self.skeletons.get(key).map(String::as_str)
    }

    fn add_body_blood(
        &mut self,
        id: u64,
        key: &str,
        _model: &str,
        _wound: &ActorWound,
        _size: (f32, f32),
        _spin: f32,
    ) {
        self.body_blood.insert(id, key.to_owned());
    }

    fn remove_body_blood(&mut self, id: u64) {
        self.body_blood.remove(&id);
    }

    fn set_severed_head(&mut self, key: &str, world: Option<Mat4>) {
        self.severed_heads.insert(key.to_owned(), world);
    }

    fn set_actor_face(&mut self, key: &str, face: Option<FaceExpression>) {
        match face {
            Some(f) => self.faces.insert(key.to_owned(), f),
            None => self.faces.remove(key),
        };
    }

    fn set_actor_look(&mut self, key: &str, look: Option<HeadLook>) {
        match look {
            Some(l) => self.looks.insert(key.to_owned(), l),
            None => self.looks.remove(key),
        };
    }

    fn set_actor_recipe(&mut self, key: &str, recipe: &std::sync::Arc<sky_render::ActorRecipe>) {
        for i in self.instances.iter_mut().filter(|i| i.model == key) {
            i.actor = Some(std::sync::Arc::clone(recipe));
        }
    }

    fn add_instances(&mut self, instances: Vec<Instance>) {
        self.added += instances.len();
        self.instances.extend(instances);
    }

    fn retain_instances(&mut self, keep: &mut dyn FnMut(&str, &Mat4) -> bool) {
        let before = self.instances.len();
        self.instances.retain(|i| keep(&i.model, &i.transform));
        self.removed += before - self.instances.len();
    }

    fn add_terrain(&mut self, key: u64, _: TerrainMesh) {
        self.terrain.insert(key);
    }

    fn remove_terrain(&mut self, key: u64) {
        self.terrain.remove(&key);
    }

    fn add_water(&mut self, key: u64, _: WaterPlane) {
        self.water.insert(key);
    }

    fn remove_water(&mut self, key: u64) {
        self.water.remove(&key);
    }

    fn add_grass(&mut self, key: u64, grass: GrassMesh) {
        self.grass.insert(key, grass.instance_count());
    }

    fn remove_grass(&mut self, key: u64) {
        self.grass.remove(&key);
    }

    /// The box of the instances' places.
    fn bounds(&self) -> Option<Aabb> {
        let at = self.instances.iter().map(|i| i.transform.w_axis.truncate());
        let points = at.map(|p| Aabb { min: p, max: p });
        points.reduce(|a, b| a.union(&b))
    }

    fn model_bounds(&self, _: &str) -> Option<Aabb> {
        self.bounds
    }

    fn hidden_hit(&self, _: &str, _: &Mat4, _: Vec3, _: Vec3) -> Option<f32> {
        self.hidden
    }

    fn ray_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        self.picks.get(model)?.ray_placed(xf, origin, dir)
    }

    fn surface_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<(f32, Vec3)> {
        self.picks.get(model)?.hit_placed(xf, origin, dir)
    }

    fn has_triangles(&self, model: &str) -> bool {
        self.picks.contains_key(model)
    }

    fn set_prefetch(&mut self, models: Vec<String>, textures: Vec<String>) {
        self.prefetch = (models, textures);
    }

    fn prefetch_pending(&self) -> usize {
        self.prefetch
            .0
            .iter()
            .filter(|m| !self.resident.contains(*m))
            .count()
    }

    fn add_references(&mut self, refs: Vec<(u64, Instance)>) {
        self.keyed.extend(refs.iter().map(|(k, _)| *k));
        self.add_instances(refs.into_iter().map(|(_, i)| i).collect());
    }

    fn remove_references(&mut self, refs: &[(u64, String, Mat4)]) {
        self.removal_calls += 1;
        for (k, _, _) in refs {
            self.keyed.remove(k);
        }
        remove_by_transform(self, refs);
    }

    fn move_reference(&mut self, _key: u64, model: &str, from: Mat4, to: Mat4) {
        self.moves += 1;
        let at = |i: &&mut Instance| i.model == model && i.transform == from;
        if let Some(i) = self.instances.iter_mut().find(at) {
            i.transform = to;
        }
    }

    fn release(&mut self, key: u64) {
        self.released.push(key);
    }

    fn set_moving(&mut self, key: u64, model: &str, transform: Mat4) {
        self.moving.insert(key, (model.to_owned(), transform));
    }

    fn set_moving_sequence(&mut self, key: u64, name: &'static str, seconds: f32) {
        self.moving_sequences.insert(key, (name, seconds));
    }

    fn set_moving_close_up(&mut self, key: u64, view: CloseUp) {
        self.moving_close_up.insert(key, view);
    }

    fn set_item_view(&mut self, item: Option<&ItemModel>) {
        self.item_view = item.map(|i| i.model.clone());
    }

    fn remove_moving(&mut self, key: u64) {
        self.moving.remove(&key);
        self.moving_sequences.remove(&key);
        self.moving_close_up.remove(&key);
    }

    fn set_effect(&mut self, key: u64, model: &str, transform: Mat4, sequence: Option<&str>) {
        self.effects.insert(
            key,
            (model.to_owned(), transform, sequence.map(str::to_owned)),
        );
        // As the scene does: what is asked again is no longer hung.
        self.hung_effects.remove(&key);
    }

    fn remove_effect(&mut self, key: u64, linger: bool) {
        self.hung_effects.remove(&key);
        if self.effects.remove(&key).is_some() {
            self.effects_removed.push((key, linger));
        }
    }

    fn actor_node(&self, key: &str, name: &str) -> Option<Mat4> {
        let at = (key.to_owned(), name.to_owned());
        self.model_nodes.get(&at).copied()
    }

    fn actor_node_world(&self, key: &str, node: &str) -> Option<Mat4> {
        self.nodes.get(&(key.to_owned(), node.to_owned())).copied()
    }

    fn set_membrane(&mut self, key: &str, slot: u32, material: Option<sky_render::Material>) {
        match material {
            Some(m) => {
                self.membranes.insert((key.to_owned(), slot), m);
            }
            None => {
                self.membranes.remove(&(key.to_owned(), slot));
            }
        }
    }

    fn set_skin_particles(
        &mut self,
        key: &str,
        slot: u32,
        particles: Option<sky_render::SkinParticles>,
    ) {
        match particles {
            Some(p) => {
                self.skin_particles.insert((key.to_owned(), slot), p);
            }
            None => {
                self.skin_particles.remove(&(key.to_owned(), slot));
            }
        }
    }

    fn set_model_membrane(
        &mut self,
        id: u64,
        model: &str,
        transform: Mat4,
        view_model: bool,
        _material: sky_render::Material,
    ) {
        self.model_membranes
            .insert(id, (model.to_owned(), transform, view_model));
        self.hung_membranes.remove(&id);
    }

    fn hang_effect(&mut self, key: u64, actor: &str, node: &str) {
        self.hung_effects
            .insert(key, (actor.to_owned(), node.to_owned()));
    }

    fn hang_model_membrane(&mut self, id: u64, actor: &str, node: &str) {
        self.hung_membranes
            .insert(id, (actor.to_owned(), node.to_owned()));
    }

    fn remove_model_membrane(&mut self, id: u64) {
        self.model_membranes.remove(&id);
        self.hung_membranes.remove(&id);
    }

    fn set_skin_addons(&mut self, key: &str, slot: u32, addons: Option<sky_render::SkinAddons>) {
        match addons {
            Some(a) => {
                self.skin_addons.insert((key.to_owned(), slot), a);
            }
            None => {
                self.skin_addons.remove(&(key.to_owned(), slot));
            }
        }
    }

    fn actor_weapon_drawn(&self, key: &str) -> Option<u8> {
        self.weapons_drawn.get(key).copied()
    }

    fn set_collision_enabled(&mut self, key: u64, enabled: bool) {
        self.collision.insert(key, enabled);
    }

    fn set_posed(&mut self, key: u64, _model: &str, _transform: &Mat4, poses: NodePoses) {
        self.posed.insert(key, poses);
    }

    fn set_playing(&mut self, model: &str, _transform: &Mat4, playing: Option<Arc<Playing>>) {
        let key = sky_vfs::normalize_path(model);
        match playing {
            Some(p) => self.playing.insert(key, p),
            None => self.playing.remove(&key),
        };
    }

    fn set_door(&mut self, model: &str, transform: &Mat4, open: bool, swing: bool) -> Option<f32> {
        self.doors.push((model.to_owned(), *transform, open, swing));
        self.door_swing.filter(|_| swing)
    }

    fn set_actor_motion(&mut self, key: &str, transform: Mat4, pose: Option<ClipMix>) {
        self.motions.insert(key.to_owned(), (transform, pose));
    }

    /// The nodes of [`RecordingScene::model_nodes`], where the actor was
    /// last drawn.
    fn actor_pose(&self, key: &str) -> Option<BonePose> {
        let at = self.motions.get(key)?.0;
        let (names, bones): (Vec<String>, Vec<Mat4>) = (self.model_nodes.iter())
            .filter(|((actor, _), _)| actor == key)
            .map(|((_, node), m)| (node.clone(), at * *m))
            .unzip();
        (!names.is_empty()).then(|| BonePose {
            names: names.into(),
            bones,
        })
    }

    fn actor_ready(&mut self, _recipe: &sky_render::ActorRecipe) -> bool {
        !self.actors_loading
    }

    fn has_actor(&self, key: &str) -> bool {
        self.instances
            .iter()
            .any(|i| i.actor.is_some() && i.model == key)
    }

    fn set_actor_alphas(&mut self, alphas: &[(String, f32)]) {
        self.alphas = alphas.to_vec();
    }

    fn set_held_objects(&mut self, held: &[(&str, Vec<String>)]) {
        self.held = held
            .iter()
            .map(|(k, m)| ((*k).to_owned(), m.clone()))
            .collect();
    }

    fn set_actor_weapon_drawn(&mut self, key: &str, hand: Option<u8>) {
        match hand {
            Some(h) => self.weapons_drawn.insert(key.to_owned(), h),
            None => self.weapons_drawn.remove(key),
        };
    }
}

#[cfg(test)]
mod hung_tests {
    use super::*;

    /// What is asked again or ends is no longer hung, as in the scene, so
    /// a test sees a forgotten second `hang_*`.
    #[test]
    fn asking_again_or_removing_lets_go_of_what_was_hung() {
        let mut s = RecordingScene::default();
        let at = Mat4::IDENTITY;
        for ask_again in [true, false] {
            s.set_effect(1, "a.nif", at, None);
            s.set_model_membrane(2, "b.nif", at, false, Default::default());
            s.hang_effect(1, "actors/a", "weapon");
            s.hang_model_membrane(2, "actors/a", "weapon");
            assert_eq!((s.hung_effects.len(), s.hung_membranes.len()), (1, 1));
            if ask_again {
                s.set_effect(1, "a.nif", at, None);
                s.set_model_membrane(2, "b.nif", at, false, Default::default());
            } else {
                s.remove_effect(1, false);
                s.remove_model_membrane(2);
            }
            assert_eq!((s.hung_effects.len(), s.hung_membranes.len()), (0, 0));
        }
    }
}
