//! The `org.maplibre.building` layer plugin implementation.

use core::f64::consts::{PI, TAU};
use core::mem::offset_of;

use mln_plugin::{
    Alignment, AttributeFormat, Color, ColorMode, Composite, CullFaceMode, CullFaceSide, CullFaceWinding, DepthMode,
    DrawMode, DrawOptions, Draws, Error, EvaluateCx, EvaluatedLayer, Evaluation, FeatureType, Frame, GroundHeights,
    Hit, HitCx, Host, LayerBlend, LayerDesc, LayerInput, LayerInstance, LayerPlugin, LightAnchor, Mesh, MeshDesc,
    PointI16, PrepareCx, Program, ProjectionUbo, PropertyDefault, PropertyDesc, RenderPasses, Result, TILE_EXTENT,
    TerrainMode, TileBuildCx, TileCx, TileGeometry, TileGeometryBuilder, TileId, TileOrder, TileTransform, Vec2,
    VertexAttribute, VertexBinding,
};

use crate::geometry::{RoofOrientation, TileClipBounds, classify_rings, clean_polygon, polygon_centroid};
use crate::mesh::{BuildingVertex, TileMesh};
use crate::program::{BuildingDrawableUbo, BuildingPropsUbo, create_program};
use crate::query::hit_building;
use crate::roof::{ROOF_SHAPE_NAMES, RoofShape, RoofSpec, build_building_mesh};

/// The style layer type name for [`BuildingPlugin`].
pub const LAYER_TYPE: &str = "org.maplibre.building";

/// Mean WGS84 equatorial radius in meters (matches `mln_engine::geo::constants::EARTH_RADIUS_M`).
const EARTH_RADIUS_M: f64 = 6_378_137.0;

/// Clip-space depth setback for translucent depth pre-passes (16 steps of a
/// 24-bit depth buffer, matching `mln-rs` `fill-extrusion`).
const DEPTH_PASS_SETBACK: f32 = 1.0 / (1 << 20) as f32;

// Layout property slots (0-based within layout scope).
const LAYOUT_ROOF_SHAPE: u32 = 0;
const LAYOUT_ROOF_ORIENTATION: u32 = 1;
const LAYOUT_ROOF_DIRECTION: u32 = 2;
const LAYOUT_ROOF_LINES: u32 = 3;

// Paint property slots (0-based within paint scope).
const PAINT_HEIGHT: u32 = 0;
const PAINT_BASE: u32 = 1;
const PAINT_ROOF_HEIGHT: u32 = 2;
const PAINT_ROOF_ANGLE: u32 = 3;
const PAINT_COLOR: u32 = 4;
const PAINT_ROOF_COLOR: u32 = 5;
const PAINT_OPACITY: u32 = 6;
const PAINT_TRANSLATE: u32 = 7;
const PAINT_TRANSLATE_ANCHOR: u32 = 8;
const PAINT_VERTICAL_GRADIENT: u32 = 9;

const ORIENTATION_VARIANTS: &[&str] = &["along", "across"];
const TRANSLATE_ANCHOR_VARIANTS: &[&str] = &["map", "viewport"];

const BUILDING_PROPERTIES: &[PropertyDesc<'static>] = &[
    // Data-driven layout properties (roof topology)
    PropertyDesc::layout_data_driven(
        "building-roof-shape",
        PropertyDefault::Enum { variants: ROOF_SHAPE_NAMES, default_index: 0 },
    ),
    PropertyDesc::layout_data_driven(
        "building-roof-orientation",
        PropertyDefault::Enum { variants: ORIENTATION_VARIANTS, default_index: 0 },
    ),
    PropertyDesc::layout_data_driven("building-roof-direction", PropertyDefault::Float(-1.0)),
    PropertyDesc::layout_data_driven("building-roof-lines", PropertyDefault::String("")),
    // Data-driven paint properties (zero vertex bytes when constant)
    PropertyDesc::paint_data_driven("building-height", "height", PropertyDefault::Float(0.0)),
    PropertyDesc::paint_data_driven("building-base", "base", PropertyDefault::Float(0.0)),
    PropertyDesc::paint_data_driven("building-roof-height", "roof_height", PropertyDefault::Float(3.0)),
    PropertyDesc::paint_data_driven("building-roof-angle", "roof_angle", PropertyDefault::Float(0.0)),
    PropertyDesc::paint_data_driven("building-color", "color", PropertyDefault::Color(Color::BLACK)),
    PropertyDesc::paint_data_driven("building-roof-color", "roof_color", PropertyDefault::Color(Color::BLACK)),
    // Constant layer-wide paint properties (no vertex attributes burned)
    PropertyDesc::paint("building-opacity", PropertyDefault::Float(1.0)),
    PropertyDesc::paint("building-translate", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint(
        "building-translate-anchor",
        PropertyDefault::Enum { variants: TRANSLATE_ANCHOR_VARIANTS, default_index: 0 },
    ),
    // Data-driven Bool paint binder (constant uniform when not feature-driven)
    PropertyDesc::paint_data_driven("building-vertical-gradient", "vertical_gradient", PropertyDefault::Bool(true)),
];

const CULL_BACK_CCW: CullFaceMode =
    CullFaceMode { enabled: true, side: CullFaceSide::Back, winding: CullFaceWinding::Ccw };

/// Render mode derived from layer opacity and frame compositing capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VolumeMode {
    /// Opaque (`opacity >= 1.0`): single pass with alpha-blended color mode.
    Opaque,
    /// Translucent composited with the frame's depth buffer (`Composite { frame_depth: true }`):
    /// single unblended pass into the layer composite, then composited once at `opacity`.
    Composite,
    /// Translucent without frame-depth compositing: depth-only pre-pass with setback
    /// followed by stencil-deduplicated color pass.
    DepthPrepass,
}

impl VolumeMode {
    fn from_frame(opacity: f32, composites_with_frame_depth: bool) -> Self {
        if opacity >= 1.0 {
            Self::Opaque
        } else if composites_with_frame_depth {
            Self::Composite
        } else {
            Self::DepthPrepass
        }
    }
}

/// Layer plugin for `org.maplibre.building`.
///
/// Register it on an in-process registry with
/// `RegistryBuilder::add_layer_plugin(BuildingPlugin::new())` or over the C
/// Plugin ABI with `mln_plugin_c::RegistryBuilder::register_layer(BuildingPlugin::new())`.
#[derive(Debug, Default)]
pub struct BuildingPlugin {
    program: Option<Program>,
}

impl BuildingPlugin {
    /// Creates an uninitialized `org.maplibre.building` plugin ready to register.
    #[must_use]
    pub const fn new() -> Self {
        Self { program: None }
    }
}

/// Per-layer render-thread instance for [`BuildingPlugin`].
pub struct BuildingInstance {
    program: Program,
}

/// Per-tile GPU resources for [`BuildingInstance`].
pub struct BuildingTileResources {
    mode: VolumeMode,
    color_mesh: Mesh,
    depth_mesh: Option<Mesh>,
    ground_heights: Option<GroundHeights>,
    depth_ground_heights: Option<GroundHeights>,
    /// Lazily expanded per-vertex polygon centroids for terrain sampling.
    centers: Option<Vec<PointI16>>,
}

fn translate_anchor(evaluated: EvaluatedLayer<'_>) -> Alignment {
    if evaluated.paint_enum(PAINT_TRANSLATE_ANCHOR).unwrap_or(0) == 0 { Alignment::Map } else { Alignment::Viewport }
}

fn meters_per_tile_unit(tile_id: TileId) -> f32 {
    let tiles = 2.0_f64.powi(tile_id.canonical_z as i32);
    let lat = (PI * (1.0 - 2.0 * (f64::from(tile_id.canonical_y) + 0.5) / tiles)).sinh().atan();
    (lat.cos() * TAU * EARTH_RADIUS_M / (tiles * f64::from(TILE_EXTENT))) as f32
}

/// Encodes run-length `(centroid, vertex_count)` entries into tile metadata.
fn encode_centroid_runs(runs: &[(PointI16, u32)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(runs.len() * 8);
    for &(pt, count) in runs {
        out.extend_from_slice(&pt.x.to_ne_bytes());
        out.extend_from_slice(&pt.y.to_ne_bytes());
        out.extend_from_slice(&count.to_ne_bytes());
    }
    out
}

/// Expands run-length centroid metadata into one [`PointI16`] per vertex.
fn decode_centroid_runs(metadata: &[u8]) -> Vec<PointI16> {
    let chunks = metadata.as_chunks::<8>().0;
    let total = chunks.iter().map(|chunk| u32::from_ne_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as usize).sum();
    let mut centers = Vec::with_capacity(total);
    for chunk in chunks {
        let x = i16::from_ne_bytes([chunk[0], chunk[1]]);
        let y = i16::from_ne_bytes([chunk[2], chunk[3]]);
        let count = u32::from_ne_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as usize;
        centers.resize(centers.len() + count, PointI16::new(x, y));
    }
    centers
}

fn building_drawable(
    evaluated: EvaluatedLayer<'_>,
    tile_id: TileId,
    geometry: TileGeometry<'_>,
    frame: Frame<'_>,
    depth_setback: f32,
) -> Result<(BuildingDrawableUbo, ProjectionUbo)> {
    let view = frame.view();
    let zoom = view.info().zoom as f32;
    let frame_info = frame.info();
    let layer_id = evaluated.id();
    let translate = evaluated.paint_vec2(PAINT_TRANSLATE)?;
    let anchor = translate_anchor(evaluated);

    let projection = frame.tile_projection(
        tile_id,
        TileTransform {
            translate: translate.into(),
            translate_anchor: anchor,
            near_clipped: !frame_info.terrain,
            pixel_aligned: false,
            volume_depth: true,
            depth_setback,
        },
    )?;

    let ubo = BuildingDrawableUbo {
        height_t: geometry.binder_interpolation_factor(layer_id, PAINT_HEIGHT, zoom),
        base_t: geometry.binder_interpolation_factor(layer_id, PAINT_BASE, zoom),
        roof_height_t: geometry.binder_interpolation_factor(layer_id, PAINT_ROOF_HEIGHT, zoom),
        roof_angle_t: geometry.binder_interpolation_factor(layer_id, PAINT_ROOF_ANGLE, zoom),
        color_t: geometry.binder_interpolation_factor(layer_id, PAINT_COLOR, zoom),
        roof_color_t: geometry.binder_interpolation_factor(layer_id, PAINT_ROOF_COLOR, zoom),
        vertical_gradient_t: geometry.binder_interpolation_factor(layer_id, PAINT_VERTICAL_GRADIENT, zoom),
        meters_per_tile_unit: meters_per_tile_unit(tile_id),
    };
    Ok((ubo, projection))
}

fn building_props(evaluated: EvaluatedLayer<'_>, frame: Frame<'_>, draw_opacity: f32) -> Result<BuildingPropsUbo> {
    let light = frame.light();
    let view_info = frame.view().info();

    let raw_light = glam::Vec3::from_array(light.position);
    let light_position = if light.anchor == LightAnchor::Viewport {
        (glam::Mat3::from_rotation_z(-view_info.angle_rad as f32) * raw_light).to_array()
    } else {
        raw_light.to_array()
    };

    // Transform map-frame light into the globe unit sphere's frame at the map
    // center, matching `fill_extrusion::FillExtrusionBucket::globe_light_position`.
    let [lx, ly, lz] = light_position.map(f64::from);
    let (sin_lng, cos_lng) = view_info.center.longitude.to_radians().sin_cos();
    let (sin_lat, cos_lat) = view_info.center.latitude.to_radians().sin_cos();
    let east = glam::DVec3::new(cos_lng, 0.0, -sin_lng);
    let south = glam::DVec3::new(sin_lng * sin_lat, -cos_lat, cos_lng * sin_lat);
    let up = glam::DVec3::new(sin_lng * cos_lat, sin_lat, cos_lng * cos_lat);
    let globe_light_position = (east * lx + south * ly + up * lz).as_vec3().to_array();

    let [lr, lg, lb, _] = light.color.to_premultiplied();

    let vertical_gradient = if evaluated.paint_is_constant(PAINT_VERTICAL_GRADIENT) {
        if evaluated.paint_bool(PAINT_VERTICAL_GRADIENT)? { 1.0 } else { 0.0 }
    } else {
        1.0
    };

    Ok(BuildingPropsUbo {
        color: evaluated.paint_color_constant_or(PAINT_COLOR, Color::BLACK)?.to_premultiplied(),
        roof_color: evaluated.paint_color_constant_or(PAINT_ROOF_COLOR, Color::BLACK)?.to_premultiplied(),
        light_color: [lr, lg, lb],
        light_intensity: light.intensity,
        light_position,
        opacity: draw_opacity,
        globe_light_position,
        height: evaluated.paint_f32_constant_or(PAINT_HEIGHT, 0.0)?,
        base: evaluated.paint_f32_constant_or(PAINT_BASE, 0.0)?,
        roof_height: evaluated.paint_f32_constant_or(PAINT_ROOF_HEIGHT, 3.0)?,
        roof_angle: evaluated.paint_f32_constant_or(PAINT_ROOF_ANGLE, 0.0)?,
        vertical_gradient,
    })
}

fn build_tile_meshes(
    program: &Program,
    mode: VolumeMode,
    tile: mln_plugin::Tile<'_>,
    evaluated: EvaluatedLayer<'_>,
    variant: mln_plugin::ProjectionVariant,
    res: &mut mln_plugin::Resources<'_>,
) -> Result<Option<(Mesh, Option<Mesh>)>> {
    let Some(geometry) = tile.geometry() else {
        return Ok(None);
    };
    let vertex_count = geometry.vertex_count(0);
    let index_count = geometry.index_count(0);
    if vertex_count == 0 || index_count == 0 {
        return Ok(None);
    }
    let Some(vertices) = tile.geometry_vertices(0) else {
        return Ok(None);
    };
    let Some(indexes) = tile.geometry_indexes(0) else {
        return Ok(None);
    };
    let paint = tile.paint_attributes(res, evaluated);
    let attrs = [
        VertexAttribute::new("pos", AttributeFormat::Float3, offset_of!(BuildingVertex, pos) as u32),
        VertexAttribute::new("roof", AttributeFormat::Float4, offset_of!(BuildingVertex, roof) as u32),
    ];
    let bindings = [VertexBinding {
        buffer: &vertices,
        stride: size_of::<BuildingVertex>() as u32,
        first_vertex: 0,
        attributes: &attrs,
    }];
    let ranges = geometry.draw_ranges();

    let color_mode = match mode {
        VolumeMode::Composite => ColorMode::Unblended,
        VolumeMode::Opaque | VolumeMode::DepthPrepass => ColorMode::AlphaBlended,
    };

    let color_mesh = res.create_mesh(&MeshDesc {
        program,
        projection_variant: variant,
        extra_defines: &[],
        paint_attributes: paint.as_ref(),
        color_mode,
        cull_face_mode: CULL_BACK_CCW,
        draw_mode: DrawMode::Triangles,
        vertex_bindings: &bindings,
        vertex_count,
        instance_bindings: &[],
        indexes: &indexes,
        ranges: ranges.as_ref(),
        textures: &[],
    })?;

    let depth_mesh = if mode == VolumeMode::DepthPrepass {
        Some(res.create_mesh(&MeshDesc {
            program,
            projection_variant: variant,
            extra_defines: &[],
            paint_attributes: paint.as_ref(),
            color_mode: ColorMode::Disabled,
            cull_face_mode: CULL_BACK_CCW,
            draw_mode: DrawMode::Triangles,
            vertex_bindings: &bindings,
            vertex_count,
            instance_bindings: &[],
            indexes: &indexes,
            ranges: ranges.as_ref(),
            textures: &[],
        })?)
    } else {
        None
    };

    Ok(Some((color_mesh, depth_mesh)))
}

impl LayerPlugin for BuildingPlugin {
    type Instance = BuildingInstance;

    fn desc(&self) -> LayerDesc<'_> {
        LayerDesc {
            name: LAYER_TYPE,
            input: LayerInput::GeometryTiles,
            tile_order: TileOrder::ById,
            terrain_mode: TerrainMode::Stands,
            is_volume: true,
            properties: BUILDING_PROPERTIES,
            reports_content_elevation: true,
            reads_style_images: false,
            participates_in_placement: false,
        }
    }

    fn init(&mut self, host: &Host<'_>) -> Result<()> {
        self.program = Some(create_program(host)?);
        Ok(())
    }

    fn create_instance(&self, _evaluated: EvaluatedLayer<'_>) -> Result<Self::Instance> {
        let program = self
            .program
            .clone()
            .ok_or_else(|| Error::invalid_state("BuildingPlugin::init must run before create_instance"))?;
        Ok(BuildingInstance { program })
    }

    fn build_tile_geometry(&self, cx: &mut TileBuildCx<'_>, out: &mut TileGeometryBuilder<'_>) -> Result<()> {
        let feature_count = cx.feature_count();
        if feature_count == 0 {
            return Ok(());
        }

        // First pass: scan feature rings to compute tile-wide buffer clip bounds.
        let mut clip = TileClipBounds::default();
        for i in 0..feature_count {
            let info = cx.load_feature(i)?;
            if info.feature_type != FeatureType::Polygon {
                continue;
            }
            for ring_idx in 0..info.ring_count {
                if let Some(ring) = cx.feature_ring(ring_idx) {
                    for &pt in ring.as_ref() {
                        clip.include(pt);
                    }
                }
            }
        }

        let tile_id = cx.tile_id();
        let mut tile_mesh = TileMesh::default();
        let mut centroid_runs: Vec<(PointI16, u32)> = Vec::new();
        let mut raw_rings: Vec<Vec<PointI16>> = Vec::new();

        for i in 0..feature_count {
            let info = cx.load_feature(i)?;
            if info.feature_type != FeatureType::Polygon {
                continue;
            }
            raw_rings.clear();
            for ring_idx in 0..info.ring_count {
                if let Some(ring) = cx.feature_ring(ring_idx) {
                    raw_rings.push(ring.into_owned());
                }
            }

            let shape = RoofShape::from_index(cx.eval_layout_enum(0, LAYOUT_ROOF_SHAPE, true).unwrap_or(0));
            let orientation = if cx.eval_layout_enum(0, LAYOUT_ROOF_ORIENTATION, true).unwrap_or(0) == 1 {
                RoofOrientation::Across
            } else {
                RoofOrientation::Along
            };
            let dir_val = cx.eval_layout_f32(0, LAYOUT_ROOF_DIRECTION, true).unwrap_or(-1.0);
            let direction_deg = (dir_val.is_finite() && dir_val >= 0.0).then_some(f64::from(dir_val));
            let roof_lines = cx.eval_layout_str(0, LAYOUT_ROOF_LINES, true).unwrap_or("").to_owned();

            let spec = RoofSpec { shape, orientation, direction_deg, roof_lines: &roof_lines, tile_id };
            let mut emitted_any = false;

            for raw_poly in classify_rings(&raw_rings) {
                let centroid = polygon_centroid(&raw_poly);
                let Some(clean) = clean_polygon(&raw_poly, &clip) else {
                    continue;
                };
                let bmesh = build_building_mesh(&clean, &spec);
                let added = tile_mesh.append(&bmesh, clean.anchor);
                if added > 0 {
                    centroid_runs.push((centroid, added as u32));
                    emitted_any = true;
                }
            }

            if emitted_any {
                cx.populate_binders(tile_mesh.vertices.len())?;
                cx.index_current_feature()?;
            }
        }

        tile_mesh.finish();
        if tile_mesh.indexes.is_empty() {
            return Ok(());
        }

        out.add_vertices(
            bytemuck::cast_slice(&tile_mesh.vertices),
            tile_mesh.vertices.len(),
            size_of::<BuildingVertex>() as u32,
        )?;
        out.add_indexes(&tile_mesh.indexes)?;
        for range in &tile_mesh.ranges {
            out.add_draw_range(*range)?;
        }
        out.set_metadata(&encode_centroid_runs(&centroid_runs))?;

        // Report maximum constant building height across bucket layers for high-pitch tile cover.
        let mut max_ele = 0.0_f32;
        for layer_idx in 0..cx.layer_count() {
            if let Some(layer) = cx.layer(layer_idx) {
                let h = layer.paint_f32_constant_or(PAINT_HEIGHT, 0.0).unwrap_or(0.0);
                if h.is_finite() && h > max_ele {
                    max_ele = h;
                }
            }
        }
        if max_ele > 0.0 {
            out.set_max_elevation(max_ele)?;
        }

        Ok(())
    }

    fn query_radius(&self, _geometry: TileGeometry<'_>, evaluated: EvaluatedLayer<'_>) -> f32 {
        let translate = evaluated.paint_vec2(PAINT_TRANSLATE).unwrap_or_default();
        translate.x.hypot(translate.y)
    }
}

impl LayerInstance for BuildingInstance {
    type TileResources = BuildingTileResources;

    fn evaluate(&mut self, cx: EvaluateCx<'_>) -> Evaluation {
        let opacity = cx.evaluated().paint_f32(PAINT_OPACITY).unwrap_or(1.0).clamp(0.0, 1.0);
        if opacity > 0.0 {
            Evaluation::passes(RenderPasses::TRANSLUCENT)
        } else {
            Evaluation::passes(RenderPasses::NONE)
        }
    }

    fn create_tile_resources(
        &mut self,
        cx: &mut TileCx<'_>,
        _previous: Option<&mut Self::TileResources>,
    ) -> Result<Option<Self::TileResources>> {
        let tile = cx.tile();
        if !tile.has_data_for_pass(RenderPasses::TRANSLUCENT) {
            return Ok(None);
        }
        let evaluated = cx.evaluated();
        let frame_info = cx.frame().info();
        let opacity = evaluated.paint_f32(PAINT_OPACITY).unwrap_or(1.0).clamp(0.0, 1.0);
        let mode = VolumeMode::from_frame(opacity, frame_info.composites_with_frame_depth);
        let variant = cx.projection_variant();
        let mut res = cx.resources();

        let Some((color_mesh, depth_mesh)) =
            build_tile_meshes(&self.program, mode, tile, evaluated, variant, &mut res)?
        else {
            return Ok(None);
        };

        Ok(Some(BuildingTileResources {
            mode,
            color_mesh,
            depth_mesh,
            ground_heights: None,
            depth_ground_heights: None,
            centers: None,
        }))
    }

    fn prepare(&mut self, cx: &mut PrepareCx<'_, Self::TileResources>, draws: &mut Draws<'_>) {
        let evaluated = cx.evaluated();
        let frame = cx.frame();
        let frame_info = frame.info();
        let variant = cx.projection_variant();
        let opacity = evaluated.paint_f32(PAINT_OPACITY).unwrap_or(1.0).clamp(0.0, 1.0);
        if opacity <= 0.0 {
            return;
        }

        let mode = VolumeMode::from_frame(opacity, frame_info.composites_with_frame_depth);
        let composite = (mode == VolumeMode::Composite).then_some(Composite {
            opacity,
            blend: LayerBlend::Normal,
            frame_depth: true,
        });

        let tile_count = cx.tile_count();
        let mut main = draws.main();

        for idx in 0..tile_count {
            let Some(tile) = cx.tile(idx) else {
                continue;
            };
            if !tile.has_data_for_pass(RenderPasses::TRANSLUCENT) {
                continue;
            }
            let Some(geometry) = tile.geometry() else {
                continue;
            };
            let tile_id = tile.id();
            let draw_id = tile.draw_id();
            let changes = cx.take_tile_changes(tile_id);
            let (Some(tile_res), mut res) = cx.tile_resources_and_allocator(tile_id) else {
                continue;
            };

            // Rebuild tile meshes lazily if runtime opacity transitioned between
            // opaque / composite / depth-prepass modes.
            if tile_res.mode != mode {
                if let Ok(Some((color_mesh, depth_mesh))) =
                    build_tile_meshes(&self.program, mode, tile, evaluated, variant, &mut res)
                {
                    tile_res.color_mesh = color_mesh;
                    tile_res.depth_mesh = depth_mesh;
                    tile_res.ground_heights = None;
                    tile_res.depth_ground_heights = None;
                    tile_res.mode = mode;
                } else {
                    continue;
                }
            } else if changes.paint()
                && let Some(paint) = tile.paint_attributes(&mut res, evaluated)
            {
                let _ = tile_res.color_mesh.set_paint(&mut res, &paint);
                if let Some(depth_mesh) = &tile_res.depth_mesh {
                    let _ = depth_mesh.set_paint(&mut res, &paint);
                }
            }

            if frame_info.has_ground {
                let centers = tile_res.centers.get_or_insert_with(|| decode_centroid_runs(geometry.metadata()));
                if tile_res.ground_heights.is_none() {
                    tile_res.ground_heights = res.create_ground_heights().ok();
                }
                if let Some(gh) = &mut tile_res.ground_heights {
                    let _ = gh.apply(&tile_res.color_mesh, &mut res, frame, draw_id, "ground_height", centers);
                }
                if let Some(depth_mesh) = &tile_res.depth_mesh {
                    if tile_res.depth_ground_heights.is_none() {
                        tile_res.depth_ground_heights = res.create_ground_heights().ok();
                    }
                    if let Some(depth_gh) = &mut tile_res.depth_ground_heights {
                        let _ = depth_gh.apply(depth_mesh, &mut res, frame, draw_id, "ground_height", centers);
                    }
                }
            }

            if let Some(depth_mesh) = &tile_res.depth_mesh
                && let Ok((depth_ubo, depth_proj)) =
                    building_drawable(evaluated, draw_id, geometry, frame, DEPTH_PASS_SETBACK)
            {
                let _ = main.push_at(
                    depth_mesh,
                    tile_id,
                    &depth_proj,
                    DrawOptions {
                        order: depth_mesh.seq(),
                        opaque: false,
                        depth: DepthMode::Volume { write: true },
                        clip: false,
                    },
                    &[bytemuck::bytes_of(&depth_ubo)],
                );
            }

            if let Ok((color_ubo, color_proj)) = building_drawable(evaluated, draw_id, geometry, frame, 0.0) {
                let clip = mode == VolumeMode::DepthPrepass;
                let priority = i64::from(clip) << 56;
                let _ = main.push_at(
                    &tile_res.color_mesh,
                    tile_id,
                    &color_proj,
                    DrawOptions {
                        order: priority + tile_res.color_mesh.seq(),
                        opaque: false,
                        depth: DepthMode::Volume { write: true },
                        clip,
                    },
                    &[bytemuck::bytes_of(&color_ubo)],
                );
            }
        }

        // Composite applies the layer opacity once after depth; individual draws use 1.0.
        let draw_opacity = if composite.is_some() { 1.0 } else { opacity };
        if let Some(comp) = composite {
            let _ = main.set_composite(comp);
        }
        if let Ok(props_ubo) = building_props(evaluated, frame, draw_opacity) {
            let _ = main.set_block(&self.program, "props", bytemuck::bytes_of(&props_ubo));
        }
    }

    fn hit(&self, cx: HitCx<'_>) -> Hit {
        let evaluated = cx.evaluated();
        let base = f64::from(cx.eval_paint_f32(PAINT_BASE).unwrap_or(0.0));
        let height = f64::from(cx.eval_paint_f32(PAINT_HEIGHT).unwrap_or(0.0));
        let translate = evaluated.paint_vec2(PAINT_TRANSLATE).unwrap_or_default();
        let anchor = translate_anchor(evaluated);
        hit_building(cx, base, height, translate, anchor)
    }
}
