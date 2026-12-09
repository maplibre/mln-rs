// Each tile draws its roofs from the bucket's triangles and its walls as
// instances of one static quad, an instance per bucket vertex. The walls
// also read the next vertex as attributes of their own (`next_outline_pos`
// and `next_decimals_ed`), from the same buffer one vertex further on, so a
// tile draws an instance for every vertex but the last, which ends a ring and
// has no wall.
//
// A device that rasterizes on the CPU runs its vertex pipeline once per
// instance, so there each wall is a quad of its own in the vertex buffer:
// every outline vertex is in it four times, once with each corner of the
// quad (`FillExtrusionWallVertex`), and a wall reads the next outline vertex
// from the same buffer four vertices further on. The wall shaders run the
// instanced ones' code with every attribute per vertex: the same vertices in
// the same order, drawn without instances.
//
// A device that binds vertex buffers for shaders to read as storage buffers
// draws four vertices a wall without attributes: the shader reads the wall's
// outline vertex and the next one from the buffer the roofs read, by the
// vertex's index. A layer with a pattern draws instances there too.
//
// Where a layer has rows, each bucket vertex holds its feature's row, from
// which the draws read the feature's paint values (`mln_engine::draw::rows`):
// the roofs per vertex, the instanced walls per instance, the walls' quads
// per corner, and the pulled walls by index. The tile's draws share the rows,
// as a storage buffer or a texture. A bucket whose layers have no pattern
// holds the row in place of a vertex's edge distance, which only a pattern
// reads, while its rows fit in 16 bits; others in a word of its own
// (`FillExtrusionRowVertex`), which the draws' variants of
// `FEATURE_WORD_DEFINE` read. A change of a pattern lays the tiles out
// again; until they are, a layer that gained one places its walls' pattern
// by the rows of a bucket that holds them.
//
// Over terrain, each extrusion stands on the ground under its polygon's
// centroid: the tile keeps that height for each of its bucket's vertices,
// which the roofs and instanced walls read as an attribute, the walls'
// quads in a copy four times over, and the pulled walls by index.
//
// A translucent layer blends only its nearest surface over each pixel, at
// that extrusion's opacity. Where the layer composite's texture can draw
// with the frame's depth, the layer draws into it once, unblended, so that
// the nearest surface's color replaces those behind it, and composites at
// the opacity its extrusions share. Elsewhere, and with a pattern, whose texels may be
// translucent themselves, it draws into the frame's depth first and then in
// color where that depth is its own. An extrusion at opacity 0 draws
// nothing, so it hides nothing behind it.

use std::mem::offset_of;

use mln_engine::camera::View;
use mln_engine::draw::ground::{FrameGround, GroundHeights, height_binding};
use mln_engine::draw::projection::{TileTransform, tile_projection, zero_to_one_clip_z};
use mln_engine::draw::rows::{
    FEATURE_ROWS_DEFINE, NOT_IN_ROW, bind_rows, reads_row_buffer, row_offset, row_offset_of, row_quads,
};
use mln_engine::draw::{
    Composite, Depth, Draw, DrawRange, Draws, EvaluatedLight, IndexBuffer, LayerFrame, Mesh, MeshDesc, Pass, Resources,
    Texture, Uniforms, VertexAttribute, VertexBinding, VertexBuffer,
};
use mln_engine::layer::binders::PaintBinders as _;
use mln_engine::layer::{
    BucketGeometry, EvaluateCx, EvaluatedLayer, Evaluation, Features, FrameTile, Hit, Layer, LayerValues, OnTerrain,
    PrepareCx, QueryRegion, TileCx, TileData, bucket_indexes, bucket_vertices, derived_vertices, paint_vertices,
};
use mln_engine::tile::{OverscaledTileID, UnwrappedTileID};
use mln_gfx::gpu::{Caps, ClipDepthRange, ShaderKey};
use mln_gfx::shaders::bindings::{TextureSlot, VerticesBinding};
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use mln_gfx::shaders::program::Program;
use mln_gfx::{AttributeDataType, ColorMode, CullFaceMode, DepthMaskType, DrawMode};
use mln_style::constants::TILE_SIZE_D;
use mln_style::layers::FillExtrusion;
use mln_style::layers::fill_extrusion_layer_properties::FillExtrusionPaintProperties;
use mln_style::property::stage::PossiblyEvaluated;
use mln_style::types::LayerBlendType;

use crate::layers::atlas_binding::AtlasBinding;
use crate::layers::fill_extrusion::bucket::{
    FillExtrusionBinders, FillExtrusionBucket, FillExtrusionLayoutSpec, FillExtrusionLayoutVertex,
    FillExtrusionRowVertex, FillExtrusionStaticVertex, FillExtrusionWallRowVertex, FillExtrusionWallVertex,
};
use crate::layers::fill_extrusion::elevation::ELEVATION_COLOR_DEFINE;
use crate::layers::fill_extrusion::programs::{self, FEATURE_WORD_DEFINE};
use crate::layers::fill_extrusion::ubo::{FillExtrusionDrawableUBO, FillExtrusionPropsUBO, FillExtrusionTilePropsUBO};
use crate::layers::pattern_layout::PatternLayout;
use crate::layers::quads::{pulled_quads_ranges, quads_ranges};
use crate::layers::segments::SegmentBase;

/// The ids of the buffers that the draws bind.
const WALL_VERTICES_ID: VerticesBinding = programs::FILL_EXTRUSION_PULLED.vertices_binding("wallVertices");
const WALL_HEIGHTS_ID: VerticesBinding = programs::FILL_EXTRUSION_PULLED.vertices_binding("wallHeights");

/// The ids of the storage buffers of the rows: the twins' that read them
/// from one, and the pulled walls'.
const FEATURE_ROWS_ID: VerticesBinding = programs::FILL_EXTRUSION_ROW_BUFFER.vertices_binding("featureRows");
const _: () = assert!(
    programs::FILL_EXTRUSION_PATTERN_ROW_BUFFER.vertices_binding("featureRows").index() == FEATURE_ROWS_ID.index()
);
const PULLED_FEATURE_ROWS_ID: VerticesBinding = programs::FILL_EXTRUSION_PULLED.vertices_binding("featureRows");

/// The slots of the programs' textures that the draws bind.
const IMAGE_SLOT: TextureSlot = programs::FILL_EXTRUSION_PATTERN.texture_slot("image");
const ELEVATION_COLORS_SLOT: TextureSlot = programs::FILL_EXTRUSION.texture_slot("elevation_colors");
const FEATURE_ROWS_SLOT: TextureSlot = programs::FILL_EXTRUSION.texture_slot("feature_rows");
const _: () =
    assert!(programs::FILL_EXTRUSION_PATTERN.texture_slot("feature_rows").index() == FEATURE_ROWS_SLOT.index());

/// The pass the layer's draws draw in.
const RENDER_PASS: Pass = Pass::Translucent;

/// How far behind its surfaces a draw into depth only writes their depth, in
/// the clip space depth that runs from 0 to 1: 16 steps of a 24-bit depth
/// buffer.
///
/// Every tile whose buffer reaches a wall draws it, each with its own matrix,
/// which rounds the wall's depth its own way in the last bits, and places a
/// pattern on it its own way. Were the depth pass exact, a draw in color would
/// pass the depth test only where its own tile's copy rounded nearest, and a
/// patterned wall would mix the tiles' patterns in bands that depend on the
/// GPU. Set back, every copy passes, and the first to draw a pixel, which the
/// layer's stencil then keeps, draws all of it. Surfaces closer than this
/// draw in the order of their draws rather than of their depth.
const DEPTH_PASS_SETBACK: f64 = 1.0 / (1 << 20) as f64;

/// A draw the layer keeps of a tile: of its roofs or its walls, into depth
/// only or in color.
struct ExtrusionDraw {
    mesh: Mesh,
    /// 0 for a draw into depth only, which draws before those in color.
    priority: i64,
    /// Whether it draws the walls rather than the roofs.
    walls: bool,
    /// Whether it tests the stencil value the layer's 3D draws share, which
    /// keeps the draws in color from blending a pixel twice.
    clip: bool,
    /// Gives the mesh its pattern's atlas before each frame draws it.
    atlases: Option<AtlasBinding>,
    /// The id of the storage buffer its program reads the rows from, where
    /// it reads them from one rather than from a texture.
    row_buffer: Option<VerticesBinding>,
    /// Whether it reads each feature's translation from its row
    /// (`ROW_TRANSLATE`), rather than moving all of them by the layer's.
    translate_in_row: bool,
}

/// What the layer keeps of a tile: the draws of its roofs and walls, as they
/// were built for the tile's bucket.
pub(crate) struct ExtrusionTile {
    draws: Vec<ExtrusionDraw>,
    /// Whether the draws were built to draw opaque ([`opaque`]): in color
    /// only, straight onto the frame. They draw in the opaque pass while the
    /// layer stays opaque, and blend otherwise.
    opaque: bool,
    /// Over terrain, the height of the ground under each bucket vertex's
    /// polygon, and for walls that draw as quads of their own, each four
    /// times over, as the quads' vertices.
    heights: GroundHeights,
    quad_heights: GroundHeights,
}

impl ExtrusionTile {
    /// Over `ground`, has the draws read the height of the ground under the
    /// centroid of each vertex's polygon in `tile`, from `centroids`
    /// ([`FillExtrusionBucket::centroids`]), drawing their walls as `walls`
    /// says: those of the ground they were of while it stays the frame's,
    /// else written again, through `res`.
    fn stand(
        &mut self,
        res: &mut Resources<'_>,
        ground: &FrameGround,
        tile: UnwrappedTileID,
        centroids: &[([i16; 2], u32)],
        walls: Walls,
    ) {
        if self.heights.is_valid_for(ground, tile) {
            return;
        }
        let bounds = centroids.first().map_or(([0, 0], [0, 0]), |&(first, _)| {
            centroids.iter().fold((first, first), |(mut min, mut max), &([x, y], _)| {
                min[0] = min[0].min(x);
                min[1] = min[1].min(y);
                max[0] = max[0].max(x);
                max[1] = max[1].max(y);
                (min, max)
            })
        });
        let tile_ground = ground.tile(tile);
        let heights: Vec<f32> = centroids
            .iter()
            .flat_map(|&([x, y], count)| {
                let height = tile_ground.height(glam::Vec2::new(f32::from(x), f32::from(y)));
                std::iter::repeat_n(height, count as usize)
            })
            .collect();
        let quad_heights = (walls == Walls::Quads)
            .then(|| heights.iter().flat_map(|&height| [height; 4]).collect::<Vec<f32>>())
            .and_then(|quad_heights| self.quad_heights.write_for(res, ground, tile, bounds, &quad_heights));
        let heights = self.heights.write_for(res, ground, tile, bounds, &heights);
        // Draws read heights that were written over still.
        for draw in &mut self.draws {
            match (draw.walls, walls) {
                (true, Walls::Pulled) => {
                    if let Some(heights) = &heights {
                        draw.mesh.read_as_storage(res, WALL_HEIGHTS_ID, Some(heights.clone()));
                    }
                }
                (true, Walls::Quads) => {
                    if let Some(quad_heights) = &quad_heights {
                        draw.mesh.set_paint(res, &height_binding(quad_heights, "ground_height"));
                    }
                }
                // The roofs read them per vertex, the instanced walls per
                // instance.
                _ => {
                    if let Some(heights) = &heights {
                        draw.mesh.set_paint(res, &height_binding(heights, "ground_height"));
                    }
                }
            }
        }
    }
}

/// The geometry of draws: the vertices and instances they read, and the
/// ranges of indexes they draw.
struct SharedGeometry<'a> {
    vertices: &'a [VertexBinding],
    instances: Option<&'a [VertexBinding]>,
    vertex_count: usize,
    mode: DrawMode,
    indexes: &'a IndexBuffer,
    ranges: &'a [DrawRange],
}

/// Whether the walls draw as instances of the static quad, rather than as
/// quads of their own, which a device that rasterizes on the CPU draws.
pub(crate) fn instanced_walls(caps: &Caps) -> bool {
    !caps.cpu_rasterizer
}

/// How a layer's walls draw.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Walls {
    /// Instances of the static quad, one per bucket vertex.
    Instanced,
    /// Quads of their own in a vertex buffer.
    Quads,
    /// Quads without attributes, whose shader reads the bucket's vertices
    /// and paint values by vertex index.
    Pulled,
}

impl Walls {
    /// How the walls of a layer draw on `res`'s device.
    fn of(res: &Resources<'_>, has_pattern: bool) -> Walls {
        if !instanced_walls(res.caps()) {
            Walls::Quads
        } else if res.caps().binds_vertex_buffers && !has_pattern {
            Walls::Pulled
        } else {
            Walls::Instanced
        }
    }
}

/// The programs of the roofs and the walls of a layer with or without a
/// pattern, whose walls draw as `walls`, which read the rows from a storage
/// buffer where `row_buffer`, and else from a texture. The pulled walls read
/// them from a buffer only.
fn programs(has_pattern: bool, walls: Walls, row_buffer: bool) -> (&'static Program, &'static Program) {
    use programs::{
        FILL_EXTRUSION, FILL_EXTRUSION_INSTANCED, FILL_EXTRUSION_INSTANCED_ROW_BUFFER, FILL_EXTRUSION_PATTERN,
        FILL_EXTRUSION_PATTERN_INSTANCED, FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER,
        FILL_EXTRUSION_PATTERN_ROW_BUFFER, FILL_EXTRUSION_PATTERN_WALL, FILL_EXTRUSION_PATTERN_WALL_ROW_BUFFER,
        FILL_EXTRUSION_PULLED, FILL_EXTRUSION_ROW_BUFFER, FILL_EXTRUSION_WALL, FILL_EXTRUSION_WALL_ROW_BUFFER,
    };
    match (has_pattern, walls, row_buffer) {
        (false, Walls::Instanced, false) => (&FILL_EXTRUSION, &FILL_EXTRUSION_INSTANCED),
        (false, Walls::Instanced, true) => (&FILL_EXTRUSION_ROW_BUFFER, &FILL_EXTRUSION_INSTANCED_ROW_BUFFER),
        (false, Walls::Quads, false) => (&FILL_EXTRUSION, &FILL_EXTRUSION_WALL),
        (false, Walls::Quads, true) => (&FILL_EXTRUSION_ROW_BUFFER, &FILL_EXTRUSION_WALL_ROW_BUFFER),
        (false, Walls::Pulled, false) => (&FILL_EXTRUSION, &FILL_EXTRUSION_PULLED),
        (false, Walls::Pulled, true) => (&FILL_EXTRUSION_ROW_BUFFER, &FILL_EXTRUSION_PULLED),
        (true, Walls::Quads, false) => (&FILL_EXTRUSION_PATTERN, &FILL_EXTRUSION_PATTERN_WALL),
        (true, Walls::Quads, true) => (&FILL_EXTRUSION_PATTERN_ROW_BUFFER, &FILL_EXTRUSION_PATTERN_WALL_ROW_BUFFER),
        (true, Walls::Instanced | Walls::Pulled, false) => (&FILL_EXTRUSION_PATTERN, &FILL_EXTRUSION_PATTERN_INSTANCED),
        (true, Walls::Instanced | Walls::Pulled, true) => {
            (&FILL_EXTRUSION_PATTERN_ROW_BUFFER, &FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER)
        }
    }
}

/// The attribute `name`, read as `format` at `offset`.
const fn attribute(name: &'static str, format: AttributeDataType, offset: usize) -> VertexAttribute {
    VertexAttribute { name, format, offset: offset as u32 }
}

/// Reads each wall vertex's corner and its wall's outline vertex, with its
/// feature's row where `rows`, from `quads` (`wall_quad_vertices`), and the
/// next outline vertex from the same buffer four vertices further on.
fn read_wall_quads(quads: &VertexBuffer, rows: bool) -> [VertexBinding; 2] {
    const CORNER: usize = offset_of!(FillExtrusionWallVertex, corner);
    const POS: usize = offset_of!(FillExtrusionWallVertex, vertex);
    const DECIMALS_ED: usize = POS + offset_of!(FillExtrusionLayoutVertex, a2);
    const _: () = assert!(offset_of!(FillExtrusionWallRowVertex, vertex) == POS);
    const _: () = assert!(offset_of!(FillExtrusionRowVertex, a2) == offset_of!(FillExtrusionLayoutVertex, a2));
    const FEATURE: usize = POS + offset_of!(FillExtrusionRowVertex, feature);
    const WALL: &[VertexAttribute] = &[
        attribute("pos", AttributeDataType::Short2, CORNER),
        attribute("outline_pos", AttributeDataType::Short2, POS),
        attribute("decimals_ed", AttributeDataType::UShort2, DECIMALS_ED),
    ];
    const ROW_WALL: &[VertexAttribute] = &[
        attribute("pos", AttributeDataType::Short2, CORNER),
        attribute("outline_pos", AttributeDataType::Short2, POS),
        attribute("decimals_ed", AttributeDataType::UShort2, DECIMALS_ED),
        attribute("feature", AttributeDataType::UInt, FEATURE),
    ];
    const NEXT: &[VertexAttribute] = &[
        attribute("next_outline_pos", AttributeDataType::Short2, POS),
        attribute("next_decimals_ed", AttributeDataType::UShort2, DECIMALS_ED),
    ];
    let (wall, stride) = if rows {
        (ROW_WALL, size_of::<FillExtrusionWallRowVertex>())
    } else {
        (WALL, size_of::<FillExtrusionWallVertex>())
    };
    let stride = stride as u32;
    [VertexBinding::new(quads, stride, wall), VertexBinding::new(quads, stride, NEXT).starting_at(4)]
}

/// Reads each vertex's corner of the static quad from `corners`, and each
/// instance's vertex, with its feature's row where `rows`, and the next one
/// from `vertices`, the bucket's: the bindings of the vertices, then of the
/// instances.
fn read_wall_instances(
    corners: &VertexBuffer,
    vertices: &VertexBuffer,
    rows: bool,
) -> (VertexBinding, [VertexBinding; 2]) {
    const POS: usize = offset_of!(FillExtrusionLayoutVertex, a1);
    const DECIMALS_ED: usize = offset_of!(FillExtrusionLayoutVertex, a2);
    const FEATURE: usize = offset_of!(FillExtrusionRowVertex, feature);
    const CORNER: &[VertexAttribute] = &[attribute("pos", AttributeDataType::Short2, 0)];
    const OUTLINE: &[VertexAttribute] = &[
        attribute("outline_pos", AttributeDataType::Short2, POS),
        attribute("decimals_ed", AttributeDataType::UShort2, DECIMALS_ED),
    ];
    const ROW_OUTLINE: &[VertexAttribute] = &[
        attribute("outline_pos", AttributeDataType::Short2, POS),
        attribute("decimals_ed", AttributeDataType::UShort2, DECIMALS_ED),
        attribute("feature", AttributeDataType::UInt, FEATURE),
    ];
    const NEXT: &[VertexAttribute] = &[
        attribute("next_outline_pos", AttributeDataType::Short2, POS),
        attribute("next_decimals_ed", AttributeDataType::UShort2, DECIMALS_ED),
    ];
    let static_stride = size_of::<FillExtrusionStaticVertex>() as u32;
    let (outline, stride) = if rows {
        (ROW_OUTLINE, size_of::<FillExtrusionRowVertex>())
    } else {
        (OUTLINE, size_of::<FillExtrusionLayoutVertex>())
    };
    let stride = stride as u32;
    // An instance's outline vertex, then the next one.
    (
        VertexBinding::new(corners, static_stride, CORNER),
        [VertexBinding::new(vertices, stride, outline), VertexBinding::new(vertices, stride, NEXT).starting_at(1)],
    )
}

/// The textures a draw binds: those of its pattern's atlases, and its
/// bucket's colors by elevation.
#[derive(Clone, Copy)]
struct DrawTextures<'a> {
    atlases: Option<&'a AtlasBinding>,
    elevation_colors: Option<&'a Texture>,
}

/// A draw of `geometry` with `shader`, in color with `color_mode` or, without
/// one, into depth only, which binds `textures`: of the atlases, those it was
/// made with and again before each frame draws it.
fn extrusion_draw(
    res: &mut Resources<'_>,
    shader: &ShaderKey,
    walls: bool,
    color_mode: Option<ColorMode>,
    clip: bool,
    geometry: &SharedGeometry<'_>,
    textures: DrawTextures<'_>,
) -> ExtrusionDraw {
    let in_color = color_mode.is_some();
    let color_mode = color_mode.unwrap_or_else(ColorMode::disabled);
    let atlases = textures.atlases;
    let translate_in_row = shader.defines().iter().any(|define| define.starts_with("ROW_TRANSLATE="));
    let mut bound = atlases.map(|atlases| atlases.textures(shader)).unwrap_or_default();
    if let Some(elevation_colors) = textures.elevation_colors {
        bound[ELEVATION_COLORS_SLOT] = Some(elevation_colors.clone());
    }
    let mesh = res.mesh(MeshDesc {
        shader: shader.clone(),
        color_mode,
        cull_face_mode: CullFaceMode::back_ccw(),
        mode: geometry.mode,
        vertices: geometry.vertices.to_vec(),
        vertex_count: if geometry.ranges.is_empty() { 0 } else { geometry.vertex_count },
        instances: geometry.instances.map(<[VertexBinding]>::to_vec),
        indexes: geometry.indexes.clone(),
        ranges: geometry.ranges.to_vec(),
        textures: bound,
    });
    ExtrusionDraw {
        mesh,
        priority: i64::from(in_color),
        walls,
        clip,
        atlases: atlases.cloned(),
        row_buffer: None,
        translate_in_row,
    }
}

pub(crate) struct RenderFillExtrusionLayer {
    /// The wall quad (`crate::layers::fill_extrusion::fill_extrusion_vertices`) of the
    /// instanced walls.
    static_data_vertices: Option<VertexBuffer>,
    /// The triangle strip of the wall quad, which the instanced walls draw.
    strip_indices: Option<IndexBuffer>,
    /// The triangles of walls four vertices apart
    /// ([`Resources::quad_indexes`]), which the others draw.
    wall_indices: Option<IndexBuffer>,
}

/// The opacity every extrusion of the layer draws at: a constant
/// `fill-extrusion-opacity`, or 1 where each extrusion has its own, which
/// its draws then apply.
fn opacity(evaluated: &EvaluatedLayer<FillExtrusion>) -> f32 {
    evaluated.paint.fill_extrusion_opacity.constant_or(&1.0)
}

/// Whether the layer may draw translucent surfaces: its opacity is below 1
/// or each extrusion has its own.
fn translucent(evaluated: &EvaluatedLayer<FillExtrusion>) -> bool {
    opacity(evaluated) < 1.0 || !evaluated.paint.fill_extrusion_opacity.is_constant()
}

/// Whether the layer of the values `evaluated`, with or without a pattern,
/// covers what is behind its surfaces: at full opacity, whatever the alpha
/// of its colors, which its shaders leave out, and without a pattern, whose
/// images may be transparent.
fn opaque(evaluated: &EvaluatedLayer<FillExtrusion>, has_pattern: bool) -> bool {
    !translucent(evaluated) && !has_pattern
}

/// How an extrusion's draw in color blends: an opaque one replaces what is
/// behind it, which its alpha of 1 makes the same as blending it.
fn extrusion_color_mode(opaque: bool) -> ColorMode {
    if opaque { ColorMode::unblended() } else { ColorMode::alpha_blended() }
}

/// The composite the layer of the values `evaluated`, with or without a
/// pattern, draws into in `frame`: one at a constant
/// `fill-extrusion-opacity`, where it is translucent without a pattern and
/// the composite's texture can draw with the frame's depth.
fn composite(
    evaluated: &EvaluatedLayer<FillExtrusion>,
    has_pattern: bool,
    frame: &LayerFrame<'_>,
) -> Option<Composite> {
    (translucent(evaluated) && !has_pattern && frame.composites_with_frame_depth).then_some(Composite {
        opacity: opacity(evaluated),
        blend: LayerBlendType::Normal,
        frame_depth: true,
    })
}

impl Layer for RenderFillExtrusionLayer {
    type Style = FillExtrusion;
    type Input = Features<PatternLayout<FillExtrusionLayoutSpec>>;
    fn crossfades(values: &LayerValues<FillExtrusion>) -> bool {
        !values.transitioning.fill_extrusion_pattern.is_undefined()
            || values.transitioning.fill_extrusion_pattern.has_transition()
    }

    fn query_radius(data: TileData<'_, RenderFillExtrusionLayer>, layer: &EvaluatedLayer<FillExtrusion>) -> f32 {
        let binders = data.bucket.paint_property_binders.get(&layer.style.id);
        crate::layers::translate_padding(
            &layer.paint.fill_extrusion_translate,
            binders.and_then(|b| b.fill_extrusion_translate.statistics.max()),
        )
    }
    type Tile = ExtrusionTile;

    const TERRAIN: OnTerrain = OnTerrain::Stands { hides_behind_ground: false };
    const VOLUME: bool = true;

    fn new(_values: &LayerValues<FillExtrusion>) -> Self {
        RenderFillExtrusionLayer { static_data_vertices: None, strip_indices: None, wall_indices: None }
    }

    /// The layer may draw in the opaque pass where it is opaque
    /// ([`opaque`]). Its 3D draws there come before the 2D layers under it,
    /// which their depth hides behind its surfaces as drawing over them did.
    fn evaluate(&mut self, cx: EvaluateCx<'_, Self>) -> Evaluation {
        let evaluated = &*cx.evaluated;
        let has_pattern = !cx.values.transitioning.fill_extrusion_pattern.is_undefined();
        if opacity(evaluated) <= 0.0 {
            Evaluation::NONE
        } else if opaque(evaluated, has_pattern) {
            Evaluation::OPAQUE
        } else {
            Evaluation::TRANSLUCENT
        }
    }

    /// The draws of a tile's roofs and walls.
    fn tile(
        &mut self,
        cx: &mut TileCx<'_, '_, Self>,
        tile: FrameTile<'_, RenderFillExtrusionLayer>,
        _data: TileData<'_, RenderFillExtrusionLayer>,
        _previous: Option<ExtrusionTile>,
    ) -> Option<ExtrusionTile> {
        let render_data = tile.data_for_pass(RENDER_PASS)?;
        let binders = render_data.bucket.paint_property_binders.get(cx.base.style.base().id.as_str())?;
        let has_pattern = !cx.values.transitioning.fill_extrusion_pattern.is_undefined();
        let walls = Walls::of(&cx.res, has_pattern);

        let layer = &*cx.values.evaluated;
        let composite = composite(layer, has_pattern, cx.frame);

        let res = &mut cx.res;
        let static_vertices = &*self
            .static_data_vertices
            .get_or_insert_with(|| res.vertices(&crate::layers::fill_extrusion::fill_extrusion_vertices()));
        let static_indices = if walls == Walls::Instanced {
            &*self
                .strip_indices
                .get_or_insert_with(|| res.indexes(&crate::layers::fill_extrusion::fill_extrusion_strip_indices()))
        } else {
            &*self.wall_indices.get_or_insert_with(|| res.quad_indexes())
        };
        let builder = TileBuilder {
            projection_variant: cx.base.projection_variant,
            walls,
            static_vertices,
            static_indices,
            has_pattern,
            // The layer draws into depth before it draws in color where it
            // is translucent or has a pattern, unless it composites.
            depth_pass: composite.is_none() && (translucent(layer) || has_pattern),
            composites: composite.is_some(),
            opaque: opaque(layer, has_pattern),
        };
        Some(builder.build(res, render_data, binders))
    }

    /// Pushes the frame's draws of the layer, those of each of its tiles.
    fn prepare(
        &mut self,
        cx: &mut PrepareCx<'_, '_, Self>,
        render_tiles: &[FrameTile<'_, RenderFillExtrusionLayer>],
        out: &mut Draws,
    ) {
        let has_pattern = !cx.values.transitioning.fill_extrusion_pattern.is_undefined();
        let walls = Walls::of(&cx.res, has_pattern);
        let layer = &*cx.values.evaluated;
        let opacity = opacity(layer);
        let composite = composite(layer, has_pattern, cx.frame);
        let layer_opaque = opaque(layer, has_pattern);

        let layer_id = cx.base.style.base().id.as_str();
        let cull_face_mode = CullFaceMode::back_ccw();
        // Over terrain, the extrusions stand on the frame's ground.
        let ground = cx.frame.ground.as_deref();
        for tile in render_tiles {
            let tile_id = tile.id();
            let Some(render_data) = tile.data_for_pass(RENDER_PASS) else {
                continue;
            };
            let bucket = render_data.bucket;
            let Some(binders) = bucket.paint_property_binders.get(layer_id) else {
                continue;
            };
            let Some((changes, cached)) = cx.tiles.take_changes(&tile_id) else {
                continue;
            };
            let res = &mut cx.res;
            if changes.paint {
                cached.bind_rows(res, render_data.geometry(), binders);
            }
            if let Some(ground) = ground {
                cached.stand(res, ground, tile_id.to_unwrapped(), &bucket.centroids, walls);
            }
            let uniforms = ExtrusionTileUniforms { layer, tile_id, bucket: render_data, binders };
            // A tile built opaque draws in color alone, which blends again
            // while the layer is translucent.
            let opaque = cached.opaque && layer_opaque;
            for draw in &cached.draws {
                draw.mesh.set_cull_face_mode(res, cull_face_mode);
                if cached.opaque {
                    draw.mesh.set_color_mode(res, extrusion_color_mode(opaque));
                }
                let frame_draw = Draw {
                    // By priority, then in the order the meshes were made: a
                    // mesh's seq stays far below 2^56.
                    order: (draw.priority << 56) + draw.mesh.seq(),
                    opaque,
                    depth: Depth::Volume { mask: DepthMaskType::ReadWrite },
                    clip: draw.clip,
                };
                let (drawable, tile_props, projection) = uniforms.build(draw, res, cx.frame);
                if let Some(atlases) = &draw.atlases {
                    atlases.bind(&draw.mesh, res, cx.frame);
                }
                if has_pattern {
                    out.main().push_at(&draw.mesh, tile_id, &projection, frame_draw, (drawable, tile_props));
                } else {
                    out.main().push_at(&draw.mesh, tile_id, &projection, frame_draw, drawable);
                }
            }
        }

        let (light, state) = (cx.frame.light, cx.frame.view);
        // The composite has the opacity every extrusion shares, so the
        // draws into it leave it out.
        let opacity = if composite.is_some() { 1.0 } else { opacity };
        out.main().composite(composite).block(&Self::props(layer, light, state, opacity));
    }

    // query
    fn hit(
        &self,
        values: &LayerValues<FillExtrusion>,
        region: &QueryRegion<'_>,
        feature: &dyn mln_style::feature::GeometryTileFeature,
        geometry: &mln_style::feature::GeometryCollection,
        feature_state: &mln_style::feature::FeatureState,
    ) -> Hit {
        let evaluated = &values.evaluated.paint;
        let context = mln_style::expression::EvaluationContext::with_zoom_feature_state(
            region.view.zoom(),
            Some(feature),
            Some(feature_state),
        );
        // The shaders draw no less than 0 m up.
        let base = f64::from(evaluated.fill_extrusion_base.evaluate_shown(&context)).max(0.0);
        let height = f64::from(evaluated.fill_extrusion_height.evaluate_shown(&context)).max(0.0);
        // The feature's translation, which may be its own.
        let translate = evaluated.fill_extrusion_translate.evaluate_shown(&context);
        let mut offset = glam::Vec2::from(translate) * region.pixels_to_tile_units;
        if *evaluated.fill_extrusion_translate_anchor.uniform() == mln_style::types::TranslateAnchorType::Viewport {
            offset = glam::Vec2::from_angle(-(region.view.angle() as f32)).rotate(offset);
        }
        super::query::hit(region, geometry, base, height, offset)
    }
}

/// What building the draws of a tile reads of the layer.
struct TileBuilder<'a> {
    projection_variant: mln_gfx::projection_variant::ProjectionVariant,
    /// How the walls draw.
    walls: Walls,
    /// The static quad, and the indexes the walls draw.
    static_vertices: &'a VertexBuffer,
    static_indices: &'a IndexBuffer,
    has_pattern: bool,
    /// Whether the layer draws into depth before it draws in color.
    depth_pass: bool,
    /// Whether the layer draws into its composite, where the nearest
    /// surface's color replaces the others rather than blends over them.
    composites: bool,
    /// Whether the layer is opaque ([`opaque`]), which neither draws into
    /// depth first nor composites.
    opaque: bool,
}

impl TileBuilder<'_> {
    /// The draws of `tile`'s `bucket`, with its layer's `binders`: of its
    /// roofs, then of its walls, each into depth, where the layer draws it,
    /// then in color.
    fn build(
        &self,
        res: &mut Resources<'_>,
        tile_bucket: TileData<'_, RenderFillExtrusionLayer>,
        binders: &FillExtrusionBinders,
    ) -> ExtrusionTile {
        let (bucket, geometry) = (tile_bucket.bucket, tile_bucket.geometry());
        // The bucket's vertices have words of their rows where any of its
        // layers has rows, this one or another, and the edge distances
        // can't hold them.
        let row_vertices = bucket.has_row_vertices();
        let vertices = if row_vertices {
            bucket_vertices(geometry, &bucket.row_vertices)
        } else {
            bucket_vertices(geometry, &bucket.vertices)
        };
        let (Some(vertices), Some(triangles)) = (vertices, bucket_indexes(geometry, &bucket.triangles)) else {
            return ExtrusionTile {
                draws: Vec::new(),
                opaque: self.opaque,
                heights: GroundHeights::default(),
                quad_heights: GroundHeights::default(),
            };
        };
        let vertex_count = bucket.vertex_count();
        // A wall from each vertex to the next, but from the last, which
        // ends a ring.
        let walls = vertex_count.saturating_sub(1);
        let has_rows = binders.interleaved_vertex_buffer.stride > 0;
        let row_buffer = has_rows && reads_row_buffer(res.caps());
        let (program, wall_program) = programs(self.has_pattern, self.walls, row_buffer);

        let mut wall_vertices: Vec<VertexBinding> = Vec::new();
        let (wall_instances, wall_vertex_count, wall_ranges) = match self.walls {
            // The walls' own quads, which the bucket's upload made of its
            // vertices before those moved to the vector the roofs draw.
            Walls::Quads => {
                let quad_vertices = if row_vertices {
                    derived_vertices(geometry, &bucket.row_vertices)
                } else {
                    derived_vertices(geometry, &bucket.vertices)
                };
                if let Some(quad_vertices) = quad_vertices {
                    wall_vertices.extend(read_wall_quads(&quad_vertices, row_vertices));
                }
                (None, 4 * walls, quads_ranges(walls))
            }
            // The walls have no attributes: they read the bucket's vertices
            // as a storage buffer.
            Walls::Pulled => (None, 4 * walls, pulled_quads_ranges(walls)),
            Walls::Instanced => {
                let (corners, outline) = read_wall_instances(self.static_vertices, &vertices, row_vertices);
                wall_vertices.push(corners);
                let ranges = vec![crate::layers::fill_extrusion::fill_extrusion_segment(walls).range()];
                (Some(outline.to_vec()), self.static_vertices.count(), ranges)
            }
        };

        let mut shader = res.shader_key(program, Uniforms::default(), self.projection_variant);
        let mut wall_shader = res.shader_key(wall_program, Uniforms::default(), self.projection_variant);
        if has_rows {
            shader = shader.with_define(FEATURE_ROWS_DEFINE);
            wall_shader = wall_shader.with_define(FEATURE_ROWS_DEFINE);
            for define in row_layout_defines(binders, &tile_bucket.layer.paint, self.has_pattern) {
                shader = shader.with_define(&define);
                wall_shader = wall_shader.with_define(&define);
            }
        }
        if row_vertices {
            shader = shader.with_define(FEATURE_WORD_DEFINE);
            wall_shader = wall_shader.with_define(FEATURE_WORD_DEFINE);
        }
        // A pattern draws over the color.
        let elevation_colors = binders.fill_extrusion_color.elevation().filter(|_| !self.has_pattern);
        let elevation_colors = elevation_colors.map(|colors| {
            shader = shader.with_define(ELEVATION_COLOR_DEFINE);
            wall_shader = wall_shader.with_define(ELEVATION_COLOR_DEFINE);
            colors.texture(res)
        });
        let color = Some(extrusion_color_mode(self.composites || self.opaque));

        let roof_vertices = if row_vertices {
            [VertexBinding::of::<FillExtrusionRowVertex>(&vertices)]
        } else {
            [VertexBinding::of::<FillExtrusionLayoutVertex>(&vertices)]
        };

        let atlases = self
            .has_pattern
            .then(|| tile_bucket.atlas_textures())
            .map(|atlases| AtlasBinding::pattern(atlases, IMAGE_SLOT, false));
        let textures = DrawTextures { atlases: atlases.as_ref(), elevation_colors: elevation_colors.as_ref() };
        let mut draws = Vec::new();
        // The draws in color clip where the layer draws into depth first.
        let clip = self.depth_pass;
        let roof_ranges: Vec<DrawRange> = bucket.triangle_segments.iter().map(SegmentBase::range).collect();
        let roofs = SharedGeometry {
            vertices: &roof_vertices,
            instances: None,
            vertex_count,
            mode: DrawMode::Triangles(),
            indexes: &triangles,
            ranges: &roof_ranges,
        };
        if !bucket.triangles.is_empty() && vertex_count > 0 {
            if self.depth_pass {
                draws.push(extrusion_draw(res, &shader, false, None, false, &roofs, textures));
            }
            draws.push(extrusion_draw(res, &shader, false, color, clip, &roofs, textures));
        }
        // A tile with one vertex has no wall.
        let walls_geometry = SharedGeometry {
            vertices: &wall_vertices,
            instances: wall_instances.as_deref(),
            vertex_count: wall_vertex_count,
            mode: if self.walls == Walls::Instanced { DrawMode::TriangleStrip() } else { DrawMode::Triangles() },
            indexes: self.static_indices,
            ranges: &wall_ranges,
        };
        if walls > 0 && wall_vertex_count > 0 {
            if self.depth_pass {
                draws.push(extrusion_draw(res, &wall_shader, true, None, false, &walls_geometry, textures));
            }
            draws.push(extrusion_draw(res, &wall_shader, true, color, clip, &walls_geometry, textures));
        }
        let roof_row_buffer = row_buffer.then_some(FEATURE_ROWS_ID);
        for draw in &mut draws {
            draw.row_buffer = roof_row_buffer;
            if draw.walls && self.walls == Walls::Pulled {
                draw.row_buffer = Some(PULLED_FEATURE_ROWS_ID);
                draw.mesh.read_as_storage(res, WALL_VERTICES_ID, Some(vertices.clone()));
            }
        }

        let tile = ExtrusionTile {
            draws,
            opaque: self.opaque,
            heights: GroundHeights::default(),
            quad_heights: GroundHeights::default(),
        };
        tile.bind_rows(res, geometry, binders);
        tile
    }
}

/// The defines that bake a draw's row layout into its pipeline: the quads
/// of a row of `binders`, and where each property of `evaluated` that the
/// draws read, with or without a `pattern`, and that varies by feature has
/// its values (`ROW_<NAME>`, as the shaders' `row_constants` name them). A
/// property without one takes the layer's value.
fn row_layout_defines(
    binders: &FillExtrusionBinders,
    evaluated: &FillExtrusionPaintProperties<PossiblyEvaluated>,
    pattern: bool,
) -> Vec<String> {
    let rows = &binders.interleaved_vertex_buffer;
    let mut offsets = vec![
        ("BASE", row_offset(&binders.fill_extrusion_base, rows, evaluated.fill_extrusion_base.is_constant())),
        ("HEIGHT", row_offset(&binders.fill_extrusion_height, rows, evaluated.fill_extrusion_height.is_constant())),
        ("OPACITY", row_offset(&binders.fill_extrusion_opacity, rows, evaluated.fill_extrusion_opacity.is_constant())),
        (
            "TRANSLATE",
            row_offset(&binders.fill_extrusion_translate, rows, evaluated.fill_extrusion_translate.is_constant()),
        ),
    ];
    if pattern {
        // A pattern's place in the atlas, which its from and to images
        // share, then its pixel ratio.
        let constant = evaluated.fill_extrusion_pattern.is_constant();
        let pattern_row = |index| row_offset_of(&binders.fill_extrusion_pattern, rows, constant, index);
        offsets.extend([
            ("PATTERN_FROM", pattern_row(0)),
            ("PATTERN_TO", pattern_row(1)),
            ("PATTERN_PIXEL_RATIO", pattern_row(2)),
        ]);
    } else {
        offsets.push((
            "COLOR",
            row_offset(&binders.fill_extrusion_color, rows, evaluated.fill_extrusion_color.is_constant()),
        ));
    }
    std::iter::once(format!("ROW_QUADS={}u", row_quads(rows)))
        .chain(
            offsets
                .into_iter()
                .filter(|&(_, offset)| offset != NOT_IN_ROW)
                .map(|(name, offset)| format!("ROW_{name}={offset}u")),
        )
        .collect()
}

impl ExtrusionTile {
    /// Makes the rows of its bucket's `binders` what the tile's draws read,
    /// where they have any: the storage buffer of the draws that read one,
    /// and a texture that the others share. The pulled walls, which read a
    /// buffer, copy rows that stay with the bucket: those that feature state
    /// rewrites.
    fn bind_rows(&self, res: &mut Resources<'_>, geometry: &BucketGeometry, binders: &FillExtrusionBinders) {
        let rows = &binders.interleaved_vertex_buffer;
        if rows.stride == 0 {
            return;
        }
        let kept = !rows.shared_vertex_vector.is_moved();
        let mut buffer: Option<Option<VertexBuffer>> = None;
        let mut texture: Option<Texture> = None;
        for draw in &self.draws {
            if let Some(id) = draw.row_buffer {
                let buffer = buffer.get_or_insert_with(|| paint_vertices(res, geometry, rows, kept));
                draw.mesh.read_as_storage(res, id, buffer.clone());
            } else if let Some(texture) = &texture {
                draw.mesh.set_texture(res, FEATURE_ROWS_SLOT, Some(texture));
            } else {
                let depends_on_feature_state = binders.depends_on_feature_state();
                bind_rows(
                    res,
                    &draw.mesh,
                    geometry,
                    rows,
                    depends_on_feature_state,
                    FEATURE_ROWS_ID,
                    FEATURE_ROWS_SLOT,
                );
                texture = draw.mesh.texture(res, FEATURE_ROWS_SLOT).cloned();
            }
        }
    }
}

/// The layer, tile, bucket and binders shared across a tile's
/// fill-extrusion draws.
struct ExtrusionTileUniforms<'a> {
    layer: &'a EvaluatedLayer<FillExtrusion>,
    tile_id: OverscaledTileID,
    bucket: TileData<'a, RenderFillExtrusionLayer>,
    binders: &'a FillExtrusionBinders,
}

impl ExtrusionTileUniforms<'_> {
    /// The blocks and the projection of `draw` in `frame`, whose textures `res`
    /// has. The tile's block is read only with a pattern.
    fn build(
        &self,
        draw: &ExtrusionDraw,
        res: &Resources<'_>,
        frame: &LayerFrame<'_>,
    ) -> (FillExtrusionDrawableUBO, FillExtrusionTilePropsUBO, ProjectionUBO) {
        let ExtrusionTileUniforms { layer, tile_id, bucket: tile_bucket, binders } = *self;
        // The near-clipped projection keeps the depth buffer's precision for
        // the extrusions, but over terrain they test the frame's depth of the
        // ground, which the surface's projection draws, and the frame reports
        // that projection (`frame_projection::compute`).
        let near_clipped = !frame.terrain;
        let evaluated = &layer.paint;
        let state = frame.view;
        let zoom = state.zoom() as f32;
        let tile_id = tile_id.to_unwrapped();

        let mut projection = tile_projection(
            &tile_id,
            frame,
            TileTransform {
                // A draw that reads each feature's translation moves its
                // extrusions in the shaders. One laid out before the layer's
                // came to differ by feature moves them by the value it came
                // from (`Evaluated::uniform`).
                translate: if draw.translate_in_row { [0.0; 2] } else { *evaluated.fill_extrusion_translate.uniform() },
                anchor: *evaluated.fill_extrusion_translate_anchor.uniform(),
                near_clipped,
                ..TileTransform::NONE
            },
        );
        if draw.priority == 0 {
            // z + setback * w: x, y and w, and so the pixels the draw
            // covers, stay those of the draw in color.
            for matrix in [&mut projection.main_matrix, &mut projection.fallback_matrix] {
                matrix.set_row(2, matrix.row(2) + DEPTH_PASS_SETBACK * matrix.row(3));
            }
        }
        // A backend whose clip depth runs from -1 writes the depth of one
        // whose runs from 0 (`frame_projection`). The globe projects in its
        // shaders.
        if res.caps().clip_depth == ClipDepthRange::NegativeOneToOne && !state.is_globe() {
            zero_to_one_clip_z(&mut projection.main_matrix);
            zero_to_one_clip_z(&mut projection.fallback_matrix);
        }

        let int_zoom = state.integer_zoom();
        let tile_ratio = 1.0f32 / tile_id.pixels_to_tile_units(1.0, f32::from(int_zoom));
        let zoom_scale = mln_engine::camera::zoom_scale(f64::from(tile_id.canonical.z));
        let nearest_zoom_scale = mln_engine::camera::zoom_scale(f64::from(int_zoom) - f64::from(tile_id.canonical.z));
        let tile_size_at_nearest_zoom = (TILE_SIZE_D * nearest_zoom_scale).floor();
        let pixel_x = (tile_size_at_nearest_zoom
            * (f64::from(tile_id.canonical.x) + f64::from(tile_id.wrap) * zoom_scale)) as i32;
        let pixel_y = (tile_size_at_nearest_zoom * f64::from(tile_id.canonical.y)) as i32;
        let num_tiles = 2f64.powi(i32::from(tile_id.canonical.z));
        let height_factor = (-num_tiles / TILE_SIZE_D / 8.0) as f32;

        let texture_size =
            draw.mesh.texture(res, IMAGE_SLOT).map(|texture| res.texture_size(texture)).unwrap_or_default();
        let pattern = evaluated.fill_extrusion_pattern.faded();
        let tlbr = |id: &str| tile_bucket.pattern(id).map_or([0.0; 4], |position| position.tlbr().map(f32::from));
        let pixel_ratio = |id: &str| tile_bucket.pattern(id).map_or(1.0, |position| position.pixel_ratio);

        let pattern_t = binders.fill_extrusion_pattern.interpolation_factor(zoom).0;
        let drawable = FillExtrusionDrawableUBO {
            matrix: projection.fallback_matrix.as_mat4().to_cols_array(),
            pixel_coord_upper: [(pixel_x >> 16) as f32, (pixel_y >> 16) as f32],
            pixel_coord_lower: [(pixel_x & 0xFFFF) as f32, (pixel_y & 0xFFFF) as f32],
            height_factor,
            tile_ratio,
            base_t: binders.fill_extrusion_base.interpolation_factor(zoom),
            height_t: binders.fill_extrusion_height.interpolation_factor(zoom),
            color_t: binders.fill_extrusion_color.interpolation_factor(zoom),
            opacity_t: binders.fill_extrusion_opacity.interpolation_factor(zoom),
            pattern_from_t: pattern_t,
            pattern_to_t: pattern_t,
            translate_t: binders.fill_extrusion_translate.interpolation_factor(zoom),
            pad1: 0.0,
            pad2: [0.0; 2],
        };
        let tile_props = FillExtrusionTilePropsUBO {
            pattern_from: tlbr(pattern.from.id()),
            pattern_to: tlbr(pattern.to.id()),
            texsize: [texture_size.width as f32, texture_size.height as f32],
            pixel_ratio_from: pixel_ratio(pattern.from.id()),
            pixel_ratio_to: pixel_ratio(pattern.to.id()),
        };
        (drawable, tile_props, projection.ubo())
    }
}

impl RenderFillExtrusionLayer {
    /// The block of the layer's values that its draws share, which draw at
    /// `opacity`, times each extrusion's own where it has one.
    fn props(
        layer: &EvaluatedLayer<FillExtrusion>,
        light: &EvaluatedLight,
        state: &View,
        opacity: f32,
    ) -> FillExtrusionPropsUBO {
        let evaluated = &layer.paint;
        let crossfade = layer.crossfade;
        FillExtrusionPropsUBO {
            color: evaluated
                .fill_extrusion_color
                .uniform_or(&FillExtrusionPaintProperties::default_fill_extrusion_color())
                .to_premultiplied(),
            light_color: FillExtrusionBucket::light_color(light),
            pad1: 0.0,
            light_position: FillExtrusionBucket::light_position(light, state),
            base: evaluated
                .fill_extrusion_base
                .uniform_or(&FillExtrusionPaintProperties::default_fill_extrusion_base()),
            height: evaluated
                .fill_extrusion_height
                .uniform_or(&FillExtrusionPaintProperties::default_fill_extrusion_height()),
            light_intensity: FillExtrusionBucket::light_intensity(light),
            vertical_gradient: if *evaluated.fill_extrusion_vertical_gradient.uniform() { 1.0 } else { 0.0 },
            opacity,
            fade: crossfade.t,
            from_scale: crossfade.from_scale,
            to_scale: crossfade.to_scale,
            pad2: 0.0,
            globe_light_position: FillExtrusionBucket::globe_light_position(light, state),
            pad3: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use mln_engine::draw::{DrawRange, MeshDesc, Textures, Uniforms};
    use mln_gfx::shaders::bindings::VerticesBinding;
    use mln_gfx::{ColorMode, CullFaceMode, DrawMode};

    use crate::layers::fill_extrusion::programs::FILL_EXTRUSION_PULLED;
    use crate::layers::test_support::with_resources;

    // A draw binds the buffer of the vertices it reads as a storage buffer as
    // a buffer of its own, which its uploads write the vertices' updates to.
    #[test]
    fn a_draw_binds_the_vertices_it_reads_as_a_storage_buffer() {
        const ID: VerticesBinding = FILL_EXTRUSION_PULLED.vertices_binding("wallVertices");
        with_resources(|res| {
            let variant = mln_gfx::projection_variant::ProjectionVariant::Mercator;
            let shader = res.shader_key(&FILL_EXTRUSION_PULLED, Uniforms::default(), variant);
            let vertices = res.dynamic_vertices(&[[0u32; 2], [1; 2]]);
            let indexes = res.indexes(&[0, 2, 1, 1, 2, 3]);
            let mesh = res.mesh(MeshDesc {
                shader,
                color_mode: ColorMode::alpha_blended(),
                cull_face_mode: CullFaceMode::back_ccw(),
                mode: DrawMode::Triangles(),
                vertices: Vec::new(),
                vertex_count: 4,
                instances: None,
                indexes,
                ranges: vec![DrawRange::indexes(0)],
                textures: Textures::default(),
            });
            mesh.read_as_storage(res, ID, Some(vertices.clone()));
            assert!(res.test_storage_buffer(&mesh, ID).is_none(), "bound before the upload");

            res.test_upload_mesh(&mesh);
            let buffer = res.test_upload_vertices(&vertices);
            assert!(buffer.is_some() && res.test_storage_buffer(&mesh, ID) == buffer);
            let uploaded = res.test_rendering_stats().buffer_updates;

            // An update goes to the same buffer.
            assert!(res.update_vertices(&vertices, &[[2u32; 2], [3; 2]]));
            res.test_upload_mesh(&mesh);
            assert_eq!(res.test_rendering_stats().buffer_updates, uploaded + 1);
            assert_eq!(res.test_storage_buffer(&mesh, ID), buffer);

            mesh.read_as_storage(res, ID, None);
            res.test_upload_mesh(&mesh);
            assert!(res.test_storage_buffer(&mesh, ID).is_none());
        });
    }
}
