// The calls that hand GL bytes of the process's memory, or have it fill
// them.
//
// A view of Wasm memory can detach if memory grows. Pass each slice
// directly so the binding creates the view in the call that consumes it.

#[cfg(not(target_family = "wasm"))]
use glow::HasContext;

use crate::types::Gl;

/// `glTexSubImage2D` of level 0 of the 2D texture bound to the active
/// unit: `bytes` are the texels of `format` and `kind` of the `width` x
/// `height` region at `x`, `y`.
///
/// # Safety
///
/// The context is current, and `bytes` holds the region's texels, which
/// are inside the texture.
#[cfg(not(target_family = "wasm"))]
pub(crate) unsafe fn tex_sub_image_2d(gl: &Gl, [x, y, width, height]: [i32; 4], format: u32, kind: u32, bytes: &[u8]) {
    let texels = glow::PixelUnpackData::Slice(Some(bytes));
    // SAFETY: the caller's.
    unsafe { gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, x, y, width, height, format, kind, texels) };
}

/// `glReadPixels` of the `width` x `height` region at `x`, `y` of the
/// bound framebuffer, as RGBA bytes into `pixels`.
///
/// # Safety
///
/// The context is current, and `pixels` holds the region's texels as
/// the pack alignment lays them out.
#[cfg(not(target_family = "wasm"))]
pub(crate) unsafe fn read_pixels(gl: &Gl, [x, y, width, height]: [i32; 4], pixels: &mut [u8]) {
    let texels = glow::PixelPackData::Slice(Some(pixels));
    // SAFETY: the caller's.
    unsafe { gl.read_pixels(x, y, width, height, glow::RGBA, glow::UNSIGNED_BYTE, texels) };
}

/// `texSubImage2D` of level 0 of the 2D texture bound to the active
/// unit: `bytes` are the texels of `format` and `kind` of the `width` x
/// `height` region at `x`, `y`. WebGL reads texels of a type wider than
/// a byte from a typed array of that type, which is made over a copy of
/// the bytes: one over the instance's memory would need them aligned.
///
/// # Safety
///
/// None in the browser: the signature is the native one.
#[cfg(target_family = "wasm")]
pub(crate) unsafe fn tex_sub_image_2d(gl: &Gl, [x, y, width, height]: [i32; 4], format: u32, kind: u32, bytes: &[u8]) {
    use web_sys::WebGl2RenderingContext as Gl;
    let copy = || {
        let copy = js_sys::Uint8Array::new_with_length(bytes.len() as u32);
        copy.copy_from(bytes);
        copy.buffer()
    };
    let texels: Option<js_sys::Object> = match kind {
        Gl::UNSIGNED_SHORT
        | Gl::UNSIGNED_SHORT_5_6_5
        | Gl::UNSIGNED_SHORT_5_5_5_1
        | Gl::UNSIGNED_SHORT_4_4_4_4
        | Gl::HALF_FLOAT => Some(js_sys::Uint16Array::new(&copy()).into()),
        Gl::UNSIGNED_INT
        | Gl::UNSIGNED_INT_5_9_9_9_REV
        | Gl::UNSIGNED_INT_2_10_10_10_REV
        | Gl::UNSIGNED_INT_10F_11F_11F_REV
        | Gl::UNSIGNED_INT_24_8 => Some(js_sys::Uint32Array::new(&copy()).into()),
        Gl::FLOAT => Some(js_sys::Float32Array::new(&copy()).into()),
        _ => None,
    };
    let (target, gl) = (Gl::TEXTURE_2D, gl.immediate());
    let written = match &texels {
        Some(texels) => gl.tex_sub_image_2d_with_i32_and_i32_and_u32_and_type_and_opt_array_buffer_view(
            target,
            0,
            x,
            y,
            width,
            height,
            format,
            kind,
            Some(texels),
        ),
        None => gl.tex_sub_image_2d_with_i32_and_i32_and_u32_and_type_and_opt_u8_array(
            target,
            0,
            x,
            y,
            width,
            height,
            format,
            kind,
            Some(bytes),
        ),
    };
    // What WebGL throws, for arguments it doesn't take.
    written.unwrap_or_else(|error| wasm_bindgen::throw_val(error));
}

/// `readPixels` of the `width` x `height` region at `x`, `y` of the
/// bound framebuffer, as RGBA bytes into `pixels`.
///
/// # Safety
///
/// None in the browser: the signature is the native one.
#[cfg(target_family = "wasm")]
pub(crate) unsafe fn read_pixels(gl: &Gl, [x, y, width, height]: [i32; 4], pixels: &mut [u8]) {
    use web_sys::WebGl2RenderingContext as Gl;
    gl.immediate()
        .read_pixels_with_opt_u8_array(x, y, width, height, Gl::RGBA, Gl::UNSIGNED_BYTE, Some(pixels))
        .unwrap_or_else(|error| wasm_bindgen::throw_val(error));
}
