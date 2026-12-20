use mln_gfx::gfx_types::AttributeDataType;
use mln_gfx::gpu::{
    BindGroupEntry, BindingsDesc, BindingsId, BufferSlice, ColorAttachment, Draw, DynamicState, GeometryDesc,
    GeometryId, GpuError, LoadOp, PassDesc, Scissor, ShaderKey, TextureDesc, TextureFormat, TextureRegion,
    TextureUsage, VertexAttribute, VertexBufferBinding, VertexBufferLayout, VertexStep,
};
use mln_gfx::shaders::bindings::{PROJECTION_ID, TextureSlot};
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use mln_gfx::{Rgba, Size};

use super::with_context;
use crate::draw::indexes::{DrawIndexes, Indexes};
use crate::draw::owned::Held;
use crate::shaders::programs;

// A texture that a resize replaced, and vertices and indexes of the
// context's stores that their owners let go of, stay while the bindings and
// geometry made of them do, and go after them, out of the stats too. A
// buffer dropped with the bindings made of it goes after them. A backend
// refuses, in debug builds, to destroy one before them, which fails the
// destroy.
#[test]
fn bindings_and_geometry_go_before_what_they_were_made_of() {
    with_context(|gpu, context| {
        let projection = size_of::<ProjectionUBO>();
        let mut ubo = None;
        context.device().write_uniforms(gpu, &mut ubo, &vec![0; projection], true);
        let ubo_id = ubo.as_ref().expect("a uniform buffer").id();
        let texture = context.add_texture_with(|texture| texture.set_size(Size::new(2, 2)));
        let (texture_id, sampler) = context.texture_binding(gpu, &texture, None).expect("the texture");
        let vertices = context.add_vertices(vec![[0i16; 2]; 4]);
        let vertices_id = context.upload_vertices(gpu, &vertices).expect("vertices").expect("a buffer");
        let indexes = context.add_indexes(Indexes::new(vec![0, 1, 2, 3]));
        context.upload_indexes(gpu, &indexes).expect("indexes");
        let indices_id = DrawIndexes::Shared(indexes.clone()).buffer(context).expect("a buffer");

        let shader = context.shader(gpu, &ShaderKey::new(&programs::CLIPPING_MASK)).expect("the shader");
        let entries = [
            BindGroupEntry::Buffer { id: PROJECTION_ID.into(), buffer: ubo_id, offset: 0, size: projection as u64 },
            BindGroupEntry::Texture { slot: TextureSlot::default(), texture: texture_id, sampler },
        ];
        let bindings =
            gpu.create_bindings(&BindingsDesc { label: "test", shader, entries: &entries }).expect("the bindings");
        let layout = position_layout();
        let geometry = gpu
            .create_geometry(&GeometryDesc {
                shader,
                vertex_buffers: &[VertexBufferBinding {
                    layout: &layout,
                    slice: BufferSlice { buffer: vertices_id, offset: 0 },
                }],
                index_buffer: indices_id,
            })
            .expect("the geometry");
        let gpu_texture = context.gpu_texture(&texture).cloned().expect("the texture's");
        let bindings = context.own(bindings, vec![Held::Texture(gpu_texture)]);
        let geometry = context.own(geometry, vec![vertices.held(), Held::Indexes(indexes.clone())]);
        drop((vertices, indexes));
        context.texture_mut(&texture).expect("the texture").set_size(Size::new(4, 4));
        context.texture_binding(gpu, &texture, None).expect("the resized texture");

        let stats = context.stats();
        context.destroy_released(gpu);
        assert_eq!(context.stats(), stats, "nothing went");
        for buffer in [vertices_id, indices_id] {
            assert!(gpu.write_buffer(buffer, 0, &[0; 4]).is_ok(), "{buffer:?} stays");
        }
        let texel = TextureRegion { x: 0, y: 0, size: Size::new(1, 1) };
        assert!(gpu.write_texture(texture_id, texel, &[0; 4]).is_ok(), "the replaced texture stays");

        drop((ubo, bindings, geometry));
        context.destroy_released(gpu);
        for buffer in [ubo_id, vertices_id, indices_id] {
            assert!(matches!(gpu.write_buffer(buffer, 0, &[0; 4]), Err(GpuError::UnknownId("buffer"))));
        }
        assert!(matches!(gpu.write_texture(texture_id, texel, &[0; 4]), Err(GpuError::UnknownId("texture"))));
        let gone = context.stats();
        assert_eq!(gone.num_buffers, stats.num_buffers - 3);
        assert_eq!(gone.num_active_textures, stats.num_active_textures - 1);
        assert_eq!(gone.mem_textures, stats.mem_textures - 2 * 2 * 4);
    });
}

// Each frame caches bindings by content (shader, textures, storage vertices)
// rather than per mesh, so meshes sharing identical binding inputs reuse one
// `BindingsId`. Buffer epoch growth invalidates the cache before the replaced
// buffer goes, and `sweep` evicts entries whose textures or storage vertex
// buffers were dropped or replaced.
#[test]
fn draw_buffers_deduplicate_bindings_by_content_and_evict_stale_deps() {
    use mln_gfx::shaders::bindings::{FIRST_UNIFORM_ID, FIRST_VERTICES_ID, PAINT_PARAMS_ID};
    use mln_gfx::shaders::layer_ubo::GlobalPaintParamsUBO;
    use mln_gfx::texture2d::SamplerState;
    use mln_gfx::types::TextureFilterType;
    use mln_gfx::{ColorMode, CullFaceMode, DrawMode};

    use crate::draw::objects::{DrawBuffers, DrawGeometry, Mesh, Textures};
    use crate::draw::resources::Resources;
    use crate::draw::vertex_attribute::VertexAttributeArray;

    let empty_geometry = || DrawGeometry {
        vertices: VertexAttributeArray::new(),
        vertex_count: 0,
        mode: DrawMode::Triangles(),
        indexes: DrawIndexes::new(vec![0, 1, 2]),
        ranges: Vec::new(),
        instances: None,
    };

    with_context(|gpu, context| {
        // Two meshes with identical shader/buffers/textures share one BindingsId.
        let shader = ShaderKey::new(&programs::CLIPPING_MASK);
        let mesh_a = Mesh::new(
            context,
            shader.clone(),
            ColorMode::disabled(),
            CullFaceMode::disabled(),
            empty_geometry(),
            Textures::default(),
        );
        let mesh_b = Mesh::new(
            context,
            shader,
            ColorMode::disabled(),
            CullFaceMode::disabled(),
            empty_geometry(),
            Textures::default(),
        );
        let (mut frame, mut other) = (DrawBuffers::default(), DrawBuffers::default());
        for buffers in [&mut frame, &mut other] {
            buffers.write_pod(gpu, PROJECTION_ID, &ProjectionUBO::default(), context.device());
        }

        let bound_a = frame.bind(gpu, context, &mesh_a).expect("mesh_a bindings");
        let bound_b = frame.bind(gpu, context, &mesh_b).expect("mesh_b bindings");
        assert_eq!(bound_a, bound_b, "identical shader/buffers/textures share a BindingsId");
        assert_eq!(frame.cached_bindings(), 1);
        assert_ne!(other.bind(gpu, context, &mesh_a).expect("other frame bindings"), bound_a);

        // A write that fits keeps the same buffer and cached bindings.
        frame.write_pod(gpu, PROJECTION_ID, &ProjectionUBO::default(), context.device());
        assert_eq!(frame.bind(gpu, context, &mesh_a).expect("reused bindings"), bound_a);

        // A larger value replaces the frame buffer and clears cached bindings before it goes.
        frame.write_pod(gpu, PROJECTION_ID, &[ProjectionUBO::default(); 2], context.device());
        assert_eq!(frame.cached_bindings(), 0);
        let after_frame_growth = frame.bind(gpu, context, &mesh_a).expect("new bindings after frame growth");
        assert_ne!(after_frame_growth, bound_a);
        context.destroy_released(gpu);
        assert!(!context.device().failed(), "replaced frame buffer went after its bindings");

        // Writing a new global uniform buffer bumps the global epoch and invalidates the cache.
        context.write_global_uniform_buffer(gpu, PAINT_PARAMS_ID, &GlobalPaintParamsUBO::default());
        let after_global_epoch = frame.bind(gpu, context, &mesh_a).expect("new bindings after global epoch");
        assert_ne!(after_global_epoch, after_frame_growth);
        assert_eq!(frame.cached_bindings(), 1);

        // Differing textures and samplers produce distinct BindingsIds; identical ones share.
        frame.write_uniform(gpu, FIRST_UNIFORM_ID, &[0u8; 64], context.device());
        let tex_a = context.add_texture_with(|t| t.set_size(Size::new(2, 2)));
        let tex_b = context.add_texture_with(|t| t.set_size(Size::new(2, 2)));
        let slot = TextureSlot::default();
        let mut textures_a = Textures::default();
        textures_a[slot] = Some(tex_a.clone());
        let mut textures_b = Textures::default();
        textures_b[slot] = Some(tex_b.clone());

        let textured_shader = ShaderKey::new(&programs::VIDEO_FRAME);
        let textured_a1 = Mesh::new(
            context,
            textured_shader.clone(),
            ColorMode::disabled(),
            CullFaceMode::disabled(),
            empty_geometry(),
            textures_a.clone(),
        );
        let textured_a2 = Mesh::new(
            context,
            textured_shader.clone(),
            ColorMode::disabled(),
            CullFaceMode::disabled(),
            empty_geometry(),
            textures_a,
        );
        let textured_b = Mesh::new(
            context,
            textured_shader,
            ColorMode::disabled(),
            CullFaceMode::disabled(),
            empty_geometry(),
            textures_b,
        );

        let b_a1 = frame.bind(gpu, context, &textured_a1).expect("textured_a1 bindings");
        let b_a2 = frame.bind(gpu, context, &textured_a2).expect("textured_a2 bindings");
        let b_b = frame.bind(gpu, context, &textured_b).expect("textured_b bindings");
        assert_eq!(b_a1, b_a2, "same texture shares a BindingsId");
        assert_ne!(b_a1, b_b, "different texture gets a distinct BindingsId");

        // Changing sampler state produces a distinct BindingsId.
        {
            let res = &mut Resources::new(gpu, context);
            textured_a2.set_sampler(
                res,
                slot,
                Some(SamplerState { filter: TextureFilterType::Linear, ..Default::default() }),
            );
        }
        let b_a2_linear = frame.bind(gpu, context, &textured_a2).expect("textured_a2 linear bindings");
        assert_ne!(b_a2_linear, b_a1, "different sampler gets a distinct BindingsId");

        // Resizing tex_a retires its old GpuTexture so sweep evicts the old entries.
        let cached_before_resize = frame.cached_bindings();
        context.texture_mut(&tex_a).expect("tex_a").set_size(Size::new(4, 4));
        frame.sweep();
        assert_eq!(frame.cached_bindings(), cached_before_resize - 2, "both entries using resized tex_a were evicted");
        context.destroy_released(gpu);
        assert!(!context.device().failed(), "resized texture went after its bindings");

        // Dropping tex_b and its mesh: the first destroy_released drops the mesh's
        // DrawObjects (releasing its Texture clone), then sweep evicts tex_b's
        // bindings and the next destroy_released frees the GPU texture.
        let tex_b_gpu_id = context.gpu_texture(&tex_b).expect("tex_b gpu").id();
        drop((textured_b, tex_b));
        context.destroy_released(gpu);
        frame.sweep();
        context.destroy_released(gpu);
        assert!(!context.device().failed());
        let texel = TextureRegion { x: 0, y: 0, size: Size::new(1, 1) };
        assert!(matches!(gpu.write_texture(tex_b_gpu_id, texel, &[0; 4]), Err(GpuError::UnknownId("texture"))));

        // Differing storage vertices produce distinct BindingsIds; identical ones share,
        // and dropping a storage vertex buffer + sweep releases both bindings and GPU buffer.
        let verts_1 = context.add_vertices(vec![[0u32; 2]; 4]);
        let verts_2 = context.add_vertices(vec![[1u32; 2]; 4]);
        let verts_1_id = context.upload_vertices(gpu, &verts_1).expect("upload verts_1").expect("buffer");
        {
            let res = &mut Resources::new(gpu, context);
            mesh_a.read_as_storage(res, FIRST_VERTICES_ID, Some(verts_1.clone()));
            mesh_b.read_as_storage(res, FIRST_VERTICES_ID, Some(verts_1.clone()));
        }
        mesh_a.upload(gpu, context);
        mesh_b.upload(gpu, context);
        let sv_a = frame.bind(gpu, context, &mesh_a).expect("mesh_a storage bindings");
        let sv_b = frame.bind(gpu, context, &mesh_b).expect("mesh_b storage bindings");
        assert_eq!(sv_a, sv_b, "identical storage vertices share a BindingsId");

        {
            let res = &mut Resources::new(gpu, context);
            mesh_b.read_as_storage(res, FIRST_VERTICES_ID, Some(verts_2.clone()));
        }
        mesh_b.upload(gpu, context);
        let sv_b2 = frame.bind(gpu, context, &mesh_b).expect("mesh_b different storage bindings");
        assert_ne!(sv_a, sv_b2, "different storage vertices get distinct BindingsIds");

        drop((mesh_a, verts_1));
        context.destroy_released(gpu);
        frame.sweep();
        context.destroy_released(gpu);
        assert!(!context.device().failed());
        assert!(
            matches!(gpu.write_buffer(verts_1_id, 0, &[0; 4]), Err(GpuError::UnknownId("buffer"))),
            "dropped storage vertex buffer was freed after sweep"
        );

        drop((mesh_b, textured_a1, textured_a2, tex_a, verts_2, frame, other));
        context.destroy_released(gpu);
        assert!(!context.device().failed());
    });
}

// The shaders and pipelines that the context released go with the next
// destroy, and the context makes new ones for their keys.
#[test]
fn released_shaders_and_pipelines_go() {
    with_context(|gpu, context| {
        let key = ShaderKey::new(&programs::CLIPPING_MASK);
        let shader = context.shader(gpu, &key).expect("the shader");
        let pipeline_key = clip_mask_pipeline(shader);
        let pipeline = context.pipeline(gpu, &pipeline_key).expect("the pipeline");
        context.release_shaders();
        context.destroy_released(gpu);

        let gone = gpu.create_pipeline(&pipeline_key.desc());
        assert!(matches!(gone, Err(GpuError::UnknownId("shader"))), "{gone:?}");
        let size = Size::new(1, 1);
        let usage = TextureUsage { render_target: true, ..TextureUsage::default() };
        let target = gpu
            .create_texture(&TextureDesc {
                label: "target",
                size,
                format: TextureFormat::Rgba8Unorm,
                usage,
                mipmapped: false,
            })
            .expect("a target");
        let color = Some(ColorAttachment { texture: target, load: LoadOp::Load });
        gpu.begin_pass(&PassDesc { label: "test", color, depth_stencil: None }).expect("the pass");
        let dynamic = DynamicState {
            depth_range: (0.0, 1.0),
            scissor: Scissor { x: 0, y: 0, width: 1, height: 1 },
            stencil_reference: 0,
            blend_constant: Rgba::new(0.0, 0.0, 0.0, 1.0),
            line_width: 1.0,
        };
        let draw = Draw {
            pipeline,
            bindings: BindingsId::default(),
            geometry: GeometryId::default(),
            first_index: 0,
            index_count: 3,
            base_vertex: 0,
            first_instance: 0,
            instance_count: 1,
            global_index: 0,
            dynamic,
        };
        assert!(matches!(gpu.draw(&draw), Err(GpuError::UnknownId("pipeline"))), "a draw of the pipeline");
        gpu.end_pass().expect("the pass's end");
        gpu.destroy(target.into()).expect("the target's destroy");
        let remade = context.shader(gpu, &key).expect("a new shader");
        assert_ne!(remade, shader);
        let remade = context.pipeline(gpu, &clip_mask_pipeline(remade)).expect("a new pipeline");
        assert_ne!(remade, pipeline);
    });
}

/// The key of a pipeline of the clipping mask program `shader`, drawing into
/// RGBA8 without depth or stencil.
fn clip_mask_pipeline(shader: mln_gfx::gpu::ShaderId) -> mln_gfx::gpu::PipelineKey {
    use mln_gfx::color_mode::ColorMode;
    use mln_gfx::cull_face_mode::CullFaceMode;
    use mln_gfx::depth_mode::DepthMode;
    use mln_gfx::gfx_types::DrawModeType;
    use mln_gfx::gpu::{DepthState, FixedState, PipelineKey, StencilState, TargetFormats};
    use mln_gfx::stencil_mode::StencilMode;

    let color = ColorMode::unblended();
    PipelineKey {
        shader,
        vertex_buffers: vec![position_layout()],
        state: FixedState {
            primitive: DrawModeType::Triangles,
            cull: CullFaceMode::disabled(),
            blend: color.blend_function,
            color_mask: color.mask,
            depth: DepthState::from(&DepthMode::disabled()),
            stencil: StencilState::from(&StencilMode::disabled()),
        },
        targets: TargetFormats { color: Some(TextureFormat::Rgba8Unorm), depth_stencil: None },
    }
}

/// The clipping mask program's vertex layout: a position of two shorts.
fn position_layout() -> VertexBufferLayout {
    VertexBufferLayout {
        stride: 4,
        step: VertexStep::Vertex,
        attributes: vec![VertexAttribute {
            location: const { programs::CLIPPING_MASK.location("pos") as u32 },
            format: AttributeDataType::Short2,
            offset: 0,
        }],
    }
}
