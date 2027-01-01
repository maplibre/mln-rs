//! Central opcode router for all guest-to-host RPC calls (`HostOp`).

use mln_rpc::plugin::HostOp;
use mln_rpc::plugin::render::{self, RenderCommand, RenderOp};
use mln_style::error::ErrorKind;

use crate::host::error::Error;
use crate::host::plugin_host::{
    HandleOwner, HostReply, context, expression, extension, layer, program, projection, query, resources, sprite,
};

/// The handle of one guest-to-host call, for handlers that borrow its object
/// mutably.
///
/// Only this router creates one, once per call or command. A `&mut` borrowed from
/// it can't outlive the call, during which the enclosing `CallScope` keeps the
/// object alive, and a handler can't hold two such borrows at once.
pub(crate) struct ExclusiveHandle(u64);

impl ExclusiveHandle {
    pub(crate) fn id(&self) -> u64 {
        self.0
    }
}

pub(crate) fn handle_host_call(owner: HandleOwner, call: mln_rpc::Call<'_>) -> Result<HostReply, Error> {
    let mln_rpc::Call { opcode, handle, request: req, payload } = call;
    let Some(op) = HostOp::from_u32(opcode) else {
        return Err(Error::new(ErrorKind::Unsupported, format!("unknown plugin host opcode {opcode:#x}")));
    };

    op.validate_receiver(handle)?;
    let exclusive = &mut ExclusiveHandle(handle);
    mln_rpc::dispatch_plugin! { host, HostOp, op, req, payload, Error::from;
        // 0x0000: Registration & global
        RegisterLayer(input) => layer::register_layer(owner, &input, payload),
        RegisterExpression(input) => expression::register_expression(owner, input, payload),
        RegisterProjection(input) => projection::register_projection(owner, input, payload),
        RegisterMember(input) => extension::register_member(owner, input, payload),
        RegisterFeatureTransform(input) => extension::register_feature_transform(owner, input, payload),
        RegisterSprite(name) => sprite::register(owner, name, payload),
        ClockNowNs(()) => HostReply::wire(&mln_style::time::clock_now_ns()),

        // 0x0100: Shader programs & ground-height caches
        ProgramCreate(input) => program::create_program(owner, &input),
        ProgramRelease(()) => Ok(program::release_program(owner, handle)),
        ProgramBufferId(input) => program::buffer_id(owner, handle, input),
        ProgramTextureSlot(input) => program::texture_slot(owner, handle, input),
        GroundHeightsCreate(()) => resources::ground_heights_create(owner, handle),
        GroundHeightsRelease(()) => Ok(resources::ground_heights_release(owner, handle)),

        // 0x0200: EvaluatedLayer & EvaluateCx
        EvaluatedSnapshot(()) => context::evaluated_snapshot(owner,handle),
        EvaluateCxEvalExpr(input) => extension::evaluate_cx_eval_expr(owner, handle, input),

        // 0x0300: View & Frame
        ViewInfo(()) => context::view_info(handle),
        ViewEyeWorld(()) => context::view_eye_world(handle),
        ViewWorldFromLatLng(input) => context::view_world_from_lat_lng(handle, input),
        ViewLatLngNearCenter(input) => context::view_lat_lng_near_center(handle, input),
        ViewGroundMetersPerWorldUnit(input) => context::view_ground_meters_per_world_unit(handle, input),
        ViewWorldCopies(()) => context::view_world_copies(handle),
        ViewProjectTilePoint(input) => context::view_project_tile_point(handle, input),
        ViewMapAlignedScaleAt(input) => context::view_map_aligned_scale_at(handle, input),
        ViewGlobeExtrudeScale(input) => context::view_globe_extrude_scale(handle, input),
        ViewTileUnitTranslation(input) => context::view_tile_unit_translation(handle, input),
        ViewTileGroundFrame(input) => context::view_tile_ground_frame(handle, input),
        ViewHeightMetersPerWorldUnit(()) => context::view_height_meters_per_world_unit(handle),
        FrameTileProjections(input) => context::frame_tile_projections(handle, input),
        FrameCameraRelativeProjection(input) => context::frame_camera_relative_projection(handle, input),
        FrameGroundHeight(input) => context::frame_ground_height(handle, input),
        FrameGroundDepthTexture(()) => context::frame_ground_depth_texture(owner, handle),
        FrameCollisionShapes(()) => context::frame_collision_shapes(handle),
        FrameShadowMapTexture(()) => context::frame_shadow_map_texture(owner, handle),
        FrameShadowCasterProjection(input) => context::frame_shadow_caster_projection(handle, input),
        FrameShadowTileReceiver(input) => context::frame_shadow_tile_receiver(handle, input),

        // 0x0400: Tile & TileGeometry
        TileGeometryVertices(input) => context::tile_geometry_vertices(owner, handle, input),
        TileGeometryIndexes(input) => context::tile_geometry_indexes(owner, handle, input),
        TilePaintAttributes(input) => context::tile_paint_attributes(owner, handle, input, payload),
        TileRasterInfo(()) => context::tile_raster_info(handle),
        TileResource(input) => context::tile_resource(owner, handle, input),
        TilePlacementStates(()) => context::tile_placement_states(handle),
        TileGeometryInfo(()) => context::tile_geometry_info(handle),
        TileGeometryBinders(input) => context::tile_geometry_binders(handle, &input),

        // 0x0500: UpdateCx, PrepareCx & PaintResources
        UpdateCxTiles(()) => context::update_cx_tiles(handle),
        UpdateCxPickTiles(input) => context::update_cx_pick_tiles(handle, input),
        UpdateCxSetElevationBounds(input) => context::update_cx_set_elevation_bounds(handle, input),
        PrepareCxStyleImage(input) => context::prepare_cx_style_image(handle, input),
        PrepareCxStyleImageTexture(input) => context::prepare_cx_style_image_texture(owner, handle, input),
        PrepareCxReadSharedTarget(input) => context::prepare_cx_read_shared_target(owner, handle, input),
        PrepareCxSharedTargetInfo(input) => context::prepare_cx_shared_target_info(handle, input),
        PrepareCxRequestRepaint(input) => context::prepare_cx_request_repaint(handle, input),
        PaintResource(input) => context::paint_resource(owner, handle, input),

        // 0x0600: TileBuildCx
        TileBuildCxInfo(()) => context::tile_build_cx_info(exclusive),
        TileBuildCxEvalLayout(input) => context::tile_build_cx_eval_layout(exclusive, input),
        TileBuildCxFeatures(input) => context::tile_build_cx_features(exclusive, input),
        TileBuildCxApply(req) => context::tile_build_cx_apply(exclusive, req),
        TileBuildCxDependOnImage(input) => context::tile_build_cx_depend_on_image(exclusive, input),
        TileBuildCxGroundFrames(()) => context::tile_build_cx_ground_frames(exclusive, payload),

        // 0x0700: GPU Resources & handle lifecycle
        ResourcesCreateVertices(input) => resources::create_vertices(owner, handle, input, payload),
        ResourcesUpdateVertices(input) => resources::update_vertices(owner, handle, input, payload),
        ResourcesCreateIndexes(()) => resources::create_indexes(owner, handle, payload),
        ResourcesQuadIndexes(()) => resources::quad_indexes(owner, handle),
        ResourcesCreateTexture(input) => resources::create_texture(owner, handle, input),
        ResourcesWriteTexture(input) => resources::write_texture(owner, handle, input, payload),
        ResourcesCreateTarget(input) => resources::create_target(owner, handle, input),
        ResourcesTargetSetSize(input) => resources::target_set_size(owner, handle, input),
        ResourcesTargetHolds(input) => resources::target_holds(owner, handle, input),
        TargetTexture(()) => resources::target_texture(owner, handle),
        ResourcesCreateMesh(input) => resources::create_mesh(owner, handle, &input),
        TextureClone(()) => resources::texture_clone(owner, handle),
        VertexBufferRelease(()) => Ok(resources::vertex_buffer_release(owner, handle)),
        IndexBufferRelease(()) => Ok(resources::index_buffer_release(owner, handle)),
        TextureRelease(()) => Ok(resources::texture_release(owner, handle)),
        TargetRelease(()) => Ok(resources::target_release(owner, handle)),
        PaintAttributesRelease(()) => Ok(resources::paint_attributes_release(owner, handle)),
        MeshRelease(()) => Ok(resources::mesh_release(owner, handle)),

        // 0x0800: Draws, DrawGroup & AfterGpu
        RenderBatch(req) => {
            render_batch(owner, req, payload)?;
            Ok(HostReply::empty())
        },
        DrawsLend(input) => resources::draws_lend(owner, exclusive, input),
        AfterGpuClone(()) => resources::after_gpu_clone(owner, handle),
        AfterGpuRelease(()) => Ok(resources::after_gpu_release(owner, handle)),
        AfterGpuPush(input) => resources::after_gpu_push(owner, handle, input, payload),

        // 0x0900: Decoded resources
        ResourceBuilderSetLayout(()) => context::resource_builder_set_layout(exclusive, payload),
        ResourceBuilderAddBuffer(()) => context::resource_builder_add_buffer(exclusive, payload),
        ResourceBuilderAddEncodedImage(input) => context::resource_builder_add_encoded_image(exclusive, input, payload),
        LoadedResourceBuffer(input) => context::loaded_resource_buffer(owner, handle, input),
        LoadedResourceImage(input) => context::loaded_resource_image(owner, handle, input),
        LoadedResourceDowngrade(()) => context::loaded_resource_downgrade(owner, handle),
        LoadedResourceRelease(()) => Ok(context::loaded_resource_release(owner, handle)),
        WeakResourceIsAlive(()) => context::weak_resource_is_alive(owner, handle),
        WeakResourceRelease(()) => Ok(context::weak_resource_release(owner, handle)),

        // 0x0A00: Rendered-feature queries (HitCx & FrameQueryCx)
        HitCxEvalProperty(input) => query::hit_cx_eval_property(handle, input),
        HitCxGroundHeight(input) => query::hit_cx_ground_height(handle, input),
        HitCxTranslatedQueryGeometry(input) => query::hit_cx_translated_query_geometry(handle, input),
        HitCxPlaneGeometry(input) => query::hit_cx_plane_geometry(handle, input),
        HitCxViewportPoint(input) => query::hit_cx_viewport_point(handle, input),
        HitCxMapAlignedScaleAt(input) => query::hit_cx_map_aligned_scale_at(handle, input),
        HitCxPitchScaledSize(input) => query::hit_cx_pitch_scaled_size(handle, input),
        HitCxShows(input) => query::hit_cx_shows(handle, input),
        FrameQueryCxGroundHeight(input) => query::frame_query_cx_ground_height(exclusive, input),
        FrameQueryCxGroundVisibility(input) => query::frame_query_cx_ground_visibility(exclusive, input),
        FrameQueryCxPushFeatureJson(()) => query::frame_query_cx_push_feature_json(exclusive, payload),
        FrameQueryCxPushPointFeature(input) => query::frame_query_cx_push_point_feature(exclusive, input),

        // 0x0B00: Style extensions (ExprCompileCx, StyleView & FeatureTransform)
        ExprCompile(input) => extension::expr_compile(owner, exclusive, input, payload),
        CompiledExprRelease(()) => Ok(extension::compiled_expr_release(owner, handle)),
        TransformPlanAttach(input) => extension::transform_plan_attach(exclusive, input, payload),
        TransformCxInfo(()) => extension::transform_cx_info(exclusive),
        TransformCxLoadFeature(input) => extension::transform_cx_load_feature(exclusive, input),
        TransformCxFeatureRing(input) => extension::transform_cx_feature_ring(exclusive, input),
        TransformCxLoadAuxFeature(input) => extension::transform_cx_load_aux_feature(exclusive, input),
        TransformCxAuxFeatureRing(input) => extension::transform_cx_aux_feature_ring(exclusive, input),
        TransformBuilderDropFeature(input) => extension::transform_builder_drop_feature(exclusive, input),
        TransformBuilderReplaceGeometry(input) => extension::transform_builder_replace_geometry(exclusive, input, payload),
    }
}

/// Each command exclusively borrows its receiver until the next command.
/// The command vocabulary cannot recursively dispatch another batch.
pub(super) fn render_batch(owner: HandleOwner, message: &[u8], payload: &[u8]) -> Result<(), Error> {
    render::visit(message, payload, |RenderCommand { op, handle, request, payload }| {
        let exclusive = &mut ExclusiveHandle(handle);
        match op {
            RenderOp::Push => resources::draws_push(owner, exclusive, request, payload),
            RenderOp::SetBlock => resources::draws_set_block(owner, exclusive, request, payload),
            RenderOp::SetComposite => resources::draws_set_composite(owner, exclusive, request),
            RenderOp::MeshSetTexture => resources::mesh_set_texture(owner, handle, request),
            RenderOp::MeshSetSampler => resources::mesh_set_sampler(owner, handle, request),
            RenderOp::MeshSetPaint => resources::mesh_set_paint(owner, handle, request),
            RenderOp::MeshBindVertices => resources::mesh_bind_vertices(owner, handle, request),
            RenderOp::TakeTileChanges => context::take_tile_changes(handle, request),
            RenderOp::GroundHeightsApply => resources::ground_heights_apply(owner, handle, request, payload),
        }?;
        Ok(())
    })
}
