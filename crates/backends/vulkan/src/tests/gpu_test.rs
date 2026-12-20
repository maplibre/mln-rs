use std::cell::Cell;
use std::rc::Rc;

use ash::vk;
use mln_builtins::conformance::{assert_checks_pass, custom_layers, foreign_ids, imported_textures, wall_quads};
use mln_builtins::shaders::{every_program, projection_variants};
use mln_gfx::gpu::{
    ColorAttachment, Gpu as _, GpuError, LoadOp, PassDesc, TextureDesc, TextureFormat, TextureRegion, TextureUsage,
    Wait, read_texels,
};
use mln_gfx::{Rgba, Size};

use crate::{ImportedImage, VulkanGpu};

/// Each check passes on a backend of its own.
#[test]
fn the_backend_passes_the_conformance_checks() {
    let Some(device) = super::device() else {
        return;
    };
    assert_checks_pass(&[("wall_quads", wall_quads)], || Some(VulkanGpu::new(&device).expect("VulkanGpu")));
}

// The pipelines that a device's backends made are in the disk cache once the
// device drops, for the next process on the GPU to start from, unless the
// driver keeps caches per device (MoltenVK).
#[test]
fn a_dropped_device_leaves_its_pipelines_in_the_disk_cache() {
    let Some(device) = super::device() else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temporary directory");
    mln_gfx::disk_cache::set_directory(Some(dir.path().to_owned()));
    assert_checks_pass(&[("wall_quads", wall_quads)], || Some(VulkanGpu::new(&device).expect("VulkanGpu")));
    let properties = *device.shared.properties();
    let driver = crate::device::driver_id(device.shared.instance(), device.shared.physical_device(), &properties, None);
    drop(device);
    if driver == Some(vk::DriverId::MOLTENVK) {
        assert!(crate::pipeline_cache::stored(&properties).is_none());
        return;
    }
    let data = crate::pipeline_cache::stored(&properties).expect("the pipeline cache's entry");
    // VkPipelineCacheHeaderVersionOne: its length, its version, the vendor
    // ID and the device ID.
    let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().expect("four bytes"));
    assert_eq!(word(4), vk::PipelineCacheHeaderVersion::ONE.as_raw() as u32);
    assert_eq!((word(8), word(12)), (properties.vendor_id, properties.device_id));
}

#[test]
fn backends_on_one_device_share_their_pipeline_cache() {
    let Some(device) = super::device() else {
        return;
    };
    let first = VulkanGpu::new(&device).expect("VulkanGpu");
    let second = VulkanGpu::new(&device).expect("VulkanGpu");
    assert_ne!(first.pipeline_cache_handle(), vk::PipelineCache::null());
    assert_eq!(first.pipeline_cache_handle(), second.pipeline_cache_handle());
}

#[test]
fn a_backend_rejects_another_backends_ids() {
    let Some(device) = super::device() else {
        return;
    };
    let mut first = VulkanGpu::new(&device).expect("VulkanGpu");
    let mut second = VulkanGpu::new(&device).expect("VulkanGpu");
    foreign_ids(&mut first, &mut second).expect("the valid calls");
}

// What `destroy_later` destroys waits for the next flush, or goes with the
// `Gpu`.
#[test]
fn destroy_later_waits_for_the_next_submit() {
    let Some(device) = super::device() else {
        return;
    };
    let mut gpu = VulkanGpu::new(&device).expect("VulkanGpu");
    let destroyed = Rc::new(Cell::new(0));
    let count = |destroyed: &Rc<Cell<u32>>| {
        let destroyed = Rc::clone(destroyed);
        move |_: &ash::Device| destroyed.set(destroyed.get() + 1)
    };
    gpu.destroy_later(count(&destroyed));
    assert_eq!(destroyed.get(), 0, "before the flush");
    gpu.flush(Wait::UntilDone).expect("the flush");
    assert_eq!(destroyed.get(), 1, "after the flush");
    gpu.destroy_later(count(&destroyed));
    drop(gpu);
    assert_eq!(destroyed.get(), 2, "with the Gpu");
}

// Every program compiles for `Gpu`, which maps each binding to an id, with
// every property per vertex and every property as a uniform, in both
// projections.
#[test]
fn every_program_compiles_for_gpu() {
    let Some(device) = super::device() else {
        return;
    };
    let mut gpu = VulkanGpu::new(&device).expect("VulkanGpu");
    for program in every_program().filter(|program| program.sources.spirv.is_some()) {
        for &variant in projection_variants(program) {
            for uniforms in [&[][..], program.properties] {
                let key = program.variant_key(uniforms, variant);
                if let Err(error) = gpu.create_shader(&key) {
                    panic!("{key:?}: {error}");
                }
            }
        }
    }
}

#[test]
fn custom_layers_get_the_backends_encoder_and_pass() {
    let Some(device) = super::device() else {
        return;
    };
    custom_layers(
        &mut VulkanGpu::new(&device).expect("VulkanGpu"),
        |lent| assert!(lent.is::<crate::CustomLayerEncoder>()),
        |lent| {
            let lent = lent.downcast_mut::<crate::CustomLayerPass>().expect("a Vulkan pass");
            assert_eq!(lent.color_format, vk::Format::R8G8B8A8_UNORM);
            assert_eq!(lent.depth_stencil_format, vk::Format::UNDEFINED);
        },
    )
    .expect("the frames");
}

#[test]
fn imported_textures_draw_like_the_backends_own() {
    let Some(device) = super::device() else {
        return;
    };
    imported_textures(&mut VulkanGpu::new(&device).expect("VulkanGpu"), |gpu, texture| {
        let imported = gpu.as_imported(texture).expect("a texture of the backend's");
        gpu.import_image(&imported)
    })
    .expect("the frames");
}

// An image of another queue family is acquired by a pass that loads it, and
// by a readback, and released after each flush that draws into it; a
// semaphore that a flush signals reaches its value once the flush is done.
#[test]
fn imported_images_go_to_their_queue_family_and_signal() {
    let Some(device) = super::device() else {
        return;
    };
    let mut gpu = VulkanGpu::new(&device).expect("VulkanGpu");
    let size = Size { width: 4, height: 4 };
    let owned = gpu
        .create_texture(&TextureDesc {
            label: "native",
            size,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsage { render_target: true, copy_src: true, ..TextureUsage::default() },
            mipmapped: false,
        })
        .unwrap();
    let imported = gpu.as_imported(owned).unwrap();
    let external = ImportedImage { release_to: Some(vk::QUEUE_FAMILY_EXTERNAL), ..imported };
    let sampled = ImportedImage { usage: TextureUsage { sampled: true, ..imported.usage }, ..external };
    assert!(matches!(gpu.import_image(&sampled), Err(GpuError::Invalid(_))), "no draw acquires it");
    let external = gpu.import_image(&external).unwrap();
    let passes = |gpu: &mut VulkanGpu, loads: &[LoadOp<Rgba>]| {
        for &load in loads {
            let color = Some(ColorAttachment { texture: external, load });
            gpu.begin_pass(&PassDesc { label: "external", color, depth_stencil: None })?;
            gpu.end_pass()?;
        }
        gpu.flush(Wait::No)
    };
    let red = Rgba::new(1.0, 0.0, 0.0, 1.0);
    passes(&mut gpu, &[LoadOp::Clear(red)]).unwrap();
    passes(&mut gpu, &[LoadOp::Load, LoadOp::Load]).unwrap();
    assert_eq!(read_texels(&mut gpu, external, TextureRegion::whole(size)).unwrap()[..4], [255, 0, 0, 255]);

    let vk_device = device.ash_device();
    let mut type_info = vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
    // SAFETY: the create info is valid for the device.
    let timeline =
        unsafe { vk_device.create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut type_info), None) }
            .expect("a timeline semaphore");
    gpu.signal_after_next_submit(timeline, Some(7));
    gpu.flush(Wait::No).expect("the flush");
    let (semaphores, values) = ([timeline], [7]);
    let wait = vk::SemaphoreWaitInfo::default().semaphores(&semaphores).values(&values);
    // SAFETY: the semaphore is alive and a submit signals the value.
    unsafe { vk_device.wait_semaphores(&wait, u64::MAX) }.expect("the signal");
    gpu.wait_before_using(external, timeline, Some(7), vk::PipelineStageFlags::ALL_COMMANDS).unwrap();
    passes(&mut gpu, &[LoadOp::Load]).expect("a flush that waits for the signal");
    gpu.flush(Wait::UntilDone).expect("the flushes");
    // SAFETY: no submit uses the semaphore any more.
    unsafe { vk_device.destroy_semaphore(timeline, None) };
}

#[test]
fn dynamic_images_copy_the_producers_rows_in_order() {
    use std::sync::Arc;
    let Some(device) = super::device() else { return };
    let mut gpu = VulkanGpu::new(&device).unwrap();
    let size = Size::new(2, 2);
    let bytes = [1, 2, 3, 4, 11, 22, 33, 44, 55, 66, 77, 88, 91, 92, 93, 255];
    let desc = TextureDesc {
        label: "image",
        size,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage { sampled: true, copy_src: true, ..Default::default() },
        mipmapped: false,
    };
    let src = gpu.create_texture(&desc).unwrap();
    gpu.write_texture(src, TextureRegion::whole(size), &bytes).unwrap();
    gpu.flush(Wait::UntilDone).unwrap();
    let original = gpu.as_imported(src).unwrap();
    let cmd = gpu.begin_recording().unwrap();
    crate::allocation::transition_image(
        device.ash_device(),
        cmd,
        original.image,
        vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        },
        (original.layout, vk::ImageLayout::TRANSFER_SRC_OPTIMAL),
        (vk::AccessFlags::TRANSFER_WRITE, vk::AccessFlags::TRANSFER_READ),
        (vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::TRANSFER),
    );
    gpu.submit_recording(cmd).unwrap();
    gpu.flush(Wait::UntilDone).unwrap();
    // SAFETY: the producer texture belongs to this GPU and stays in transfer
    // source layout until the test's synchronous readback finishes.
    let image = unsafe { crate::VulkanImage::new(&device, original.image, size, Arc::new(())) };
    let source = mln_gfx::gpu::GpuImage::new(image);
    let dest = gpu.create_texture(&desc).unwrap();
    let copy = mln_gfx::gpu::TextureCopy { source: TextureRegion::whole(size), x: 0, y: 0 };
    gpu.write_texture_from_gpu(dest, &source, &[copy]).unwrap();
    drop(source);
    assert_eq!(read_texels(&mut gpu, dest, TextureRegion::whole(size)).unwrap(), bytes);
}

#[test]
fn allocated_vulkan_image_with_layout_and_timeline_sync_copies_and_signals_release() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct ReleaseFlag(Arc<AtomicBool>);
    impl Drop for ReleaseFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    let Some(device) = super::device() else { return };
    let mut gpu = VulkanGpu::new(&device).unwrap();
    let size = Size::new(2, 2);
    let bytes = [10u8, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255];

    let allocated = crate::AllocatedImage::allocate(&device, size, None).unwrap();
    assert_eq!(crate::AllocatedImage::INITIAL_LAYOUT, vk::ImageLayout::UNDEFINED);
    // Seed the allocated image via a transfer copy from a staging texture, leaving it in GENERAL layout.
    let desc = TextureDesc {
        label: "seed",
        size,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage { sampled: true, copy_src: true, ..Default::default() },
        mipmapped: false,
    };
    let seed = gpu.create_texture(&desc).unwrap();
    gpu.write_texture(seed, TextureRegion::whole(size), &bytes).unwrap();
    gpu.flush(Wait::UntilDone).unwrap();
    let seed_imported = gpu.as_imported(seed).unwrap();
    let cmd = gpu.begin_recording().unwrap();
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    crate::allocation::transition_image(
        device.ash_device(),
        cmd,
        seed_imported.image,
        range,
        (seed_imported.layout, vk::ImageLayout::TRANSFER_SRC_OPTIMAL),
        (vk::AccessFlags::TRANSFER_WRITE, vk::AccessFlags::TRANSFER_READ),
        (vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::TRANSFER),
    );
    crate::allocation::transition_image(
        device.ash_device(),
        cmd,
        allocated.image(),
        range,
        (vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL),
        (vk::AccessFlags::empty(), vk::AccessFlags::TRANSFER_WRITE),
        (vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::TRANSFER),
    );
    let copy_region = vk::ImageCopy {
        src_subresource: vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        src_offset: vk::Offset3D::default(),
        dst_subresource: vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        dst_offset: vk::Offset3D::default(),
        extent: vk::Extent3D { width: size.width, height: size.height, depth: 1 },
    };
    // SAFETY: both images are live and in TRANSFER_SRC/DST_OPTIMAL.
    unsafe {
        device.ash_device().cmd_copy_image(
            cmd,
            seed_imported.image,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            allocated.image(),
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &[copy_region],
        );
    }
    crate::allocation::transition_image(
        device.ash_device(),
        cmd,
        allocated.image(),
        range,
        (vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::GENERAL),
        (vk::AccessFlags::TRANSFER_WRITE, vk::AccessFlags::MEMORY_READ),
        (vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::ALL_COMMANDS),
    );
    gpu.submit_recording(cmd).unwrap();
    gpu.flush(Wait::UntilDone).unwrap();

    let timeline = if device.features().timeline_semaphores {
        let mut type_info =
            vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE).initial_value(1);
        let create = vk::SemaphoreCreateInfo::default().push_next(&mut type_info);
        // SAFETY: valid timeline semaphore create info.
        Some(unsafe { device.ash_device().create_semaphore(&create, None) }.unwrap())
    } else {
        None
    };

    let released = Arc::new(AtomicBool::new(false));
    let ready = timeline.map(|semaphore| crate::VulkanReady::TimelineSemaphore { semaphore, value: 1 });
    let source =
        allocated.as_frame(vk::ImageLayout::GENERAL, ready).with_owner(Arc::new(ReleaseFlag(Arc::clone(&released))));
    let dest = gpu.create_texture(&desc).unwrap();
    let copy = mln_gfx::gpu::TextureCopy { source: TextureRegion::whole(size), x: 0, y: 0 };
    gpu.write_texture_from_gpu(dest, &source, &[copy]).unwrap();
    drop(source);
    assert_eq!(read_texels(&mut gpu, dest, TextureRegion::whole(size)).unwrap(), bytes);
    gpu.flush(Wait::UntilDone).unwrap();
    assert!(released.load(Ordering::Acquire));
    if let Some(sem) = timeline {
        // SAFETY: no submit uses `sem` any more.
        unsafe { device.ash_device().destroy_semaphore(sem, None) };
    }
}

#[test]
fn small_buffers_suballocate_into_pages_and_retire_after_gpu_completion() {
    use mln_gfx::gpu::{BufferDesc, BufferUsage, ResourceId};

    let Some(device) = super::device() else { return };
    let mut gpu = VulkanGpu::new(&device).expect("VulkanGpu");
    let align = u64::from(gpu.caps().buffer_offset_alignment);

    // Small uniform and storage buffers share a host-visible page with aligned offsets.
    let u0 = gpu.create_buffer(&BufferDesc { label: "u0", usage: BufferUsage::Uniform, size: 64 }).unwrap();
    let s0 = gpu.create_buffer(&BufferDesc { label: "s0", usage: BufferUsage::Storage, size: 64 }).unwrap();
    let (u0_buf, u0_off) = gpu.raw_buffer_range(u0).unwrap();
    let (s0_buf, s0_off) = gpu.raw_buffer_range(s0).unwrap();
    assert_eq!(u0_buf, s0_buf, "small uniform and storage buffers share one page");
    assert_eq!(u0_off % align, 0);
    assert_eq!(s0_off % align, 0);
    assert_ne!(u0_off, s0_off);

    // Small vertex and index buffers share a device-local geometry page.
    let v0 = gpu.create_buffer(&BufferDesc { label: "v0", usage: BufferUsage::Vertex, size: 64 }).unwrap();
    let i0 = gpu.create_buffer(&BufferDesc { label: "i0", usage: BufferUsage::Index, size: 24 }).unwrap();
    let (v0_buf, v0_off) = gpu.raw_buffer_range(v0).unwrap();
    let (i0_buf, i0_off) = gpu.raw_buffer_range(i0).unwrap();
    assert_eq!(v0_buf, i0_buf, "small vertex and index buffers share one geometry page");
    assert_ne!(v0_buf, u0_buf, "geometry pages are distinct from shared uniform/storage pages");
    if gpu.caps().binds_vertex_buffers {
        assert_eq!(v0_off % align, 0);
    }
    assert_eq!(i0_off % 4, 0);
    assert_ne!(v0_off, i0_off);
    assert_eq!(gpu.page_counts(), (1, 1));

    // Large buffers bypass suballocation and get dedicated VkBuffers at offset 0.
    let big_u =
        gpu.create_buffer(&BufferDesc { label: "big_u", usage: BufferUsage::Uniform, size: 128 << 10 }).unwrap();
    let big_v = gpu.create_buffer(&BufferDesc { label: "big_v", usage: BufferUsage::Vertex, size: 512 << 10 }).unwrap();
    let (big_u_buf, big_u_off) = gpu.raw_buffer_range(big_u).unwrap();
    let (big_v_buf, big_v_off) = gpu.raw_buffer_range(big_v).unwrap();
    assert_ne!(big_u_buf, u0_buf);
    assert_eq!(big_u_off, 0);
    assert_ne!(big_v_buf, v0_buf);
    assert_eq!(big_v_off, 0);
    assert_eq!(gpu.page_counts(), (1, 1));

    // Fill the remainder of the first shared page (256 KiB total, 2 windows -> 32 KiB uniform = 64 KiB slot)
    // and verify retired slots stay reserved until GPU completion and are then reused as holes.
    let mut fill_shared = Vec::new();
    loop {
        let id =
            gpu.create_buffer(&BufferDesc { label: "fill_u", usage: BufferUsage::Uniform, size: 32 << 10 }).unwrap();
        let (buf, _) = gpu.raw_buffer_range(id).unwrap();
        if buf != u0_buf {
            // Spilled into a second page; destroy the spill buffer after checking page 0 is full.
            gpu.destroy(ResourceId::Buffer(id)).unwrap();
            break;
        }
        fill_shared.push(id);
    }
    // Wait for the spill buffer's slot and drop the now-empty second page.
    gpu.flush(Wait::UntilDone).unwrap();
    gpu.flush(Wait::UntilDone).unwrap();
    assert_eq!(gpu.page_counts().0, 1, "only the full first shared page remains");

    let hole_id = fill_shared.pop().expect("at least one 32 KiB slot in page 0");
    let hole_range = gpu.raw_buffer_range(hole_id).unwrap();
    gpu.destroy(ResourceId::Buffer(hole_id)).unwrap();

    // Before the GPU finishes `next_serial`, the retired slot must NOT be handed back out.
    let spill = gpu.create_buffer(&BufferDesc { label: "spill", usage: BufferUsage::Uniform, size: 32 << 10 }).unwrap();
    assert_ne!(
        gpu.raw_buffer_range(spill).unwrap().0,
        u0_buf,
        "retired slot stays reserved until its submission completes"
    );
    assert_eq!(gpu.page_counts().0, 2);
    gpu.destroy(ResourceId::Buffer(spill)).unwrap();

    // Flush twice so the retired hole is reclaimed and the temporary second page is dropped.
    gpu.flush(Wait::UntilDone).unwrap();
    gpu.flush(Wait::UntilDone).unwrap();
    assert_eq!(gpu.page_counts().0, 1);

    // Now allocating the same size reuses the reclaimed hole in page 0 with no new page created.
    let reused =
        gpu.create_buffer(&BufferDesc { label: "reused", usage: BufferUsage::Uniform, size: 32 << 10 }).unwrap();
    assert_eq!(gpu.raw_buffer_range(reused), Some(hole_range), "reclaimed shared hole is reused");
    assert_eq!(gpu.page_counts().0, 1);

    // Same lifecycle check on a geometry page: destroying all buffers and running two completed
    // flushes drops empty pages from both pools.
    for id in [u0, s0, v0, i0, big_u, big_v, reused].into_iter().chain(fill_shared) {
        gpu.destroy(ResourceId::Buffer(id)).unwrap();
    }
    gpu.flush(Wait::UntilDone).unwrap();
    assert_eq!(gpu.page_counts(), (1, 1), "empty pages stay warm across one idle pass");
    gpu.flush(Wait::UntilDone).unwrap();
    assert_eq!(gpu.page_counts(), (0, 0), "idle empty pages are freed on the second pass");
}

#[test]
fn suballocated_geometry_and_uniform_offsets_render_accurately() {
    use mln_builtins::layers::background::programs::BACKGROUND;
    use mln_builtins::layers::background::ubo::BackgroundPropsUBO;
    use mln_gfx::color_mode::ColorMode;
    use mln_gfx::cull_face_mode::CullFaceMode;
    use mln_gfx::gfx_types::{AttributeDataType, DrawModeType};
    use mln_gfx::gpu::{
        BindGroupEntry, BindingsDesc, BufferDesc, BufferSlice, BufferUsage, DepthState, Draw, DynamicState, FixedState,
        GeometryDesc, PipelineDesc, Scissor, StencilState, TargetFormats, VertexAttribute, VertexBufferBinding,
        VertexBufferLayout, VertexStep,
    };
    use mln_gfx::projection_variant::ProjectionVariant;
    use mln_gfx::shaders::bindings::{BufferBinding, PAINT_PARAMS_ID, PROJECTION_ID};
    use mln_gfx::shaders::layer_ubo::{GlobalPaintParamsUBO, ProjectionUBO};
    use mln_gfx::stencil_mode::StencilMode;
    use mln_gfx::types::CompareFunction;

    let Some(device) = super::device() else { return };
    let mut gpu = VulkanGpu::with_frames(&device, 2).expect("VulkanGpu");
    let size = Size::new(8, 4);
    let target = gpu
        .create_texture(&TextureDesc {
            label: "target",
            size,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsage { render_target: true, copy_src: true, ..Default::default() },
            mipmapped: false,
        })
        .unwrap();

    let program = &BACKGROUND;
    let shader = gpu.create_shader(&program.variant_key([], ProjectionVariant::Mercator)).unwrap();
    let layout = VertexBufferLayout {
        stride: 4,
        step: VertexStep::Vertex,
        attributes: vec![VertexAttribute {
            location: program.location("pos") as u32,
            format: AttributeDataType::Short2,
            offset: 0,
        }],
    };
    let color_mode = ColorMode::unblended();
    let pipeline = gpu
        .create_pipeline(&PipelineDesc {
            shader,
            vertex_buffers: std::slice::from_ref(&layout),
            state: FixedState {
                primitive: DrawModeType::Triangles,
                cull: CullFaceMode::disabled(),
                blend: color_mode.blend_function,
                color_mask: color_mode.mask,
                depth: DepthState { compare: CompareFunction::Always, write: false },
                stencil: StencilState::from(&StencilMode::disabled()),
            },
            targets: TargetFormats { color: Some(TextureFormat::Rgba8Unorm), depth_stencil: None },
        })
        .unwrap();

    let extent: i16 = 8192;
    let make_half_matrix = |right: bool| -> [f32; 16] {
        let e = f32::from(extent);
        let x = if right { 0.0 } else { -1.0 };
        [1.0 / e, 0.0, 0.0, 0.0, 0.0, -2.0 / e, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, 1.0, 0.0, 1.0]
    };

    let write_buf = |gpu: &mut VulkanGpu, usage: BufferUsage, data: &[u8]| {
        let id = gpu.create_buffer(&BufferDesc { label: "sub", usage, size: data.len() as u64 }).unwrap();
        gpu.write_buffer(id, 0, data).unwrap();
        id
    };

    // First mesh: inline-sized vertex buffer + index buffer.
    let verts_left: [[i16; 2]; 4] = [[0, 0], [extent, 0], [0, extent], [extent, extent]];
    let idx_left: [u16; 6] = [0, 1, 2, 1, 2, 3];
    let vb_left = write_buf(&mut gpu, BufferUsage::Vertex, bytemuck::cast_slice(&verts_left));
    let ib_left = write_buf(&mut gpu, BufferUsage::Index, bytemuck::cast_slice(&idx_left));

    // Second mesh: >64 KiB suballocated vertex buffer (staged copy path) + second index buffer
    // sharing the same geometry page at a non-zero offset (tests `first_index` + skipped index bind).
    let mut big_verts = vec![[0i16; 2]; 20_000];
    big_verts[0] = [0, 0];
    big_verts[1] = [extent, 0];
    big_verts[2] = [0, extent];
    big_verts[3] = [extent, extent];
    let idx_right: [u16; 6] = [0, 1, 2, 1, 2, 3];
    let vb_right = write_buf(&mut gpu, BufferUsage::Vertex, bytemuck::cast_slice(&big_verts));
    let ib_right = write_buf(&mut gpu, BufferUsage::Index, bytemuck::cast_slice(&idx_right));
    assert_eq!(gpu.raw_buffer(ib_left), gpu.raw_buffer(ib_right), "both index buffers must share one geometry page");
    assert_ne!(gpu.raw_buffer_range(ib_left), gpu.raw_buffer_range(ib_right));

    let make_geom = |gpu: &mut VulkanGpu, vb, ib| {
        gpu.create_geometry(&GeometryDesc {
            shader,
            vertex_buffers: &[VertexBufferBinding { layout: &layout, slice: BufferSlice { buffer: vb, offset: 0 } }],
            index_buffer: ib,
        })
        .unwrap()
    };
    let geom_left = make_geom(&mut gpu, vb_left, ib_left);
    let geom_right = make_geom(&mut gpu, vb_right, ib_right);

    let paint = write_buf(&mut gpu, BufferUsage::Uniform, bytemuck::bytes_of(&GlobalPaintParamsUBO::default()));
    let make_props = |c: [f32; 4]| BackgroundPropsUBO { color: c, opacity: 1.0, pad1: 0.0, pad2: 0.0, pad3: 0.0 };
    let props_left = write_buf(&mut gpu, BufferUsage::Uniform, bytemuck::bytes_of(&make_props([1.0, 0.0, 0.0, 1.0])));
    let props_right = write_buf(&mut gpu, BufferUsage::Uniform, bytemuck::bytes_of(&make_props([0.0, 0.0, 1.0, 1.0])));
    let proj_left = write_buf(
        &mut gpu,
        BufferUsage::Storage,
        bytemuck::bytes_of(&ProjectionUBO {
            matrix: make_half_matrix(false),
            fallback_matrix: make_half_matrix(false),
            ..ProjectionUBO::default()
        }),
    );
    let proj_right = write_buf(
        &mut gpu,
        BufferUsage::Storage,
        bytemuck::bytes_of(&ProjectionUBO {
            matrix: make_half_matrix(true),
            fallback_matrix: make_half_matrix(true),
            ..ProjectionUBO::default()
        }),
    );
    assert_eq!(gpu.raw_buffer(props_left), gpu.raw_buffer(props_right));
    assert_eq!(gpu.raw_buffer(props_left), gpu.raw_buffer(proj_right));

    let entry =
        |id: BufferBinding, buffer, len: usize| BindGroupEntry::Buffer { id, buffer, offset: 0, size: len as u64 };
    let make_bindings = |gpu: &mut VulkanGpu, props, proj| {
        let entries = [
            entry(const { BACKGROUND.buffer_id("props") }, props, size_of::<BackgroundPropsUBO>()),
            entry(PAINT_PARAMS_ID.into(), paint, size_of::<GlobalPaintParamsUBO>()),
            entry(PROJECTION_ID.into(), proj, size_of::<ProjectionUBO>()),
        ];
        gpu.create_bindings(&BindingsDesc { label: "b", shader, entries: &entries }).unwrap()
    };
    let bind_left = make_bindings(&mut gpu, props_left, proj_left);
    let bind_right = make_bindings(&mut gpu, props_right, proj_right);

    let draw_frame = |gpu: &mut VulkanGpu| {
        gpu.begin_pass(&PassDesc {
            label: "suballoc",
            color: Some(ColorAttachment { texture: target, load: LoadOp::Clear(Rgba::new(0.0, 0.0, 0.0, 1.0)) }),
            depth_stencil: None,
        })
        .unwrap();
        for (bindings, geometry) in [(bind_left, geom_left), (bind_right, geom_right)] {
            gpu.draw(&Draw {
                pipeline,
                bindings,
                geometry,
                index_count: 6,
                first_index: 0,
                base_vertex: 0,
                instance_count: 1,
                first_instance: 0,
                global_index: 0,
                dynamic: DynamicState {
                    depth_range: (0.0, 1.0),
                    scissor: Scissor { x: 0, y: 0, width: size.width, height: size.height },
                    stencil_reference: 0,
                    blend_constant: Rgba::new(0.0, 0.0, 0.0, 1.0),
                    line_width: 1.0,
                },
            })
            .unwrap();
        }
        gpu.end_pass().unwrap();
        read_texels(gpu, target, TextureRegion::whole(size)).unwrap()
    };

    let pixels = draw_frame(&mut gpu);
    let at = |buf: &[u8], x: u32, y: u32| -> [u8; 4] {
        let i = ((y * size.width + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    };
    assert_eq!(at(&pixels, 1, 1), [255, 0, 0, 255], "left half red");
    assert_eq!(at(&pixels, 6, 1), [0, 0, 255, 255], "right half blue");

    // Update a suballocated uniform across a second window/flush to verify window-ring offset math.
    gpu.write_buffer(props_right, 0, bytemuck::bytes_of(&make_props([0.0, 1.0, 0.0, 1.0]))).unwrap();
    let pixels2 = draw_frame(&mut gpu);
    assert_eq!(at(&pixels2, 1, 1), [255, 0, 0, 255], "left half still red");
    assert_eq!(at(&pixels2, 6, 1), [0, 255, 0, 255], "right half updated to green");
}

#[test]
fn batched_texture_uploads_handle_disjoint_overlapping_mipmaps_and_destroy() {
    use mln_gfx::gpu::ResourceId;

    let Some(device) = super::device() else { return };
    let mut gpu = VulkanGpu::new(&device).expect("VulkanGpu");
    let atlas_size = Size::new(4, 4);
    let atlas = gpu
        .create_texture(&TextureDesc {
            label: "atlas",
            size: atlas_size,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsage { sampled: true, copy_src: true, ..Default::default() },
            mipmapped: true,
        })
        .unwrap();

    let solid = |rgba: [u8; 4], count: usize| rgba.repeat(count);
    // 4 disjoint 2x2 quadrants uploaded in one batch (batched layout transitions).
    gpu.write_texture(atlas, TextureRegion { x: 0, y: 0, size: Size::new(2, 2) }, &solid([255, 0, 0, 255], 4)).unwrap();
    gpu.write_texture(atlas, TextureRegion { x: 2, y: 0, size: Size::new(2, 2) }, &solid([0, 255, 0, 255], 4)).unwrap();
    gpu.write_texture(atlas, TextureRegion { x: 0, y: 2, size: Size::new(2, 2) }, &solid([0, 0, 255, 255], 4)).unwrap();
    gpu.write_texture(atlas, TextureRegion { x: 2, y: 2, size: Size::new(2, 2) }, &solid([255, 255, 0, 255], 4))
        .unwrap();
    // Overlapping center 2x2 overwrite in the SAME batch (must insert a TRANSFER->TRANSFER barrier).
    gpu.write_texture(atlas, TextureRegion { x: 1, y: 1, size: Size::new(2, 2) }, &solid([12, 34, 56, 255], 4))
        .unwrap();
    // Generate mipmaps in the same batch before flush/readback.
    gpu.generate_mipmaps(atlas).unwrap();

    // Also upload to a second texture and destroy it BEFORE flush (must remain valid until submit completes).
    let transient = gpu
        .create_texture(&TextureDesc {
            label: "transient",
            size: Size::new(2, 2),
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsage { sampled: true, ..Default::default() },
            mipmapped: false,
        })
        .unwrap();
    gpu.write_texture(transient, TextureRegion::whole(Size::new(2, 2)), &solid([9, 9, 9, 255], 4)).unwrap();
    gpu.destroy(ResourceId::Texture(transient)).unwrap();

    let pixels = read_texels(&mut gpu, atlas, TextureRegion::whole(atlas_size)).unwrap();
    let at = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * atlas_size.width + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    assert_eq!(at(0, 0), [255, 0, 0, 255], "top-left quadrant");
    assert_eq!(at(3, 0), [0, 255, 0, 255], "top-right quadrant");
    assert_eq!(at(0, 3), [0, 0, 255, 255], "bottom-left quadrant");
    assert_eq!(at(3, 3), [255, 255, 0, 255], "bottom-right quadrant");
    assert_eq!(at(1, 1), [12, 34, 56, 255], "overlapped center top-left");
    assert_eq!(at(2, 2), [12, 34, 56, 255], "overlapped center bottom-right");
}
