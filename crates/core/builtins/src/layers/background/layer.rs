use mln_engine::draw::globe::tile_mesh;
use mln_engine::draw::projection::{TileTransform, tile_projection};
use mln_engine::draw::{Depth, Draw, DrawRange, Draws, LayerFrame, Mesh, Pass, Passes, Resources, Textures, Uniforms};
use mln_engine::layer::{
    EvaluateCx, Evaluation, FrameTile, Layer, LayerValues, NoTiles, OnTerrain, PrepareCx, UpdateCx,
};
use mln_engine::tile::OverscaledTileID;
use mln_engine::tile_store::tile_cover::{TileCoverParameters, tile_cover};
use mln_gfx::gpu::ShaderKey;
use mln_gfx::projection_variant::ProjectionVariant;
use mln_gfx::types::TextureFilterType;
use mln_gfx::{ColorMode, DepthMaskType};
use mln_style::layers::Background;
use mln_style::range::Range;
use mln_style::subdivision_granularity::SubdivisionGranularitySetting;

use crate::layers::background::pattern_atlas::PatternAtlas;
use crate::layers::background::programs;
use crate::layers::background::ubo::{
    BackgroundDrawableUBO, BackgroundPatternDrawableUBO, BackgroundPatternPropsUBO, BackgroundPropsUBO,
};
use crate::layers::quads::{QUAD_RANGE, QUAD_TRIANGLE_INDICES, TILE_VERTICES, positions};
use crate::layers::{clamp_sampler, push_block, push_draw_at, triangle_mesh};

/// What the layer keeps of a tile: its mesh, and the passes it was built
/// for and whether with a pattern.
pub(crate) struct BackgroundTile {
    mesh: Mesh,
    built_for: (Passes, bool),
}

pub(crate) struct RenderBackgroundLayer {
    /// The patterns of `background-pattern`.
    patterns: PatternAtlas,
}

impl RenderBackgroundLayer {
    /// The passes a tile's draw draws in with the layer's `values`, and
    /// whether it draws a pattern: whenever `background-pattern` is set,
    /// even to a name that no image has, which draws nothing.
    fn built_for(values: &LayerValues<Background>) -> (Passes, bool) {
        let layer = &*values.evaluated;
        let has_pattern = !values.transitioning.background_pattern.is_undefined();
        (layer.render_passes, has_pattern)
    }

    /// The mesh of the draw of the tile `tile_id`, with `shader` and
    /// `color_mode`, in the projection `variant`.
    fn build_tile(
        res: &mut Resources<'_>,
        tile_id: &OverscaledTileID,
        shader: ShaderKey,
        color_mode: ColorMode,
        variant: ProjectionVariant,
    ) -> Mesh {
        let (buffer, vertex_count, indexes, range) = if variant == ProjectionVariant::Globe {
            // The background is not depth tested, so it needs no tile border.
            let mesh = tile_mesh(&tile_id.canonical, false, SubdivisionGranularitySetting::globe().tile);
            let indexes = mesh.triangles.into_flattened();
            let range = DrawRange::indexes(indexes.len());
            (res.vertices(&mesh.vertices), mesh.vertices.len(), res.indexes(&indexes), range)
        } else {
            (res.vertices(&TILE_VERTICES), TILE_VERTICES.len(), res.indexes(&QUAD_TRIANGLE_INDICES), QUAD_RANGE)
        };
        triangle_mesh(
            res,
            shader,
            color_mode,
            vec![positions(&buffer)],
            vertex_count,
            indexes,
            vec![range],
            Textures::default(),
        )
    }

    /// Pushes the draw of `tile_id` into `group`.
    fn push_tile(
        group: &mut mln_engine::draw::Group,
        mesh: &Mesh,
        tile_id: OverscaledTileID,
        draw: Draw,
        pattern: bool,
        frame: &LayerFrame<'_>,
    ) {
        let unwrapped = tile_id.to_unwrapped();
        let projection = tile_projection(&unwrapped, frame, TileTransform::NONE);
        let matrix = projection.fallback_matrix.as_mat4().to_cols_array();
        let proj_ubo = projection.ubo();
        if pattern {
            let coords = crate::layers::pattern_tile_coords(&unwrapped, frame.view);
            let block = BackgroundPatternDrawableUBO {
                matrix,
                pixel_coord_upper: coords.pixel_coord_upper,
                pixel_coord_lower: coords.pixel_coord_lower,
                tile_units_to_pixels: coords.tile_units_to_pixels,
                pad1: 0.0,
                pad2: 0.0,
                pad3: 0.0,
            };
            push_draw_at(group, mesh, tile_id, &proj_ubo, draw, &block);
        } else {
            let block = BackgroundDrawableUBO { matrix };
            push_draw_at(group, mesh, tile_id, &proj_ubo, draw, &block);
        }
    }
}

impl Layer for RenderBackgroundLayer {
    type Style = Background;
    type Input = NoTiles;
    fn crossfades(values: &LayerValues<Background>) -> bool {
        !values.transitioning.background_pattern.is_undefined()
            || values.transitioning.background_pattern.has_transition()
    }
    type Tile = BackgroundTile;
    const TERRAIN: OnTerrain = OnTerrain::Drapes;
    const PICKS_TILES: bool = true;

    fn new(_values: &LayerValues<Background>) -> Self {
        RenderBackgroundLayer { patterns: PatternAtlas::new() }
    }

    /// Keeps a tile's draw built for the passes and pattern the layer draws
    /// with `values`.
    fn keeps(&self, values: &LayerValues<Background>, tile: &BackgroundTile) -> bool {
        tile.built_for == Self::built_for(values)
    }

    /// Pushes the frame's draws of the layer, one of each tile it picked:
    /// the tiles that cover the view, or a drape's tile. It builds the mesh
    /// of a tile it keeps none of.
    fn prepare(
        &mut self,
        cx: &mut PrepareCx<'_, '_, Self>,
        _tiles: &[FrameTile<'_, RenderBackgroundLayer>],
        out: &mut Draws,
    ) {
        let RenderBackgroundLayer { patterns } = self;
        let PrepareCx { base, values, tiles, picked, res, frame, .. } = cx;
        let layer = &*values.evaluated;
        let evaluated = &layer.paint;
        let built_for = Self::built_for(values);
        let (draw_passes, has_pattern) = built_for;

        let program = if has_pattern { &programs::BACKGROUND_PATTERN } else { &programs::BACKGROUND };
        let shader = res.shader_key(program, Uniforms::default(), base.projection_variant);

        let faded = evaluated.background_pattern.faded();
        let pattern_positions = if has_pattern {
            let (Some(from), Some(to)) = (patterns.pattern(faded.from.id()), patterns.pattern(faded.to.id())) else {
                // The pattern isn't valid: the layer draws nothing.
                return;
            };
            Some((from, to))
        } else {
            None
        };
        if has_pattern {
            patterns.upload(res);
        }
        let pattern_texture = patterns.texture().filter(|_| has_pattern);
        if let Some(texture) = pattern_texture {
            res.set_sampler(texture, clamp_sampler(TextureFilterType::Linear));
        }

        let variant = base.projection_variant;
        let color_mode = if draw_passes == Passes::only(Pass::Translucent) {
            ColorMode::alpha_blended()
        } else {
            ColorMode::unblended()
        };
        for &tile_id in *picked {
            let Some(entry) = tiles.entry(&tile_id) else { continue };
            let cached = entry.value.get_or_insert_with(|| BackgroundTile {
                mesh: Self::build_tile(res, &tile_id, shader.clone(), color_mode, variant),
                built_for,
            });
            if pattern_texture.is_some() {
                cached.mesh.set_texture(
                    res,
                    const { programs::BACKGROUND_PATTERN.texture_slot("image") },
                    pattern_texture,
                );
            }
            let draw = Draw {
                order: cached.mesh.seq(),
                opaque: draw_passes.contains(Pass::Opaque),
                depth: Depth::Layer { sub_layer: 0, mask: DepthMaskType::ReadWrite },
                ..Draw::DEFAULT
            };
            Self::push_tile(out.main(), &cached.mesh, tile_id, draw, has_pattern, frame);
        }

        let texsize = patterns.pixel_size();
        let opacity = *evaluated.background_opacity.uniform();
        let group = out.main();
        if let Some((from, to)) = pattern_positions {
            let crossfade = &layer.crossfade;
            let f2 = |[x, y]: [u16; 2]| [f32::from(x), f32::from(y)];
            let props = BackgroundPatternPropsUBO {
                pattern_tl_a: f2(from.tl()),
                pattern_br_a: f2(from.br()),
                pattern_tl_b: f2(to.tl()),
                pattern_br_b: f2(to.br()),
                pattern_size_a: from.display_size(),
                pattern_size_b: to.display_size(),
                scale_a: crossfade.from_scale,
                scale_b: crossfade.to_scale,
                mix: crossfade.t,
                opacity,
                texsize: [texsize.width as f32, texsize.height as f32],
                pad1: 0.0,
                pad2: 0.0,
            };
            push_block(group, &props);
        } else {
            let props = BackgroundPropsUBO {
                color: evaluated.background_color.uniform().to_premultiplied(),
                opacity,
                pad1: 0.0,
                pad2: 0.0,
                pad3: 0.0,
            };
            push_block(group, &props);
        }
    }

    /// Draws nothing where the layer is transparent, and in the opaque pass
    /// too where it is opaque, for the layers below the frame's opaque pass
    /// cutoff. Without a pattern and where it shows, it is one solid color.
    fn evaluate(&mut self, cx: EvaluateCx<'_, Self>) -> Evaluation {
        let evaluated = &cx.evaluated.paint;
        let opacity = *evaluated.background_opacity.uniform();
        let color = *evaluated.background_color.uniform();
        let pattern = !cx.values.transitioning.background_pattern.is_undefined();
        let evaluation = if opacity == 0.0 {
            Evaluation::NONE
        } else if pattern || opacity < 1.0 || color.alpha() < 1.0 {
            Evaluation::TRANSLUCENT
        } else {
            Evaluation::OPAQUE
        };
        let solid = (!pattern && opacity > 0.0).then(|| color * opacity);
        Evaluation { solid, drapes_by_zoom: opacity > 0.0 && pattern, ..evaluation }
    }

    /// Picks the tiles that cover the view, which the layer draws, having no
    /// source, and packs its patterns, again those whose images the style
    /// replaced.
    fn update(&mut self, mut cx: UpdateCx<'_, '_, Self>, _tiles: &[FrameTile<'_, RenderBackgroundLayer>]) {
        let (state, update_parameters, images) =
            (cx.parameters.view, cx.parameters.update_parameters, cx.parameters.images);
        let zoom = state.integer_zoom();
        let tiles = tile_cover(
            &TileCoverParameters {
                view: state.clone(),
                tile_lod_min_radius: update_parameters.tile_lod_min_radius,
                tile_lod_scale: update_parameters.tile_lod_scale,
                tile_lod_pitch_threshold: update_parameters.tile_lod_pitch_threshold,
                tile_lod_mode: update_parameters.tile_lod_mode,
                requested_zoom: None,
                round_zoom: false,
                max_content_elevation: 0.0,
                // A background tile fills only itself.
                content_overflows: false,
            },
            zoom,
            Range::new(0u8, zoom),
            None,
        );
        cx.pick_tiles(tiles);

        let evaluated = &cx.values.evaluated.paint;
        let faded = evaluated.background_pattern.faded();
        if !faded.to.is_empty() {
            // The encode uploads the atlas image with the patterns.
            self.patterns.remove_stale(images);
            self.patterns.add(faded.from.id(), images);
            self.patterns.add(faded.to.id(), images);
        }
    }
}
