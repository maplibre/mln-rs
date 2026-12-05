//! Central opcode router for all guest-to-host RPC calls (`HostOp`).

use mln_plugin_abi::{HostOp, pod};
use mln_style::error::ErrorKind;

use crate::error::Error;
use crate::plugin_host::{HostReply, context, expression, extension, layer, program, projection, query, resources};

pub(crate) fn handle_host_call(opcode: u32, handle: u64, req: &[u8], payload: &[u8]) -> Result<HostReply, Error> {
    let Some(op) = HostOp::from_u32(opcode) else {
        return Err(Error::new(ErrorKind::Unsupported, format!("unknown plugin host opcode {opcode:#x}")));
    };

    match op {
        // 0x0000: Registration & global
        HostOp::RegisterLayer => layer::register_layer(req, payload),
        HostOp::RegisterExpression => expression::register_expression(req, payload),
        HostOp::RegisterProjection => projection::register_projection(req, payload),
        HostOp::RegisterMember => extension::register_member(req, payload),
        HostOp::RegisterRouter => extension::register_router(req, payload),
        HostOp::ClockNowNs => Ok(HostReply::reply(pod::encode_i64(mln_style::time::clock_now_ns()).to_vec())),

        // 0x0100: Shader programs & ground-height caches
        HostOp::ProgramCreate => program::create_program(req),
        HostOp::ProgramRelease => Ok(program::release_program(handle)),
        HostOp::ProgramBufferId => program::buffer_id(handle, req),
        HostOp::ProgramTextureSlot => program::texture_slot(handle, req),
        HostOp::GroundHeightsCreate => Ok(resources::ground_heights_create()),
        HostOp::GroundHeightsRelease => Ok(resources::ground_heights_release(handle)),
        HostOp::GroundHeightsApply => resources::ground_heights_apply(handle, req, payload),

        // 0x0200: EvaluatedLayer & EvaluateCx
        HostOp::EvaluatedLayerId => context::evaluated_layer_id(handle),
        HostOp::EvaluatedLayerPaint => context::evaluated_layer_paint(handle, req),
        HostOp::EvaluatedLayerMember => extension::evaluated_layer_member(handle, req),
        HostOp::EvaluateCxEvalExpr => extension::evaluate_cx_eval_expr(handle, req),

        // 0x0300: View & Frame
        HostOp::ViewInfo => context::view_info(handle),
        HostOp::ViewEyeWorld => context::view_eye_world(handle),
        HostOp::ViewWorldFromLatLng => context::view_world_from_lat_lng(handle, req),
        HostOp::ViewLatLngNearCenter => context::view_lat_lng_near_center(handle, req),
        HostOp::ViewGroundMetersPerWorldUnit => context::view_ground_meters_per_world_unit(handle, req),
        HostOp::ViewWorldCopies => context::view_world_copies(handle),
        HostOp::ViewProjectTilePoint => context::view_project_tile_point(handle, req),
        HostOp::ViewMapAlignedScaleAt => context::view_map_aligned_scale_at(handle, req),
        HostOp::ViewGlobeExtrudeScale => context::view_globe_extrude_scale(handle, req),
        HostOp::ViewTileUnitTranslation => context::view_tile_unit_translation(handle, req),
        HostOp::FrameInfo => context::frame_info(handle),
        HostOp::FrameTileProjection => context::frame_tile_projection(handle, req),
        HostOp::FrameCameraRelativeProjection => context::frame_camera_relative_projection(handle, req),
        HostOp::FrameGroundHeight => context::frame_ground_height(handle, req),
        HostOp::FrameGroundDepthTexture => context::frame_ground_depth_texture(handle),
        HostOp::FrameCollisionShapes => context::frame_collision_shapes(handle),

        // 0x0400: Tile & TileGeometry
        HostOp::TileInfo => context::tile_info(handle),
        HostOp::TileGeometryVertices => context::tile_geometry_vertices(handle, req),
        HostOp::TileGeometryIndexes => context::tile_geometry_indexes(handle, req),
        HostOp::TilePaintAttributes => context::tile_paint_attributes(handle, req),
        HostOp::TileRasterInfo => context::tile_raster_info(handle),
        HostOp::TileResource => context::tile_resource(handle, req),
        HostOp::TilePlacementStates => context::tile_placement_states(handle),
        HostOp::TileGeometryInfo => context::tile_geometry_info(handle),
        HostOp::TileGeometryBinderInterpolationFactor => {
            context::tile_geometry_binder_interpolation_factor(handle, req)
        }
        HostOp::TileGeometryBinderStatisticsMaxF32 => context::tile_geometry_binder_statistics_max_f32(handle, req),

        // 0x0500: UpdateCx, PrepareCx & PaintResources
        HostOp::UpdateCxInfo => context::update_cx_info(handle),
        HostOp::UpdateCxPickTiles => context::update_cx_pick_tiles(handle, req),
        HostOp::PrepareCxInfo => context::prepare_cx_info(handle),
        HostOp::PrepareCxTileResources => context::prepare_cx_tile_resources(handle, req),
        HostOp::PrepareCxTakeTileChanges => context::prepare_cx_take_tile_changes(handle, req),
        HostOp::PrepareCxStyleImage => context::prepare_cx_style_image(handle, req),
        HostOp::PrepareCxReadSharedTarget => context::prepare_cx_read_shared_target(handle, req),
        HostOp::PrepareCxSharedTargetInfo => context::prepare_cx_shared_target_info(handle, req),
        HostOp::PrepareCxRequestRepaint => context::prepare_cx_request_repaint(handle, req),
        HostOp::PaintResource => context::paint_resource(handle, req),

        // 0x0600: TileBuildCx & TileGeometryBuilder
        HostOp::TileBuildCxInfo => context::tile_build_cx_info(handle),
        HostOp::TileBuildCxEvalLayout => context::tile_build_cx_eval_layout(handle, req),
        HostOp::TileBuildCxEvalDrawResource => context::tile_build_cx_eval_draw_resource(handle, req),
        HostOp::TileBuildCxEvalLayoutResource => context::tile_build_cx_eval_layout_resource(handle, req),
        HostOp::TileBuildCxLoadFeature => context::tile_build_cx_load_feature(handle, req),
        HostOp::TileBuildCxFeatureRing => context::tile_build_cx_feature_ring(handle, req),
        HostOp::TileBuildCxPopulateBinders => context::tile_build_cx_populate_binders(handle, req),
        HostOp::TileBuildCxIndexCurrentFeature => context::tile_build_cx_index_current_feature(handle),
        HostOp::TileBuildCxDependOnImage => context::tile_build_cx_depend_on_image(handle, req),
        HostOp::TileGeomBuilderAddVertices => context::tile_geom_builder_add_vertices(handle, req, payload),
        HostOp::TileGeomBuilderAddIndexes => context::tile_geom_builder_add_indexes(handle, payload),
        HostOp::TileGeomBuilderAddDrawRange => context::tile_geom_builder_add_draw_range(handle, req),
        HostOp::TileGeomBuilderSetMetadata => context::tile_geom_builder_set_metadata(handle, payload),
        HostOp::TileGeomBuilderSetMaxElevation => context::tile_geom_builder_set_max_elevation(handle, req),
        HostOp::TileGeomBuilderAddCollisionItem => context::tile_geom_builder_add_collision_item(handle, req),

        // 0x0700: GPU Resources & handle lifecycle
        HostOp::ResourcesCreateVertices => resources::create_vertices(handle, req, payload),
        HostOp::ResourcesUpdateVertices => resources::update_vertices(handle, req, payload),
        HostOp::ResourcesCreateIndexes => resources::create_indexes(handle, payload),
        HostOp::ResourcesQuadIndexes => resources::quad_indexes(handle),
        HostOp::ResourcesCreateTexture => resources::create_texture(handle, req),
        HostOp::ResourcesWriteTexture => resources::write_texture(handle, req, payload),
        HostOp::ResourcesCreateTarget => resources::create_target(handle, req),
        HostOp::ResourcesTargetSetSize => resources::target_set_size(handle, req),
        HostOp::ResourcesTargetHolds => resources::target_holds(handle, req),
        HostOp::TargetTexture => resources::target_texture(handle),
        HostOp::ResourcesCreateMesh => resources::create_mesh(handle, req),
        HostOp::ResourcesMeshSetTexture => resources::mesh_set_texture(handle, req),
        HostOp::ResourcesMeshSetSampler => resources::mesh_set_sampler(handle, req),
        HostOp::ResourcesMeshSetPaint => resources::mesh_set_paint(handle, req),
        HostOp::ResourcesMeshBindVertices => resources::mesh_bind_vertices(handle, req),
        HostOp::TextureClone => resources::texture_clone(handle),
        HostOp::VertexBufferRelease => Ok(resources::vertex_buffer_release(handle)),
        HostOp::IndexBufferRelease => Ok(resources::index_buffer_release(handle)),
        HostOp::TextureRelease => Ok(resources::texture_release(handle)),
        HostOp::TargetRelease => Ok(resources::target_release(handle)),
        HostOp::PaintAttributesRelease => Ok(resources::paint_attributes_release(handle)),
        HostOp::MeshRelease => Ok(resources::mesh_release(handle)),

        // 0x0800: Draws, DrawGroup & AfterGpu
        HostOp::DrawsPush => resources::draws_push(handle, req, payload),
        HostOp::DrawsSetBlock => resources::draws_set_block(handle, req, payload),
        HostOp::DrawsSetComposite => resources::draws_set_composite(handle, req),
        HostOp::DrawsLend => resources::draws_lend(handle, req),
        HostOp::AfterGpuClone => resources::after_gpu_clone(handle),
        HostOp::AfterGpuRelease => Ok(resources::after_gpu_release(handle)),
        HostOp::AfterGpuPush => resources::after_gpu_push(handle, req, payload),

        // 0x0900: Decoded resources
        HostOp::ResourceBuilderSetLayout => context::resource_builder_set_layout(handle, payload),
        HostOp::ResourceBuilderAddBuffer => context::resource_builder_add_buffer(handle, payload),
        HostOp::ResourceBuilderAddEncodedImage => context::resource_builder_add_encoded_image(handle, req, payload),
        HostOp::LoadedResourceBuffer => context::loaded_resource_buffer(handle, req),
        HostOp::LoadedResourceImage => context::loaded_resource_image(handle, req),
        HostOp::LoadedResourceDowngrade => context::loaded_resource_downgrade(handle),
        HostOp::LoadedResourceRelease => Ok(context::loaded_resource_release(handle)),
        HostOp::WeakResourceIsAlive => context::weak_resource_is_alive(handle),
        HostOp::WeakResourceRelease => Ok(context::weak_resource_release(handle)),

        // 0x0A00: Rendered-feature queries (HitCx & FrameQueryCx)
        HostOp::HitCxInfo => query::hit_cx_info(handle),
        HostOp::HitCxFeatureRing => query::hit_cx_feature_ring(handle, req),
        HostOp::HitCxEvalProperty => query::hit_cx_eval_property(handle, req),
        HostOp::HitCxGroundHeight => query::hit_cx_ground_height(handle, req),
        HostOp::HitCxTranslatedQueryGeometry => query::hit_cx_translated_query_geometry(handle, req),
        HostOp::HitCxPlaneGeometry => query::hit_cx_plane_geometry(handle, req),
        HostOp::HitCxViewportPoint => query::hit_cx_viewport_point(handle, req),
        HostOp::HitCxMapAlignedScaleAt => query::hit_cx_map_aligned_scale_at(handle, req),
        HostOp::HitCxPitchScaledSize => query::hit_cx_pitch_scaled_size(handle, req),
        HostOp::HitCxShows => query::hit_cx_shows(handle, req),
        HostOp::FrameQueryCxInfo => query::frame_query_cx_info(handle),
        HostOp::FrameQueryCxGroundHeight => query::frame_query_cx_ground_height(handle, req),
        HostOp::FrameQueryCxGroundVisibility => query::frame_query_cx_ground_visibility(handle, req),
        HostOp::FrameQueryCxPushFeatureJson => query::frame_query_cx_push_feature_json(handle, payload),
        HostOp::FrameQueryCxPushPointFeature => query::frame_query_cx_push_point_feature(handle, req),

        // 0x0B00: Style extensions (ExprCompileCx, StyleView & Routes)
        HostOp::ExprCompile => extension::expr_compile(handle, req, payload),
        HostOp::CompiledExprRelease => Ok(extension::compiled_expr_release(handle)),
        HostOp::StyleViewLayers => extension::style_view_layers(handle),
        HostOp::StyleViewRootMember => extension::style_view_root_member(handle, req),
        HostOp::StyleViewLayerMember => extension::style_view_layer_member(handle, req),
        HostOp::RoutesTarget => extension::routes_target(handle, req),
        HostOp::RoutesRoute => extension::routes_route(handle, req),
    }
}
