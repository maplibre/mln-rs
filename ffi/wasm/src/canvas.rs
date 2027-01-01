//! Borrow a render target and callback keys for a graphics submission. Keep native
//! descriptor layouts on the Rust side of the browser transport.

use mln_runtime::host::types::{
    MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD, MLN_RENDER_DRIVER_CORE_WORKER, MLN_RENDER_TARGET_KIND_WEB_CANVAS,
    mln_buffer_view, mln_diagnostic, mln_logical_size, mln_render_attach_options, mln_render_input, mln_render_target,
    mln_render_target_data, mln_status, mln_web_canvas_target,
};
use mln_runtime::host::{platform, types as abi};

use crate::wakes::wake;

#[repr(C)]
struct Canvas {
    input: mln_render_input,
    target: mln_render_target,
    options: mln_render_attach_options,
}

// graphics.js reads these borrowed views from one 64-byte wasm32 slot.
const _: () = {
    use core::mem::offset_of;
    assert!(align_of::<Canvas>() <= 8);
    assert!(size_of::<abi::mln_acquired_frame_texture>() <= 64);
    assert!(size_of::<abi::mln_gpu_texture_info>() <= 64);
    assert!(abi::MLN_ACQUIRED_FRAME_TEXTURE_KIND_WEB_GL == 4);
    assert!(abi::MLN_GPU_TEXTURE_KIND_WEB_GL == 5 && abi::MLN_GPU_TEXTURE_KIND_WEB_GPU == 6);
    assert!(offset_of!(abi::mln_acquired_frame_texture, data) == 8);
    assert!(offset_of!(abi::mln_web_gl_texture_frame, texture) == 0);
    assert!(offset_of!(abi::mln_web_gl_texture_frame, target) == 4);
    assert!(offset_of!(abi::mln_web_gl_texture_frame, depth_texture) == 8);
    assert!(offset_of!(abi::mln_gpu_texture_info, data) == 8);
    assert!(offset_of!(abi::mln_web_gl_gpu_texture, texture) == 0);
    assert!(offset_of!(abi::mln_web_gpu_gpu_texture, texture) == 0);
};

#[unsafe(no_mangle)]
extern "C" fn mln_web_canvas_size() -> usize {
    size_of::<Canvas>()
}

/// # Safety
/// Storage has `mln_web_canvas_size()` bytes aligned to eight, and stays put
/// through submission. The diagnostic is null or exclusively writable.
/// Accepted attachments own the nonzero wake keys.
#[unsafe(no_mangle)]
unsafe extern "C" fn mln_web_canvas_input(
    storage: *mut Canvas,
    offscreen: bool,
    canvas: u32,
    format: *const u8,
    format_size: usize,
    width: u32,
    height: u32,
    physical_width: u32,
    physical_height: u32,
    textures: *const u32,
    texture_count: usize,
    depth_textures: *const u32,
    depth_texture_count: usize,
    attach: bool,
    producer_sync_kinds: u32,
    keep_depth: bool,
    frame: u32,
    redraw: u32,
    driver: u32,
    diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // SAFETY: the caller supplies aligned storage and a valid diagnostic.
    unsafe {
        mln_runtime::host::invoke(diagnostic, || {
            storage.write(Canvas {
                input: mln_render_input {
                    target: &raw const (*storage).target,
                    options: if attach { &raw const (*storage).options } else { core::ptr::null() },
                },
                target: if offscreen {
                    mln_render_target {
                        size: size_of::<mln_render_target>() as u32,
                        kind: abi::MLN_RENDER_TARGET_KIND_OFFSCREEN,
                        data: mln_render_target_data {
                            offscreen: abi::mln_offscreen_target { logical_size: mln_logical_size { width, height } },
                        },
                    }
                } else if canvas == 0 {
                    mln_render_target {
                        size: size_of::<mln_render_target>() as u32,
                        kind: abi::MLN_RENDER_TARGET_KIND_WEB_GL_BORROWED_TEXTURES,
                        data: mln_render_target_data {
                            web_gl_borrowed_textures: abi::mln_web_gl_borrowed_textures_target {
                                logical_size: mln_logical_size { width, height },
                                physical_width,
                                physical_height,
                                textures,
                                texture_count,
                                depth_textures,
                                depth_texture_count,
                            },
                        },
                    }
                } else {
                    mln_render_target {
                        size: size_of::<mln_render_target>() as u32,
                        kind: MLN_RENDER_TARGET_KIND_WEB_CANVAS,
                        data: mln_render_target_data {
                            web_canvas: mln_web_canvas_target {
                                logical_size: mln_logical_size { width, height },
                                canvas,
                                format: mln_buffer_view { data: format.cast(), size: format_size },
                            },
                        },
                    }
                },
                options: mln_render_attach_options {
                    size: size_of::<mln_render_attach_options>() as u32,
                    driver: if driver == 0 {
                        MLN_RENDER_DRIVER_CORE_WORKER
                    } else {
                        MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD
                    },
                    producer_sync_kinds,
                    frame_wake: wake(frame),
                    redraw_wake: wake(redraw),
                    driver_work_wake: wake(driver),
                    keep_depth,
                },
            });
            Ok(())
        })
    }
}

/// # Safety
/// The object key is live and the caller supplies disjoint writable outputs.
#[unsafe(no_mangle)]
unsafe extern "C" fn mln_web_wrap_device(
    web_gpu: bool,
    key: u32,
    out: *mut u64,
    diagnostic: *mut mln_diagnostic,
) -> mln_status {
    let (kind, data) = if web_gpu {
        (
            abi::MLN_GPU_DEVICE_KIND_WEB_GPU,
            abi::mln_gpu_device_descriptor_data { web_gpu: abi::mln_web_gpu_device_descriptor { device: key } },
        )
    } else {
        (
            abi::MLN_GPU_DEVICE_KIND_WEB_GL,
            abi::mln_gpu_device_descriptor_data { web_gl: abi::mln_web_gl_context_descriptor { context: key } },
        )
    };
    let descriptor =
        abi::mln_gpu_device_descriptor { size: size_of::<abi::mln_gpu_device_descriptor>() as u32, kind, data };
    // SAFETY: the platform export guards dispatch and borrows the descriptor for this call.
    unsafe { platform::mln_gpu_device_wrap(&raw const descriptor, out, diagnostic) }
}

/// # Safety
/// The texture is valid through release and the outputs are disjoint and writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn mln_web_import_image(
    owned: u64,
    device: u64,
    texture: u32,
    width: u32,
    height: u32,
    queue_order: bool,
    out: *mut u64,
    diagnostic: *mut mln_diagnostic,
) -> mln_status {
    let (kind, data) = if owned != 0 {
        (
            abi::MLN_GPU_IMAGE_FRAME_KIND_TEXTURE,
            abi::mln_gpu_image_frame_data { texture: abi::mln_gpu_texture_image_frame { texture: owned } },
        )
    } else if device == 0 {
        (
            abi::MLN_GPU_IMAGE_FRAME_KIND_WEB_GL,
            abi::mln_gpu_image_frame_data { web_gl: abi::mln_web_gl_image_frame { texture, width, height } },
        )
    } else {
        (
            abi::MLN_GPU_IMAGE_FRAME_KIND_WEB_GPU,
            abi::mln_gpu_image_frame_data { web_gpu: abi::mln_web_gpu_image_frame { device, texture } },
        )
    };
    let frame = abi::mln_gpu_image_frame {
        size: size_of::<abi::mln_gpu_image_frame>() as u32,
        kind,
        data,
        ready_sync: abi::mln_gpu_sync {
            size: size_of::<abi::mln_gpu_sync>() as u32,
            kind: if queue_order { abi::MLN_GPU_SYNC_QUEUE_ORDER } else { abi::MLN_GPU_SYNC_CPU_COMPLETE },
            handle: 0,
            value: 0,
        },
    };
    // SAFETY: the guarded platform export borrows the frame for this call.
    unsafe { platform::mln_gpu_image_import(&raw const frame, out, diagnostic) }
}
