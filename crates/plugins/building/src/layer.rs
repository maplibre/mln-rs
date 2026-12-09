//! The `org.maplibre.building` layer plugin implementation.

use core::mem::offset_of;

use glam::{DVec3, Mat3, Vec3};
use mln_plugin::{
    Alignment, AttributeFormat, Color, ColorMode, Composite, CullFaceMode, CullFaceSide, CullFaceWinding, DepthMode,
    DrawMode, DrawOptions, DrawRange, Draws, Error, EvaluateCx, EvaluatedLayer, Evaluation, FeatureType, GroundHeights,
    Hit, HitCx, Host, IndexStreamId, LayerBlend, LayerDesc, LayerInput, LayerInstance, LayerPlugin, LightAnchor,
    LightInfo, Mesh, MeshDesc, PointI16, PrepareCx, Program, ProjectionVariant, PropertyDefault, PropertyDesc,
    RenderPass, RenderPasses, Resources, Result, TILE_EXTENT, TerrainMode, Tile, TileBuildCx, TileCx, TileGeometry,
    TileGeometryBuilder, TileId, TileOrder, TileTransform, Vec2, VertexAttribute, VertexBinding, VertexStreamId, View,
    ViewInfo,
};

use crate::program::{BuildingDrawableUbo, BuildingPropsUbo, create_program};
use crate::roof::{
    BuildingMesh, BuildingVertex, ROOF_SHAPE_NAMES, RoofOrientation, RoofShape, RoofSpec, build_building_mesh,
    classify_rings, clean_polygon, is_entirely_outside, polygon_centroid,
};

/// The style layer type name for [`BuildingPlugin`].
pub const LAYER_TYPE: &str = "org.maplibre.building";

/// Depth offset for the translucent depth pre-pass fallback (`16` steps of a
/// 24-bit depth buffer, matching `fill-extrusion`).
const DEPTH_PASS_SETBACK: f32 = 1.0 / (1u32 << 20) as f32;

/// Maximum vertices per `u16`-indexed draw range chunk (leaves `0xFFFF` unused).
const MAX_CHUNK_VERTICES: usize = u16::MAX as usize;

pub(crate) const LAYOUT_ROOF_SHAPE: u32 = 0;
pub(crate) const LAYOUT_ROOF_ORIENTATION: u32 = 1;
pub(crate) const LAYOUT_ROOF_DIRECTION: u32 = 2;

pub(crate) const SLOT_HEIGHT: u32 = 0;
pub(crate) const SLOT_BASE: u32 = 1;
pub(crate) const SLOT_ROOF_HEIGHT: u32 = 2;
pub(crate) const SLOT_ROOF_ANGLE: u32 = 3;
pub(crate) const SLOT_COLOR: u32 = 4;
pub(crate) const SLOT_ROOF_COLOR: u32 = 5;
pub(crate) const SLOT_OPACITY: u32 = 6;
pub(crate) const SLOT_TRANSLATE: u32 = 7;
pub(crate) const SLOT_TRANSLATE_ANCHOR: u32 = 8;
pub(crate) const SLOT_VERTICAL_GRADIENT: u32 = 9;

const ROOF_ORIENTATIONS: &[&str] = &["along", "across"];
const TRANSLATE_ANCHORS: &[&str] = &["map", "viewport"];

const BUILDING_PROPERTIES: &[PropertyDesc<'static>] = &[
    PropertyDesc::layout_data_driven(
        "building-roof-shape",
        PropertyDefault::Enum { variants: ROOF_SHAPE_NAMES, default_index: 0 },
    ),
    PropertyDesc::layout_data_driven(
        "building-roof-orientation",
        PropertyDefault::Enum { variants: ROOF_ORIENTATIONS, default_index: 0 },
    ),
    PropertyDesc::layout_data_driven("building-roof-direction", PropertyDefault::Float(-1.0)),
    PropertyDesc::paint_data_driven("building-height", "height", PropertyDefault::Float(0.0)),
    PropertyDesc::paint_data_driven("building-base", "base", PropertyDefault::Float(0.0)),
    PropertyDesc::paint_data_driven("building-roof-height", "roof_height", PropertyDefault::Float(3.0)),
    PropertyDesc::paint_data_driven("building-roof-angle", "roof_angle", PropertyDefault::Float(0.0)),
    PropertyDesc::paint_data_driven("building-color", "color", PropertyDefault::Color(Color::BLACK)),
    PropertyDesc::paint_data_driven("building-roof-color", "roof_color", PropertyDefault::Color(Color::TRANSPARENT)),
    PropertyDesc::paint("building-opacity", PropertyDefault::Float(1.0)),
    PropertyDesc::paint("building-translate", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint(
        "building-translate-anchor",
        PropertyDefault::Enum { variants: TRANSLATE_ANCHORS, default_index: 0 },
    ),
    PropertyDesc::paint_data_driven("building-vertical-gradient", "vertical_gradient", PropertyDefault::Bool(true)),
];

const CULL_BACK_CCW: CullFaceMode =
    CullFaceMode { enabled: true, side: CullFaceSide::Back, winding: CullFaceWinding::Ccw };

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

/// Rendering mode baked into a tile's color/depth meshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VolumeMode {
    Opaque,
    Composite,
    DepthPrepass,
}

impl VolumeMode {
    fn of(opacity: f32, composites_with_frame_depth: bool) -> Self {
        if opacity >= 1.0 {
            Self::Opaque
        } else if composites_with_frame_depth {
            Self::Composite
        } else {
            Self::DepthPrepass
        }
    }

    const fn color_mode(self) -> ColorMode {
        match self {
            Self::Opaque | Self::DepthPrepass => ColorMode::AlphaBlended,
            Self::Composite => ColorMode::Unblended,
        }
    }
}

/// Per-layer render-thread instance for [`BuildingPlugin`].
pub struct BuildingInstance {
    program: Program,
}

/// Per-tile GPU resources for [`BuildingInstance`].
pub struct BuildingTileResources {
    variant: ProjectionVariant,
    mode: VolumeMode,
    color_mesh: Mesh,
    depth_mesh: Option<Mesh>,
    ground_heights: GroundHeights,
    depth_ground_heights: Option<GroundHeights>,
    centroids: Option<Vec<PointI16>>,
}

/// Accumulates building meshes into `u16`-indexed draw ranges and RLE centroids.
#[derive(Default)]
struct TileMesh {
    vertices: Vec<BuildingVertex>,
    indices: Vec<u16>,
    ranges: Vec<DrawRange>,
    centroids: Vec<(PointI16, u32)>,
    current_base_vertex: usize,
}

impl TileMesh {
    fn start_chunk(&mut self) {
        self.current_base_vertex = self.vertices.len();
        self.ranges.push(DrawRange {
            first_index: self.indices.len() as u32,
            index_count: 0,
            base_vertex: self.current_base_vertex as i32,
            first_instance: 0,
            instance_count: 1,
        });
    }

    fn push_centroid_run(&mut self, centroid: PointI16, count: u32) {
        if count == 0 {
            return;
        }
        if let Some((last_pt, last_count)) = self.centroids.last_mut()
            && *last_pt == centroid
            && let Some(sum) = last_count.checked_add(count)
        {
            *last_count = sum;
            return;
        }
        self.centroids.push((centroid, count));
    }

    fn push_building(&mut self, bmesh: &BuildingMesh, centroid: PointI16) {
        if bmesh.is_empty() || bmesh.vertices.is_empty() {
            return;
        }

        let vert_count = bmesh.vertices.len();
        if vert_count <= MAX_CHUNK_VERTICES {
            if bmesh.triangles.iter().flatten().any(|&i| (i as usize) >= vert_count) {
                return;
            }
            let chunk_verts = self.vertices.len() - self.current_base_vertex;
            if self.ranges.is_empty() || chunk_verts + vert_count > MAX_CHUNK_VERTICES {
                self.start_chunk();
            }
            let local_offset = (self.vertices.len() - self.current_base_vertex) as u16;
            self.vertices.extend_from_slice(&bmesh.vertices);
            let idx_start = self.indices.len();
            for &[i0, i1, i2] in &bmesh.triangles {
                self.indices.push(local_offset + i0 as u16);
                self.indices.push(local_offset + i1 as u16);
                self.indices.push(local_offset + i2 as u16);
            }
            let added_indices = (self.indices.len() - idx_start) as u32;
            if let Some(last) = self.ranges.last_mut() {
                last.index_count += added_indices;
            }
            self.push_centroid_run(centroid, vert_count as u32);
        } else {
            // Large-building fallback: split triangle-by-triangle across u16 chunks.
            let mut added_verts = 0u32;
            for &[a, b, c] in &bmesh.triangles {
                let (i0, i1, i2) = (a as usize, b as usize, c as usize);
                let (Some(&v0), Some(&v1), Some(&v2)) =
                    (bmesh.vertices.get(i0), bmesh.vertices.get(i1), bmesh.vertices.get(i2))
                else {
                    continue;
                };
                let chunk_verts = self.vertices.len() - self.current_base_vertex;
                if self.ranges.is_empty() || chunk_verts + 3 > MAX_CHUNK_VERTICES {
                    self.start_chunk();
                }
                let local = (self.vertices.len() - self.current_base_vertex) as u16;
                self.vertices.push(v0);
                self.vertices.push(v1);
                self.vertices.push(v2);
                self.indices.push(local);
                self.indices.push(local + 1);
                self.indices.push(local + 2);
                if let Some(last) = self.ranges.last_mut() {
                    last.index_count += 3;
                }
                added_verts += 3;
            }
            self.push_centroid_run(centroid, added_verts);
        }
    }
}

const _: () = assert!(crate::roof::TILE_EXTENT == TILE_EXTENT);

/// Ground meters per tile unit for `tile_id` under the active projection.
pub(crate) fn meters_per_tile_unit(view: View<'_>, tile_id: TileId) -> f64 {
    let center = 0.5 * f64::from(TILE_EXTENT);
    if let Ok(Some(frame)) = view.tile_ground_frame(tile_id, center, center) {
        let area = (f64::from(frame.east.x) * f64::from(frame.north.y)
            - f64::from(frame.east.y) * f64::from(frame.north.x))
        .abs();
        if area.is_finite() && area > 0.0 {
            let mtu = 1.0 / area.sqrt();
            if mtu.is_finite() && mtu > 0.0 {
                return mtu;
            }
        }
    }
    let num_tiles = 2.0f64.powi(tile_id.canonical_z as i32);
    let mut meters_per_world = view.ground_meters_per_world_unit_at(view.info().center);
    if !meters_per_world.is_finite() || meters_per_world <= 0.0 {
        meters_per_world = view.height_meters_per_world_unit();
    }
    meters_per_world / (f64::from(TILE_EXTENT) * num_tiles)
}

pub(crate) fn roof_spec_from_layout(shape_idx: u32, orientation_idx: u32, raw_direction: f32) -> RoofSpec {
    let shape = RoofShape::from_index(shape_idx);
    let orientation = if orientation_idx == 1 { RoofOrientation::Across } else { RoofOrientation::Along };
    let direction_deg = (raw_direction >= 0.0 && raw_direction.is_finite()).then_some(f64::from(raw_direction));
    RoofSpec { shape, orientation, direction_deg, ground_frame: None }
}

fn encode_centroids(runs: &[(PointI16, u32)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(runs.len() * 8);
    for &(pt, count) in runs {
        out.extend_from_slice(&pt.x.to_le_bytes());
        out.extend_from_slice(&pt.y.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
    }
    out
}

fn decode_centroids(metadata: &[u8]) -> Vec<PointI16> {
    let (chunks, _) = metadata.as_chunks::<8>();
    let mut total = 0usize;
    for chunk in chunks {
        let count = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as usize;
        total = total.saturating_add(count);
    }
    let mut out = Vec::with_capacity(total);
    for chunk in chunks {
        let x = i16::from_le_bytes([chunk[0], chunk[1]]);
        let y = i16::from_le_bytes([chunk[2], chunk[3]]);
        let count = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as usize;
        out.extend(core::iter::repeat_n(PointI16::new(x, y), count));
    }
    out
}

struct TileMeshes {
    color_mesh: Mesh,
    depth_mesh: Option<Mesh>,
    ground_heights: GroundHeights,
    depth_ground_heights: Option<GroundHeights>,
}

fn alignment_from_slot(evaluated: EvaluatedLayer<'_>, slot: u32) -> Alignment {
    if evaluated.paint_enum(slot).unwrap_or(0) == 0 { Alignment::Map } else { Alignment::Viewport }
}

impl BuildingInstance {
    fn build_tile_meshes(
        &self,
        res: &mut Resources<'_>,
        tile: Tile<'_>,
        geometry: TileGeometry<'_>,
        evaluated: EvaluatedLayer<'_>,
        variant: ProjectionVariant,
        mode: VolumeMode,
    ) -> Result<Option<TileMeshes>> {
        let vertex_count = geometry.vertex_count(VertexStreamId::new(0));
        let index_count = geometry.index_count(IndexStreamId::new(0));
        if vertex_count == 0 || index_count == 0 {
            return Ok(None);
        }
        let Some(vertices) = tile.geometry_vertices(VertexStreamId::new(0)) else {
            return Ok(None);
        };
        let Some(indexes) = tile.geometry_indexes(IndexStreamId::new(0)) else {
            return Ok(None);
        };
        let ranges = geometry.draw_ranges();
        if ranges.is_empty() {
            return Ok(None);
        }

        let paint = tile.paint_attributes(res, evaluated);
        let vertex_attrs = [
            VertexAttribute::new("pos", AttributeFormat::Float3, offset_of!(BuildingVertex, pos) as u32),
            VertexAttribute::new("roof", AttributeFormat::Float4, offset_of!(BuildingVertex, roof) as u32),
        ];
        let vertex_bindings = [VertexBinding {
            buffer: &vertices,
            stride: size_of::<BuildingVertex>() as u32,
            first_vertex: 0,
            attributes: &vertex_attrs,
        }];

        let color_mesh = res.create_mesh(&MeshDesc {
            program: &self.program,
            projection_variant: variant,
            extra_defines: &[],
            paint_attributes: paint.as_ref(),
            color_mode: mode.color_mode(),
            cull_face_mode: CULL_BACK_CCW,
            draw_mode: DrawMode::Triangles,
            vertex_bindings: &vertex_bindings,
            vertex_count,
            instance_bindings: &[],
            indexes: &indexes,
            ranges: ranges.as_ref(),
            textures: &[],
        })?;
        let ground_heights = res.create_ground_heights()?;

        let (depth_mesh, depth_ground_heights) = if mode == VolumeMode::DepthPrepass {
            let dm = res.create_mesh(&MeshDesc {
                program: &self.program,
                projection_variant: variant,
                extra_defines: &[],
                paint_attributes: paint.as_ref(),
                color_mode: ColorMode::Disabled,
                cull_face_mode: CULL_BACK_CCW,
                draw_mode: DrawMode::Triangles,
                vertex_bindings: &vertex_bindings,
                vertex_count,
                instance_bindings: &[],
                indexes: &indexes,
                ranges: ranges.as_ref(),
                textures: &[],
            })?;
            (Some(dm), Some(res.create_ground_heights()?))
        } else {
            (None, None)
        };

        Ok(Some(TileMeshes { color_mesh, depth_mesh, ground_heights, depth_ground_heights }))
    }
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
        let mut tile_mesh = TileMesh::default();

        for feature_idx in 0..cx.feature_count() {
            let info = cx.load_feature(feature_idx)?;
            if info.feature_type != FeatureType::Polygon {
                continue;
            }
            let shape_idx = cx.eval_layout_enum(0, LAYOUT_ROOF_SHAPE, true).unwrap_or(0);
            let orient_idx = cx.eval_layout_enum(0, LAYOUT_ROOF_ORIENTATION, true).unwrap_or(0);
            let raw_dir = cx.eval_layout_f32(0, LAYOUT_ROOF_DIRECTION, true).unwrap_or(-1.0);
            let spec = roof_spec_from_layout(shape_idx, orient_idx, raw_dir);

            let mut rings: Vec<Vec<[i16; 2]>> = Vec::with_capacity(info.ring_count);
            for ring_idx in 0..info.ring_count {
                let Some(ring) = cx.feature_ring(ring_idx) else {
                    continue;
                };
                rings.push(ring.iter().map(|p| [p.x, p.y]).collect());
            }
            if rings.is_empty() {
                continue;
            }

            let verts_before = tile_mesh.vertices.len();
            let mut polygons = Vec::new();
            for polygon in classify_rings(&rings) {
                if polygon.first().is_none_or(|outer| is_entirely_outside(outer)) {
                    continue;
                }
                let Some(clean) = clean_polygon(&polygon) else {
                    continue;
                };
                let [cx_i16, cy_i16] = polygon_centroid(&polygon);
                polygons.push((clean, PointI16::new(cx_i16, cy_i16)));
            }
            let frames = if spec.direction_deg.is_some() && !polygons.is_empty() {
                let centroids: Vec<PointI16> = polygons.iter().map(|(_, centroid)| *centroid).collect();
                cx.ground_frames(&centroids).unwrap_or_default()
            } else {
                Vec::new()
            };
            for (idx, (clean, centroid)) in polygons.into_iter().enumerate() {
                let poly_spec = RoofSpec { ground_frame: frames.get(idx).copied().flatten(), ..spec };
                let bmesh = build_building_mesh(&clean, &poly_spec);
                tile_mesh.push_building(&bmesh, centroid);
            }

            if tile_mesh.vertices.len() > verts_before {
                cx.populate_binders(tile_mesh.vertices.len())?;
                cx.index_current_feature()?;
            }
        }

        if tile_mesh.vertices.is_empty() || tile_mesh.indices.is_empty() || tile_mesh.ranges.is_empty() {
            return Ok(());
        }

        out.add_vertices(
            bytemuck::cast_slice(&tile_mesh.vertices),
            tile_mesh.vertices.len(),
            size_of::<BuildingVertex>() as u32,
        )?;
        out.add_indexes(&tile_mesh.indices)?;
        for range in &tile_mesh.ranges {
            out.add_draw_range(*range)?;
        }
        out.set_metadata(&encode_centroids(&tile_mesh.centroids))?;

        let mut max_elev = 0.0f32;
        for layer_idx in 0..cx.layer_count() {
            if let Some(layer) = cx.layer(layer_idx) {
                let h = layer.paint_f32_constant_or(SLOT_HEIGHT, 0.0).unwrap_or(0.0).max(0.0);
                max_elev = max_elev.max(h);
            }
        }
        if max_elev > 0.0 {
            out.set_max_elevation(max_elev)?;
        }

        Ok(())
    }

    fn query_radius(&self, _geometry: TileGeometry<'_>, evaluated: EvaluatedLayer<'_>) -> f32 {
        let translate = evaluated.paint_vec2(SLOT_TRANSLATE).unwrap_or_default();
        translate.x.hypot(translate.y)
    }
}

impl LayerInstance for BuildingInstance {
    type TileResources = BuildingTileResources;

    fn evaluate(&mut self, cx: EvaluateCx<'_>) -> Evaluation {
        let opacity = cx.evaluated().paint_f32(SLOT_OPACITY).unwrap_or(1.0);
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
        if !tile.has_data_for_pass(RenderPass::Translucent) {
            return Ok(None);
        }
        let Some(geometry) = tile.geometry() else {
            return Ok(None);
        };
        let evaluated = cx.evaluated();
        let variant = cx.projection_variant();
        let opacity = evaluated.paint_f32(SLOT_OPACITY).unwrap_or(1.0).clamp(0.0, 1.0);
        let mode = VolumeMode::of(opacity, cx.frame().info().composites_with_frame_depth);
        let mut res = cx.resources();
        let Some(meshes) = self.build_tile_meshes(&mut res, tile, geometry, evaluated, variant, mode)? else {
            return Ok(None);
        };
        Ok(Some(BuildingTileResources {
            variant,
            mode,
            color_mesh: meshes.color_mesh,
            depth_mesh: meshes.depth_mesh,
            ground_heights: meshes.ground_heights,
            depth_ground_heights: meshes.depth_ground_heights,
            centroids: None,
        }))
    }

    fn prepare(&mut self, cx: &mut PrepareCx<'_, Self::TileResources>, draws: &mut Draws<'_>) {
        let evaluated = cx.evaluated();
        let frame = cx.frame();
        let frame_info = frame.info();
        let view_info = frame.view().info();
        let zoom = view_info.zoom as f32;
        let variant = cx.projection_variant();
        let opacity = evaluated.paint_f32(SLOT_OPACITY).unwrap_or(1.0).clamp(0.0, 1.0);
        let mode = VolumeMode::of(opacity, frame_info.composites_with_frame_depth);
        let translate = evaluated.paint_vec2(SLOT_TRANSLATE).unwrap_or_default();
        let translate_anchor = alignment_from_slot(evaluated, SLOT_TRANSLATE_ANCHOR);
        let layer_id = evaluated.id();
        let tile_count = cx.tile_count();

        let mut main = draws.main();
        if mode == VolumeMode::Composite {
            let _ = main.set_composite(Composite { opacity, blend: LayerBlend::Normal, frame_depth: true });
        }

        let draw_opacity = if mode == VolumeMode::Composite { 1.0 } else { opacity };
        if let Ok(props_ubo) = build_props_ubo(evaluated, frame.light(), view_info, draw_opacity) {
            let _ = main.set_block(&self.program, "props", bytemuck::bytes_of(&props_ubo));
        }

        for idx in 0..tile_count {
            let Some(tile) = cx.tile(idx) else {
                continue;
            };
            if !tile.has_data_for_pass(RenderPass::Translucent) {
                continue;
            }
            let Some(geometry) = tile.geometry() else {
                continue;
            };
            let tile_id = tile.id();
            let draw_id = tile.draw_id();
            let changes = cx.take_tile_changes(tile_id);

            let Ok((Some(tile_res), mut res)) = cx.tile_resources_and_allocator(tile_id) else {
                continue;
            };

            if tile_res.variant != variant || tile_res.mode != mode {
                if let Ok(Some(meshes)) = self.build_tile_meshes(&mut res, tile, geometry, evaluated, variant, mode) {
                    tile_res.color_mesh = meshes.color_mesh;
                    tile_res.depth_mesh = meshes.depth_mesh;
                    tile_res.ground_heights = meshes.ground_heights;
                    tile_res.depth_ground_heights = meshes.depth_ground_heights;
                    tile_res.variant = variant;
                    tile_res.mode = mode;
                }
            } else if changes.any_paint()
                && let Some(paint) = tile.paint_attributes(&mut res, evaluated)
            {
                let _ = tile_res.color_mesh.set_paint(&mut res, &paint);
                if let Some(ref dm) = tile_res.depth_mesh {
                    let _ = dm.set_paint(&mut res, &paint);
                }
            }

            if frame_info.has_ground {
                let centroids = tile_res.centroids.get_or_insert_with(|| decode_centroids(geometry.metadata()));
                let _ = tile_res.ground_heights.apply(
                    &tile_res.color_mesh,
                    &mut res,
                    frame,
                    draw_id,
                    "ground_height",
                    centroids,
                );
                if let (Some(dm), Some(gh)) = (&tile_res.depth_mesh, &mut tile_res.depth_ground_heights) {
                    let _ = gh.apply(dm, &mut res, frame, draw_id, "ground_height", centroids);
                }
            }

            let Ok(color_proj) = frame.tile_projection(
                draw_id,
                TileTransform {
                    translate: translate.into(),
                    translate_anchor,
                    near_clipped: !frame_info.terrain,
                    volume_depth: true,
                    depth_setback: 0.0,
                    ..TileTransform::default()
                },
            ) else {
                continue;
            };

            let depth_proj = if mode == VolumeMode::DepthPrepass {
                frame
                    .tile_projection(
                        draw_id,
                        TileTransform {
                            translate: translate.into(),
                            translate_anchor,
                            near_clipped: !frame_info.terrain,
                            volume_depth: true,
                            depth_setback: DEPTH_PASS_SETBACK,
                            ..TileTransform::default()
                        },
                    )
                    .ok()
            } else {
                None
            };

            let drawable = BuildingDrawableUbo {
                meters_per_tile_unit: meters_per_tile_unit(frame.view(), draw_id) as f32,
                height_t: geometry.binder_interpolation_factor(layer_id, SLOT_HEIGHT, zoom),
                base_t: geometry.binder_interpolation_factor(layer_id, SLOT_BASE, zoom),
                roof_height_t: geometry.binder_interpolation_factor(layer_id, SLOT_ROOF_HEIGHT, zoom),
                roof_angle_t: geometry.binder_interpolation_factor(layer_id, SLOT_ROOF_ANGLE, zoom),
                color_t: geometry.binder_interpolation_factor(layer_id, SLOT_COLOR, zoom),
                roof_color_t: geometry.binder_interpolation_factor(layer_id, SLOT_ROOF_COLOR, zoom),
                vertical_gradient_t: geometry.binder_interpolation_factor(layer_id, SLOT_VERTICAL_GRADIENT, zoom),
            };
            let bytes = bytemuck::bytes_of(&drawable);

            if let (Some(dm), Some(dp)) = (&tile_res.depth_mesh, &depth_proj) {
                let opts = DrawOptions {
                    order: dm.seq(),
                    opaque: false,
                    depth: DepthMode::Volume { write: true },
                    clip: false,
                };
                let _ = main.push_at(dm, tile_id, dp, opts, &[bytes]);
            }

            let is_prepass = mode == VolumeMode::DepthPrepass;
            let color_opts = DrawOptions {
                order: (i64::from(is_prepass) << 56) + tile_res.color_mesh.seq(),
                opaque: false,
                depth: DepthMode::Volume { write: true },
                clip: is_prepass,
            };
            let _ = main.push_at(&tile_res.color_mesh, tile_id, &color_proj, color_opts, &[bytes]);
        }
    }

    fn hit(&self, cx: HitCx<'_>) -> Hit {
        crate::query::hit(cx)
    }
}

fn build_props_ubo(
    evaluated: EvaluatedLayer<'_>,
    light: LightInfo,
    view: ViewInfo,
    opacity: f32,
) -> Result<BuildingPropsUbo> {
    let raw_light = Vec3::from_array(light.position);
    let light_pos = if light.anchor == LightAnchor::Viewport {
        Mat3::from_rotation_z(-(view.angle_rad as f32)) * raw_light
    } else {
        raw_light
    };

    let (sin_lng, cos_lng) = view.center.longitude.to_radians().sin_cos();
    let (sin_lat, cos_lat) = view.center.latitude.to_radians().sin_cos();
    let east = DVec3::new(cos_lng, 0.0, -sin_lng);
    let south = DVec3::new(sin_lng * sin_lat, -cos_lat, cos_lng * sin_lat);
    let up = DVec3::new(sin_lng * cos_lat, sin_lat, cos_lng * cos_lat);
    let globe_light =
        (east * f64::from(light_pos.x) + south * f64::from(light_pos.y) + up * f64::from(light_pos.z)).as_vec3();

    let [lr, lg, lb, _] = light.color.to_premultiplied();

    let vertical_gradient = if evaluated.paint_is_constant(SLOT_VERTICAL_GRADIENT) {
        if evaluated.paint_bool(SLOT_VERTICAL_GRADIENT).unwrap_or(true) { 1.0 } else { 0.0 }
    } else {
        1.0
    };

    Ok(BuildingPropsUbo {
        color: evaluated.paint_color_constant_or(SLOT_COLOR, Color::BLACK)?.to_premultiplied(),
        roof_color: evaluated.paint_color_constant_or(SLOT_ROOF_COLOR, Color::TRANSPARENT)?.to_premultiplied(),
        light_color: [lr, lg, lb, light.intensity],
        light_position: [light_pos.x, light_pos.y, light_pos.z, opacity],
        globe_light_position: [globe_light.x, globe_light.y, globe_light.z, vertical_gradient],
        height: evaluated.paint_f32_constant_or(SLOT_HEIGHT, 0.0)?,
        base: evaluated.paint_f32_constant_or(SLOT_BASE, 0.0)?,
        roof_height: evaluated.paint_f32_constant_or(SLOT_ROOF_HEIGHT, 3.0)?,
        roof_angle: evaluated.paint_f32_constant_or(SLOT_ROOF_ANGLE, 0.0)?,
    })
}

#[cfg(test)]
mod tests {
    use mln_plugin::backend::ViewBackend;
    use mln_plugin::{
        Alignment, GroundFrame, LatLng, ProjectedPoint, Result, TILE_EXTENT, TileId, Vec2, View, ViewInfo,
    };

    use super::meters_per_tile_unit;

    struct StubView {
        center: LatLng,
        frame: Option<GroundFrame>,
        scale_at: fn(LatLng) -> f64,
        height_scale: f64,
    }

    impl ViewBackend for StubView {
        fn info(&self) -> ViewInfo {
            ViewInfo {
                width: 512,
                height: 512,
                zoom: 0.0,
                integer_zoom: 0,
                angle_rad: 0.0,
                pitch_rad: 0.0,
                camera_to_center_distance: 512.0,
                is_globe: false,
                world_wraps: false,
                center: self.center,
                roll_rad: 0.0,
                fov_rad: 0.64,
            }
        }
        fn eye_world(&self) -> [f64; 3] {
            [0.5, 0.5, 1.0]
        }
        fn world_from_lat_lng(&self, _lat_lng: LatLng) -> Result<(f64, f64)> {
            Ok((0.5, 0.5))
        }
        fn lat_lng_near_center(&self, lat_lng: LatLng) -> Result<LatLng> {
            Ok(lat_lng)
        }
        fn ground_meters_per_world_unit_at(&self, lat_lng: LatLng) -> f64 {
            (self.scale_at)(lat_lng)
        }
        fn world_copies(&self) -> Result<Vec<i16>> {
            Ok(vec![0])
        }
        fn project_tile_point(&self, _tile_id: TileId, _x: f64, _y: f64, _elevation_m: f64) -> Result<ProjectedPoint> {
            Ok(ProjectedPoint { clip_x: 0.0, clip_y: 0.0, signed_distance_from_camera: 1.0, occluded: false })
        }
        fn map_aligned_scale_at(&self, _tile_id: TileId, _x: f64, _y: f64) -> f64 {
            1.0
        }
        fn globe_extrude_scale(&self, _tile_id: TileId) -> f32 {
            1.0
        }
        fn tile_unit_translation(&self, _tile_id: TileId, _translate: Vec2, _anchor: Alignment) -> Result<Vec2> {
            Ok(Vec2::default())
        }
        fn tile_ground_frame(&self, _tile_id: TileId, _x: f64, _y: f64) -> Result<Option<GroundFrame>> {
            Ok(self.frame)
        }
        fn height_meters_per_world_unit(&self) -> f64 {
            self.height_scale
        }
    }

    #[test]
    fn meters_per_tile_unit_uses_tile_ground_frame_and_fallbacks() {
        let tile = TileId { canonical_z: 1, canonical_x: 0, canonical_y: 0, overscaled_z: 1, wrap: 0 };

        // Tile ground frame at 80 tile units/m (rotated 45°) -> 1/80 m per tile unit.
        let s = 80.0_f32 * core::f32::consts::FRAC_1_SQRT_2;
        let framed = StubView {
            center: LatLng { latitude: 78.0, longitude: -40.0 },
            frame: Some(GroundFrame { east: Vec2::new(s, s), north: Vec2::new(s, -s) }),
            scale_at: |_| f64::NAN,
            height_scale: 1_000_000.0,
        };
        let framed_mtu = meters_per_tile_unit(View::from_backend(&framed), tile);
        assert!((framed_mtu - 1.0 / 80.0).abs() < 1e-6, "got {framed_mtu}");

        // Without a tile ground frame (e.g. pole center), falls back to center ground scale.
        let center_fallback = StubView {
            center: LatLng { latitude: 78.0, longitude: -40.0 },
            frame: None,
            scale_at: |ll| if ll.latitude > 70.0 { 10_000_000.0 } else { f64::NAN },
            height_scale: 8_388_608.0,
        };
        let center_mtu = meters_per_tile_unit(View::from_backend(&center_fallback), tile);
        let center_expected = 10_000_000.0 / (f64::from(TILE_EXTENT) * 2.0);
        assert!((center_mtu - center_expected).abs() < 1e-9, "got {center_mtu}, expected {center_expected}");

        // Without either ground scale, falls back to height_meters_per_world_unit.
        let height_fallback = StubView {
            center: LatLng { latitude: 0.0, longitude: 0.0 },
            frame: None,
            scale_at: |_| f64::NAN,
            height_scale: 200.0,
        };
        let height_mtu = meters_per_tile_unit(View::from_backend(&height_fallback), tile);
        let height_expected = 200.0 / (f64::from(TILE_EXTENT) * 2.0);
        assert!((height_mtu - height_expected).abs() < 1e-12, "got {height_mtu}, expected {height_expected}");
    }
}
