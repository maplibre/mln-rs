//! SVG icon rasterization: `usvg` + `vello_cpu` on native targets, and the
//! browser's built-in SVG decoder (`Image` / `createImageBitmap` +
//! `OffscreenCanvas`) on `wasm32`.
//!
//! Monochrome (`sdf: true`) SVGs are rasterized once to coverage and converted
//! to a signed distance field with [`crate::text::tiny_sdf`]. Multi-color
//! (`sdf: false`) SVGs are rasterized on demand into discrete power-of-two
//! physical scale buckets (`1`, `2`, `4`, `8`), reusing the scale-bucket
//! scheme used for color fonts.

#[cfg(target_family = "wasm")]
mod browser;
#[cfg(not(target_family = "wasm"))]
mod native;

use std::sync::Arc;

use mln_style::bitmap::{AlphaImage, PremultipliedImage};
use mln_style::error::Error;
use mln_style::image::{ImageContent, ImageStretches, StyleImage, TextFit};
use mln_style::sprite::SvgAsset;

use crate::exec::pool::Respond;
use crate::text::tiny_sdf::transform_raster_to_sdf;

/// Maximum pixel dimension of a rasterized SVG icon on either axis, matching
/// the spritesheet limit in `sprite_parser`.
pub(crate) const MAX_SVG_DIMENSION: u32 = 1024;

/// Scale factor used when rasterizing a monochrome (`sdf: true`) SVG icon into
/// its coverage bitmap before running the Euclidean distance transform.
pub(crate) const SDF_SVG_SCALE: u8 = 2;

/// Logical padding (in SVG pixels) added around an `sdf: true` SVG icon so its
/// distance field has room for halos without clipping at the quad edge.
pub(crate) const SDF_SVG_PADDING: f32 = 4.0;

/// Quantizes a requested physical scale (`icon_size * display_pixel_ratio`) to
/// a discrete power-of-two scale bucket (`1`, `2`, `4`, or `8`), matching the
/// bucket progression of [`crate::text::glyph::color_scale_bucket`].
#[must_use]
pub(crate) fn svg_scale_bucket(physical_scale: f32) -> u8 {
    if !physical_scale.is_finite() || physical_scale <= 1.0 {
        1
    } else if physical_scale <= 2.0 {
        2
    } else if physical_scale <= 4.0 {
        4
    } else {
        8
    }
}

/// Metadata carried alongside an SVG's source bytes when building a
/// [`StyleImage`].
#[derive(Clone, Debug)]
pub(crate) struct SvgIconMetadata {
    pub(crate) sdf: bool,
    pub(crate) base_pixel_ratio: f32,
    pub(crate) stretch_x: ImageStretches,
    pub(crate) stretch_y: ImageStretches,
    pub(crate) content: Option<ImageContent>,
    pub(crate) text_fit_width: Option<TextFit>,
    pub(crate) text_fit_height: Option<TextFit>,
}

impl SvgIconMetadata {
    /// Builds metadata for a declared [`SvgAsset`] under a sprite whose default
    /// `sdf` flag is `default_sdf`.
    #[must_use]
    pub(crate) fn from_asset(asset: &SvgAsset, default_sdf: bool) -> Self {
        Self {
            sdf: asset.sdf.unwrap_or(default_sdf),
            base_pixel_ratio: asset.pixel_ratio.unwrap_or(1.0),
            stretch_x: asset.stretch_x.clone(),
            stretch_y: asset.stretch_y.clone(),
            content: asset.content,
            text_fit_width: asset.text_fit_width,
            text_fit_height: asset.text_fit_height,
        }
    }

    /// Default metadata for an icon fetched via a `{name}` URL template.
    #[must_use]
    pub(crate) fn from_template(default_sdf: bool) -> Self {
        Self {
            sdf: default_sdf,
            base_pixel_ratio: 1.0,
            stretch_x: ImageStretches::new(),
            stretch_y: ImageStretches::new(),
            content: None,
            text_fit_width: None,
            text_fit_height: None,
        }
    }
}

/// Result of platform SVG rasterization: premultiplied RGBA pixels and the
/// actual physical scale relative to the SVG's logical dimensions, plus any
/// physical pixel padding added on each side.
pub(crate) struct RasterizedSvg {
    pub(crate) image: PremultipliedImage,
    pub(crate) scale: f32,
    pub(crate) padding_px: u32,
}

/// Decodes a `data:image/svg+xml,...` URL into raw SVG bytes. Returns `None`
/// if `url` is not an SVG data URL.
pub(crate) fn decode_svg_data_url(url: &str) -> Option<Result<Vec<u8>, Error>> {
    let rest = url.strip_prefix("data:").or_else(|| url.strip_prefix("DATA:"))?;
    let Some((meta, payload)) = rest.split_once(',') else {
        return Some(Err(Error::invalid_argument("invalid data URL: missing comma")));
    };

    let mut parts = meta.split(';');
    let mime = parts.next().unwrap_or("").trim();
    if !mime.eq_ignore_ascii_case("image/svg+xml") {
        return None;
    }

    let is_base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    if is_base64 {
        Some(decode_base64(payload))
    } else {
        let decoded = percent_encoding::percent_decode_str(payload).collect::<Vec<u8>>();
        Some(Ok(decoded))
    }
}

/// Decodes standard base64 (ignoring ASCII whitespace).
fn decode_base64(input: &str) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    let mut pad = false;

    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            pad = true;
            continue;
        }
        if pad {
            return Err(Error::invalid_argument("invalid base64 data URL: trailing data after padding"));
        }
        let val = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a' + 26),
            b'0'..=b'9' => u32::from(byte - b'0' + 52),
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return Err(Error::invalid_argument("invalid base64 character in SVG data URL")),
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

/// Computes target physical drawing dimensions, padding, and effective scale
/// from an SVG's logical dimensions and requested scale bucket, clamping so
/// the final image never exceeds [`MAX_SVG_DIMENSION`].
pub(crate) fn compute_raster_geometry(
    logical_w: f32,
    logical_h: f32,
    requested_scale: u8,
    sdf: bool,
) -> Result<(u32, u32, u32, f32), Error> {
    if !logical_w.is_finite() || !logical_h.is_finite() || logical_w <= 0.0 || logical_h <= 0.0 {
        return Err(Error::invalid_argument("SVG has non-positive or non-finite dimensions"));
    }

    let target_scale = f32::from(if sdf { SDF_SVG_SCALE } else { requested_scale.max(1) });
    let pad_logical = if sdf { SDF_SVG_PADDING } else { 0.0 };
    let total_w = logical_w + 2.0 * pad_logical;
    let total_h = logical_h + 2.0 * pad_logical;

    let max_dim = MAX_SVG_DIMENSION as f32;
    let max_scale = (max_dim / total_w).min(max_dim / total_h);
    let effective_scale = target_scale.min(max_scale);
    if effective_scale <= 0.0 || !effective_scale.is_finite() {
        return Err(Error::invalid_argument("SVG dimensions exceed maximum icon size"));
    }

    let pad_px = (pad_logical * effective_scale).round() as u32;
    let draw_w = ((logical_w * effective_scale).round() as u32).clamp(1, MAX_SVG_DIMENSION.saturating_sub(2 * pad_px));
    let draw_h = ((logical_h * effective_scale).round() as u32).clamp(1, MAX_SVG_DIMENSION.saturating_sub(2 * pad_px));
    let actual_scale = f32::midpoint(draw_w as f32 / logical_w, draw_h as f32 / logical_h);
    Ok((draw_w, draw_h, pad_px, actual_scale))
}

/// Rasterizes raw `svg_bytes` into a [`StyleImage`] named `id` at `scale_bucket`
/// (or [`SDF_SVG_SCALE`] when `meta.sdf` is true), delivering the result via
/// `respond`. Answers immediately on native and asynchronously on `wasm32`.
pub(crate) fn rasterize_svg_icon(
    id: String,
    svg_bytes: &[u8],
    scale_bucket: u8,
    meta: SvgIconMetadata,
    respond: Respond<Result<Arc<StyleImage>, Error>>,
) {
    let sdf = meta.sdf;
    platform_rasterize(svg_bytes, scale_bucket, sdf, move |result| {
        let style_image = result.and_then(|raster| build_style_image(id, raster, &meta));
        respond(style_image.map(Arc::new));
    });
}

fn build_style_image(id: String, raster: RasterizedSvg, meta: &SvgIconMetadata) -> Result<StyleImage, Error> {
    let pixel_ratio = (raster.scale * meta.base_pixel_ratio).clamp(0.01, 10.0);
    let final_image = if meta.sdf {
        let size = raster.image.size;
        let alpha_data: Vec<u8> = raster.image.data.as_chunks::<4>().0.iter().map(|px| px[3]).collect();
        let alpha = AlphaImage::from_vec(size, alpha_data);
        let radius = 8.0 * f64::from(pixel_ratio);
        let sdf = transform_raster_to_sdf(&alpha, radius, 0.25);
        let mut rgba = vec![0u8; sdf.data.len() * 4];
        for (dst, &dist) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(&sdf.data) {
            dst[3] = dist;
        }
        PremultipliedImage::from_vec(size, rgba)
    } else {
        raster.image
    };

    let scale = raster.scale;
    let pad = raster.padding_px as f32;
    let w = final_image.size.width as f32;
    let h = final_image.size.height as f32;

    let scale_stretches = |stretches: &ImageStretches, limit: f32| -> ImageStretches {
        stretches
            .iter()
            .map(|&(a, b)| ((a * scale + pad).clamp(0.0, limit), (b * scale + pad).clamp(0.0, limit)))
            .collect()
    };

    let stretch_x = scale_stretches(&meta.stretch_x, w);
    let stretch_y = scale_stretches(&meta.stretch_y, h);
    let content = meta.content.map(|c| ImageContent {
        left: (c.left * scale + pad).clamp(0.0, w),
        top: (c.top * scale + pad).clamp(0.0, h),
        right: (c.right * scale + pad).clamp(0.0, w),
        bottom: (c.bottom * scale + pad).clamp(0.0, h),
    });

    StyleImage::new(
        id,
        final_image,
        pixel_ratio,
        meta.sdf,
        stretch_x,
        stretch_y,
        content,
        meta.text_fit_width,
        meta.text_fit_height,
    )
}

#[cfg(not(target_family = "wasm"))]
fn platform_rasterize(
    svg_bytes: &[u8],
    scale_bucket: u8,
    sdf: bool,
    done: impl FnOnce(Result<RasterizedSvg, Error>) + 'static,
) {
    done(native::rasterize(svg_bytes, scale_bucket, sdf));
}

#[cfg(target_family = "wasm")]
fn platform_rasterize(
    svg_bytes: &[u8],
    scale_bucket: u8,
    sdf: bool,
    done: impl FnOnce(Result<RasterizedSvg, Error>) + 'static,
) {
    browser::rasterize(svg_bytes, scale_bucket, sdf, Box::new(done));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_buckets_match_power_of_two_steps() {
        assert_eq!(svg_scale_bucket(0.5), 1);
        assert_eq!(svg_scale_bucket(1.0), 1);
        assert_eq!(svg_scale_bucket(1.5), 2);
        assert_eq!(svg_scale_bucket(2.0), 2);
        assert_eq!(svg_scale_bucket(3.0), 4);
        assert_eq!(svg_scale_bucket(4.0), 4);
        assert_eq!(svg_scale_bucket(6.0), 8);
        assert_eq!(svg_scale_bucket(f32::NAN), 1);
    }

    #[test]
    fn decodes_percent_encoded_and_base64_svg_data_urls() {
        let raw = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"/>"#;
        let url_encoded = "data:image/svg+xml;charset=utf-8,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20width%3D%2216%22%20height%3D%2216%22%2F%3E";
        assert_eq!(decode_svg_data_url(url_encoded).unwrap().unwrap(), raw.as_bytes());

        // "PHN2ZyB3aWR0aD0iMTYiIGhlaWdodD0iMTYiLz4=" == `<svg width="16" height="16"/>`
        let b64 = "data:image/svg+xml;base64,PHN2ZyB3aWR0aD0iMTYiIGhlaWdodD0iMTYiLz4=";
        assert_eq!(decode_svg_data_url(b64).unwrap().unwrap(), br#"<svg width="16" height="16"/>"#);

        // Non-SVG data URLs return None.
        assert!(decode_svg_data_url("data:image/png;base64,AAAA").is_none());
        assert!(decode_svg_data_url("https://example.com/icon.svg").is_none());
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn native_rasterizes_multicolor_and_sdf_svgs_at_scale() {
        use mln_style::size::Size;

        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 20 20">
            <rect x="2" y="2" width="16" height="16" fill="#ff0000"/>
            <circle cx="10" cy="10" r="4" fill="#0000ff"/>
        </svg>"##;

        let raster_1x = native::rasterize(svg, 1, false).unwrap();
        assert_eq!(raster_1x.image.size, Size::new(20, 20));
        // Center pixel is blue (0, 0, 255, 255).
        let c = (10 * 20 + 10) * 4;
        assert_eq!(&raster_1x.image.data[c..c + 4], &[0, 0, 255, 255]);
        // Outer rect pixel is red (255, 0, 0, 255).
        let r = (4 * 20 + 4) * 4;
        assert_eq!(&raster_1x.image.data[r..r + 4], &[255, 0, 0, 255]);

        let raster_4x = native::rasterize(svg, 4, false).unwrap();
        assert_eq!(raster_4x.image.size, Size::new(80, 80));

        // Monochrome SDF conversion produces padded SDF with > 192 inside and < 192 outside.
        let sdf_raster = native::rasterize(svg, 1, true).unwrap();
        let meta = SvgIconMetadata::from_template(true);
        let style_img = build_style_image("test".to_owned(), sdf_raster, &meta).unwrap();
        assert!(style_img.sdf);
        let pixels = style_img.pixels().unwrap();
        assert_eq!(pixels.size, Size::new(56, 56)); // (20 + 8) * 2
        let center_alpha = pixels.data[(28 * 56 + 28) * 4 + 3];
        let corner_alpha = pixels.data[3];
        assert!(center_alpha > 200, "center should be well inside SDF: {center_alpha}");
        assert!(corner_alpha < 128, "corner should be well outside SDF: {corner_alpha}");
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn native_handles_gradients_strokes_and_rejects_malformed_svg() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">
            <defs>
                <linearGradient id="g" x1="0" y1="0" x2="1" y2="0">
                    <stop offset="0%" stop-color="#ff0000"/>
                    <stop offset="100%" stop-color="#0000ff"/>
                </linearGradient>
            </defs>
            <rect x="2" y="2" width="20" height="20" rx="4" fill="url(#g)" stroke="#ffffff" stroke-width="2"/>
        </svg>"##;

        let raster = native::rasterize(svg, 2, false).unwrap();
        assert_eq!(raster.image.size, mln_style::size::Size::new(48, 48));
        // Left side of gradient is redder, right side is bluer.
        let left = (24 * 48 + 10) * 4;
        let right = (24 * 48 + 38) * 4;
        assert!(raster.image.data[left] > raster.image.data[left + 2]);
        assert!(raster.image.data[right + 2] > raster.image.data[right]);

        // Malformed SVG returns an error rather than panicking.
        assert!(native::rasterize(b"not an svg", 1, false).is_err());

        // Oversized dimensions clamp cleanly to MAX_SVG_DIMENSION.
        let (w, h, pad, scale) = compute_raster_geometry(600.0, 300.0, 4, false).unwrap();
        assert_eq!((w, h, pad), (1024, 512, 0));
        assert!(scale < 2.0);
    }
}
