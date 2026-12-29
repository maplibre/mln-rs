//! Per-frame shadow map state ([`FrameShadow`]) and GPU target lifecycle
//! ([`ShadowPass`]).

use std::rc::Rc;

use glam::{DMat4, Vec2};
use mln_gfx::Size;
use mln_gfx::gpu::{DepthStencilAttachment, Gpu, StoreOp, TargetFormats, TextureFormat};
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use mln_gfx::texture2d::SamplerState;
use mln_gfx::types::{CompareFunction, TextureFilterType, TextureWrapType};
use smallvec::SmallVec;

use super::fit::{ShadowFit, ShadowFrameReceiver, ShadowParams, ShadowTileReceiver};
use crate::camera::View;
use crate::draw::context::Context;
use crate::draw::identity::SimpleIdentity;
use crate::draw::projection::TileTransform;
use crate::draw::store::{Texture, TextureKey};
use crate::render::light::EvaluatedLight;
use crate::render::paint_parameters::OpenPass;
use crate::render::terrain::TerrainElevation;
use crate::tile::UnwrappedTileID;

/// Depth format for the shadow map: 16-bit normalized depth halves mobile TBDR
/// store bandwidth while giving ~1.5 cm altitude precision per kilometer of slab.
const SHADOW_FORMAT: TextureFormat = TextureFormat::Depth16Unorm;

/// Default shadow map resolution on full-sized hardware-accelerated frames.
const DEFAULT_MAP_SIZE: u32 = 2048;

/// Limit depth storage to 6.75 MiB on narrow, high-density screens.
const COMPACT_MAP_SIZE: u32 = 1536;

/// Reduced shadow map resolution for small viewports or CPU rasterizers.
const SMALL_MAP_SIZE: u32 = 1024;

/// Projection and the parts of the atlas a bounded caster can reach.
pub struct CasterProjection {
    pub(crate) projection: ProjectionUBO,
    pub(crate) near: bool,
    pub(crate) far: bool,
}

/// A frame's active shadow map, fitted light frustum, and tile-matrix helpers.
///
/// Exposed to layers through [`LayerFrame::shadow`](crate::draw::LayerFrame::shadow)
/// whenever shadows are active for the frame.
pub struct FrameShadow {
    map: Texture,
    fit: ShadowFit,
    view: View,
    epoch: u64,
}

impl FrameShadow {
    /// The frame's `Depth16Unorm` shadow map texture, configured with a linear
    /// `LessEqual` hardware comparison sampler.
    #[must_use]
    pub fn map(&self) -> &Texture {
        &self.map
    }

    /// Scalar shadow parameters (effective intensity, ground darkening, and
    /// receiver biases) for this frame.
    #[must_use]
    pub fn params(&self) -> ShadowParams {
        self.fit.params
    }

    /// Builds a [`ProjectionUBO`] that projects `tile_id` (with `transform`'s
    /// layer translation) into the shadow map's clip space for shadow casting.
    #[must_use]
    pub fn caster_projection(&self, tile_id: &UnwrappedTileID, transform: TileTransform) -> ProjectionUBO {
        self.fit.caster_projection(tile_id, &self.view, transform)
    }

    /// Which atlas regions a tile's buffered geometry can touch over the
    /// entire range of heights. Only a flat map has affine tile coordinates.
    #[must_use]
    pub fn bounded_caster(
        &self,
        tile_id: &UnwrappedTileID,
        transform: TileTransform,
        (min, max): ([i16; 2], [i16; 2]),
    ) -> Option<CasterProjection> {
        let projection = self.caster_projection(tile_id, transform);
        if self.view.is_globe() {
            return Some(CasterProjection { projection, near: true, far: true });
        }
        let m = &projection.matrix;
        let lo = Vec2::from_array(min.map(f32::from));
        let hi = Vec2::from_array(max.map(f32::from));
        let x = Vec2::new(m[0], m[1]);
        let y = Vec2::new(m[4], m[5]);
        let z = Vec2::new(m[8], m[9]);
        let [_, _, slope, intercept] = self.fit.frame_receiver.flat_z;
        let center_z = (0.5 - intercept) / slope;
        let center =
            Vec2::new(m[12], m[13]) + x * f32::midpoint(lo.x, hi.x) + y * f32::midpoint(lo.y, hi.y) + z * center_z;
        let radius = x.abs() * ((hi.x - lo.x) * 0.5) + y.abs() * ((hi.y - lo.y) * 0.5) + z.abs() * (0.5 / slope.abs());
        let inner = (center.abs() - radius).max_element();
        let outer = (center.abs() + radius).max_element();
        let near = inner <= 1.0;
        // The far sampler blends in at 0.86 in clip coordinates. Leave
        // room for its linear footprint on either side of the overlap.
        let far = self.cascades() && inner <= super::fit::FAR_SCALE as f32 && outer >= 0.84;
        (near || far).then_some(CasterProjection { projection, near, far })
    }

    /// The depth bias that keeps a flat surface from shadowing itself.
    #[must_use]
    pub fn receiver_bias(&self) -> f32 {
        self.fit.params.depth_bias
    }

    /// Per-frame affine shadow receiver transform shared by all tiles.
    #[must_use]
    pub fn frame_receiver(&self) -> ShadowFrameReceiver {
        self.fit.frame_receiver
    }

    /// Compact per-tile affine shadow coordinates (`32` bytes) paired with
    /// [`frame_receiver`](Self::frame_receiver).
    #[must_use]
    pub fn tile_receiver(&self, tile_id: &UnwrappedTileID, transform: TileTransform) -> ShadowTileReceiver {
        self.fit.tile_receiver(tile_id, &self.view, transform)
    }

    /// The fitted frustum parameters for engine-internal passes (ground shadows).
    pub(crate) fn fit(&self) -> &ShadowFit {
        &self.fit
    }

    pub(crate) fn cascades(&self) -> bool {
        self.fit.cascades
    }

    /// Map the near projection to the left square of the atlas and the
    /// concentric far projection to the smaller square on the right.
    pub(crate) fn atlas_projection(projection: &mut ProjectionUBO, far: bool) {
        let (x, y, translate) = if far {
            let scale = 1.0 / super::fit::FAR_SCALE as f32;
            (scale / 3.0, scale / 2.0, 2.0 / 3.0)
        } else {
            (2.0 / 3.0, 1.0, -1.0 / 3.0)
        };
        for matrix in [&mut projection.matrix, &mut projection.fallback_matrix] {
            for column in matrix.as_chunks_mut::<4>().0 {
                column[0] = x * column[0] + translate * column[3];
                column[1] *= y;
            }
        }
    }

    /// Monotonic epoch incremented whenever the shadow map texture or fitted
    /// frustum changes, for `RETAIN_DRAWS` invalidation.
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }
}

/// Terrain keeps its identity while the same tiles read the same
/// elevation images with the same decoding and exaggeration.
#[derive(PartialEq)]
struct Casters {
    terrain: Option<u64>,
    groups: SmallVec<[SimpleIdentity; 4]>,
}

/// Owns the renderer's shadow map texture across frames and builds the
/// depth-only shadow pass when shadows are active.
#[derive(Default)]
pub(crate) struct ShadowPass {
    texture: Option<(Texture, Size)>,
    last_fit: Option<(ShadowFit, TextureKey, f64, f64)>,
    epoch: u64,
    active_size: Option<Size>,
    has_casters: bool,
    /// Revisions of all retained caster groups, including the empty set.
    requested: Option<Casters>,
    rendered: Option<Casters>,
}

impl ShadowPass {
    /// Updates the shadow map for the current frame.
    ///
    /// Returns `None` and releases the shadow map texture when `enabled` is
    /// false (e.g. `MapMode::Tile` or no layer casts shadows) or when the light
    /// produces no visible shadows (`shadow-intensity == 0`,
    /// `light.intensity == 0`, or sun at/below the horizon).
    #[expect(
        clippy::too_many_arguments,
        reason = "shadow pass update takes frame state, elevation slab, and enable flag"
    )]
    pub(crate) fn update(
        &mut self,
        context: &mut Context,
        view: &View,
        light: &EvaluatedLight,
        proj_matrix: &DMat4,
        renderable_size: Size,
        ground: Option<&TerrainElevation>,
        content_elevation_m: (f64, f64),
        enabled: bool,
    ) -> Option<Rc<FrameShadow>> {
        if !enabled {
            self.clear();
            return None;
        }
        let caps = *context.caps();
        // With no elevated features, the coarser terrain grid sets the
        // useful resolution. Save the bandwidth of the full city atlas.
        let terrain_only = ground.is_some() && content_elevation_m == (0.0, 0.0);
        let target_size = if terrain_only
            || caps.cpu_rasterizer
            || caps.max_texture_size < DEFAULT_MAP_SIZE * 3 / 2
            || renderable_size.width.max(renderable_size.height) <= 512
        {
            SMALL_MAP_SIZE
        } else if view.size().width.min(view.size().height) <= 512 {
            COMPACT_MAP_SIZE
        } else {
            DEFAULT_MAP_SIZE
        }
        .min(caps.max_texture_size);

        let Some(mut fit) = ShadowFit::compute(
            view,
            light,
            proj_matrix,
            ground,
            content_elevation_m,
            target_size,
            caps.clip_depth,
            caps.framebuffer_origin,
        ) else {
            self.clear();
            return None;
        };

        fit.cascades &= target_size % 4 == 0 && target_size + target_size / 2 <= caps.max_texture_size;
        let width = if fit.cascades { target_size + target_size / 2 } else { target_size };
        let size = Size::new(width, target_size);
        let map = self.texture(context, size);
        let key = map.key();
        let changed = match &self.last_fit {
            Some((prev_fit, prev_key, scale, transition)) => {
                *prev_fit != fit
                    || *prev_key != key
                    || *scale != view.scale()
                    || *transition != view.projection_transition()
            }
            None => true,
        };
        if changed {
            self.epoch = self.epoch.wrapping_add(1);
            self.last_fit = Some((fit.clone(), key, view.scale(), view.projection_transition()));
            self.invalidate();
        }
        self.active_size = Some(size);
        self.has_casters = true;
        self.requested = None;

        Some(Rc::new(FrameShadow { map, fit, view: view.clone(), epoch: self.epoch }))
    }

    /// Track the exact draws that produce the atlas, independent of
    /// camera-only work such as label placement and fading.
    pub(crate) fn set_casters(&mut self, terrain: Option<u64>, groups: SmallVec<[SimpleIdentity; 4]>) -> bool {
        self.has_casters = terrain.is_some() || !groups.is_empty();
        self.requested = Some(Casters { terrain, groups });
        self.has_casters
    }

    pub(crate) fn finish_pass(&mut self) {
        self.rendered = self.requested.take();
    }

    /// A failed submission leaves the contents of the atlas unknown.
    pub(crate) fn invalidate(&mut self) {
        self.rendered = None;
    }

    /// Target formats of the depth-only shadow pass when active and casting.
    #[must_use]
    pub(crate) fn targets(&self) -> Option<TargetFormats> {
        self.active_size.filter(|_| self.has_casters).map(|_| TargetFormats::single(None, Some(SHADOW_FORMAT)))
    }

    /// Begins the depth-only shadow pass descriptor, creating the GPU texture if
    /// needed. Returns `None` if shadows are inactive, texture creation fails,
    /// or a previous frame rendered the same set of retained draws.
    pub(crate) fn pass(&mut self, gpu: &mut dyn Gpu, context: &mut Context) -> Option<OpenPass> {
        let size = self.active_size?;
        if self.requested.is_some() && self.requested == self.rendered {
            return None;
        }
        let (texture, _) = self.texture.as_ref()?;
        let depth_id = match context.create_texture(gpu, texture) {
            Ok(id) => id,
            Err(error) => {
                context.fail(format!("Making the shadow map failed: {error}"));
                return None;
            }
        };
        Some(OpenPass {
            label: "shadow map",
            color: None,
            depth_stencil: Some(DepthStencilAttachment::cleared(depth_id, StoreOp::Store)),
            size,
            targets: TargetFormats::single(None, Some(SHADOW_FORMAT)),
        })
    }

    /// Releases the shadow map texture and marks shadows inactive.
    pub(crate) fn clear(&mut self) {
        if self.last_fit.is_some() {
            self.epoch = self.epoch.wrapping_add(1);
            self.last_fit = None;
        }
        self.texture = None;
        self.active_size = None;
        self.has_casters = false;
        self.invalidate();
    }

    fn texture(&mut self, context: &mut Context, size: Size) -> Texture {
        match &self.texture {
            Some((texture, made)) if *made == size => texture.clone(),
            _ => {
                self.invalidate();
                let texture = context.add_texture_with(|texture| {
                    texture.set_size(size);
                    texture.set_format(SHADOW_FORMAT);
                    texture.set_render_target();
                    texture.set_sampler(SamplerState {
                        filter: TextureFilterType::Linear,
                        wrap_u: TextureWrapType::Clamp,
                        wrap_v: TextureWrapType::Clamp,
                        compare: Some(CompareFunction::LessEqual),
                        ..SamplerState::default()
                    });
                });
                self.texture.insert((texture, size)).0.clone()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mln_style::PropertyEvaluationParameters;
    use mln_style::geo::LatLng;
    use mln_style::light::Light;
    use mln_style::property::value::PropertyValue;
    use mln_style::size::Size as StyleSize;
    use mln_style::types::{LightAnchorType, Position};

    use super::*;
    use crate::camera::transform::Transform;
    use crate::camera::{CameraOptions, ConstrainMode};
    use crate::draw::fake_gpu::FakeGpu;
    use crate::render::light::RenderLight;

    fn test_view(width: u32, height: u32) -> (View, DMat4) {
        let mut transform = Transform::new(ConstrainMode::HeightOnly);
        let _ = transform.resize(StyleSize::new(width, height));
        transform.jump_to(&CameraOptions {
            center: Some(LatLng::new(0.0, 0.0).unwrap()),
            zoom: Some(16.0),
            pitch: Some(45.0),
            ..CameraOptions::default()
        });
        let view = transform.view().clone();
        let proj = view.projection_matrix_with(view.horizon_near_z(), false);
        (view, proj)
    }

    fn eval_light(intensity: f32, shadow_intensity: f32) -> EvaluatedLight {
        let mut light = Light::new();
        light.properties.anchor.value = PropertyValue::Constant(LightAnchorType::Map);
        light.properties.position.value = PropertyValue::Constant(Position::new([1.5, 250.0, 50.0]));
        light.properties.intensity.value = PropertyValue::Constant(intensity);
        light.properties.shadow_intensity.value = PropertyValue::Constant(shadow_intensity);
        let mut render_light = RenderLight::new(Arc::new(light));
        render_light.evaluate(&PropertyEvaluationParameters::new(16.0));
        render_light.evaluated().clone()
    }

    #[test]
    fn shadow_pass_allocates_nothing_when_disabled_or_zero_intensity() {
        let mut gpu = FakeGpu::default();
        let mut context = Context::new(*gpu.caps());
        let mut pass = ShadowPass::default();
        let (view, proj) = test_view(1024, 1024);

        // shadow-intensity == 0
        let light = eval_light(0.5, 0.0);
        assert!(
            pass.update(&mut context, &view, &light, &proj, Size::new(1024, 1024), None, (0.0, 30.0), true).is_none()
        );
        assert!(pass.targets().is_none());
        assert!(pass.pass(&mut gpu, &mut context).is_none());

        // light.intensity == 0
        let light = eval_light(0.0, 1.0);
        assert!(
            pass.update(&mut context, &view, &light, &proj, Size::new(1024, 1024), None, (0.0, 30.0), true).is_none()
        );
        assert!(pass.pass(&mut gpu, &mut context).is_none());

        // No caster layer (`enabled == false`)
        let light = eval_light(0.6, 1.0);
        assert!(
            pass.update(&mut context, &view, &light, &proj, Size::new(1024, 1024), None, (0.0, 30.0), false).is_none()
        );
        assert!(pass.pass(&mut gpu, &mut context).is_none());

        context.tear_down(&mut gpu);
    }

    #[test]
    fn shadow_pass_allocates_depth16_and_releases_when_disabled() {
        let mut gpu = FakeGpu::default();
        let mut context = Context::new(*gpu.caps());
        let mut pass = ShadowPass::default();
        let light = eval_light(0.6, 1.0);

        // Small viewport, 1024 and 512 squares
        let (view_sm, proj_sm) = test_view(256, 256);
        let frame_sm = pass
            .update(&mut context, &view_sm, &light, &proj_sm, Size::new(256, 256), None, (0.0, 30.0), true)
            .expect("active shadow");
        assert_eq!(frame_sm.params().texel_size, 1.0 / SMALL_MAP_SIZE as f32);
        let open = pass.pass(&mut gpu, &mut context).expect("shadow pass");
        assert_eq!(open.size, Size::new(SMALL_MAP_SIZE * 3 / 2, SMALL_MAP_SIZE));
        assert_eq!(open.targets, TargetFormats::single(None, Some(TextureFormat::Depth16Unorm)));

        let (phone, proj) = test_view(390, 844);
        pass.update(&mut context, &phone, &light, &proj, Size::new(1170, 2532), None, (0.0, 30.0), true);
        let open = pass.pass(&mut gpu, &mut context).expect("shadow pass");
        assert_eq!(open.size, Size::new(2304, 1536));

        // Full viewport, 2048 and 1024 squares
        let (view_lg, proj_lg) = test_view(1024, 768);
        let frame_lg = pass
            .update(&mut context, &view_lg, &light, &proj_lg, Size::new(1024, 768), None, (0.0, 30.0), true)
            .expect("active shadow");
        assert_eq!(frame_lg.params().texel_size, 1.0 / DEFAULT_MAP_SIZE as f32);
        let open = pass.pass(&mut gpu, &mut context).expect("shadow pass");
        assert_eq!(open.size, Size::new(DEFAULT_MAP_SIZE * 3 / 2, DEFAULT_MAP_SIZE));

        // Disabling releases the texture and bumps epoch
        let prev_epoch = frame_lg.epoch();
        drop(frame_sm);
        drop(frame_lg);
        let off = eval_light(0.6, 0.0);
        assert!(
            pass.update(&mut context, &view_lg, &off, &proj_lg, Size::new(1024, 768), None, (0.0, 30.0), true)
                .is_none()
        );
        assert!(pass.targets().is_none());
        assert!(pass.texture.is_none());
        assert!(pass.epoch > prev_epoch);

        context.tear_down(&mut gpu);
    }

    #[test]
    fn retained_casters_reuse_depth_until_the_draws_or_texture_change() {
        let mut gpu = FakeGpu::default();
        let mut context = Context::new(*gpu.caps());
        let mut pass = ShadowPass::default();
        let (view, proj) = test_view(800, 600);
        let light = eval_light(0.6, 1.0);
        let mut draws = |group, side, terrain| {
            pass.update(&mut context, &view, &light, &proj, Size::new(side, side), None, (0.0, 100.0), true);
            pass.set_casters(terrain, smallvec::smallvec![group]);
            let needed = pass.pass(&mut gpu, &mut context).is_some();
            if needed {
                pass.finish_pass();
            }
            needed
        };
        let first = SimpleIdentity::new();
        let changed = SimpleIdentity::new();
        assert!(draws(first, 800, None));
        assert!(!draws(first, 800, None));
        assert!(draws(changed, 800, None));
        assert!(draws(changed, 256, None));
        assert!(draws(changed, 256, Some(1)));
        assert!(!draws(changed, 256, Some(1)));
        assert!(draws(changed, 256, Some(2)));
        assert!(draws(first, 256, Some(2)));
        assert!(draws(changed, 256, None));
        context.tear_down(&mut gpu);
    }

    #[test]
    fn empty_shadow_pass_clears_once_and_skips_until_casters_or_invalidation() {
        let mut gpu = FakeGpu::default();
        let mut context = Context::new(*gpu.caps());
        let mut pass = ShadowPass::default();
        let light = eval_light(0.6, 1.0);
        let (view_sm, proj_sm) = test_view(256, 256);
        let (view_lg, proj_lg) = test_view(1024, 768);

        // First empty frame must clear the newly allocated texture.
        assert!(
            pass.update(&mut context, &view_sm, &light, &proj_sm, Size::new(256, 256), None, (0.0, 30.0), true)
                .is_some()
        );
        pass.set_casters(None, SmallVec::new());
        assert!(pass.targets().is_none());
        assert!(pass.pass(&mut gpu, &mut context).is_some());
        pass.finish_pass();

        // Subsequent steady-state empty frames skip the depth pass completely.
        assert!(
            pass.update(&mut context, &view_sm, &light, &proj_sm, Size::new(256, 256), None, (0.0, 30.0), true)
                .is_some()
        );
        pass.set_casters(None, SmallVec::new());
        assert!(pass.pass(&mut gpu, &mut context).is_none());

        // Recreating the texture at a new size forces one clear again.
        assert!(
            pass.update(&mut context, &view_lg, &light, &proj_lg, Size::new(1024, 768), None, (0.0, 30.0), true)
                .is_some()
        );
        pass.set_casters(None, SmallVec::new());
        assert!(pass.pass(&mut gpu, &mut context).is_some());
        pass.finish_pass();

        assert!(
            pass.update(&mut context, &view_lg, &light, &proj_lg, Size::new(1024, 768), None, (0.0, 30.0), true)
                .is_some()
        );
        pass.set_casters(None, SmallVec::new());
        assert!(pass.pass(&mut gpu, &mut context).is_none());

        // Failed submit invalidates the cleared-empty state.
        pass.invalidate();
        assert!(
            pass.update(&mut context, &view_lg, &light, &proj_lg, Size::new(1024, 768), None, (0.0, 30.0), true)
                .is_some()
        );
        pass.set_casters(None, SmallVec::new());
        assert!(pass.pass(&mut gpu, &mut context).is_some());
        pass.finish_pass();

        // Drawing casters dirties the texture, so the next empty frame clears once.
        assert!(
            pass.update(&mut context, &view_lg, &light, &proj_lg, Size::new(1024, 768), None, (0.0, 30.0), true)
                .is_some()
        );
        pass.set_casters(Some(1), SmallVec::new());
        assert!(pass.targets().is_some());
        assert!(pass.pass(&mut gpu, &mut context).is_some());
        pass.finish_pass();

        assert!(
            pass.update(&mut context, &view_lg, &light, &proj_lg, Size::new(1024, 768), None, (0.0, 30.0), true)
                .is_some()
        );
        pass.set_casters(None, SmallVec::new());
        assert!(pass.pass(&mut gpu, &mut context).is_some());
        pass.finish_pass();

        assert!(
            pass.update(&mut context, &view_lg, &light, &proj_lg, Size::new(1024, 768), None, (0.0, 30.0), true)
                .is_some()
        );
        pass.set_casters(None, SmallVec::new());
        assert!(pass.pass(&mut gpu, &mut context).is_none());

        context.tear_down(&mut gpu);
    }
}
