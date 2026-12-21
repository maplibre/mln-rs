use std::f64::consts::PI;

use glam::{DMat3, DMat4, DVec2, DVec3};
use mln_gfx::color_mode::ColorMode;
use mln_gfx::cull_face_mode::CullFaceMode;
use mln_gfx::gpu::{Gpu, Scissor, ShaderKey};
use mln_gfx::projection_variant::ProjectionVariant;
use mln_gfx::{AttributeDataType, DepthMaskType, DrawMode, Size};
use mln_style::color::Color;
use mln_style::geo::WrapMode;
use mln_style::types::LightAnchorType;

use crate::camera::View;
use crate::draw::context::Context;
use crate::draw::draws::{Depth, Draw, SingleDraw, SubLayer};
use crate::draw::indexes::DrawIndexes;
use crate::draw::objects::{DrawGeometry, Mesh, Textures, raw_vertices};
use crate::draw::range::DrawRange;
use crate::draw::vertex_attribute::Uniforms;
use crate::render::light::EvaluatedLight;
use crate::render::paint_parameters::PaintParameters;
use crate::render::sky::EvaluatedSky;
use crate::render::static_data::RenderStaticData;
use crate::shaders::programs;
use crate::shaders::ubo::{AtmospherePropsUBO, SkyPropsUBO};

/// A draw of `shader`, which reads the view's corners as the vertex attribute
/// `vertex_attribute`, in the translucent pass at `depth`.
fn fullscreen_draw(
    context: &mut Context,
    shader: ShaderKey,
    vertex_attribute: &'static str,
    depth: Depth,
) -> SingleDraw {
    let corners: [[i16; 2]; 4] = [[-1, -1], [1, -1], [-1, 1], [1, 1]];
    let vertices = bytemuck::cast_slice(&corners).to_vec();
    let geometry = DrawGeometry {
        vertices: raw_vertices(vertex_attribute, vertices, corners.len(), AttributeDataType::Short2),
        vertex_count: corners.len(),
        mode: DrawMode::Triangles(),
        indexes: DrawIndexes::new(RenderStaticData::quad_triangle_indices()),
        ranges: vec![DrawRange::indexes(6)],
        instances: None,
    };
    let mesh =
        Mesh::new(context, shader, ColorMode::alpha_blended(), CullFaceMode::disabled(), geometry, Textures::default());
    SingleDraw::new(mesh, Draw { depth, ..Draw::DEFAULT })
}

/// The direction of the sun in the globe's frame, where the atmosphere traces
/// its rays (`get_inverse_globe_view_projection_matrix`). A map-anchored light
/// is fixed to the globe, so its direction is already in that frame. A
/// viewport-anchored light is fixed to the view, so it goes back through the
/// globe's rotation into the view, inverted.
fn sun_position(light: &EvaluatedLight, state: &View, blend: f32) -> [f32; 4] {
    let position = light.position.uniform().cartesian();
    let mut sun = -DVec3::new(f64::from(position[0]), f64::from(position[1]), f64::from(position[2]));

    if *light.anchor.uniform() == LightAnchorType::Viewport {
        let center = state.center(WrapMode::Unwrapped);
        let view_to_globe = DMat3::from_rotation_y(center.longitude() * PI / 180.0)
            * DMat3::from_rotation_x(-center.latitude() * PI / 180.0)
            * DMat3::from_rotation_z(-state.bearing_rad())
            * DMat3::from_rotation_x(state.pitch())
            * DMat3::from_rotation_z(-state.roll())
            * DMat3::from_rotation_z(state.north_orientation_angle());
        sun = view_to_globe * sun;
    }

    sun.normalize_or_zero().as_vec3().extend(blend).to_array()
}

/// Padding in device pixels added around computed sky and atmosphere scissor
/// rects so rasterization near the horizon or limb never clips boundary pixels.
const SCISSOR_PAD: f64 = 2.0;

fn intersect_scissor(a: Scissor, b: Scissor) -> Scissor {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.x.saturating_add(a.width).min(b.x.saturating_add(b.width));
    let y1 = a.y.saturating_add(a.height).min(b.y.saturating_add(b.height));
    Scissor { x: x0, y: y0, width: x1.saturating_sub(x0), height: y1.saturating_sub(y0) }
}

/// Conservative screen-space scissor covering the flat-Mercator sky half-plane
/// (`dot(pixel - horizon, normal) > 0`), padded by 2 px and intersected with
/// `frame_scissor`. Returns `None` when the horizon lies completely off-screen
/// or outside `frame_scissor`.
fn mercator_sky_scissor(
    viewport_size: Size,
    frame_scissor: Scissor,
    normal: DVec2,
    horizon_distance: f64,
) -> Option<Scissor> {
    let clipped_frame = frame_scissor.clamp(viewport_size);
    if clipped_frame.is_empty() {
        return None;
    }
    let w = f64::from(viewport_size.width);
    let h = f64::from(viewport_size.height);
    let (nx, ny) = (normal.x, normal.y);
    if horizon_distance.is_nan() || !nx.is_finite() || !ny.is_finite() {
        return Some(clipped_frame);
    }
    if 0.5 * w * nx.abs() + 0.5 * h * ny.abs() - horizon_distance <= 0.0 {
        return None;
    }

    let signed = |px: f64, py: f64| (px - 0.5 * w) * nx + (py - 0.5 * h) * ny - horizon_distance;
    let mut min_px = f64::INFINITY;
    let mut max_px = f64::NEG_INFINITY;
    let mut min_py = f64::INFINITY;
    let mut max_py = f64::NEG_INFINITY;
    let mut include = |px: f64, py: f64| {
        min_px = min_px.min(px);
        max_px = max_px.max(px);
        min_py = min_py.min(py);
        max_py = max_py.max(py);
    };
    for (px, py) in [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)] {
        if signed(px, py) >= 0.0 {
            include(px, py);
        }
    }
    if ny != 0.0 {
        let py_left = 0.5 * h + (horizon_distance + 0.5 * w * nx) / ny;
        if (0.0..=h).contains(&py_left) {
            include(0.0, py_left);
        }
        let py_right = 0.5 * h + (horizon_distance - 0.5 * w * nx) / ny;
        if (0.0..=h).contains(&py_right) {
            include(w, py_right);
        }
    }
    if nx != 0.0 {
        let px_bottom = 0.5 * w + (horizon_distance + 0.5 * h * ny) / nx;
        if (0.0..=w).contains(&px_bottom) {
            include(px_bottom, 0.0);
        }
        let px_top = 0.5 * w + (horizon_distance - 0.5 * h * ny) / nx;
        if (0.0..=w).contains(&px_top) {
            include(px_top, h);
        }
    }
    if !min_px.is_finite() || !min_py.is_finite() {
        return None;
    }

    // Shader `pixel.y` increases bottom-to-top (`(ndc_y * 0.5 + 0.5) * h`),
    // while `Scissor::y` is top-left (`sy = h - py`).
    let sx0 = (min_px.floor() - SCISSOR_PAD).clamp(0.0, w) as u32;
    let sx1 = (max_px.ceil() + SCISSOR_PAD).clamp(0.0, w) as u32;
    let sy0 = ((h - max_py).floor() - SCISSOR_PAD).clamp(0.0, h) as u32;
    let sy1 = ((h - min_py).ceil() + SCISSOR_PAD).clamp(0.0, h) as u32;
    let rect = Scissor { x: sx0, y: sy0, width: sx1.saturating_sub(sx0), height: sy1.saturating_sub(sy0) };
    let scissor = intersect_scissor(rect, clipped_frame);
    (!scissor.is_empty()).then_some(scissor)
}

/// Conservative screen-space scissor covering the globe + atmosphere bounding
/// sphere (`r = 1.0 + ATMOSPHERE_HEIGHT`), padded by 2 px and intersected with
/// `frame_scissor`. Falls back to `frame_scissor` when the camera is inside or
/// near the sphere or the sphere crosses the camera eye plane.
fn atmosphere_scissor(view: &View, camera: DVec3, viewport_size: Size, frame_scissor: Scissor) -> Scissor {
    let clipped_frame = frame_scissor.clamp(viewport_size);
    let radius = 1.0 + ATMOSPHERE_HEIGHT;
    if camera.length() <= radius * 1.01 {
        return clipped_frame;
    }
    let vp = view.globe_view_projection_matrix();
    let row_x = vp.row(0);
    let row_y = vp.row(1);
    let row_w = vp.row(3);
    let (mx, tx) = (row_x.truncate(), row_x.w);
    let (my, ty) = (row_y.truncate(), row_y.w);
    let (mw, tw) = (row_w.truncate(), row_w.w);

    // Every point on the sphere must lie strictly in front of the camera eye
    // plane (`W(p) = mw · p + tw > 0` for all `|p| <= radius`).
    let w_min = tw - radius * mw.length();
    if !w_min.is_finite() || w_min <= 1e-6 {
        return clipped_frame;
    }
    let r2 = radius * radius;
    let a = tw * tw - r2 * mw.length_squared();
    if !a.is_finite() || a <= 0.0 {
        return clipped_frame;
    }
    let axis_bounds = |m: DVec3, t: f64| -> Option<(f64, f64)> {
        let b = t * tw - r2 * m.dot(mw);
        let c = t * t - r2 * m.length_squared();
        let root = (b * b - a * c).max(0.0).sqrt();
        let lo = (b - root) / a;
        let hi = (b + root) / a;
        (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
    };
    let (Some((ndc_x0, ndc_x1)), Some((ndc_y0, ndc_y1))) = (axis_bounds(mx, tx), axis_bounds(my, ty)) else {
        return clipped_frame;
    };

    let w = f64::from(viewport_size.width);
    let h = f64::from(viewport_size.height);
    let x0 = (((ndc_x0 * 0.5 + 0.5) * w).floor() - SCISSOR_PAD).clamp(0.0, w) as u32;
    let x1 = (((ndc_x1 * 0.5 + 0.5) * w).ceil() + SCISSOR_PAD).clamp(0.0, w) as u32;
    let y0 = (((0.5 - 0.5 * ndc_y1) * h).floor() - SCISSOR_PAD).clamp(0.0, h) as u32;
    let y1 = (((0.5 - 0.5 * ndc_y0) * h).ceil() + SCISSOR_PAD).clamp(0.0, h) as u32;
    let rect = Scissor { x: x0, y: y0, width: x1.saturating_sub(x0), height: y1.saturating_sub(y0) };
    intersect_scissor(rect, clipped_frame)
}

/// The atmosphere's height in the globe's radii: 100 km over the Earth's.
const ATMOSPHERE_HEIGHT: f64 = 100_000.0 / 6_371_000.0;

/// How much of the atmosphere's glow shows from a camera `altitude` radii
/// above sea level. Seen from inside, the atmosphere is the sky rather than a
/// glow around the planet: none of it shows within its height, and all of it
/// from ten times its height up, eased between.
fn atmosphere_altitude_blend(altitude: f64) -> f64 {
    let x = ((altitude - ATMOSPHERE_HEIGHT) / (9.0 * ATMOSPHERE_HEIGHT)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn color_components(color: &Color) -> [f32; 4] {
    color.to_premultiplied()
}

/// Owns the source-independent fullscreen passes used by the root `sky` style property.
///
/// The sky is rendered before style layers: above a flat horizon on Mercator,
/// and above the planet's limb on the globe, where it shows only from within
/// the atmosphere. The physical atmosphere is rendered after them, against the
/// globe depth prepass, so the planet correctly occludes it.
#[derive(Default)]
pub(crate) struct SkyPass {
    sky: Option<SingleDraw>,
    sky_visible: bool,
    sky_scissor: Option<Scissor>,
    atmosphere: Option<SingleDraw>,
    atmosphere_scissor: Option<Scissor>,
}

impl SkyPass {
    pub(crate) fn update(
        &mut self,
        gpu: &mut dyn Gpu,
        parameters: &mut PaintParameters<'_>,
        evaluated: Option<&EvaluatedSky>,
    ) {
        let state = parameters.view();
        let viewport_size = parameters.renderable_size;
        let frame_scissor = parameters.frame_scissor;
        let pixel_ratio = parameters.pixel_ratio;
        let light = parameters.light;
        let context = &mut *parameters.context;

        let Some(evaluated) = evaluated.filter(|_| !viewport_size.is_empty()) else {
            self.sky = None;
            self.sky_visible = false;
            self.sky_scissor = None;
            self.atmosphere = None;
            self.atmosphere_scissor = None;
            return;
        };

        let projection_transition = state.projection_transition().clamp(0.0, 1.0);
        let sky_blend = projection_transition as f32;
        let globe_camera = state.is_globe().then(|| state.globe_camera_position());
        let camera_altitude = globe_camera.map(|camera| camera.length() - 1.0);
        let atmosphere_blend =
            *evaluated.atmosphere_blend.uniform() * camera_altitude.map_or(0.0, atmosphere_altitude_blend) as f32;

        let sky_color = color_components(evaluated.sky_color.uniform());
        let horizon_color = color_components(evaluated.horizon_color.uniform());
        let horizon_distance = state.sky_horizon() * f64::from(pixel_ratio);
        let normal_dvec = state.up_the_map();

        let sky_transparent = sky_color[3] == 0.0 && horizon_color[3] == 0.0;
        let sky_above_globe_atmosphere =
            sky_blend >= 1.0 && camera_altitude.is_some_and(|alt| alt >= 10.0 * ATMOSPHERE_HEIGHT);

        let sky_scissor = if sky_transparent || sky_above_globe_atmosphere {
            None
        } else if sky_blend == 0.0 {
            mercator_sky_scissor(viewport_size, frame_scissor, normal_dvec, horizon_distance)
        } else {
            let clipped = frame_scissor.clamp(viewport_size);
            (!clipped.is_empty()).then_some(clipped)
        };

        if let Some(scissor) = sky_scissor {
            let sky = self.sky.get_or_insert_with(|| {
                let shader = context.shader_key(&programs::SKY, Uniforms::default(), ProjectionVariant::Mercator);
                let depth = Depth::Layer { sub_layer: SubLayer::L0, mask: DepthMaskType::ReadWrite };
                fullscreen_draw(context, shader, "pos", depth)
            });
            let normal = normal_dvec.as_vec2().to_array();
            let horizon = [
                (f64::from(viewport_size.width) * 0.5 + f64::from(normal[0]) * horizon_distance) as f32,
                (f64::from(viewport_size.height) * 0.5 + f64::from(normal[1]) * horizon_distance) as f32,
            ];
            // The rays go from the camera, so the matrix moves it to the origin
            // in f64, where the unit sphere's coordinates of the camera and of
            // points a pixel from it would round to the same f32s.
            let (inv_view_projection, globe_center) = match globe_camera {
                Some(camera) => (
                    DMat4::from_translation(-camera) * state.inverse_globe_view_projection_matrix(),
                    (-camera).as_vec3().extend(0.0),
                ),
                None => (DMat4::IDENTITY, glam::Vec4::ZERO),
            };
            let props = SkyPropsUBO {
                sky_color,
                horizon_color,
                horizon,
                horizon_normal: normal,
                viewport_size: [viewport_size.width as f32, viewport_size.height as f32],
                sky_horizon_blend: *evaluated.sky_horizon_blend.uniform() * viewport_size.height as f32 * 0.5,
                sky_blend,
                inv_view_projection: inv_view_projection.as_mat4().to_cols_array(),
                globe_center: globe_center.to_array(),
                pixels_per_radian: state.camera_to_center_distance() as f32,
                pixel_ratio,
                atmosphere_blend,
                pad0: 0.0,
            };
            sky.block(&props).write(gpu, context, ());
            self.sky_visible = true;
            self.sky_scissor = Some(scissor);
        } else {
            self.sky_visible = false;
            self.sky_scissor = None;
        }

        let atmosphere_blend = atmosphere_blend * sky_blend;
        let Some(camera) = globe_camera.filter(|_| atmosphere_blend > 0.0) else {
            self.atmosphere = None;
            self.atmosphere_scissor = None;
            return;
        };

        let scissor = atmosphere_scissor(state, camera, viewport_size, frame_scissor);
        if scissor.is_empty() {
            self.atmosphere = None;
            self.atmosphere_scissor = None;
            return;
        }

        let atmosphere = self.atmosphere.get_or_insert_with(|| {
            let shader = context.shader_key(&programs::ATMOSPHERE, Uniforms::default(), ProjectionVariant::Globe);
            fullscreen_draw(context, shader, "pos", Depth::Volume { mask: DepthMaskType::ReadOnly })
        });

        let props = AtmospherePropsUBO {
            inv_view_projection: state.inverse_globe_view_projection_matrix().as_mat4().to_cols_array(),
            camera_position: camera.as_vec3().extend(0.0).to_array(),
            sun_position: sun_position(light, state, atmosphere_blend),
        };
        atmosphere.block(&props).write(gpu, context, ());
        self.atmosphere_scissor = Some(scissor);
    }

    /// The sky, which draws before the layers, if the frame draws it.
    #[must_use]
    pub(crate) fn sky(&mut self) -> Option<&mut SingleDraw> {
        self.sky_visible.then_some(self.sky.as_mut()).flatten()
    }

    /// The globe's atmosphere, which draws after the layers, if the frame
    /// draws it.
    #[must_use]
    pub(crate) fn atmosphere(&mut self) -> Option<&mut SingleDraw> {
        self.atmosphere.as_mut()
    }

    /// Renders the sky into the open pass with its computed scissor rect.
    pub(crate) fn render_sky(&mut self, gpu: &mut dyn Gpu, parameters: &mut PaintParameters<'_>) {
        if !self.sky_visible {
            return;
        }
        let Some(sky) = &mut self.sky else {
            return;
        };
        let prev_scissor = parameters.pass_state.scissor_rect;
        if let Some(scissor) = self.sky_scissor {
            parameters.pass_state.scissor_rect = scissor;
        }
        sky.render(gpu, parameters);
        parameters.pass_state.scissor_rect = prev_scissor;
    }

    /// Renders the atmosphere into the open pass with its computed scissor rect.
    pub(crate) fn render_atmosphere(&mut self, gpu: &mut dyn Gpu, parameters: &mut PaintParameters<'_>) {
        let Some(atmosphere) = &mut self.atmosphere else {
            return;
        };
        let prev_scissor = parameters.pass_state.scissor_rect;
        if let Some(scissor) = self.atmosphere_scissor {
            parameters.pass_state.scissor_rect = scissor;
        }
        atmosphere.render(gpu, parameters);
        parameters.pass_state.scissor_rect = prev_scissor;
    }

    #[must_use]
    pub(crate) fn has_sky(&self) -> bool {
        self.sky_visible && self.sky.is_some()
    }

    #[must_use]
    pub(crate) fn has_atmosphere(&self) -> bool {
        self.atmosphere.is_some()
    }
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;
    use glam::Vec3;
    use mln_style::geo::UnwrappedLatLng;
    use mln_style::property::evaluated::Evaluated;
    use mln_style::types::Position;

    use super::*;
    use crate::camera::{NorthOrientation, TransformState};

    /// A viewport light at [1.5, 90, 90] stays on the right of the view. With
    /// north down, that is west of the center: seen from 0°N 0°E, over 0°N
    /// 90°W, which is -x in the globe's frame (+x points to 0°N 90°E, +y to
    /// the North Pole and +z to 0°N 0°E).
    #[test]
    fn a_viewport_light_turns_with_the_north_orientation() {
        let light = EvaluatedLight {
            anchor: Evaluated::Constant(LightAnchorType::Viewport),
            position: Evaluated::Constant(Position::new([1.5, 90.0, 90.0])),
            ..EvaluatedLight::default()
        };
        let mut state = TransformState::default();
        state.set_size(mln_style::size::Size::new(512, 512));
        state.set_lat_lng_zoom(&UnwrappedLatLng::new(0.0, 0.0).unwrap(), 1.0);
        state.set_north_orientation(NorthOrientation::Downwards);
        let sun = Vec3::from_slice(&sun_position(&light, state.view(), 1.0));
        assert_abs_diff_eq!(Vec3::new(-1.0, 0.0, 0.0), sun, epsilon = 1e-5);
    }

    #[test]
    fn mercator_sky_scissor_skips_offscreen_and_handles_pitch_roll_and_clip() {
        let size = Size::new(512, 512);
        let whole = Scissor::whole(size);

        // Horizon completely above the viewport -> skipped.
        assert_eq!(mercator_sky_scissor(size, whole, DVec2::new(0.0, 1.0), 256.0), None);
        assert_eq!(mercator_sky_scissor(size, whole, DVec2::new(0.0, 1.0), 400.0), None);

        // Upright pitched Mercator: sky band at the top of the screen (`y = 0`).
        let top = mercator_sky_scissor(size, whole, DVec2::new(0.0, 1.0), 100.0).expect("visible");
        assert_eq!(top, Scissor { x: 0, y: 0, width: 512, height: 158 });

        // Upside-down (`north = Downwards` or `roll = 180°`): sky band at bottom.
        let bottom = mercator_sky_scissor(size, whole, DVec2::new(0.0, -1.0), 100.0).expect("visible");
        assert_eq!(bottom, Scissor { x: 0, y: 354, width: 512, height: 158 });

        // 90° roll: sky band along the left edge.
        let left = mercator_sky_scissor(size, whole, DVec2::new(-1.0, 0.0), 100.0).expect("visible");
        assert_eq!(left, Scissor { x: 0, y: 0, width: 158, height: 512 });

        // 45° roll: tight AABB around upper-left corner triangle, intersected with frame scissor.
        let diag = DVec2::new(-std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2);
        let rolled = mercator_sky_scissor(size, whole, diag, 200.0).expect("visible");
        assert_eq!(rolled.x, 0);
        assert_eq!(rolled.y, 0);
        assert!(rolled.width < 300 && rolled.height < 300, "rolled scissor should be tight: {rolled:?}");

        // Intersection with a lower frame scissor hides a top sky band completely.
        let lower_frame = Scissor { x: 0, y: 200, width: 512, height: 312 };
        assert_eq!(mercator_sky_scissor(size, lower_frame, DVec2::new(0.0, 1.0), 100.0), None);
    }

    #[test]
    fn atmosphere_scissor_bounds_sphere_and_falls_back_near_surface() {
        use crate::camera::ViewProjection;
        use crate::geo::EdgeInsets;

        let globe_state = |zoom: f64, pitch: f64, roll: f64, padding: EdgeInsets, north: NorthOrientation| {
            let mut state = TransformState::default();
            state.set_size(mln_style::size::Size::new(512, 512));
            state.set_projection(ViewProjection::vertical_perspective());
            state.set_padding(&padding);
            state.set_north_orientation(north);
            state.set_lat_lng_zoom(&UnwrappedLatLng::new(20.0, -30.0).unwrap(), zoom);
            state.set_pitch(pitch.to_radians());
            state.set_roll(roll.to_radians());
            state
        };

        let size = Size::new(512, 512);
        let whole = Scissor::whole(size);

        // Far globe at zoom 0: scissor must be strictly smaller than full screen
        // and must contain every projected point on the r = 1 + ATMOSPHERE_HEIGHT sphere.
        for (pitch, roll, padding, north) in [
            (0.0, 0.0, EdgeInsets::default(), NorthOrientation::Upwards),
            (30.0, 25.0, EdgeInsets::new(40.0, 80.0, 10.0, 0.0), NorthOrientation::Upwards),
            (20.0, 0.0, EdgeInsets::default(), NorthOrientation::Rightwards),
        ] {
            let state = globe_state(0.0, pitch, roll, padding, north);
            let view = state.view();
            let camera = view.globe_camera_position();
            let scissor = atmosphere_scissor(view, camera, size, whole);
            assert!(
                scissor.width < size.width || scissor.height < size.height,
                "zoom 0 globe scissor should tighten viewport: {scissor:?}"
            );
            let vp = view.globe_view_projection_matrix();
            let r = 1.0 + ATMOSPHERE_HEIGHT;
            for i in 0..=16 {
                let theta = PI * f64::from(i) / 16.0;
                for j in 0..32 {
                    let phi = 2.0 * PI * f64::from(j) / 32.0;
                    let p = DVec3::new(r * theta.sin() * phi.cos(), r * theta.cos(), r * theta.sin() * phi.sin());
                    let clip = vp * p.extend(1.0);
                    if clip.w > 0.0 {
                        let ndc_x = clip.x / clip.w;
                        let ndc_y = clip.y / clip.w;
                        let sx = (ndc_x * 0.5 + 0.5) * f64::from(size.width);
                        let sy = (0.5 - 0.5 * ndc_y) * f64::from(size.height);
                        if (0.0..=f64::from(size.width)).contains(&sx) && (0.0..=f64::from(size.height)).contains(&sy) {
                            assert!(
                                sx >= f64::from(scissor.x)
                                    && sx <= f64::from(scissor.x + scissor.width)
                                    && sy >= f64::from(scissor.y)
                                    && sy <= f64::from(scissor.y + scissor.height),
                                "sphere point ({sx:.2}, {sy:.2}) outside scissor {scissor:?}"
                            );
                        }
                    }
                }
            }
        }

        // High zoom (camera very close to/inside atmosphere sphere): falls back to frame_scissor.
        let close = globe_state(10.0, 45.0, 0.0, EdgeInsets::default(), NorthOrientation::Upwards);
        let frame = Scissor { x: 10, y: 20, width: 400, height: 300 };
        assert_eq!(atmosphere_scissor(close.view(), close.view().globe_camera_position(), size, frame), frame);
    }

    #[test]
    fn sky_pass_skips_invisible_sky_cases() {
        use crate::camera::ViewProjection;
        use crate::render::clip_masks::ClipMasks;
        use crate::render::frame::Frame;
        use crate::render::layer_composite::LayerComposite;
        use crate::render::paint_parameters::PaintTarget;

        let make_sky = |sky_a: f32, horizon_a: f32| EvaluatedSky {
            sky_color: Evaluated::Constant(Color::rgba(0.2, 0.4, 0.8, sky_a)),
            horizon_color: Evaluated::Constant(Color::rgba(0.8, 0.9, 1.0, horizon_a)),
            sky_horizon_blend: Evaluated::Constant(0.5),
            atmosphere_blend: Evaluated::Constant(1.0),
            ..EvaluatedSky::default()
        };

        crate::tests::with_context(|gpu, context| {
            let size = Size::new(512, 512);
            let mut clip_masks = ClipMasks::default();
            let mut layer_composite = LayerComposite::default();
            let mut sky_pass = SkyPass::default();
            let target = PaintTarget {
                pixel_ratio: 1.0,
                renderable_size: size,
                scissor_rect: Scissor::whole(size),
                composites_with_frame_depth: false,
            };

            // 1. Flat Mercator pitch 0 -> horizon off-screen -> skipped.
            let mut state = TransformState::default();
            state.set_size(mln_style::size::Size::new(512, 512));
            let frame = Frame::new(state.view(), false, None);
            let mut params = PaintParameters::new(context, &mut clip_masks, &mut layer_composite, &frame, target);
            sky_pass.update(gpu, &mut params, Some(&make_sky(1.0, 1.0)));
            assert!(!sky_pass.has_sky());

            // 2. Pitched Mercator with transparent colors -> skipped.
            state.set_pitch(70.0_f64.to_radians());
            let frame = Frame::new(state.view(), false, None);
            let mut params = PaintParameters::new(context, &mut clip_masks, &mut layer_composite, &frame, target);
            sky_pass.update(gpu, &mut params, Some(&make_sky(0.0, 0.0)));
            assert!(!sky_pass.has_sky());

            // 3. Pitched Mercator with opaque sky -> visible and scissored.
            sky_pass.update(gpu, &mut params, Some(&make_sky(1.0, 1.0)));
            assert!(sky_pass.has_sky());
            let scissor = sky_pass.sky_scissor.expect("scissored sky");
            assert!(scissor.height < size.height, "pitched sky scissor should be tighter than viewport: {scissor:?}");

            // 4. Full globe at zoom 0 (altitude >> 10 * ATMOSPHERE_HEIGHT) -> SKY skipped, ATMOSPHERE active & scissored.
            state.set_projection(ViewProjection::vertical_perspective());
            state.set_lat_lng_zoom(&UnwrappedLatLng::new(0.0, 0.0).unwrap(), 0.0);
            state.set_pitch(0.0);
            let frame = Frame::new(state.view(), false, None);
            let mut params = PaintParameters::new(context, &mut clip_masks, &mut layer_composite, &frame, target);
            sky_pass.update(gpu, &mut params, Some(&make_sky(1.0, 1.0)));
            assert!(!sky_pass.has_sky(), "high-altitude globe should skip SKY");
            assert!(sky_pass.has_atmosphere(), "high-altitude globe should draw ATMOSPHERE");
            let atmo_scissor = sky_pass.atmosphere_scissor.expect("scissored atmosphere");
            assert!(atmo_scissor.width < size.width || atmo_scissor.height < size.height);
        });
    }
}
