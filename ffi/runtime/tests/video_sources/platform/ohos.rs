//! Frames of `OpenHarmony` native buffers, which OpenGL ES imports where its
//! EGL does.

#![expect(unsafe_code, reason = "libnative_buffer and EGL are the FFI here")]

use std::ptr::NonNull;

use mln_engine::video::{GpuFrame, VideoFrame, VideoPixels, YuvColor, YuvMatrix, YuvRange};
use mln_gfx::Size;
use ohos_sys_opaque_types::OH_NativeBuffer;
use ohos_window_sys::native_buffer::buffer_common::OH_NativeBuffer_Format;
use ohos_window_sys::native_buffer::native_buffer::{
    OH_NativeBuffer_Alloc, OH_NativeBuffer_Config, OH_NativeBuffer_GetConfig, OH_NativeBuffer_Map,
    OH_NativeBuffer_MapPlanes, OH_NativeBuffer_Plane, OH_NativeBuffer_Planes, OH_NativeBuffer_Unmap,
    OH_NativeBuffer_Usage,
};

use super::super::{assert_quarters, quarter};
use super::{assert_yuv_quarters, backend, render_gpu};

/// A native buffer of `size` and `format` that the CPU writes and the GPU
/// samples, with the reference that a frame of it takes, or `None` where
/// the system allocates none.
fn allocate(size: Size, format: OH_NativeBuffer_Format) -> Option<NonNull<OH_NativeBuffer>> {
    let usage = OH_NativeBuffer_Usage::NATIVEBUFFER_USAGE_CPU_WRITE.0
        | OH_NativeBuffer_Usage::NATIVEBUFFER_USAGE_MEM_DMA.0
        | OH_NativeBuffer_Usage::NATIVEBUFFER_USAGE_HW_TEXTURE.0;
    let config = OH_NativeBuffer_Config {
        width: size.width as i32,
        height: size.height as i32,
        format: format.0.cast_signed(),
        usage: usage.cast_signed(),
        stride: 0,
    };
    // SAFETY: a valid configuration.
    NonNull::new(unsafe { OH_NativeBuffer_Alloc(&raw const config) })
}

fn frame_of(size: Size, buffer: NonNull<OH_NativeBuffer>, color: YuvColor) -> VideoFrame {
    let pixels = VideoPixels::gpu(GpuFrame::OhosNativeBuffer {
        // SAFETY: transfers the reference acquired for this frame.
        buffer: unsafe { mln_gfx::video::NativeBuffer::from_raw(buffer.cast()) },
        color,
    });
    VideoFrame { size, pixels, time: None }
}

/// A frame of an RGBA native buffer whose quarters are the test's.
fn rgba_buffer_frame(size: Size) -> VideoFrame {
    let format = OH_NativeBuffer_Format::NATIVEBUFFER_PIXEL_FMT_RGBA_8888;
    let buffer = allocate(size, format).expect("an RGBA native buffer");
    let mut config = OH_NativeBuffer_Config { width: 0, height: 0, format: 0, usage: 0, stride: 0 };
    let mut data = std::ptr::null_mut();
    // SAFETY: the buffer is alive and CPU-writable; its rows are `stride`
    // bytes apart while it is mapped.
    unsafe {
        OH_NativeBuffer_GetConfig(buffer.as_ptr(), &raw mut config);
        assert_eq!(0, OH_NativeBuffer_Map(buffer.as_ptr(), &raw mut data));
        let data = data.cast::<u8>();
        for y in 0..size.height {
            for x in 0..size.width {
                let [r, g, b] = quarter(size, x, y);
                let pixel = data.add(y as usize * config.stride as usize + x as usize * 4);
                std::ptr::copy_nonoverlapping([r, g, b, 255].as_ptr(), pixel, 4);
            }
        }
        assert_eq!(0, OH_NativeBuffer_Unmap(buffer.as_ptr()));
    }
    frame_of(size, buffer, YuvColor::default())
}

/// BT.601 limited-range YUV of an RGB color.
fn limited_bt601([r, g, b]: [u8; 3]) -> [u8; 3] {
    let (r, g, b) = (f64::from(r), f64::from(g), f64::from(b));
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    let samples = [
        16.0 + 219.0 * y / 255.0,
        128.0 + 224.0 * (b - y) / (1.772 * 255.0),
        128.0 + 224.0 * (r - y) / (1.402 * 255.0),
    ];
    samples.map(|sample| sample.round().clamp(0.0, 255.0) as u8)
}

/// A frame of an NV12 native buffer whose quarters are the test's in
/// BT.601's limited range, or `None` where the system allocates none.
fn nv12_buffer_frame(size: Size) -> Option<VideoFrame> {
    let buffer = allocate(size, OH_NativeBuffer_Format::NATIVEBUFFER_PIXEL_FMT_YCBCR_420_SP)?;
    let plane = OH_NativeBuffer_Plane { offset: 0, rowStride: 0, columnStride: 0 };
    let mut planes = OH_NativeBuffer_Planes { planeCount: 0, planes: [plane; 4] };
    let mut data = std::ptr::null_mut();
    // SAFETY: the buffer is alive and CPU-writable; its planes hold their
    // samples at their strides while it is mapped.
    unsafe {
        let mapped = OH_NativeBuffer_MapPlanes(buffer.as_ptr(), &raw mut data, &raw mut planes);
        assert_eq!(0, mapped, "mapping the NV12 buffer's planes");
        assert!(planes.planeCount >= 2, "an NV12 buffer of {} planes", planes.planeCount);
        let data = data.cast::<u8>();
        let [luma, cb, cr, _] = planes.planes;
        // The Cr samples of a plane of interleaved chroma follow the Cb.
        let cr = if planes.planeCount >= 3 { cr } else { OH_NativeBuffer_Plane { offset: cb.offset + 1, ..cb } };
        for y in 0..size.height {
            for x in 0..size.width {
                let at = luma.offset as usize + (y * luma.rowStride + x * luma.columnStride) as usize;
                *data.add(at) = limited_bt601(quarter(size, x, y))[0];
            }
        }
        for y in 0..size.height.div_ceil(2) {
            for x in 0..size.width.div_ceil(2) {
                let [_, u, v] = limited_bt601(quarter(size, x * 2, y * 2));
                let at = |plane: OH_NativeBuffer_Plane| {
                    plane.offset as usize + (y * plane.rowStride + x * plane.columnStride) as usize
                };
                *data.add(at(cb)) = u;
                *data.add(at(cr)) = v;
            }
        }
        assert_eq!(0, OH_NativeBuffer_Unmap(buffer.as_ptr()));
    }
    Some(frame_of(size, buffer, YuvColor { matrix: YuvMatrix::Bt601, range: YuvRange::Limited }))
}

/// Whether the default EGL display imports native buffers
/// (`EGL_OHOS_image_native_buffer`), as the OpenGL ES backend needs. The
/// emulator's software EGL doesn't.
fn egl_imports_native_buffers() -> bool {
    use khronos_egl as egl;
    // SAFETY: loads the system's EGL, which the OpenGL ES device loads too.
    let Ok(egl) = (unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }) else { return false };
    // SAFETY: the default display, which every EGL has.
    let Some(display) = (unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }) else { return false };
    if egl.initialize(display).is_err() {
        return false;
    }
    let extensions = egl.query_string(Some(display), egl::EXTENSIONS);
    extensions.is_ok_and(|extensions| {
        extensions.to_string_lossy().split(' ').any(|extension| extension == "EGL_OHOS_image_native_buffer")
    })
}

/// Asserts that OpenGL ES drew a frame that its EGL imports.
#[track_caller]
fn assert_gl_imports_what_egl_does(refused: bool) {
    if refused && backend() == "gl" {
        assert!(!egl_imports_native_buffers(), "OpenGL ES refused the frame, though EGL imports native buffers");
    }
}

#[test]
fn an_rgba_native_buffer_draws_in_place() {
    let (image, refused) = render_gpu(rgba_buffer_frame(Size::new(64, 64)));
    assert_gl_imports_what_egl_does(refused);
    assert_quarters(&image, "RGBA native buffer");
}

#[test]
fn an_nv12_native_buffer_draws_in_place() {
    let Some(frame) = nv12_buffer_frame(Size::new(64, 64)) else {
        eprintln!("OpenHarmony allocates no CPU-writable NV12 native buffer here");
        return;
    };
    let (image, refused) = render_gpu(frame);
    assert_gl_imports_what_egl_does(refused);
    assert_yuv_quarters(&image, refused, "an NV12 native buffer");
}
