//! `render_session.h`'s acquired frames and their views: the tables of the
//! handles that callers hold. tools/binding-gen generates the functions
//! (`exports::render_session` and `exports::texture`).

use mln_ffi_runtime::api::render_session::{AcquiredFrame, AcquiredFrameView};

use crate::handles::{CObject, HandleKind, HandleTable};

static FRAMES: HandleTable<AcquiredFrame> = HandleTable::new(HandleKind::AcquiredFrame);

impl CObject for AcquiredFrame {
    type Entry = AcquiredFrame;

    fn table() -> &'static HandleTable<AcquiredFrame> {
        &FRAMES
    }

    fn object(entry: &AcquiredFrame) -> Self {
        entry.clone()
    }

    fn adopt(frame: Self) -> AcquiredFrame {
        frame
    }
}

static VIEWS: HandleTable<AcquiredFrameView> = HandleTable::new(HandleKind::AcquiredFrameView);

impl CObject for AcquiredFrameView {
    type Entry = AcquiredFrameView;

    fn table() -> &'static HandleTable<AcquiredFrameView> {
        &VIEWS
    }

    fn object(entry: &AcquiredFrameView) -> Self {
        entry.clone()
    }

    fn adopt(view: Self) -> AcquiredFrameView {
        view
    }
}

/// The info of `frame`, which must answer `mln_acquired_frame_get_info()`.
#[cfg(test)]
#[cfg(any(windows, target_os = "android"))]
pub(crate) fn frame_info(
    frame: crate::generated::types::mln_acquired_frame,
) -> crate::generated::types::mln_acquired_frame_info {
    let mut info = crate::render_session::tests::sized::<crate::generated::types::mln_acquired_frame_info>();
    // SAFETY: a local output.
    let status =
        unsafe { crate::exports::texture::mln_acquired_frame_get_info(frame, &raw mut info, core::ptr::null_mut()) };
    assert_eq!(status, crate::generated::types::MLN_STATUS_OK);
    info
}

#[cfg(test)]
#[cfg(windows)]
mod windows_tests {
    use super::frame_info;
    use crate::exports::gpu_device::{mln_gpu_device_create, mln_gpu_device_get_capabilities, mln_gpu_device_release};
    use crate::exports::map::mln_map_set_style_json;
    use crate::exports::render_session::{
        mln_acquired_frame_release, mln_map_attach, mln_render_session_acquire_frame,
        mln_render_session_get_capabilities,
    };
    use crate::exports::texture::{mln_acquired_frame_get_dxgi_shared_texture, mln_acquired_frame_get_opaque_fd};
    use crate::generated::types::{
        MLN_FRAME_DEMAND_FLAG_FORCE, MLN_GPU_DEVICE_OPTION_BACKEND, MLN_GPU_EXPORT_KIND_DXGI_SHARED_HANDLE,
        MLN_GPU_EXPORT_KIND_FLAG_DXGI_SHARED_HANDLE, MLN_GPU_EXPORT_KIND_FLAG_OPAQUE_FD,
        MLN_GPU_SYNC_KIND_CPU_COMPLETE, MLN_RENDER_BACKEND_VULKAN, MLN_RENDER_RESULT_RENDERED,
        MLN_RENDER_TARGET_KIND_EXPORTED_RING, MLN_STATUS_OK, MLN_STATUS_UNSUPPORTED, mln_diagnostic,
        mln_dxgi_shared_texture_frame, mln_exported_ring_target, mln_gpu_device_capabilities, mln_gpu_device_options,
        mln_gpu_sync, mln_logical_size, mln_opaque_fd_frame, mln_render_session_capabilities, mln_render_target,
        mln_render_target_data,
    };
    use crate::map::tests::{create_map, options, release_map, view};
    use crate::render_session::tests::{attach_options, demand, release_session, sized, wait_for_result};
    use crate::runtime::tests::{Waiter, create, release};

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    // An exported ring on a Vulkan device that shares D3D11 textures hands
    // each frame's texture over through the DXGI getter alone.
    #[test]
    fn a_dxgi_ring_frame_has_its_shared_texture() {
        let mut device_options = sized::<mln_gpu_device_options>();
        device_options.fields = MLN_GPU_DEVICE_OPTION_BACKEND;
        device_options.backend = MLN_RENDER_BACKEND_VULKAN;
        let mut device = 0;
        // SAFETY: local arguments.
        if unsafe { mln_gpu_device_create(&raw const device_options, &raw mut device, NO_DIAGNOSTIC) } != MLN_STATUS_OK
        {
            eprintln!("skipped: no Vulkan device");
            return;
        }
        let mut capabilities = sized::<mln_gpu_device_capabilities>();
        // SAFETY: local arguments.
        unsafe { mln_gpu_device_get_capabilities(device, &raw mut capabilities, NO_DIAGNOSTIC) };
        if capabilities.export_kinds & MLN_GPU_EXPORT_KIND_FLAG_DXGI_SHARED_HANDLE == 0 {
            mln_gpu_device_release(device);
            eprintln!("skipped: the Vulkan device shares no D3D11 textures");
            return;
        }

        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let styled = Waiter::new();
        let style = r#"{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}"#;
        // SAFETY: local arguments.
        unsafe { mln_map_set_style_json(map, view(style), &raw const styled.descriptor, NO_DIAGNOSTIC) };
        assert_eq!(styled.status(), MLN_STATUS_OK);
        let ring = mln_exported_ring_target {
            logical_size: mln_logical_size { width: 32, height: 16 },
            texture_count: 3,
            export_kinds: MLN_GPU_EXPORT_KIND_FLAG_DXGI_SHARED_HANDLE | MLN_GPU_EXPORT_KIND_FLAG_OPAQUE_FD,
            dma_buf_formats: core::ptr::null(),
            dma_buf_format_count: 0,
            android_hardware_buffer_usage: 0,
        };
        let target = mln_render_target {
            kind: MLN_RENDER_TARGET_KIND_EXPORTED_RING,
            data: mln_render_target_data { exported_ring: ring },
            ..sized()
        };
        let (mut session, attached, attach) = (0, Waiter::new(), attach_options());
        // SAFETY: local arguments.
        let status = unsafe {
            mln_map_attach(
                map,
                &raw const target,
                device,
                &raw const attach,
                &raw mut session,
                &raw const attached.descriptor,
                NO_DIAGNOSTIC,
            )
        };
        mln_gpu_device_release(device);
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
        let mut session_capabilities = sized::<mln_render_session_capabilities>();
        // SAFETY: local arguments.
        unsafe { mln_render_session_get_capabilities(session, &raw mut session_capabilities, NO_DIAGNOSTIC) };
        assert_eq!(MLN_GPU_EXPORT_KIND_DXGI_SHARED_HANDLE, session_capabilities.export_kind);

        for token in 1..=4 {
            assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, token), MLN_STATUS_OK);
            assert_eq!(wait_for_result(session).disposition, MLN_RENDER_RESULT_RENDERED);
            let mut frame = 0;
            // SAFETY: local outputs.
            assert_eq!(
                unsafe { mln_render_session_acquire_frame(session, &raw mut frame, NO_DIAGNOSTIC) },
                MLN_STATUS_OK
            );
            let mut texture = sized::<mln_dxgi_shared_texture_frame>();
            // SAFETY: local outputs.
            let status = unsafe { mln_acquired_frame_get_dxgi_shared_texture(frame, &raw mut texture, NO_DIAGNOSTIC) };
            assert_eq!(status, MLN_STATUS_OK);
            // DXGI_FORMAT_B8G8R8A8_UNORM.
            assert_eq!(texture.format, 87);
            assert!(!texture.handle.is_null());
            let info = frame_info(frame);
            assert_eq!((info.width, info.height), (32, 16));
            assert!(info.slot < 3);
            let mut opaque = sized::<mln_opaque_fd_frame>();
            // SAFETY: local outputs.
            let status = unsafe { mln_acquired_frame_get_opaque_fd(frame, &raw mut opaque, NO_DIAGNOSTIC) };
            assert_eq!(status, MLN_STATUS_UNSUPPORTED);
            let done = mln_gpu_sync { kind: MLN_GPU_SYNC_KIND_CPU_COMPLETE, ..sized() };
            // SAFETY: the live frame, and a local sync.
            assert_eq!(unsafe { mln_acquired_frame_release(frame, &raw const done, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        }
        release_session(session);
        release_map(map);
        release(runtime);
    }
}
