use crate::log_target;

/// Releases a handle from a garbage collector. Graphics objects may already
/// be gone, so a finalized map keeps its graphics alive until process exit.
pub fn finalize(handle: u64) {
    let mut disposed = Ok(());
    crate::host::export::catch_and_log(|| disposed = crate::host::base::dispose(handle, true));
    if let Err(error) = disposed {
        tracing::error!(
            target: log_target::GENERAL,
            handle,
            status = error.status(),
            error = error.message(),
            "owner finalization failed"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::acquired_frame::acquire;
    use crate::host::gpu_device::mln_gpu_device_create;
    use crate::host::map::tests::{create_map, options, release_map};
    use crate::host::render_session::tests::{attach_options, demand, rendered_map, sized, snapshot, wait_for_result};
    use crate::host::runtime::tests::{create, release};
    use crate::host::types::{
        MLN_RENDER_TARGET_KIND_EXPORTED_RING, MLN_STATUS_INVALID_STATE, MLN_STATUS_OK, mln_acquired_frame,
        mln_diagnostic, mln_dma_buf_format, mln_exported_ring_target, mln_gpu_device_options, mln_logical_size,
        mln_map, mln_render_target, mln_render_target_data, mln_runtime,
    };

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    /// A map with an exported ring and one acquired frame, or `None` when the
    /// default GPU device exports no ring image kind on this machine.
    fn acquired_exported_frame() -> Option<(mln_runtime, mln_map, mln_acquired_frame)> {
        let device_options = sized::<mln_gpu_device_options>();
        let mut device = 0;
        // SAFETY: local arguments.
        if unsafe { mln_gpu_device_create(&raw const device_options, &raw mut device, NO_DIAGNOSTIC) } != MLN_STATUS_OK
        {
            return None;
        }
        let capabilities = crate::host::gpu_device::capabilities(device).unwrap();
        if capabilities.export_kinds == 0 {
            crate::host::base::tests::dispose(device);
            return None;
        }
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let dma_buf_formats = [mln_dma_buf_format { fourcc: u32::from_le_bytes(*b"AB24"), modifier: 0 }];
        let ring = mln_exported_ring_target {
            logical_size: mln_logical_size { width: 16, height: 16 },
            texture_count: 2,
            export_kinds: capabilities.export_kinds,
            dma_buf_formats: dma_buf_formats.as_ptr(),
            dma_buf_format_count: dma_buf_formats.len(),
            android_hardware_buffer_usage: 0,
        };
        let target = mln_render_target {
            kind: MLN_RENDER_TARGET_KIND_EXPORTED_RING,
            data: mln_render_target_data { exported_ring: ring },
            ..sized()
        };
        let (attached, attach) = (crate::host::mailbox::client::Client::new(), attach_options());
        // SAFETY: local arguments.
        let status = unsafe { attached.attach(map, &raw const target, device, &raw const attach) };
        crate::host::base::tests::dispose(device);
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
        assert_eq!(demand(map, mln_rpc::api::render::DemandMode::Force, 1), MLN_STATUS_OK);
        assert_eq!(wait_for_result(map).disposition, mln_rpc::api::render::FrameDisposition::Rendered);
        let frame = acquire(map).unwrap().unwrap().handle.0;
        assert_ne!(frame, 0);
        Some((runtime, map, frame))
    }

    #[test]
    fn a_finalized_map_is_released_and_frees_its_runtime() {
        let (runtime, map) = rendered_map();
        finalize(map);
        assert_eq!(snapshot(map).unwrap_err(), MLN_STATUS_INVALID_STATE);
        release(runtime);
    }

    #[test]
    fn a_finalized_acquired_frame_is_discarded_before_or_after_its_map() {
        for map_first in [false, true] {
            let Some((runtime, map, frame)) = acquired_exported_frame() else {
                return;
            };
            assert_eq!(snapshot(map).unwrap().acquired_frame_count, 1);
            if map_first {
                finalize(map);
                assert_eq!(snapshot(map).unwrap_err(), MLN_STATUS_INVALID_STATE);
            }
            finalize(frame);
            assert_eq!(crate::host::acquired_frame::result(frame).unwrap_err().status(), MLN_STATUS_INVALID_STATE);
            if !map_first {
                assert_eq!(snapshot(map).unwrap().acquired_frame_count, 0);
                release_map(map);
            }
            release(runtime);
        }
    }
}
