//! A renderer that leaves a movie's picture as it is while nothing in it
//! changed (issue #602), for the HUD.
//!
//! A movie asks to be drawn after each of its frames, whether or not one
//! moved anything. What a draw makes follows from the list of commands
//! handed to [`RenderBackend::submit_frame`] and from what the shapes and
//! bitmaps it names hold, so the same list over the same bitmaps makes the
//! picture the menu's texture already holds, and the GPU is not asked for
//! it again. Anything that writes to a bitmap or to the target, and any
//! command whose picture the list does not settle, has the next one drawn.

use std::any::Any;
use std::borrow::Cow;
use std::num::NonZeroU32;
use std::sync::Arc;

use ruffle_render::backend::{
    BitmapCacheEntry, Context3D, Context3DProfile, PixelBenderOutput, PixelBenderTarget,
    RenderBackend, ShapeHandle, ViewportDimensions,
};
use ruffle_render::bitmap::{
    Bitmap, BitmapHandle, BitmapSource, PixelRegion, RgbaBufRead, SyncHandle,
};
use ruffle_render::commands::{Command, CommandList, RenderBlendMode};
use ruffle_render::error::Error;
use ruffle_render::filters::Filter;
use ruffle_render::matrix::Matrix;
use ruffle_render::pixel_bender::{PixelBenderShader, PixelBenderShaderHandle};
use ruffle_render::pixel_bender_support::PixelBenderShaderArgument;
use ruffle_render::quality::StageQuality;
use ruffle_render::shape_utils::DistilledShape;
use ruffle_render::transform::Transform;
use swf::Color;

/// What a draw is made of: its numbers, and the shapes and bitmaps it
/// names, held so that no later one takes their address.
#[derive(Default)]
struct Picture {
    words: Vec<u64>,
    held: Vec<Arc<dyn Any>>,
    /// Inside the drawing of a mask, where a shape counts however clear.
    masking: bool,
}

impl Picture {
    fn put(&mut self, words: impl IntoIterator<Item = u64>) {
        self.words.extend(words);
    }

    fn color(&mut self, c: Color) {
        self.put([u64::from(u32::from_le_bytes([c.r, c.g, c.b, c.a]))]);
    }

    fn matrix(&mut self, m: &Matrix) {
        self.put([m.a, m.b, m.c, m.d].map(|v| u64::from(v.to_bits())));
        self.put([m.tx, m.ty].map(|v| v.get() as u64));
    }

    /// Whether the transform is one the numbers settle.
    fn transform(&mut self, t: &Transform) -> bool {
        self.matrix(&t.matrix);
        let c = &t.color_transform;
        let multiply = [c.r_multiply, c.g_multiply, c.b_multiply, c.a_multiply];
        self.put(multiply.map(|v| v.get() as u64));
        self.put([c.r_add, c.g_add, c.b_add, c.a_add].map(|v| v as u64));
        self.put([t.tz.to_bits()]);
        t.perspective_projection.is_none()
    }

    fn handle<T: ?Sized>(&mut self, handle: &Arc<T>)
    where
        Arc<T>: Clone + 'static,
    {
        self.put([Arc::as_ptr(handle).cast::<u8>() as u64]);
        self.held.push(Arc::new(Arc::clone(handle)));
    }

    /// Adds `list`; false when the list does not settle its picture.
    fn list(&mut self, list: &CommandList) -> bool {
        self.put([list.commands.len() as u64]);
        // A list's own masks are over with it; the one it is drawn inside
        // goes on.
        let masking = self.masking;
        let settled = list.commands.iter().all(|c| self.command(c));
        self.masking = masking;
        settled
    }

    fn command(&mut self, command: &Command) -> bool {
        match command {
            Command::RenderBitmap { transform, .. } | Command::RenderShape { transform, .. }
                if !self.masking && is_clear(transform) =>
            {
                // It draws nothing, wherever it moves to meanwhile
                // (the vanilla HUD keeps some moving).
                self.mark(12)
            }
            Command::RenderBitmap {
                bitmap,
                transform,
                smoothing,
                pixel_snapping,
                region,
            } => {
                self.put([1, u64::from(*smoothing), *pixel_snapping as u64]);
                let r = region;
                self.put([r.x_min, r.y_min, r.x_max, r.y_max].map(u64::from));
                self.handle(&bitmap.0);
                self.transform(transform)
            }
            Command::RenderShape { shape, transform } => {
                self.put([2]);
                self.handle(&shape.0);
                self.transform(transform)
            }
            Command::DrawRect { color, matrix } => self.rect(3, *color, matrix),
            Command::DrawLine { color, matrix } => self.rect(4, *color, matrix),
            Command::DrawLineRect { color, matrix } => self.rect(5, *color, matrix),
            Command::PushMask => self.mask(6, true),
            Command::ActivateMask => self.mask(7, false),
            Command::DeactivateMask => self.mask(8, true),
            Command::PopMask => self.mask(9, false),
            Command::Blend(list, RenderBlendMode::Builtin(mode)) => {
                self.put([10, *mode as u64]);
                self.list(list)
            }
            Command::RenderAlphaMask {
                maskee_commands,
                mask_commands,
            } => {
                self.put([11]);
                self.list(maskee_commands) && self.list(mask_commands)
            }
            // A shader's arguments and a 3D scene change under the same
            // names.
            Command::Blend(_, RenderBlendMode::Shader(_)) | Command::RenderStage3D { .. } => false,
        }
    }

    fn mark(&mut self, mark: u64) -> bool {
        self.put([mark]);
        true
    }

    fn mask(&mut self, mark: u64, drawing: bool) -> bool {
        self.masking = drawing;
        self.mark(mark)
    }

    fn rect(&mut self, mark: u64, color: Color, matrix: &Matrix) -> bool {
        self.put([mark]);
        self.color(color);
        self.matrix(matrix);
        true
    }
}

/// Whether the colour transform leaves every pixel transparent.
fn is_clear(t: &Transform) -> bool {
    let c = &t.color_transform;
    c.a_multiply.get() <= 0 && c.a_add <= 0
}

/// [`skipping_unchanged`]'s renderer.
pub(crate) struct Unchanged {
    inner: Box<dyn RenderBackend>,
    /// What the target holds, when that is known.
    last: Option<Picture>,
    drawn: u64,
}

impl Unchanged {
    /// The pictures handed on so far.
    pub(crate) fn drawn(&self) -> u64 {
        self.drawn
    }

    /// The next picture is drawn, changed or not.
    pub(crate) fn forget(&mut self) {
        self.last = None;
    }
}

/// `inner`, not asked to draw a picture its target already holds.
pub fn skipping_unchanged(inner: Box<dyn RenderBackend>) -> Box<dyn RenderBackend> {
    Box::new(Unchanged {
        inner,
        last: None,
        drawn: 0,
    })
}

impl RenderBackend for Unchanged {
    fn submit_frame(
        &mut self,
        clear: Color,
        commands: CommandList,
        cache_entries: Vec<BitmapCacheEntry>,
    ) {
        let mut picture = Picture::default();
        picture.color(clear);
        // A bitmap to be drawn anew first changes what its name shows.
        let settled = picture.list(&commands) && cache_entries.is_empty();
        if settled && self.last.as_ref().is_some_and(|l| l.words == picture.words) {
            return;
        }
        self.last = settled.then_some(picture);
        self.drawn += 1;
        self.inner.submit_frame(clear, commands, cache_entries);
    }

    fn viewport_dimensions(&self) -> ViewportDimensions {
        self.inner.viewport_dimensions()
    }

    fn set_viewport_dimensions(&mut self, dimensions: ViewportDimensions) {
        // The target is a new one.
        self.forget();
        self.inner.set_viewport_dimensions(dimensions);
    }

    fn register_shape(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
    ) -> ShapeHandle {
        self.inner.register_shape(shape, bitmap_source)
    }

    fn register_shape_with_scale(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
        scale: f32,
    ) -> ShapeHandle {
        self.inner
            .register_shape_with_scale(shape, bitmap_source, scale)
    }

    fn render_offscreen(
        &mut self,
        handle: BitmapHandle,
        commands: CommandList,
        quality: StageQuality,
        bounds: PixelRegion,
    ) -> Option<Box<dyn SyncHandle>> {
        self.forget();
        self.inner
            .render_offscreen(handle, commands, quality, bounds)
    }

    fn apply_filter(
        &mut self,
        source: BitmapHandle,
        source_point: (u32, u32),
        source_size: (u32, u32),
        destination: BitmapHandle,
        dest_point: (i32, i32),
        filter: Filter,
    ) -> Option<Box<dyn SyncHandle>> {
        self.forget();
        self.inner.apply_filter(
            source,
            source_point,
            source_size,
            destination,
            dest_point,
            filter,
        )
    }

    fn is_filter_supported(&self, filter: &Filter) -> bool {
        self.inner.is_filter_supported(filter)
    }

    fn is_offscreen_supported(&self) -> bool {
        self.inner.is_offscreen_supported()
    }

    fn create_empty_texture(
        &mut self,
        width: NonZeroU32,
        height: NonZeroU32,
    ) -> Result<BitmapHandle, Error> {
        self.inner.create_empty_texture(width, height)
    }

    fn register_bitmap(&mut self, bitmap: Bitmap<'_>) -> Result<BitmapHandle, Error> {
        self.inner.register_bitmap(bitmap)
    }

    fn update_texture(
        &mut self,
        handle: &BitmapHandle,
        bitmap: Bitmap<'_>,
        region: PixelRegion,
    ) -> Result<(), Error> {
        self.forget();
        self.inner.update_texture(handle, bitmap, region)
    }

    fn create_context3d(&mut self, profile: Context3DProfile) -> Result<Box<dyn Context3D>, Error> {
        self.inner.create_context3d(profile)
    }

    fn debug_info(&self) -> Cow<'static, str> {
        self.inner.debug_info()
    }

    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn set_quality(&mut self, quality: StageQuality) {
        self.forget();
        self.inner.set_quality(quality);
    }

    fn compile_pixelbender_shader(
        &mut self,
        shader: PixelBenderShader,
    ) -> Result<PixelBenderShaderHandle, Error> {
        self.inner.compile_pixelbender_shader(shader)
    }

    fn run_pixelbender_shader(
        &mut self,
        handle: PixelBenderShaderHandle,
        arguments: &[PixelBenderShaderArgument],
        target: &PixelBenderTarget,
    ) -> Result<PixelBenderOutput, Error> {
        self.forget();
        self.inner.run_pixelbender_shader(handle, arguments, target)
    }

    fn resolve_sync_handle(
        &mut self,
        handle: Box<dyn SyncHandle>,
        with_rgba: RgbaBufRead,
    ) -> Result<(), Error> {
        self.inner.resolve_sync_handle(handle, with_rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruffle_render::backend::{ShapeHandle, ShapeHandleImpl};
    use ruffle_render::commands::CommandList;
    use swf::Fixed8;

    #[derive(Debug)]
    struct Shape;
    impl ShapeHandleImpl for Shape {}

    fn shape(handle: &ShapeHandle, alpha: f32, x: f64) -> Command {
        let mut transform = Transform::default();
        transform.color_transform.a_multiply = Fixed8::from_f32(alpha);
        transform.matrix.tx = swf::Twips::from_pixels(x);
        Command::RenderShape {
            shape: handle.clone(),
            transform,
        }
    }

    fn list(commands: Vec<Command>) -> CommandList {
        let mut list = CommandList::new();
        list.commands = commands;
        list
    }

    fn words(commands: Vec<Command>) -> Option<Vec<u64>> {
        let mut picture = Picture::default();
        picture.list(&list(commands)).then_some(picture.words)
    }

    #[test]
    fn a_clear_shape_counts_only_in_the_drawing_of_a_mask() {
        let handle = ShapeHandle(Arc::new(Shape));
        let at = |x| words(vec![shape(&handle, 0.0, x)]);
        assert_eq!(at(0.0), at(5.0), "clear: nothing drawn wherever it is");
        let masked = |x| {
            words(vec![
                Command::PushMask,
                shape(&handle, 0.0, x),
                Command::ActivateMask,
                Command::DeactivateMask,
                shape(&handle, 0.0, x),
                Command::PopMask,
            ])
        };
        assert_ne!(
            masked(0.0),
            masked(5.0),
            "a mask's shape cuts however clear"
        );
        let under = |x| {
            words(vec![
                Command::PushMask,
                Command::ActivateMask,
                shape(&handle, 0.0, x),
            ])
        };
        assert_eq!(under(0.0), under(5.0), "clear under a mask");
    }

    #[test]
    fn a_blends_own_mask_does_not_end_the_one_it_is_drawn_in() {
        let handle = ShapeHandle(Arc::new(Shape));
        let inner = || {
            list(vec![
                Command::PushMask,
                Command::ActivateMask,
                Command::DeactivateMask,
                Command::PopMask,
            ])
        };
        let at = |x| {
            words(vec![
                Command::PushMask,
                Command::Blend(inner(), RenderBlendMode::Builtin(swf::BlendMode::Layer)),
                shape(&handle, 0.0, x),
                Command::ActivateMask,
            ])
        };
        assert_ne!(at(0.0), at(5.0));
    }

    #[test]
    fn a_shader_blend_is_never_left_as_it_was() {
        let shader = PixelBenderShaderHandle(Arc::new(Shader));
        let blend = Command::Blend(list(Vec::new()), RenderBlendMode::Shader(shader));
        assert_eq!(words(vec![blend]), None);
    }

    #[derive(Debug)]
    struct Shader;
    impl ruffle_render::pixel_bender::PixelBenderShaderImpl for Shader {
        fn parsed_shader(&self) -> &PixelBenderShader {
            unreachable!("not looked at")
        }
    }
}
