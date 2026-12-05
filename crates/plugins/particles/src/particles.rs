//! The `org.maplibre.particles` layer plugin (`LayerInput::GeometryTiles`).

use core::mem::offset_of;

use mln_plugin::{
    Alignment, AttributeFormat, Color, ColorMode, CullFaceMode, DrawMode, DrawOptions, Draws, Error, EvaluateCx,
    EvaluatedLayer, Evaluation, GroundHeights, Host, LayerDesc, LayerInput, LayerInstance, LayerPlugin, Mesh, MeshDesc,
    PrepareCx, Program, RenderPasses, Result, TerrainMode, TileBuildCx, TileCx, TileGeometryBuilder, TileOrder,
    TileTransform, Vec2, VertexAttribute, VertexBinding,
};

use crate::model::{screen_up_clip, tile_geo_scales};
use crate::program::{ParticlePropsUbo, ParticlesDrawUbo, create_particles_program};
use crate::schema::{
    MAX_FEATURE_DENSITY, PARTICLES_PROPERTIES, SLOT_BLUR, SLOT_COLOR, SLOT_COLOR_END, SLOT_IMAGE, SLOT_OPACITY,
    SLOT_PARTICLES_DENSITY, SLOT_PARTICLES_EMIT_RADIUS, SLOT_SIZE, SLOT_SIZE_CLAMP, SLOT_TIME, SharedProps,
};
use crate::sprite::{QUAD_CORNERS, SpriteCache, UnitQuad};
use crate::tile::{ParticleInstance, build_tile_geometry, decode_anchors};

/// Style layer type name for [`ParticlesPlugin`].
pub const PARTICLES_LAYER_TYPE: &str = "org.maplibre.particles";

/// Layer plugin for `org.maplibre.particles` (particles emitted from point,
/// line, and polygon features of a vector or GeoJSON source).
#[derive(Debug, Default)]
pub struct ParticlesPlugin {
    program: Option<Program>,
    sprite_slot: u32,
    ground_depth_slot: u32,
}

impl ParticlesPlugin {
    /// Creates an uninitialized `org.maplibre.particles` plugin ready to
    /// register.
    #[must_use]
    pub const fn new() -> Self {
        Self { program: None, sprite_slot: 0, ground_depth_slot: 1 }
    }
}

/// Per-layer render-thread instance for [`ParticlesPlugin`].
pub struct ParticlesInstance {
    program: Program,
    sprite_slot: u32,
    ground_depth_slot: u32,
    quad: UnitQuad,
    sprites: SpriteCache,
}

/// Per-tile GPU resources for [`ParticlesInstance`].
pub struct ParticlesTileResources {
    mesh: Mesh,
    ground_heights: GroundHeights,
}

fn particles_is_visible(evaluated: EvaluatedLayer<'_>) -> bool {
    let opacity = evaluated.paint_f32(SLOT_OPACITY).unwrap_or(1.0);
    let density = evaluated.paint_f32_constant_or(SLOT_PARTICLES_DENSITY, 1.0).unwrap_or(1.0);
    let color_a = evaluated.paint_color_constant_or(SLOT_COLOR, Color::WHITE).unwrap_or(Color::WHITE).a;
    let color_end_a = evaluated.paint_color(SLOT_COLOR_END).unwrap_or(Color::TRANSPARENT).a;
    let clamp = evaluated.paint_vec2(SLOT_SIZE_CLAMP).unwrap_or(Vec2::new(0.5, 128.0));
    opacity > 0.0 && density > 0.0 && (color_a > 0.0 || color_end_a > 0.0) && clamp.y > 0.0
}

impl LayerPlugin for ParticlesPlugin {
    type Instance = ParticlesInstance;

    fn desc(&self) -> LayerDesc<'_> {
        LayerDesc {
            name: PARTICLES_LAYER_TYPE,
            input: LayerInput::GeometryTiles,
            tile_order: TileOrder::ById,
            terrain_mode: TerrainMode::StandsHidingBehindGround,
            is_volume: false,
            properties: PARTICLES_PROPERTIES,
            reports_content_elevation: false,
            reads_style_images: true,
            participates_in_placement: false,
        }
    }

    fn init(&mut self, host: &Host<'_>) -> Result<()> {
        let program = create_particles_program(host)?;
        self.sprite_slot = program.texture_slot("sprite_tex")?;
        self.ground_depth_slot = program.texture_slot("ground_depth")?;
        self.program = Some(program);
        Ok(())
    }

    fn create_instance(&self, _evaluated: EvaluatedLayer<'_>) -> Result<Self::Instance> {
        let program = self
            .program
            .clone()
            .ok_or_else(|| Error::invalid_state("ParticlesPlugin::init must run before create_instance"))?;
        Ok(ParticlesInstance {
            program,
            sprite_slot: self.sprite_slot,
            ground_depth_slot: self.ground_depth_slot,
            quad: UnitQuad::default(),
            sprites: SpriteCache::default(),
        })
    }

    fn build_tile_geometry(&self, cx: &mut TileBuildCx<'_>, out: &mut TileGeometryBuilder<'_>) -> Result<()> {
        build_tile_geometry(cx, out)
    }
}

impl LayerInstance for ParticlesInstance {
    type TileResources = ParticlesTileResources;

    fn evaluate(&mut self, cx: EvaluateCx<'_>) -> Evaluation {
        let evaluated = cx.evaluated();
        if !particles_is_visible(evaluated) {
            return Evaluation::passes(RenderPasses::NONE);
        }
        let particle_time = evaluated.paint_f32(SLOT_TIME).unwrap_or(-1.0);
        let animated = (!particle_time.is_finite() || particle_time < 0.0) && cx.time_point_ns().is_some();
        Evaluation { passes: RenderPasses::TRANSLUCENT, needs_repaint: animated, ..Evaluation::default() }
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
        let Some(geometry) = tile.geometry() else {
            return Ok(None);
        };
        let instance_count = geometry.vertex_count(0);
        if instance_count == 0 {
            return Ok(None);
        }
        let Some(instances_vb) = tile.geometry_vertices(0) else {
            return Ok(None);
        };
        let evaluated = cx.evaluated();
        let variant = cx.projection_variant();
        let mut res = cx.resources();
        let paint = tile.paint_attributes(&mut res, evaluated);
        let (quad_vb, quad_ib) = self.quad.get_or_init(&mut res)?;

        let v_attrs = [VertexAttribute::new("corner", AttributeFormat::Short2, 0)];
        let v_bindings = [VertexBinding {
            buffer: quad_vb,
            stride: size_of::<[i16; 2]>() as u32,
            first_vertex: 0,
            attributes: &v_attrs,
        }];
        let i_attrs = [
            VertexAttribute::new("emit_pos", AttributeFormat::Float4, offset_of!(ParticleInstance, emit_pos) as u32),
            VertexAttribute::new("emit_meta", AttributeFormat::Float2, offset_of!(ParticleInstance, emit_meta) as u32),
        ];
        let i_bindings = [VertexBinding {
            buffer: &instances_vb,
            stride: size_of::<ParticleInstance>() as u32,
            first_vertex: 0,
            attributes: &i_attrs,
        }];
        let ranges = geometry.draw_ranges();
        let mesh = res.create_mesh(&MeshDesc {
            program: &self.program,
            projection_variant: variant,
            extra_defines: &[],
            paint_attributes: paint.as_ref(),
            color_mode: ColorMode::AlphaBlended,
            cull_face_mode: CullFaceMode::DISABLED,
            draw_mode: DrawMode::Triangles,
            vertex_bindings: &v_bindings,
            vertex_count: QUAD_CORNERS.len(),
            instance_bindings: &i_bindings,
            indexes: quad_ib,
            ranges: ranges.as_ref(),
            textures: &[],
        })?;
        let ground_heights = res.create_ground_heights()?;
        Ok(Some(ParticlesTileResources { mesh, ground_heights }))
    }

    fn prepare(&mut self, cx: &mut PrepareCx<'_, Self::TileResources>, draws: &mut Draws<'_>) {
        let evaluated = cx.evaluated();
        if !particles_is_visible(evaluated) {
            return;
        }
        let image_name = evaluated.paint_str(SLOT_IMAGE).unwrap_or("").to_owned();
        let Ok((sprite_mode, sprite_tex)) = self.sprites.resolve(cx, &image_name) else {
            return;
        };

        let frame = cx.frame();
        let finfo = frame.info();
        let view = frame.view();
        let vinfo = view.info();
        let zoom = vinfo.zoom as f32;
        let ground_depth = frame.ground_depth_texture();
        let shared = SharedProps::read(evaluated, finfo.time_point_ns);
        let density =
            evaluated.paint_f32_constant_or(SLOT_PARTICLES_DENSITY, 8.0).unwrap_or(8.0).clamp(0.0, MAX_FEATURE_DENSITY);
        let emit_radius = evaluated.paint_f32(SLOT_PARTICLES_EMIT_RADIUS).unwrap_or(0.0).max(0.0);

        let props_ubo = ParticlePropsUbo::from_shared(&shared, density, emit_radius, 0.0, sprite_mode);
        let up_clip = screen_up_clip(
            finfo.pixels_to_gl_units,
            vinfo.camera_to_center_distance as f32,
            vinfo.roll_rad,
            shared.scale,
        );
        let screen = [
            finfo.pixels_to_gl_units[0],
            finfo.pixels_to_gl_units[1],
            finfo.width as f32 / finfo.pixel_ratio.max(1e-6),
            finfo.height as f32 / finfo.pixel_ratio.max(1e-6),
        ];
        let view_vec = [vinfo.camera_to_center_distance as f32, finfo.pixel_ratio, shared.scale, 0.0];
        let layer_id = evaluated.id();

        let tile_count = cx.tile_count();
        let sprite_slot = self.sprite_slot;
        let ground_depth_slot = self.ground_depth_slot;
        let mut main = draws.main();
        let _ = main.set_block(&self.program, "props", bytemuck::bytes_of(&props_ubo));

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
            if changes.paint()
                && let Some(paint) = tile.paint_attributes(&mut res, evaluated)
            {
                let _ = tile_res.mesh.set_paint(&mut res, &paint);
            }
            if finfo.has_ground {
                let anchors = decode_anchors(geometry.metadata());
                let _ =
                    tile_res.ground_heights.apply(&tile_res.mesh, &mut res, frame, draw_id, "ground_height", &anchors);
            }
            let _ = tile_res.mesh.set_texture(&mut res, sprite_slot, Some(&sprite_tex));
            let _ = tile_res.mesh.set_texture(&mut res, ground_depth_slot, ground_depth.as_ref());

            let Ok(projection) = frame.tile_projection(
                draw_id,
                TileTransform { translate_anchor: Alignment::Map, ..TileTransform::default() },
            ) else {
                continue;
            };
            let (tile_scale, tile_geo) = tile_geo_scales(
                draw_id,
                vinfo.zoom,
                vinfo.world_wraps,
                vinfo.is_globe,
                |ll| view.ground_meters_per_world_unit_at(ll),
                vinfo.center,
            );
            let draw_ubo = ParticlesDrawUbo {
                up_clip,
                screen,
                view: view_vec,
                tile_scale,
                tile_geo,
                interp: [
                    geometry.binder_interpolation_factor(layer_id, SLOT_PARTICLES_DENSITY, zoom),
                    geometry.binder_interpolation_factor(layer_id, SLOT_COLOR, zoom),
                    geometry.binder_interpolation_factor(layer_id, SLOT_SIZE, zoom),
                    geometry.binder_interpolation_factor(layer_id, SLOT_BLUR, zoom),
                ],
            };
            let _ = main.push_at(
                &tile_res.mesh,
                tile_id,
                &projection,
                DrawOptions::default(),
                &[bytemuck::bytes_of(&draw_ubo)],
            );
        }
    }
}
