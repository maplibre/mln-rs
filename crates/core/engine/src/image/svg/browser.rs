//! Browser SVG rasterization on `wasm32`: uses the browser's built-in SVG
//! engine (`Image` + `OffscreenCanvas`, with `createImageBitmap` fallback in
//! workers) so neither `usvg` nor `vello_cpu` enters the wasm module.

use std::fmt::Write as _;

use js_sys::Uint8Array;
use mln_style::bitmap::UnassociatedImage;
use mln_style::error::Error;
use mln_style::size::Size;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use super::{RasterizedSvg, compute_raster_geometry};
use crate::image::premultiply::premultiply;

#[wasm_bindgen(module = "/src/image/svg/browser.js")]
extern "C" {
    #[wasm_bindgen(js_name = rasterizeSvg)]
    fn rasterize_svg_js(bytes: &Uint8Array, draw_w: u32, draw_h: u32, pad_px: u32) -> js_sys::Promise;
}

/// Rasterizes `svg_bytes` asynchronously using the browser's SVG engine.
pub(super) fn rasterize(
    svg_bytes: &[u8],
    scale_bucket: u8,
    sdf: bool,
    done: Box<dyn FnOnce(Result<RasterizedSvg, Error>)>,
) {
    let text = match std::str::from_utf8(svg_bytes) {
        Ok(text) => text,
        Err(err) => {
            done(Err(Error::invalid_argument(format!("SVG is not valid UTF-8: {err}"))));
            return;
        }
    };

    let (logical_w, logical_h, sized_svg) = match parse_and_size_svg(text, scale_bucket, sdf) {
        Ok(parsed) => parsed,
        Err(err) => {
            done(Err(err));
            return;
        }
    };

    let (draw_w, draw_h, pad_px, scale) = match compute_raster_geometry(logical_w, logical_h, scale_bucket, sdf) {
        Ok(geom) => geom,
        Err(err) => {
            done(Err(err));
            return;
        }
    };

    let total_w = draw_w + 2 * pad_px;
    let total_h = draw_h + 2 * pad_px;
    let bytes = Uint8Array::from(sized_svg.as_bytes());

    wasm_bindgen_futures::spawn_local(async move {
        let result = match JsFuture::from(rasterize_svg_js(&bytes, draw_w, draw_h, pad_px)).await {
            Ok(val) => match val.dyn_into::<Uint8Array>() {
                Ok(pixels) => {
                    let unassociated = UnassociatedImage::from_vec(Size::new(total_w, total_h), pixels.to_vec());
                    Ok(RasterizedSvg { image: premultiply(unassociated), scale, padding_px: pad_px })
                }
                Err(err) => Err(Error::failed(format!("invalid SVG pixel buffer: {err:?}"))),
            },
            Err(err) => {
                let msg = err.as_string().unwrap_or_else(|| format!("{err:?}"));
                Err(Error::invalid_argument(format!("invalid SVG: {msg}")))
            }
        };
        done(result);
    });
}

/// Extracts logical `(width, height)` from the root `<svg>` element and
/// ensures the root element declares explicit pixel `width`/`height` matching
/// the target raster size (plus `viewBox` if omitted) so browsers rasterize
/// the vector crisply at the requested scale.
fn parse_and_size_svg(text: &str, scale_bucket: u8, sdf: bool) -> Result<(f32, f32, String), Error> {
    let Some(svg_start) = find_svg_open_tag(text) else {
        return Err(Error::invalid_argument("invalid SVG: missing <svg> root element"));
    };
    let rest = &text[svg_start..];
    let Some(tag_end_rel) = rest.find('>') else {
        return Err(Error::invalid_argument("invalid SVG: unterminated <svg> tag"));
    };
    let self_closing = tag_end_rel > 0 && rest.as_bytes()[tag_end_rel - 1] == b'/';
    let attrs_end = if self_closing { tag_end_rel - 1 } else { tag_end_rel };
    let attrs = &rest[4..attrs_end];

    let view_box = parse_attr(attrs, "viewBox").and_then(parse_view_box);
    let width_attr = parse_attr(attrs, "width").and_then(parse_length);
    let height_attr = parse_attr(attrs, "height").and_then(parse_length);

    let (logical_w, logical_h) = match (width_attr, height_attr, view_box) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((_, _, vw, vh))) if vw > 0.0 => (w, w * (vh / vw)),
        (None, Some(h), Some((_, _, vw, vh))) if vh > 0.0 => (h * (vw / vh), h),
        (None, None, Some((_, _, vw, vh))) => (vw, vh),
        _ => (24.0, 24.0),
    };

    let (draw_w, draw_h, _, _) = compute_raster_geometry(logical_w, logical_h, scale_bucket, sdf)?;

    // Strip existing width/height on the root <svg> tag and inject exact
    // target dimensions (plus a viewBox if absent) so the browser scales the
    // vector cleanly instead of rasterizing at 1x and upscaling.
    let cleaned = strip_attr(&strip_attr(attrs, "width"), "height");
    let has_vb = view_box.is_some();
    let mut rebuilt = String::with_capacity(text.len() + 64);
    rebuilt.push_str(&text[..svg_start]);
    rebuilt.push_str("<svg");
    rebuilt.push_str(&cleaned);
    if !has_vb {
        let _ = write!(rebuilt, r#" viewBox="0 0 {logical_w} {logical_h}""#);
    }
    let _ = write!(rebuilt, r#" width="{draw_w}" height="{draw_h}""#);
    if self_closing {
        rebuilt.push('/');
    }
    rebuilt.push('>');
    rebuilt.push_str(&rest[tag_end_rel + 1..]);

    Ok((logical_w, logical_h, rebuilt))
}

fn find_svg_open_tag(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1..i + 4].eq_ignore_ascii_case(b"svg") {
            let next = bytes.get(i + 4).copied();
            if matches!(next, Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')) {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn parse_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let bytes = attrs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let key = &attrs[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote == b'"' || quote == b'\'' {
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let val = &attrs[val_start..i];
            if i < bytes.len() {
                i += 1;
            }
            if key == name {
                return Some(val);
            }
        }
    }
    None
}

fn strip_attr(attrs: &str, name: &str) -> String {
    let bytes = attrs.as_bytes();
    let mut out = String::with_capacity(attrs.len());
    let mut i = 0;
    while i < bytes.len() {
        let ws_start = i;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            out.push_str(&attrs[ws_start..i]);
            break;
        }
        let key_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let key = &attrs[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            }
        }
        if key != name {
            out.push_str(&attrs[ws_start..i]);
        }
    }
    out
}

fn parse_length(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    if trimmed.ends_with('%') {
        return None;
    }
    let num = trimmed.strip_suffix("px").unwrap_or(trimmed).trim();
    num.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

fn parse_view_box(raw: &str) -> Option<(f32, f32, f32, f32)> {
    let nums: Vec<f32> = raw
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 { Some((nums[0], nums[1], nums[2], nums[3])) } else { None }
}
