//! Central opcode router for all guest-to-host RPC calls (`HostOp`).

use mln_plugin_abi::pod;

use crate::error::Error;
use crate::plugin_host::{
    GlobalHandleKind, HandleOwner, HostReply, RenderHandleKind, context, expression, extension, layer, program,
    projection, query, release_global_handle, release_render_handle, resources,
};

macro_rules! define_op_consts {
    ($($variant:ident),* $(,)?) => {
        #[expect(non_upper_case_globals, reason = "mirrors HostOp variant names for pattern matching")]
        mod op {
            use mln_plugin_abi::HostOp;
            $(pub(super) const $variant: u32 = HostOp::$variant as u32;)*
        }
    };
}

define_op_consts!(
    RegisterLayer,
    RegisterExpression,
    RegisterProjection,
    RegisterMember,
    RegisterRouter,
    ClockNowNs,
    ProgramCreate,
    ProgramRelease,
    ProgramBufferId,
    ProgramTextureSlot,
    GroundHeightsCreate,
    GroundHeightsRelease,
    GroundHeightsApply,
    EvaluatedLayerId,
    EvaluatedLayerPaint,
    EvaluatedLayerMember,
    EvaluateCxEvalExpr,
    ViewInfo,
    ViewEyeWorld,
    ViewWorldFromLatLng,
    ViewLatLngNearCenter,
    ViewGroundMetersPerWorldUnit,
    ViewWorldCopies,
    ViewProjectTilePoint,
    ViewMapAlignedScaleAt,
    ViewGlobeExtrudeScale,
    ViewTileUnitTranslation,
    FrameInfo,
    FrameTileProjection,
    FrameCameraRelativeProjection,
    FrameGroundHeight,
    FrameGroundDepthTexture,
    FrameCollisionShapes,
    TileInfo,
    TileGeometryVertices,
    TileGeometryIndexes,
    TilePaintAttributes,
    TileRasterInfo,
    TileResource,
    TilePlacementStates,
    TileGeometryInfo,
    TileGeometryBinderInterpolationFactor,
    TileGeometryBinderStatisticsMaxF32,
    UpdateCxInfo,
    UpdateCxPickTiles,
    PrepareCxInfo,
    PrepareCxTileResources,
    PrepareCxTakeTileChanges,
    PrepareCxStyleImage,
    PrepareCxReadSharedTarget,
    PrepareCxSharedTargetInfo,
    PrepareCxRequestRepaint,
    PaintResource,
    TileBuildCxInfo,
    TileBuildCxEvalLayout,
    TileBuildCxEvalDrawResource,
    TileBuildCxEvalLayoutResource,
    TileBuildCxLoadFeature,
    TileBuildCxFeatureRing,
    TileBuildCxPopulateBinders,
    TileBuildCxIndexCurrentFeature,
    TileBuildCxDependOnImage,
    TileGeomBuilderAddVertices,
    TileGeomBuilderAddIndexes,
    TileGeomBuilderAddDrawRange,
    TileGeomBuilderSetMetadata,
    TileGeomBuilderSetMaxElevation,
    TileGeomBuilderAddCollisionItem,
    ResourcesCreateVertices,
    ResourcesUpdateVertices,
    ResourcesCreateIndexes,
    ResourcesQuadIndexes,
    ResourcesCreateTexture,
    ResourcesWriteTexture,
    ResourcesCreateTarget,
    ResourcesTargetSetSize,
    ResourcesTargetHolds,
    TargetTexture,
    ResourcesCreateMesh,
    ResourcesMeshSetTexture,
    ResourcesMeshSetSampler,
    ResourcesMeshSetPaint,
    ResourcesMeshBindVertices,
    TextureClone,
    VertexBufferRelease,
    IndexBufferRelease,
    TextureRelease,
    TargetRelease,
    PaintAttributesRelease,
    MeshRelease,
    DrawsPush,
    DrawsSetBlock,
    DrawsSetComposite,
    DrawsLend,
    AfterGpuClone,
    AfterGpuRelease,
    AfterGpuPush,
    ResourceBuilderSetLayout,
    ResourceBuilderAddBuffer,
    ResourceBuilderAddEncodedImage,
    LoadedResourceBuffer,
    LoadedResourceImage,
    LoadedResourceDowngrade,
    LoadedResourceRelease,
    WeakResourceIsAlive,
    WeakResourceRelease,
    HitCxInfo,
    HitCxFeatureRing,
    HitCxEvalProperty,
    HitCxGroundHeight,
    HitCxTranslatedQueryGeometry,
    HitCxPlaneGeometry,
    HitCxViewportPoint,
    HitCxMapAlignedScaleAt,
    HitCxPitchScaledSize,
    HitCxShows,
    FrameQueryCxInfo,
    FrameQueryCxGroundHeight,
    FrameQueryCxGroundVisibility,
    FrameQueryCxPushFeatureJson,
    FrameQueryCxPushPointFeature,
    ExprCompile,
    CompiledExprRelease,
    StyleViewLayers,
    StyleViewRootMember,
    StyleViewLayerMember,
    RoutesTarget,
    RoutesRoute,
);

macro_rules! op {
    ($variant:ident) => {
        op::$variant
    };
}

pub(crate) fn handle_host_call(
    owner: HandleOwner,
    opcode: u32,
    handle: u64,
    req: &[u8],
    payload: &[u8],
) -> Result<HostReply, Error> {
    let mut out = HostReply::empty();
    match opcode >> 8 {
        0x00 | 0x01 => dispatch_global_and_programs(opcode, owner, handle, req, payload, &mut out)?,
        0x02 | 0x0B => dispatch_extensions(opcode, owner, handle, req, payload, &mut out)?,
        0x03 => dispatch_view_and_frame(opcode, owner, handle, req, &mut out)?,
        0x04 => dispatch_tile(opcode, owner, handle, req, &mut out)?,
        0x05 => dispatch_update_and_prepare(opcode, owner, handle, req, &mut out)?,
        0x06 => dispatch_tile_build(opcode, handle, req, payload, &mut out)?,
        0x07 | 0x08 => dispatch_gpu_and_draws(opcode, owner, handle, req, payload, &mut out)?,
        0x09 => dispatch_decoded_resources(opcode, owner, handle, req, payload, &mut out)?,
        0x0A => dispatch_query(opcode, handle, req, payload, &mut out)?,
        _ => return Err(unknown_opcode(opcode)),
    }
    Ok(out)
}

#[cold]
#[inline(never)]
fn unknown_opcode(opcode: u32) -> Error {
    crate::error::c_fmt!(Unsupported, "unknown plugin host opcode {opcode:#x}")
}

#[inline(never)]
fn dispatch_global_and_programs(
    op: u32,
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    match op {
        op!(RegisterLayer) => layer::register_layer(owner, req, payload, out),
        op!(RegisterExpression) => expression::register_expression(owner, req, payload, out),
        op!(RegisterProjection) => projection::register_projection(owner, req, payload, out),
        op!(RegisterMember) => extension::register_member(owner, req, payload, out),
        op!(RegisterRouter) => extension::register_router(owner, req, payload, out),
        op!(ClockNowNs) => {
            out.set_inline(&pod::encode_i64(mln_style::time::clock_now_ns()));
            Ok(())
        }
        op!(ProgramCreate) => program::create_program(owner, req, out),
        op!(ProgramRelease) => {
            release_global_handle(owner, handle, GlobalHandleKind::Program);
            Ok(())
        }
        op!(ProgramBufferId) => program::buffer_id(owner, handle, req, out),
        op!(ProgramTextureSlot) => program::texture_slot(owner, handle, req, out),
        op!(GroundHeightsCreate) => {
            resources::ground_heights_create(owner, out);
            Ok(())
        }
        op!(GroundHeightsRelease) => {
            release_render_handle(owner, handle, RenderHandleKind::GroundHeights);
            Ok(())
        }
        op!(GroundHeightsApply) => resources::ground_heights_apply(owner, handle, req, payload),
        _ => Err(unknown_opcode(op)),
    }
}

#[inline(never)]
fn dispatch_extensions(
    op: u32,
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    match op {
        op!(EvaluatedLayerId) | op!(EvaluatedLayerPaint) | op!(EvaluatedLayerMember) => {
            let layer = context::borrow_evaluated_layer(handle)?;
            match op {
                op!(EvaluatedLayerId) => context::evaluated_layer_id(layer, out),
                op!(EvaluatedLayerPaint) => context::evaluated_layer_paint(layer, req, out),
                op!(EvaluatedLayerMember) => extension::evaluated_layer_member(layer, req, out),
                _ => Err(unknown_opcode(op)),
            }
        }
        op!(EvaluateCxEvalExpr) => extension::evaluate_cx_eval_expr(owner, handle, req, out),
        op!(ExprCompile) => extension::expr_compile(owner, handle, req, payload, out),
        op!(CompiledExprRelease) => {
            release_global_handle(owner, handle, GlobalHandleKind::CompiledExpr);
            Ok(())
        }
        op!(StyleViewLayers) | op!(StyleViewRootMember) | op!(StyleViewLayerMember) => {
            let style = extension::borrow_style_view(handle)?;
            match op {
                op!(StyleViewLayers) => extension::style_view_layers(style, out),
                op!(StyleViewRootMember) => extension::style_view_root_member(style, req, out),
                op!(StyleViewLayerMember) => extension::style_view_layer_member(style, req, out),
                _ => Err(unknown_opcode(op)),
            }
        }
        op!(RoutesTarget) | op!(RoutesRoute) => {
            let routes = extension::borrow_routes(handle)?;
            match op {
                op!(RoutesTarget) => extension::routes_target(routes, req),
                op!(RoutesRoute) => extension::routes_route(routes, req),
                _ => Err(unknown_opcode(op)),
            }
        }
        _ => Err(unknown_opcode(op)),
    }
}

#[inline(never)]
fn dispatch_view_and_frame(
    op: u32,
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    if (op!(ViewInfo)..=op!(ViewTileUnitTranslation)).contains(&op) {
        let v = context::borrow_view(handle)?;
        match op {
            op!(ViewInfo) => context::view_info(v, out),
            op!(ViewEyeWorld) => context::view_eye_world(v, out),
            op!(ViewWorldFromLatLng) => context::view_world_from_lat_lng(v, req, out),
            op!(ViewLatLngNearCenter) => context::view_lat_lng_near_center(v, req, out),
            op!(ViewGroundMetersPerWorldUnit) => context::view_ground_meters_per_world_unit(v, req, out),
            op!(ViewWorldCopies) => context::view_world_copies(v, out),
            op!(ViewProjectTilePoint) => context::view_project_tile_point(v, req, out),
            op!(ViewMapAlignedScaleAt) => context::view_map_aligned_scale_at(v, req, out),
            op!(ViewGlobeExtrudeScale) => context::view_globe_extrude_scale(v, req, out),
            op!(ViewTileUnitTranslation) => context::view_tile_unit_translation(v, req, out),
            _ => Err(unknown_opcode(op)),
        }
    } else if (op!(FrameInfo)..=op!(FrameCollisionShapes)).contains(&op) {
        let frame = context::borrow_frame(handle)?;
        match op {
            op!(FrameInfo) => context::frame_info(frame, out),
            op!(FrameTileProjection) => context::frame_tile_projection(frame, req, out),
            op!(FrameCameraRelativeProjection) => context::frame_camera_relative_projection(frame, req, out),
            op!(FrameGroundHeight) => context::frame_ground_height(frame, req, out),
            op!(FrameGroundDepthTexture) => context::frame_ground_depth_texture(owner, frame, out),
            op!(FrameCollisionShapes) => context::frame_collision_shapes(frame, out),
            _ => Err(unknown_opcode(op)),
        }
    } else {
        Err(unknown_opcode(op))
    }
}

#[inline(never)]
fn dispatch_tile(op: u32, owner: HandleOwner, handle: u64, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    if (op!(TileInfo)..=op!(TilePlacementStates)).contains(&op) {
        let tile = context::borrow_tile(handle)?;
        match op {
            op!(TileInfo) => context::tile_info(tile, out),
            op!(TileGeometryVertices) => context::tile_geometry_vertices(owner, tile, req, out),
            op!(TileGeometryIndexes) => context::tile_geometry_indexes(owner, tile, req, out),
            op!(TilePaintAttributes) => context::tile_paint_attributes(owner, tile, req, out),
            op!(TileRasterInfo) => context::tile_raster_info(tile, out),
            op!(TileResource) => context::tile_resource(owner, tile, req, out),
            op!(TilePlacementStates) => context::tile_placement_states(tile, out),
            _ => Err(unknown_opcode(op)),
        }
    } else if (op!(TileGeometryInfo)..=op!(TileGeometryBinderStatisticsMaxF32)).contains(&op) {
        let bucket = context::borrow_bucket(handle)?;
        match op {
            op!(TileGeometryInfo) => context::tile_geometry_info(bucket, out),
            op!(TileGeometryBinderInterpolationFactor) => {
                context::tile_geometry_binder_interpolation_factor(bucket, req, out)
            }
            op!(TileGeometryBinderStatisticsMaxF32) => {
                context::tile_geometry_binder_statistics_max_f32(bucket, req, out)
            }
            _ => Err(unknown_opcode(op)),
        }
    } else {
        Err(unknown_opcode(op))
    }
}

#[inline(never)]
fn dispatch_update_and_prepare(
    op: u32,
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    match op {
        op!(UpdateCxInfo) | op!(UpdateCxPickTiles) => {
            let cx = context::borrow_update_cx(handle)?;
            match op {
                op!(UpdateCxInfo) => context::update_cx_info(cx, out),
                op!(UpdateCxPickTiles) => context::update_cx_pick_tiles(cx, req),
                _ => Err(unknown_opcode(op)),
            }
        }
        op!(PaintResource) => context::paint_resource(owner, handle, req, out),
        op!(PrepareCxInfo)
        | op!(PrepareCxTileResources)
        | op!(PrepareCxTakeTileChanges)
        | op!(PrepareCxStyleImage)
        | op!(PrepareCxReadSharedTarget)
        | op!(PrepareCxSharedTargetInfo)
        | op!(PrepareCxRequestRepaint) => {
            let cx = context::borrow_prepare_cx(handle)?;
            match op {
                op!(PrepareCxInfo) => context::prepare_cx_info(cx, out),
                op!(PrepareCxTileResources) => context::prepare_cx_tile_resources(cx, req, out),
                op!(PrepareCxTakeTileChanges) => context::prepare_cx_take_tile_changes(cx, req, out),
                op!(PrepareCxStyleImage) => context::prepare_cx_style_image(cx, req, out),
                op!(PrepareCxReadSharedTarget) => context::prepare_cx_read_shared_target(owner, cx, req, out),
                op!(PrepareCxSharedTargetInfo) => context::prepare_cx_shared_target_info(cx, req, out),
                op!(PrepareCxRequestRepaint) => context::prepare_cx_request_repaint(cx, req),
                _ => Err(unknown_opcode(op)),
            }
        }
        _ => Err(unknown_opcode(op)),
    }
}

#[inline(never)]
fn dispatch_tile_build(op: u32, handle: u64, req: &[u8], payload: &[u8], out: &mut HostReply) -> Result<(), Error> {
    if (op!(TileBuildCxInfo)..=op!(TileBuildCxDependOnImage)).contains(&op) {
        let cx = context::borrow_build_cx(handle)?;
        match op {
            op!(TileBuildCxInfo) => context::tile_build_cx_info(cx, out),
            op!(TileBuildCxEvalLayout) => context::tile_build_cx_eval_layout(cx, req, out),
            op!(TileBuildCxEvalDrawResource) => context::tile_build_cx_eval_draw_resource(cx, req, out),
            op!(TileBuildCxEvalLayoutResource) => context::tile_build_cx_eval_layout_resource(cx, req, out),
            op!(TileBuildCxLoadFeature) => context::tile_build_cx_load_feature(cx, req, out),
            op!(TileBuildCxFeatureRing) => context::tile_build_cx_feature_ring(cx, req, out),
            op!(TileBuildCxPopulateBinders) => context::tile_build_cx_populate_binders(cx, req),
            op!(TileBuildCxIndexCurrentFeature) => context::tile_build_cx_index_current_feature(cx),
            op!(TileBuildCxDependOnImage) => context::tile_build_cx_depend_on_image(cx, req),
            _ => Err(unknown_opcode(op)),
        }
    } else if (op!(TileGeomBuilderAddVertices)..=op!(TileGeomBuilderAddCollisionItem)).contains(&op) {
        let bucket = context::borrow_bucket_builder(handle)?;
        match op {
            op!(TileGeomBuilderAddVertices) => context::tile_geom_builder_add_vertices(bucket, req, payload, out),
            op!(TileGeomBuilderAddIndexes) => context::tile_geom_builder_add_indexes(bucket, payload, out),
            op!(TileGeomBuilderAddDrawRange) => context::tile_geom_builder_add_draw_range(bucket, req),
            op!(TileGeomBuilderSetMetadata) => {
                context::tile_geom_builder_set_metadata(bucket, payload);
                Ok(())
            }
            op!(TileGeomBuilderSetMaxElevation) => context::tile_geom_builder_set_max_elevation(bucket, req),
            op!(TileGeomBuilderAddCollisionItem) => context::tile_geom_builder_add_collision_item(bucket, req, out),
            _ => Err(unknown_opcode(op)),
        }
    } else {
        Err(unknown_opcode(op))
    }
}

#[inline(never)]
fn dispatch_gpu_and_draws(
    op: u32,
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    match op {
        op!(ResourcesCreateVertices)
        | op!(ResourcesUpdateVertices)
        | op!(ResourcesCreateIndexes)
        | op!(ResourcesQuadIndexes)
        | op!(ResourcesCreateTexture)
        | op!(ResourcesWriteTexture)
        | op!(ResourcesCreateTarget)
        | op!(ResourcesTargetSetSize)
        | op!(ResourcesTargetHolds)
        | op!(ResourcesCreateMesh)
        | op!(ResourcesMeshSetTexture)
        | op!(ResourcesMeshSetSampler)
        | op!(ResourcesMeshSetPaint)
        | op!(ResourcesMeshBindVertices) => {
            let res = resources::borrow_resources(handle)?;
            match op {
                op!(ResourcesCreateVertices) => resources::create_vertices(owner, res, req, payload, out),
                op!(ResourcesUpdateVertices) => resources::update_vertices(owner, res, req, payload, out),
                op!(ResourcesCreateIndexes) => resources::create_indexes(owner, res, payload, out),
                op!(ResourcesQuadIndexes) => {
                    resources::quad_indexes(owner, res, out);
                    Ok(())
                }
                op!(ResourcesCreateTexture) => resources::create_texture(owner, res, req, out),
                op!(ResourcesWriteTexture) => resources::write_texture(owner, res, req, payload),
                op!(ResourcesCreateTarget) => resources::create_target(owner, res, req, out),
                op!(ResourcesTargetSetSize) => resources::target_set_size(owner, res, req),
                op!(ResourcesTargetHolds) => resources::target_holds(owner, res, req, out),
                op!(ResourcesCreateMesh) => resources::create_mesh(owner, res, req, out),
                op!(ResourcesMeshSetTexture) => resources::mesh_set_texture(owner, res, req),
                op!(ResourcesMeshSetSampler) => resources::mesh_set_sampler(owner, res, req),
                op!(ResourcesMeshSetPaint) => resources::mesh_set_paint(owner, res, req),
                op!(ResourcesMeshBindVertices) => resources::mesh_bind_vertices(owner, res, req),
                _ => Err(unknown_opcode(op)),
            }
        }
        op!(TargetTexture) => resources::target_texture(owner, handle, out),
        op!(TextureClone) => resources::texture_clone(owner, handle, out),
        op!(VertexBufferRelease)
        | op!(IndexBufferRelease)
        | op!(TextureRelease)
        | op!(TargetRelease)
        | op!(PaintAttributesRelease)
        | op!(MeshRelease) => {
            let kind = match op {
                op!(VertexBufferRelease) => RenderHandleKind::VertexBuffer,
                op!(IndexBufferRelease) => RenderHandleKind::IndexBuffer,
                op!(TextureRelease) => RenderHandleKind::Texture,
                op!(TargetRelease) => RenderHandleKind::Target,
                op!(PaintAttributesRelease) => RenderHandleKind::PaintAttributes,
                _ => RenderHandleKind::Mesh,
            };
            release_render_handle(owner, handle, kind);
            Ok(())
        }
        op!(DrawsPush) | op!(DrawsSetBlock) | op!(DrawsSetComposite) => {
            let draws = resources::borrow_draws(handle)?;
            match op {
                op!(DrawsPush) => resources::draws_push(owner, draws, req, payload),
                op!(DrawsSetBlock) => resources::draws_set_block(owner, draws, req, payload),
                op!(DrawsSetComposite) => resources::draws_set_composite(owner, draws, req),
                _ => Err(unknown_opcode(op)),
            }
        }
        op!(DrawsLend) => resources::draws_lend(owner, handle, req),
        op!(AfterGpuClone) => resources::after_gpu_clone(owner, handle, out),
        op!(AfterGpuRelease) => {
            release_global_handle(owner, handle, GlobalHandleKind::AfterGpu);
            Ok(())
        }
        op!(AfterGpuPush) => resources::after_gpu_push(owner, handle, req, payload, out),
        _ => Err(unknown_opcode(op)),
    }
}

#[inline(never)]
fn dispatch_decoded_resources(
    op: u32,
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    if (op!(ResourceBuilderSetLayout)..=op!(ResourceBuilderAddEncodedImage)).contains(&op) {
        let builder = context::borrow_resource_builder(handle)?;
        match op {
            op!(ResourceBuilderSetLayout) => {
                context::resource_builder_set_layout(builder, payload);
                Ok(())
            }
            op!(ResourceBuilderAddBuffer) => context::resource_builder_add_buffer(builder, payload, out),
            op!(ResourceBuilderAddEncodedImage) => {
                context::resource_builder_add_encoded_image(builder, req, payload, out)
            }
            _ => Err(unknown_opcode(op)),
        }
    } else {
        match op {
            op!(LoadedResourceBuffer) => context::loaded_resource_buffer(owner, handle, req, out),
            op!(LoadedResourceImage) => context::loaded_resource_image(owner, handle, req, out),
            op!(LoadedResourceDowngrade) => context::loaded_resource_downgrade(owner, handle, out),
            op!(LoadedResourceRelease) => {
                release_global_handle(owner, handle, GlobalHandleKind::LoadedResource);
                Ok(())
            }
            op!(WeakResourceIsAlive) => {
                context::weak_resource_is_alive(owner, handle, out);
                Ok(())
            }
            op!(WeakResourceRelease) => {
                release_global_handle(owner, handle, GlobalHandleKind::WeakResource);
                Ok(())
            }
            _ => Err(unknown_opcode(op)),
        }
    }
}

#[inline(never)]
fn dispatch_query(op: u32, handle: u64, req: &[u8], payload: &[u8], out: &mut HostReply) -> Result<(), Error> {
    if (op!(HitCxInfo)..=op!(HitCxShows)).contains(&op) {
        let cx = query::borrow_hit_cx(handle)?;
        match op {
            op!(HitCxInfo) => query::hit_cx_info(cx, out),
            op!(HitCxFeatureRing) => query::hit_cx_feature_ring(cx, req, out),
            op!(HitCxEvalProperty) => query::hit_cx_eval_property(cx, req, out),
            op!(HitCxGroundHeight) => query::hit_cx_ground_height(cx, req, out),
            op!(HitCxTranslatedQueryGeometry) => query::hit_cx_translated_query_geometry(cx, req, out),
            op!(HitCxPlaneGeometry) => query::hit_cx_plane_geometry(cx, req, out),
            op!(HitCxViewportPoint) => query::hit_cx_viewport_point(cx, req, out),
            op!(HitCxMapAlignedScaleAt) => query::hit_cx_map_aligned_scale_at(cx, req, out),
            op!(HitCxPitchScaledSize) => query::hit_cx_pitch_scaled_size(cx, req, out),
            op!(HitCxShows) => query::hit_cx_shows(cx, req, out),
            _ => Err(unknown_opcode(op)),
        }
    } else if (op!(FrameQueryCxInfo)..=op!(FrameQueryCxPushPointFeature)).contains(&op) {
        let cx = query::borrow_frame_query_cx(handle)?;
        match op {
            op!(FrameQueryCxInfo) => query::frame_query_cx_info(cx, out),
            op!(FrameQueryCxGroundHeight) => query::frame_query_cx_ground_height(cx, req, out),
            op!(FrameQueryCxGroundVisibility) => query::frame_query_cx_ground_visibility(cx, req, out),
            op!(FrameQueryCxPushFeatureJson) => query::frame_query_cx_push_feature_json(cx, payload),
            op!(FrameQueryCxPushPointFeature) => query::frame_query_cx_push_point_feature(cx, req),
            _ => Err(unknown_opcode(op)),
        }
    } else {
        Err(unknown_opcode(op))
    }
}
