//! `style_expression.h`: style expressions parsed and evaluated without a map.
//!
//! `mln_ffi_runtime::api::style_expression` parses and evaluates them, and
//! `crate::exports::style_expression` exports them; this module holds their
//! handles.

use mln_ffi_runtime::api::style_expression::StyleExpression;

use crate::error::Error;
use crate::handles::{CObject, HandleKind, HandleTable};

/// Parsed expressions, which only evaluation reads, so any number of threads
/// may evaluate one at once.
static EXPRESSIONS: HandleTable<StyleExpression> = HandleTable::new(HandleKind::StyleExpression);

impl CObject for StyleExpression {
    type Entry = Self;

    fn table() -> &'static HandleTable<Self> {
        &EXPRESSIONS
    }

    fn object(entry: &Self) -> Self {
        entry.clone()
    }

    fn adopt(object: Self) -> Result<Self, Error> {
        Ok(object)
    }
}

#[cfg(test)]
mod tests {
    use core::ffi::c_char;

    use crate::exports::style_expression::{
        mln_style_expression_create, mln_style_expression_evaluate, mln_style_expression_release,
    };
    use crate::generated::types::{
        MLN_STATUS_OK, MLN_STYLE_EXPRESSION_INPUT_CAMERA, MLN_STYLE_EXPRESSION_INPUT_ZOOM, mln_buffer_view,
        mln_canonical_tile_id, mln_lat_lng, mln_style_expression, mln_style_expression_camera,
        mln_style_expression_inputs, mln_style_expression_options,
    };
    use crate::handles;

    fn create(json: &str, options: *const mln_style_expression_options) -> mln_style_expression {
        let text = mln_buffer_view { data: json.as_ptr().cast(), size: json.len() };
        let mut expression = handles::NULL;
        // SAFETY: a view of `json`, the caller's options, and a local out handle.
        let status = unsafe { mln_style_expression_create(text, options, &raw mut expression, core::ptr::null_mut()) };
        assert_eq!(status, MLN_STATUS_OK);
        expression
    }

    fn evaluate(expression: mln_style_expression, inputs: *const mln_style_expression_inputs) -> String {
        let mut out = [0 as c_char; 64];
        let mut length = 0;
        // SAFETY: the caller's inputs, and local buffers.
        let status = unsafe {
            mln_style_expression_evaluate(
                expression,
                inputs,
                out.as_mut_ptr(),
                out.len(),
                &raw mut length,
                core::ptr::null_mut(),
            )
        };
        assert_eq!(status, MLN_STATUS_OK);
        String::from_utf8(out[..length].iter().map(|b| b.to_ne_bytes()[0]).collect()).unwrap()
    }

    #[test]
    fn unset_camera_input_is_never_materialized() {
        let mut raw = core::mem::MaybeUninit::<mln_style_expression_inputs>::zeroed();
        let ptr = raw.as_mut_ptr();
        // SAFETY: initialize required fields while filling the omitted `camera`
        // bytes with `0xFF` (invalid `bool` representation for `is_globe`).
        unsafe {
            core::ptr::addr_of_mut!((*ptr).size).write(size_of::<mln_style_expression_inputs>() as u32);
            core::ptr::addr_of_mut!((*ptr).fields).write(MLN_STYLE_EXPRESSION_INPUT_ZOOM);
            core::ptr::addr_of_mut!((*ptr).zoom).write(5.0);
            core::ptr::write_bytes(core::ptr::addr_of_mut!((*ptr).camera), 0xFF, 1);
        }
        let expression = create(r#"["zoom"]"#, core::ptr::null());
        assert_eq!(evaluate(expression, raw.as_ptr()), "5.0");
        mln_style_expression_release(expression);
    }

    #[test]
    fn unset_options_are_never_materialized() {
        let mut raw = core::mem::MaybeUninit::<mln_style_expression_options>::uninit();
        let ptr = raw.as_mut_ptr();
        // SAFETY: initialize only `size` and `fields = 0`, leaving omitted
        // optional members uninitialized so an eager read triggers UB under Miri.
        unsafe {
            core::ptr::addr_of_mut!((*ptr).size).write(size_of::<mln_style_expression_options>() as u32);
            core::ptr::addr_of_mut!((*ptr).fields).write(0);
        }
        let expression = create("1", raw.as_ptr());
        assert_eq!(evaluate(expression, core::ptr::null()), "1.0");
        mln_style_expression_release(expression);
    }

    #[test]
    fn builtin_pitch_and_bearing_read_camera_inputs() {
        let expression = create(r#"["+", ["pitch"], ["bearing"]]"#, core::ptr::null());
        let inputs = mln_style_expression_inputs {
            size: size_of::<mln_style_expression_inputs>() as u32,
            fields: MLN_STYLE_EXPRESSION_INPUT_CAMERA,
            zoom: 0.0,
            color_ramp_parameter: 0.0,
            feature: mln_buffer_view { data: core::ptr::null(), size: 0 },
            feature_state: mln_buffer_view { data: core::ptr::null(), size: 0 },
            global_state: mln_buffer_view { data: core::ptr::null(), size: 0 },
            canonical_tile_id: mln_canonical_tile_id { z: 0, x: 0, y: 0 },
            available_images: core::ptr::null(),
            available_image_count: 0,
            camera: mln_style_expression_camera {
                zoom: 12.0,
                bearing: -15.0,
                pitch: 45.0,
                roll: 0.0,
                field_of_view: 36.87,
                center: mln_lat_lng { latitude: 0.0, longitude: 0.0 },
                center_altitude: 0.0,
                viewport_width: 512.0,
                viewport_height: 512.0,
                meters_per_pixel: 1.0,
                is_globe: false,
            },
        };
        assert_eq!(evaluate(expression, &raw const inputs), "30.0");
        // Without camera inputs, both default to 0.
        assert_eq!(evaluate(expression, core::ptr::null()), "0.0");
        mln_style_expression_release(expression);
    }
}
